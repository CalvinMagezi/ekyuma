//! Page scripts inside a session: starting a runtime for each page, sending it the agent's clicks and
//! typing, and taking back what it did. Off unless the lane asked for scripts.

use std::collections::HashSet;

use ekyuma_connect::{Clock, Connector, FetchError, Method, Request};
use ekyuma_core::{Event, EventLog};
use ekyuma_dom::{NodeId, decode};
use ekyuma_net::{Door, Origin, redact_url};
use ekyuma_script::{Config, FetchRequest, FetchResponse, Net, Report, ScriptRuntime};
use ekyuma_snapshot::Value;
use url::Url;

use super::{ActError, CookieJar, Outcome, Profile, Resolve, Session, origin_string, referer};
use std::collections::HashMap;

/// How much virtual time a page gets to settle after it loads, and after each action.
const SETTLE_LOAD_MS: u32 = 2_000;
const SETTLE_ACT_MS: u32 = 1_000;
/// Navigations a script may chain before the session stops following them.
const MAX_CHAIN: u8 = 5;
/// 2026-01-01T00:00:00Z: the page's `Date` starts here, plus the run clock.
const EPOCH_BASE_MS: i64 = 1_767_225_600_000;

/// The placeholder a page script reads from a field that holds a secret. The host swaps it for the
/// real value only inside a request it has checked against the profile's origins.
fn placeholder(profile: &str, label: &str) -> String {
    format!("\u{E000}secret:{profile}/{label}\u{E001}")
}

/// What a page's network calls go through: the policy door, the lane's cookie jar and the secret rules.
struct SessionNet<'a, R: Resolve> {
    connector: &'a Connector,
    door: &'a mut Door<R>,
    clock: &'a dyn Clock,
    log: &'a mut EventLog,
    jar: &'a mut CookieJar,
    profiles: &'a HashMap<String, Profile>,
    page_url: Url,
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
    /// in its own encoding. `json` escapes the secret for a JSON string.
    fn substitute(&self, text: &str, target: &Origin, json: bool) -> Result<String, String> {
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
                (
                    after[..end].replace("%2F", "/").replace("%2f", "/"),
                    &after[end + CLOSE_ENC.len()..],
                )
            } else {
                let end = after.find(CLOSE).ok_or("a broken secret placeholder")?;
                (after[..end].to_owned(), &after[end + CLOSE.len_utf8()..])
            };
            let (profile, label) = name.split_once('/').ok_or("a broken secret placeholder")?;
            let p = self.profiles.get(profile).ok_or("no such profile")?;
            if !p.allows(target) || !p.allows(&page_origin) {
                return Err("the profile does not allow its secrets on this origin".to_owned());
            }
            let secret = p.secret(label).ok_or("the profile has no such secret")?;
            if encoded {
                out.push_str(
                    &url::form_urlencoded::byte_serialize(secret.expose().as_bytes())
                        .collect::<String>(),
                );
            } else if json {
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
    fn fetch(&mut self, req: FetchRequest) -> Result<FetchResponse, String> {
        let url = Url::parse(&req.url).map_err(|_| "a bad address".to_owned())?;
        if url.as_str().contains("%EE%80%80secret") || req.url.contains('\u{E000}') {
            return Err("a secret cannot be put in an address".to_owned());
        }
        let target = Origin::of(&url).map_err(|_| "an address with no origin".to_owned())?;
        let json = req.headers.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("content-type") && v.to_ascii_lowercase().contains("json")
        });
        let mut headers = Vec::new();
        for (k, v) in &req.headers {
            if k.eq_ignore_ascii_case("cookie")
                || k.eq_ignore_ascii_case("host")
                || k.eq_ignore_ascii_case("content-length")
            {
                continue;
            }
            headers.push((k.clone(), self.substitute(v, &target, false)?));
        }
        let body = match &req.body {
            Some(b) => self.substitute(b, &target, json)?.into_bytes(),
            None => Vec::new(),
        };
        let method = match req.method.as_str() {
            "GET" => Method::Get,
            "POST" => Method::Post,
            "PUT" => Method::Put,
            "PATCH" => Method::Patch,
            "DELETE" => Method::Delete,
            _ => return Err("an unsupported method".to_owned()),
        };
        if method != Method::Get {
            headers.push((
                "Origin".into(),
                origin_string(&Origin::of(&self.page_url).map_err(|_| "no origin".to_owned())?),
            ));
        }
        if let Some(r) = referer(&self.page_url, &url) {
            headers.push(("Referer".into(), r));
        }
        let request = Request {
            method,
            headers,
            body,
        };
        let shown = redact_url(&url);
        let mut steps = Vec::new();
        let result = self.connector.request_with(
            self.door,
            url.as_str(),
            request,
            self.clock,
            &mut steps,
            Some(&mut *self.jar),
        );
        for st in &steps {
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
                Ok(FetchResponse {
                    status: resp.status,
                    headers: resp.headers.clone(),
                    body: decode(&resp.body, ct.as_deref()),
                    url: pinned.url().to_string(),
                })
            }
            Err(e) => {
                if let FetchError::Refused(r) = &e {
                    self.log.push(Event::Refused {
                        url: shown,
                        code: r.code().to_owned(),
                    });
                }
                Err(e.to_string())
            }
        }
    }
}

impl<R: Resolve> Session<R> {
    fn net(&mut self) -> SessionNet<'_, R> {
        SessionNet {
            connector: &self.connector,
            door: &mut self.door,
            clock: &*self.clock,
            log: &mut self.log,
            jar: &mut self.jar,
            profiles: &self.profiles,
            page_url: self
                .page
                .as_ref()
                .map(|p| p.url.clone())
                .unwrap_or_else(|| Url::parse("about:blank").expect("a fixed address")),
        }
    }

    /// Run `f` with the runtime and the session's network. The runtime is moved out for the call so
    /// the network can borrow the rest of the session.
    fn with_runtime<T>(
        &mut self,
        f: impl FnOnce(&mut ScriptRuntime, &mut dyn Net) -> T,
    ) -> Option<T> {
        let mut rt = self.runtime.take()?;
        let out = {
            let mut net = self.net();
            f(&mut rt, &mut net)
        };
        self.runtime = Some(rt);
        Some(out)
    }

    /// Let pages run their scripts. Off by default: a lane that never asks sees exactly what it saw
    /// before scripts existed.
    pub fn enable_scripts(&mut self) {
        self.scripts_enabled = true;
    }

    pub fn scripts_enabled(&self) -> bool {
        self.scripts_enabled
    }

    /// Called after a navigation: a fresh runtime over the new page, its scripts run.
    pub(super) fn start_scripts(&mut self) -> Result<bool, ActError> {
        self.runtime = None; // frees the previous page's runtime before a new one starts
        if !self.scripts_enabled {
            return Ok(false);
        }
        let Some(page) = self.page.as_ref() else {
            return Ok(false);
        };
        let cfg = Config {
            epoch_ms: EPOCH_BASE_MS + self.clock.now_ms() as i64,
            user_agent: "Ekyuma".to_owned(),
            ..Config::default()
        };
        let mut rt = match ScriptRuntime::new(page.document.clone(), page.url.clone(), cfg) {
            Ok(rt) => rt,
            Err(e) => {
                self.console("error", &e.to_string());
                return Ok(false);
            }
        };
        let report = {
            let mut net = self.net();
            let mut r = rt.run_page_scripts(&mut net);
            r.merge(rt.settle(SETTLE_LOAD_MS, &mut net));
            r
        };
        self.runtime = Some(rt);
        self.after_scripts(report)
    }

    fn console(&mut self, level: &str, text: &str) {
        let text = self.scrub(text);
        self.log.push(Event::Console {
            level: level.to_owned(),
            text,
        });
    }

    /// Give the runtime what the agent has typed, and mark the secret fields so scripts read them empty.
    fn feed_runtime(&mut self) {
        let Some(rt) = self.runtime.as_mut() else {
            return;
        };
        let mut text = Vec::new();
        let mut checked = Vec::new();
        let mut secret = Vec::new();
        for (id, v) in &self.typed {
            match v {
                Value::Text(t) => text.push((*id, t.clone())),
                Value::Checked(c) => checked.push((*id, *c)),
                Value::Secret(_) => {
                    if let Some((profile, label)) = self.secret_fields.get(id) {
                        secret.push((*id, placeholder(profile, label)));
                    }
                }
            }
        }
        rt.set_values(text, checked);
        rt.set_secret_fields(secret);
    }

    /// Take back the document and field values, log what the page said, and follow what it asked for.
    /// Returns whether the session navigated.
    fn after_scripts(&mut self, report: Report) -> Result<bool, ActError> {
        let Some(rt) = self.runtime.as_ref() else {
            return Ok(false);
        };
        let doc = rt.with_document(|d| d.clone());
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
            if !secret.contains(&id) {
                self.typed.insert(id, Value::Text(t));
            }
        }
        for (id, c) in fields.checked {
            self.typed.insert(id, Value::Checked(c));
        }
        for (level, text) in &report.console {
            self.console(level, text);
        }
        for e in &report.errors {
            self.console("error", e);
        }
        for u in &report.unsupported {
            self.console("unsupported", u);
        }
        if self.chain >= MAX_CHAIN {
            if report.navigation.is_some() || !report.submits.is_empty() {
                self.console(
                    "error",
                    "a page kept navigating; the session stopped following it",
                );
            }
            return Ok(false);
        }
        self.chain += 1;
        let result = self.follow(report);
        self.chain -= 1;
        result
    }

    fn follow(&mut self, report: Report) -> Result<bool, ActError> {
        if let Some(target) = report.navigation {
            let page = self.page.as_ref().ok_or(ActError::NoPage)?;
            let url = page
                .url
                .join(target.trim())
                .map_err(|_| ActError::NotApplicable("a script set an unusable address"))?;
            let req = self.with_referer(Request::get(), &url);
            self.navigate(url.as_str(), req, true)?;
            return Ok(true);
        }
        if let Some(form) = report.submits.into_iter().next() {
            self.submit(form, None)?;
            return Ok(true);
        }
        for id in report.clicks {
            let before = self.epoch;
            self.click_default(id)?;
            if self.epoch != before {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A click from the agent: the page's listeners first, then the default action unless one cancelled it.
    pub(super) fn click(&mut self, id: NodeId) -> Result<Outcome, ActError> {
        if self.runtime.is_none() {
            return self.click_default(id);
        }
        self.feed_runtime();
        let (prevented, report) = self
            .with_runtime(|rt, net| {
                let (prevented, mut r) = rt.click(id, net);
                r.merge(rt.settle(SETTLE_ACT_MS, net));
                (prevented, r)
            })
            .expect("checked");
        let epoch = self.epoch;
        let navigated = self.after_scripts(report)?;
        if navigated || self.epoch != epoch {
            return Ok(self.outcome(true));
        }
        if prevented {
            return Ok(self.outcome(false));
        }
        self.click_default(id)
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
                r
            })
            .expect("checked");
        self.after_scripts(report)
    }
}
