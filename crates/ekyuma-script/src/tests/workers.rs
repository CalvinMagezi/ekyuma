use url::Url;

use super::*;
use crate::{Answer, CacheHandle, Config, Service, Worker, WorkerId, WorkerRequest};

const APP: &str = "https://app.example.com/";

fn service(caches: &CacheHandle) -> Service {
    Service {
        caches: Some(caches.clone()),
        ..Service::default()
    }
}

/// Run `script` as an async function in a page that has `caches`, and return what it logged.
fn page_with(service: Service, net: &mut Canned, script: &str) -> Vec<String> {
    let html = format!(
        "<p id=out></p><script>
         const out = document.getElementById('out');
         const log = (...a) => out.textContent += a.join(' ') + '\\n';
         (async () => {{ {script}
         log('end'); }})().catch((e) => log('failed:', e.name, e.message));
         </script>"
    );
    let mut rt = ScriptRuntime::new(
        parse_html(&html).unwrap(),
        Url::parse(APP).unwrap(),
        Config {
            service,
            ..Config::default()
        },
    )
    .unwrap();
    let mut report = rt.run_page_scripts(net);
    report.merge(rt.settle(1_000, net));
    let mut lines: Vec<String> = text_of(&rt, "out").lines().map(str::to_owned).collect();
    lines.extend(report.errors.iter().map(|e| format!("error: {e}")));
    lines
}

fn files() -> Canned {
    Canned::with(&[
        ("https://app.example.com/a.js", 200, "A"),
        ("https://app.example.com/b.css", 200, "B"),
        ("https://app.example.com/live", 200, "from the network"),
        ("https://app.example.com/gone", 404, "no"),
    ])
}

#[test]
fn a_page_keeps_responses_and_reads_them_back() {
    let caches = CacheHandle::default();
    let lines = page_with(
        service(&caches),
        &mut files(),
        "const c = await caches.open('v1');
         await c.addAll(['/a.js', '/b.css']);
         await c.put('/made?q=1', new Response('made', { status: 201, headers: { 'x-kind': 'mine' } }));
         const hit = await caches.match('/made?q=1');
         log(hit.status, hit.headers.get('x-kind'), await hit.text(), hit.url === '');
         log(String(await c.match('/made')), (await c.match('/made', { ignoreSearch: true })).status);
         log((await c.keys()).map((r) => r.url.slice(24)).join());
         log((await caches.keys()).join(), await caches.has('v2'));
         try { await c.add('/gone'); } catch (e) { log(e.name); }
         log(await c.delete('/a.js'), await c.delete('/a.js'), String(await c.match('/a.js')));",
    );
    assert_eq!(
        lines,
        [
            "201 mine made true",
            "undefined 201",
            "a.js,b.css,made?q=1",
            "v1 false",
            "TypeError",
            "true false undefined",
            "end",
        ]
    );
    // Another page of the origin finds them, and the handle's `Debug` shows no content.
    let lines = page_with(
        service(&caches),
        &mut files(),
        "log(await (await (await caches.open('v1')).match('/b.css')).text());
         log(await caches.delete('v1'), await caches.delete('v1'));",
    );
    assert_eq!(lines, ["B", "true false", "end"]);
    let debug = format!("{caches:?}");
    assert!(!debug.contains("made"), "{debug}");
}

#[test]
fn a_page_that_is_not_secure_has_no_caches_or_workers() {
    let lines = page_with(
        Service::default(),
        &mut files(),
        "log(typeof caches, typeof navigator.serviceWorker);",
    );
    assert_eq!(lines, ["undefined undefined", "end"]);
}

#[test]
fn registering_without_a_host_for_workers_is_refused() {
    let caches = CacheHandle::default();
    let lines = page_with(
        service(&caches),
        &mut files(),
        "log(typeof __hostBridge, typeof __idbBridge, typeof __clone);
         await navigator.serviceWorker.register('/sw.js');",
    );
    assert_eq!(
        lines,
        [
            "undefined undefined undefined",
            "failed: TypeError Service workers are not available here",
        ]
    );
}

const SHELL: &str = "
    self.addEventListener('install', (e) => {
        e.waitUntil(caches.open('shell').then((c) => c.addAll(['/a.js', '/b.css'])));
        self.skipWaiting();
    });
    self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));
    self.addEventListener('fetch', (e) => {
        const url = new URL(e.request.url);
        if (url.pathname === '/left') return;
        if (url.pathname === '/broken') return e.respondWith(Promise.reject(new Error('broke')));
        e.respondWith(
            fetch(e.request).catch(() =>
                caches.match(e.request, { ignoreSearch: true }).then((hit) => hit || Response.json({ offline: e.request.mode })),
            ),
        );
    });
    self.addEventListener('message', (e) => {
        e.source.postMessage({ got: e.data, secure: typeof caches, doc: typeof document, db: typeof indexedDB });
    });
";

fn start(caches: &CacheHandle, source: &str, net: &mut Canned) -> Worker {
    let config = Config {
        service: Service {
            worker: Some(WorkerId {
                script: format!("{APP}sw.js"),
                scope: APP.to_owned(),
            }),
            ..service(caches)
        },
        ..Config::default()
    };
    let script = Url::parse(&format!("{APP}sw.js")).unwrap();
    let (worker, report) = Worker::start(script, source, config, net).unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    worker
}

fn get(path: &str, mode: &'static str) -> WorkerRequest {
    WorkerRequest {
        url: format!("{APP}{path}"),
        method: "GET".to_owned(),
        headers: vec![("accept".to_owned(), "*/*".to_owned())],
        body: None,
        mode,
        destination: "",
        credentials: "same-origin",
        redirect: "follow",
        cache: "default",
    }
}

fn body(answer: Answer) -> String {
    match answer {
        Answer::Response { status, body, .. } => format!("{status} {body}"),
        other => format!("{other:?}"),
    }
}

#[test]
fn a_worker_installs_and_answers_from_its_cache_when_the_network_is_gone() {
    let caches = CacheHandle::default();
    let mut net = files();
    let mut worker = start(&caches, SHELL, &mut net);
    assert_eq!(worker.install(&mut net).0, Ok(()));
    assert!(worker.wants_to_skip_waiting());
    assert_eq!(worker.activate(&mut net).0, Ok(()));
    assert!(worker.take_claim());

    let ask = |w: &mut Worker, path: &str, mode, net: &mut Canned| {
        body(w.fetch(&get(path, mode), Some(APP), true, net).0)
    };
    assert_eq!(
        ask(&mut worker, "live", "cors", &mut net),
        "200 from the network"
    );
    assert_eq!(ask(&mut worker, "left", "cors", &mut net), "Network");
    assert!(ask(&mut worker, "broken", "cors", &mut net).contains("broke"));
    let mut gone = no_net();
    assert_eq!(ask(&mut worker, "a.js?v=2", "cors", &mut gone), "200 A");
    assert_eq!(
        ask(&mut worker, "page", "navigate", &mut gone),
        "200 {\"offline\":\"navigate\"}"
    );
}

#[test]
fn a_worker_answers_a_message_and_has_no_page() {
    let caches = CacheHandle::default();
    let mut net = files();
    let mut worker = start(&caches, SHELL, &mut net);
    worker.message("[[\"v\",7],7]", 0, Some(APP), true, &mut net);
    let posts = worker.take_posts();
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert!(posts[0].1.contains("undefined"), "{posts:?}");
}

#[test]
fn a_worker_that_never_finishes_fails_in_bounded_time() {
    let caches = CacheHandle::default();
    let mut net = files();
    let mut worker = start(
        &caches,
        "setInterval(() => {}, 1000);
         self.addEventListener('install', (e) => e.waitUntil(new Promise(() => {})));
         self.addEventListener('fetch', (e) => e.respondWith(new Promise(() => {})));",
        &mut net,
    );
    assert_eq!(
        worker.install(&mut net).0,
        Err("install never finished".to_owned())
    );
    let (answer, _, _) = worker.fetch(&get("live", "cors"), None, true, &mut net);
    assert_eq!(
        answer,
        Answer::Failed("the worker never answered".to_owned())
    );
}

#[test]
fn a_worker_leaves_the_pages_runtime_as_it_was() {
    let caches = CacheHandle::default();
    let mut net = files();
    let mut page = ScriptRuntime::new(
        parse_html("<p id=out>before</p>").unwrap(),
        Url::parse(APP).unwrap(),
        Config::default(),
    )
    .unwrap();
    let mut worker = start(&caches, SHELL, &mut net);
    worker.fetch(&get("live", "cors"), None, true, &mut net);
    page.eval("document.getElementById('out').textContent = 'after';");
    assert_eq!(text_of(&page, "out"), "after");
    drop(worker);
    page.eval("document.getElementById('out').textContent += ' the worker';");
    assert_eq!(text_of(&page, "out"), "after the worker");
}

#[test]
fn a_timer_at_the_far_end_of_the_clock_does_not_overflow_a_worker() {
    let caches = CacheHandle::default();
    let mut net = files();
    let mut worker = start(
        &caches,
        "self.addEventListener('message', () => setTimeout(() => setTimeout(() => {}, 4294967295), 500));",
        &mut net,
    );
    let report = worker.message("[[\"v\",1],1]", 0, Some(APP), true, &mut net);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
}
