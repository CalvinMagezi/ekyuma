//! A recording of the answers a run got, and playing them back so the run can be had again with no
//! network. This is the one place a run's HTTP answers come from outside, so it is where they are
//! kept and where they are served from.
//!
//! A recording holds page content and whatever tokens a server put in it, so it is as private as
//! the account it was made with. What is left out: request headers and bodies (so no login is in
//! it) and the values of cookies. The caller removes its own secrets with [`Tape::drain`].

use std::collections::VecDeque;

/// One request and what came back.
#[derive(Clone, PartialEq, Eq)]
pub struct Exchange {
    pub method: String,
    pub url: String,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Sizes only: an answer can carry a session.
impl std::fmt::Debug for Exchange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Exchange")
            .field("status", &self.status)
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// The value a cookie has in a recording.
const COOKIE_VALUE: &str = "recorded";

#[derive(Debug, Default)]
pub struct Tape {
    playing: bool,
    /// Recording: what has not been taken yet. Playing: every answer there is.
    exchanges: VecDeque<Exchange>,
    used: Vec<bool>,
}

impl Tape {
    /// Keep every answer the run gets.
    pub fn record() -> Self {
        Self::default()
    }

    /// Answer the run from `exchanges` alone.
    pub fn play(exchanges: Vec<Exchange>) -> Self {
        Self {
            playing: true,
            used: vec![false; exchanges.len()],
            exchanges: exchanges.into(),
        }
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    pub(crate) fn keep(&mut self, mut exchange: Exchange) {
        for (name, value) in &mut exchange.headers {
            if name.eq_ignore_ascii_case("set-cookie") {
                *value = without_value(value);
            }
        }
        self.exchanges.push_back(exchange);
    }

    /// The answer to this request: the first one for it not yet given, and after the last of
    /// them, that one again, as a page asked twice would be answered twice.
    pub(crate) fn answer(&mut self, method: &str, url: &str) -> Option<Exchange> {
        let mut last = None;
        for (at, e) in self.exchanges.iter().enumerate() {
            if e.method == method && same_address(&e.url, url) {
                last = Some(at);
                if !self.used[at] {
                    break;
                }
            }
        }
        let at = last?;
        self.used[at] = true;
        Some(self.exchanges[at].clone())
    }

    /// Take what has been recorded since the last time, with `scrub` applied to every text in it.
    pub fn drain(&mut self, scrub: &dyn Fn(&str) -> String) -> Vec<Exchange> {
        if self.playing {
            return Vec::new();
        }
        self.exchanges
            .drain(..)
            .map(|mut e| {
                e.url = scrub(&e.url);
                for (_, value) in &mut e.headers {
                    *value = scrub(value);
                }
                // A body that is not text keeps its bytes unless a secret shows in them.
                let text = String::from_utf8_lossy(&e.body);
                let clean = scrub(&text);
                if clean != text {
                    e.body = clean.into_bytes();
                }
                e
            })
            .collect()
    }
}

/// `name=value; attributes` with the value replaced.
fn without_value(cookie: &str) -> String {
    let (pair, rest) = match cookie.split_once(';') {
        Some((pair, rest)) => (pair, format!(";{rest}")),
        None => (cookie, String::new()),
    };
    match pair.split_once('=') {
        Some((name, value)) if !value.trim().is_empty() => format!("{name}={COOKIE_VALUE}{rest}"),
        _ => cookie.to_owned(),
    }
}

/// Whether `url` is the recorded one. Where a secret was taken out of the recorded address, any
/// text stands in its place.
fn same_address(recorded: &str, url: &str) -> bool {
    if !recorded.contains("[secret:") {
        return recorded == url;
    }
    let mut parts = Vec::new();
    let mut rest = recorded;
    while let Some(start) = rest.find("[secret:") {
        let Some(len) = rest[start..].find(']') else {
            break;
        };
        parts.push(&rest[..start]);
        rest = &rest[start + len + 1..];
    }
    let Some((first, middle)) = parts.split_first() else {
        return recorded == url;
    };
    let Some(mut tail) = url.strip_prefix(first) else {
        return false;
    };
    for part in middle {
        match tail.find(part) {
            Some(at) => tail = &tail[at + part.len()..],
            None => return false,
        }
    }
    tail.ends_with(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn got(url: &str, body: &str) -> Exchange {
        Exchange {
            method: "GET".to_owned(),
            url: url.to_owned(),
            status: 200,
            headers: Vec::new(),
            body: body.as_bytes().to_vec(),
        }
    }

    #[test]
    fn answers_come_back_in_order_and_the_last_one_stays() {
        let mut tape = Tape::play(vec![
            got("https://a.example.com/", "one"),
            got("https://a.example.com/x", "x"),
            got("https://a.example.com/", "two"),
        ]);
        let mut body = |url: &str| tape.answer("GET", url).map(|e| e.body);
        assert_eq!(body("https://a.example.com/"), Some(b"one".to_vec()));
        assert_eq!(body("https://a.example.com/"), Some(b"two".to_vec()));
        assert_eq!(body("https://a.example.com/"), Some(b"two".to_vec()));
        assert_eq!(body("https://a.example.com/y"), None);
        assert_eq!(tape.answer("POST", "https://a.example.com/x"), None);
    }

    #[test]
    fn what_is_taken_has_no_cookie_value_and_no_secret() {
        let mut tape = Tape::record();
        let mut e = got("https://a.example.com/?p=CANARY", "you sent CANARY");
        e.headers = vec![
            ("Set-Cookie".to_owned(), "sid=abc123; HttpOnly".to_owned()),
            ("X-Echo".to_owned(), "CANARY".to_owned()),
        ];
        tape.keep(e);
        let out = tape.drain(&|t| t.replace("CANARY", "[secret:pass]"));
        assert_eq!(out[0].url, "https://a.example.com/?p=[secret:pass]");
        assert_eq!(out[0].body, b"you sent [secret:pass]");
        assert_eq!(out[0].headers[0].1, "sid=recorded; HttpOnly");
        assert_eq!(out[0].headers[1].1, "[secret:pass]");
        let mut again = Tape::play(out);
        assert!(
            again
                .answer("GET", "https://a.example.com/?p=other")
                .is_some()
        );
        assert!(
            again
                .answer("GET", "https://b.example.com/?p=other")
                .is_none()
        );
    }
}
