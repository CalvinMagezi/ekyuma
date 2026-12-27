//! The connector against a scripted local server. The server is listed as a private origin because
//! it lives on loopback; everything else about the door still applies.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

use ekyuma_connect::{Connector, FetchError, FixedClock, Method, Request};
use ekyuma_net::{Door, Policy, StaticResolver};

type Seen = Arc<Mutex<Vec<String>>>;

/// Serve one scripted reply per connection, in order, and record each request as text.
fn serve(replies: Vec<Vec<u8>>) -> (u16, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Arc::default();
    let log = seen.clone();
    thread::spawn(move || {
        for reply in replies {
            let Ok((mut conn, _)) = listener.accept() else {
                return;
            };
            let req = read_request(&mut conn);
            log.lock().unwrap().push(req);
            let _ = conn.write_all(&reply);
            let _ = conn.flush();
        }
    });
    (port, seen)
}

fn read_request(conn: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if conn.read(&mut byte).unwrap_or(0) == 0 {
            break;
        }
        buf.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let len = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().parse::<usize>().unwrap())
        })
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    conn.read_exact(&mut body).unwrap();
    format!("{head}{}", String::from_utf8_lossy(&body))
}

fn door_for(port: u16) -> Door<StaticResolver> {
    door_with(Policy::listed(), port)
}

fn door_with(policy: Policy, port: u16) -> Door<StaticResolver> {
    let policy = policy
        .allow_private(&format!("http://127.0.0.1:{port}"))
        .unwrap();
    Door::new(policy, StaticResolver::new(), 0)
}

fn ok(body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

#[test]
fn fetches_a_sized_body_and_sends_an_honest_request() {
    let (port, seen) = serve(vec![ok("<p>hello</p>")]);
    let mut door = door_for(port);
    let (resp, pinned) = Connector::new()
        .unwrap()
        .get(
            &mut door,
            &format!("http://127.0.0.1:{port}/a/b?x=1"),
            &FixedClock::at(0),
        )
        .unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, b"<p>hello</p>");
    assert_eq!(resp.header("content-type"), Some("text/html"));
    assert_eq!(pinned.url().path(), "/a/b");

    let req = seen.lock().unwrap()[0].clone();
    assert!(req.starts_with("GET /a/b?x=1 HTTP/1.1\r\n"), "{req}");
    assert!(req.contains(&format!("Host: 127.0.0.1:{port}\r\n")));
    assert!(req.contains("User-Agent: ekyuma/"));
    assert!(req.contains("Accept-Encoding: gzip\r\n"));
    assert!(req.contains("Connection: close\r\n"));
}

#[test]
fn reads_chunked_and_close_delimited_bodies() {
    let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6;ext=1\r\n world\r\n0\r\nTrailer: x\r\n\r\n".to_vec();
    let until_close = b"HTTP/1.1 200 OK\r\n\r\nno length here".to_vec();
    let (port, _) = serve(vec![chunked, until_close]);
    let mut door = door_for(port);
    let c = Connector::new().unwrap();
    let clock = FixedClock::at(0);
    let (r1, _) = c
        .get(&mut door, &format!("http://127.0.0.1:{port}/"), &clock)
        .unwrap();
    assert_eq!(r1.body, b"hello world");
    let (r2, _) = c
        .get(&mut door, &format!("http://127.0.0.1:{port}/"), &clock)
        .unwrap();
    assert_eq!(r2.body, b"no length here");
}

#[test]
fn follows_redirects_through_the_door_and_turns_a_post_into_a_get() {
    let to_b = b"HTTP/1.1 302 Found\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n".to_vec();
    let (port, seen) = serve(vec![to_b, ok("landed")]);
    let mut door = door_for(port);
    let req = Request {
        method: Method::Post,
        headers: vec![(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body: b"a=1&b=2".to_vec(),
        only_to: Vec::new(),
        cache: Default::default(),
    };
    let (resp, pinned) = Connector::new()
        .unwrap()
        .request(
            &mut door,
            &format!("http://127.0.0.1:{port}/form"),
            req,
            &FixedClock::at(0),
        )
        .unwrap();
    assert_eq!(resp.body, b"landed");
    assert_eq!(pinned.url().path(), "/b");
    let seen = seen.lock().unwrap();
    assert!(seen[0].starts_with("POST /form HTTP/1.1"));
    assert!(seen[0].contains("Content-Length: 7\r\n"));
    assert!(seen[0].ends_with("a=1&b=2"));
    assert!(seen[1].starts_with("GET /b HTTP/1.1"));
    assert!(!seen[1].contains("Content-Type"));
}

#[test]
fn a_redirect_off_the_list_is_refused_by_the_door() {
    let away =
        b"HTTP/1.1 302 Found\r\nLocation: http://other.example.com/\r\nContent-Length: 0\r\n\r\n"
            .to_vec();
    let (port, _) = serve(vec![away]);
    let mut door = door_for(port);
    let err = Connector::new()
        .unwrap()
        .get(
            &mut door,
            &format!("http://127.0.0.1:{port}/"),
            &FixedClock::at(0),
        )
        .unwrap_err();
    assert!(matches!(err, FetchError::Refused(ref r) if r.code() == "not_listed"));
}

#[test]
fn a_redirect_to_the_metadata_address_is_refused_even_when_listed_private() {
    let away = b"HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest\r\nContent-Length: 0\r\n\r\n".to_vec();
    let (port, _) = serve(vec![away]);
    let policy = Policy::listed()
        .allow_private("http://169.254.169.254")
        .unwrap();
    let mut door = door_with(policy, port);
    let err = Connector::new()
        .unwrap()
        .get(
            &mut door,
            &format!("http://127.0.0.1:{port}/"),
            &FixedClock::at(0),
        )
        .unwrap_err();
    assert!(matches!(err, FetchError::Refused(ref r) if r.code() == "address"));
}

#[test]
fn the_byte_budget_cuts_off_a_large_body() {
    let big = "x".repeat(10_000);
    let (port, _) = serve(vec![ok(&big)]);
    let mut policy = Policy::listed();
    policy.max_bytes = 2_000;
    let mut door = door_with(policy, port);
    let err = Connector::new()
        .unwrap()
        .get(
            &mut door,
            &format!("http://127.0.0.1:{port}/"),
            &FixedClock::at(0),
        )
        .unwrap_err();
    assert!(
        matches!(err, FetchError::Refused(ref r) if r.code() == "byte_budget"),
        "{err}"
    );
}

fn gzip(body: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut e, body).unwrap();
    e.finish().unwrap()
}

fn compressed(encoding: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 200 OK\r\nContent-Encoding: {encoding}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

#[test]
fn a_gzip_reply_is_unpacked_and_only_what_was_sent_is_counted() {
    let page = "<p>hello</p>".repeat(2_000);
    let packed = gzip(page.as_bytes());
    let mut chunked =
        b"HTTP/1.1 200 OK\r\nContent-Encoding: x-gzip\r\nTransfer-Encoding: chunked\r\n\r\n"
            .to_vec();
    chunked.extend(format!("{:x}\r\n", packed.len()).into_bytes());
    chunked.extend(&packed);
    chunked.extend(b"\r\n0\r\n\r\n");
    let (port, _) = serve(vec![compressed("gzip", &packed), chunked]);
    let mut door = door_for(port);
    let c = Connector::new().unwrap();
    for _ in 0..2 {
        let (resp, _) = c
            .get(
                &mut door,
                &format!("http://127.0.0.1:{port}/"),
                &FixedClock::at(0),
            )
            .unwrap();
        assert_eq!(resp.body, page.as_bytes());
    }
    assert!(door.budget().bytes() < 2_000, "{}", door.budget().bytes());
    assert!(door.link().bytes() < 2_000, "{}", door.link().bytes());
}

#[test]
fn a_small_reply_cannot_unpack_past_the_byte_budget() {
    let bomb = compressed("gzip", &gzip(&vec![0u8; 3_000_000]));
    let (port, _) = serve(vec![bomb.clone(), bomb]);
    let mut policy = Policy::listed();
    policy.max_bytes = 4_000_000;
    let mut door = door_with(policy, port);
    let c = Connector::new().unwrap();
    let url = format!("http://127.0.0.1:{port}/");
    // The first fits. The run has no room left for a second.
    c.get(&mut door, &url, &FixedClock::at(0)).unwrap();
    let err = c.get(&mut door, &url, &FixedClock::at(0)).unwrap_err();
    assert!(
        matches!(err, FetchError::Refused(ref r) if r.code() == "byte_budget"),
        "{err}"
    );
}

#[test]
fn an_encoding_we_did_not_ask_for_or_a_broken_body_is_an_error() {
    let mut cut = gzip(&[7u8; 500]);
    cut.truncate(cut.len() - 6);
    let replies = vec![
        compressed("br", b"abc"),
        compressed("gzip", b"abc"),
        compressed("gzip", &cut),
        compressed("gzip, gzip", &gzip(&gzip(b"twice"))),
    ];
    let n = replies.len();
    let (port, _) = serve(replies);
    let mut door = door_for(port);
    let c = Connector::new().unwrap();
    for _ in 0..n {
        let err = c
            .get(
                &mut door,
                &format!("http://127.0.0.1:{port}/"),
                &FixedClock::at(0),
            )
            .unwrap_err();
        assert!(matches!(err, FetchError::Protocol(_)), "{err}");
    }
}

#[test]
fn garbage_and_truncated_replies_are_protocol_errors_not_panics() {
    let replies = vec![
        b"not http at all\r\n\r\n".to_vec(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nshort".to_vec(),
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n".to_vec(),
        b"HTTP/1.1 200 OK\r\nContent-Length: nope\r\n\r\n".to_vec(),
        Vec::new(),
    ];
    let n = replies.len();
    let (port, _) = serve(replies);
    let mut door = door_for(port);
    let c = Connector::new().unwrap();
    for _ in 0..n {
        let r = c.get(
            &mut door,
            &format!("http://127.0.0.1:{port}/"),
            &FixedClock::at(0),
        );
        assert!(matches!(r, Err(FetchError::Protocol(_))), "{r:?}");
    }
}

#[test]
fn an_oversized_head_is_refused() {
    let mut reply = b"HTTP/1.1 200 OK\r\n".to_vec();
    for i in 0..3000 {
        reply.extend_from_slice(format!("X-Pad-{i}: {}\r\n", "a".repeat(40)).as_bytes());
    }
    reply.extend_from_slice(b"\r\n");
    let (port, _) = serve(vec![reply]);
    let mut door = door_for(port);
    let r = Connector::new().unwrap().get(
        &mut door,
        &format!("http://127.0.0.1:{port}/"),
        &FixedClock::at(0),
    );
    assert!(
        matches!(r, Err(FetchError::Protocol(_) | FetchError::Refused(_))),
        "{r:?}"
    );
}

#[test]
fn request_headers_cannot_smuggle_a_second_request_or_override_ours() {
    let c = Connector::new().unwrap();
    let mut door = door_for(1);
    let clock = FixedClock::at(0);
    for (k, v) in [
        ("Cookie", "a=1\r\nHost: evil.example.com"),
        ("X-A", "line\nbreak"),
        ("Bad Name", "v"),
        ("Host", "evil.example.com"),
        ("content-length", "0"),
        ("Accept-Encoding", "gzip"),
        ("Transfer-Encoding", "chunked"),
    ] {
        let req = Request {
            method: Method::Get,
            headers: vec![(k.into(), v.into())],
            body: vec![],
            only_to: Vec::new(),
            cache: Default::default(),
        };
        let r = c.request(&mut door, "http://127.0.0.1:1/", req, &clock);
        assert!(matches!(r, Err(FetchError::BadRequest(_))), "{k}: {r:?}");
    }
    let req = Request {
        method: Method::Get,
        headers: vec![],
        body: b"x".to_vec(),
        only_to: Vec::new(),
        cache: Default::default(),
    };
    assert!(matches!(
        c.request(&mut door, "http://127.0.0.1:1/", req, &clock),
        Err(FetchError::BadRequest(_))
    ));
}

#[test]
fn a_refused_address_never_connects() {
    // Nothing listens; if the connector dialled, this would be a Connect error, not a refusal.
    let mut door = Door::new(Policy::public_web(), StaticResolver::new(), 0);
    let r = Connector::new()
        .unwrap()
        .get(&mut door, "http://127.0.0.1/", &FixedClock::at(0));
    assert!(matches!(r, Err(FetchError::Refused(ref r)) if r.code() == "address"));
}

#[test]
fn error_text_carries_no_url_or_header_value() {
    let mut door = Door::new(Policy::public_web(), StaticResolver::new(), 0);
    let r = Connector::new().unwrap().get(
        &mut door,
        "http://127.0.0.1/p?token=CANARYQUERY",
        &FixedClock::at(0),
    );
    let text = format!(
        "{} | {:?}",
        r.as_ref().unwrap_err(),
        r.as_ref().unwrap_err()
    );
    assert!(!text.contains("CANARY"), "{text}");
}

#[test]
fn the_trace_lists_every_hop_without_the_query() {
    let to_b = b"HTTP/1.1 302 Found\r\nLocation: /b?next=CANARYQUERY\r\nContent-Length: 0\r\n\r\n"
        .to_vec();
    let (port, _) = serve(vec![to_b, ok("done")]);
    let mut door = door_for(port);
    let mut steps = Vec::new();
    Connector::new()
        .unwrap()
        .request_traced(
            &mut door,
            &format!("http://127.0.0.1:{port}/a?token=CANARYQUERY"),
            Request::get(),
            &FixedClock::at(0),
            &mut steps,
        )
        .unwrap();
    assert_eq!(steps.len(), 2);
    assert_eq!((steps[0].status, steps[1].status), (302, 200));
    assert!(steps[0].url.ends_with("/a?[query]"), "{:?}", steps[0]);
    assert!(!format!("{steps:?}").contains("CANARY"));
}

#[test]
fn what_follows_a_gzip_body_is_ignored_and_an_empty_one_may_name_anything() {
    let mut padded = gzip(b"hello ");
    padded.extend(gzip(b"world"));
    padded.extend(b"\r\n\0\0\0");
    let replies = vec![
        compressed("gzip", &padded),
        compressed("br", b""),
        compressed("identity\r\nContent-Encoding: gzip", &gzip(b"second line")),
    ];
    let (port, _) = serve(replies);
    let mut door = door_for(port);
    let c = Connector::new().unwrap();
    let url = format!("http://127.0.0.1:{port}/");
    for want in [&b"hello world"[..], b"", b"second line"] {
        let (resp, _) = c.get(&mut door, &url, &FixedClock::at(0)).unwrap();
        assert_eq!(resp.body, want);
    }
}

#[test]
fn a_broken_bomb_still_spends_the_budget() {
    let mut bomb = gzip(&vec![0u8; 3_000_000]);
    let crc = bomb.len() - 8;
    bomb[crc] ^= 1;
    let reply = compressed("gzip", &bomb);
    let (port, _) = serve(vec![reply.clone(), reply]);
    let mut policy = Policy::listed();
    policy.max_bytes = 4_000_000;
    let mut door = door_with(policy, port);
    let c = Connector::new().unwrap();
    let url = format!("http://127.0.0.1:{port}/");
    let first = c.get(&mut door, &url, &FixedClock::at(0)).unwrap_err();
    assert!(matches!(first, FetchError::Protocol(_)), "{first}");
    assert!(door.budget().unpacked_room() <= 1_000_000);
    let second = c.get(&mut door, &url, &FixedClock::at(0)).unwrap_err();
    assert!(
        matches!(second, FetchError::Refused(ref r) if r.code() == "byte_budget"),
        "{second}"
    );
}

#[test]
fn a_part_of_a_file_is_asked_for_as_it_is() {
    let (port, seen) = serve(vec![ok("part")]);
    let mut door = door_for(port);
    let req = Request {
        method: Method::Get,
        headers: vec![("Range".into(), "bytes=0-3".into())],
        body: vec![],
        only_to: Vec::new(),
        cache: Default::default(),
    };
    Connector::new()
        .unwrap()
        .request(
            &mut door,
            &format!("http://127.0.0.1:{port}/"),
            req,
            &FixedClock::at(0),
        )
        .unwrap();
    let sent = seen.lock().unwrap()[0].clone();
    assert!(sent.contains("Accept-Encoding: identity\r\n"), "{sent}");
}
