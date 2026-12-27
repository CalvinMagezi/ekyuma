//! What a run spent on its connection and what broke, gathered in one place for the agent.

use ekyuma_core::Event;

use super::{Resolve, Session, Usage};

/// The most addresses, failures and errors named.
const MOST_HEAVY: usize = 10;
const MOST_FAILED: usize = 20;
const MOST_ERRORS: usize = 10;

/// An address and what it came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub url: String,
    /// For a failure, what happened: `offline`, `dropped`, `answer_lost`, `status 500`, `cors`.
    pub why: Option<String>,
    pub bytes: u64,
    pub times: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub usage: Usage,
    /// Requests that left the machine or tried to connect, each redirect hop counted, and those
    /// the run's HTTP cache answered instead.
    pub requests: usize,
    pub from_cache: usize,
    /// What did not work: first what the connection lost, at the address it happened to, then
    /// refusals and error statuses. Each group is in the order met.
    pub failed: Vec<Line>,
    /// What cost the most, the most first.
    pub heaviest: Vec<Line>,
    /// Errors from the pages' and workers' consoles, each once, the latest last. Page text.
    pub errors: Vec<String>,
}

fn add(lines: &mut Vec<Line>, url: &str, why: Option<String>, bytes: u64) {
    match lines.iter_mut().find(|l| l.url == url && l.why == why) {
        Some(l) => {
            l.bytes += bytes;
            l.times += 1;
        }
        None => lines.push(Line {
            url: url.to_owned(),
            why,
            bytes,
            times: 1,
        }),
    }
}

impl<R: Resolve> Session<R> {
    pub fn account(&self) -> Account {
        let spent = self.connector.spent();
        let mut heaviest = Vec::new();
        let mut failed = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        let mut from_cache = 0;
        let mut requests = 0;
        for s in &spent {
            if let Some(why) = s.failed {
                add(&mut failed, &s.url, Some(why.to_owned()), 0);
            }
            // A dropped request never left; a failed connection was still tried.
            if s.sent || s.failed != Some("dropped") {
                requests += 1;
                add(&mut heaviest, &s.url, None, s.bytes);
            }
        }
        for event in self.log.events() {
            match event {
                Event::Cached { .. } => from_cache += 1,
                // The ledger has these at the hop they happened to. The log names the first.
                Event::Refused { code, .. } if code == "dropped" || code == "answer_lost" => {}
                Event::Refused { url, code } => add(&mut failed, url, Some(code.clone()), 0),
                Event::Response { url, status } if *status >= 400 => {
                    add(&mut failed, url, Some(format!("status {status}")), 0);
                }
                Event::Console { level, text } if level == "error" => {
                    errors.retain(|e| e != text);
                    errors.push(text.clone());
                }
                _ => {}
            }
        }
        heaviest.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.url.cmp(&b.url)));
        heaviest.truncate(MOST_HEAVY);
        failed.truncate(MOST_FAILED);
        errors.drain(..errors.len().saturating_sub(MOST_ERRORS));
        Account {
            usage: self.usage(),
            requests,
            from_cache,
            failed,
            heaviest,
            errors,
        }
    }
}
