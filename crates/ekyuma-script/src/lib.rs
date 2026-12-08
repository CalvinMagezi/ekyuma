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

mod host;
mod net;

pub use net::{FetchRequest, FetchResponse, Net};

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;

use boa_engine::context::time::{Clock, JsInstant};
use boa_engine::{Context, JsValue, NativeFunction, Source, js_string};
use ekyuma_dom::{Document, NodeId};
use url::Url;

const SHIM: &str = include_str!("shim.js");

/// Limits on what one run may record, so a page cannot grow the log without bound.
const MAX_CONSOLE: usize = 200;
const MAX_ERRORS: usize = 50;
const MAX_TEXT: usize = 200;
const MAX_SCRIPTS: usize = 1000;
const MAX_SCRIPT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Config {
    /// The wall clock at the start of the run, from the run's inputs.
    pub epoch_ms: i64,
    /// Seed for `Math.random`.
    pub seed: u32,
    pub user_agent: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            epoch_ms: 1_767_225_600_000, // 2026-01-01T00:00:00Z
            seed: 0x9e37_79b9,
            user_agent: "Ekyuma".to_owned(),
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

/// What happened during one call. Text here came from the page: short, and untrusted.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub scripts_run: usize,
    pub errors: Vec<String>,
    /// `(level, text)`, at most 200 entries of at most 200 characters.
    pub console: Vec<(String, String)>,
    /// Things the page asked for that this engine does not do, as fixed phrases.
    pub unsupported: Vec<&'static str>,
    /// The page set `location` or called `assign`/`replace`.
    pub navigation: Option<String>,
    /// Clicks the page made with `element.click()` that no listener cancelled.
    pub clicks: Vec<NodeId>,
    /// Forms the page submitted with `form.submit()`.
    pub submits: Vec<NodeId>,
    /// Timers that fired.
    pub timers_fired: usize,
}

impl Report {
    /// Add another call's results to this one.
    pub fn merge(&mut self, other: Report) {
        self.scripts_run += other.scripts_run;
        self.errors.extend(other.errors);
        self.console.extend(other.console);
        self.unsupported.extend(other.unsupported);
        self.navigation = other.navigation.or(self.navigation.take());
        self.clicks.extend(other.clicks);
        self.submits.extend(other.submits);
        self.timers_fired += other.timers_fired;
    }
}

pub(crate) struct State {
    pub doc: Document,
    pub url: Url,
    pub cfg: Config,
    pub values: HashMap<u32, String>,
    pub checked: HashMap<u32, bool>,
    pub secret_fields: HashMap<u32, String>,
    pub no_run: HashSet<u32>,
    pub pending: Vec<(u32, FetchRequest)>,
    pub next_fetch: u32,
    pub report: Report,
    pub now_ms: i64,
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

/// What fields hold, as scripts and the agent left them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FieldState {
    pub text: Vec<(NodeId, String)>,
    pub checked: Vec<(NodeId, bool)>,
}

pub struct ScriptRuntime {
    ctx: Context,
    executed: HashSet<u32>,
}

fn clip(s: &str) -> String {
    s.chars().take(MAX_TEXT).collect()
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
        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                doc,
                url,
                cfg,
                values: HashMap::new(),
                checked: HashMap::new(),
                secret_fields: HashMap::new(),
                no_run,
                pending: Vec::new(),
                next_fetch: 1,
                report: Report::default(),
                now_ms: 0,
            });
        });
        let built = Context::builder()
            .clock(std::rc::Rc::new(VirtualClock))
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
                    .eval(Source::from_bytes(SHIM))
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
                st.values = values.into_iter().map(|(n, v)| (n.0, v)).collect();
                st.checked = checked.into_iter().map(|(n, v)| (n.0, v)).collect();
            }
        });
    }

    /// Values and checked states as scripts left them, for the session to keep.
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

    pub fn with_document<T>(&self, f: impl FnOnce(&Document) -> T) -> T {
        STATE.with(|s| f(&s.borrow().as_ref().expect("a runtime owns the state").doc))
    }

    /// Give the document back, dropping the runtime.
    pub fn into_document(self) -> Document {
        STATE.with(|s| s.borrow_mut().take().expect("a runtime owns the state").doc)
    }

    fn take_report(&mut self) -> Report {
        STATE.with(|s| std::mem::take(&mut s.borrow_mut().as_mut().expect("state").report))
    }

    fn eval(&mut self, code: &str) -> Option<JsValue> {
        let out = match self.ctx.eval(Source::from_bytes(code)) {
            Ok(v) => Some(v),
            Err(e) => {
                let m = clip(&e.to_string());
                STATE.with(|s| {
                    let mut b = s.borrow_mut();
                    let r = &mut b.as_mut().expect("state").report;
                    if r.errors.len() < MAX_ERRORS {
                        r.errors.push(m);
                    }
                });
                None
            }
        };
        if let Err(e) = self.ctx.run_jobs() {
            let m = clip(&e.to_string());
            STATE.with(|s| {
                let mut b = s.borrow_mut();
                let r = &mut b.as_mut().expect("state").report;
                if r.errors.len() < MAX_ERRORS {
                    r.errors.push(m);
                }
            });
        }
        out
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
                    d.attr(id, "src").map(|u| st.url.join(u.trim())),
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
                    self.note_unsupported("module scripts");
                    continue;
                }
                _ => continue,
            }
            let code = match src {
                Some(Ok(u)) => match net.fetch(FetchRequest {
                    method: "GET".to_owned(),
                    url: u.to_string(),
                    headers: Vec::new(),
                    body: None,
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
                        self.note_error("a script is larger than 2 MB");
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
            self.eval(&code);
            self.pump(net);
            self.eval("__ek.setScript(-1)");
            STATE.with(|s| s.borrow_mut().as_mut().expect("state").report.scripts_run += 1);
        }
        self.eval("__ek.lifecycle()");
        self.pump(net);
        self.take_report()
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

    /// Tell the page a field changed (`input` and `change` events), after the agent typed.
    pub fn changed(&mut self, id: NodeId, net: &mut dyn Net) -> Report {
        self.eval(&format!("__ek.fireInput({})", id.0));
        self.pump(net);
        self.take_report()
    }

    /// Move the virtual clock forward and run the timers that come due.
    pub fn advance(&mut self, ms: u32, net: &mut dyn Net) -> Report {
        STATE.with(|s| s.borrow_mut().as_mut().expect("state").now_ms += i64::from(ms));
        let fired = self
            .eval(&format!("__ek.advance({ms})"))
            .and_then(|v| v.as_number())
            .unwrap_or(0.0);
        self.pump(net);
        let mut r = self.take_report();
        r.timers_fired += fired as usize;
        r
    }

    /// Whether timers are waiting.
    pub fn timers_pending(&mut self) -> bool {
        self.eval("__ek.pending()")
            .and_then(|v| v.as_number())
            .is_some_and(|n| n > 0.0)
    }

    /// Run timers until none are due within `budget_ms` of virtual time, in steps, so a page that
    /// settles after a few timeouts is settled when the agent looks.
    pub fn settle(&mut self, budget_ms: u32, net: &mut dyn Net) -> Report {
        let mut all = Report::default();
        let mut spent = 0;
        while spent < budget_ms && self.timers_pending() {
            let step = 50.min(budget_ms - spent);
            all.merge(self.advance(step, net));
            spent += step;
        }
        all
    }
}

impl Drop for ScriptRuntime {
    fn drop(&mut self) {
        STATE.with(|s| *s.borrow_mut() = None);
    }
}

#[cfg(test)]
mod tests;
