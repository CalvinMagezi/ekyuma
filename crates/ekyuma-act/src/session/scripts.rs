//! Page scripts inside a session: starting a runtime for each page, sending it the agent's clicks and
//! typing, and taking back what it did. Off unless the lane asked for scripts.

use std::collections::HashSet;

use ekyuma_connect::Request;
use ekyuma_core::Event;
use ekyuma_dom::{NodeId, fetch_text};
use ekyuma_script::{Config, Report, ScriptRuntime};
use ekyuma_snapshot::Value;

use super::{ActError, Outcome, Resolve, Session};

/// How much virtual time a page gets to settle after it loads, and after each action.
const SETTLE_LOAD_MS: u32 = 2_000;
const SETTLE_ACT_MS: u32 = 1_000;
/// Navigations a script may chain before the session stops following them.
const MAX_CHAIN: u8 = 5;
/// 2026-01-01T00:00:00Z: the page's `Date` starts here, plus the run clock.
const EPOCH_BASE_MS: i64 = 1_767_225_600_000;

impl<R: Resolve> Session<R> {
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
        let mut report = {
            let connector = &self.connector;
            let door = &mut self.door;
            let clock = &*self.clock;
            let log = &mut self.log;
            let jar = &mut self.jar;
            rt.run_page_scripts(&mut |u: &str| {
                fetch_text(connector, door, u, clock, log, Some(&mut *jar))
                    .map_err(|e| e.to_string())
            })
        };
        report.merge(rt.settle(SETTLE_LOAD_MS));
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
                Value::Secret(_) => secret.push(*id),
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
        let (prevented, mut report) = self.runtime.as_mut().expect("checked").click(id);
        report.merge(
            self.runtime
                .as_mut()
                .expect("checked")
                .settle(SETTLE_ACT_MS),
        );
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
        let rt = self.runtime.as_mut().expect("checked");
        let mut report = rt.changed(id);
        report.merge(rt.settle(SETTLE_ACT_MS));
        self.after_scripts(report)
    }
}
