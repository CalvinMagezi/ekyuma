//! What a run spends, when a server says what may be used again.

mod common;

use common::{Log, Req, app, page, session};
use ekyuma_net::{Network, StaticResolver};

type Session = ekyuma_act::Session<StaticResolver>;

fn at(port: u16, path: &str) -> String {
    format!("http://127.0.0.1:{port}{path}")
}

fn file(content_type: &str, extra: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

const INDEX: &str = r#"<!doctype html><title>Stock</title><p id=a></p><p id=b></p><p id=c></p>
<script src="/app.js"></script><script>
const say = (id, text) => { document.querySelector(id).textContent = text; };
(async () => {
  await fetch('/app.js');
  say('#b', 'again ' + (await (await fetch('/list', { cache: 'no-store' })).text()).length);
  say('#c', 'asked ' + (await (await fetch('/list')).text()).length);
})();
</script>"#;

/// The script is fresh for an hour, the list is asked about every time, and the page too.
fn stock(r: &Req) -> String {
    let same = r.headers.contains_key("if-none-match");
    match r.path.as_str() {
        "/app.js" => file(
            "text/javascript",
            "Cache-Control: max-age=3600\r\n",
            &format!(
                "document.querySelector('#a').textContent = 'ran';//{}",
                "x".repeat(20_000)
            ),
        ),
        "/list" if same => "HTTP/1.1 304 Not Modified\r\nContent-Length: 0\r\n\r\n".to_owned(),
        "/list" => file("text/plain", "ETag: \"v1\"\r\n", &"y".repeat(10_000)),
        _ => page(INDEX),
    }
}

fn asked(log: &Log, path: &str) -> Vec<Option<String>> {
    log.lock()
        .unwrap()
        .iter()
        .filter(|r| r.path == path)
        .map(|r| r.headers.get("if-none-match").cloned())
        .collect()
}

fn run() -> (Session, Log, u16) {
    let (port, log) = app(stock);
    let mut s = session(&[port]);
    s.enable_scripts();
    s.set_network(Network::ThreeG).unwrap();
    s.open(&at(port, "/")).unwrap();
    (s, log, port)
}

#[test]
fn a_file_the_server_keeps_fresh_is_paid_for_once() {
    let (mut s, log, port) = run();
    let text = s.snapshot(20_000).unwrap();
    assert!(
        text.contains("ran") && text.contains("again 10000") && text.contains("asked 10000"),
        "{text}"
    );
    assert_eq!(
        asked(&log, "/app.js").len(),
        1,
        "tag and fetch share a copy"
    );
    let first = s.usage().data_kb;
    assert!((30..50).contains(&first), "{first}");

    s.open(&at(port, "/")).unwrap();
    let text = s.snapshot(20_000).unwrap();
    assert!(text.contains("asked 10000"), "{text}");
    assert_eq!(asked(&log, "/app.js").len(), 1, "still fresh");
    // `no-store` neither reads the copy nor leaves one; the plain fetch asks whether its own holds.
    let v1 = Some("\"v1\"".to_owned());
    assert_eq!(asked(&log, "/list"), [None, None, None, v1]);
    let second = s.usage().data_kb - first;
    assert!((10..15).contains(&second), "{second}");
}

/// `no-cache` asks again and updates the page's own copy; through a worker that passes the request
/// on, too.
#[test]
fn asking_again_is_what_the_next_read_sees() {
    let turn = std::sync::atomic::AtomicU32::new(0);
    let (port, _) = app(move |r: &Req| match r.path.as_str() {
        "/sw.js" => file(
            "text/javascript",
            "",
            "self.addEventListener('install', () => self.skipWaiting());\
             self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));\
             self.addEventListener('fetch', (e) => e.respondWith(fetch(e.request)));",
        ),
        "/n" => {
            let n = turn.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            file(
                "text/plain",
                "Cache-Control: max-age=3600\r\n",
                &format!("v{n}"),
            )
        }
        _ => page(
            r#"<p id=out></p><script>
const read = async (cache) => (await (await fetch('/n', cache ? { cache } : {})).text());
const go = async () => { const seen = [];
  for (const c of [undefined, 'no-cache', undefined, 'no-store', undefined]) seen.push(await read(c));
  document.querySelector('#out').textContent = 'saw ' + seen.join(' '); };
if (location.pathname === '/') go();
else { navigator.serviceWorker.addEventListener('controllerchange', go); navigator.serviceWorker.register('/sw.js'); }
</script>"#,
        ),
    });
    for path in ["/", "/worker"] {
        let mut s = session(&[port]);
        s.enable_scripts();
        s.open(&at(port, path)).unwrap();
        let text = s.snapshot(20_000).unwrap();
        let seen: Vec<&str> = text
            .split("saw ")
            .nth(1)
            .unwrap_or_else(|| panic!("{text}"))
            .split_whitespace()
            .take(5)
            .map(|w| w.trim_matches('"'))
            .collect();
        let n: Vec<u32> = seen.iter().map(|v| v[1..].parse().unwrap()).collect();
        // The second read asks, the third reads what it got, the fourth asks and keeps nothing.
        assert!(
            n[1] == n[0] + 1 && n[2] == n[1] && n[3] == n[2] + 1 && n[4] == n[2],
            "{path}: {seen:?}"
        );
    }
}
