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

    /// `text` with every copy of the value replaced by the label, in the plain, percent-encoded and
    /// base64 spellings a page might echo it in. The value itself never leaves this method. An empty
    /// secret scrubs nothing.
    pub fn scrub(&self, text: &str) -> String {
        if self.value.is_empty() {
            return text.to_owned();
        }
        let label = self.redacted();
        let mut spellings = vec![
            self.value.clone(),
            percent_encode(&self.value),
            base64(self.value.as_bytes()),
        ];
        spellings.sort_by_key(|s| std::cmp::Reverse(s.len()));
        spellings.dedup();
        let mut out = text.to_owned();
        for sp in spellings {
            out = out.replace(&sp, &label);
        }
        out
    }

    /// Whether `text` still shows the value once the gaps a page can put inside a word (spaces,
    /// line breaks, zero-width marks) are closed. For text that is about to be seen as a picture,
    /// where [`Secret::scrub`] cannot reach a value written that way. A value under six characters
    /// is not looked for like this: it would turn up by chance in ordinary numbers.
    pub fn shows_through(&self, text: &str) -> bool {
        let value = closed_up(&self.value);
        value.chars().count() >= 6 && closed_up(text).contains(&value)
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

/// `s` without whitespace or characters that draw as nothing.
fn closed_up(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !(c.is_whitespace()
                || matches!(c,
                    '\u{ad}' | '\u{34f}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                    | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{feff}'))
        })
        .collect()
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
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
    fn scrub_removes_every_spelling_and_keeps_the_rest() {
        let s = Secret::new("login", "p@ss w0rd");
        let text = "plain p@ss w0rd, encoded p%40ss%20w0rd, b64 cEBzcyB3MHJk, end";
        let out = s.scrub(text);
        assert_eq!(
            out,
            "plain [secret:login], encoded [secret:login], b64 [secret:login], end"
        );
        assert_eq!(Secret::new("e", "").scrub("abc"), "abc");
    }

    #[test]
    fn a_value_written_with_gaps_shows_through() {
        let s = Secret::new("p", "correct horse");
        assert!(s.shows_through("cor\u{200b}rect\n  horse"));
        assert!(!s.shows_through("correct house"));
        assert!(!Secret::new("pin", "1234").shows_through("12 34"));
    }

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
