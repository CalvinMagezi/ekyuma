//! A recording of the answers a run got, and playing them back so the run can be had again with no
//! network. This is the one place a run's HTTP answers come from outside, so it is where they are
//! kept and where they are served from.
//!
//! A recording holds page content, so it is as private as the account it was made with. What is
//! left out: request headers and bodies (so no login is in it), the values of cookies, and the
//! tokens a server names (see `tokens.rs`). The caller's own secrets are taken out by the function
//! it gives [`Tape::set_scrub`].

use crate::echo;
use std::collections::{HashMap, VecDeque};

use crate::tokens::{self, PLACEHOLDER, Tokens};

/// A request that got no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// What the run was told.
    pub why: String,
    /// Whether the request had left before it failed.
    pub sent: bool,
}

/// The method a recording gives a WebSocket's opening.
pub(crate) const OPENING: &str = "WEBSOCKET";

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
    /// Set when no answer came: the rest is then empty, apart from what had arrived.
    pub failed: Option<Failure>,
}

/// What a WebSocket delivered.
#[derive(Clone, PartialEq, Eq)]
pub enum Heard {
    Text(String),
    Binary(Vec<u8>),
    Closed {
        code: u16,
        reason: String,
    },
    /// It broke the rules or a budget, and this is what the run was told.
    Broke(String),
}

/// One delivery on one socket, and how far the run had got when it came, which is where a replay
/// gives it back.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    /// The number the run's recording gave the socket.
    pub socket: u32,
    /// The page's time.
    pub at_ms: u64,
    /// How many requests the host had made of the worker.
    pub step: u32,
    /// How many messages had been sent on this socket.
    pub after: u32,
    /// How many requests of the run had been answered.
    pub asked: u32,
    pub heard: Heard,
}

/// Sizes only: a message can carry a session.
impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frame")
            .field("socket", &self.socket)
            .field("at_ms", &self.at_ms)
            .finish()
    }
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

type Scrub = Box<dyn Fn(&[u8]) -> Vec<u8> + Send>;

#[derive(Default)]
pub struct Tape {
    playing: bool,
    /// Recording: what has not been taken yet. Playing: every answer there is.
    exchanges: VecDeque<Exchange>,
    used: Vec<bool>,
    scrub: Option<Scrub>,
    /// What the answers so far have called tokens.
    tokens: Tokens,
    /// Recording: deliveries not taken yet.
    frames: Vec<Frame>,
    /// Playing: what each socket has still to deliver, and where each delivery came among those
    /// of all sockets.
    to_hear: HashMap<u32, VecDeque<(usize, Frame)>>,
    /// The sockets that are open, and how many messages each has sent.
    open: HashMap<u32, u32>,
    step: u32,
    sockets: u32,
    answered: u32,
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
            tokens: Tokens::default(),
            frames: Vec::new(),
            to_hear: HashMap::new(),
            open: HashMap::new(),
            step: 0,
            sockets: 0,
            answered: 0,
        }
    }

    /// Give the sockets of a played run what they delivered when it was recorded.
    pub fn with_frames(mut self, frames: Vec<Frame>) -> Self {
        for (order, frame) in frames.into_iter().enumerate() {
            let waiting = self.to_hear.entry(frame.socket).or_default();
            waiting.push_back((order, frame));
        }
        self
    }

    /// The host's request is done. A replay counts them as the recording did.
    pub fn next_step(&mut self) {
        self.step = self.step.saturating_add(1);
    }

    pub(crate) fn new_socket(&mut self) -> u32 {
        self.sockets += 1;
        self.open.insert(self.sockets, 0);
        self.sockets
    }

    /// A played socket is open.
    pub(crate) fn opened(&mut self, socket: u32) {
        self.open.insert(socket, 0);
    }

    pub(crate) fn said(&mut self, socket: u32) {
        if let Some(sent) = self.open.get_mut(&socket) {
            *sent = sent.saturating_add(1);
        }
    }

    pub(crate) fn gone(&mut self, socket: u32) {
        self.open.remove(&socket);
    }

    pub(crate) fn hear(&mut self, socket: u32, at_ms: u64, heard: Heard) {
        match &heard {
            Heard::Text(text) => self.tokens.note("", &mut [], text.as_bytes()),
            Heard::Binary(bytes) => self.tokens.note("", &mut [], bytes),
            _ => {}
        }
        self.frames.push(Frame {
            socket,
            at_ms,
            step: self.step,
            after: self.open.get(&socket).copied().unwrap_or(0),
            asked: self.answered,
            heard,
        });
    }

    /// The socket's next delivery and its place among all of them, once the run has sent what it
    /// had sent and got as far as it had when it was recorded.
    fn ready(&self, socket: u32, now_ms: u64) -> Option<(usize, &Frame)> {
        let (order, next) = self.to_hear.get(&socket)?.front()?;
        // Within one instant the host's requests and the run's own say how far it has got.
        let reached = now_ms > next.at_ms
            || now_ms == next.at_ms
                && (self.step > next.step || self.step == next.step && self.answered >= next.asked);
        (*self.open.get(&socket)? >= next.after && reached).then_some((*order, next))
    }

    /// What `socket` may deliver now. One that another open socket has an earlier delivery for
    /// waits for it, so that the page hears them in the order it did.
    pub(crate) fn due(&self, socket: u32, now_ms: u64) -> Option<&Heard> {
        let (order, next) = self.ready(socket, now_ms)?;
        let earlier = self
            .open
            .keys()
            .filter_map(|&other| self.ready(other, now_ms))
            .any(|(o, _)| o < order);
        (!earlier).then_some(&next.heard)
    }

    /// The delivery [`Tape::due`] showed has been given.
    pub(crate) fn heard(&mut self, socket: u32) {
        if let Some(waiting) = self.to_hear.get_mut(&socket) {
            waiting.pop_front();
        }
    }

    /// Take the deliveries recorded since the last time, with the secrets out of them.
    pub fn drain_frames(&mut self) -> Vec<Frame> {
        let taken = std::mem::take(&mut self.frames);
        taken
            .into_iter()
            .map(|mut f| {
                let clean = |bytes: &[u8]| self.tokens.clean(&self.clean(bytes));
                let text = |t: &str| String::from_utf8_lossy(&clean(t.as_bytes())).into_owned();
                f.heard = match f.heard {
                    Heard::Text(t) => Heard::Text(text(&t)),
                    Heard::Binary(b) => Heard::Binary(clean(&b)),
                    Heard::Closed { code, reason } => Heard::Closed {
                        code,
                        reason: text(&reason),
                    },
                    Heard::Broke(why) => Heard::Broke(why),
                };
                f
            })
            .collect()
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

    /// An address as a recording writes it.
    fn clean_address(&self, url: &str) -> String {
        let url = self.clean_text(url);
        String::from_utf8_lossy(&self.tokens.clean(tokens::clean_url(&url).as_bytes())).into_owned()
    }

    pub(crate) fn keep(&mut self, mut exchange: Exchange) {
        self.count(&exchange.method);
        // A token written in another character set is learned from what the text reads as.
        let content_type = exchange
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.clone());
        let read = echo::read_as_text(&exchange.body, content_type.as_deref());
        let body = read.as_deref().map_or(&exchange.body[..], str::as_bytes);
        self.tokens.note(&exchange.url, &mut exchange.headers, body);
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
        let url = self.clean_address(url);
        let at = self
            .find(method, |recorded| recorded == url)
            .or_else(|| self.find(method, |recorded| tokens::same_address(recorded, &url)))?;
        self.used[at] = true;
        self.count(method);
        Some(self.exchanges[at].clone())
    }

    /// A socket's opening is not counted: it is not a request a page waits on.
    fn count(&mut self, method: &str) {
        if method != OPENING {
            self.answered = self.answered.saturating_add(1);
        }
    }

    /// The first answer not yet given among those `wanted`, or the last of them.
    fn find(&self, method: &str, wanted: impl Fn(&str) -> bool) -> Option<usize> {
        let mut last = None;
        for (at, e) in self.exchanges.iter().enumerate() {
            if e.method == method && wanted(&e.url) {
                last = Some(at);
                if !self.used[at] {
                    break;
                }
            }
        }
        last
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
                e.url = self.clean_address(&e.url);
                for (name, value) in &mut e.headers {
                    *value = if name.eq_ignore_ascii_case("location") {
                        self.clean_address(value)
                    } else if name.eq_ignore_ascii_case("set-cookie") {
                        // Its value is already replaced.
                        self.clean_text(value)
                    } else {
                        let value = self.clean_text(value);
                        String::from_utf8_lossy(&self.tokens.clean(value.as_bytes())).into_owned()
                    };
                }
                let content_type = e
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                    .map(|(_, v)| v.clone());
                let rewritten = echo::body(&mut e.body, content_type.as_deref(), |b| {
                    let cleaned = self.tokens.clean(&self.clean(b));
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
        Some((name, _)) => format!("{name}={PLACEHOLDER}{rest}"),
        // A cookie with no name is all value.
        None if pair.trim().is_empty() => cookie.to_owned(),
        None => format!("{PLACEHOLDER}{rest}"),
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
            failed: None,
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
    fn sockets_deliver_in_the_order_they_did_and_no_sooner() {
        let frame = |socket, after, asked, text: &str| Frame {
            socket,
            at_ms: 5,
            step: 0,
            after,
            asked,
            heard: Heard::Text(text.to_owned()),
        };
        let mut tape = Tape::play(vec![got("https://a.example.com/", "x")])
            .with_frames(vec![frame(2, 0, 0, "b"), frame(1, 1, 1, "a")]);
        tape.opened(1);
        tape.opened(2);
        let text = |heard: Option<&Heard>| match heard {
            Some(Heard::Text(t)) => t.clone(),
            _ => String::new(),
        };
        assert_eq!(text(tape.due(1, 5)), "");
        assert_eq!(text(tape.due(2, 4)), "");
        assert_eq!(text(tape.due(2, 5)), "b");
        tape.heard(2);
        // Not before its socket has sent, nor before the request made ahead of it.
        assert_eq!(text(tape.due(1, 5)), "");
        tape.said(1);
        assert_eq!(text(tape.due(1, 5)), "");
        assert!(tape.answer("GET", "https://a.example.com/").is_some());
        assert_eq!(text(tape.due(1, 5)), "a");
    }

    #[test]
    fn a_token_in_a_binary_message_is_taken_out() {
        let mut tape = Tape::record();
        let socket = tape.new_socket();
        let sent = br#"{"access_token":"tok-9f8e7d6c5b4a"}"#.to_vec(); // gitleaks:allow
        tape.hear(socket, 0, Heard::Binary(sent));
        let kept = tape.drain_frames().remove(0).heard;
        assert!(matches!(kept, Heard::Binary(b) if b == br#"{"access_token":"recorded"}"#));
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

    #[test]
    fn a_token_in_another_character_set_is_not_written_down() {
        let mut tape = Tape::record();
        let token = "canary7f3a9c2b4d6e8f10a1b2"; // gitleaks:allow
        let body = format!(r#"{{"access_token":"{token}"}}"#);
        let mut e = got("https://a.example.com/", "");
        e.headers = vec![(
            "Content-Type".to_owned(),
            "application/json; charset=utf-16le".to_owned(),
        )];
        e.body = body.encode_utf16().flat_map(u16::to_le_bytes).collect();
        tape.keep(e);
        let written = tape.drain().remove(0);
        let text = String::from_utf8_lossy(&written.body);
        assert!(!text.contains("canary"), "{text}");
        assert!(text.contains("access_token"), "{text}");
    }

    #[test]
    fn a_budget_refusal_is_one_again_when_it_is_played() {
        use crate::connector::FetchError;
        use ekyuma_net::Refusal;

        for refusal in [
            Refusal::RequestBudget,
            Refusal::ByteBudget,
            Refusal::TimeBudget,
        ] {
            let why = FetchError::Refused(refusal.clone()).to_string();
            assert!(matches!(FetchError::played(why), FetchError::Refused(r) if r == refusal));
        }
        let other = FetchError::Protocol("no host").to_string();
        assert!(matches!(FetchError::played(other), FetchError::Recorded(_)));
    }
}
