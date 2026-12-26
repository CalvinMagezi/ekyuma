//! Which cookies go with a request that another site started.

mod common;

use common::{Log, Req, app};
use ekyuma_act::{Action, Session};
use ekyuma_connect::{Connector, FixedClock};
use ekyuma_net::{Door, Policy, StaticResolver};

const BANK: &str = "bank.example.test";
const API: &str = "api.example.test";
const APP: &str = "app.example.test";
const EVIL: &str = "evil.other.test";

fn reply(headers: &[(&str, &str)], body: &str) -> String {
    let head: String = headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}\r\n"))
        .collect();
    format!(
        "HTTP/1.1 200 OK\r\n{head}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

const WORKER: &str = "self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));
self.addEventListener('fetch', (e) => { if (e.request.url.includes('/viaworker')) e.respondWith(fetch(e.request)); });";

/// One server for every name; what it answers goes by the path.
fn serve(r: &Req, port: u16) -> String {
    let origin = r.headers.get("origin").cloned().unwrap_or_default();
    let cors = [
        ("Content-Type", "text/html"),
        ("Access-Control-Allow-Origin", origin.as_str()),
        ("Access-Control-Allow-Credentials", "true"),
    ];
    let bank = format!("http://{BANK}:{port}");
    match r.path.as_str() {
        "/sw.js" => reply(&[("Content-Type", "text/javascript")], WORKER),
        "/push" => reply(
            &[("Content-Type", "text/html")],
            "<script>history.pushState(null, '', '/bounce'); location.href = '/b';</script>",
        ),
        "/b" => reply(
            &[("Content-Type", "text/html")],
            "<script>history.back()</script>",
        ),
        "/bounce" => {
            format!("HTTP/1.1 302 Found\r\nLocation: {bank}/transfer\r\nContent-Length: 0\r\n\r\n")
        }
        "/login" => reply(
            &[
                ("Content-Type", "text/html"),
                ("Set-Cookie", "strict=1; SameSite=Strict; Path=/"),
                ("Set-Cookie", "lax=1; SameSite=Lax; Path=/"),
                ("Set-Cookie", "unset=1; Path=/"),
                ("Set-Cookie", "wide=1; Domain=example.test; SameSite=Strict"),
            ],
            "<p>in</p>",
        ),
        "/plant" => reply(
            &[
                cors[0],
                cors[1],
                cors[2],
                ("Set-Cookie", "planted=1; Path=/"),
            ],
            "ok",
        ),
        "/links" => reply(
            &[("Content-Type", "text/html")],
            &format!(
                "<a href='{bank}/link'>link</a>\
                 <form method=post action='{bank}/post'><button>send</button></form>\
                 <script src='{bank}/script'></script>\
                 <script>fetch('{bank}/fetched', {{ credentials: 'include' }});\
                 fetch('{bank}/plant', {{ credentials: 'include' }});</script>"
            ),
        ),
        "/own" => reply(
            &[("Content-Type", "text/html")],
            &format!(
                "<p>own</p><script>fetch('http://{API}:{port}/data', {{ credentials: 'include' }})</script>"
            ),
        ),
        _ => reply(&cors, "<p>ok</p>"),
    }
}

fn start() -> (Session<StaticResolver>, u16, Log) {
    // The handler needs the port it is served on, which is known only once it is listening.
    let port = std::sync::Arc::new(std::sync::OnceLock::new());
    let known = port.clone();
    let (number, log) = app(move |r: &Req| serve(r, *known.get().unwrap()));
    port.set(number).unwrap();
    let mut policy = Policy::listed();
    let mut names = StaticResolver::new();
    for host in [BANK, API, APP, EVIL] {
        policy = policy
            .allow_private(&format!("http://{host}:{number}"))
            .unwrap();
        names = names.with(host, &["127.0.0.1"]);
    }
    let mut s = Session::new(
        Connector::new().unwrap(),
        Door::new(policy, names, 0),
        Box::new(FixedClock::at(0)),
    );
    s.enable_scripts();
    (s, number, log)
}

fn open(s: &mut Session<StaticResolver>, host: &str, port: u16, path: &str) {
    s.open(&format!("http://{host}:{port}{path}")).unwrap();
}

fn click(s: &mut Session<StaticResolver>, what: &str) {
    let shown = s.snapshot(2_000).unwrap();
    let reference = common::reference(&shown, what);
    s.act(Action::Click { reference }).unwrap();
}

/// The names of the cookies the last request for `path` carried.
fn carried(log: &Log, path: &str) -> String {
    let log = log.lock().unwrap();
    let r = log
        .iter()
        .rev()
        .find(|r| r.path == path)
        .unwrap_or_else(|| panic!("{path} was never asked for"));
    let cookies = r.headers.get("cookie").map_or("", String::as_str);
    let mut names: Vec<&str> = cookies
        .split("; ")
        .filter_map(|c| c.split_once('=').map(|(n, _)| n))
        .collect();
    names.sort_unstable();
    names.join(",")
}

#[test]
fn another_sites_page_cannot_act_with_the_lanes_sign_in() {
    let (mut s, port, log) = start();
    open(&mut s, BANK, port, "/login");
    // The agent's own visit is like the address bar: everything goes.
    open(&mut s, BANK, port, "/direct");
    assert_eq!(carried(&log, "/direct"), "lax,strict,unset,wide");

    open(&mut s, EVIL, port, "/links");
    for part in ["/script", "/fetched", "/plant"] {
        assert_eq!(carried(&log, part), "", "{part}");
    }
    click(&mut s, "link \"link\"");
    // Fresh cookies that name no SameSite count as Lax here all the same.
    assert_eq!(carried(&log, "/link"), "lax,unset");

    open(&mut s, EVIL, port, "/links");
    click(&mut s, "button \"send\"");
    // Lax ones stay back from a form post; an unnamed one goes for two minutes, as in Chromium.
    assert_eq!(carried(&log, "/post"), "unset");

    // Nothing that page planted was kept.
    open(&mut s, BANK, port, "/after");
    assert_eq!(carried(&log, "/after"), "lax,strict,unset,wide");
}

#[test]
fn names_under_one_registrable_domain_are_one_site() {
    let (mut s, port, log) = start();
    open(&mut s, BANK, port, "/login");
    open(&mut s, APP, port, "/own");
    assert_eq!(carried(&log, "/own"), "wide");
    assert_eq!(carried(&log, "/data"), "wide");
}

#[test]
fn going_back_asks_as_the_first_visit_did() {
    let (mut s, port, log) = start();
    open(&mut s, BANK, port, "/login");
    open(&mut s, EVIL, port, "/links");
    click(&mut s, "link \"link\"");
    open(&mut s, EVIL, port, "/links");
    s.act(Action::Back).unwrap();
    assert_eq!(carried(&log, "/link"), "lax,unset");
}

#[test]
fn an_entry_a_page_writes_into_history_is_that_pages_own() {
    let (mut s, port, log) = start();
    open(&mut s, BANK, port, "/login");
    open(&mut s, EVIL, port, "/push");
    assert_eq!(carried(&log, "/transfer"), "lax,unset");
}

#[test]
fn a_service_worker_passing_a_load_on_does_not_make_it_the_sites_own() {
    // `localhost` may run a worker over plain HTTP, and is another site than 127.0.0.1.
    let (port, log) = app(|r: &Req| match r.path.as_str() {
        "/sw.js" => reply(&[("Content-Type", "text/javascript")], WORKER),
        "/login" => reply(
            &[
                ("Content-Type", "text/html"),
                ("Set-Cookie", "strict=1; SameSite=Strict; Path=/"),
                ("Set-Cookie", "lax=1; SameSite=Lax; Path=/"),
            ],
            "<p>in</p><script>navigator.serviceWorker.register('/sw.js')</script>",
        ),
        "/links" => {
            let port = r.headers["host"].rsplit(':').next().unwrap();
            reply(
                &[("Content-Type", "text/html")],
                &format!("<a href='http://localhost:{port}/viaworker'>worker</a>"),
            )
        }
        _ => reply(&[("Content-Type", "text/html")], "<p>ok</p>"),
    });
    let policy = Policy::listed()
        .allow_private(&format!("http://localhost:{port}"))
        .unwrap()
        .allow_private(&format!("http://127.0.0.1:{port}"))
        .unwrap();
    let names = StaticResolver::new()
        .with("localhost", &["127.0.0.1"])
        .with("127.0.0.1", &["127.0.0.1"]);
    let mut s = Session::new(
        Connector::new().unwrap(),
        Door::new(policy, names, 0),
        Box::new(FixedClock::at(0)),
    );
    s.enable_scripts();
    open(&mut s, "localhost", port, "/login");
    open(&mut s, "127.0.0.1", port, "/links");
    click(&mut s, "link \"worker\"");
    assert_eq!(carried(&log, "/viaworker"), "lax");
    assert!(log.lock().unwrap().iter().any(|r| r.path == "/sw.js"));
}
