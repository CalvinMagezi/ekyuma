//! A slow link and what a page, or its service worker, does about one: give up in time, fall back
//! to a copy, or wait and get there.

mod common;

use common::{Req, app, page, session};
use ekyuma_act::{Action, Session};
use ekyuma_net::{Network, StaticResolver};

fn at(port: u16, path: &str) -> String {
    format!("http://127.0.0.1:{port}{path}")
}

fn look(s: &mut Session<StaticResolver>) -> String {
    s.snapshot(20_000).unwrap()
}

fn scripted(port: u16) -> Session<StaticResolver> {
    let mut s = session(&[port]);
    s.enable_scripts();
    s
}

fn file(content_type: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// About eight seconds on 2g.
const BIG: usize = 100_000;

const INDEX: &str = r#"<!doctype html><title>Prices</title><h1>Prices</h1><p id=sw></p><p id=price>loading</p><script>
const say = (id, text) => { document.querySelector(id).textContent = text; };
fetch('/api/price').then((r) => r.text()).then((t) => say('#price', 'price ' + t.split(' ')[0]), (e) => say('#price', 'no price: ' + e.name));
if (navigator.serviceWorker.controller) say('#sw', 'controlled');
navigator.serviceWorker.addEventListener('controllerchange', () => say('#sw', 'now controlled'));
navigator.serviceWorker.register('/sw.js');
</script>"#;

/// The network if it answers within three seconds, and the last copy if not. A later answer is
/// still kept, for next time.
const SW: &str = r#"
self.addEventListener('install', (e) => e.waitUntil(self.skipWaiting()));
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));
self.addEventListener('fetch', (e) => {
  if (!new URL(e.request.url).pathname.startsWith('/api/')) return;
  const fresh = fetch(e.request).then((res) => {
    const copy = res.clone();
    return caches.open('api').then((c) => c.put(e.request, copy)).then(() => res);
  });
  const slow = new Promise((resolve) => setTimeout(() => resolve(caches.match(e.request)), 3000));
  e.respondWith(Promise.race([fresh, slow]).then((res) => res || fresh));
});
"#;

/// A server whose price goes up with every time it is asked, padded to `size`.
fn shop(size: usize) -> (u16, common::Log) {
    let asked = std::sync::atomic::AtomicU32::new(0);
    app(move |r: &Req| match r.path.as_str() {
        "/sw.js" => file("text/javascript", SW),
        "/api/price" => {
            let n = 1 + asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            file("text/plain", &format!("{n} {}", "x".repeat(size)))
        }
        _ => page(INDEX),
    })
}

#[test]
fn a_worker_falls_back_to_its_copy_when_the_link_is_too_slow() {
    let (port, _) = shop(BIG);
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    // Controlled from here on, so the worker keeps a copy of the second price.
    s.open(&at(port, "/")).unwrap();
    let text = look(&mut s);
    assert!(text.contains("price 2"), "{text}");

    s.set_network(Network::TwoG).unwrap();
    s.open(&at(port, "/")).unwrap();
    let text = look(&mut s);
    assert!(
        text.contains("price 2"),
        "the copy, not the third one: {text}"
    );
    let log = format!("{:?}", s.events().events());
    assert!(!log.contains("the service worker failed"), "{log}");

    // The third price came in behind the answer, and is the copy now.
    s.set_network(Network::Offline).unwrap();
    s.set_network(Network::TwoG).unwrap();
    s.open(&at(port, "/")).unwrap();
    let text = look(&mut s);
    assert!(text.contains("price 3"), "{text}");
}

#[test]
fn a_worker_takes_the_network_when_it_is_quick_enough() {
    let (port, _) = shop(1_000);
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    s.open(&at(port, "/")).unwrap();
    s.set_network(Network::ThreeG).unwrap();
    s.open(&at(port, "/")).unwrap();
    let text = look(&mut s);
    assert!(text.contains("price 3"), "{text}");
}

/// A page that gives up after five seconds, as many apps do.
const IMPATIENT: &str = r#"<!doctype html><p id=a>loading</p><p id=b>loading</p><script>
const say = (id, text) => { document.querySelector(id).textContent = text; };
fetch('/api', { signal: AbortSignal.timeout(5000) }).then(() => say('#a', 'saved'), (e) => say('#a', 'gave up: ' + e.name));
fetch('/api').then(() => say('#b', 'waited it out'), (e) => say('#b', 'failed: ' + e.message));
</script>"#;

#[test]
fn a_page_that_gives_up_does_so_and_one_that_waits_gets_its_answer() {
    let (port, _) = app(|r: &Req| match r.path.as_str() {
        "/api" => file("text/plain", &"x".repeat(BIG)),
        _ => page(IMPATIENT),
    });
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    let text = look(&mut s);
    assert!(
        text.contains("saved") && text.contains("waited it out"),
        "{text}"
    );

    s.set_network(Network::TwoG).unwrap();
    s.open(&at(port, "/again")).unwrap();
    let text = look(&mut s);
    assert!(
        text.contains("gave up: TimeoutError") && text.contains("waited it out"),
        "{text}"
    );
    assert!(s.usage().network_ms > 8_000, "{:?}", s.usage());
}

/// Sends an order once, and says what it heard.
const ORDER: &str = r#"<!doctype html><p id=out>ready</p><button id=send>Send order</button><script>
document.querySelector('#send').addEventListener('click', async () => {
  try {
    await fetch('/orders', { method: 'POST', body: 'two bags' });
    document.querySelector('#out').textContent = 'saved';
  } catch (e) {
    document.querySelector('#out').textContent = 'failed, try again';
  }
});
</script>"#;

#[test]
fn a_lossy_link_gives_the_server_the_order_and_the_page_an_error() {
    let (port, log) = app(|r: &Req| match r.path.as_str() {
        "/orders" => file("text/plain", "ok"),
        "/moved" => {
            "HTTP/1.1 302 Found\r\nLocation: /missing\r\nContent-Length: 0\r\n\r\n".to_owned()
        }
        "/missing" => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_owned(),
        _ => page(ORDER),
    });
    let mut s = scripted(port);
    s.set_network(Network::Lossy).unwrap();
    s.open(&at(port, "/")).unwrap();
    let click = |s: &mut Session<StaticResolver>| {
        let text = look(s);
        let line = text.lines().find(|l| l.contains("Send order")).unwrap();
        let reference = line.rsplit('[').next().unwrap().split(']').next().unwrap();
        s.act(Action::Click {
            reference: reference.to_owned(),
        })
        .unwrap();
    };
    // The page is the first request, so the third order is the fourth and its answer is lost.
    for want in ["saved", "saved", "failed, try again"] {
        click(&mut s);
        let text = look(&mut s);
        assert!(text.contains(want), "{want}: {text}");
    }
    let orders = log
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.path == "/orders")
        .count();
    assert_eq!(orders, 3, "the server has the one the page thinks failed");

    s.open(&at(port, "/missing")).unwrap();
    let account = s.account();
    let why: Vec<(&str, &str)> = account
        .failed
        .iter()
        .map(|l| {
            let path = l.url.rsplit('/').next().unwrap();
            (path, l.why.as_deref().unwrap())
        })
        .collect();
    assert_eq!(why, [("orders", "answer_lost"), ("missing", "status 404")]);
    assert_eq!(account.requests, 5);
    assert_eq!(account.heaviest.len(), 3);

    // One more request, then a redirect whose second hop is the eighth answer: it is named.
    s.open(&at(port, "/")).unwrap();
    s.open(&at(port, "/moved")).unwrap_err();
    let lost = &s.account().failed;
    assert!(
        lost.iter()
            .any(|l| l.url.ends_with("/missing") && l.why.as_deref() == Some("answer_lost")),
        "{lost:?}"
    );
    assert!(account.heaviest[0].bytes > 100, "{account:?}");
}
