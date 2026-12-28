use crate::branches::{self, Branches, Forked, ToTrunk};
use crate::layout;
use crate::speed::{self, Baseline};
use crate::supervise::time_for_branch;
use crate::tape::{Names, TapeFile};
use std::io::{BufRead, Write};
use std::time::Duration;

use ekyuma_act::{
    ActError, DownloadInfo, DownloadLimits, Outcome, Profile, Session, Upload, UploadError, Window,
};
use ekyuma_connect::{Clock, Connector, FetchError, MonotonicClock, SteppedClock, SystemResolver};
use ekyuma_core::{Problems, Secret};
use ekyuma_net::{Door, Network, Policy};
use serde_json::{Value, json};

use crate::check::{Ask, Entry, Journal, Setup, save};
use crate::protocol::{FileSpec, Op, PolicySpec, ProfileSpec, Request, ScopeSpec, hello_line};

/// The most an audit lists.
pub(crate) const MAX_FINDINGS: usize = 50;

/// What the worker will accept. Anything over a limit is refused, not truncated.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The longest request line in bytes. A line is read whole, so this caps memory per request.
    pub max_line: usize,
    /// The same for the lines before the run is set up: `init` carries the files to upload.
    pub max_init_line: usize,
    pub default_snapshot_chars: usize,
    /// The longest one request may take. A branch is given a little less.
    pub max_request: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_line: 1 << 20,
            max_init_line: 16 << 20,
            default_snapshot_chars: 12_000,
            max_request: Duration::from_secs(50),
        }
    }
}

pub(crate) type Live = Session<Names>;

pub(crate) fn ok(id: &Value, result: Value) -> String {
    json!({ "id": id, "ok": true, "result": result }).to_string()
}

pub(crate) fn err(id: &Value, code: &str, message: &str) -> String {
    json!({ "id": id, "ok": false, "error": { "code": code, "message": message } }).to_string()
}

fn outcome(o: &Outcome) -> Value {
    json!({ "navigated": o.navigated, "status": o.status, "url": o.url })
}

/// A reply's result with the pop-ups the page has shown, when there were any.
fn with_dialogs(s: &mut Live, mut result: Value) -> Value {
    let shown = s.take_dialogs();
    if !shown.is_empty() {
        let list: Vec<Value> = shown
            .iter()
            .map(|d| match d.kind {
                "alert" => json!({ "kind": d.kind, "message": d.message }),
                _ => json!({
                    "kind": d.kind,
                    "message": d.message,
                    "answered": if d.accepted { "yes" } else { "no" },
                }),
            })
            .collect();
        result["dialogs"] = json!(list);
    }
    result
}

const NOT_A_NETWORK: &str = "network is online, 3g, 2g, flaky, lossy or offline";

/// A reply's result with what the run has cost its connection so far. Only a run that named its
/// connection hears it, so one that never did sees the replies it always saw.
fn with_usage(s: &Live, mut result: Value) -> Value {
    let used = s.usage();
    if !used.named {
        return result;
    }
    result["data_kb"] = json!(used.data_kb);
    if used.network_ms > 0 {
        result["network_ms"] = json!(used.network_ms);
    }
    result
}

/// What the run has spent.
fn usage(s: &Live) -> Value {
    let a = s.account();
    let heaviest: Vec<Value> = a
        .heaviest
        .iter()
        .map(|l| json!({ "url": l.url, "kb": l.bytes.div_ceil(1024), "times": l.times }))
        .collect();
    json!({
        "network": a.usage.network.name(),
        "data_kb": a.usage.data_kb,
        "network_ms": a.usage.network_ms,
        "requests": a.requests,
        "from_cache": a.from_cache,
        "heaviest": heaviest,
    })
}

/// The window a page is measured at when none is named: a phone's.
const PHONE_WIDTH: u32 = 390;

fn speed_of(
    s: &mut Live,
    id: &Value,
    url: Option<&str>,
    width: u32,
    pictures: bool,
    baseline: Option<&Value>,
) -> (String, bool) {
    // Read first, so that a mistake costs no data.
    let before = match baseline.map(Baseline::read) {
        Some(None) => {
            let why = "baseline is the `baseline` of an earlier speed answer";
            return (err(id, "bad_value", why), false);
        }
        read => read.flatten(),
    };
    let visit = s.visit(url, width, pictures);
    let loaded = reached(&visit);
    let reply = match visit {
        Ok(visit) => {
            let result = scrubbed(s, speed::report(&visit, before.as_ref()));
            ok(id, with_dialogs(s, result))
        }
        Err(e) => act_error(id, &e),
    };
    (reply, loaded)
}

pub(crate) fn act_error(id: &Value, e: &ActError) -> String {
    let code = match e {
        ActError::NoPage => "no_page".to_owned(),
        ActError::Ref(ekyuma_act::RefError::Stale) => "ref_stale".to_owned(),
        ActError::Ref(ekyuma_act::RefError::Unknown) => "ref_unknown".to_owned(),
        ActError::Ref(ekyuma_act::RefError::Malformed) => "ref_malformed".to_owned(),
        ActError::Load(ekyuma_act::LoadError::Fetch(FetchError::Refused(r))) => {
            format!("refused_{}", r.code())
        }
        ActError::Load(ekyuma_act::LoadError::Fetch(FetchError::Link(d))) => d.code().to_owned(),
        ActError::Load(ekyuma_act::LoadError::Fetch(_)) => "fetch_failed".to_owned(),
        ActError::Load(ekyuma_act::LoadError::NotHtml { .. }) => "not_html".to_owned(),
        ActError::Load(ekyuma_act::LoadError::Parse(_)) => "page_too_deep".to_owned(),
        ActError::NotApplicable(_) => "not_applicable".to_owned(),
        ActError::Unsupported(_) => "unsupported".to_owned(),
        ActError::Disabled => "disabled".to_owned(),
        ActError::Blocked(_) => "blocked".to_owned(),
        ActError::BadValue(_) => "bad_value".to_owned(),
        ActError::UnknownProfile => "unknown_profile".to_owned(),
        ActError::UnknownSecret => "unknown_secret".to_owned(),
        ActError::UnknownOption => "unknown_option".to_owned(),
        ActError::SecretOrigin => "secret_origin".to_owned(),
        ActError::NoHistory => "no_history".to_owned(),
        ActError::SecretVisible => "secret_visible".to_owned(),
        ActError::BadSize => "bad_size".to_owned(),
        ActError::RenderFailed => "render_failed".to_owned(),
        ActError::SecretInAddress => "secret_in_address".to_owned(),
        ActError::SecretEchoed => "secret_echoed".to_owned(),
        ActError::NotASignIn => "not_a_sign_in".to_owned(),
        ActError::NoForm => "no_form".to_owned(),
        ActError::NoPasswordBox => "no_password_box".to_owned(),
        ActError::TooManyTries => "too_many_tries".to_owned(),
        ActError::PageMoved => "page_moved".to_owned(),
        ActError::NotSent => "not_sent".to_owned(),
        ActError::Worker => "service_worker".to_owned(),
        ActError::InABranch => "in_a_branch".to_owned(),
        ActError::DownloadTooLarge => "download_too_large".to_owned(),
        ActError::TooManyDownloads => "too_many_downloads".to_owned(),
        ActError::DownloadFailed(_) => "download_failed".to_owned(),
        ActError::NoDownload => "no_download".to_owned(),
        ActError::UnknownFile => "unknown_file".to_owned(),
        ActError::UploadTooLarge => "upload_too_large".to_owned(),
        ActError::FileOrigin => "file_origin".to_owned(),
    };
    // ActError's text is written here, never copied from a page.
    err(id, &code, &e.to_string())
}

fn build_policy(spec: &PolicySpec) -> Result<Policy, String> {
    let mut p = match spec.scope {
        ScopeSpec::Listed => Policy::listed(),
        ScopeSpec::PublicWeb => Policy::public_web(),
    };
    for o in &spec.allow {
        p = p
            .allow(o)
            .map_err(|_| "a policy origin is not scheme://host[:port]".to_owned())?;
    }
    for o in &spec.allow_private {
        p = p
            .allow_private(o)
            .map_err(|_| "a policy origin is not scheme://host[:port]".to_owned())?;
    }
    if let Some(v) = spec.max_requests {
        p.max_requests = v;
    }
    if let Some(v) = spec.max_bytes {
        p.max_bytes = v;
    }
    if let Some(v) = spec.max_millis {
        p.max_millis = v;
    }
    if let Some(v) = spec.max_redirects {
        p.max_redirects = v;
    }
    Ok(p)
}

fn describe(e: UploadError) -> String {
    e.to_string()
}

fn build_upload(spec: FileSpec) -> Result<Upload, String> {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD
        .decode(&spec.data)
        .map_err(|_| "a file's data is not base64".to_owned())?;
    let origins: Vec<&str> = spec.origins.iter().map(String::as_str).collect();
    let file_name = spec.file_name.as_deref().unwrap_or(&spec.name);
    Upload::new(
        &spec.name,
        file_name,
        spec.content_type
            .as_deref()
            .unwrap_or_else(|| type_of(file_name)),
        &origins,
        data,
    )
    .map_err(describe)
}

/// The type a browser would give a file of this name, for the common kinds.
fn type_of(file_name: &str) -> &'static str {
    let ending = file_name.rsplit('.').next().unwrap_or("");
    match ending.to_ascii_lowercase().as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "zip" => "application/zip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

fn build_profile(spec: &ProfileSpec) -> Result<Profile, String> {
    let origins: Vec<&str> = spec.origins.iter().map(String::as_str).collect();
    let mut p = Profile::new(&spec.name, &origins).map_err(|e| e.to_string())?;
    for (label, value) in &spec.secrets {
        p = p.with_secret(label, Secret::new(label.clone(), value.clone()));
    }
    Ok(p)
}

/// Why a lane could not be made.
pub(crate) enum LaneError {
    Tls,
    Act(ActError),
    Profile(String),
}

/// One run's browser, under `policy`, with its logins and, when there is one, its recording.
pub(crate) fn lane(
    policy: Policy,
    scripts: bool,
    network: Option<Network>,
    profiles: &[ProfileSpec],
    tape: Option<&TapeFile>,
) -> Result<Live, LaneError> {
    let mut connector = Connector::new().map_err(|_| LaneError::Tls)?;
    if let Some(tape) = tape {
        connector = connector.with_tape(tape.tape());
    }
    let names = tape.map_or(Names::System(SystemResolver), TapeFile::resolver);
    if let Some(tape) = tape {
        tape.keep_out(
            profiles
                .iter()
                .flat_map(|p| &p.secrets)
                .map(|(label, value)| Secret::new(label.clone(), value.clone()))
                .collect(),
        );
    }
    // A recorded run keeps its own time, so that its replay can keep the same.
    let clock: Box<dyn Clock> = match tape {
        Some(_) => Box::new(SteppedClock::new()),
        None => Box::new(MonotonicClock::new()),
    };
    let mut s = Session::new(connector, Door::new(policy, names, 0), clock);
    if scripts {
        s.enable_scripts();
    }
    if let Some(network) = network {
        s.set_network(network).map_err(LaneError::Act)?;
    }
    for spec in profiles {
        s.add_profile(build_profile(spec).map_err(LaneError::Profile)?);
    }
    Ok(s)
}

/// Run the protocol until `close`, end of input, or an unreadable line. Returns the exit reason.
pub fn serve<R: BufRead, W: Write>(input: R, output: W, limits: Limits) -> std::io::Result<()> {
    serve_taped(input, output, limits, None)
}

/// [`serve`], recording what the run is answered or playing a recording. See [`TapeFile`].
///
/// The `fork` op copies the whole process. A copy never returns from this function: it serves its
/// branch and then ends the process.
pub fn serve_taped<R: BufRead, W: Write>(
    mut input: R,
    mut output: W,
    limits: Limits,
    tape: Option<TapeFile>,
) -> std::io::Result<()> {
    writeln!(output, "{}", hello_line())?;
    output.flush()?;
    let mut lane = Lane {
        session: None,
        limits,
        tape,
        branches: Branches::default(),
        kept: Kept::default(),
    };
    let served = lane.run(&mut input, &mut output);
    let mut trunk = match served {
        Ok(Some(trunk)) => trunk,
        Ok(None) => {
            lane.branches.end_all();
            return Ok(());
        }
        Err(e) => {
            lane.branches.end_all();
            return Err(e);
        }
    };
    // From here this process is a branch. It has its own copy of the lane, takes its requests from
    // the trunk, and must not go back into the caller's code.
    let branch = std::panic::AssertUnwindSafe(|| lane.run(&mut trunk.requests, &mut trunk.replies));
    let failed = !matches!(std::panic::catch_unwind(branch), Ok(Ok(_)));
    std::process::exit(i32::from(failed))
}

/// One process's side of a run.
struct Lane {
    session: Option<Live>,
    limits: Limits,
    tape: Option<TapeFile>,
    branches: Branches,
    /// What a branch starts with a copy of, so that it can save the steps that led to it too.
    kept: Kept,
}

/// What is kept of a run beside its browser, to save it as a check.
#[derive(Default)]
struct Kept {
    setup: Setup,
    journal: Journal,
}

/// An action that reached the app counts, even when what came back did not load.
fn reached<T>(result: &Result<T, ActError>) -> bool {
    matches!(result, Ok(_) | Err(ActError::Load(_)))
}

impl Lane {
    /// Answer requests until the end. `Some` means the process was just copied and this is the new
    /// branch, which now takes its requests from the trunk.
    fn run<R: BufRead, W: Write>(
        &mut self,
        input: &mut R,
        output: &mut W,
    ) -> std::io::Result<Option<ToTrunk>> {
        let mut line = Vec::new();
        loop {
            line.clear();
            let max_line = if self.session.is_some() {
                self.limits.max_line
            } else {
                self.limits.max_init_line
            };
            // Read at most one byte past the limit so an endless line cannot fill memory.
            let n = (&mut *input)
                .take(max_line as u64 + 1)
                .read_until(b'\n', &mut line)?;
            if n == 0 {
                return Ok(None);
            }
            if line.len() > max_line {
                writeln!(
                    output,
                    "{}",
                    err(
                        &Value::Null,
                        "line_too_long",
                        "request line over the limit; the worker stops"
                    )
                )?;
                output.flush()?;
                return Ok(None);
            }
            let reply = match serde_json::from_slice::<Request>(&line) {
                Err(_) => {
                    // Echo the id when the line was JSON at all, so a host can match the reply.
                    let id = serde_json::from_slice::<Value>(&line)
                        .ok()
                        .and_then(|v| v.get("id").cloned())
                        .unwrap_or(Value::Null);
                    err(&id, "bad_request", "not a request this worker understands")
                }
                Ok(req) => {
                    let id = req.id.clone();
                    let elsewhere = req
                        .branch
                        .as_deref()
                        .filter(|name| Some(*name) != self.branches.own());
                    if let Some(name) = elsewhere {
                        let closing = matches!(req.op, Op::Close {});
                        let session = self.session.as_mut();
                        let wait = time_for_branch(self.limits.max_request, &line);
                        self.branches
                            .forward(&id, name, &line, wait, closing, session)
                    } else if matches!(req.op, Op::Close {}) {
                        // A branch takes its log with it, so its last answer says what it did
                        // and what it did not spend.
                        let result = match (self.branches.log_from(), &self.session) {
                            (Some(from), Some(s)) => {
                                let mut result = branches::unused(s.budget_unused());
                                result["events"] = Value::Array(events_from(s, from));
                                result
                            }
                            _ => json!({}),
                        };
                        // Before the reply: a host told the run is closed finds no process left.
                        self.branches.end_all();
                        writeln!(output, "{}", ok(&id, result))?;
                        output.flush()?;
                        return Ok(None);
                    } else if let Op::Fork { count } = req.op {
                        let Some(session) = self.session.as_mut() else {
                            writeln!(output, "{}", err(&id, "not_initialized", "send init first"))?;
                            output.flush()?;
                            continue;
                        };
                        let count = count.unwrap_or(1);
                        match self.branches.fork(&id, count, session, self.tape.as_mut()) {
                            Forked::Reply(reply) => reply,
                            Forked::Copy(trunk) => return Ok(Some(trunk)),
                        }
                    } else {
                        let mut reply = handle(
                            &mut self.session,
                            &mut self.kept,
                            &id,
                            req.op,
                            &self.limits,
                            self.tape.as_ref(),
                        );
                        if let Some(s) = self.session.as_mut() {
                            reply = with_downloads(s, reply);
                        }
                        // Written before the reply, so what a host was told of is in the file.
                        if let Some(tape) = &mut self.tape {
                            tape.write();
                        }
                        reply
                    }
                }
            };
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
}

use std::io::Read;

fn file(f: &DownloadInfo) -> Value {
    json!({ "file": f.number, "name": f.name, "type": f.content_type, "bytes": f.bytes })
}

/// Tell the host of files kept during this request, whatever it was: a click, a script's own
/// navigation or a wait can each bring one, and so can a request that then failed.
fn with_downloads(s: &mut Live, reply: String) -> String {
    let new = s.new_downloads();
    if new.is_empty() {
        return reply;
    }
    let Ok(mut value) = serde_json::from_str::<Value>(&reply) else {
        return reply;
    };
    value["downloads"] = new.iter().map(file).collect();
    value.to_string()
}

/// An event as it is answered: a page's address can repeat a login, so every string is scrubbed.
pub(crate) fn scrubbed(s: &Live, v: Value) -> Value {
    match v {
        Value::String(t) => Value::String(s.scrub(&t)),
        Value::Array(a) => Value::Array(a.into_iter().map(|v| scrubbed(s, v)).collect()),
        Value::Object(o) => {
            Value::Object(o.into_iter().map(|(k, v)| (k, scrubbed(s, v))).collect())
        }
        other => other,
    }
}

/// The event log from entry `since`, as it is answered.
fn events_from(s: &Live, since: usize) -> Vec<Value> {
    let events = s.events().events();
    events[since.min(events.len())..]
        .iter()
        .map(|e| serde_json::to_value(e).unwrap_or(Value::Null))
        .map(|v| scrubbed(s, v))
        .collect()
}

/// What has gone wrong since the page now shown was asked for.
fn since_arrival(s: &Live) -> Problems {
    let events = s.events().events();
    let from = events
        .iter()
        .rposition(|e| matches!(e, ekyuma_core::Event::Navigate { .. }))
        .unwrap_or(0);
    Problems::read(&events[from..])
}

fn handle(
    session: &mut Option<Live>,
    kept: &mut Kept,
    id: &Value,
    op: Op,
    limits: &Limits,
    tape: Option<&TapeFile>,
) -> String {
    if let Op::Init {
        policy,
        profiles,
        files,
        window,
    } = op
    {
        let scripts = policy.scripts;
        let network_name = policy.network.clone();
        let downloads = policy.downloads;
        let time_zone = policy.time_zone.clone();
        if time_zone
            .as_deref()
            .is_some_and(|name| !ekyuma_act::known_time_zone(name))
        {
            return err(id, "bad_policy", "time_zone is not a known IANA zone name");
        }
        let setup = Setup {
            scripts,
            allow_private: policy.allow_private.clone(),
            max_requests: policy.max_requests,
            network: policy.network.clone(),
            time_zone: time_zone.clone(),
        };
        if session.is_some() {
            return err(id, "already_initialized", "init was already sent");
        }
        let policy = match build_policy(&policy) {
            Ok(p) => p,
            Err(m) => return err(id, "bad_policy", &m),
        };
        let network = match &network_name {
            Some(name) => match Network::from_name(name) {
                Some(n) => Some(n),
                None => return err(id, "bad_policy", NOT_A_NETWORK),
            },
            None => None,
        };
        let mut s = match lane(policy, scripts, network, &profiles, tape) {
            Ok(s) => s,
            Err(LaneError::Tls) => return err(id, "tls_unavailable", "could not set up TLS"),
            Err(LaneError::Act(e)) => return act_error(id, &e),
            Err(LaneError::Profile(m)) => return err(id, "bad_profile", &m),
        };
        if let Some(name) = &time_zone {
            s.set_time_zone(name);
        }
        if let Some(w) = window
            && let Err(e) = s.set_window(window_of(w.width, w.height))
        {
            return act_error(id, &e);
        }
        if let Some(d) = downloads {
            s.allow_downloads(DownloadLimits::new(d.max_bytes, d.max_files));
        }
        let given = files.len();
        for spec in files {
            if let Err(m) = build_upload(spec).and_then(|f| s.add_upload(f).map_err(describe)) {
                return err(id, "bad_file", &m);
            }
        }
        *session = Some(s);
        kept.setup = setup;
        let mut done = json!({ "profiles": profiles.len() });
        // Only a run that was given files hears of them.
        if given > 0 {
            done["files"] = json!(given);
        }
        return ok(id, done);
    }
    let Some(s) = session.as_mut() else {
        return err(id, "not_initialized", "send init first");
    };
    // Where this request's events begin.
    let began = s.events().events().len();
    match op {
        Op::SignIn { profile, url } => match s.sign_in(profile.as_deref(), url.as_deref()) {
            Ok(done) => {
                let entry = Entry::SignIn {
                    login: done.login.clone(),
                    url,
                };
                kept.journal.push(began, entry);
                let result =
                    json!({ "outcome": done.outcome.word(), "login": done.login, "url": done.url });
                ok(id, with_usage(s, result))
            }
            Err(e) => act_error(id, &e),
        },
        Op::Speed {
            url,
            width,
            pictures,
            baseline,
        } => {
            // Read before the visit: a page's script may move it on.
            let address = url.or_else(|| s.page().map(|p| p.url.to_string()));
            let (reply, loaded) = speed_of(
                s,
                id,
                address.as_deref(),
                width.unwrap_or(PHONE_WIDTH),
                pictures.unwrap_or(true),
                baseline.as_ref(),
            );
            if let Some(url) = address.filter(|_| loaded) {
                kept.journal.push(began, Entry::Open { url });
            }
            reply
        }
        Op::Download { file: number } => match s.download(number) {
            Ok(got) => {
                use base64::Engine as _;
                let mut result = file(&got.info);
                result["data"] = json!(base64::engine::general_purpose::STANDARD.encode(&got.data));
                result["altered"] = json!(got.altered);
                ok(id, result)
            }
            Err(e) => act_error(id, &e),
        },
        Op::Open { url } => {
            let done = s.open(&url);
            if reached(&done) {
                kept.journal.push(began, Entry::Open { url });
            }
            match done {
                Ok(o) => {
                    let result = with_dialogs(s, outcome(&o));
                    ok(id, with_usage(s, result))
                }
                Err(e) => act_error(id, &e),
            }
        }
        Op::Snapshot {
            max_chars,
            from,
            find,
        } => {
            let max_chars = max_chars.unwrap_or(limits.default_snapshot_chars);
            match s.snapshot_part(max_chars, from, find.as_deref()) {
                Ok(text) => ok(id, json!({ "text": text })),
                Err(e) => act_error(id, &e),
            }
        }
        Op::Diff { max_chars } => {
            match s.snapshot_diff(max_chars.unwrap_or(limits.default_snapshot_chars)) {
                Ok(text) => ok(id, json!({ "text": text })),
                Err(e) => act_error(id, &e),
            }
        }
        Op::Act {
            action,
            accept_dialogs,
            force,
        } => {
            let action = action.into();
            // Read before it is done: afterwards the page it was done on may be gone.
            let entry = Journal::before(s, &action, accept_dialogs, force);
            s.set_accept_dialogs(accept_dialogs);
            s.set_force(force);
            let from = s.events().events().len();
            let done = s.act(action);
            s.set_accept_dialogs(false);
            s.set_force(false);
            if reached(&done) {
                kept.journal.push(began, entry);
            }
            match done {
                Ok(o) => {
                    let mut result = with_dialogs(s, outcome(&o));
                    // A form a browser would not send looks like a click that did nothing.
                    let held: Vec<Value> = events_from(s, from)
                        .into_iter()
                        .filter(|e| e["level"] == "held")
                        .map(|mut e| e["text"].take())
                        .collect();
                    if !held.is_empty() {
                        result["not_sent"] = json!(held);
                    }
                    ok(id, with_usage(s, result))
                }
                Err(e) => {
                    // A pop-up can be why it failed, so the failure carries it.
                    let mut reply: Value =
                        serde_json::from_str(&act_error(id, &e)).unwrap_or_default();
                    let mut error = with_dialogs(s, reply["error"].take());
                    let why = since_arrival(s).may_be_ekyuma;
                    if !why.is_empty() {
                        error["may_be_ekyuma"] = scrubbed(s, json!(why));
                    }
                    reply["error"] = error;
                    reply.to_string()
                }
            }
        }
        Op::Wait { ms } => match s.wait(ms) {
            Ok(w) => {
                let result =
                    with_dialogs(s, json!({ "waited_ms": w.waited_ms, "changed": w.changed }));
                ok(id, with_usage(s, result))
            }
            Err(e) => act_error(id, &e),
        },
        Op::Screenshot {
            width,
            height,
            full_page,
        } => screenshot(s, id, width, height, full_page),
        Op::Pdf { width } => pdf(s, id, width),
        Op::Window { width, height } => match s.set_window(window_of(width, height)) {
            Ok(()) => ok(
                id,
                with_usage(
                    s,
                    json!({ "width": s.window().width, "height": s.window().height }),
                ),
            ),
            Err(e) => act_error(id, &e),
        },
        Op::Layout { widths, data } => layout::look(s, id, widths, data),
        Op::LayoutDiff { before, data } => layout::diff(s, id, before, data),
        Op::Network { network } => match Network::from_name(&network) {
            Some(n) => match s.set_network(n) {
                Ok(()) => {
                    let entry = Entry::Network(n.name().to_owned());
                    kept.journal.push(began, entry);
                    ok(id, with_usage(s, json!({ "network": n.name() })))
                }
                Err(e) => act_error(id, &e),
            },
            None => err(id, "bad_request", NOT_A_NETWORK),
        },
        Op::Usage => ok(id, scrubbed(s, usage(s))),
        Op::Log { since } => ok(
            id,
            json!({ "events": events_from(s, since), "next": s.events().events().len() }),
        ),
        Op::Problems { since } => {
            let events = s.events().events();
            let found = Problems::read(&events[since.min(events.len())..]);
            let mut result = scrubbed(s, serde_json::to_value(found).unwrap_or(Value::Null));
            result["next"] = json!(events.len());
            ok(id, result)
        }
        Op::SaveCheck {
            name,
            expect,
            keep,
            since,
            skip,
        } => {
            let ask = Ask {
                name,
                expect,
                keep,
                since,
                skip,
            };
            match save(s, &kept.journal, &kept.setup, &ask) {
                Ok(saved) => ok(id, saved),
                Err(why) => err(id, "not_saved", &s.scrub(&why)),
            }
        }
        Op::Audit {} => match s.audit() {
            Ok(found) => {
                let left_out = found.len().saturating_sub(MAX_FINDINGS);
                let findings: Vec<Value> = found
                    .iter()
                    .take(MAX_FINDINGS)
                    .map(|f| json!({ "rule": f.rule, "element": f.element, "why": f.why }))
                    .collect();
                ok(id, json!({ "findings": findings, "left_out": left_out }))
            }
            Err(e) => act_error(id, &e),
        },
        Op::Init { .. } | Op::Close {} | Op::Fork { .. } => unreachable!("handled above"),
    }
}

fn window_of(width: u32, height: Option<u32>) -> Window {
    let usual = Window::of_width(width);
    Window {
        width,
        height: height.unwrap_or(usual.height),
    }
}

#[cfg(feature = "screenshot")]
fn screenshot(
    s: &mut Live,
    id: &Value,
    width: Option<u32>,
    height: Option<u32>,
    full_page: bool,
) -> String {
    use base64::Engine as _;

    let window = s.window();
    let options = ekyuma_act::ShotOptions {
        width: width.unwrap_or(window.width),
        height: height.unwrap_or(window.height),
        full_page,
    };
    match s.screenshot(options) {
        Ok(shot) => ok(
            id,
            json!({
                "png": base64::engine::general_purpose::STANDARD.encode(&shot.png),
                "width": shot.width,
                "height": shot.height,
                "missing": shot.missing,
                "cut": shot.cut,
            }),
        ),
        Err(e) => act_error(id, &e),
    }
}

#[cfg(feature = "screenshot")]
fn pdf(s: &mut Live, id: &Value, width: Option<u32>) -> String {
    use base64::Engine as _;

    match s.pdf(width) {
        Ok((shot, pdf)) => ok(
            id,
            json!({
                "pdf": base64::engine::general_purpose::STANDARD.encode(&pdf.bytes),
                "pages": pdf.pages,
                "missing": shot.missing,
                "cut": shot.cut,
            }),
        ),
        Err(e) => act_error(id, &e),
    }
}

#[cfg(not(feature = "screenshot"))]
fn pdf(_: &mut Live, id: &Value, _: Option<u32>) -> String {
    err(id, "unsupported", "this build cannot draw pictures")
}

#[cfg(not(feature = "screenshot"))]
fn screenshot(_: &mut Live, id: &Value, _: Option<u32>, _: Option<u32>, _: bool) -> String {
    err(id, "unsupported", "this build cannot draw pictures")
}
