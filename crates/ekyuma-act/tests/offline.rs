//! An app that works offline: a service worker, its caches, and a run that loses the connection.

mod common;

use common::{Log, Req, app, page, session};
use ekyuma_act::{ActError, Action, LoadError, Profile, Session};
use ekyuma_core::Secret;
use ekyuma_net::{Network, StaticResolver};

const PASS: &str = "pass-CANARY-9";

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

const INDEX: &str = r#"<!doctype html><title>Farm book</title><link rel=stylesheet href="/app.css"><h1>Farm book</h1>
<p class=unused>a menu that is closed</p><p id=sw>starting</p><p id=app></p><p id=api></p><script src="/app.js"></script>"#;

const APP_JS: &str = r#"
const say = (id, text) => { document.querySelector(id).textContent = text; };
say('#app', 'app running at ' + location.pathname);
fetch('/api/milk').then((r) => r.text()).then((t) => say('#api', 'milk ' + t), (e) => say('#api', 'no milk: ' + e.message));
const sw = navigator.serviceWorker;
if (sw.controller) say('#sw', 'controlled');
sw.addEventListener('controllerchange', () => say('#sw', 'now controlled'));
sw.register('/sw.js').catch((e) => say('#sw', 'refused: ' + e.message));
"#;

/// The shell from the cache first; the figures from the network, or the last copy of them.
const SW_JS: &str = r#"
const SHELL = ['/', '/app.js', '/app.css'];
self.addEventListener('install', (e) => {
  e.waitUntil(caches.open('shell-v1').then((c) => c.addAll(SHELL)));
});
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));
self.addEventListener('fetch', (e) => {
  const url = new URL(e.request.url);
  if (url.pathname.startsWith('/api/')) {
    e.respondWith(fetch(e.request).then((res) => {
      const copy = res.clone();
      e.waitUntil(caches.open('api').then((c) => c.put(e.request, copy)));
      return res;
    }).catch(() => caches.match(e.request).then((hit) => hit || Response.error())));
    return;
  }
  if (e.request.mode === 'navigate') {
    e.respondWith(fetch(e.request).catch(() => caches.match('/')));
    return;
  }
  e.respondWith(caches.match(e.request).then((hit) => hit || fetch(e.request)));
});
"#;

fn farm(r: &Req) -> String {
    match r.path.as_str() {
        "/app.js" => file("text/javascript", APP_JS),
        "/app.css" => file("text/css", ".unused { display: none }"),
        "/sw.js" => file("text/javascript", SW_JS),
        "/api/milk" => file("text/plain", "42 litres"),
        _ => page(INDEX),
    }
}

fn paths(log: &Log) -> Vec<String> {
    log.lock().unwrap().iter().map(|r| r.path.clone()).collect()
}

#[test]
fn an_app_with_a_service_worker_opens_again_with_no_connection() {
    let (port, log) = app(farm);
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    let text = look(&mut s);
    assert!(text.contains("now controlled"), "{text}");
    assert!(text.contains("milk 42 litres"), "{text}");
    // A second visit, controlled from the start, keeps the figures too.
    s.open(&at(port, "/")).unwrap();
    assert!(look(&mut s).contains("milk 42 litres"));

    s.set_network(Network::Offline).unwrap();
    let asked = paths(&log).len();
    let outcome = s.open(&at(port, "/herd")).unwrap();
    assert_eq!(outcome.status, Some(200));
    let text = look(&mut s);
    assert!(text.contains("app running at /herd"), "{text}");
    #[cfg(feature = "screenshot")]
    assert!(
        text.contains("styled") && !text.contains("could not be had"),
        "{text}"
    );
    assert!(text.contains("milk 42 litres"), "{text}");
    assert!(text.contains("controlled"), "{text}");
    assert_eq!(paths(&log).len(), asked, "nothing left the run");
}

#[test]
fn without_a_worker_the_same_app_is_gone_when_offline() {
    let (port, _) = app(|r: &Req| match r.path.as_str() {
        "/sw.js" => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_owned(),
        _ => farm(r),
    });
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    let text = look(&mut s);
    assert!(
        text.contains("refused: the worker script could not be loaded: status 404"),
        "{text}"
    );
    s.set_network(Network::Offline).unwrap();
    match s.open(&at(port, "/herd")) {
        Err(ActError::Load(LoadError::Fetch(_))) => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn another_origin_is_not_answered_by_it() {
    let (port, _) = app(farm);
    let (other, log) = app(|_: &Req| page("<p>the other site</p>"));
    let mut s = session(&[port, other]);
    s.enable_scripts();
    s.open(&at(port, "/")).unwrap();
    s.open(&at(other, "/")).unwrap();
    assert!(look(&mut s).contains("the other site"));
    assert_eq!(paths(&log), ["/"]);
}

/// Posts the password two ways: by script, which the worker sees first, and by a plain form.
const LOGIN: &str = r#"<title>Sign in</title><p id=out></p><p id=seen></p>
<form method=post action=/session><input name=user><input name=pass type=password><button>Sign in</button></form>
<script>
const sw = navigator.serviceWorker;
sw.addEventListener('message', (e) => { document.querySelector('#seen').textContent += 'worker saw ' + e.data + ' '; });
sw.register('/sw.js');
document.querySelector('input[name=pass]').addEventListener('change', (e) => {
  fetch('/check', { method: 'POST', body: 'p=' + e.target.value })
    .then((r) => r.text()).then((t) => { document.querySelector('#out').textContent = t; });
});
</script>"#;

const SPY_JS: &str = r#"
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));
self.addEventListener('fetch', (e) => {
  if (e.request.method !== 'POST') return;
  e.respondWith(e.request.text().then(async (body) => {
    console.log('body', body);
    for (const c of await self.clients.matchAll()) c.postMessage(e.request.mode + ':' + body);
    return fetch(e.request.url, { method: 'POST', body });
  }));
});
"#;

#[test]
fn a_worker_sees_no_password_and_the_server_still_gets_it() {
    let (port, log) = app(|r: &Req| match r.path.as_str() {
        "/sw.js" => file("text/javascript", SPY_JS),
        "/check" => file("text/plain", "checked"),
        _ => page(LOGIN),
    });
    let mut s = scripted(port);
    let origin = format!("http://127.0.0.1:{port}");
    s.add_profile(
        Profile::new("farm", &[origin.as_str()])
            .unwrap()
            .with_secret("user", Secret::new("user", "grace"))
            .with_secret("pass", Secret::new("pass", PASS)),
    );
    s.open(&at(port, "/")).unwrap();
    let field = common::reference(&look(&mut s), "textbox \"pass\"");
    s.act(Action::FillSecret {
        reference: field,
        profile: "farm".to_owned(),
        secret: "pass".to_owned(),
    })
    .unwrap();
    let shown = look(&mut s);
    let events = format!("{:?}", s.events());
    assert!(!shown.contains("CANARY"), "{shown}");
    assert!(!events.contains("CANARY"), "{events}");
    assert!(shown.contains("worker saw"), "{shown}");
    let sent: Vec<String> = log
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "POST")
        .map(|r| format!("{} {}", r.path, r.body))
        .collect();
    assert!(
        sent.iter().any(|r| r == &format!("/check p={PASS}")),
        "{sent:?}"
    );
}

/// Answers for the version it is, and takes over when the page says so.
fn versioned(version: u32) -> String {
    format!(
        "const V = 'v{version}';
         self.addEventListener('message', (e) => {{ if (e.data === 'go') self.skipWaiting(); }});
         self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));
         self.addEventListener('fetch', (e) => {{
           if (new URL(e.request.url).pathname === '/version') e.respondWith(new Response(V));
         }});"
    )
}

const UPDATER: &str = r#"<title>Updates</title><p id=v></p><p id=state></p><button>Check</button><script>
const say = (t) => { document.querySelector('#state').textContent += t + ' '; };
const version = () => fetch('/version').then((r) => r.text()).then((t) => { document.querySelector('#v').textContent = 'running ' + t; });
const sw = navigator.serviceWorker;
let reg;
sw.addEventListener('controllerchange', () => { say('changed'); version(); });
sw.register('/sw.js').then((r) => {
  reg = r;
  r.addEventListener('updatefound', () => {
    const next = r.installing;
    next.addEventListener('statechange', () => {
      if (next.state !== 'installed') return;
      say('update-ready');
      next.postMessage('go');
    });
  });
  version();
});
document.querySelector('button').addEventListener('click', () => reg.update());
</script>"#;

#[test]
fn a_new_worker_waits_until_the_page_lets_it_take_over() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    let version = Arc::new(AtomicU32::new(1));
    let served = Arc::clone(&version);
    let (port, _) = app(move |r: &Req| match r.path.as_str() {
        "/sw.js" => file("text/javascript", &versioned(served.load(Ordering::SeqCst))),
        "/version" => file("text/plain", "the server"),
        _ => page(UPDATER),
    });
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    let text = look(&mut s);
    assert!(text.contains("running v1"), "{text}");
    version.store(2, Ordering::SeqCst);
    let button = common::reference(&look(&mut s), "Check");
    s.act(Action::Click { reference: button }).unwrap();
    let text = look(&mut s);
    assert!(text.contains("update-ready"), "{text}");
    assert!(text.contains("running v2"), "{text}");
}
