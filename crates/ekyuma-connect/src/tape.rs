//! A recording of the answers a run got, and playing them back so the run can be had again with no
//! network. This is the one place a run's HTTP answers come from outside, so it is where they are
//! kept and where they are served from.
//!
//! A recording holds page content and whatever tokens a server put in it, so it is as private as
//! the account it was made with. What is left out: request headers and bodies (so no login is in
//! it) and the values of cookies. The caller's own secrets are taken out by the function it gives
//! [`Tape::set_scrub`].

use crate::echo;
use std::collections::VecDeque;

/// One request and what came back.
#[derive(Clone, PartialEq, Eq)]
pub struct Exchange {
    pub method: String,
    pub url: String,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// What the answer cost the connection, and what its compressed body unpacked to, so that a
    /// replay spends the same budgets.
    pub wire: u64,
    pub unpacked: u64,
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

type Scrub = Box<dyn Fn(&[u8]) -> Vec<u8> + Send>;

#[derive(Default)]
pub struct Tape {
    playing: bool,
    /// Recording: what has not been taken yet. Playing: every answer there is.
    exchanges: VecDeque<Exchange>,
    used: Vec<bool>,
    scrub: Option<Scrub>,
}

impl std::fmt::Debug for Tape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tape")
            .field("playing", &self.playing)
            .field("exchanges", &self.exchanges.len())
            .finish()
    }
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
            scrub: None,
        }
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    /// What takes the run's secrets out: of what is recorded, and of an address before it is looked
    /// for in a recording, so that both say the same.
    pub fn set_scrub(&mut self, scrub: impl Fn(&[u8]) -> Vec<u8> + Send + 'static) {
        self.scrub = Some(Box::new(scrub));
    }

    fn clean(&self, bytes: &[u8]) -> Vec<u8> {
        self.scrub
            .as_ref()
            .map_or_else(|| bytes.to_vec(), |scrub| scrub(bytes))
    }

    fn clean_text(&self, text: &str) -> String {
        String::from_utf8_lossy(&self.clean(text.as_bytes())).into_owned()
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
        let url = self.clean_text(url);
        let mut last = None;
        for (at, e) in self.exchanges.iter().enumerate() {
            if e.method == method && e.url == url {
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

    /// Take what has been recorded since the last time, with the secrets out of it.
    pub fn drain(&mut self) -> Vec<Exchange> {
        if self.playing {
            return Vec::new();
        }
        let taken = std::mem::take(&mut self.exchanges);
        taken
            .into_iter()
            .map(|mut e| {
                e.url = self.clean_text(&e.url);
                for (_, value) in &mut e.headers {
                    *value = self.clean_text(value);
                }
                let content_type = e
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                    .map(|(_, v)| v.clone());
                let rewritten = echo::body(&mut e.body, content_type.as_deref(), |b| {
                    let cleaned = self.clean(b);
                    (cleaned != b).then_some(cleaned)
                });
                if let (true, Some(was)) = (rewritten, &content_type) {
                    let essence = was.split(';').next().unwrap_or_default().trim();
                    for (name, value) in &mut e.headers {
                        if name.eq_ignore_ascii_case("content-type") {
                            *value = format!("{essence}; charset=utf-8");
                        }
                    }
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
        Some((_, value)) if value.trim().is_empty() => cookie.to_owned(),
        Some((name, _)) => format!("{name}={COOKIE_VALUE}{rest}"),
        // A cookie with no name is all value.
        None if pair.trim().is_empty() => cookie.to_owned(),
        None => format!("{COOKIE_VALUE}{rest}"),
    }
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
            wire: 0,
            unpacked: 0,
        }
    }

    #[test]
    fn a_secret_in_another_character_set_is_not_written_down() {
        let mut tape = Tape::record();
        tape.set_scrub(|b| {
            String::from_utf8_lossy(b)
                .replace("CANARY", "[secret:pass]")
                .into_bytes()
        });
        let mut e = got("https://a.example.com/", "");
        e.headers = vec![(
            "Content-Type".to_owned(),
            "text/plain; charset=utf-16le".to_owned(),
        )];
        e.body = "sent CANARY"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        tape.keep(e);
        let kept = tape.drain().remove(0);
        assert_eq!(kept.body, b"sent [secret:pass]");
        assert_eq!(kept.headers[0].1, "text/plain; charset=utf-8");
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
        let scrub = |b: &[u8]| {
            String::from_utf8_lossy(b)
                .replace("CANARY", "[secret:pass]")
                .into_bytes()
        };
        let mut tape = Tape::record();
        tape.set_scrub(scrub);
        let mut e = got("https://a.example.com/?p=CANARY", "you sent CANARY");
        e.headers = vec![
            ("Set-Cookie".to_owned(), "sid=abc123; HttpOnly".to_owned()),
            ("Set-Cookie".to_owned(), "abc123; Path=/".to_owned()),
            ("X-Echo".to_owned(), "CANARY".to_owned()),
        ];
        tape.keep(e);
        let out = tape.drain();
        assert_eq!(out[0].url, "https://a.example.com/?p=[secret:pass]");
        assert_eq!(out[0].body, b"you sent [secret:pass]");
        assert_eq!(out[0].headers[0].1, "sid=recorded; HttpOnly");
        assert_eq!(out[0].headers[1].1, "recorded; Path=/");
        assert_eq!(out[0].headers[2].1, "[secret:pass]");
        let mut again = Tape::play(out);
        again.set_scrub(scrub);
        let mut found = |url: &str| again.answer("GET", url).is_some();
        assert!(found("https://a.example.com/?p=CANARY"));
        // Only the secret stands for its label, not any text.
        assert!(!found("https://a.example.com/?p=other"));
    }
}
