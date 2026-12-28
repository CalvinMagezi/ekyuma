//! Page scripts inside a session: starting a runtime for each page, sending it the agent's clicks and
//! typing, and taking back what it did. Off unless the lane asked for scripts.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use ekyuma_connect::{
    Asker, CacheUse, Clock, Connector, CookieStore, Credentials, FetchError, Method, Mode, Request,
    Tainting, WebSocket, WsMessage, forbidden_header, upgrade_origin_url,
};
use ekyuma_core::{Event, EventLog, scrub_cut};
use ekyuma_dom::{LoadError, NodeId, decode};
use ekyuma_net::{Door, LinkDown, Network, Origin, redact_url};
use ekyuma_script::{
    Config, FetchRequest, FetchResponse, HeldFile, Net, PageCall, PageCookies, PageEvent, Report,
    ScriptRuntime, WsEvent,
};
use ekyuma_snapshot::{Value, is_disabled};
use url::Url;

use super::workers::Workers;
use super::{
    ActError, Arrival, Carried, CookieJar, DIALOG_CHARS, Dialog, MAX_DIALOGS, Outcome, Profile,
    Resolve, Session, origin_string, referer,
};
use crate::cookies::{Asking, Lane};
use crate::form;
use crate::upload::Upload;
use std::collections::HashMap;

/// Clicks a page's script may ask for that are followed from one action, however they nest.
const MAX_CLICKS: u8 = 16;
/// How much virtual time a page gets to settle after it loads, and after each action.
const SETTLE_LOAD_MS: u32 = 2_000;
pub(super) const SETTLE_ACT_MS: u32 = 1_000;
/// Navigations a script may chain before the session stops following them.
const MAX_CHAIN: u8 = 5;
/// Real time a click or a typed change waits for a socket to answer, when the page has one open.
pub(super) const LISTEN_ACT_MS: u32 = 100;
/// Real time a page that opened a socket while loading gets to hear from it before the first look.
const LISTEN_LOAD_MS: u32 = 300;
/// Longest one `wait` may take.
pub const MAX_WAIT_MS: u32 = 30_000;
/// 2026-01-01T00:00:00Z: the page's `Date` starts here, plus the run clock.
pub(crate) const EPOCH_BASE_MS: i64 = 1_767_225_600_000;

/// The placeholder a page script reads from a field that holds a secret. The host swaps it for the
/// real value only inside a request it has checked against the profile's origins.
fn placeholder(profile: &str, label: &str, generation: u32) -> String {
    format!("\u{E000}secret:{profile}/{label}/{generation}\u{E001}")
}

/// The lane's jar as `document.cookie` sees it. The page's clock is in real time, the jar's counts
/// from the start of the run.
fn page_cookies(jar: &Rc<RefCell<CookieJar>>) -> PageCookies {
    let since = |now: i64| u64::try_from(now - EPOCH_BASE_MS).unwrap_or(0);
    let (read, write) = (Rc::clone(jar), Rc::clone(jar));
    PageCookies {
        read: Rc::new(move |url, now| {
            read.try_borrow()
                .map_or_else(|_| String::new(), |j| j.page_string(url, since(now)))
        }),
        write: Rc::new(move |url, line, now| {
            if let Ok(mut j) = write.try_borrow_mut() {
                j.keep_from_page(url, line, since(now));
            }
        }),
    }
}

/// How a secret is written where a page put its placeholder.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Written {
    Plain,
    /// Escaped for a JSON string.
    Json,
    /// Encoded as a form's body, so that an `&` in a password does not split it into two fields.
    Form,
}

/// What a page's network calls go through: the policy door, the lane's cookie jar and the secret rules.
pub(super) struct SessionNet<'a, R: Resolve> {
    pub(super) connector: &'a Connector,
    pub(super) door: &'a mut Door<R>,
    pub(super) clock: &'a dyn Clock,
    log: &'a mut EventLog,
    jar: &'a RefCell<CookieJar>,
    /// While a worker serves a page load: who asked for it (`Some(None)` for the agent).
    initiator: Option<Option<Origin>>,
    profiles: &'a HashMap<String, Profile>,
    pub(super) uploads: &'a HashMap<String, Upload>,
    pub(super) handed: &'a HashSet<String>,
    passwords_sent: &'a mut Vec<Option<u16>>,
    lost: &'a mut Option<LinkDown>,
    secret_gen: u32,
    pub(super) time_zone: &'a str,
    pub(super) page_url: Url,
    sockets: &'a mut HashMap<u32, Option<WebSocket>>,
    pub(super) workers: &'a mut Workers,
    /// How long the connection would have taken over the last request.
    took_ms: u32,
}

/// A placeholder a page copied into its own text is shown as `[secret]`, not as private-use characters.
pub(super) fn hide_placeholders(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\u{E000}') {
        out.push_str(&rest[..at]);
        match rest[at..].find('\u{E001}') {
            Some(end) => {
                out.push_str("[secret]");
                rest = &rest[at + end + '\u{E001}'.len_utf8()..];
            }
            None => {
                rest = &rest[at + '\u{E000}'.len_utf8()..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A profile and label as a page sent them inside a form or an address: percent-encoded, with `+`
/// for a space. Which characters get encoded differs between `URLSearchParams` and
/// `encodeURIComponent`, so all of them are decoded.
fn decoded(name: &str) -> String {
    url::form_urlencoded::parse(name.as_bytes())
        .next()
        .map_or_else(String::new, |(k, _)| k.into_owned())
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

impl<R: Resolve> SessionNet<'_, R> {
    /// Replace each placeholder in `text` with the secret it names, for a request to `target`.
    /// The page may have written it raw or percent-encoded as a form does; both are replaced, each
    /// in its own encoding. `written` is how the raw one is to be written.
    pub(super) fn substitute(
        &self,
        text: &str,
        target: &Origin,
        written: Written,
        carried: &mut Carried,
    ) -> Result<String, String> {
        const OPEN: &str = "\u{E000}secret:";
        const CLOSE: char = '\u{E001}';
        const OPEN_ENC: &str = "%EE%80%80secret%3A";
        const CLOSE_ENC: &str = "%EE%80%81";
        let page_origin =
            Origin::of(&self.page_url).map_err(|_| "the page has no origin".to_owned())?;
        let mut out = String::new();
        let mut rest = text;
        loop {
            let raw = rest.find(OPEN);
            let enc = rest.find(OPEN_ENC);
            let (at, encoded) = match (raw, enc) {
                (None, None) => break,
                (Some(r), None) => (r, false),
                (None, Some(e)) => (e, true),
                (Some(r), Some(e)) => {
                    if r < e {
                        (r, false)
                    } else {
                        (e, true)
                    }
                }
            };
            out.push_str(&rest[..at]);
            let after = &rest[at + if encoded { OPEN_ENC.len() } else { OPEN.len() }..];
            let (name, remaining) = if encoded {
                let end = after.find(CLOSE_ENC).ok_or("a broken secret placeholder")?;
                (decoded(&after[..end]), &after[end + CLOSE_ENC.len()..])
            } else {
                let end = after.find(CLOSE).ok_or("a broken secret placeholder")?;
                (after[..end].to_owned(), &after[end + CLOSE.len_utf8()..])
            };
            let (name, generation) = name.rsplit_once('/').ok_or("a broken secret placeholder")?;
            let (profile, label) = name.split_once('/').ok_or("a broken secret placeholder")?;
            if label == "pass" && generation.parse() != Ok(self.secret_gen) {
                return Err("that password is no longer held for the page".to_owned());
            }
            let p = self.profiles.get(profile).ok_or("no such profile")?;
            if !p.allows(target) || !p.allows(&page_origin) {
                return Err("the profile does not allow its secrets on this origin".to_owned());
            }
            let secret = p.secret(label).ok_or("the profile has no such secret")?;
            carried.add(p, label);
            if encoded || written == Written::Form {
                out.push_str(
                    &url::form_urlencoded::byte_serialize(secret.expose().as_bytes())
                        .collect::<String>(),
                );
            } else if written == Written::Json {
                out.push_str(&json_escape(secret.expose()));
            } else {
                out.push_str(secret.expose());
            }
            rest = remaining;
        }
        out.push_str(rest);
        Ok(out)
    }
}

impl<R: Resolve> Net for SessionNet<'_, R> {
    fn ws_open(&mut self, id: u32, url: &str, protocols: &[String]) -> Result<String, String> {
        // A worker's socket numbers are its own, and would collide with the page's.
        if self.workers.busy {
            return Err("a service worker cannot open a WebSocket here".to_owned());
        }
        if self.sockets.len() >= MAX_SOCKETS {
            return Err("too many sockets are open".to_owned());
        }
        let ws = self.ws_open_impl(url, protocols)?;
        let protocol = ws.protocol().to_owned();
        self.sockets.insert(id, Some(ws));
        Ok(protocol)
    }

    fn ws_send(&mut self, id: u32, data: &[u8], binary: bool) -> Result<(), String> {
        if self.workers.busy {
            return Err("the WebSocket is closed".to_owned());
        }
        if self.door.link().network() == Network::Offline {
            return Err("the run is offline".to_owned());
        }
        let ws = self
            .sockets
            .get_mut(&id)
            .and_then(Option::as_mut)
            .ok_or_else(|| "the WebSocket is closed".to_owned())?;
        let r = if binary {
            ws.send_binary(data)
        } else {
            ws.send_text(&String::from_utf8_lossy(data))
        };
        r.map_err(|e| e.to_string())?;
        // The frame and its header.
        self.door.link_mut().sent(data.len() as u64 + 6);
        Ok(())
    }

    fn ws_close(&mut self, id: u32, code: u16, reason: &str) {
        if !self.workers.busy
            && let Some(Some(ws)) = self.sockets.get_mut(&id)
        {
            ws.close(if code == 1005 { 1000 } else { code }, reason);
        }
    }

    fn ws_any_open(&self) -> bool {
        !self.sockets.is_empty()
    }

    fn ws_poll(&mut self, wait_ms: u32) -> Vec<(u32, WsEvent)> {
        let mut out = Vec::new();
        let mut ids: Vec<u32> = self.sockets.keys().copied().collect();
        ids.sort_unstable();
        // In a branch, the sockets open when it was made stayed with the run it came from.
        ids.retain(|id| {
            let left_behind = matches!(self.sockets.get(id), Some(None));
            if left_behind {
                self.sockets.remove(id);
                out.push((*id, lost()));
            }
            !left_behind
        });
        // A connection that goes takes its sockets with it.
        if self.door.link().network() == Network::Offline {
            for id in ids {
                self.sockets.remove(&id);
                out.push((id, lost()));
            }
            return out;
        }
        // One pass that only takes what is already here, then (if the caller will wait) one that waits.
        let mut passes = if wait_ms > 0 { 2 } else { 1 };
        while passes > 0 && out.is_empty() && !ids.is_empty() {
            let each = if passes == 2 && wait_ms > 0 {
                std::time::Duration::ZERO
            } else {
                std::time::Duration::from_millis(u64::from(wait_ms) / ids.len() as u64)
            };
            passes -= 1;
            for id in &ids {
                let Some(Some(ws)) = self.sockets.get_mut(id) else {
                    continue;
                };
                match ws.poll(self.door, self.clock, each) {
                    Ok(messages) => {
                        let mut ended = false;
                        for m in messages {
                            out.push((
                                *id,
                                match m {
                                    WsMessage::Text(t) => WsEvent::Text(t),
                                    WsMessage::Binary(b) => WsEvent::Binary(b),
                                    WsMessage::Closed { code, reason } => {
                                        ended = true;
                                        WsEvent::Closed {
                                            code,
                                            reason,
                                            clean: code != 1006,
                                        }
                                    }
                                },
                            ));
                        }
                        if ended {
                            self.sockets.remove(id);
                        }
                    }
                    Err(e) => {
                        self.sockets.remove(id);
                        out.push((*id, WsEvent::Failed(e.to_string())));
                        out.push((*id, lost()));
                    }
                }
            }
        }
        out
    }

    fn worker_call(&mut self, call: PageCall) -> Result<(), String> {
        match call {
            PageCall::Register { script, scope } => self.register(&script, &scope),
            PageCall::Update { scope } => self.update(&scope),
            PageCall::Unregister { scope } => {
                self.unregister(&scope);
                Ok(())
            }
            PageCall::Post {
                scope,
                waiting,
                port,
                data,
            } => {
                self.post(&scope, waiting, port, &data);
                Ok(())
            }
        }
    }

    fn worker_events(&mut self) -> Vec<PageEvent> {
        if self.workers.busy {
            return Vec::new();
        }
        self.workers.take_events(&self.page_url)
    }

    fn fetch(&mut self, req: FetchRequest) -> Result<FetchResponse, String> {
        if req.url.contains('\u{E000}') || req.url.contains("%EE%80%80secret") {
            return Err("a secret cannot be put in an address".to_owned());
        }
        // Before any secret is put in: a worker sees only what the page's scripts saw.
        // A worker answers when it answers, from its cache at once or from the server in time.
        let mut took = 0;
        // A worker is handed bodies as text, so it is not asked about a form.
        let intercepted = match req.form {
            Some(_) => None,
            None => self.intercept(&req, &mut took),
        };
        let answer = match intercepted {
            Some(answer) => answer,
            None => self.timed_fetch(req, &mut took),
        };
        self.took_ms = took;
        answer
    }

    fn took_ms(&mut self) -> u32 {
        self.took_ms
    }
}

impl<R: Resolve> SessionNet<'_, R> {
    /// [`SessionNet::network_fetch`], adding to `took` what the connection would have taken.
    pub(super) fn timed_fetch(
        &mut self,
        req: FetchRequest,
        took: &mut u32,
    ) -> Result<FetchResponse, String> {
        let before = self.door.link().waited_ms();
        let answer = self.network_fetch(req);
        let waited = self.door.link().waited_ms().saturating_sub(before);
        *took = took.saturating_add(u32::try_from(waited).unwrap_or(u32::MAX));
        answer
    }

    /// The request as the server gets it.
    pub(super) fn network_fetch(&mut self, req: FetchRequest) -> Result<FetchResponse, String> {
        let url = Url::parse(&req.url).map_err(|_| "a bad address".to_owned())?;
        if url.as_str().contains("%EE%80%80secret") || req.url.contains('\u{E000}') {
            return Err("a secret cannot be put in an address".to_owned());
        }
        let target = Origin::of(&url).map_err(|_| "an address with no origin".to_owned())?;
        let content_type = req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.to_ascii_lowercase())
            .unwrap_or_default();
        let written = if content_type.contains("json") {
            Written::Json
        } else if content_type.contains("x-www-form-urlencoded") {
            // Some libraries send JSON under a form's content type.
            let json = req
                .body
                .as_deref()
                .is_some_and(|b| b.trim_start().starts_with(['{', '[']));
            if json { Written::Json } else { Written::Form }
        } else {
            Written::Plain
        };
        let mut headers = Vec::new();
        let mut carried = Carried::default();
        for (k, v) in &req.headers {
            if forbidden_header(k) {
                continue;
            }
            let value = self.substitute(v, &target, Written::Plain, &mut carried)?;
            headers.push((k.clone(), value));
        }
        let body = match (&req.form, &req.body) {
            (Some(_), _) if req.method == "GET" => {
                return Err("a GET request has no body".to_owned());
            }
            (Some(form), _) => {
                let (body, content_type) = self.form_body(form, &target, &mut carried)?;
                if !headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                {
                    headers.push(("Content-Type".into(), content_type));
                }
                body
            }
            (None, Some(b)) => self
                .substitute(b, &target, written, &mut carried)?
                .into_bytes(),
            (None, None) => Vec::new(),
        };
        for secret in std::mem::take(&mut carried.secrets) {
            self.door.hide_from_answers(secret);
        }
        // Asked for in pieces, no piece of an answer would match what was sent.
        if self.door.has_sent_secrets() {
            headers.retain(|(k, _)| {
                !k.eq_ignore_ascii_case("range") && !k.eq_ignore_ascii_case("if-range")
            });
        }
        let method = match req.method.as_str() {
            "GET" => Method::Get,
            "POST" => Method::Post,
            "PUT" => Method::Put,
            "PATCH" => Method::Patch,
            "DELETE" => Method::Delete,
            _ => return Err("an unsupported method".to_owned()),
        };
        let mode = match req.mode {
            "no-cors" => Mode::NoCors,
            "same-origin" => Mode::SameOrigin,
            "navigate" => Mode::Navigate,
            _ => Mode::Cors,
        };
        let credentials = match req.credentials {
            "omit" => Credentials::Omit,
            "include" => Credentials::Include,
            _ => Credentials::SameOrigin,
        };
        // A browser refuses to make such a request: whether it was redirected would show.
        if mode == Mode::NoCors && req.redirect != "follow" {
            return Err(UNSAID.to_owned());
        }
        let own = Origin::of(&self.page_url).map_err(|_| "no origin".to_owned())?;
        let asker_origin = own.clone();
        let mut asker = Asker::new(own, mode, credentials);
        if req.redirect != "follow" {
            asker = asker.holding_redirects();
        }
        if let Some(r) = referer(&self.page_url, &url) {
            headers.push(("Referer".into(), r));
        }
        let request = Request {
            method,
            headers,
            body,
            only_to: carried.only_to.unwrap_or_default(),
            cache: match req.cache {
                "no-store" => CacheUse::Skip,
                _ if mode == Mode::Navigate => CacheUse::Document,
                "no-cache" => CacheUse::Revalidate,
                _ => CacheUse::Default,
            },
        };
        self.connector.set_site(&origin_string(&asker_origin));
        // A worker passing a page load on asks as whoever started the load did.
        let asking = match (mode, &self.initiator) {
            (Mode::Navigate, Some(from)) => Asking::page_load(from.clone()),
            (Mode::Navigate, None) => Asking::late_load(),
            _ => Asking::part(asker_origin),
        };
        let mut jar = self.jar.borrow_mut();
        let mut lane = Lane::new(&mut jar, asking);
        let shown = redact_url(&url);
        let mut steps = Vec::new();
        let before = self.door.link().sent_bytes();
        let result = self.connector.request_for_page(
            self.door,
            url.as_str(),
            request,
            &mut asker,
            self.clock,
            &mut steps,
            Some(&mut lane),
        );
        let left = self.door.link().sent_bytes() > before;
        let lost = match &result {
            Err(FetchError::Link(d)) => Some(*d),
            _ => None,
        };
        *self.lost = lost.or(*self.lost);
        // A request the connection lost on its way out was not sent. One lost at a redirect was.
        // One the origin rules stopped before it was made (only a preflight, or nothing) was not.
        let held_back = matches!(result, Err(FetchError::Cors(_)))
            && steps.iter().all(|s| s.method == "OPTIONS");
        if carried.password && !held_back && (left || lost.is_none()) {
            let status = result.as_ref().ok().map(|(resp, _)| resp.status);
            self.passwords_sent.push(status);
        }
        for st in &steps {
            if st.cached {
                self.log.push(Event::Cached {
                    url: st.url.clone(),
                });
                continue;
            }
            self.log.push(Event::Request {
                method: st.method.to_owned(),
                url: st.url.clone(),
            });
            self.log.push(Event::Response {
                url: st.url.clone(),
                status: st.status,
            });
        }
        match result {
            Ok((resp, pinned)) => {
                let ct = resp.header("content-type").map(str::to_owned);
                let held = matches!(resp.status, 301 | 302 | 303 | 307 | 308)
                    && resp.header("location").is_some();
                if held && req.redirect == "error" {
                    return Err(UNSAID.to_owned());
                }
                // A worker is told where a held redirect leads, to pass it on. A page is not.
                if held && req.redirect == "manual" && !self.workers.busy {
                    return Ok(FetchResponse::held_redirect(req.url.clone()));
                }
                // A script tag runs what another origin sends, if it is offered as a script at all.
                if asker.tainting() == Tainting::Opaque
                    && req.destination == "script"
                    && !may_run(ct.as_deref(), resp.header("x-content-type-options"))
                {
                    return Err("a script of this type is not run from another origin".to_owned());
                }
                // Nothing else gets to see what an opaque answer holds.
                if asker.tainting() == Tainting::Opaque && req.destination != "script" {
                    return Ok(FetchResponse {
                        status: 0,
                        headers: Vec::new(),
                        body: String::new(),
                        url: String::new(),
                        redirected: false,
                        kind: "opaque",
                    });
                }
                Ok(FetchResponse {
                    status: resp.status,
                    headers: resp.headers.clone(),
                    body: decode(&resp.body, ct.as_deref()),
                    url: pinned.url().to_string(),
                    redirected: steps.iter().filter(|s| s.method != "OPTIONS").count() > 1,
                    kind: match asker.tainting() {
                        _ if held && req.redirect == "manual" => "opaqueredirect",
                        Tainting::Basic => "basic",
                        _ => "cors",
                    },
                })
            }
            Err(e) => {
                if let Some(code) = refusal_code(&e) {
                    self.log.push(Event::Refused {
                        url: shown.clone(),
                        code: code.to_owned(),
                    });
                } else if let Some(reason) = e.unanswered(&steps) {
                    self.log.push(Event::Failed {
                        method: req.method.clone(),
                        url: shown.clone(),
                        reason,
                    });
                }
                if let FetchError::Cors(why) = &e {
                    self.workers
                        .say("error", format!("request blocked: {why} ({shown})"));
                }
                // Why another origin's request failed says something about that origin: where it
                // redirected the signed-in user, or how it answered. The page is not told.
                let foreign = asker.tainting() != Tainting::Basic
                    || steps.iter().any(|s| (300..400).contains(&s.status));
                Err(if foreign && !matches!(e, FetchError::Link(_)) {
                    UNSAID.to_owned()
                } else {
                    e.to_string()
                })
            }
        }
    }
}

/// What a page is told of a failure it may not know the reason for.
const UNSAID: &str = "Failed to fetch";

/// Whether another origin's answer may run as a classic script: what a browser refuses, so that a
/// data file or a page cannot be read by running it.
fn may_run(content_type: Option<&str>, options: Option<&str>) -> bool {
    let essence = content_type
        .and_then(|c| c.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    // The HTML standard's list of JavaScript types.
    let script = matches!(
        essence.as_str(),
        "application/ecmascript"
            | "application/javascript"
            | "application/x-ecmascript"
            | "application/x-javascript"
            | "text/ecmascript"
            | "text/javascript"
            | "text/javascript1.0"
            | "text/javascript1.1"
            | "text/javascript1.2"
            | "text/javascript1.3"
            | "text/javascript1.4"
            | "text/javascript1.5"
            | "text/jscript"
            | "text/livescript"
            | "text/x-ecmascript"
            | "text/x-javascript"
    );
    if script {
        return true;
    }
    let data = ["image/", "audio/", "video/"]
        .iter()
        .any(|p| essence.starts_with(p))
        || matches!(
            essence.as_str(),
            "text/csv" | "text/html" | "text/xml" | "application/xml" | "application/json"
        )
        || essence.ends_with("+json")
        || essence.ends_with("+xml");
    let nosniff = options.is_some_and(|o| o.trim().eq_ignore_ascii_case("nosniff"));
    !data && !nosniff
}

/// What the log calls a request that never got an answer from the server.
fn refusal_code(e: &FetchError) -> Option<&'static str> {
    match e {
        FetchError::Refused(r) => Some(r.code()),
        FetchError::Link(d) => Some(d.code()),
        FetchError::Cors(_) => Some("cors"),
        _ => None,
    }
}

/// The most storage one run holds for all the origins it visits, in bytes.
const MAX_ALL_STORAGE: usize = 64 * 1024 * 1024;

/// The shortest a console line the runtime has cut can be.
const LONG_LINE: usize = 200;

/// What a page hears of a socket whose connection is gone.
fn lost() -> WsEvent {
    WsEvent::Closed {
        code: 1006,
        reason: String::new(),
        clean: false,
    }
}

/// Most sockets one page may hold open.
const MAX_SOCKETS: usize = 8;

impl<R: Resolve> SessionNet<'_, R> {
    fn ws_open_impl(&mut self, url: &str, protocols: &[String]) -> Result<WebSocket, String> {
        if url.contains('\u{E000}') || url.contains("%EE%80%80secret") {
            return Err("a secret cannot be put in an address".to_owned());
        }
        let http = Url::parse(&upgrade_origin_url(url).map_err(|e| e.to_string())?)
            .map_err(|_| "a bad address".to_owned())?;
        let own = Origin::of(&self.page_url).map_err(|_| "no origin".to_owned())?;
        let mut headers = vec![("Origin".to_owned(), origin_string(&own))];
        let mut jar = self.jar.borrow_mut();
        let lane = Lane::new(&mut jar, Asking::part(own));
        if let Some(c) = lane.cookie_header(&http, Method::Get, self.clock.page_ms()) {
            headers.push(("Cookie".to_owned(), c));
        }
        let shown = redact_url(&Url::parse(url).map_err(|_| "a bad address".to_owned())?);
        self.log.push(Event::Request {
            method: "GET".to_owned(),
            url: shown.clone(),
        });
        match self
            .connector
            .websocket(self.door, url, &headers, protocols, self.clock)
        {
            Ok(ws) => {
                self.log.push(Event::Response {
                    url: shown,
                    status: 101,
                });
                Ok(ws)
            }
            Err(e) => {
                if let Some(code) = refusal_code(&e) {
                    self.log.push(Event::Refused {
                        url: shown,
                        code: code.to_owned(),
                    });
                } else if let Some(reason) = e.unanswered(&[]) {
                    self.log.push(Event::Failed {
                        method: "GET".to_owned(),
                        url: shown,
                        reason,
                    });
                }
                Err(e.to_string())
            }
        }
    }
}

impl<R: Resolve> Session<R> {
    pub(super) fn net(&mut self) -> SessionNet<'_, R> {
        SessionNet {
            connector: &self.connector,
            door: &mut self.door,
            clock: &*self.clock,
            log: &mut self.log,
            jar: &self.jar,
            initiator: self.initiator.clone(),
            profiles: &self.profiles,
            uploads: &self.uploads,
            handed: &self.handed,
            passwords_sent: &mut self.passwords_sent,
            lost: &mut self.lost,
            secret_gen: self.secret_gen,
            time_zone: &self.time_zone,
            page_url: self
                .page
                .as_ref()
                .map(|p| p.url.clone())
                .unwrap_or_else(|| Url::parse("about:blank").expect("a fixed address")),
            sockets: &mut self.sockets,
            workers: &mut self.workers,
            took_ms: 0,
        }
    }

    /// Run `f` with the runtime and the session's network. The runtime is moved out for the call so
    /// the network can borrow the rest of the session.
    pub(super) fn with_runtime<T>(
        &mut self,
        f: impl FnOnce(&mut ScriptRuntime, &mut dyn Net) -> T,
    ) -> Option<T> {
        let mut rt = self.runtime.take()?;
        let out = {
            let mut net = self.net();
            f(&mut rt, &mut net)
        };
        self.keep_time(&rt);
        self.runtime = Some(rt);
        Some(out)
    }

    /// Bring the run's clock up to the page's, whose timers ran ahead of it, so that the next
    /// page does not start before this one ended. Only a stepped clock moves.
    fn keep_time(&self, rt: &ScriptRuntime) {
        let page = rt.date_now_ms() - EPOCH_BASE_MS;
        self.clock.reach(u64::try_from(page).unwrap_or(0));
    }

    /// What the open page's scripts listen to for a click, so a snapshot can offer it.
    pub(super) fn listening(&mut self) -> HashSet<NodeId> {
        self.runtime
            .as_mut()
            .map(|rt| rt.clickable().into_iter().collect())
            .unwrap_or_default()
    }

    /// Let pages run their scripts. Off by default: a lane that never asks sees exactly what it saw
    /// before scripts existed.
    pub fn enable_scripts(&mut self) {
        self.scripts_enabled = true;
    }

    pub fn scripts_enabled(&self) -> bool {
        self.scripts_enabled
    }

    /// Change the connection the run is tested over. A page that is open is told when it goes or
    /// comes back, and its sockets close when it goes.
    pub fn set_network(&mut self, network: Network) -> Result<(), ActError> {
        // A sheet the old connection lost may come over the new one.
        #[cfg(feature = "screenshot")]
        self.sheets.forget_missing();
        self.door.link_mut().set(network);
        if self.runtime.is_none() {
            self.sockets.clear();
            return Ok(());
        }
        self.feed_runtime();
        let online = network != Network::Offline;
        let report = self
            .with_runtime(|rt, net| {
                let mut r = rt.listen(0, net);
                r.merge(rt.set_online(online, net));
                r.merge(rt.settle(SETTLE_ACT_MS, net));
                r
            })
            .expect("checked");
        match self.after_scripts(report) {
            // A page that moves on hearing it is offline gets nowhere. The network is still set.
            Err(ActError::Load(LoadError::Fetch(FetchError::Link(_)))) => Ok(()),
            other => other.map(|_| ()),
        }
    }

    /// Let go of every password on the page. One typed for a try that was given back must not be
    /// sent later, by a handler that waits for the connection or a timer.
    pub(super) fn revoke_passwords(&mut self) {
        self.secret_gen = self.secret_gen.wrapping_add(1);
        let typed = &mut self.typed;
        self.secret_fields.retain(|id, (_, label)| {
            let keep = label != "pass";
            if !keep {
                typed.remove(id);
            }
            keep
        });
        self.feed_runtime();
    }

    /// Put away what the page stored, under its origin. Past the cap for the whole run, the origin
    /// left longest ago loses its storage.
    fn keep_storage(&mut self, rt: &mut ScriptRuntime) {
        let Ok(origin) = Origin::of(&rt.url()) else {
            return;
        };
        let origin = origin_string(&origin);
        let storage = rt.storage();
        self.storage.retain(|(o, _)| *o != origin);
        self.storage.push((origin, storage));
        let mut total: usize = self.storage.iter().map(|(_, s)| s.size()).sum();
        while total > MAX_ALL_STORAGE && self.storage.len() > 1 {
            total -= self.storage.remove(0).1.size();
        }
    }

    /// Called after a navigation: a fresh runtime over the new page, its scripts run.
    pub(super) fn start_scripts(&mut self) -> Result<bool, ActError> {
        // The previous page's runtime goes before a new one starts.
        if let Some(mut old) = self.runtime.take() {
            self.keep_storage(&mut old);
            drop(old);
            ekyuma_script::collect_garbage();
        }
        self.sockets.clear(); // and its sockets, which close with it
        if !self.scripts_enabled {
            return Ok(false);
        }
        // As in a browser, the page's sheets are had before its scripts can measure anything.
        #[cfg(feature = "screenshot")]
        self.styled();
        #[cfg(feature = "screenshot")]
        let layout = Some(self.layout());
        #[cfg(not(feature = "screenshot"))]
        let layout = None;
        let Some(page) = self.page.as_ref() else {
            return Ok(false);
        };
        let service = self.workers.service(&page.url);
        let cfg = Config {
            layout,
            window: self.window.get(),
            service,
            epoch_ms: EPOCH_BASE_MS + self.clock.page_ms() as i64,
            time_zone: self.time_zone.clone(),
            user_agent: "Ekyuma".to_owned(),
            online: self.door.link().network() != Network::Offline,
            storage: Origin::of(&page.url)
                .ok()
                .map(|o| origin_string(&o))
                .and_then(|origin| self.storage.iter().find(|(o, _)| *o == origin))
                .map(|(_, s)| s.clone())
                .unwrap_or_default(),
            history_length: self.history.len(),
            history_index: self.history.index(),
            history_state: self.history.state(),
            cookies: Some(page_cookies(&self.jar)),
            ..Config::default()
        };
        let mut rt = match ScriptRuntime::new(page.document.clone(), page.url.clone(), cfg) {
            Ok(rt) => rt,
            Err(e) => {
                self.console("error", &e.to_string());
                return Ok(false);
            }
        };
        rt.set_accept_dialogs(self.accept_dialogs);
        let report = {
            let mut net = self.net();
            let mut r = rt.run_page_scripts(&mut net);
            r.merge(rt.settle(SETTLE_LOAD_MS, &mut net));
            r.merge(rt.listen(LISTEN_LOAD_MS, &mut net));
            r
        };
        self.keep_time(&rt);
        self.runtime = Some(rt);
        self.after_scripts(report)
    }

    /// Let `ms` more of the page's own time pass, so that what it puts off until it is idle is
    /// asked for too.
    pub(super) fn settle_on(&mut self, ms: u32) -> Result<(), ActError> {
        if self.runtime.is_none() {
            return Ok(());
        }
        self.feed_runtime();
        let report = self
            .with_runtime(|rt, net| rt.settle(ms, net))
            .expect("checked");
        self.after_scripts(report).map(|_| ())
    }

    pub(super) fn console(&mut self, level: &str, text: &str) {
        // The script runtime cuts a long line before it gets here, through anything in it.
        let cut = text.chars().count() >= LONG_LINE;
        let mut text = self.scrub(text);
        if cut {
            let secrets: Vec<_> = self.profiles.values().flat_map(Profile::secrets).collect();
            text = scrub_cut(&secrets, &text, true);
        }
        self.log.push(Event::Console {
            level: level.to_owned(),
            text,
        });
    }

    /// Give the runtime what the agent has typed, and mark the secret fields so scripts read them empty.
    pub(super) fn feed_runtime(&mut self) {
        let Some(rt) = self.runtime.as_mut() else {
            return;
        };
        // A file box reads as browsers show it, so a script that empties it can be seen to.
        let mut text: Vec<(NodeId, String)> = self
            .attached
            .iter()
            .filter_map(|(id, labels)| {
                let file = self.uploads.get(labels.first()?)?;
                Some((*id, format!("C:\\fakepath\\{}", file.file_name())))
            })
            .collect();
        let mut checked = Vec::new();
        let mut secret = Vec::new();
        for (id, v) in &self.typed {
            match v {
                Value::Text(t) => text.push((*id, t.clone())),
                Value::Checked(c) => checked.push((*id, *c)),
                Value::Secret(_) => {
                    if let Some((profile, label)) = self.secret_fields.get(id) {
                        secret.push((*id, placeholder(profile, label, self.secret_gen)));
                    }
                }
            }
        }
        rt.set_accept_dialogs(self.accept_dialogs);
        let files = self.attached.iter().map(|(id, labels)| {
            let held = labels
                .iter()
                .filter_map(|l| self.uploads.get(l))
                .map(|f| HeldFile {
                    label: f.label().to_owned(),
                    name: f.file_name().to_owned(),
                    content_type: f.content_type().to_owned(),
                    size: f.len(),
                })
                .collect();
            (*id, held)
        });
        rt.set_files(files);
        rt.set_values(text, checked);
        rt.set_secret_fields(secret);
    }

    /// Take back the document and field values, log what the page said, and follow what it asked for.
    /// Returns whether the session navigated.
    pub(super) fn after_scripts(&mut self, report: Report) -> Result<bool, ActError> {
        let Some(rt) = self.runtime.as_ref() else {
            return Ok(false);
        };
        // Shadow trees are put where they show, so that the agent sees and can act on them.
        let doc = rt.with_document(|d| d.composed());
        let fields = rt.values();
        if let Some(page) = self.page.as_mut() {
            page.document = doc;
        }
        let secret: HashSet<NodeId> = self
            .typed
            .iter()
            .filter(|(_, v)| matches!(v, Value::Secret(_)))
            .map(|(k, _)| *k)
            .collect();
        for (id, t) in fields.text {
            // A script may empty a file box, as `form.reset()` does. It cannot put a file in one.
            let file_box = self.page.as_ref().is_some_and(|p| {
                p.document
                    .attr(id, "type")
                    .is_some_and(|t| t.eq_ignore_ascii_case("file"))
            });
            if file_box {
                if t.is_empty() || t == ekyuma_script::UNSET {
                    self.attached.remove(&id);
                }
            } else if secret.contains(&id) {
                continue;
            } else if t == ekyuma_script::UNSET {
                self.typed.remove(&id);
            } else {
                self.typed.insert(id, Value::Text(t));
            }
        }
        for (id, c) in fields.checked {
            self.typed.insert(id, Value::Checked(c));
        }
        for (kind, message, accepted) in &report.dialogs {
            if self.dialogs.len() >= MAX_DIALOGS {
                break;
            }
            // Scrubbed before it is cut, so a cut cannot leave half a secret behind.
            let message = self.scrub(message).chars().take(DIALOG_CHARS).collect();
            self.dialogs.push(Dialog {
                kind,
                message,
                accepted: *accepted,
            });
        }
        self.log_workers();
        for (level, text) in &report.console {
            self.console(level, text);
        }
        for e in &report.errors {
            self.console("error", e);
        }
        for u in &report.unsupported {
            self.console("unsupported", u);
        }
        let go = self.apply_history(&report.history);
        if self.chain >= MAX_CHAIN {
            if report.navigation.is_some() || !report.submits.is_empty() || go.is_some() {
                self.console(
                    "error",
                    "a page kept navigating; the session stopped following it",
                );
            }
            return Ok(false);
        }
        if self.chain == 0 {
            self.clicks_left = MAX_CLICKS;
        }
        self.chain += 1;
        let result = self.follow(report, go);
        self.chain -= 1;
        result
    }

    fn follow(&mut self, report: Report, go: Option<i32>) -> Result<bool, ActError> {
        if let Some(target) = report.navigation {
            let page = self.page.as_ref().ok_or(ActError::NoPage)?;
            let url = page
                .document
                .base_url(&page.url)
                .join(target.trim())
                .map_err(|_| ActError::NotApplicable("a script set an unusable address"))?;
            let req = self.with_referer(Request::get(), &url);
            let arrival = if report.replaces {
                Arrival::Replace
            } else {
                Arrival::New
            };
            let from = self.page_origin();
            // Not always a new page: the answer may be a file that was kept.
            let before = self.epoch;
            self.navigate(url.as_str(), req, arrival, from)?;
            return Ok(self.epoch != before);
        }
        if let Some(form) = report.submits.into_iter().next() {
            let before = self.epoch;
            self.submit(form, None)?;
            return Ok(self.epoch != before);
        }
        for (id, was_in) in report.clicks {
            if self.clicks_left == 0 {
                break;
            }
            self.clicks_left -= 1;
            let before = self.epoch;
            let left = self.page.as_ref().is_some_and(|p| {
                form::is_submit_control(&p.document, id) && form::owner(&p.document, id).is_none()
            });
            match was_in {
                // Taken out of its form since it was clicked: the form is still sent.
                Some(form) if left => self.request_submit(form, Some(id))?,
                _ => self.activate(id)?,
            };
            if self.epoch != before {
                return Ok(true);
            }
        }
        if let Some(to) = go.and_then(|n| self.history.step(n)) {
            let before = self.epoch;
            self.traverse(to)?;
            return Ok(self.epoch != before);
        }
        Ok(false)
    }

    /// A click from the agent: the page's listeners first, then the default action unless one cancelled it.
    pub(super) fn click(&mut self, id: NodeId) -> Result<Outcome, ActError> {
        self.click_with(id, false)
    }

    pub(super) fn click_with(&mut self, id: NodeId, by_key: bool) -> Result<Outcome, ActError> {
        // A browser tells a disabled control nothing: its listeners must not run.
        if let Some(page) = &self.page
            && is_disabled(&page.document, id)
        {
            return Err(ActError::Disabled);
        }
        if self.runtime.is_none() {
            return self.click_default(id);
        }
        self.feed_runtime();
        let was_disabled = self.is_disabled(id);
        let (prevented, report) = self
            .with_runtime(|rt, net| {
                let (prevented, mut r) = if by_key {
                    rt.click_by_key(id, net)
                } else {
                    rt.click(id, net)
                };
                r.merge(rt.settle(SETTLE_ACT_MS, net));
                r.merge(rt.listen(LISTEN_ACT_MS, net));
                (prevented, r)
            })
            .expect("checked");
        let (epoch, files) = (self.epoch, self.downloads.count());
        let navigated = self.after_scripts(report)?;
        if navigated || self.epoch != epoch {
            return Ok(self.outcome(true));
        }
        // A listener that already fetched a file is done: the default action would ask twice. One
        // that disables what was clicked (a button that stops a second send) leaves it with
        // nothing more to do: the click happened, so this is not the `disabled` refusal.
        if prevented || self.downloads.count() != files || (!was_disabled && self.is_disabled(id)) {
            return Ok(self.outcome(false));
        }
        self.activate(id)
    }

    fn is_disabled(&self, id: NodeId) -> bool {
        self.page
            .as_ref()
            .is_some_and(|p| p.document.attr(id, "disabled").is_some())
    }

    /// What a click does when nothing cancelled it. A submit button sends its form the way a
    /// browser does, telling the page first.
    fn activate(&mut self, id: NodeId) -> Result<Outcome, ActError> {
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        if form::is_submit_control(doc, id)
            && doc.attr(id, "disabled").is_none()
            && let Some(f) = form::owner(doc, id)
        {
            return self.request_submit(f, Some(id));
        }
        self.click_default(id)
    }

    /// Send a form as a person would: the page's `submit` listeners first, then the form itself
    /// unless one of them cancelled it or moved the page.
    pub(super) fn request_submit(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> Result<Outcome, ActError> {
        if self.runtime.is_none() {
            let page = self.page.as_ref().ok_or(ActError::NoPage)?;
            let refused =
                form::held_back(&page.document, form, submitter, &self.typed, &self.attached);
            if let Some(why) = refused {
                self.console("held", &why);
                return Ok(self.outcome(false));
            }
            return self.submit(form, submitter);
        }
        self.feed_runtime();
        let (prevented, report) = self
            .with_runtime(|rt, net| {
                let (prevented, mut r) = rt.submit(form, submitter, net);
                r.merge(rt.settle(SETTLE_ACT_MS, net));
                r.merge(rt.listen(LISTEN_ACT_MS, net));
                (prevented, r)
            })
            .expect("checked");
        let (epoch, files) = (self.epoch, self.downloads.count());
        let navigated = self.after_scripts(report)?;
        if navigated || self.epoch != epoch {
            return Ok(self.outcome(true));
        }
        if prevented || self.downloads.count() != files {
            return Ok(self.outcome(false));
        }
        self.submit(form, submitter)
    }

    /// Focus a field before writing into it, and take in what the page did about that. Says
    /// whether the page went somewhere else.
    pub(super) fn focus_field(&mut self, id: NodeId) -> Result<bool, ActError> {
        if self.runtime.is_none() {
            return Ok(false);
        }
        self.feed_runtime();
        let report = self
            .with_runtime(|rt, net| {
                let mut r = rt.focus(id, net);
                r.merge(rt.settle(SETTLE_ACT_MS, net));
                r
            })
            .expect("checked");
        let epoch = self.epoch;
        let navigated = self.after_scripts(report)?;
        Ok(navigated || self.epoch != epoch)
    }

    /// The agent changed a field: tell the page (`input`, `change`) and let it react.
    pub(super) fn script_changed(&mut self, id: NodeId) -> Result<bool, ActError> {
        if self.runtime.is_none() {
            return Ok(false);
        }
        self.feed_runtime();
        let report = self
            .with_runtime(|rt, net| {
                let mut r = rt.changed(id, net);
                r.merge(rt.settle(SETTLE_ACT_MS, net));
                r.merge(rt.listen(LISTEN_ACT_MS, net));
                r
            })
            .expect("checked");
        self.after_scripts(report)
    }

    /// Hear what has already arrived on the page's sockets, without waiting. A snapshot calls this
    /// first so it shows replies that came in between two calls.
    pub(super) fn drain_sockets(&mut self) -> Result<(), ActError> {
        if self.runtime.is_none() || self.sockets.is_empty() {
            return Ok(());
        }
        self.feed_runtime();
        let report = self
            .with_runtime(|rt, net| rt.listen(0, net))
            .expect("checked");
        self.after_scripts(report).map(|_| ())
    }

    /// Wait up to `ms` for the page to do something on its own: a message on a socket, a timer, a
    /// navigation. Returns how long it waited and whether anything happened. A page with nothing
    /// that could happen (no socket, no timer) returns at once.
    ///
    /// The time is real time, except on a stepped clock: there it is counted in steps of the
    /// page's own time, so a recorded run and its replay fire the same timers on any machine.
    pub fn wait(&mut self, ms: u32) -> Result<WaitOutcome, ActError> {
        let ms = ms.min(MAX_WAIT_MS);
        let stepped = self.clock.stepped();
        let started = std::time::Instant::now();
        let from = self.clock.page_ms();
        let mut steps_ms = 0;
        let waited = |steps_ms: u32| {
            if stepped {
                steps_ms
            } else {
                started.elapsed().as_millis().min(u128::from(MAX_WAIT_MS)) as u32
            }
        };
        let mut changed = false;
        loop {
            let left = ms.saturating_sub(waited(steps_ms));
            if left == 0 || self.runtime.is_none() {
                break;
            }
            let epoch = self.epoch;
            let sockets = !self.sockets.is_empty();
            let timers = self
                .runtime
                .as_mut()
                .is_some_and(ScriptRuntime::timers_pending);
            if !sockets && !timers {
                break;
            }
            self.feed_runtime();
            // A stepped wait listens as long as it counts, so that a socket whose server
            // takes real time is still waited for.
            let step = left.min(if stepped || timers { 50 } else { 100 });
            let listen = if timers && !stepped {
                10.min(step)
            } else {
                step
            };
            let tick = std::time::Instant::now();
            let report = self
                .with_runtime(|rt, net| {
                    let mut r = rt.listen(listen, net);
                    if timers {
                        // Off a stepped clock the page's time keeps pace with the machine's.
                        // Listening returns at once on a page with no socket, and timers run
                        // ahead of real time would have a page that asks every second ask
                        // hundreds of times in one.
                        let mut by = step;
                        if !stepped {
                            if r.messages == 0 {
                                let step = std::time::Duration::from_millis(u64::from(step));
                                std::thread::sleep(step.saturating_sub(tick.elapsed()));
                            }
                            // A message cuts a turn short: only the time that passed is counted.
                            by = tick.elapsed().as_millis().clamp(1, u128::from(step)) as u32;
                        }
                        r.merge(rt.advance(by, net));
                    }
                    r
                })
                .expect("checked");
            steps_ms += step;
            self.clock.reach(from + u64::from(steps_ms));
            let happened = report.messages > 0
                || report.timers_fired > 0
                || report.navigation.is_some()
                || !report.clicks.is_empty()
                || !report.submits.is_empty();
            self.after_scripts(report)?;
            if happened || self.epoch != epoch {
                changed = true;
                break;
            }
        }
        Ok(WaitOutcome {
            waited_ms: waited(steps_ms),
            changed,
        })
    }
}

/// What a `wait` came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitOutcome {
    pub waited_ms: u32,
    pub changed: bool,
}
