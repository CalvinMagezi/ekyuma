//! Loading a page through the door against a scripted local server.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

use ekyuma_connect::{Connector, FetchError, FixedClock};
use ekyuma_core::{Event, EventLog};
use ekyuma_dom::{LoadError, load};
use ekyuma_net::{Door, Policy, StaticResolver};

fn serve(replies: Vec<Vec<u8>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for reply in replies {
            let Ok((mut c, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0u8; 2048];
            let _ = c.read(&mut buf);
            let _ = c.write_all(&reply);
        }
    });
    port
}

fn html(ct: &str, body: &[u8]) -> Vec<u8> {
    let mut r = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    r.extend_from_slice(body);
    r
}

fn door(port: u16) -> Door<StaticResolver> {
    let p = Policy::listed()
        .allow_private(&format!("http://127.0.0.1:{port}"))
        .unwrap();
    Door::new(p, StaticResolver::new(), 0)
}

#[test]
fn a_page_loads_parses_and_is_logged_without_its_query() {
    let redirect =
        b"HTTP/1.1 302 Found\r\nLocation: /home?session=CANARYQUERY\r\nContent-Length: 0\r\n\r\n"
            .to_vec();
    let page = html(
        "text/html; charset=ISO-8859-1",
        b"<title>caf\xe9</title><p>hi",
    );
    let port = serve(vec![redirect, page]);
    let mut log = EventLog::default();
    let p = load(
        &Connector::new().unwrap(),
        &mut door(port),
        &format!("http://127.0.0.1:{port}/start?token=CANARYQUERY"),
        &FixedClock::at(0),
        &mut log,
    )
    .unwrap();
    assert_eq!(p.status, 200);
    assert_eq!(p.url.path(), "/home");
    assert_eq!(p.document.title().as_deref(), Some("café"));

    let kinds: Vec<&str> = log
        .events()
        .iter()
        .map(|e| match e {
            Event::Navigate { .. } => "navigate",
            Event::Request { .. } => "request",
            Event::Response { .. } => "response",
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        ["navigate", "request", "response", "request", "response"]
    );
    assert!(!log.to_json_lines().contains("CANARY"));
}

#[test]
fn a_refusal_is_logged_and_returned() {
    let mut log = EventLog::default();
    let mut d = Door::new(Policy::public_web(), StaticResolver::new(), 0);
    let e = load(
        &Connector::new().unwrap(),
        &mut d,
        "http://127.0.0.1/secret?token=CANARYQUERY",
        &FixedClock::at(0),
        &mut log,
    )
    .unwrap_err();
    assert!(matches!(e, LoadError::Fetch(FetchError::Refused(_))));
    assert!(
        log.events()
            .iter()
            .any(|e| matches!(e, Event::Refused { code, .. } if code == "address"))
    );
    assert!(!log.to_json_lines().contains("CANARY"));
}

#[test]
fn a_reply_that_is_not_a_page_says_so() {
    let port = serve(vec![html("application/json", b"{\"a\":1}")]);
    let e = load(
        &Connector::new().unwrap(),
        &mut door(port),
        &format!("http://127.0.0.1:{port}/api"),
        &FixedClock::at(0),
        &mut EventLog::default(),
    )
    .unwrap_err();
    assert!(
        matches!(e, LoadError::NotHtml { status: 200, ref content_type, .. } if content_type == "application/json")
    );
}

#[test]
fn a_missing_content_type_is_read_as_a_page() {
    let port = serve(vec![
        b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n<p>hi</p>".to_vec(),
    ]);
    let p = load(
        &Connector::new().unwrap(),
        &mut door(port),
        &format!("http://127.0.0.1:{port}/"),
        &FixedClock::at(0),
        &mut EventLog::default(),
    )
    .unwrap();
    assert_eq!(p.document.elements_by_tag("p").len(), 1);
}
