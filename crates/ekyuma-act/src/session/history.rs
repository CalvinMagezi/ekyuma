//! The run's history: the entries that `back`, a fragment link and a page's `history` move through.
//! Entries of one loaded document are moved between without loading; the others are loaded again.

use ekyuma_connect::Request;
use ekyuma_net::{Origin, Resolve};
use ekyuma_script::HistoryOp;
use url::Url;

use super::{ActError, Arrival, Outcome, Session};

/// The most entries kept. The oldest go first.
const MAX_ENTRIES: usize = 50;
/// And the most state they hold between them, in bytes.
const MAX_STATE: usize = 8 * 1024 * 1024;

pub(super) struct Entry {
    pub url: Url,
    /// The load this entry belongs to: the session's epoch then.
    pub document: u32,
    /// The state the page left on it, as JSON.
    pub state: Option<String>,
}

#[derive(Default)]
pub(super) struct History {
    entries: Vec<Entry>,
    at: usize,
}

impl History {
    pub fn len(&self) -> u32 {
        self.entries.len() as u32
    }

    pub fn index(&self) -> u32 {
        self.at as u32
    }

    pub fn state(&self) -> Option<String> {
        self.entries.get(self.at).and_then(|e| e.state.clone())
    }

    /// A new entry after this one. Anything forward of here is gone.
    pub fn push(&mut self, entry: Entry) {
        if !self.entries.is_empty() {
            self.entries.truncate(self.at + 1);
        }
        self.entries.push(entry);
        self.at = self.entries.len() - 1;
        self.trim();
    }

    /// The entry here becomes `entry`.
    pub fn replace(&mut self, entry: Entry) {
        match self.entries.get_mut(self.at) {
            Some(here) => *here = entry,
            None => self.entries.push(entry),
        }
        self.trim();
    }

    /// The entry `delta` steps from here, if there is one.
    pub fn step(&self, delta: i32) -> Option<usize> {
        let to = self.at.checked_add_signed(delta as isize)?;
        (delta != 0 && to < self.entries.len()).then_some(to)
    }

    /// Entry `to` was loaded again, as `document`, at `url`.
    pub fn arrive(&mut self, to: usize, document: u32, url: Url) {
        if let Some(e) = self.entries.get_mut(to) {
            e.document = document;
            e.url = url;
            self.at = to;
        }
    }

    fn trim(&mut self) {
        let size = |e: &Entry| e.state.as_ref().map_or(0, String::len);
        let mut total: usize = self.entries.iter().map(size).sum();
        while self.entries.len() > 1 && (self.entries.len() > MAX_ENTRIES || total > MAX_STATE) {
            // The far end from here: the oldest, unless the run has gone all the way back.
            let gone = if self.at > 0 {
                self.at -= 1;
                self.entries.remove(0)
            } else {
                self.entries.pop().expect("more than one")
            };
            total -= size(&gone);
        }
    }
}

impl<R: Resolve> Session<R> {
    /// Move to entry `to`. Within the loaded document the page is told and nothing is loaded.
    pub(super) fn traverse(&mut self, to: usize) -> Result<Outcome, ActError> {
        let entry = &self.history.entries[to];
        let (url, state) = (entry.url.clone(), entry.state.clone());
        if entry.document != self.epoch {
            let req = self.with_referer(Request::get(), &url);
            return self.navigate(url.as_str(), req, Arrival::Entry(to));
        }
        self.history.at = to;
        self.show(url, state)
    }

    /// A link that changes only the fragment: a new entry of the same document.
    pub(super) fn follow_fragment(&mut self, url: Url) -> Result<Outcome, ActError> {
        self.history.push(Entry {
            url: url.clone(),
            document: self.epoch,
            state: None,
        });
        self.show(url, None)
    }

    /// Show another address of the loaded document, and let the page answer.
    fn show(&mut self, url: Url, state: Option<String>) -> Result<Outcome, ActError> {
        if let Some(page) = self.page.as_mut() {
            page.url = url.clone();
        }
        let (length, index) = (self.history.len(), self.history.index());
        self.feed_runtime();
        let report = self.with_runtime(|rt, net| {
            let mut r = rt.traverse(url, length, index, state, net);
            r.merge(rt.settle(super::scripts::SETTLE_ACT_MS, net));
            r.merge(rt.listen(super::scripts::LISTEN_ACT_MS, net));
            r
        });
        let epoch = self.epoch;
        if let Some(report) = report {
            self.after_scripts(report)?;
        }
        Ok(self.outcome(self.epoch != epoch))
    }

    /// Take in what a page's scripts did to the history without loading anything. Returns how far
    /// they asked to move, which happens after.
    pub(super) fn apply_history(&mut self, ops: &[HistoryOp]) -> Option<i32> {
        let mut go = None;
        for op in ops {
            let (url, state, replace) = match op {
                HistoryOp::Push { url, state } => (url, state, false),
                HistoryOp::Replace { url, state } => (url, state, true),
                HistoryOp::Go(n) => {
                    go = Some(*n);
                    continue;
                }
            };
            let document = self.epoch;
            let Some(page) = self.page.as_mut() else {
                continue;
            };
            // Held to the origin here too: logins and requests go by the page's address.
            let Ok(url) = Url::parse(url) else { continue };
            if !matches!((Origin::of(&url), Origin::of(&page.url)), (Ok(a), Ok(b)) if a == b) {
                continue;
            }
            page.url = url.clone();
            let entry = Entry {
                url,
                document,
                state: state.clone(),
            };
            if replace {
                self.history.replace(entry);
            } else {
                self.history.push(entry);
            }
        }
        go
    }
}
