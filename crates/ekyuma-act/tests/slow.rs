//! A slow link and what a page, or its service worker, does about one: give up in time, fall back
//! to a copy, or wait and get there.

mod common;

use common::{Req, app, page, session};
use ekyuma_act::Session;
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
