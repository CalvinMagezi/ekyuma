//! A page on one site and the signed-in data of another: what it may send, and what it may read.

mod common;

use common::{Log, Req, app, session};
use ekyuma_act::Session;
use ekyuma_net::StaticResolver;

fn reply(status: &str, headers: &[(&str, String)], body: &str) -> String {
    let head: String = headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}\r\n"))
        .collect();
    format!(
        "HTTP/1.1 {status}\r\n{head}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn typed(content_type: &str, body: &str) -> String {
    reply("200 OK", &[("Content-Type", content_type.to_owned())], body)
}

/// The other site. It holds a signed-in record, and what it allows is named by the path.
fn bank(r: &Req) -> String {
    let path = r.path.split('?').next().unwrap_or_default();
    let origin = r.headers.get("origin").cloned().unwrap_or_default();
    let mut headers = vec![
        ("Content-Type", "text/plain".to_owned()),
        ("X-Account", "0042".to_owned()),
    ];
    let trusted = [
        ("Access-Control-Allow-Origin", origin.clone()),
        ("Access-Control-Allow-Credentials", "true".to_owned()),
    ];
    match path {
        "/login" => {
            headers.extend(trusted);
            headers.push(("Set-Cookie", "who=owner; Path=/; HttpOnly".to_owned()));
        }
        "/private" => {}
        "/open" => headers.push(("Access-Control-Allow-Origin", "*".to_owned())),
        "/trusted" => headers.extend(trusted),
        "/asked" => {
            headers.extend(trusted);
            headers.push(("Access-Control-Allow-Headers", "content-type".to_owned()));
            headers.push(("Access-Control-Allow-Methods", "PUT".to_owned()));
        }
        "/lib.js" => return typed("text/javascript", "window.lib = 'ran';"),
        "/mod.js" => return typed("text/javascript", "export const v = 'module';"),
        "/shared.js" => {
            return reply(
                "200 OK",
                &[
                    ("Content-Type", "text/javascript".to_owned()),
                    ("Access-Control-Allow-Origin", "*".to_owned()),
                ],
                "export const v = 'shared';",
            );
        }
        _ => return reply("404 Not Found", &[], ""),
    }
    let record = if r.headers.contains_key("cookie") {
        "the owner's balance"
    } else {
        "a stranger's view"
    };
    reply("200 OK", &headers, record)
}

/// Run `script` on a page of one site, with the other at `B`. It hands its lines to `say`.
fn run(
    script: &str,
    extra: &'static [(&'static str, &'static str, &'static str)],
) -> (String, Log) {
    let (other, seen) = app(bank);
    let b = format!("http://127.0.0.1:{other}");
    let html = format!(
        "<!doctype html><p>page</p><script>const B = '{b}';\n\
         const out = [];\n\
         const say = (name, p) => p.then((t) => out.push(name + ': ' + t), (e) => out.push(name + ': failed'));\n\
         const read = (url, init) => fetch(url, init).then((r) => r.text());\n\
         const done = () => fetch('/report', {{ method: 'POST', body: out.join('\\n') }});\n\
         {script}</script>"
    );
    let (port, log) = app(move |r: &Req| match r.path.as_str() {
        "/" => typed("text/html", &html.replace("__B__", &b)),
        "/report" => typed("text/plain", ""),
        "/mine" => reply(
            "200 OK",
            &[
                ("Content-Type", "text/plain".to_owned()),
                ("Set-Cookie", "session=abc; HttpOnly".to_owned()),
                ("X-Own", "yes".to_owned()),
            ],
            "mine",
        ),
        path => match extra.iter().find(|e| e.0 == path) {
            Some((_, content_type, body)) => typed(content_type, &body.replace("__B__", &b)),
            None => reply("404 Not Found", &[], ""),
        },
    });
    let mut s: Session<StaticResolver> = session(&[port, other]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    for _ in 0..50 {
        let report = log
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.path == "/report")
            .map(|r| r.body.clone());
        if let Some(report) = report {
            return (report, seen);
        }
        s.snapshot(2_000).unwrap();
    }
    panic!("the page never reported");
}

#[test]
fn another_sites_data_is_read_only_when_it_says_so() {
    let (report, seen) = run(
        r#"(async () => {
  await say('login', read(B + '/login', { credentials: 'include' }));
  await say('private', read(B + '/private'));
  await say('private with cookies', read(B + '/private', { credentials: 'include' }));
  await say('open', read(B + '/open?1'));
  await say('open with cookies', read(B + '/open?2', { credentials: 'include' }));
  await say('trusted', read(B + '/trusted?1'));
  await say('trusted with cookies', read(B + '/trusted?2', { credentials: 'include' }));
  await say('headers', fetch(B + '/open?3').then((r) => r.type + ' ' + r.headers.get('content-type') + ' ' + r.headers.get('x-account')));
  await say('no-cors', fetch(B + '/private?4', { mode: 'no-cors', credentials: 'include' }).then(async (r) => r.type + ' ' + r.status + ' [' + await r.text() + ']'));
  await say('same-origin mode', read(B + '/open?5', { mode: 'same-origin' }));
  await say('xhr', new Promise((ok, no) => {
    const x = new XMLHttpRequest(); x.open('GET', B + '/private?6'); x.withCredentials = true;
    x.onload = () => ok(x.responseText); x.onerror = () => no(); x.send();
  }));
  await say('own', fetch('/mine').then((r) => r.type + ' ' + r.headers.get('x-own') + ' ' + r.headers.get('set-cookie')));
  done();
})();"#,
        &[],
    );
    assert_eq!(
        report.lines().collect::<Vec<_>>(),
        [
            "login: a stranger's view",
            "private: failed",
            "private with cookies: failed",
            "open: a stranger's view",
            "open with cookies: failed",
            "trusted: a stranger's view",
            "trusted with cookies: the owner's balance",
            "headers: cors text/plain null",
            "no-cors: opaque 0 []",
            "same-origin mode: failed",
            "xhr: failed",
            "own: basic yes null",
        ]
    );
    let seen = seen.lock().unwrap();
    assert!(
        seen.iter().all(|r| r.path != "/open?5"),
        "a same-origin request went to another site"
    );
    let plain = seen.iter().find(|r| r.path == "/private").unwrap();
    assert!(!plain.headers.contains_key("cookie"));
    assert!(plain.headers.contains_key("origin"));
}

#[test]
fn a_request_a_form_could_not_send_asks_first() {
    let (report, seen) = run(
        r#"(async () => {
  const json = { method: 'POST', body: '{}', headers: { 'content-type': 'application/json' } };
  await say('refused', read(B + '/trusted', json));
  await say('allowed', read(B + '/asked?1', json));
  await say('put', read(B + '/asked?2', { method: 'PUT', body: 'x' }));
  await say('delete', read(B + '/asked?3', { method: 'DELETE' }));
  await say('forged', read(B + '/open', { headers: { Origin: 'http://example.com', Referer: 'http://example.com/', Cookie: 'who=owner' } }));
  done();
})();"#,
        &[],
    );
    assert_eq!(
        report.lines().collect::<Vec<_>>(),
        [
            "refused: failed",
            "allowed: a stranger's view",
            "put: a stranger's view",
            "delete: failed",
            "forged: a stranger's view",
        ]
    );
    let seen = seen.lock().unwrap();
    let sent: Vec<String> = seen
        .iter()
        .map(|r| format!("{} {}", r.method, r.path))
        .collect();
    assert_eq!(
        sent,
        [
            "OPTIONS /trusted",
            "OPTIONS /asked?1",
            "POST /asked?1",
            "OPTIONS /asked?2",
            "PUT /asked?2",
            "OPTIONS /asked?3",
            "GET /open",
        ]
    );
    assert!(seen.iter().all(|r| !r.headers.contains_key("cookie")));
    let forged = seen.last().unwrap();
    assert!(!forged.headers["origin"].contains("example.com"));
    assert!(!forged.headers["referer"].contains("example.com"));
}

#[test]
fn a_script_tag_runs_another_sites_code_and_a_module_needs_its_leave() {
    let (report, _) = run(
        r#"const s = document.createElement('script'); s.src = B + '/lib.js'; document.head.appendChild(s);
setTimeout(() => {
  out.push('script: ' + window.lib);
  out.push('module: ' + window.got);
  out.push('shared module: ' + window.shared);
  done();
}, 500);</script><script type=module src=/uses.js></script><script type=module src=/shares.js></script><script>"#,
        &[
            (
                "/uses.js",
                "text/javascript",
                "import { v } from '__B__/mod.js'; window.got = v;",
            ),
            (
                "/shares.js",
                "text/javascript",
                "import { v } from '__B__/shared.js'; window.shared = v;",
            ),
        ],
    );
    assert_eq!(
        report.lines().collect::<Vec<_>>(),
        ["script: ran", "module: undefined", "shared module: shared"]
    );
}

const WORKER: &str = r#"
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));
self.addEventListener('fetch', (e) => {
  if (e.request.url.includes('/peek')) {
    e.respondWith(fetch(e.request.url.replace(/.*\/peek/, '__B__/private')).then((r) => r.text()).then((t) => new Response(t), () => new Response('refused')));
  } else if (e.request.url.includes('__B__')) {
    e.respondWith(fetch(e.request));
  }
});
"#;

#[test]
fn a_service_worker_reads_no_more_than_its_page() {
    let (report, _) = run(
        r#"(async () => {
  await navigator.serviceWorker.register('/sw.js');
  await new Promise((ok) => navigator.serviceWorker.controller ? ok() : navigator.serviceWorker.addEventListener('controllerchange', ok));
  await say('through the worker', read('/peek'));
  const s = document.createElement('script'); s.src = B + '/lib.js'; document.head.appendChild(s);
  await new Promise((ok) => setTimeout(ok, 500));
  out.push('script: ' + window.lib);
  await say('fetched', read(B + '/private'));
  done();
})();"#,
        &[("/sw.js", "text/javascript", WORKER)],
    );
    assert_eq!(
        report.lines().collect::<Vec<_>>(),
        [
            "through the worker: refused",
            "script: ran",
            "fetched: failed"
        ]
    );
}
