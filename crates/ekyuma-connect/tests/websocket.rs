//! WebSockets against a scripted local server: the handshake's checks, framing, fragments, pings,
//! the rules a server must keep, and the door's byte budget.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use ekyuma_connect::{Connector, FetchError, FixedClock, WsMessage, ws_accept_key};
use ekyuma_net::{Door, Policy, StaticResolver};

/// What the scripted server does after the handshake.
struct Script {
    /// Written right after the 101 head, in one write.
    frames: Vec<u8>,
    /// How to answer the key: normally the right accept value.
    accept: Option<String>,
    status: &'static str,
    protocol: Option<&'static str>,
}

impl Script {
    fn frames(frames: Vec<u8>) -> Self {
        Self {
            frames,
            accept: None,
            status: "101 Switching Protocols",
            protocol: None,
        }
    }
}

/// Serves one connection. Returns the port and what the server read from the client after the head
/// (raw bytes), one chunk per read, on a channel.
fn serve(script: Script) -> (u16, Receiver<Vec<u8>>, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = channel();
    let (htx, hrx) = channel();
    thread::spawn(move || {
        let Ok((mut c, _)) = listener.accept() else {
            return;
        };
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if c.read(&mut b).unwrap_or(0) == 0 {
                return;
            }
            head.push(b[0]);
        }
        let head = String::from_utf8_lossy(&head).into_owned();
        let key = head
            .lines()
            .find_map(|l| l.strip_prefix("Sec-WebSocket-Key: "))
            .unwrap_or("")
            .to_owned();
        let _ = htx.send(head);
        let accept = script.accept.unwrap_or_else(|| ws_accept_key(&key));
        let proto = script
            .protocol
            .map(|p| format!("Sec-WebSocket-Protocol: {p}\r\n"))
            .unwrap_or_default();
        let mut out = format!(
            "HTTP/1.1 {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n{proto}\r\n",
            script.status
        )
        .into_bytes();
        out.extend_from_slice(&script.frames);
        let _ = c.write_all(&out);
        let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
        let mut buf = [0u8; 4096];
        while let Ok(n) = c.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    (port, rx, hrx)
}

fn door(port: u16, max_bytes: Option<u64>) -> Door<StaticResolver> {
    let mut policy = Policy::listed()
        .allow_private(&format!("http://127.0.0.1:{port}"))
        .unwrap();
    if let Some(b) = max_bytes {
        policy.max_bytes = b;
    }
    Door::new(policy, StaticResolver::new(), 0)
}

fn frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![(if fin { 0x80 } else { 0 }) | opcode];
    if payload.len() < 126 {
        f.push(payload.len() as u8);
    } else if payload.len() <= 0xffff {
        f.push(126);
        f.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        f.push(127);
        f.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    f.extend_from_slice(payload);
    f
}

fn open(
    port: u16,
    d: &mut Door<StaticResolver>,
    protocols: &[String],
) -> Result<ekyuma_connect::WebSocket, FetchError> {
    Connector::new().unwrap().websocket(
        d,
        &format!("ws://127.0.0.1:{port}/live?ticket=t1"),
        &[("Origin".into(), "http://example.test".into())],
        protocols,
        &FixedClock::at(0),
    )
}

fn poll(ws: &mut ekyuma_connect::WebSocket, d: &mut Door<StaticResolver>) -> Vec<WsMessage> {
    ws.poll(d, &FixedClock::at(0), Duration::from_millis(500))
        .unwrap()
}

#[test]
fn the_handshake_carries_the_headers_and_the_first_frames_ride_along() {
    let mut frames = frame(true, 0x1, b"hello");
    frames.extend(frame(true, 0x2, &[1, 2, 3]));
    let (port, _rx, heads) = serve(Script::frames(frames));
    let mut d = door(port, None);
    let mut ws = open(port, &mut d, &["chat".into()]).unwrap_or_else(|e| panic!("{e}"));
    let head = heads.recv().unwrap();
    assert!(
        head.starts_with("GET /live?ticket=t1 HTTP/1.1\r\n"),
        "{head}"
    );
    assert!(
        head.contains("Upgrade: websocket\r\n") && head.contains("Sec-WebSocket-Version: 13\r\n")
    );
    assert!(head.contains("Origin: http://example.test\r\n"));
    assert!(head.contains("Sec-WebSocket-Protocol: chat\r\n"));
    assert_eq!(
        poll(&mut ws, &mut d),
        vec![
            WsMessage::Text("hello".into()),
            WsMessage::Binary(vec![1, 2, 3])
        ]
    );
}

#[test]
fn fragments_are_joined_and_a_ping_between_them_is_answered() {
    let mut frames = frame(false, 0x1, b"he");
    frames.extend(frame(true, 0x9, b"are you there"));
    frames.extend(frame(false, 0x0, b"ll"));
    frames.extend(frame(true, 0x0, b"o"));
    let (port, rx, _h) = serve(Script::frames(frames));
    let mut d = door(port, None);
    let mut ws = open(port, &mut d, &[]).unwrap();
    assert_eq!(poll(&mut ws, &mut d), vec![WsMessage::Text("hello".into())]);
    // The pong came back, masked, with the ping's payload.
    let got = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(got[0], 0x8a);
    assert_eq!(got[1] & 0x80, 0x80, "client frames are masked");
    let mask = [got[2], got[3], got[4], got[5]];
    let body: Vec<u8> = got[6..]
        .iter()
        .enumerate()
        .map(|(i, b)| b ^ mask[i % 4])
        .collect();
    assert_eq!(body, b"are you there");
}

#[test]
fn a_message_the_client_sends_is_masked_and_a_close_is_answered() {
    let (port, rx, _h) = serve(Script::frames(frame(true, 0x8, &[0x03, 0xe8, b'o', b'k'])));
    let mut d = door(port, None);
    let mut ws = open(port, &mut d, &[]).unwrap();
    ws.send_text("hi").unwrap();
    let m = poll(&mut ws, &mut d);
    assert_eq!(
        m,
        vec![WsMessage::Closed {
            code: 1000,
            reason: "ok".into()
        }]
    );
    assert!(ws.is_closed());
    let mut all = Vec::new();
    while let Ok(c) = rx.recv_timeout(Duration::from_millis(300)) {
        all.extend(c);
    }
    assert_eq!(all[0], 0x81, "the text frame");
    assert_eq!(all[1], 0x82, "masked, two bytes");
    assert!(all.len() >= 8 + 6, "and then the closing frame: {all:?}");
    assert_eq!(all[8], 0x88);
}

#[test]
fn a_wrong_accept_key_a_wrong_status_and_an_unoffered_subprotocol_are_refused() {
    for script in [
        Script {
            frames: vec![],
            accept: Some("AAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
            status: "101 Switching Protocols",
            protocol: None,
        },
        Script {
            frames: vec![],
            accept: None,
            status: "200 OK",
            protocol: None,
        },
        Script {
            frames: vec![],
            accept: None,
            status: "101 Switching Protocols",
            protocol: Some("something-else"),
        },
    ] {
        let (port, _rx, _h) = serve(script);
        let mut d = door(port, None);
        let err = open(port, &mut d, &["chat".into()]).unwrap_err();
        assert!(matches!(err, FetchError::Protocol(_)), "{err}");
    }
}

#[test]
fn a_server_that_breaks_the_rules_is_cut_off() {
    // A masked frame from a server, a reserved bit, an unknown opcode and a continuation from nowhere.
    let masked = {
        let mut f = frame(true, 0x1, b"x");
        f[1] |= 0x80;
        f.extend_from_slice(&[0, 0, 0, 0]);
        f
    };
    let reserved = {
        let mut f = frame(true, 0x1, b"x");
        f[0] |= 0x40;
        f
    };
    for bad in [
        masked,
        reserved,
        frame(true, 0x3, b"x"),
        frame(true, 0x0, b"x"),
    ] {
        let (port, _rx, _h) = serve(Script::frames(bad));
        let mut d = door(port, None);
        let mut ws = open(port, &mut d, &[]).unwrap();
        let r = ws.poll(&mut d, &FixedClock::at(0), Duration::from_millis(500));
        assert!(matches!(r, Err(FetchError::Protocol(_))), "{r:?}");
        assert!(ws.is_closed());
    }
}

#[test]
fn a_frame_over_a_megabyte_and_bytes_over_the_budget_are_refused() {
    let big = {
        // Say 2 MB is coming; send only the head.
        let mut f = vec![0x82, 127];
        f.extend_from_slice(&(2u64 * 1024 * 1024).to_be_bytes());
        f
    };
    let (port, _rx, _h) = serve(Script::frames(big));
    let mut d = door(port, None);
    let mut ws = open(port, &mut d, &[]).unwrap();
    let r = ws.poll(&mut d, &FixedClock::at(0), Duration::from_millis(500));
    assert!(matches!(r, Err(FetchError::Protocol(_))), "{r:?}");

    // The handshake alone is about 150 bytes; a budget just above it runs out on the first frame.
    let (port, _rx, _h) = serve(Script::frames(frame(true, 0x1, &[b'a'; 400])));
    let mut d = door(port, Some(300));
    match open(port, &mut d, &[]) {
        Err(FetchError::Refused(_)) => {}
        Ok(mut ws) => {
            let r = ws.poll(&mut d, &FixedClock::at(0), Duration::from_millis(500));
            assert!(matches!(r, Err(FetchError::Refused(_))), "{r:?}");
        }
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn an_address_the_door_does_not_list_is_refused_before_anything_is_dialled() {
    let mut d = Door::new(Policy::listed(), StaticResolver::new(), 0);
    let err = Connector::new()
        .unwrap()
        .websocket(&mut d, "ws://127.0.0.1:9/x", &[], &[], &FixedClock::at(0))
        .unwrap_err();
    assert!(matches!(err, FetchError::Refused(_)), "{err}");
}

#[test]
fn a_stream_that_ends_reads_as_a_dropped_connection() {
    let (port, _rx, _h) = serve(Script::frames(vec![]));
    let mut d = door(port, None);
    let mut ws = open(port, &mut d, &[]).unwrap();
    // The scripted server stops reading after its timeout and closes; poll sees the end.
    let mut seen = Vec::new();
    for _ in 0..10 {
        seen = ws
            .poll(&mut d, &FixedClock::at(0), Duration::from_millis(500))
            .unwrap();
        if !seen.is_empty() {
            break;
        }
    }
    assert_eq!(
        seen,
        vec![WsMessage::Closed {
            code: 1006,
            reason: String::new()
        }]
    );
    let _ = TcpStream::connect("127.0.0.1:1"); // keeps the import used in older toolchains
}
