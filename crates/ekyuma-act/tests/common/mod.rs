//! Helpers shared by the integration tests: a scripted web app on loopback and a session over it.
#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use ekyuma_act::Session;
use ekyuma_connect::{Connector, FixedClock};
use ekyuma_net::{Door, Policy, StaticResolver};

#[derive(Clone, Debug)]
pub struct Req {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: String,
}

pub type Log = Arc<Mutex<Vec<Req>>>;

pub fn app(handler: impl Fn(&Req) -> String + Send + 'static) -> (u16, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let log: Log = Arc::default();
    let l = log.clone();
    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { return };
            let mut buf = Vec::new();
            let mut b = [0u8; 1];
            while !buf.ends_with(b"\r\n\r\n") {
                if c.read(&mut b).unwrap_or(0) == 0 {
                    break;
                }
                buf.push(b[0]);
            }
            let head = String::from_utf8_lossy(&buf).into_owned();
            let mut lines = head.lines();
            let first = lines.next().unwrap_or("");
            let mut parts = first.split(' ');
            let (method, path) = (
                parts.next().unwrap_or("").to_owned(),
                parts.next().unwrap_or("").to_owned(),
            );
            let headers: HashMap<String, String> = lines
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
                .collect();
            let len: usize = headers
                .get("content-length")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let mut body = vec![0u8; len];
            let _ = c.read_exact(&mut body);
            let req = Req {
                method,
                path,
                headers,
                body: String::from_utf8_lossy(&body).into_owned(),
            };
            let reply = handler(&req);
            l.lock().unwrap().push(req);
            let _ = c.write_all(reply.as_bytes());
        }
    });
    (port, log)
}

/// A port that was free a moment ago, so nothing listens on it.
pub fn unused_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

pub fn page(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

pub fn redirect(to: &str, cookie: Option<&str>) -> String {
    let c = cookie
        .map(|c| format!("Set-Cookie: {c}\r\n"))
        .unwrap_or_default();
    format!("HTTP/1.1 303 See Other\r\nLocation: {to}\r\n{c}Content-Length: 0\r\n\r\n")
}

pub fn session(ports: &[u16]) -> Session<StaticResolver> {
    let mut policy = Policy::listed();
    for p in ports {
        policy = policy
            .allow_private(&format!("http://127.0.0.1:{p}"))
            .unwrap();
    }
    Session::new(
        Connector::new().unwrap(),
        Door::new(policy, StaticResolver::new(), 0),
        Box::new(FixedClock::at(0)),
    )
}

/// The reference of the first node in a snapshot line containing `needle`.
pub fn reference(snapshot: &str, needle: &str) -> String {
    let line = snapshot
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle}:\n{snapshot}"));
    let start = line
        .rfind(" [e")
        .unwrap_or_else(|| panic!("no reference on: {line}"))
        + 2;
    line[start..line.len() - 1].to_owned()
}
