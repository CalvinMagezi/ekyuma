//! WebSockets (RFC 6455), client side, over the same pinned connection the rest of the connector
//! uses. The door approves the address first (a `ws:` address is checked as the `http:` address it
//! upgrades, a `wss:` one as `https:`), the handshake is one HTTP request the door counts, and every
//! byte read afterwards counts against the same byte and time budget.
//!
//! Nothing here runs by itself: a caller asks [`WebSocket::poll`] for what has arrived, waiting at
//! most the time it names. A page's sockets are therefore read only while the engine is being used,
//! which keeps a run's order of events in the caller's hands.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ekyuma_net::{Door, LinkDown, Network, Pinned, Refusal, Resolve};
use url::Url;

use crate::clock::Clock;
use crate::connector::{Conn, Connector, FetchError, USER_AGENT, map_io};
use crate::echo;
use crate::http::{self, HttpError};
use crate::tape::{Exchange, Failure, Heard, OPENING, Tape};

/// Largest message (after fragments are joined) and largest single frame accepted.
pub const MAX_MESSAGE: usize = 1024 * 1024;
const MAX_HANDSHAKE_PROTOCOLS: usize = 8;

/// What a socket delivered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
    /// The peer closed (or the stream ended). `code` is 1005 when none was sent, 1006 when the
    /// connection dropped without a closing handshake.
    Closed {
        code: u16,
        reason: String,
    },
}

/// Where a socket of a taped run records, or plays from.
struct Taped {
    tape: Arc<Mutex<Tape>>,
    socket: u32,
}

impl Taped {
    fn tape(&self) -> MutexGuard<'_, Tape> {
        self.tape.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Taped {
    fn drop(&mut self) {
        self.tape().gone(self.socket);
    }
}

/// How a recording names a socket's number, subprotocol and handshake size.
const SENT: &str = "x-ekyuma-sent";
const NUMBER: &str = "x-ekyuma-socket";
const PROTOCOL: &str = "sec-websocket-protocol";

/// An open WebSocket.
pub struct WebSocket {
    stream: Box<dyn Conn>,
    /// None on a played socket, which has no connection.
    control: Option<TcpStream>,
    taped: Option<Taped>,
    inbuf: Vec<u8>,
    fragments: Option<(bool, Vec<u8>)>,
    protocol: String,
    sent_close: bool,
    closed: bool,
    mask_state: u32,
}

impl std::fmt::Debug for WebSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebSocket")
            .field("protocol", &self.protocol)
            .field("closed", &self.closed)
            .finish()
    }
}

/// The address the door checks for a `ws:` or `wss:` one: the HTTP origin it upgrades from.
pub fn upgrade_origin_url(raw: &str) -> Result<String, FetchError> {
    let mut url = Url::parse(raw).map_err(|_| FetchError::BadRequest("a bad address"))?;
    let scheme = match url.scheme() {
        "ws" | "http" => "http",
        "wss" | "https" => "https",
        _ => return Err(FetchError::BadRequest("not a WebSocket address")),
    };
    url.set_fragment(None);
    // `set_scheme` refuses to switch a special scheme to another special scheme with a different
    // default port, so rebuild the string instead.
    let rest = &url.as_str()[url.scheme().len()..];
    Ok(format!("{scheme}{rest}"))
}

impl Connector {
    /// Open a WebSocket. `headers` are extra request headers (cookies, `Origin`); the connector
    /// supplies `Host`, `Upgrade`, `Connection` and the key. `protocols` are offered in order.
    pub fn websocket<R: Resolve>(
        &self,
        door: &mut Door<R>,
        url: &str,
        headers: &[(String, String)],
        protocols: &[String],
        clock: &dyn Clock,
    ) -> Result<WebSocket, FetchError> {
        let http_url = upgrade_origin_url(url)?;
        if protocols.len() > MAX_HANDSHAKE_PROTOCOLS
            || protocols.iter().any(|p| {
                p.is_empty()
                    || !p
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
            })
        {
            return Err(FetchError::BadRequest("a bad subprotocol"));
        }
        for (k, v) in headers {
            let reserved = [
                "host",
                "upgrade",
                "connection",
                "user-agent",
                "content-length",
                "transfer-encoding",
            ];
            if k.is_empty()
                || reserved.iter().any(|r| k.eq_ignore_ascii_case(r))
                || k.to_ascii_lowercase().starts_with("sec-websocket-")
                || v.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
                || !k
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
            {
                return Err(FetchError::BadRequest("a bad header"));
            }
        }
        // Offline, not even the name is looked up.
        if door.link().network() == Network::Offline {
            return Err(FetchError::Link(LinkDown::Offline));
        }
        let pinned = door.open(&http_url, clock.now_ms())?;
        let left = door.budget().remaining_ms(clock.now_ms());
        if left == 0 {
            return Err(Refusal::TimeBudget.into());
        }
        door.link_mut().begin()?;
        let Some(tape) = self.tape_handle() else {
            return self.handshake(door, &pinned, headers, protocols, clock, left);
        };
        let address = pinned.url().to_string();
        if self.tape().is_some_and(|t| t.playing()) {
            return play_opening(tape, door, &address, clock);
        }
        let (sent_before, bytes_before) = (door.link().sent_bytes(), door.link().bytes());
        let mut result = self.handshake(door, &pinned, headers, protocols, clock, left);
        let sent = door.link().sent_bytes() - sent_before;
        let mut exchange = Exchange {
            method: OPENING.to_owned(),
            url: address,
            status: 0,
            headers: Vec::new(),
            body: Vec::new(),
            wire: (door.link().bytes() - bytes_before).saturating_sub(sent),
            unpacked: 0,
            failed: None,
        };
        let mut held = tape.lock().unwrap_or_else(PoisonError::into_inner);
        match &mut result {
            Ok(ws) => {
                let socket = held.new_socket();
                exchange.status = 101;
                exchange.headers = vec![
                    (NUMBER.to_owned(), socket.to_string()),
                    (PROTOCOL.to_owned(), ws.protocol.clone()),
                ];
                exchange.headers.push((SENT.to_owned(), sent.to_string()));
                ws.taped = Some(Taped {
                    tape: tape.clone(),
                    socket,
                });
            }
            Err(why) => {
                exchange.failed = Some(Failure {
                    why: why.to_string(),
                    sent: sent > 0,
                });
            }
        }
        held.keep(exchange);
        result
    }

    /// Dial and upgrade, with the server.
    fn handshake<R: Resolve>(
        &self,
        door: &mut Door<R>,
        pinned: &Pinned,
        headers: &[(String, String)],
        protocols: &[String],
        clock: &dyn Clock,
        left: u64,
    ) -> Result<WebSocket, FetchError> {
        let (control, mut stream) = self.dial(pinned, Duration::from_millis(left))?;
        let key = base64(&key_bytes(clock.page_ms()));
        let target = {
            let u = pinned.url();
            let mut t = u.path().to_owned();
            if let Some(q) = u.query() {
                t.push('?');
                t.push_str(q);
            }
            t
        };
        let host = {
            let u = pinned.url();
            let h = u.host_str().ok_or(FetchError::Protocol("no host"))?;
            let default = if u.scheme() == "https" { 443 } else { 80 };
            match u.port() {
                Some(p) if p != default => format!("{h}:{p}"),
                _ => h.to_owned(),
            }
        };
        let mut head = format!(
            "GET {target} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: {USER_AGENT}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n"
        );
        if !protocols.is_empty() {
            head.push_str(&format!(
                "Sec-WebSocket-Protocol: {}\r\n",
                protocols.join(", ")
            ));
        }
        for (k, v) in headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        stream
            .write_all(head.as_bytes())
            .and_then(|()| stream.flush())
            .map_err(|e| map_io(e, None))?;
        door.link_mut().sent(head.len() as u64);

        let mut reader = std::io::BufReader::new(crate::connector::Metered {
            inner: stream,
            door,
            clock,
            refusal: None,
        });
        let result = http::read_head(&mut reader);
        let head = match result {
            Ok(h) => h,
            Err(e) => {
                let refusal = reader.get_mut().refusal.take();
                return Err(match (refusal, e) {
                    (Some(r), _) => FetchError::Refused(r),
                    (None, HttpError::Io(e)) => map_io(e, None),
                    (None, HttpError::Bad(m)) => FetchError::Protocol(m),
                });
            }
        };
        if head.status != 101 {
            return Err(FetchError::Protocol("the server did not switch protocols"));
        }
        let header = |name: &str| {
            head.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.trim())
        };
        if !header("upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
            || !header("connection").is_some_and(|v| v.to_ascii_lowercase().contains("upgrade"))
        {
            return Err(FetchError::Protocol("not a WebSocket upgrade"));
        }
        if header("sec-websocket-accept") != Some(accept_key(&key).as_str()) {
            return Err(FetchError::Protocol("the WebSocket accept key is wrong"));
        }
        let protocol = header("sec-websocket-protocol").unwrap_or("").to_owned();
        if !protocol.is_empty() && !protocols.contains(&protocol) {
            return Err(FetchError::Protocol(
                "the server chose a subprotocol that was not offered",
            ));
        }
        // Bytes the server sent right after the head belong to the first frames.
        let inbuf = reader.buffer().to_vec();
        let metered = reader.into_inner();
        Ok(WebSocket {
            stream: metered.inner,
            control: Some(control),
            taped: None,
            inbuf,
            fragments: None,
            protocol,
            sent_close: false,
            closed: false,
            mask_state: (clock.page_ms() as u32) ^ 0x9e37_79b9,
        })
    }
}

/// The socket a recording opened at this address, with no connection.
fn play_opening<R: Resolve>(
    tape: Arc<Mutex<Tape>>,
    door: &mut Door<R>,
    address: &str,
    clock: &dyn Clock,
) -> Result<WebSocket, FetchError> {
    let e = tape
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .answer(OPENING, address)
        .ok_or(FetchError::Protocol("the recording has no answer to this"))?;
    let header = |name: &str| {
        e.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    door.link_mut()
        .sent(header(SENT).and_then(|n| n.parse().ok()).unwrap_or(0));
    door.add_bytes(e.wire, clock.now_ms())?;
    if let Some(failed) = &e.failed {
        return Err(FetchError::played(failed.why.clone()));
    }
    let socket = header(NUMBER)
        .and_then(|n| n.parse().ok())
        .ok_or(FetchError::Protocol(
            "the recording of a WebSocket cannot be read",
        ))?;
    tape.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .opened(socket);
    Ok(WebSocket {
        stream: Box::new(io::Cursor::new(Vec::new())),
        control: None,
        taped: Some(Taped { tape, socket }),
        inbuf: Vec::new(),
        fragments: None,
        protocol: header(PROTOCOL).unwrap_or("").to_owned(),
        sent_close: false,
        closed: false,
        mask_state: 0,
    })
}

impl WebSocket {
    /// The subprotocol the server chose, or an empty string.
    pub fn protocol(&self) -> &str {
        &self.protocol
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Send one text message.
    pub fn send_text(&mut self, text: &str) -> Result<(), FetchError> {
        self.send(0x1, text.as_bytes())
    }

    /// Send one binary message.
    pub fn send_binary(&mut self, bytes: &[u8]) -> Result<(), FetchError> {
        self.send(0x2, bytes)
    }

    fn send(&mut self, opcode: u8, payload: &[u8]) -> Result<(), FetchError> {
        if payload.len() > MAX_MESSAGE {
            return Err(FetchError::BadRequest("the message is larger than 1 MB"));
        }
        if self.control.is_some() {
            self.write_frame(opcode, payload)?;
        } else if self.closed {
            return Err(FetchError::Protocol("the WebSocket is closed"));
        }
        if let Some(taped) = &self.taped {
            taped.tape().said(taped.socket);
        }
        Ok(())
    }

    /// Start the closing handshake. The socket reads as closed once the peer answers or `poll`
    /// sees the stream end.
    pub fn close(&mut self, code: u16, reason: &str) {
        if self.sent_close || self.closed || self.control.is_none() {
            return;
        }
        self.sent_close = true;
        let mut body = code.to_be_bytes().to_vec();
        let mut r = reason.as_bytes();
        if r.len() > 123 {
            r = &r[..123];
            while !reason.is_char_boundary(r.len()) {
                r = &r[..r.len() - 1];
            }
        }
        body.extend_from_slice(r);
        let _ = self.write_frame(0x8, &body);
    }

    /// Messages that have arrived, waiting up to `wait` for the first byte if none is buffered.
    /// Bytes count against the door's budget; running out closes the socket and says why.
    pub fn poll<R: Resolve>(
        &mut self,
        door: &mut Door<R>,
        clock: &dyn Clock,
        wait: Duration,
    ) -> Result<Vec<Message>, FetchError> {
        let result = if self.control.is_none() {
            self.play(door, clock)
        } else {
            self.receive(door, clock, wait)
        };
        // What the run is told, and what is written down: cleaned of the secrets that were sent.
        let result = result.map(|messages| {
            messages
                .into_iter()
                .map(|m| echo::message(door, m))
                .collect::<Vec<_>>()
        });
        if let Some(taped) = self.taped.as_ref().filter(|_| self.control.is_some()) {
            let mut tape = taped.tape();
            let mut hear = |heard| tape.hear(taped.socket, clock.page_ms(), heard);
            match &result {
                Ok(messages) => messages.iter().for_each(|m| {
                    hear(match m {
                        Message::Text(t) => Heard::Text(t.clone()),
                        Message::Binary(b) => Heard::Binary(b.clone()),
                        Message::Closed { code, reason } => Heard::Closed {
                            code: *code,
                            reason: reason.clone(),
                        },
                    });
                }),
                Err(why) => hear(Heard::Broke(why.to_string())),
            }
        }
        result
    }

    /// What the recording says has arrived by now.
    fn play<R: Resolve>(
        &mut self,
        door: &mut Door<R>,
        clock: &dyn Clock,
    ) -> Result<Vec<Message>, FetchError> {
        let mut out = Vec::new();
        let Some(taped) = &self.taped else {
            return Ok(out);
        };
        let mut tape = taped.tape();
        while !self.closed {
            let message = match tape.due(taped.socket, clock.page_ms()) {
                None => break,
                Some(Heard::Text(t)) => Message::Text(t.clone()),
                Some(Heard::Binary(b)) => Message::Binary(b.clone()),
                Some(Heard::Closed { code, reason }) => Message::Closed {
                    code: *code,
                    reason: reason.clone(),
                },
                // What came before it is given first.
                Some(Heard::Broke(_)) if !out.is_empty() => break,
                Some(Heard::Broke(why)) => {
                    let why = why.clone();
                    tape.heard(taped.socket);
                    self.closed = true;
                    return Err(FetchError::played(why));
                }
            };
            tape.heard(taped.socket);
            let payload = match &message {
                Message::Text(t) => t.len(),
                Message::Binary(b) => b.len(),
                Message::Closed { reason, .. } => {
                    self.closed = true;
                    // The code before it.
                    reason.len() + 2
                }
            };
            // As it came: the payload behind a frame's head.
            let head = match payload {
                0..126 => 2,
                126..=0xffff => 4,
                _ => 10,
            };
            door.add_bytes((payload + head) as u64, clock.now_ms())?;
            out.push(message);
        }
        Ok(out)
    }

    fn receive<R: Resolve>(
        &mut self,
        door: &mut Door<R>,
        clock: &dyn Clock,
        wait: Duration,
    ) -> Result<Vec<Message>, FetchError> {
        let mut out = Vec::new();
        if self.closed {
            return Ok(out);
        }
        self.parse(&mut out)?;
        if !out.is_empty() || self.closed {
            return Ok(out);
        }
        let mut first = true;
        let mut chunk = [0u8; 16 * 1024];
        loop {
            let t = if first {
                wait.max(Duration::from_millis(1))
            } else {
                Duration::from_millis(1)
            };
            if let Some(control) = &self.control {
                control.set_read_timeout(Some(t)).ok();
            }
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    self.closed = true;
                    out.push(Message::Closed {
                        code: 1006,
                        reason: String::new(),
                    });
                    return Ok(out);
                }
                Ok(n) => {
                    first = false;
                    if let Err(r) = door.add_bytes(n as u64, clock.now_ms()) {
                        self.closed = true;
                        return Err(FetchError::Refused(r));
                    }
                    self.inbuf.extend_from_slice(&chunk[..n]);
                    self.parse(&mut out)?;
                    if self.closed {
                        return Ok(out);
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(out);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => {
                    self.closed = true;
                    out.push(Message::Closed {
                        code: 1006,
                        reason: String::new(),
                    });
                    return Ok(out);
                }
            }
        }
    }

    /// Take every complete frame out of the buffer.
    fn parse(&mut self, out: &mut Vec<Message>) -> Result<(), FetchError> {
        loop {
            let b = &self.inbuf;
            if b.len() < 2 {
                return Ok(());
            }
            let fin = b[0] & 0x80 != 0;
            let rsv = b[0] & 0x70;
            let opcode = b[0] & 0x0f;
            let masked = b[1] & 0x80 != 0;
            if rsv != 0 || masked {
                return self.fail("a WebSocket frame broke the rules");
            }
            let (len, header) = match b[1] & 0x7f {
                126 => {
                    if b.len() < 4 {
                        return Ok(());
                    }
                    (u64::from(u16::from_be_bytes([b[2], b[3]])), 4)
                }
                127 => {
                    if b.len() < 10 {
                        return Ok(());
                    }
                    let mut a = [0u8; 8];
                    a.copy_from_slice(&b[2..10]);
                    (u64::from_be_bytes(a), 10)
                }
                n => (u64::from(n), 2),
            };
            if len > MAX_MESSAGE as u64 {
                return self.fail("a WebSocket frame is larger than 1 MB");
            }
            let len = len as usize;
            if b.len() < header + len {
                return Ok(());
            }
            let payload = b[header..header + len].to_vec();
            self.inbuf.drain(..header + len);
            match opcode {
                0x0..=0x2 => {
                    let binary = opcode == 0x2;
                    match (&mut self.fragments, opcode) {
                        (None, 0x0) => return self.fail("a continuation with nothing to continue"),
                        (Some(_), 0x1 | 0x2) => {
                            return self.fail("a new message began inside an unfinished one");
                        }
                        (None, _) => self.fragments = Some((binary, payload)),
                        (Some((_, buf)), _) => {
                            if buf.len() + payload.len() > MAX_MESSAGE {
                                return self.fail("a WebSocket message is larger than 1 MB");
                            }
                            buf.extend_from_slice(&payload);
                        }
                    }
                    if fin {
                        let (binary, data) = self.fragments.take().expect("set above");
                        if binary {
                            out.push(Message::Binary(data));
                        } else {
                            match String::from_utf8(data) {
                                Ok(t) => out.push(Message::Text(t)),
                                Err(_) => return self.fail("a text message was not UTF-8"),
                            }
                        }
                    }
                }
                0x8 => {
                    let (code, reason) = if payload.len() >= 2 {
                        (
                            u16::from_be_bytes([payload[0], payload[1]]),
                            String::from_utf8_lossy(&payload[2..]).into_owned(),
                        )
                    } else {
                        (1005, String::new())
                    };
                    if !self.sent_close {
                        self.sent_close = true;
                        let _ = self.write_frame(0x8, &payload[..payload.len().min(2)]);
                    }
                    self.closed = true;
                    out.push(Message::Closed { code, reason });
                    return Ok(());
                }
                0x9 => {
                    let _ = self.write_frame(0xa, &payload);
                }
                0xa => {}
                _ => return self.fail("an unknown WebSocket frame type"),
            }
        }
    }

    fn fail(&mut self, why: &'static str) -> Result<(), FetchError> {
        self.closed = true;
        let _ = self.write_frame(0x8, &1002u16.to_be_bytes());
        Err(FetchError::Protocol(why))
    }

    fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), FetchError> {
        if self.closed && opcode != 0x8 {
            return Err(FetchError::Protocol("the WebSocket is closed"));
        }
        let mut f = Vec::with_capacity(payload.len() + 14);
        f.push(0x80 | opcode);
        match payload.len() {
            n if n < 126 => f.push(0x80 | n as u8),
            n if n <= 0xffff => {
                f.push(0x80 | 126);
                f.extend_from_slice(&(n as u16).to_be_bytes());
            }
            n => {
                f.push(0x80 | 127);
                f.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        // The mask only has to differ from frame to frame. It comes from a counter, not from the
        // machine, so a recorded run sends the same bytes when replayed.
        self.mask_state = self
            .mask_state
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        let mask = self.mask_state.to_be_bytes();
        f.extend_from_slice(&mask);
        f.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        // A played socket has nobody to write to.
        let Some(control) = &self.control else {
            return Ok(());
        };
        control
            .set_write_timeout(Some(Duration::from_secs(10)))
            .ok();
        self.stream
            .write_all(&f)
            .and_then(|()| self.stream.flush())
            .map_err(|e| map_io(e, None))
    }
}

fn key_bytes(seed: u64) -> [u8; 16] {
    let mut s = (seed as u32) ^ 0x6b79_6d61;
    let mut k = [0u8; 16];
    for b in &mut k {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *b = (s >> 24) as u8;
    }
    k
}

/// The `Sec-WebSocket-Accept` value for a key (RFC 6455, 4.2.2).
pub fn accept_key(key: &str) -> String {
    let mut data = key.as_bytes().to_vec();
    data.extend_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64(&sha1(&data))
}

pub(crate) fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// SHA-1, only for the handshake's accept key (not a security use: it proves the server read the
/// upgrade request).
pub(crate) fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 80];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_accept_key_matches_the_rfc_example() {
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn sha1_and_base64_match_known_values() {
        let hex: String = sha1(b"abc").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    #[test]
    fn a_ws_address_is_checked_as_the_http_address_it_upgrades() {
        assert_eq!(
            upgrade_origin_url("ws://127.0.0.1:5678/ws?ticket=a#x").unwrap(),
            "http://127.0.0.1:5678/ws?ticket=a"
        );
        assert_eq!(
            upgrade_origin_url("wss://app.example.com/live").unwrap(),
            "https://app.example.com/live"
        );
        assert!(upgrade_origin_url("ftp://example.com/").is_err());
    }
}
