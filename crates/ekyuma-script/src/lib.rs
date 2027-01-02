//! Page scripts for Ekyuma: a Boa context with a DOM written in JavaScript (`shim.js`) over one
//! native function that reaches the Rust arena DOM.
//!
//! What a script can do is limited by what the shim defines: it can read and change the page, run
//! timers on a virtual clock, listen for events and be clicked. It cannot open a socket (`fetch` and
//! `XMLHttpRequest` reject), read cookies, or learn a secret: the value of a field holding a secret
//! reads as the empty string. Every string in the page is hostile input; scripts run under loop and
//! recursion limits, and the worker's CPU limit sits underneath those.
//!
//! The document lives in thread-local state while a runtime exists, because Boa's native functions
//! are plain function pointers (this crate forbids `unsafe`, so no closures with captures). One
//! runtime per thread; a second one is refused.

mod cache;
mod crypto;
mod cssom;
mod hooks;
mod host;
mod modules;
mod net;
mod timing;
mod urls;
mod worker;
mod zone;

pub use cache::{CacheHandle, CacheStore};
pub use ekyuma_dom::Window;
pub use net::{FetchRequest, FetchResponse, FormPart, HeldFile, Net, WsEvent};
pub use worker::{Answer, Known, PageCall, PageEvent, Service, Worker, WorkerId, WorkerRequest};
pub use zone::known_time_zone;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use boa_engine::context::time::{Clock, JsInstant};
use boa_engine::{Context, JsResult, JsValue, NativeFunction, Source, js_string};
use ekyuma_dom::{Document, ElementBox, NodeId};
use ekyuma_net::redact_places;
use url::Url;

const SHIM: &str = include_str!("shim.js");
const ACT: &str = include_str!("act.js");
const EDITABLE: &str = include_str!("editable.js");
const ELEMENTS: &str = include_str!("elements.js");
const TREE: &str = include_str!("tree.js");
const STREAMS: &str = include_str!("streams.js");
const PLATFORM: &str = include_str!("platform.js");
const DATES: &str = include_str!("dates.js");
const REACH: &str = include_str!("reach.js");
const CUSTOM: &str = include_str!("custom.js");
const CSSOM: &str = include_str!("cssom.js");
const CLONE: &str = include_str!("clone.js");
/// Not run with the others: see `clone.js`.
const IDB: &str = include_str!("idb.js");
const CACHE: &str = include_str!("cache.js");
/// Run around the others: the first notes what the engine had, the last names what was added.
const BEFORE: &str = "globalThis.__before = Object.getOwnPropertyNames(globalThis);";
const TAGS: &str = include_str!("tags.js");
const PAGE_WORKERS: &str = include_str!("page_workers.js");
const WORKER: &str = include_str!("sw.js");

/// Limits on what one run may record, so a page cannot grow the log without bound.
const MAX_CONSOLE: usize = 200;
const MAX_ERRORS: usize = 50;
const MAX_TEXT: usize = 200;
/// Pop-ups kept from one call, and how much of each.
const MAX_DIALOGS: usize = 10;
const MAX_DIALOG_TEXT: usize = 16 * 1024;
/// An error report is cut longer than a console line: its stack is what says which function failed.
const MAX_ERROR_TEXT: usize = 800;
const MAX_SCRIPTS: usize = 1000;
// Real applications ship single bundles of several megabytes.
const MAX_SCRIPT_BYTES: usize = 8 * 1024 * 1024;
/// The most virtual time a module waits for answers before the page goes on without it.
const MAX_MODULE_WAIT_MS: u32 = 120_000;

#[derive(Debug, Clone)]
pub struct Config {
    /// The wall clock at the start of the run, from the run's inputs.
    pub epoch_ms: i64,
    /// The time zone `Date` answers in, from the run's inputs: an IANA name. One there is no zone of
    /// is UTC.
    pub time_zone: String,
    /// Seed for `Math.random`.
    pub seed: u32,
    pub user_agent: String,
    /// What `navigator.onLine` says.
    pub online: bool,
    /// What this origin's earlier pages stored.
    pub storage: Storage,
    /// The session's history: how many entries, which one this is, and the state the page left on
    /// it as JSON.
    pub history_length: u32,
    pub history_index: u32,
    pub history_state: Option<String>,
    /// The address shown before the last move through history.
    pub history_from: String,
    /// The size of the window the page is shown in.
    pub window: Window,
    /// Where the page's elements are. Without it everything measures zero.
    pub layout: Option<Layout>,
    /// Service workers and caches.
    pub service: Service,
    /// What `document.cookie` reads and writes. Without it a page has no cookies.
    pub cookies: Option<PageCookies>,
}

/// The host's cookie jar, for one page.
#[derive(Clone)]
pub struct PageCookies {
    /// The cookies a page at the address may read, as `document.cookie` writes them.
    pub read: std::rc::Rc<ReadCookies>,
    /// One write to `document.cookie`.
    pub write: std::rc::Rc<WriteCookie>,
}

/// Given the page's address and clock.
pub type ReadCookies = dyn Fn(&Url, i64) -> String;
/// Given the page's address, the line written and the clock.
pub type WriteCookie = dyn Fn(&Url, &str, i64);

impl std::fmt::Debug for PageCookies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PageCookies")
    }
}

/// Every element's box.
pub type Boxes = HashMap<NodeId, ElementBox>;

/// Lays a page out, and answers `None` when it could not be done.
pub type LayOut = dyn Fn(&Document) -> Option<Boxes>;

/// The host's way of laying a page out.
#[derive(Clone)]
pub struct Layout {
    pub lay_out: std::rc::Rc<LayOut>,
    /// Changes when the host has more to lay out with, such as a sheet it has since fetched.
    pub sheets: std::rc::Rc<dyn Fn() -> u64>,
}

impl std::fmt::Debug for Layout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Layout")
    }
}

/// The most one of the two stores carries from a page to the next, in bytes: keys, values and a
/// little for each pair. The page's own quota is 5 million characters, about 10 million bytes.
const MAX_STORE: usize = 16 * 1024 * 1024;

/// The most an origin's IndexedDB is carried as. The page is held to less (8M characters), so what
/// it stored is never dropped here unless it got round that.
const MAX_IDB: usize = 24 * 1024 * 1024;

/// The most pairs held while they are handed over, whichever store they are for.
pub(crate) const MAX_KEPT: usize = MAX_IDB;

/// Database tasks run after one call into the page, and in one page's whole life. A page that asks
/// for more from each answer is stopped, not waited for.
const MAX_TASKS_PER_CALL: usize = 20_000;
const MAX_TASKS: usize = if cfg!(test) { 3_000 } else { 100_000 };

/// What one pair counts for against [`MAX_STORE`].
fn pair_size(k: &[u16], v: &[u16]) -> usize {
    (k.len() + v.len()) * 2 + 64
}

fn take_kept() -> (Vec<(Units, Units)>, usize) {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        let st = st.as_mut().expect("state");
        (
            std::mem::take(&mut st.kept),
            std::mem::take(&mut st.kept_bytes),
        )
    })
}

/// A key or value as the page holds it: UTF-16, so half a pair comes back as it was.
pub type Units = Vec<u16>;

/// `localStorage` and `sessionStorage` of one origin, as keys and values. A page's values can hold
/// its session token, so `Debug` shows sizes.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Storage {
    pub local: Vec<(Units, Units)>,
    pub session: Vec<(Units, Units)>,
    /// IndexedDB, in the form `idb.js` writes and reads.
    pub idb: Vec<(Units, Units)>,
}

impl Storage {
    /// Bytes it holds.
    pub fn size(&self) -> usize {
        self.local
            .iter()
            .chain(&self.session)
            .chain(&self.idb)
            .map(|(k, v)| pair_size(k, v))
            .sum()
    }
}

impl fmt::Debug for Storage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Storage {{ local: {}, session: {}, idb: {} }}",
            self.local.len(),
            self.session.len(),
            self.idb.len()
        )
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            epoch_ms: 1_767_225_600_000, // 2026-01-01T00:00:00Z
            time_zone: "UTC".to_owned(),
            seed: 0x9e37_79b9,
            user_agent: "Ekyuma".to_owned(),
            online: true,
            storage: Storage::default(),
            history_length: 1,
            history_index: 0,
            history_state: None,
            history_from: String::new(),
            window: Window::default(),
            layout: None,
            service: Service::default(),
            cookies: None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ScriptError {
    /// This thread already has a runtime.
    Busy,
    Shim(String),
}

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScriptError::Busy => f.write_str("a script runtime already exists on this thread"),
            ScriptError::Shim(m) => write!(f, "could not start the script runtime: {m}"),
        }
    }
}

impl std::error::Error for ScriptError {}

/// Something a page did to the session's history without loading a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryOp {
    /// `pushState`, or a change of fragment. The address is already held to the page's origin.
    Push { url: String, state: Option<String> },
    /// `replaceState`, or `location.replace` of a fragment.
    Replace { url: String, state: Option<String> },
    /// `back`, `forward` or `go`.
    Go(i32),
}

/// The most history operations one call reports, and the most their addresses and state come to.
/// Past either, the oldest operations lose out: the newest says where the page is.
const MAX_HISTORY_OPS: usize = 100;
const MAX_HISTORY_BYTES: usize = 8 * 1024 * 1024;

/// What happened during one call. Text here came from the page: short, and untrusted.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub scripts_run: usize,
    pub errors: Vec<String>,
    /// `(level, text)`, at most 200 entries of at most 200 characters.
    pub console: Vec<(String, String)>,
    /// Things the page asked for that this engine does not do, as fixed phrases.
    pub unsupported: Vec<&'static str>,
    /// `(kind, message, accepted)` of each `alert`, `confirm` or `prompt` the page showed. The
    /// message is page text.
    pub dialogs: Vec<(&'static str, String, bool)>,
    /// The page set `location` or called `assign`/`replace`.
    pub navigation: Option<String>,
    /// `navigation` came from `location.replace`, which takes the current entry's place.
    pub replaces: bool,
    /// What the page did to its history, in order.
    pub history: Vec<HistoryOp>,
    /// Clicks the page made with `element.click()` that no listener cancelled.
    pub clicks: Vec<(NodeId, Option<NodeId>)>,
    /// Forms the page submitted with `form.submit()`.
    pub submits: Vec<NodeId>,
    /// Timers that fired.
    pub timers_fired: usize,
    /// Socket events the page was given.
    pub messages: usize,
}

impl Report {
    /// Add another call's results to this one.
    pub fn merge(&mut self, other: Report) {
        self.scripts_run += other.scripts_run;
        self.errors.extend(other.errors);
        self.console.extend(other.console);
        self.unsupported.extend(other.unsupported);
        self.dialogs.extend(other.dialogs);
        self.dialogs.truncate(MAX_DIALOGS);
        if other.navigation.is_some() {
            self.navigation = other.navigation;
            self.replaces = other.replaces;
        }
        for op in other.history {
            self.record(op);
        }
        self.clicks.extend(other.clicks);
        self.submits.extend(other.submits);
        self.timers_fired += other.timers_fired;
        self.messages += other.messages;
    }

    pub(crate) fn record(&mut self, op: HistoryOp) {
        let size = |op: &HistoryOp| match op {
            HistoryOp::Push { url, state } | HistoryOp::Replace { url, state } => {
                url.len() + state.as_ref().map_or(0, String::len)
            }
            HistoryOp::Go(_) => 0,
        };
        // A replace only changes the entry the operation before it made, so the two are one.
        let op = match (self.history.last(), op) {
            (Some(HistoryOp::Push { .. }), HistoryOp::Replace { url, state }) => {
                self.history.pop();
                HistoryOp::Push { url, state }
            }
            (Some(HistoryOp::Replace { .. }), HistoryOp::Replace { url, state }) => {
                self.history.pop();
                HistoryOp::Replace { url, state }
            }
            (_, op) => op,
        };
        let mut total: usize = self.history.iter().map(size).sum::<usize>() + size(&op);
        self.history.push(op);
        while self.history.len() > 1
            && (self.history.len() > MAX_HISTORY_OPS || total > MAX_HISTORY_BYTES)
        {
            total -= size(&self.history.remove(0));
        }
    }
}

impl State {
    /// `node` and every node under it, when a move of it may have to be noted: a script.
    /// The script that takes it in counts too.
    pub(crate) fn moved(&self, parent: NodeId, node: NodeId) -> Vec<NodeId> {
        if !self.doc.has_beside() {
            return Vec::new();
        }
        let mut all = vec![parent, node];
        all.extend(self.doc.descendants_and_templates(node));
        all.retain(|n| self.doc.tag(*n) == Some("script"));
        all
    }

    /// As in a browser, a script put into a document beside the page is used up there: it does not
    /// run either when it is moved into the page.
    pub(crate) fn started(&mut self, parent: NodeId, scripts: &[NodeId]) {
        if scripts.is_empty() || !self.doc.is_connected_beside(parent) {
            return;
        }
        // One with nothing to run is not used up: it runs once it is given something.
        let holds = |n: &NodeId| {
            self.doc.attr(*n, "src").is_some() || !self.doc.text_content(*n).is_empty()
        };
        let used: Vec<u32> = scripts.iter().filter(|n| holds(n)).map(|n| n.0).collect();
        self.no_run.extend(used);
    }

    /// What relative addresses resolve against.
    pub(crate) fn base(&self) -> Url {
        self.doc.base_url(&self.url)
    }
}

pub(crate) struct State {
    pub doc: Document,
    pub url: Url,
    pub cfg: Config,
    pub values: HashMap<u32, String>,
    pub checked: HashMap<u32, bool>,
    pub secret_fields: HashMap<u32, String>,
    /// What is in each file box.
    pub files: HashMap<u32, Vec<HeldFile>>,
    pub no_run: HashSet<u32>,
    pub pending: Vec<(u32, FetchRequest)>,
    /// Answers a slow connection has not delivered yet.
    pub held: Vec<timing::Held>,
    pub next_fetch: u32,
    pub host_calls: Vec<(u32, PageCall)>,
    pub next_host_call: u32,
    /// Set when this runtime is a service worker.
    pub worker: Option<worker::WorkerState>,
    pub ws_ops: Vec<net::WsOp>,
    pub next_ws: u32,
    pub report: Report,
    /// The modal dialogs open, the one in front last.
    pub modals: Vec<u32>,
    pub now_ms: i64,
    /// Storage pairs the shim is handing over, and their size, counted past the cap.
    pub kept: Vec<(Units, Units)>,
    pub kept_bytes: usize,
    /// The page's database has a task waiting.
    pub tasks_due: bool,
    /// Goes up when a box is ticked or a field written, which layout can see.
    pub fields: u64,
    /// Whether the page's `confirm` and `prompt` are answered yes.
    pub accept_dialogs: bool,
    /// The last layout, and what it was of: the tree, the fields and the sheets.
    pub boxes: Boxes,
    pub boxes_of: Option<(u64, u64, u64)>,
    /// Nodes laid out so far, against [`MAX_LAID`].
    pub laid: usize,
    /// Work `crypto.subtle` has done for this page (`crypto.rs`).
    pub hashed: u64,
}

/// The most layout one page may ask for, counted in nodes laid out. A layout costs something however
/// small the page, so it counts as at least [`MIN_LAID`]: 500 layouts of a small page, a hundred of
/// a very large one. Counted, not timed, so a run repeats.
const MAX_LAID: usize = 2_000_000;
const MIN_LAID: usize = 4_000;

impl State {
    /// Where `node` is, or `None` when there is no saying. A page that changes and measures for
    /// ever is told the last sizes that were worked out.
    pub(crate) fn element_box(&mut self, node: NodeId) -> Option<ElementBox> {
        let layout = self.cfg.layout.clone()?;
        let now = (self.doc.revision(), self.fields, (layout.sheets)());
        if self.boxes_of != Some(now) {
            let cost = self.doc.len().max(MIN_LAID);
            if self.laid.saturating_add(cost) > MAX_LAID {
                let why = "layout asked for too often: sizes are out of date";
                if !self.report.unsupported.contains(&why) {
                    self.report.unsupported.push(why);
                }
                // What has appeared since has no size to be out of date.
                return self.boxes.get(&node).cloned();
            }
            self.laid += cost;
            self.boxes = (layout.lay_out)(&self.as_filled_in().composed())?;
            self.boxes_of = Some(now);
        }
        // One that is not in the page, or is inside a `template`, is nowhere.
        Some(self.boxes.get(&node).cloned().unwrap_or_default())
    }

    /// The page with its fields as they are now, which the tree does not hold. A secret field is
    /// not among them: its value is never here.
    fn as_filled_in(&self) -> std::borrow::Cow<'_, Document> {
        if self.checked.is_empty() && self.values.is_empty() {
            return std::borrow::Cow::Borrowed(&self.doc);
        }
        // The copy has the same elements under the same numbers.
        let mut page = self.doc.clone();
        for (id, on) in &self.checked {
            if *on {
                page.set_attr(NodeId(*id), "checked", "");
            } else {
                page.remove_attr(NodeId(*id), "checked");
            }
        }
        // Of what is written in fields only a `select`'s choice changes a size: the engine draws
        // a text box and a text area the same whatever they hold.
        for (id, value) in &self.values {
            let id = NodeId(*id);
            if value == UNSET || self.doc.tag(id) != Some("select") {
                continue;
            }
            for option in self.doc.descendants(id) {
                if self.doc.tag(option) != Some("option") {
                    continue;
                }
                let is = self.doc.attr(option, "value").map_or_else(
                    || self.doc.text_content(option).trim().to_owned(),
                    str::to_owned,
                );
                if is == *value {
                    page.set_attr(option, "selected", "");
                } else {
                    page.remove_attr(option, "selected");
                }
            }
        }
        std::borrow::Cow::Owned(page)
    }
}

thread_local! {
    pub(crate) static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

struct VirtualClock;

impl Clock for VirtualClock {
    fn now(&self) -> JsInstant {
        JsInstant::new(0, 0)
    }

    fn system_time_millis(&self) -> i64 {
        STATE.with(|s| {
            s.borrow()
                .as_ref()
                .map_or(0, |st| st.cfg.epoch_ms + st.now_ms)
        })
    }
}

/// What a field's value is after `form.reset()`: nothing written, so the page's own shows.
pub const UNSET: &str = "\u{0}unset";

/// What fields hold, as scripts and the agent left them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FieldState {
    pub text: Vec<(NodeId, String)>,
    pub checked: Vec<(NodeId, bool)>,
}

pub struct ScriptRuntime {
    ctx: Context,
    executed: HashSet<u32>,
    modules: std::rc::Rc<modules::PageModules>,
    hooks: std::rc::Rc<hooks::RejectionTracker>,
    /// Database tasks run so far, against [`MAX_TASKS`].
    tasks_run: usize,
}

/// A key name as a JavaScript string. Every character is written as an escape, so nothing in it
/// can end the string.
/// What came of typing into an editable box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    /// Typed, or the page did the edit itself.
    Done,
    /// The page took the box away, or stopped it being editable.
    Gone,
    /// The cursor is in something else now.
    FocusMoved,
    /// The page made the engine's own script fail.
    Broke,
}

fn js_string_literal(s: &str) -> String {
    let body: String = s.encode_utf16().map(|u| format!("\\u{u:04x}")).collect();
    format!("'{body}'")
}

// The addresses in a stack are masked before the cut, so that half an address cannot slip through.
fn clip(s: &str) -> String {
    redact_places(s).chars().take(MAX_TEXT).collect()
}

fn clip_error(s: &str) -> String {
    redact_places(s).chars().take(MAX_ERROR_TEXT).collect()
}

impl ScriptRuntime {
    /// Start a runtime over `doc`. The page's own scripts do not run until [`run_page_scripts`].
    ///
    /// [`run_page_scripts`]: ScriptRuntime::run_page_scripts
    pub fn new(doc: Document, url: Url, cfg: Config) -> Result<Self, ScriptError> {
        let busy = STATE.with(|s| s.borrow().is_some());
        if busy {
            return Err(ScriptError::Busy);
        }
        let no_run = HashSet::new();
        let zone = zone::named(&cfg.time_zone);
        let worker = cfg.service.worker.as_ref().map(|w| worker::WorkerState {
            script: w.script.clone(),
            scope: w.scope.clone(),
            ..Default::default()
        });
        let last = if worker.is_some() {
            WORKER
        } else {
            PAGE_WORKERS
        };
        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                doc,
                url,
                cfg,
                values: HashMap::new(),
                checked: HashMap::new(),
                accept_dialogs: false,
                secret_fields: HashMap::new(),
                files: HashMap::new(),
                no_run,
                pending: Vec::new(),
                held: Vec::new(),
                next_fetch: 1,
                host_calls: Vec::new(),
                next_host_call: 0,
                worker,
                ws_ops: Vec::new(),
                next_ws: 1,
                report: Report::default(),
                modals: Vec::new(),
                now_ms: 0,
                kept: Vec::new(),
                kept_bytes: 0,
                tasks_due: false,
                fields: 0,
                boxes: HashMap::new(),
                boxes_of: None,
                laid: 0,
                hashed: 0,
            });
        });
        let modules = std::rc::Rc::new(modules::PageModules::default());
        let hooks = std::rc::Rc::new(hooks::RejectionTracker::in_zone(
            zone.map_or(jiff::tz::TimeZone::UTC, |(_, z)| z),
        ));
        let built = Context::builder()
            .clock(std::rc::Rc::new(VirtualClock))
            .module_loader(modules.clone())
            .host_hooks(hooks.clone())
            .build();
        let mut ctx = match built {
            Ok(c) => c,
            Err(e) => {
                STATE.with(|s| *s.borrow_mut() = None);
                return Err(ScriptError::Shim(e.to_string()));
            }
        };
        {
            let limits = ctx.runtime_limits_mut();
            limits.set_loop_iteration_limit(5_000_000);
            limits.set_recursion_limit(256);
        }
        let mut rt = ScriptRuntime {
            ctx,
            executed: HashSet::new(),
            modules,
            hooks,
            tasks_run: 0,
        };
        let setup = rt
            .ctx
            .register_global_builtin_callable(
                js_string!("__ek"),
                1,
                NativeFunction::from_fn_ptr(host::call),
            )
            .map_err(|e| e.to_string())
            .and_then(|()| {
                rt.ctx
                    .eval(Source::from_bytes(BEFORE))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(SHIM)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(ELEMENTS)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(TREE)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(STREAMS)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(PLATFORM)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(DATES)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(CUSTOM)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(CSSOM)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(ACT)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(REACH)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(EDITABLE)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(CLONE)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(CACHE)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(TAGS)))
                    .and_then(|_| rt.ctx.eval(Source::from_bytes(last)))
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            });
        if let Err(m) = setup {
            return Err(ScriptError::Shim(m));
        }
        Ok(rt)
    }

    /// Fields whose value is a secret. A script reads each as its placeholder, an opaque string the
    /// host later replaces with the real value, only on a request it has checked. The real value is
    /// never in this crate.
    pub fn set_secret_fields(&mut self, fields: impl IntoIterator<Item = (NodeId, String)>) {
        STATE.with(|s| {
            if let Some(st) = s.borrow_mut().as_mut() {
                st.secret_fields = fields.into_iter().map(|(n, t)| (n.0, t)).collect();
            }
        });
    }

    /// The values the agent typed, so a script reading `input.value` sees them.
    pub fn set_values(
        &mut self,
        values: impl IntoIterator<Item = (NodeId, String)>,
        checked: impl IntoIterator<Item = (NodeId, bool)>,
    ) {
        STATE.with(|s| {
            if let Some(st) = s.borrow_mut().as_mut() {
                let values = values.into_iter().map(|(n, v)| (n.0, v)).collect();
                let checked = checked.into_iter().map(|(n, v)| (n.0, v)).collect();
                if st.values != values || st.checked != checked {
                    st.values = values;
                    st.checked = checked;
                    st.fields += 1;
                }
            }
        });
    }

    /// What the agent put in the file boxes, so a script reading `input.files` sees it.
    pub fn set_files(&mut self, files: impl IntoIterator<Item = (NodeId, Vec<HeldFile>)>) {
        STATE.with(|s| {
            if let Some(st) = s.borrow_mut().as_mut() {
                st.files = files.into_iter().map(|(n, f)| (n.0, f)).collect();
            }
        });
    }

    /// Values and checked states as scripts left them, for the session to keep. A value of
    /// [`UNSET`] says the field was reset.
    pub fn values(&self) -> FieldState {
        STATE.with(|s| {
            let b = s.borrow();
            let st = b.as_ref().expect("a runtime owns the state");
            FieldState {
                text: st
                    .values
                    .iter()
                    .map(|(k, v)| (NodeId(*k), v.clone()))
                    .collect(),
                checked: st.checked.iter().map(|(k, v)| (NodeId(*k), *v)).collect(),
            }
        })
    }

    /// The modal dialog in front, which is all a person can use while it is open.
    pub fn modal(&self) -> Option<NodeId> {
        STATE.with(|s| {
            let b = s.borrow();
            let st = b.as_ref()?;
            let root = st.doc.root();
            st.modals.iter().rev().map(|m| NodeId(*m)).find(|m| {
                let mut at = *m;
                while let Some(up) = st.doc.parent(at).or_else(|| st.doc.shadow_host(at)) {
                    at = up;
                }
                at == root && st.doc.attr(*m, "open").is_some()
            })
        })
    }

    pub fn with_document<T>(&self, f: impl FnOnce(&Document) -> T) -> T {
        STATE.with(|s| f(&s.borrow().as_ref().expect("a runtime owns the state").doc))
    }

    /// Give the document back, dropping the runtime.
    pub fn into_document(self) -> Document {
        STATE.with(|s| s.borrow_mut().take().expect("a runtime owns the state").doc)
    }

    /// Rejections nobody handled become errors in the report, as a browser's console would show.
    fn collect_rejections(&mut self) {
        for text in self.hooks.drain(&mut self.ctx) {
            // A failure the host already reported (a module that did not load) is not repeated.
            let head = clip_error(text.split(" | ").next().unwrap_or(&text));
            let seen = STATE.with(|s| {
                s.borrow()
                    .as_ref()
                    .is_some_and(|b| b.report.errors.contains(&head))
            });
            if !seen {
                self.note_error(&format!("unhandled rejection: {}", clip_error(&text)));
            }
        }
    }

    fn take_report(&mut self) -> Report {
        self.collect_rejections();
        STATE.with(|s| std::mem::take(&mut s.borrow_mut().as_mut().expect("state").report))
    }

    fn eval(&mut self, code: &str) -> Option<JsValue> {
        let out = self.ctx.eval(Source::from_bytes(code));
        self.evaluated(out)
    }

    /// One of the page's own scripts, known by its address so that a stack says which file threw.
    /// The address is cut before its query, which can carry a token.
    fn eval_page_script(&mut self, code: &str, mut address: Url) {
        address.set_query(None);
        address.set_fragment(None);
        let source = Source::from_bytes(code).with_path(Path::new(address.as_str()));
        let out = self.ctx.eval(source);
        // A script that threw is also `window`'s to hear about, as a browser tells it.
        let thrown = out
            .as_ref()
            .err()
            .and_then(|e| e.clone().into_opaque(&mut self.ctx).ok());
        self.evaluated(out);
        if let Some(value) = thrown {
            self.call_api("uncaught", &[value]);
            self.run_jobs();
        }
    }

    fn evaluated(&mut self, result: JsResult<JsValue>) -> Option<JsValue> {
        let out = match result {
            Ok(v) => Some(v),
            Err(e) => {
                self.note_error(&clip_error(&e.to_string()));
                None
            }
        };
        self.run_jobs();
        self.run_tasks();
        out
    }

    fn run_jobs(&mut self) {
        if let Err(e) = self.ctx.run_jobs() {
            self.note_error(&clip_error(&e.to_string()));
        }
    }

    /// The database's tasks, one at a time with the promise jobs drained after each, as a browser
    /// does, so a transaction is still usable after an `await` on one of its requests.
    fn run_tasks(&mut self) {
        for _ in 0..MAX_TASKS_PER_CALL {
            let due = STATE.with(|s| {
                s.borrow_mut()
                    .as_mut()
                    .is_some_and(|b| std::mem::take(&mut b.tasks_due))
            });
            if !due {
                return;
            }
            if self.tasks_run >= MAX_TASKS {
                if self.tasks_run == MAX_TASKS {
                    self.tasks_run += 1;
                    self.note_error("IndexedDB: the page asked for more work than a page may");
                }
                return;
            }
            self.tasks_run += 1;
            if let Err(e) = self.ctx.eval(Source::from_bytes("__ek.task()")) {
                self.note_error(&clip_error(&e.to_string()));
            }
            self.run_jobs();
        }
    }

    fn next_script(&self) -> Option<NodeId> {
        STATE.with(|s| {
            let b = s.borrow();
            let st = b.as_ref().expect("state");
            st.doc
                .elements_by_tag("script")
                .into_iter()
                .find(|n| !self.executed.contains(&n.0) && !st.no_run.contains(&n.0))
        })
    }

    /// Run every script in the page, in order, including ones added by earlier scripts, then fire
    /// `DOMContentLoaded` and `load`. `fetch` gets an absolute URL and returns the script text; it
    /// is where the policy door sits.
    pub fn run_page_scripts(&mut self, net: &mut dyn Net) -> Report {
        // Scripts already in the page when it parsed (innerHTML-made ones are marked off by the host).
        let mut total = 0;
        let mut module_queue: Vec<NodeId> = Vec::new();
        while let Some(id) = self.next_script() {
            self.executed.insert(id.0);
            total += 1;
            if total > MAX_SCRIPTS {
                self.note_unsupported("more than 1000 scripts");
                break;
            }
            let (ty, src, nomodule, inline) = STATE.with(|s| {
                let b = s.borrow();
                let st = b.as_ref().expect("state");
                let d = &st.doc;
                (
                    d.attr(id, "type").unwrap_or("").trim().to_ascii_lowercase(),
                    d.attr(id, "src").map(|u| st.base().join(u.trim())),
                    d.attr(id, "nomodule").is_some(),
                    d.text_content(id),
                )
            });
            if nomodule {
                continue;
            }
            match ty.as_str() {
                ""
                | "text/javascript"
                | "application/javascript"
                | "text/ecmascript"
                | "application/ecmascript" => {}
                "module" => {
                    module_queue.push(id);
                    continue;
                }
                _ => continue,
            }
            let (mode, credentials) = STATE.with(|s| {
                let b = s.borrow();
                let st = b.as_ref().expect("state");
                match st.doc.attr(id, "crossorigin") {
                    None => ("no-cors", "include"),
                    named => ("cors", cors_credentials(named)),
                }
            });
            let address = match &src {
                Some(Ok(u)) => u.clone(),
                _ => self.url(),
            };
            let code = match src {
                Some(Ok(u)) => match net.fetch(FetchRequest {
                    destination: "script",
                    mode,
                    credentials,
                    redirect: "follow",
                    cache: "default",
                    method: "GET".to_owned(),
                    url: u.to_string(),
                    headers: Vec::new(),
                    body: None,
                    form: None,
                }) {
                    Ok(r) if !(200..300).contains(&r.status) => {
                        self.note_error(&format!(
                            "a script could not be loaded: status {}",
                            r.status
                        ));
                        continue;
                    }
                    Ok(r) if r.body.len() <= MAX_SCRIPT_BYTES => r.body,
                    Ok(_) => {
                        self.note_error("a script is larger than 8 MB");
                        continue;
                    }
                    Err(e) => {
                        self.note_error(&format!("a script could not be loaded: {e}"));
                        continue;
                    }
                },
                Some(Err(_)) => {
                    self.note_error("a script has an unusable address");
                    continue;
                }
                None => inline,
            };
            self.eval(&format!("__ek.setScript({})", id.0));
            self.eval_page_script(&code, address);
            self.pump(net);
            self.eval("__ek.setScript(-1)");
            STATE.with(|s| s.borrow_mut().as_mut().expect("state").report.scripts_run += 1);
        }
        if !module_queue.is_empty() {
            self.preload_hinted_modules(net);
        }
        for id in module_queue {
            self.run_module_script(id, net);
        }
        self.eval("__ek.lifecycle()");
        self.pump(net);
        self.take_report()
    }

    /// The modules fetched ahead that the page has not imported: the parts it loads only when it
    /// needs them, which a browser would not have asked for yet.
    pub fn unimported_modules(&self) -> Vec<String> {
        self.modules.unused()
    }

    /// `<link rel="modulepreload" href=...>`: the page names the modules it is about to need, which
    /// is the one place a router's lazy route chunk (behind a long table of dynamic imports that
    /// are not fetched ahead) is spelled out. Each one is fetched with the static graph under it.
    fn preload_hinted_modules(&mut self, net: &mut dyn Net) {
        let hrefs: Vec<(String, &'static str)> = STATE.with(|s| {
            let b = s.borrow();
            let st = b.as_ref().expect("state");
            let base = st.base();
            st.doc
                .elements_by_tag("link")
                .into_iter()
                .filter(|n| {
                    st.doc.attr(*n, "rel").is_some_and(|r| {
                        r.split_whitespace()
                            .any(|t| t.eq_ignore_ascii_case("modulepreload"))
                    })
                })
                .filter_map(|n| {
                    let url = base.join(st.doc.attr(n, "href")?.trim()).ok()?;
                    let credentials = cors_credentials(st.doc.attr(n, "crossorigin"));
                    Some((url.to_string(), credentials))
                })
                .collect()
        });
        let mut errors = Vec::new();
        modules::preload_hints(&self.modules, &hrefs, net, &mut errors);
        for e in errors {
            self.note_error(&e);
        }
    }

    /// A `<script type=module>`: fetch it and everything it can import, then evaluate it. Modules run
    /// after the page's classic scripts, in order, before `DOMContentLoaded`.
    fn run_module_script(&mut self, id: NodeId, net: &mut dyn Net) {
        let (src, inline, page_url, credentials) = STATE.with(|s| {
            let b = s.borrow();
            let st = b.as_ref().expect("state");
            (
                st.doc.attr(id, "src").map(|u| st.base().join(u.trim())),
                st.doc.text_content(id),
                st.base().to_string(),
                cors_credentials(st.doc.attr(id, "crossorigin")),
            )
        });
        let (key, source) = match src {
            Some(Ok(u)) => match net.fetch(FetchRequest {
                destination: "script",
                mode: "cors",
                credentials,
                redirect: "follow",
                cache: "default",
                method: "GET".to_owned(),
                url: u.to_string(),
                headers: Vec::new(),
                body: None,
                form: None,
            }) {
                Ok(r)
                    if (200..300).contains(&r.status)
                        && r.body.len() <= modules::MAX_MODULE_BYTES =>
                {
                    let mut k = u;
                    k.set_fragment(None);
                    (k.to_string(), r.body)
                }
                Ok(r) => {
                    self.note_error(&format!(
                        "a module could not be loaded: status {}",
                        r.status
                    ));
                    return;
                }
                Err(e) => {
                    self.note_error(&format!("a module could not be loaded: {e}"));
                    return;
                }
            },
            Some(Err(_)) => {
                self.note_error("a module has an unusable address");
                return;
            }
            None => (format!("{page_url}#inline-module-{}", id.0), inline),
        };
        self.modules.insert(&key, source.clone());
        let mut errors = Vec::new();
        modules::prefetch(&self.modules, &key, &source, credentials, net, &mut errors);
        for e in errors {
            self.note_error(&e);
        }
        let module = match self.modules.module_at(&key, &mut self.ctx) {
            Ok(m) => m,
            Err(e) => {
                self.note_error(&clip_error(&e.to_string()));
                return;
            }
        };
        self.eval(&format!("__ek.setScript({})", id.0));
        let promise = module.load_link_evaluate(&mut self.ctx);
        self.pump(net);
        let mut waited = 0;
        while matches!(
            promise.state(),
            boa_engine::builtins::promise::PromiseState::Pending
        ) && waited < MAX_MODULE_WAIT_MS
            && let Some(due) = self.next_answer()
        {
            let step = due.clamp(1, MAX_MODULE_WAIT_MS - waited);
            let report = self.advance(step, net);
            STATE.with(|s| {
                if let Some(b) = s.borrow_mut().as_mut() {
                    b.report.merge(report);
                }
            });
            waited += step;
        }
        self.eval("__ek.setScript(-1)");
        match promise.state() {
            boa_engine::builtins::promise::PromiseState::Rejected(v) => {
                let text = v
                    .to_string(&mut self.ctx)
                    .map(|s| s.to_std_string_escaped())
                    .unwrap_or_else(|_| "a module failed".to_owned());
                self.note_error(&clip_error(&text));
            }
            // A page whose start-up never settles looks the same as one that did nothing, so say so.
            boa_engine::builtins::promise::PromiseState::Pending => {
                self.note_error("a module had not finished running when the page was read (an import or a top-level await that was still waiting)");
            }
            boa_engine::builtins::promise::PromiseState::Fulfilled(_) => {}
        }
        STATE.with(|s| s.borrow_mut().as_mut().expect("state").report.scripts_run += 1);
    }

    fn note_unsupported(&mut self, what: &'static str) {
        STATE.with(|s| {
            let mut b = s.borrow_mut();
            let r = &mut b.as_mut().expect("state").report;
            if !r.unsupported.contains(&what) {
                r.unsupported.push(what);
            }
        });
    }

    fn note_error(&mut self, what: &str) {
        STATE.with(|s| {
            let mut b = s.borrow_mut();
            let r = &mut b.as_mut().expect("state").report;
            if r.errors.len() < MAX_ERRORS {
                r.errors.push(what.to_owned());
            }
        });
    }

    /// Send a click to a node the way a pointer does. Returns whether a listener cancelled the
    /// default action; the caller does the default (follow the link, submit) when it did not.
    pub fn click(&mut self, id: NodeId, net: &mut dyn Net) -> (bool, Report) {
        let v = self.eval(&format!("__ek.click({})", id.0));
        self.pump(net);
        let prevented = v.is_some_and(|v| v.to_boolean());
        (prevented, self.take_report())
    }

    /// A click made with the keyboard: `click` without the mouse events before it.
    pub fn click_by_key(&mut self, id: NodeId, net: &mut dyn Net) -> (bool, Report) {
        let v = self.eval(&format!("__ek.keyClick({})", id.0));
        self.pump(net);
        let prevented = v.is_some_and(|v| v.to_boolean());
        (prevented, self.take_report())
    }

    /// Give a field the focus, ahead of writing into it.
    pub fn focus(&mut self, id: NodeId, net: &mut dyn Net) -> Report {
        self.eval(&format!("__ek.focusField({})", id.0));
        self.pump(net);
        self.take_report()
    }

    /// Select all that an editable box holds, ahead of typing over it. The page hears of the
    /// selection when its timers next run.
    pub fn select_editable(&mut self, id: NodeId, net: &mut dyn Net) -> Report {
        self.eval(&format!("__ek.selectEditable({})", id.0));
        self.pump(net);
        self.take_report()
    }

    /// Type `text` over what an editable box holds.
    pub fn type_editable(&mut self, id: NodeId, text: &str, net: &mut dyn Net) -> (Typed, Report) {
        // Split here: the engine's splitting of a long string takes time with the square of it,
        // and a page can put its own `split` in the way.
        let unix = text.replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<String> = unix.split('\n').map(js_string_literal).collect();
        let v = self.eval(&format!(
            "__ek.typeEditable({}, {}, [{}])",
            id.0,
            js_string_literal(text),
            lines.join(",")
        ));
        self.pump(net);
        let typed = match v.and_then(|v| v.as_number()) {
            Some(0.0) => Typed::Done,
            Some(1.0) => Typed::Gone,
            Some(2.0) => Typed::FocusMoved,
            _ => Typed::Broke,
        };
        (typed, self.take_report())
    }

    /// Press a key on a node. Returns whether the page dealt with it; the caller does the key's
    /// default (send the form, press the button) when it did not.
    pub fn key(&mut self, id: NodeId, key: &str, net: &mut dyn Net) -> (bool, Report) {
        let v = self.eval(&format!("__ek.key({}, {})", id.0, js_string_literal(key)));
        self.pump(net);
        let prevented = v.is_some_and(|v| v.to_boolean());
        (prevented, self.take_report())
    }

    /// Answer the page's `confirm` and `prompt` with yes from now on, or with no (the default).
    pub fn set_accept_dialogs(&mut self, accept: bool) {
        STATE.with(|s| {
            if let Some(st) = s.borrow_mut().as_mut() {
                st.accept_dialogs = accept;
            }
        });
    }

    /// Tell the page its form is about to be sent. Returns whether a listener cancelled it; the
    /// caller sends the form when it did not.
    pub fn submit(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
        net: &mut dyn Net,
    ) -> (bool, Report) {
        let by = submitter.map_or(-1, |s| i64::from(s.0));
        let v = self.eval(&format!("__ek.submitForm({}, {by})", form.0));
        self.pump(net);
        let prevented = v.is_some_and(|v| v.to_boolean());
        (prevented, self.take_report())
    }

    /// Tell the page a field changed (`input` and `change` events), after the agent typed.
    pub fn changed(&mut self, id: NodeId, net: &mut dyn Net) -> Report {
        self.eval(&format!("__ek.fireInput({})", id.0));
        self.pump(net);
        self.take_report()
    }

    /// The connection went or came back: `navigator.onLine` changes and the window is told.
    pub fn set_online(&mut self, online: bool, net: &mut dyn Net) -> Report {
        let lost_some = !online && self.lose_answers();
        self.eval(&format!("__ek.setOnline({online})"));
        // What was lost fails now, before anything else the page does.
        let lost = if lost_some {
            self.advance(0, net)
        } else {
            Report::default()
        };
        self.pump(net);
        let mut r = self.take_report();
        r.merge(lost);
        r
    }

    /// The window changed size, as when a phone is turned: what the page is told of it follows,
    /// its media queries are asked again and it hears `resize`.
    pub fn resize(&mut self, window: Window, net: &mut dyn Net) -> Report {
        STATE.with(|s| {
            if let Some(st) = s.borrow_mut().as_mut() {
                st.cfg.window = window;
                st.boxes_of = None;
            }
        });
        self.eval("__ek.resize()");
        self.pump(net);
        self.take_report()
    }

    /// The session moved to another entry of this same document: show its address and state, and
    /// tell the page with `popstate`, and `hashchange` when the fragment differs.
    pub fn traverse(
        &mut self,
        url: Url,
        length: u32,
        index: u32,
        state: Option<String>,
        net: &mut dyn Net,
    ) -> Report {
        STATE.with(|s| {
            if let Some(st) = s.borrow_mut().as_mut() {
                st.cfg.history_from = std::mem::replace(&mut st.url, url).to_string();
                st.cfg.history_length = length;
                st.cfg.history_index = index;
                st.cfg.history_state = state;
            }
        });
        self.eval("__ek.traversed()");
        self.pump(net);
        self.take_report()
    }

    /// The address the page shows.
    pub fn url(&self) -> Url {
        STATE.with(|s| {
            s.borrow()
                .as_ref()
                .expect("a runtime owns the state")
                .url
                .clone()
        })
    }

    /// What the page leaves stored, for the next page of its origin. A store past the cap comes
    /// out empty: old values would be worse than none, as a token the page removed would be back.
    pub fn storage(&mut self) -> Storage {
        let mut read = |kind: &str, cap: usize| {
            take_kept();
            self.eval(&format!("__ek.dumpStorage('{kind}')"));
            let (kept, size) = take_kept();
            if size <= cap { kept } else { Vec::new() }
        };
        Storage {
            local: read("local", MAX_STORE),
            session: read("session", MAX_STORE),
            idb: read("idb", MAX_IDB),
        }
    }

    /// What `Date.now()` answers in the page now.
    pub fn date_now_ms(&self) -> i64 {
        VirtualClock.system_time_millis()
    }

    pub(crate) fn array(&mut self, items: Vec<JsValue>) -> JsValue {
        boa_engine::object::builtins::JsArray::from_iter(items, &mut self.ctx).into()
    }

    /// Elements the page listens to for a click or a press, however it asked. Only a hint: what it
    /// names came from the page.
    pub fn clickable(&mut self) -> Vec<NodeId> {
        let list = self
            .ctx
            .eval(Source::from_bytes("__ek.clickable()"))
            .ok()
            .and_then(|v| v.as_string())
            .map(|s| s.to_std_string_escaped())
            .unwrap_or_default();
        STATE.with(|s| {
            let state = s.borrow();
            let Some(state) = state.as_ref() else {
                return Vec::new();
            };
            list.split(',')
                .filter_map(|n| n.parse().ok().map(NodeId))
                .filter(|n| (n.0 as usize) < state.doc.len() && state.doc.element(*n).is_some())
                .collect()
        })
    }
}

impl Drop for ScriptRuntime {
    fn drop(&mut self) {
        STATE.with(|s| *s.borrow_mut() = None);
    }
}

/// Free what the runtimes that have been dropped on this thread held. The engine collects only when
/// enough has been allocated since it last did, so without this a page that was left can still be
/// there while the next one is built, and the most a lane ever holds goes by chance.
pub fn collect_garbage() {
    boa_engine::gc::force_collect();
}

/// Whether a `crossorigin` attribute asks for cookies to go to another origin, too.
fn cors_credentials(attribute: Option<&str>) -> &'static str {
    match attribute {
        Some(v) if v.eq_ignore_ascii_case("use-credentials") => "include",
        _ => "same-origin",
    }
}

#[cfg(test)]
mod tests;
