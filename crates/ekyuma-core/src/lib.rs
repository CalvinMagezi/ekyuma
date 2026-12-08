//! The engine core.
//!
//! Two ideas live here because every other crate depends on them:
//!
//! * [`Secret`]: a value that can be used inside the engine but never printed, serialised or
//!   written to a log. Anything that leaves the engine (the agent API, the event log, a trace)
//!   sees `[secret:<name>]` instead.
//! * [`EventLog`]: one typed, append-only stream of everything that happened in a page. It is the
//!   recording: replay is a fold over it, and a reviewing agent reads it directly.

use serde::{Serialize, Serializer};
use std::fmt;

/// A labelled secret. The value is reachable only through [`Secret::expose`], whose name makes
/// every use easy to find in review. `Debug`, `Display` and `Serialize` all print the label.
pub struct Secret {
    name: String,
    value: String,
}

impl Secret {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The real value. Only the network stack and the form-filling code may call this, and only
    /// after checking the page's origin against the profile's pinned origins.
    pub fn expose(&self) -> &str {
        &self.value
    }

    /// The text every outside surface shows instead of the value.
    pub fn redacted(&self) -> String {
        format!("[secret:{}]", self.name)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.redacted())
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.redacted())
    }
}

impl Serialize for Secret {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.redacted())
    }
}

/// One thing that happened in a page. Kept small on purpose: more kinds are added as the
/// engine grows, never removed, so old logs stay readable.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Navigate {
        url: String,
    },
    Request {
        method: String,
        url: String,
    },
    Response {
        url: String,
        status: u16,
    },
    /// The policy door or the connector said no. `url` is log-safe, `code` is `Refusal::code`.
    Refused {
        url: String,
        code: String,
    },
    Action {
        verb: String,
        target: String,
    },
    Console {
        level: String,
        text: String,
    },
}

/// Append-only, in order. There is no way to remove or change an entry.
#[derive(Debug, Default)]
pub struct EventLog {
    events: Vec<Event>,
}

impl EventLog {
    pub fn push(&mut self, event: Event) {
        self.events.push(event);
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// One JSON object per line, the format a reviewer or the replay tool reads.
    pub fn to_json_lines(&self) -> String {
        self.events
            .iter()
            .filter_map(|e| serde_json::to_string(e).ok())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANARY: &str = "canary-7f3a91-do-not-print";

    #[test]
    fn a_secret_never_prints_or_serialises() {
        let s = Secret::new("login.password", CANARY);
        assert!(!format!("{s}").contains(CANARY));
        assert!(!format!("{s:?}").contains(CANARY));
        assert!(!serde_json::to_string(&s).unwrap().contains(CANARY));
        assert_eq!(s.expose(), CANARY);
    }

    #[test]
    fn a_secret_inside_an_event_text_is_the_callers_to_redact_but_the_label_is_stable() {
        let s = Secret::new("login.password", CANARY);
        let mut log = EventLog::default();
        log.push(Event::Action {
            verb: "fill".into(),
            target: format!("password field with {s}"),
        });
        let out = log.to_json_lines();
        assert!(out.contains("[secret:login.password]"));
        assert!(!out.contains(CANARY));
    }

    #[test]
    fn the_log_is_in_order_and_one_object_per_line() {
        let mut log = EventLog::default();
        log.push(Event::Navigate {
            url: "http://example.test/".into(),
        });
        log.push(Event::Response {
            url: "http://example.test/".into(),
            status: 200,
        });
        let out = log.to_json_lines();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("\"kind\":\"navigate\""));
        assert!(lines[1].contains("\"status\":200"));
    }
}
