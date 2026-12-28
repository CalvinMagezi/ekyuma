//! The `speed` op as a host sees it: what a page asks for on a first visit, what is wrong with it,
//! and what changed since the last look.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::{Value, json};

const PAGE: &str = r#"<!doctype html><title>Stock</title>
<head><script src="/head.js"></script><link rel="stylesheet" href="/site.css"></head>
<body><p>Counted stock for the shop, sorted by shelf and by the day it arrived.</p>
<img src="/shelf.svg"><img loading="lazy" src="/later.svg">
<script type="module" src="/app.js"></script></body>"#;

/// The app: its script grows when `release` is above zero, as a new build's would.
fn serve(release: Arc<AtomicUsize>, asked: Arc<Mutex<Vec<String>>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { return };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && c.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
            asked.lock().unwrap().push(path.clone());
            let pad = "x".repeat(20_000 + 30_000 * release.load(Ordering::SeqCst));
            let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'/>";
            let (kind, keep, body) = match path.as_str() {
                "/head.js" => (
                    "text/javascript",
                    "Cache-Control: max-age=31536000, immutable\r\n",
                    "window.ready = 1;".to_owned(),
                ),
                "/site.css" => ("text/css", "", "p { color: black }".to_owned()),
                "/app.js" => (
                    "text/javascript",
                    "",
                    // The wide layout alone asks for more: a phone visit must not look wide.
                    format!(
                        "if (window.never) import('./rare.js'); \
                         if (innerWidth > 600) fetch('/wide.json'); //{pad}"
                    ),
                ),
                "/rare.js" => ("text/javascript", "", format!("export default 1; //{pad}")),
                "/shelf.svg" | "/later.svg" => ("image/svg+xml", "", svg.to_owned()),
                _ => ("text/html", "", PAGE.to_owned()),
            };
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\n{keep}Content-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = c.write_all(reply.as_bytes());
        }
    });
    port
}

fn run(requests: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ekyuma"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the worker");
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    lines.next();
    let replies = requests
        .iter()
        .map(|r| {
            writeln!(stdin, "{r}").unwrap();
            serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap()
        })
        .collect();
    drop(stdin);
    let _ = child.wait();
    replies
}

fn init(base: &str) -> Value {
    json!({"id": 0, "op": "init",
        "policy": {"scope": "listed", "allow_private": [base], "scripts": true}})
}

fn problems(speed: &Value) -> String {
    speed["result"]["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("{speed}"))
        .iter()
        .map(|f| f["problem"].as_str().unwrap())
        .collect::<Vec<_>>()
        .join("; ")
}

#[test]
fn a_page_is_weighed_judged_and_compared_with_the_last_look() {
    let release = Arc::new(AtomicUsize::new(0));
    let asked = Arc::default();
    let port = serve(Arc::clone(&release), Arc::clone(&asked));
    let base = format!("http://127.0.0.1:{port}");
    let url = format!("{base}/");

    let replies = run(&[
        init(&base),
        json!({"id": 1, "op": "open", "url": url}),
        json!({"id": 2, "op": "speed"}),
        json!({"id": 3, "op": "save_check", "name": "the stock page",
            "expect": [{"expect_text": "Counted stock"}]}),
    ]);
    // A saved run holds the visit: it was a load.
    let steps = &replies[3]["result"]["check"]["steps"];
    // The open, the visit and what was expected.
    assert_eq!(steps.as_array().map(Vec::len), Some(3), "{}", replies[3]);
    assert_eq!(steps[1], json!({"open": "/"}), "{}", replies[3]);
    let first = &replies[2];
    assert_eq!(first["ok"], true, "{first}");
    let found = problems(first);
    assert!(found.contains("1 script in the head"), "{found}");
    assert!(found.contains("sent without compression"), "{found}");
    assert!(found.contains("downloaded again on every visit"), "{found}");

    let browser = &first["result"]["any_browser"];
    assert_eq!(browser["blocking_first_paint"]["files"], 2, "{first}");
    // head.js and app.js: rare.js is only fetched ahead.
    assert_eq!(browser["by_kind"]["script"]["files"], 2, "{first}");
    assert_eq!(browser["by_kind"]["image"]["files"], 1, "{first}");
    assert!(browser["by_kind"]["data"].is_null(), "{first}");
    let notes = first["result"]["notes"].to_string();
    assert!(
        notes.contains("1 lazy script") && notes.contains("1 lazy picture"),
        "{notes}"
    );
    assert!(browser["estimated_s"]["2g"]["everything"].as_f64().unwrap() > 1.0);
    // A first visit: the copy the open left was not used.
    let head = asked
        .lock()
        .unwrap()
        .iter()
        .filter(|p| *p == "/head.js")
        .count();
    assert_eq!(head, 2);

    release.store(1, Ordering::SeqCst);
    let replies = run(&[
        init(&base),
        // With no page open, the address is named.
        json!({"id": 1, "op": "speed", "url": url, "baseline": first["result"]}),
        json!({"id": 2, "op": "speed", "baseline": {"nonsense": true}}),
    ]);
    let changes = &replies[1]["result"]["changes"];
    assert_eq!(changes["grown"][0]["file"], "/app.js", "{}", replies[1]);
    assert_eq!(changes["grown"].as_array().unwrap().len(), 1, "{changes}");
    assert_eq!(changes["added"], json!([]), "{changes}");
    assert_eq!(replies[2]["error"]["code"], "bad_value", "{}", replies[2]);
}

#[test]
fn a_script_the_engine_cannot_read_is_still_weighed_and_a_preload_once() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { return };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && c.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            let pad = "x".repeat(50_000);
            let (status, kind, body) = match head.split(' ').nth(1).unwrap_or_default() {
                "/index.js" => (
                    "200 OK",
                    "text/javascript",
                    format!("import './vendor.js'; this is not a script //{pad}"),
                ),
                "/moved.js" => ("302 Found\r\nLocation: /vendor.js", "text/plain", String::new()),
                "/vendor.js" => ("200 OK", "text/javascript", format!("export default 1; //{pad}")),
                "/api.json" => ("200 OK", "application/json", "{}".to_owned()),
                _ => (
                    "200 OK",
                    "text/html",
                    "<link rel=preload as=fetch href=/api.json><head><script src=/moved.js defer></script>\
                     </head><script>fetch('/api.json')</script><script type=module src=/index.js></script>"
                        .to_owned(),
                ),
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = c.write_all(reply.as_bytes());
        }
    });
    let base = format!("http://127.0.0.1:{port}");
    let replies = run(&[
        init(&base),
        json!({"id": 1, "op": "speed", "url": format!("{base}/")}),
    ]);
    let browser = &replies[1]["result"]["any_browser"];
    assert_eq!(browser["by_kind"]["data"]["files"], 1, "{}", replies[1]);
    assert!(
        browser["by_kind"]["script"]["kb"].as_u64().unwrap() > 90,
        "{}",
        replies[1]
    );
    assert!(
        !replies[1]["result"]["notes"]
            .to_string()
            .contains("lazy script")
    );
}

#[test]
fn a_speed_look_needs_a_page_or_an_address() {
    let replies = run(&[
        init("http://127.0.0.1:9"),
        json!({"id": 1, "op": "speed"}),
        json!({"id": 2, "op": "speed", "width": 10, "url": "http://127.0.0.1:9/"}),
    ]);
    assert_eq!(replies[1]["error"]["code"], "no_page", "{}", replies[1]);
    assert_eq!(replies[2]["error"]["code"], "bad_size", "{}", replies[2]);
}
