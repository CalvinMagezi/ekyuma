use std::cell::{Cell, Ref, RefCell};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

use ekyuma_connect::{Clock, Connector, FetchError, Method, Request};
use ekyuma_core::{Event, EventLog, Secret, one_line, scrub_all, scrub_cut};
use ekyuma_dom::{LoadError, NodeId, Page, is_html, load_reply, page_of};
use ekyuma_net::{Door, LinkDown, Network, Origin, Resolve, display_url};
use ekyuma_script::{ScriptRuntime, Storage};
use ekyuma_snapshot::{
    Diff, Overrides, RefError, Snapshot, Value, View, diff, full, is_disabled, snapshot, view,
};
use url::Url;

use crate::cookies::{Asking, CookieJar, Lane};
use crate::form::{self, FieldValue};
use crate::profile::Profile;
use crate::upload::{MAX_UPLOAD_BYTES, Upload};
use uploads::Part;
pub use window::{MAX_WIDTHS, Window};

/// What an agent can ask for. Things are named by snapshot references, secrets by profile and label.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Click {
        reference: String,
    },
    Fill {
        reference: String,
        text: String,
    },
    /// Type a labelled secret from a profile. The value never passes through the caller.
    FillSecret {
        reference: String,
        profile: String,
        secret: String,
    },
    Select {
        reference: String,
        option: String,
    },
    Check {
        reference: String,
        checked: bool,
    },
    /// Put the lane's files, by their labels, into a file box.
    Attach {
        reference: String,
        files: Vec<String>,
    },
    /// One key: a name such as `Enter` or `Escape`, or a single character.
    Press {
        reference: String,
        key: String,
    },
    Submit {
        reference: String,
    },
    Back,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub navigated: bool,
    pub status: Option<u16>,
    /// The page URL in display form.
    pub url: String,
}

/// A pop-up the page showed with `alert`, `confirm` or `prompt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    pub kind: &'static str,
    /// Page text, with secrets scrubbed out.
    pub message: String,
    /// Whether it was answered yes. Always false for an alert, which asks nothing.
    pub accepted: bool,
}

/// Pop-ups kept until the caller asks, and how much of each is passed on after scrubbing.
const MAX_DIALOGS: usize = 10;
const DIALOG_CHARS: usize = 300;
const RADIO_OFF: &str = "a radio cannot be unchecked; check another one in its group";

#[derive(Debug)]
pub enum ActError {
    NoPage,
    Ref(RefError),
    Load(LoadError),
    /// The reference names something this action does not apply to.
    NotApplicable(&'static str),
    /// The page needs something this engine does not do yet (scripts, file upload, multipart).
    Unsupported(&'static str),
    Disabled,
    /// It is there and a person could not use it, and why.
    Blocked(&'static str),
    /// The field does not take what was typed. Says the form it takes.
    BadValue(&'static str),
    UnknownProfile,
    UnknownSecret,
    UnknownOption,
    /// The profile does not list the origin the secret was about to be typed or sent on.
    SecretOrigin,
    NoHistory,
    /// A secret is spread across the page's text where it cannot be blanked, so no picture is made.
    SecretVisible,
    /// A picture was asked for with a width or height outside the limits.
    BadSize,
    /// The drawing engine could not draw this page.
    RenderFailed,
    /// A field holds the label a server's answer got in place of a password. Sending it would send
    /// the label as the password.
    SecretEchoed,
    /// A secret would have been put in an address, where servers and histories keep it.
    SecretInAddress,
    /// The page asks for more than one password, so it is not a plain sign-in form.
    NotASignIn,
    /// There is no sign-in form to fill.
    NoForm,
    /// The account name was taken and no password was asked for.
    NoPasswordBox,
    /// The login was sent too often without getting in to try again.
    TooManyTries,
    /// The page navigated while the login was being typed.
    PageMoved,
    /// Sending the sign-in form made no request.
    NotSent,
    /// The page's service worker failed the navigation. What it said is page text, so it is in
    /// the log's console lines and not here.
    Worker,
    /// A branch was asked to sign in.
    InABranch,
    /// A file would take the run past the bytes it may hold.
    DownloadTooLarge,
    /// The run already holds as many files as it may.
    TooManyDownloads,
    /// A link saved to a file was answered with an error.
    DownloadFailed(u16),
    NoDownload,
    UnknownFile,
    /// One form holds more file bytes than one request may carry.
    UploadTooLarge,
    /// The file does not list the origin it was about to be attached on or sent to.
    FileOrigin,
}

impl fmt::Display for ActError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ActError::NoPage => f.write_str("no page is open"),
            ActError::Ref(r) => write!(f, "{r}"),
            ActError::Load(e) => write!(f, "{e}"),
            ActError::NotApplicable(m) => write!(f, "not applicable: {m}"),
            ActError::Unsupported(m) => write!(f, "not supported yet: {m}"),
            ActError::Disabled => f.write_str(
                "the control is disabled; the page may want another field or box filled first",
            ),
            ActError::Blocked(why) => write!(
                f,
                "a person could not use this: {why}. This is Ekyuma's reading of the page; if it \
                 is wrong, send the action again with force"
            ),
            ActError::BadValue(m) => write!(f, "the field does not take that: {m}"),
            ActError::UnknownProfile => f.write_str("no such profile"),
            ActError::UnknownSecret => f.write_str("the profile has no such secret"),
            ActError::UnknownOption => f.write_str(
                "the select has no such option; use one of the options the snapshot lists",
            ),
            ActError::SecretOrigin => {
                f.write_str("the profile does not allow its secrets on this origin")
            }
            ActError::NoHistory => f.write_str("nothing to go back to; open a url instead"),
            ActError::SecretVisible => {
                f.write_str("the page shows a secret that cannot be blanked, so no picture is made")
            }
            ActError::BadSize => f.write_str("the width or height is outside the limits"),
            ActError::RenderFailed => f.write_str("this page could not be drawn"),
            ActError::SecretEchoed => f.write_str(
                "the form holds a password that a server said back and that was taken out of the \
                 page, so it is not sent; open the form again and fill it",
            ),
            ActError::SecretInAddress => {
                f.write_str("the form would put a secret in the address, so it is not sent")
            }
            ActError::NotASignIn => f.write_str(
                "this page asks for more than one password: open the sign-in page itself",
            ),
            ActError::NoForm => f.write_str(
                "there is no sign-in form here. It may be signed in already: look at the page, or give the sign-in page as url",
            ),
            ActError::NoPasswordBox => f.write_str(
                "the page took the account name and did not ask for a password: look at the page",
            ),
            ActError::TooManyTries => f.write_str(
                "this login was sent three times without getting in, so it is not tried again",
            ),
            ActError::PageMoved => {
                f.write_str("the page moved while the field was being typed into: look at the page")
            }
            ActError::NotSent => f.write_str("the sign-in form was not sent: look at the page"),
            ActError::Worker => f.write_str("the page's service worker failed the navigation"),
            ActError::InABranch => f.write_str(
                "a branch cannot sign in, so that branches do not multiply password tries: sign in on the trunk, then fork",
            ),
            ActError::DownloadTooLarge => {
                f.write_str("the file is larger than what this run may still keep")
            }
            ActError::TooManyDownloads => {
                f.write_str("this run already holds as many files as it may")
            }
            ActError::DownloadFailed(s) => write!(f, "the file was not sent: status {s}"),
            ActError::NoDownload => f.write_str("there is no kept file with that number"),
            ActError::UnknownFile => f.write_str("the lane was given no file of that name"),
            ActError::UploadTooLarge => f.write_str("the form's files are over 10 MiB together"),
            ActError::FileOrigin => f.write_str("the file is not allowed to go to this origin"),
        }
    }
}

impl std::error::Error for ActError {}

mod account;
mod branch;
pub use branch::Allowance;
mod downloads;
mod editable;
/// A list of changes cut at a line within the budget. What changed in place comes first then,
/// since a fresh look would not say that it had changed.
fn cut(text: &str, max_chars: usize) -> String {
    if text.len() <= max_chars {
        return text.to_owned();
    }
    let mut lines: Vec<&str> = text.lines().collect();
    lines.sort_by_key(|l| match l.as_bytes().first() {
        Some(b'~') => 0,
        Some(b'-') => 1,
        _ => 2,
    });
    let mut out = String::new();
    let mut shown = 0;
    for l in &lines {
        if out.len() + l.len() + 1 > max_chars && shown > 0 {
            break;
        }
        out.push_str(l);
        out.push('\n');
        shown += 1;
    }
    if shown < lines.len() {
        out.push_str(&format!(
            "… {} more changes not shown; take a snapshot, with find=text for one thing\n",
            lines.len() - shown
        ));
    }
    out
}

mod history;
mod keys;
mod picture;
mod reach;
mod scripts;
pub(crate) use scripts::EPOCH_BASE_MS;
mod sign_in;
mod speed;
#[cfg(feature = "screenshot")]
mod styles;
mod uploads;
mod window;
mod workers;
pub use account::{Account, Line};
use downloads::Downloads;
pub use downloads::{
    DEFAULT_DOWNLOAD_BYTES, DownloadInfo, DownloadLimits, DownloadShare, Downloaded,
    MAX_DOWNLOAD_BYTES,
};
pub use picture::Picture;
pub use scripts::WaitOutcome;
pub use sign_in::{SignIn, SignInOutcome};
pub use speed::{FileKind, Item, Visit};

/// Where a load goes in the history.
enum Arrival {
    New,
    /// In place of the entry here.
    Replace,
    /// An entry being loaded again.
    Entry(usize),
}

pub struct Session<R: Resolve> {
    connector: Connector,
    door: Door<R>,
    clock: Box<dyn Clock>,
    log: EventLog,
    /// Shared with the running page, whose `document.cookie` is this jar.
    jar: Rc<RefCell<CookieJar>>,
    /// While a worker serves a page load: the origin that asked for it, or `Some(None)` for the
    /// agent. `None` at all other times.
    initiator: Option<Option<Origin>>,
    profiles: HashMap<String, Profile>,
    page: Option<Page>,
    epoch: u32,
    typed: HashMap<NodeId, Value>,
    /// Pop-ups shown since the caller last asked, and whether it said to answer them yes.
    dialogs: Vec<Dialog>,
    accept_dialogs: bool,
    /// The time zone page scripts run in: an input of the run, UTC when not given.
    time_zone: String,
    /// Use what a person could not, for the next action.
    force: bool,
    /// From the last snapshot's styles: what is hidden, and what a click passes through.
    out_of_reach: (HashSet<NodeId>, HashSet<NodeId>),
    secret_fields: HashMap<NodeId, (String, String)>,
    history: history::History,
    previous: Option<Snapshot>,
    scripts_enabled: bool,
    runtime: Option<ScriptRuntime>,
    /// The page's open WebSockets, by the number the page's runtime gave them.
    /// `None` in a branch, for a socket that stayed with the run it came from and that the page
    /// has not yet been told about.
    sockets: HashMap<u32, Option<ekyuma_connect::WebSocket>>,
    /// How deep script-driven navigation has chained.
    chain: u8,
    /// This session is a branch of another, and may not send a login by itself.
    branch: bool,
    /// How often each profile's password was sent without getting in.
    tried: HashMap<String, u8>,
    /// The status each request that carried a password was answered with, if it was answered.
    passwords_sent: Vec<Option<u16>>,
    /// Clicks page scripts may still have followed for the current action.
    clicks_left: u8,
    /// What each origin's pages have stored, for the next page of that origin. Kept in memory.
    storage: Vec<(String, Storage)>,
    /// The last request the connection lost, until a sign-in asks.
    lost: Option<LinkDown>,
    workers: workers::Workers,
    downloads: Downloads,
    /// The files this lane may upload, by label.
    uploads: HashMap<String, Upload>,
    /// The labels of the files in each file box of the open page.
    attached: HashMap<NodeId, Vec<String>>,
    /// The labels of every file put in a box of the open page. Its scripts may keep hold of a file
    /// after its box is emptied, as they may in a browser.
    handed: HashSet<String>,
    /// The request being sent carries a login, so its answer is not kept as a file.
    sending_login: bool,
    /// Moves on when the page loses the passwords typed into it.
    secret_gen: u32,
    /// Set while a visit is measured, for what each page's HTML names as it arrives.
    measuring: Option<speed::Named>,
    /// The stylesheets of the open page.
    #[cfg(feature = "screenshot")]
    sheets: styles::Sheets,
    /// Shared with the running page's way of measuring itself.
    window: Rc<Cell<Window>>,
    /// The last looks asked for, to compare a later one with.
    #[cfg(feature = "screenshot")]
    kept_looks: Vec<ekyuma_render::Look>,
}

/// What a run has put on its connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub network: Network,
    /// Whether the run ever named its connection.
    pub named: bool,
    /// KB sent and received, rounded up.
    pub data_kb: u64,
    /// An estimate of the time the slow connections added, one request after another.
    pub network_ms: u64,
}

impl<R: Resolve> Session<R> {
    pub fn new(connector: Connector, door: Door<R>, clock: Box<dyn Clock>) -> Self {
        Self {
            connector,
            door,
            clock,
            log: EventLog::default(),
            jar: Rc::default(),
            initiator: None,
            profiles: HashMap::new(),
            page: None,
            epoch: 0,
            typed: HashMap::new(),
            dialogs: Vec::new(),
            accept_dialogs: false,
            time_zone: "UTC".to_owned(),
            force: false,
            out_of_reach: Default::default(),
            secret_fields: HashMap::new(),
            history: history::History::default(),
            previous: None,
            scripts_enabled: false,
            runtime: None,
            sockets: HashMap::new(),
            chain: 0,
            branch: false,
            tried: HashMap::new(),
            passwords_sent: Vec::new(),
            clicks_left: 0,
            storage: Vec::new(),
            lost: None,
            workers: workers::Workers::default(),
            downloads: Downloads::default(),
            uploads: HashMap::new(),
            attached: HashMap::new(),
            handed: HashSet::new(),
            sending_login: false,
            secret_gen: 0,
            measuring: None,
            #[cfg(feature = "screenshot")]
            sheets: Default::default(),
            window: Rc::default(),
            #[cfg(feature = "screenshot")]
            kept_looks: Vec::new(),
        }
    }

    /// The connection the run is tested over and what has gone over it.
    pub fn usage(&self) -> Usage {
        let link = self.door.link();
        Usage {
            network: link.network(),
            named: link.named(),
            data_kb: link.bytes().div_ceil(1024),
            network_ms: link.waited_ms(),
        }
    }

    pub fn add_profile(&mut self, p: Profile) {
        self.profiles.insert(p.name().to_owned(), p);
    }

    pub fn events(&self) -> &EventLog {
        &self.log
    }

    pub fn cookies(&self) -> Ref<'_, CookieJar> {
        self.jar.borrow()
    }

    pub fn page(&self) -> Option<&Page> {
        self.page.as_ref()
    }

    pub fn open(&mut self, url: &str) -> Result<Outcome, ActError> {
        self.navigate(url, Request::get(), Arrival::New, None)
    }

    /// Fetch the open page's address again, as a person pressing reload does: what was typed and
    /// what scripts held are gone, cookies and storage stay, and `back` still goes where it did.
    /// The address is asked for, never a form sent a second time.
    pub fn reload(&mut self) -> Result<Outcome, ActError> {
        let url = self.page.as_ref().ok_or(ActError::NoPage)?.url.clone();
        self.navigate(url.as_str(), Request::get(), Arrival::Replace, None)
    }

    /// The page as a tree, for code that looks things up in it. Its strings are the page's own:
    /// pass them through [`Session::scrub`] before comparing them or showing them.
    pub fn tree(&mut self) -> Result<Snapshot, ActError> {
        self.drain_sockets()?;
        self.build(true)
    }

    /// [`Session::tree`] of the page as it stands: what its WebSockets have brought since the last
    /// look is left waiting.
    pub fn tree_as_it_stands(&mut self) -> Result<Snapshot, ActError> {
        self.build(true)
    }

    /// Every word in view, uncut. The page's own words: scrub them like those of [`Session::tree`].
    pub fn shown_text(&mut self) -> Result<String, ActError> {
        #[cfg(feature = "screenshot")]
        let styled = self.styled();
        #[cfg(not(feature = "screenshot"))]
        let styled = None;
        let page = self.page.as_ref().ok_or(ActError::NoPage)?;
        Ok(ekyuma_snapshot::shown_text(&page.document, styled.as_ref()))
    }

    /// What on the page cannot be made out or reached, see [`ekyuma_snapshot::audit`]. Every
    /// secret is blanked and each element cut to a readable length.
    pub fn audit(&mut self) -> Result<Vec<ekyuma_snapshot::Finding>, ActError> {
        const MAX_ELEMENT: usize = 200;
        #[cfg(feature = "screenshot")]
        let styled = self.styled();
        #[cfg(not(feature = "screenshot"))]
        let styled = None;
        let page = self.page.as_ref().ok_or(ActError::NoPage)?;
        let mut found = ekyuma_snapshot::audit(&page.document, styled.as_ref(), &|t| self.scrub(t));
        for f in &mut found {
            // Its values were blanked one by one, before any was shortened.
            if let Some((at, _)) = f.element.char_indices().nth(MAX_ELEMENT) {
                f.element.truncate(at);
                f.element.push('…');
            }
        }
        Ok(found)
    }

    /// Like [`Session::scrub`], but an account name stays. For comparing a page's words with what
    /// someone expects of them, never for showing: a test account is often called `admin`.
    pub fn scrub_for_matching(&self, text: &str) -> String {
        let secrets: Vec<&Secret> = self
            .profiles
            .values()
            .flat_map(Profile::secrets)
            .filter(|s| s.name() != "user")
            .collect();
        let scrubbed = scrub_all(&secrets, text.as_bytes());
        scripts::hide_placeholders(&String::from_utf8_lossy(&scrubbed))
    }

    /// The page as an agent reads it, within `max_chars`, with every known secret scrubbed out.
    pub fn snapshot(&mut self, max_chars: usize) -> Result<String, ActError> {
        self.snapshot_part(max_chars, 0, None)
    }

    /// Part of that page: the lines from `from` on, or only those holding `find`.
    pub fn snapshot_part(
        &mut self,
        max_chars: usize,
        from: usize,
        find: Option<&str>,
    ) -> Result<String, ActError> {
        self.drain_sockets()?;
        let snap = self.build(false)?;
        // Scrubbed whole and then searched, so that a search finds nothing a reader could not see.
        let whole = self.scrub(&full(&snap));
        self.previous = Some(snap);
        Ok(view(
            &whole,
            &View {
                max_chars,
                from,
                find,
            },
        ))
    }

    /// What changed since the last snapshot of this page, or the full snapshot after a navigation.
    pub fn snapshot_diff(&mut self, max_chars: usize) -> Result<String, ActError> {
        self.drain_sockets()?;
        let snap = self.build(false)?;
        let out = match &self.previous {
            Some(prev) if prev.epoch == snap.epoch => {
                let d: Diff = diff(prev, &snap);
                cut(&self.scrub(&d.render()), max_chars)
            }
            _ => view(
                &self.scrub(&full(&snap)),
                &View {
                    max_chars,
                    from: 0,
                    find: None,
                },
            ),
        };
        self.previous = Some(snap);
        Ok(out)
    }

    pub fn act(&mut self, action: Action) -> Result<Outcome, ActError> {
        let result = self.do_act(&action);
        if let Err(e) = &result {
            // The error text is ours, never the page's, so it is safe to keep.
            self.log.push(Event::Action {
                verb: "failed".into(),
                target: e.to_string(),
            });
        }
        result
    }

    /// The time zone pages from here on run in, by IANA name. `false` for a name there is no zone
    /// of, which changes nothing.
    pub fn set_time_zone(&mut self, name: &str) -> bool {
        let known = ekyuma_script::known_time_zone(name);
        if known {
            name.clone_into(&mut self.time_zone);
        }
        known
    }

    /// Answer the page's `confirm` and `prompt` with yes until this is called again. They are
    /// answered no otherwise, so nothing a pop-up guards happens unless the caller asked for it.
    pub fn set_accept_dialogs(&mut self, accept: bool) {
        self.accept_dialogs = accept;
    }

    /// The pop-ups shown since the last call.
    pub fn take_dialogs(&mut self) -> Vec<Dialog> {
        std::mem::take(&mut self.dialogs)
    }

    /// `text` with every known secret blanked out. For anything a caller will read.
    pub fn scrub(&self, text: &str) -> String {
        let secrets: Vec<&Secret> = self.profiles.values().flat_map(Profile::secrets).collect();
        let scrubbed = scrub_all(&secrets, text.as_bytes());
        let scrubbed = scrub_cut(&secrets, &String::from_utf8_lossy(&scrubbed), false);
        scripts::hide_placeholders(&scrubbed)
    }

    fn overrides(&self) -> Overrides {
        let mut values = self.typed.clone();
        // A file box shows the names of what is in it.
        for (id, labels) in &self.attached {
            let names: Vec<&str> = labels
                .iter()
                .filter_map(|l| self.uploads.get(l).map(Upload::file_name))
                .collect();
            values.insert(*id, Value::Text(names.join(", ")));
        }
        Overrides {
            values,
            styled: None,
            whole: false,
            listening: Default::default(),
        }
    }

    fn build(&mut self, whole: bool) -> Result<Snapshot, ActError> {
        #[cfg(feature = "screenshot")]
        let styled = self.styled();
        #[cfg(not(feature = "screenshot"))]
        let styled: Option<ekyuma_snapshot::Styled> = None;
        self.out_of_reach = styled
            .as_ref()
            .map(|s| (s.hidden.clone(), s.dead.clone()))
            .unwrap_or_default();
        let listening = self.listening();
        let page = self.page.as_ref().ok_or(ActError::NoPage)?;
        let overrides = Overrides {
            styled,
            whole,
            listening,
            ..self.overrides()
        };
        Ok(snapshot(&page.document, &page.url, self.epoch, &overrides))
    }

    fn outcome(&self, navigated: bool) -> Outcome {
        let page = self.page.as_ref();
        Outcome {
            navigated,
            status: page.map(|p| p.status),
            url: page
                .map(|p| self.scrub(&display_url(&p.url)))
                .unwrap_or_default(),
        }
    }

    fn log_action(&mut self, verb: &str, target: &str) {
        self.log.push(Event::Action {
            verb: verb.into(),
            target: target.into(),
        });
    }

    /// Load a page. `from` is the origin of the page that asked for it (a link, a form, a
    /// script), or `None` when the agent did: `SameSite` cookies go by it.
    fn navigate(
        &mut self,
        url: &str,
        req: Request,
        arrival: Arrival,
        from: Option<Origin>,
    ) -> Result<Outcome, ActError> {
        let get = req.method == Method::Get && req.body.is_empty();
        self.initiator = Some(from.clone());
        // The answer to a login is never kept as a file: it says whether the login worked.
        // Taken, so what the answer page asks for next is judged for itself.
        let keeps_files = !std::mem::take(&mut self.sending_login);
        let asked_by = from.clone();
        let served = self.served_by_worker(url, get);
        self.initiator = None;
        let page = match served {
            workers::Served::Page(page) => page?,
            workers::Served::Network(url) => {
                let reply = load_reply(
                    &self.connector,
                    &mut self.door,
                    &url,
                    req,
                    &*self.clock,
                    &mut self.log,
                    Some(&mut Lane::new(
                        &mut self.jar.borrow_mut(),
                        Asking::page_load(from),
                    )),
                )
                .map_err(ActError::Load)?;
                let file = !is_html(reply.header("content-type")) || reply.is_attachment();
                // A file does not replace the page: the one that was open stays.
                if file && keeps_files && self.downloads.takes(reply.status) {
                    let status = reply.status;
                    self.keep_download(reply, None)?;
                    let mut done = self.outcome(false);
                    done.status = Some(status);
                    return Ok(done);
                }
                page_of(reply).map_err(ActError::Load)?
            }
        };
        // Only now is the page replaced: a load that failed left the old one and its worker.
        self.workers.control(&page.url);
        self.epoch += 1;
        let entry = history::Entry {
            url: page.url.clone(),
            document: self.epoch,
            state: None,
            from: asked_by,
        };
        match arrival {
            Arrival::New => self.history.push(entry),
            Arrival::Replace => self.history.replace(entry),
            Arrival::Entry(to) => self.history.arrive(to, self.epoch, entry.url),
        }
        #[cfg(feature = "screenshot")]
        {
            self.sheets = styles::Sheets::of(&page);
        }
        if let Some(named) = &mut self.measuring {
            named.read(&page);
        }
        self.page = Some(page);
        self.typed.clear();
        self.secret_fields.clear();
        self.attached.clear();
        self.handed.clear();
        self.previous = None;
        let epoch = self.epoch;
        self.note_what_is_not_loaded();
        self.start_scripts()?;
        // Not when the page's scripts have already moved on: the next page looks for itself.
        if self.epoch == epoch {
            self.look_for_newer_worker()?;
        }
        Ok(self.outcome(true))
    }

    /// The origin of the open page, as the one behind what it asks for.
    fn page_origin(&self) -> Option<Origin> {
        self.page.as_ref().and_then(|p| Origin::of(&p.url).ok())
    }

    fn page_url(&self) -> Result<Url, ActError> {
        Ok(self.page.as_ref().ok_or(ActError::NoPage)?.url.clone())
    }

    fn do_act(&mut self, action: &Action) -> Result<Outcome, ActError> {
        match action {
            Action::Back => {
                self.log_action("back", "");
                let to = self.history.step(-1).ok_or(ActError::NoHistory)?;
                self.traverse(to)
            }
            Action::Click { reference } => {
                let id = self.resolve(reference)?;
                self.require_reach(id, true)?;
                self.log_action("click", reference);
                self.click(id)
            }
            Action::Fill { reference, text } => {
                let id = self.resolve(reference)?;
                self.require_reach(id, false)?;
                if self.is_editable(id)? {
                    self.log_action("fill", reference);
                    return self.fill_editable(id, text);
                }
                self.require_text_field(id)?;
                self.require_shape(id, text)?;
                self.log_action("fill", reference);
                if self.focus_field(id)? {
                    return Err(ActError::PageMoved);
                }
                self.secret_fields.remove(&id);
                let text = self.within_length(id, text);
                self.typed.insert(id, Value::Text(text));
                let navigated = self.script_changed(id)?;
                Ok(self.outcome(navigated))
            }
            Action::FillSecret {
                reference,
                profile,
                secret,
            } => {
                let id = self.resolve(reference)?;
                self.require_reach(id, false)?;
                let navigated = self.type_secret(id, profile, secret, reference)?;
                Ok(self.outcome(navigated))
            }
            Action::Select { reference, option } => {
                let id = self.resolve(reference)?;
                self.require_reach(id, false)?;
                let page = self.page.as_ref().ok_or(ActError::NoPage)?;
                let doc = &page.document;
                if doc.tag(id) != Some("select") {
                    return Err(ActError::NotApplicable(
                        "only a select has options; click this, then click the choice it shows",
                    ));
                }
                if is_disabled(doc, id) {
                    return Err(ActError::Disabled);
                }
                // The snapshot shows an option without what cannot be seen, so it is matched so.
                let shown = one_line(option);
                let options: Vec<(String, String)> = doc
                    .descendants(id)
                    .into_iter()
                    .filter(|o| doc.tag(*o) == Some("option"))
                    .map(|o| {
                        let label = doc
                            .text_content(o)
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ");
                        (form::option_value(doc, o), label)
                    })
                    .collect();
                // As written first; then forgiving case, when only one option is meant.
                let exact = options.iter().find(|(v, l)| {
                    v == option || l == option || one_line(v) == shown || one_line(l) == shown
                });
                let wanted = shown.to_lowercase();
                let close: Vec<_> = options
                    .iter()
                    .filter(|(v, l)| {
                        one_line(v).to_lowercase() == wanted || one_line(l).to_lowercase() == wanted
                    })
                    .collect();
                let value = exact
                    .or(match close.as_slice() {
                        [one] => Some(*one),
                        _ => None,
                    })
                    .map(|(v, _)| v.clone())
                    .ok_or(ActError::UnknownOption)?;
                self.log_action("select", reference);
                if self.focus_field(id)? {
                    return Err(ActError::PageMoved);
                }
                self.typed.insert(id, Value::Text(value));
                let navigated = self.script_changed(id)?;
                Ok(self.outcome(navigated))
            }
            Action::Check { reference, checked } => {
                let id = self.resolve(reference)?;
                self.require_reach(id, true)?;
                self.log_action("check", reference);
                self.check(id, *checked)
            }
            Action::Attach { reference, files } => {
                let id = self.resolve(reference)?;
                let navigated = self.attach(id, files, reference)?;
                Ok(self.outcome(navigated))
            }
            Action::Press { reference, key } => {
                let id = self.resolve(reference)?;
                let key = keys::name(key).ok_or(ActError::Unsupported(
                    "that key; use Enter, Escape, Space, Tab, Backspace, Delete, an arrow, Home, \
                     End, PageUp, PageDown or one character",
                ))?;
                self.require_reach(id, false)?;
                self.log_action("press", reference);
                self.press(id, &key)
            }
            Action::Submit { reference } => {
                let id = self.resolve(reference)?;
                self.log_action("submit", reference);
                let page = self.page.as_ref().ok_or(ActError::NoPage)?;
                let form = if page.document.tag(id) == Some("form") {
                    id
                } else {
                    form::owner(&page.document, id)
                        .ok_or(ActError::NotApplicable("not in a form"))?
                };
                self.request_submit(form, None)
            }
        }
    }

    /// Type a profile's secret into a field, on a page the profile allows. `shown` names the
    /// field in the log.
    fn type_secret(
        &mut self,
        id: NodeId,
        profile: &str,
        secret: &str,
        shown: &str,
    ) -> Result<bool, ActError> {
        self.require_text_field(id)?;
        // Before the origin is checked, so the check is of the page the secret is typed into.
        if self.focus_field(id)? {
            return Err(ActError::PageMoved);
        }
        let origin = Origin::of(&self.page_url()?).map_err(|_| ActError::SecretOrigin)?;
        let p = self.profiles.get(profile).ok_or(ActError::UnknownProfile)?;
        if p.secret(secret).is_none() {
            return Err(ActError::UnknownSecret);
        }
        if !p.allows(&origin) {
            return Err(ActError::SecretOrigin);
        }
        self.log_action("fill_secret", &format!("{shown} {profile}/{secret}"));
        self.secret_fields
            .insert(id, (profile.to_owned(), secret.to_owned()));
        self.typed.insert(id, Value::Secret(secret.to_owned()));
        self.script_changed(id)
    }

    /// Whether a reference names a password box, so that what is typed there is never written down.
    pub fn is_password_box(&mut self, reference: &str) -> bool {
        let Ok(id) = self.resolve(reference) else {
            return false;
        };
        let element = self.page.as_ref().and_then(|p| p.document.element(id));
        element
            .and_then(|e| e.attr("type"))
            .is_some_and(|t| t.eq_ignore_ascii_case("password"))
    }

    fn resolve(&mut self, reference: &str) -> Result<NodeId, ActError> {
        self.build(false)?.resolve(reference).map_err(ActError::Ref)
    }

    fn is_editable(&self, id: NodeId) -> Result<bool, ActError> {
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        Ok(ekyuma_snapshot::is_editable(doc, id))
    }

    fn require_text_field(&self, id: NodeId) -> Result<(), ActError> {
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        let e = doc
            .element(id)
            .ok_or(ActError::NotApplicable("not an element"))?;
        let ty = e
            .attr("type")
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let ok = e.is_html("textarea")
            || (e.is_html("input")
                && !matches!(
                    ty.as_str(),
                    "checkbox"
                        | "radio"
                        | "submit"
                        | "button"
                        | "reset"
                        | "image"
                        | "file"
                        | "hidden"
                        | "range"
                        | "color"
                ));
        if !ok {
            return Err(ActError::NotApplicable(
                "not a text field; use click, check or select for it",
            ));
        }
        if is_disabled(doc, id) || e.has_attr("readonly") {
            return Err(ActError::Disabled);
        }
        Ok(())
    }

    fn check_tickable(&self, id: NodeId, checked: bool) -> Result<(), ActError> {
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        let e = doc
            .element(id)
            .ok_or(ActError::NotApplicable("not an element"))?;
        let ty = e
            .attr("type")
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !e.is_html("input") || !matches!(ty.as_str(), "checkbox" | "radio") {
            return Err(ActError::NotApplicable(
                "not a checkbox or radio; use click for it",
            ));
        }
        if is_disabled(doc, id) {
            return Err(ActError::Disabled);
        }
        if ty == "radio" && !checked {
            return Err(ActError::NotApplicable(RADIO_OFF));
        }
        Ok(())
    }

    fn set_checked(&mut self, id: NodeId, checked: bool) -> Result<(), ActError> {
        self.check_tickable(id, checked)?;
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        let e = doc
            .element(id)
            .ok_or(ActError::NotApplicable("not an element"))?;
        let ty = e
            .attr("type")
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if ty == "radio" {
            let group = e.attr("name").map(str::to_owned);
            let form = form::owner(doc, id);
            let others: Vec<NodeId> = doc
                .elements_by_tag("input")
                .into_iter()
                .filter(|o| {
                    *o != id
                        && doc
                            .attr(*o, "type")
                            .is_some_and(|t| t.eq_ignore_ascii_case("radio"))
                })
                .filter(|o| {
                    doc.attr(*o, "name").map(str::to_owned) == group && form::owner(doc, *o) == form
                })
                .collect();
            for o in others {
                self.typed.insert(o, Value::Checked(false));
            }
        }
        self.typed.insert(id, Value::Checked(checked));
        Ok(())
    }

    fn click_default(&mut self, id: NodeId) -> Result<Outcome, ActError> {
        let page = self.page.as_ref().ok_or(ActError::NoPage)?;
        let doc = &page.document;
        let e = doc
            .element(id)
            .ok_or(ActError::NotApplicable("not an element"))?;
        if e.has_attr("disabled") || is_disabled(doc, id) {
            return Err(ActError::Disabled);
        }
        let ty = e
            .attr("type")
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        match e.tag() {
            "a" => {
                let href = e
                    .attr("href")
                    .ok_or(ActError::NotApplicable("a link without a target"))?;
                let target = page
                    .document
                    .base_url(&page.url)
                    .join(href.trim())
                    .map_err(|_| ActError::NotApplicable("a link with an unusable target"))?;
                let mut here = page.url.clone();
                let mut there = target.clone();
                here.set_fragment(None);
                there.set_fragment(None);
                // Only an address with a fragment stays on the page. A link back to the page's
                // own address loads it again, in place of the history entry it had.
                if here == there && target.fragment().is_some() {
                    if target != page.url {
                        return self.follow_fragment(target);
                    }
                    return Ok(self.outcome(false));
                }
                let arrival = if target == page.url {
                    Arrival::Replace
                } else {
                    Arrival::New
                };
                let from = self.page_origin();
                // As in a browser, `download` is honoured only for a file of the same origin.
                if let Some(name) = e.attr("download")
                    && self.downloads.on()
                    && from.is_some()
                    && Origin::of(&target).ok() == from
                {
                    let name = name.to_owned();
                    return self.save_link(target, &name);
                }
                let req = self.with_referer(Request::get(), &target);
                self.navigate(target.as_str(), req, arrival, from)
            }
            "input" | "button" if form::is_submit_control(doc, id) => {
                let Some(form) = form::owner(doc, id) else {
                    // A browser does nothing here; without scripts it is an agent mistake worth naming.
                    return if self.runtime.is_some() {
                        Ok(self.outcome(false))
                    } else {
                        Err(ActError::NotApplicable("a submit button outside a form"))
                    };
                };
                self.request_submit(form, Some(id))
            }
            // A running page ticked the box itself, around its listeners.
            "input" if self.runtime.is_some() && matches!(ty.as_str(), "checkbox" | "radio") => {
                Ok(self.outcome(false))
            }
            "input" if matches!(ty.as_str(), "checkbox") => {
                let now = form::is_checked(doc, id, &self.typed);
                self.set_checked(id, !now)?;
                Ok(self.outcome(false))
            }
            "input" if ty == "radio" => {
                self.set_checked(id, true)?;
                Ok(self.outcome(false))
            }
            "input" | "button" if ty == "reset" => {
                let form = form::owner(doc, id)
                    .ok_or(ActError::NotApplicable("a reset button outside a form"))?;
                for c in form::controls(doc, form) {
                    self.typed.remove(&c);
                    self.secret_fields.remove(&c);
                    self.attached.remove(&c);
                }
                Ok(self.outcome(false))
            }
            // With scripts on, the listeners already ran; there is no default action to add.
            _ if self.runtime.is_some() => Ok(self.outcome(false)),
            "summary" => {
                let details = doc
                    .parent(id)
                    .filter(|p| doc.tag(*p) == Some("details"))
                    .ok_or(ActError::NotApplicable("nothing to click here"))?;
                let open = doc.attr(details, "open").is_some();
                if let Some(page) = self.page.as_mut() {
                    if open {
                        page.document.remove_attr(details, "open");
                    } else {
                        page.document.set_attr(details, "open", "");
                    }
                }
                Ok(self.outcome(false))
            }
            "button" => Err(ActError::Unsupported("a button that runs page scripts")),
            _ => Err(ActError::NotApplicable(
                "nothing happens when this is clicked; pick another reference from the snapshot",
            )),
        }
    }

    fn with_referer(&self, mut req: Request, to: &Url) -> Request {
        if let Some(page) = &self.page
            && let Some(r) = referer(&page.url, to)
        {
            req.headers.push(("Referer".into(), r));
        }
        req
    }

    fn submit(&mut self, form: NodeId, submitter: Option<NodeId>) -> Result<Outcome, ActError> {
        let page = self.page.as_ref().ok_or(ActError::NoPage)?;
        let doc = &page.document;
        let attr = |name: &str, fallback: &str| -> Option<String> {
            submitter
                .and_then(|s| doc.attr(s, name))
                .or_else(|| doc.attr(form, fallback))
                .map(str::to_owned)
        };
        // Sending a dialog's own form shuts the dialog and goes nowhere. With scripts on the
        // page was already told, and this is not reached.
        if attr("formmethod", "method").is_some_and(|m| m.eq_ignore_ascii_case("dialog")) {
            let mut at = doc.parent(form);
            while let Some(n) = at.filter(|n| doc.tag(*n) != Some("dialog")) {
                at = doc.parent(n);
            }
            if let (Some(dialog), Some(page)) = (at, self.page.as_mut()) {
                page.document.remove_attr(dialog, "open");
            }
            return Ok(self.outcome(false));
        }
        let enctype = attr("formenctype", "enctype")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if enctype == "text/plain" {
            return Err(ActError::Unsupported("text/plain forms"));
        }
        let action = attr("formaction", "action").filter(|a| !a.trim().is_empty());
        let mut target = match action {
            Some(a) => page
                .document
                .base_url(&page.url)
                .join(a.trim())
                .map_err(|_| ActError::NotApplicable("the form's target is unusable"))?,
            None => page.url.clone(),
        };
        target.set_fragment(None);
        let post = attr("formmethod", "method").is_some_and(|m| m.eq_ignore_ascii_case("post"));

        // A GET form puts its fields in the address whatever its `enctype` says.
        let multipart = post && enctype == "multipart/form-data";
        let fields = form::collect(
            doc,
            form,
            submitter,
            &self.typed,
            &self.secret_fields,
            &self.attached,
        );
        // Decided by what the field holds, not by its `type`, which a page script can change.
        let secret = |f: &form::Field| matches!(f.value, FieldValue::Secret { .. });
        if !post && fields.iter().any(secret) {
            return Err(ActError::SecretInAddress);
        }
        let page_origin = Origin::of(&page.url).map_err(|_| ActError::SecretOrigin)?;
        let target_origin = Origin::of(&target).map_err(|_| ActError::SecretOrigin)?;
        let page_url = page.url.clone();

        let echoed = |f: &form::Field| match &f.value {
            FieldValue::Text(t) => self.door.holds_label(t),
            FieldValue::Secret { .. } | FieldValue::File(_) => false,
        };
        if fields.iter().any(echoed) {
            return Err(ActError::SecretEchoed);
        }

        // The only place a secret's value is read: after both the page and the destination are
        // checked against the profile's origins, straight into the encoder. A file is checked
        // against its own origins the same way.
        let mut entries: Vec<(&str, Entry)> = Vec::new();
        let mut carried = Carried::default();
        let mut login = false;
        let mut file_bytes = 0;
        for f in &fields {
            let entry = match &f.value {
                FieldValue::Text(t) => Entry::Text(t),
                FieldValue::Secret { profile, label } => {
                    let p = self.profiles.get(profile).ok_or(ActError::UnknownProfile)?;
                    if !p.allows(&page_origin) || !p.allows(&target_origin) {
                        return Err(ActError::SecretOrigin);
                    }
                    carried.add(p, label);
                    login = true;
                    let s = p.secret(label).ok_or(ActError::UnknownSecret)?;
                    Entry::Text(s.expose())
                }
                FieldValue::File(None) => Entry::NoFile,
                FieldValue::File(Some(label)) => {
                    let file = self.uploads.get(label).ok_or(ActError::UnknownFile)?;
                    if !file.allows(&page_origin) || !file.allows(&target_origin) {
                        return Err(ActError::FileOrigin);
                    }
                    // Only the body carries contents; a name alone may go in an address.
                    if multipart {
                        file_bytes += file.len();
                        if file_bytes > MAX_UPLOAD_BYTES {
                            return Err(ActError::UploadTooLarge);
                        }
                        carried.hold_to(file.origins(), |o| file.allows(o));
                    }
                    Entry::File(file)
                }
            };
            entries.push((&f.name, entry));
        }
        let (body, content_type) = if multipart {
            let parts: Vec<Part> = entries.iter().map(|(n, e)| e.part(n)).collect();
            uploads::multipart(&parts)
        } else {
            let mut ser = url::form_urlencoded::Serializer::new(String::new());
            for (name, entry) in &entries {
                // As browsers do, such a form sends only the file's name.
                ser.append_pair(
                    name,
                    match entry {
                        Entry::Text(t) => t,
                        Entry::File(f) => f.file_name(),
                        Entry::NoFile => "",
                    },
                );
            }
            (
                ser.finish().into_bytes(),
                "application/x-www-form-urlencoded".to_owned(),
            )
        };

        let mut req;
        if post {
            req = Request {
                method: Method::Post,
                headers: vec![("Content-Type".into(), content_type)],
                body,
                only_to: carried.only_to.unwrap_or_default(),
                cache: ekyuma_connect::CacheUse::Default,
            };
            req.headers
                .push(("Origin".into(), origin_string(&page_origin)));
        } else {
            target.set_query(Some(&String::from_utf8_lossy(&body)));
            req = Request::get();
        }
        if let Some(r) = referer(&page_url, &target) {
            req.headers.push(("Referer".into(), r));
        }
        let url = target.to_string();
        for secret in carried.secrets {
            self.door.hide_from_answers(secret);
        }
        let before = self.door.link().sent_bytes();
        self.sending_login = login;
        let answer = self.navigate(&url, req, Arrival::New, Some(page_origin));
        let left = self.door.link().sent_bytes() > before;
        let lost = match &answer {
            Err(ActError::Load(LoadError::Fetch(FetchError::Link(d)))) => Some(*d),
            _ => None,
        };
        self.lost = lost.or(self.lost);
        // A request the connection lost on its way out was not sent. One lost afterwards, at a
        // redirect or on the page that answered, was.
        if carried.password && (left || lost.is_none()) {
            let status = answer.as_ref().ok().and_then(|o| o.status);
            self.passwords_sent.push(status);
        }
        answer
    }
}

/// A field as it is about to be sent.
enum Entry<'a> {
    Text(&'a str),
    File(&'a Upload),
    NoFile,
}

impl<'a> Entry<'a> {
    fn part(&self, name: &'a str) -> Part<'a> {
        match *self {
            Entry::Text(value) => Part::Text { name, value },
            Entry::File(f) => Part::File {
                name,
                file_name: f.file_name(),
                content_type: f.content_type(),
                data: f.data(),
            },
            // An empty file box still says it is there.
            Entry::NoFile => Part::File {
                name,
                file_name: "",
                content_type: "application/octet-stream",
                data: &[],
            },
        }
    }
}

/// What one request carries of a login or of the user's files.
#[derive(Default)]
struct Carried {
    /// The origins that everything private in the request allows.
    only_to: Option<Vec<Origin>>,
    password: bool,
    /// What the door is to take out of the answers.
    secrets: Vec<std::sync::Arc<Secret>>,
}

impl Carried {
    fn add(&mut self, p: &Profile, label: &str) {
        self.hold_to(p.origins(), |o| p.allows(o));
        self.password |= label == "pass";
        self.secrets.extend(p.to_hide(label));
    }

    fn hold_to(&mut self, origins: &[Origin], allows: impl Fn(&Origin) -> bool) {
        match &mut self.only_to {
            Some(list) => list.retain(|o| allows(o)),
            None => self.only_to = Some(origins.to_vec()),
        }
    }
}

fn origin_string(o: &Origin) -> String {
    let scheme = match o.scheme() {
        ekyuma_net::Scheme::Http => "http",
        ekyuma_net::Scheme::Https => "https",
    };
    let default = o.scheme().default_port();
    if o.port() == default {
        format!("{scheme}://{}", o.host())
    } else {
        format!("{scheme}://{}:{}", o.host(), o.port())
    }
}

/// strict-origin-when-cross-origin: the full address to the same origin, only the origin to another,
/// nothing when going from https to http.
fn referer(from: &Url, to: &Url) -> Option<String> {
    if from.scheme() == "https" && to.scheme() == "http" {
        return None;
    }
    let (fo, to_o) = (Origin::of(from).ok()?, Origin::of(to).ok()?);
    if fo == to_o {
        let mut f = from.clone();
        f.set_fragment(None);
        Some(f.to_string())
    } else {
        Some(format!("{}/", origin_string(&fo)))
    }
}
