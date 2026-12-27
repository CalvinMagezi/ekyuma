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

mod problems;
mod scrub;
pub use problems::{Broken, Problems, Said};
pub use scrub::{scrub_all, scrub_cut};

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

    /// `text` with every copy of the value replaced by the label, in the spellings a page might echo
    /// it in. An empty secret scrubs nothing. A run with more than one secret uses [`scrub_all`].
    pub fn scrub(&self, text: &str) -> String {
        String::from_utf8_lossy(&scrub_all(&[self], text.as_bytes())).into_owned()
    }

    /// Whether `text` still shows the value once the gaps a page can put inside a word (spaces,
    /// line breaks, zero-width marks) are closed. For text that is about to be seen as a picture,
    /// where [`Secret::scrub`] cannot reach a value written that way. A value under six characters
    /// is not looked for like this: it would turn up by chance in ordinary numbers.
    pub fn shows_through(&self, text: &str) -> bool {
        let value = closed_up(&self.value);
        value.chars().count() >= 6 && closed_up(text).contains(&value)
    }

    /// Whether the value can be taken out of a server's answer without breaking the page that
    /// answer is: six characters or more, and neither one plain word nor only digits, unless it is
    /// sixteen or more. `password` or `123456` is also part of ordinary markup and scripts, so
    /// replacing it there would leave nothing that works.
    pub fn stands_out(&self) -> bool {
        let length = self.value.chars().count();
        let word = |c: char| c.is_ascii_alphabetic() || c == '-' || c == '_';
        let plain = self.value.chars().all(word) || self.value.chars().all(|c| c.is_ascii_digit());
        length >= 6 && (!plain || length >= 16)
    }

    /// Whether `text` holds the value, taking upper and lower case as the same: for a header's
    /// name, which may be written in either.
    pub fn is_in_any_case(&self, text: &str) -> bool {
        !self.value.is_empty()
            && text
                .to_ascii_lowercase()
                .contains(&self.value.to_ascii_lowercase())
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

/// Whether a character draws as nothing but is still read by a program: what a page can use to say
/// something to an agent that a person looking at it never sees. The joiners that scripts and emoji
/// are written with are not counted.
pub fn is_unseen(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{180e}' | '\u{200b}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
        | '\u{e0000}'..='\u{e007f}' | '\u{e0100}'..='\u{e01ef}')
}

/// Page text made safe to put on one line: nothing that ends a line or steers a terminal, and
/// nothing [unseen](is_unseen).
pub fn one_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if let Some(flag) = FLAGS.iter().find(|flag| rest.starts_with(**flag)) {
            out.push_str(flag);
            rest = &rest[flag.len()..];
            continue;
        }
        if !is_unseen(c) {
            out.push(if c.is_control() || c.is_whitespace() {
                ' '
            } else {
                c
            });
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The flags of England, Scotland and Wales are written with tag characters, which are otherwise
/// unseen. Only these three whole sequences are kept, so that no other words can ride along.
const FLAGS: [&str; 3] = [
    "\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
    "\u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
    "\u{1f3f4}\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f}",
];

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
    /// The run's HTTP cache answered, and no server was asked.
    Cached {
        url: String,
    },
    /// The policy door or the connector said no. `url` is log-safe, `code` is `Refusal::code`.
    Refused {
        url: String,
        code: String,
    },
    /// A request got no answer: nothing listened, the connection broke, or the reply was not HTTP.
    Failed {
        method: String,
        url: String,
        reason: String,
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
    fn only_a_value_that_is_no_ordinary_word_stands_out() {
        for value in [
            "hunter2",
            "Tr0ub4dor&3",
            "correct horse",
            "correcthorsebattery",
        ] {
            assert!(Secret::new("p", value).stands_out(), "{value}");
        }
        for value in [
            "password",
            "Password",
            "admin",
            "123456",
            "current-password",
        ] {
            assert!(
                !Secret::new("p", value).stands_out() || value.len() >= 16,
                "{value}"
            );
        }
    }

    #[test]
    fn a_line_of_page_text_cannot_end_itself_or_hide_words() {
        assert_eq!(
            one_line("a\r\nb\u{2028}c\u{85}d\u{1b}[31m"),
            "a  b c d [31m"
        );
        assert_eq!(one_line("a\u{e0041}\u{202e}b\u{200b}c"), "abc");
        let england = "\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}";
        assert_eq!(one_line(england), england);
        assert_eq!(
            one_line("\u{1f468}\u{200d}\u{1f469}"),
            "\u{1f468}\u{200d}\u{1f469}"
        );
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
