//! What a run spent on its connection, for an agent judging what a site costs to use. What broke
//! is read from the log by [`ekyuma_core::Problems`].

use std::collections::BTreeMap;

use ekyuma_core::Event;

use super::{Resolve, Session, Usage};

/// The most addresses named.
const MOST_HEAVY: usize = 10;

/// An address and what it came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub url: String,
    pub bytes: u64,
    pub times: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub usage: Usage,
    /// Requests that left the machine, each redirect hop counted, and those the run's HTTP cache
    /// answered instead.
    pub requests: usize,
    pub from_cache: usize,
    /// What cost the most, the most first.
    pub heaviest: Vec<Line>,
}

impl<R: Resolve> Session<R> {
    pub fn account(&self) -> Account {
        let spent = self.connector.spent();
        let mut by_url: BTreeMap<&str, (u64, u32)> = BTreeMap::new();
        for s in &spent {
            let line = by_url.entry(&s.url).or_default();
            line.0 += s.bytes;
            line.1 += 1;
        }
        let mut heaviest: Vec<Line> = by_url
            .into_iter()
            .map(|(url, (bytes, times))| Line {
                url: url.to_owned(),
                bytes,
                times,
            })
            .collect();
        // Stable, so equal costs stay in address order.
        heaviest.sort_by_key(|l| std::cmp::Reverse(l.bytes));
        heaviest.truncate(MOST_HEAVY);
        let cached = |e: &&Event| matches!(e, Event::Cached { .. });
        Account {
            usage: self.usage(),
            requests: spent.len(),
            from_cache: self.log.events().iter().filter(cached).count(),
            heaviest,
        }
    }
}
