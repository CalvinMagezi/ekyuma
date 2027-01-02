use ekyuma_dom::{ElementBox, NodeId, parse_html};
use url::Url;

use crate::{Config, FetchRequest, FetchResponse, Layout, Net, Report, ScriptError, ScriptRuntime};

fn start(html: &str) -> ScriptRuntime {
    ScriptRuntime::new(
        parse_html(html).unwrap(),
        Url::parse("https://app.example.com/a/b?q=1#h").unwrap(),
        Config::default(),
    )
    .unwrap()
}

/// A network with canned answers that remembers what it was asked.
#[derive(Default)]
struct Canned {
    routes: Vec<(String, u16, String)>,
    seen: Vec<FetchRequest>,
}

impl Canned {
    fn with(routes: &[(&str, u16, &str)]) -> Self {
        Self {
            routes: routes
                .iter()
                .map(|(u, s, b)| ((*u).to_owned(), *s, (*b).to_owned()))
                .collect(),
            seen: Vec::new(),
        }
    }
}

impl Net for Canned {
    fn fetch(&mut self, req: FetchRequest) -> Result<FetchResponse, String> {
        self.seen.push(req.clone());
        match self.routes.iter().find(|(u, _, _)| *u == req.url) {
            Some((_, status, body)) => Ok(FetchResponse {
                status: *status,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: body.clone(),
                url: req.url,
                redirected: false,
                kind: "basic",
            }),
            None => Err("refused by the policy door".into()),
        }
    }
}

fn no_net() -> Canned {
    Canned::default()
}

fn run(html: &str) -> (ScriptRuntime, Report) {
    let mut rt = start(html);
    let r = rt.run_page_scripts(&mut no_net());
    (rt, r)
}

fn by_id(rt: &ScriptRuntime, id: &str) -> NodeId {
    rt.with_document(|d| d.element_by_id(id).unwrap())
}

fn text_of(rt: &ScriptRuntime, id: &str) -> String {
    rt.with_document(|d| d.text_content(d.element_by_id(id).unwrap()))
}

#[test]
fn an_inline_script_changes_the_page() {
    let (rt, r) = run(
        "<body><p id=x>old</p><script>document.getElementById('x').textContent = 'new ' + (1 + 2);</script></body>",
    );
    assert_eq!(r.scripts_run, 1);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "x"), "new 3");
}

#[test]
fn scripts_build_elements_and_use_inner_html() {
    let (rt, r) = run(
        "<body><ul id=l></ul><script>
        const ul = document.getElementById('l');
        for (let i = 0; i < 3; i++) { const li = document.createElement('li'); li.textContent = 'n' + i; li.className = 'it'; ul.appendChild(li); }
        const d = document.createElement('div'); d.innerHTML = '<b>bold</b> text'; d.id = 'made'; document.body.appendChild(d);
        </script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(
        rt.with_document(|d| d.inner_html(d.element_by_id("l").unwrap())),
        "<li class=\"it\">n0</li><li class=\"it\">n1</li><li class=\"it\">n2</li>"
    );
    assert_eq!(text_of(&rt, "made"), "bold text");
}

#[test]
fn a_click_listener_runs_and_can_cancel() {
    let (mut rt, r) = run("<body><a id=a href='/go'>go</a><div id=out></div><script>
        document.getElementById('a').addEventListener('click', (e) => {
          document.getElementById('out').textContent = 'clicked ' + e.type + ' ' + e.isTrusted;
          e.preventDefault();
        });
        </script></body>");
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    let (prevented, r) = rt.click(by_id(&rt, "a"), &mut no_net());
    assert!(prevented);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "out"), "clicked click true");
}

#[test]
fn an_uncancelled_click_is_not_prevented() {
    let (mut rt, _) = run("<body><button id=b>x</button></body>");
    let (prevented, _) = rt.click(by_id(&rt, "b"), &mut no_net());
    assert!(!prevented);
}

#[test]
fn events_bubble_in_order_and_can_be_stopped() {
    let (mut rt, r) = run(
        "<body><div id=outer><button id=inner>x</button></div><pre id=log></pre><script>
        const log = [];
        const w = (id, name, stop) => document.getElementById(id).addEventListener('click', (e) => { log.push(name); if (stop) e.stopPropagation(); document.getElementById('log').textContent = log.join(','); });
        w('inner', 'inner'); w('outer', 'outer');
        document.body.addEventListener('click', () => { log.push('body'); document.getElementById('log').textContent = log.join(','); });
        document.getElementById('outer').addEventListener('click', () => { log.push('capture'); }, true);
        </script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    rt.click(by_id(&rt, "inner"), &mut no_net());
    assert_eq!(text_of(&rt, "log"), "capture,inner,outer,body");
}

#[test]
fn inline_onclick_attributes_work() {
    let (mut rt, _) = run(
        "<body><button id=b onclick=\"document.getElementById('o').textContent='ran'\">x</button><i id=o></i></body>",
    );
    rt.click(by_id(&rt, "b"), &mut no_net());
    assert_eq!(text_of(&rt, "o"), "ran");
}

#[test]
fn timers_run_in_order_on_a_virtual_clock() {
    let (mut rt, r) = run(
        "<body><pre id=o></pre><script>
        const out = []; const show = () => { document.getElementById('o').textContent = out.join(' '); };
        setTimeout(() => { out.push('b'); show(); }, 200);
        setTimeout(() => { out.push('a'); show(); }, 100);
        const iv = setInterval(() => { out.push('i'); show(); if (out.length > 4) clearInterval(iv); }, 150);
        const cancelled = setTimeout(() => { out.push('never'); }, 10); clearTimeout(cancelled);
        </script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "");
    let started = std::time::Instant::now();
    let r = rt.advance(1000, &mut no_net());
    assert!(
        started.elapsed().as_millis() < 500,
        "nothing waits for real time"
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "a i b i i");
    assert!(!rt.timers_pending());
}

#[test]
fn settle_runs_a_chain_of_timeouts() {
    let (mut rt, _) = run(
        "<body><p id=o>0</p><script>
        let n = 0; const step = () => { n++; document.getElementById('o').textContent = String(n); if (n < 5) setTimeout(step, 300); };
        setTimeout(step, 100);
        </script></body>",
    );
    let r = rt.settle(5000, &mut no_net());
    assert_eq!(text_of(&rt, "o"), "5");
    assert_eq!(r.timers_fired, 5);
}

#[test]
fn a_failing_script_is_reported_and_the_next_one_runs() {
    let (rt, r) = run(
        "<body><p id=x></p><script>throw new Error('boom');</script><script>document.getElementById('x').textContent='after'</script><script>this is not javascript</script></body>",
    );
    assert_eq!(r.scripts_run, 3);
    assert_eq!(r.errors.len(), 2, "{:?}", r.errors);
    assert!(r.errors[0].contains("boom"));
    assert_eq!(text_of(&rt, "x"), "after");
}

#[test]
fn temporal_is_left_out() {
    // It and its time zone data cost a megabyte of program. A page that wants it brings its own.
    let (rt, _) = run(
        "<p id=o></p><script>document.getElementById('o').textContent = typeof Temporal + ' ' + typeof Date.prototype.toTemporalInstant + ' ' + typeof Math.sumPrecise;</script>",
    );
    assert_eq!(text_of(&rt, "o"), "undefined undefined function");
}

#[test]
fn an_endless_loop_is_stopped() {
    let (_rt, r) = run("<body><script>while (true) {}</script></body>");
    assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
}

#[test]
fn runaway_recursion_is_stopped() {
    let (_rt, r) = run("<body><script>function f() { return f() + 1; } f();</script></body>");
    assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
}

#[test]
fn external_scripts_come_through_the_net_hook() {
    let mut rt = start(
        "<body><p id=x></p><script src='/app.js'></script><script src='https://cdn.example.net/x.js'></script><script src='/missing.js'></script></body>",
    );
    let mut net = Canned::with(&[
        (
            "https://app.example.com/app.js",
            200,
            "document.getElementById('x').textContent = 'from file'",
        ),
        ("https://app.example.com/missing.js", 404, "nope"),
    ]);
    let r = rt.run_page_scripts(&mut net);
    let asked: Vec<&str> = net.seen.iter().map(|q| q.url.as_str()).collect();
    assert_eq!(
        asked,
        [
            "https://app.example.com/app.js",
            "https://cdn.example.net/x.js",
            "https://app.example.com/missing.js"
        ]
    );
    assert_eq!(r.scripts_run, 1);
    assert_eq!(r.errors.len(), 2, "{:?}", r.errors);
    assert!(r.errors[0].contains("could not be loaded"));
    assert!(r.errors[1].contains("status 404"));
    assert_eq!(text_of(&rt, "x"), "from file");
}

#[test]
fn scripts_added_by_scripts_run_but_innerhtml_ones_do_not() {
    let (rt, r) = run(
        "<body><p id=x></p><div id=h></div><script>
        const s = document.createElement('script'); s.textContent = \"document.getElementById('x').textContent = 'dynamic'\"; document.body.appendChild(s);
        document.getElementById('h').innerHTML = \"<script>document.getElementById('x').textContent = 'WRONG'<\\/script>\";
        </script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "x"), "dynamic");
    assert_eq!(r.scripts_run, 2);
}

#[test]
fn json_scripts_are_data_not_code() {
    let (_rt, r) = run(
        "<body><script type=application/json>{}</script><script type=importmap>{}</script></body>",
    );
    assert_eq!(r.scripts_run, 0);
    assert!(r.errors.is_empty());
}

#[test]
fn module_scripts_import_each_other_through_the_net() {
    let mut rt = start(
        "<body><p id=o></p><script type=module src='/main.js'></script><script type=module>import { twice } from '/lib/util.js'; document.getElementById('o').dataset.inline = String(twice(4));</script></body>",
    );
    let mut net = Canned::with(&[
        (
            "https://app.example.com/main.js",
            200,
            "import { name } from './lib/name.js'; import def, * as ns from './lib/util.js'; export const x = 1;\nconst lazy = await import('./lib/lazy.js');\ndocument.getElementById('o').textContent = name + ' ' + def() + ' ' + ns.twice(2) + ' ' + lazy.late + ' ' + import.meta.url;",
        ),
        (
            "https://app.example.com/lib/name.js",
            200,
            "export const name = 'mod';",
        ),
        (
            "https://app.example.com/lib/util.js",
            200,
            "import { name } from './name.js'; export const twice = (n) => n * 2; export default () => 'def-' + name;",
        ),
        (
            "https://app.example.com/lib/lazy.js",
            200,
            "export const late = 'lazy-ok';",
        ),
    ]);
    let r = rt.run_page_scripts(&mut net);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(r.scripts_run, 2);
    assert_eq!(
        text_of(&rt, "o"),
        "mod def-mod 4 lazy-ok https://app.example.com/main.js"
    );
    rt.with_document(|d| {
        let n = d.element_by_id("o").unwrap();
        assert_eq!(d.attr(n, "data-inline"), Some("8"));
    });
    // Each module was fetched once.
    let mut asked: Vec<&str> = net.seen.iter().map(|q| q.url.as_str()).collect();
    asked.sort();
    asked.dedup();
    assert_eq!(asked.len(), net.seen.len());
}

#[test]
fn a_module_that_cannot_load_or_throws_is_reported() {
    let mut rt = start(
        "<body><script type=module src='/bad.js'></script><script type=module>throw new Error('module boom');</script><script type=module>import 'react';</script></body>",
    );
    let mut net = Canned::with(&[("https://app.example.com/bad.js", 200, "import './gone.js';")]);
    let r = rt.run_page_scripts(&mut net);
    assert_eq!(r.errors.len(), 3, "{:?}", r.errors);
    assert!(r.errors.iter().any(|e| e.contains("module boom")));
}

#[test]
fn classic_scripts_run_before_modules_and_modules_before_load() {
    let (rt, r) = run(
        "<body><pre id=o></pre><script type=module>window.order.push('module');</script><script>window.order = ['classic']; window.addEventListener('load', () => { document.getElementById('o').textContent = window.order.join(','); });</script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "classic,module");
}

#[test]
fn lifecycle_events_and_ready_state() {
    let (rt, r) = run(
        "<body><pre id=o></pre><script>
        const log = [document.readyState];
        document.addEventListener('DOMContentLoaded', () => log.push('dcl:' + document.readyState));
        window.addEventListener('load', () => { log.push('load:' + document.readyState); document.getElementById('o').textContent = log.join(' '); });
        </script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "loading dcl:interactive load:complete");
}

#[test]
fn location_reads_from_the_page_address() {
    let (rt, _) = run(
        "<body><pre id=o></pre><script>
        const l = location; document.getElementById('o').textContent = [l.origin, l.pathname, l.search, l.hash, l.hostname, l.protocol].join('|');
        </script></body>",
    );
    assert_eq!(
        text_of(&rt, "o"),
        "https://app.example.com|/a/b|?q=1|#h|app.example.com|https:"
    );
}

#[test]
fn setting_location_asks_for_a_navigation_and_does_nothing_else() {
    let (_rt, r) = run("<body><script>location.href = '/next';</script></body>");
    assert_eq!(
        r.navigation.as_deref(),
        Some("https://app.example.com/next")
    );
}

#[test]
fn fetch_goes_to_the_host_and_the_answer_reaches_the_page() {
    let mut rt = start(
        "<body><pre id=o></pre><script>
        fetch('/api/items?x=1', { method: 'POST', headers: { 'X-Test': 'yes' }, body: JSON.stringify({ a: 1 }) })
          .then((r) => r.json().then((j) => { document.getElementById('o').textContent = r.status + ' ' + r.ok + ' ' + j.name + ' ' + r.headers.get('content-type'); }));
        </script></body>",
    );
    let mut net = Canned::with(&[(
        "https://app.example.com/api/items?x=1",
        201,
        "{\"name\":\"widget\"}",
    )]);
    let r = rt.run_page_scripts(&mut net);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "201 true widget application/json");
    let q = &net.seen[0];
    assert_eq!(q.method, "POST");
    assert_eq!(q.body.as_deref(), Some("{\"a\":1}"));
    assert!(
        q.headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("x-test") && v == "yes")
    );
    assert!(
        q.headers
            .iter()
            .any(|(k, v)| k == "content-type" && v.starts_with("text/plain"))
    );
}

#[test]
fn a_refused_fetch_rejects_with_a_type_error() {
    let mut rt = start(
        "<body><pre id=o></pre><script>
        fetch('https://evil.example.net/steal').catch((e) => { document.getElementById('o').textContent = e.name + ': ' + e.message; });
        </script></body>",
    );
    let r = rt.run_page_scripts(&mut no_net());
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "TypeError: refused by the policy door");
}

#[test]
fn async_await_and_chained_fetches_settle() {
    let mut rt = start(
        "<body><pre id=o></pre><script>
        (async () => {
          const a = await (await fetch('/a')).json();
          const b = await (await fetch('/b?from=' + a.next)).text();
          document.getElementById('o').textContent = 'a->' + a.next + ' b=' + b;
        })();
        </script></body>",
    );
    let mut net = Canned::with(&[
        ("https://app.example.com/a", 200, "{\"next\":\"two\"}"),
        ("https://app.example.com/b?from=two", 200, "done"),
    ]);
    let r = rt.run_page_scripts(&mut net);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "a->two b=done");
}

#[test]
fn xhr_works_asynchronously_and_refuses_synchronous() {
    let mut rt = start(
        "<body><pre id=o></pre><script>
        const x = new XMLHttpRequest();
        x.open('GET', '/data');
        x.onload = () => { document.getElementById('o').textContent = x.status + ':' + x.responseText + ':' + x.getResponseHeader('Content-Type'); };
        x.send();
        try { new XMLHttpRequest().open('GET', '/x', false); } catch (e) { console.log('sync refused'); }
        </script></body>",
    );
    let mut net = Canned::with(&[("https://app.example.com/data", 200, "hello")]);
    let r = rt.run_page_scripts(&mut net);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "200:hello:application/json");
    assert_eq!(r.console[0].1, "sync refused");
}

#[test]
fn url_and_search_params_work() {
    let (rt, r) = run(
        "<body><pre id=o></pre><script>
        const u = new URL('../x/y?a=1&b=two+words#frag', 'https://example.org/p/q/r');
        const p = new URLSearchParams({ k: 'v w', z: '1' });
        p.append('k', 'again');
        let bad = 'ok'; try { new URL('not a url'); } catch (e) { bad = e.name; }
        document.getElementById('o').textContent = [u.href, u.searchParams.get('b'), u.hash, p.toString(), p.getAll('k').length, bad].join(' | ');
        </script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(
        text_of(&rt, "o"),
        "https://example.org/p/x/y?a=1&b=two+words#frag | two words | #frag | k=v+w&z=1&k=again | 2 | TypeError"
    );
}

#[test]
fn page_scripts_see_a_placeholder_never_the_secret() {
    let mut rt = start(
        "<body><form><input id=u><input id=p type=password></form><button id=b>go</button><pre id=o></pre><script>
        document.getElementById('b').addEventListener('click', () => {
          document.getElementById('o').textContent = document.getElementById('u').value + '/' + document.getElementById('p').value + '/' + JSON.stringify(document.documentElement.outerHTML.includes('CAN' + 'ARY'));
        });
        </script></body>",
    );
    let (u, p, b) = (by_id(&rt, "u"), by_id(&rt, "p"), by_id(&rt, "b"));
    rt.set_values(
        [
            (u, "typed-user".to_owned()),
            (p, "SECRET-CANARY".to_owned()),
        ],
        [],
    );
    rt.set_secret_fields([(p, "<<token-p>>".to_owned())]);
    let r = rt.run_page_scripts(&mut no_net());
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    rt.click(b, &mut no_net());
    assert_eq!(text_of(&rt, "o"), "typed-user/<<token-p>>/false");
}

#[test]
fn value_and_checked_set_by_a_script_are_kept_for_the_session() {
    let mut rt = start(
        "<body><input id=i><input id=c type=checkbox><button id=b>go</button><script>document.getElementById('b').addEventListener('click', () => { document.getElementById('i').value = 'set by page'; document.getElementById('c').checked = true; });</script></body>",
    );
    rt.run_page_scripts(&mut no_net());
    let (i, c, b) = (by_id(&rt, "i"), by_id(&rt, "c"), by_id(&rt, "b"));
    rt.click(b, &mut no_net());
    let f = rt.values();
    assert_eq!(f.text, [(i, "set by page".to_owned())]);
    assert_eq!(f.checked, [(c, true)]);
}

#[test]
fn time_and_randomness_come_from_the_run() {
    let code = "<body><pre id=o></pre><script>document.getElementById('o').textContent = [Date.now(), new Date().getFullYear(), Math.random().toFixed(6), performance.now()].join(' ');</script></body>";
    let (a, _) = run(code);
    let (b_text, _) = {
        drop(a);
        let (b, r) = run(code);
        (text_of(&b, "o"), r)
    };
    let (a, _) = run(code);
    assert_eq!(text_of(&a, "o"), b_text);
    assert!(b_text.starts_with("1767225600000 2026 "), "{b_text}");
}

#[test]
fn style_classlist_and_dataset_work() {
    let (rt, r) = run(
        "<body><div id=d class='a b' data-user-id='7'></div><script>
        const d = document.getElementById('d');
        d.classList.add('c'); d.classList.remove('a'); d.classList.toggle('b'); d.classList.toggle('z', true);
        d.style.display = 'none'; d.style.backgroundColor = 'red';
        d.dataset.fooBar = 'x';
        d.setAttribute('title', d.dataset.userId + (d.classList.contains('c') ? 'y' : 'n'));
        </script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    rt.with_document(|d| {
        let n = d.element_by_id("d").unwrap();
        assert_eq!(d.attr(n, "class"), Some("c z"));
        assert_eq!(
            d.attr(n, "style"),
            Some("display: none; background-color: red;")
        );
        assert_eq!(d.attr(n, "data-foo-bar"), Some("x"));
        assert_eq!(d.attr(n, "title"), Some("7y"));
    });
}

#[test]
fn query_selector_works_and_bad_selectors_throw() {
    let (rt, r) = run(
        "<body><div id=a><p class=k>1</p><p class=k>2</p></div><pre id=o></pre><script>
        const a = document.getElementById('a');
        let msg = a.querySelectorAll('.k').length + ' ' + a.querySelector('p').textContent;
        try { a.querySelector('p:nope'); } catch (e) { msg += ' threw'; }
        document.getElementById('o').textContent = msg;
        </script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "2 1 threw");
}

#[test]
fn console_is_counted_and_clipped() {
    let long = "x".repeat(1000);
    let (_rt, r) = run(&format!(
        "<body><script>console.log('hello', {{a: 1}}); console.error('{long}'); console.log('{long}'); for (let i = 0; i < 400; i++) console.warn(i); console.error('late');</script></body>"
    ));
    // Errors are still heard once the rest has filled the report.
    assert_eq!(r.console.len(), 201);
    assert_eq!(r.console[200], ("error".to_owned(), "late".to_owned()));
    assert_eq!(
        r.console[0],
        ("log".to_owned(), "hello {\"a\":1}".to_owned())
    );
    assert_eq!(r.console[1].1.len(), 800);
    assert_eq!(r.console[2].1.len(), 200);
}

#[test]
fn an_error_nothing_caught_says_its_kind_and_where() {
    let (_rt, r) = run("<body><button id=b></button><script>
         function load() { null.x }
         document.getElementById('b').addEventListener('click', load);
         setTimeout(function later() { load() }, 0);
         document.getElementById('b').click();
         </script></body>");
    assert!(!r.errors.is_empty());
    for e in &r.errors {
        assert!(e.starts_with("TypeError: "), "{e}");
        assert!(e.contains("at load ("), "{e}");
    }
}

#[test]
fn hierarchy_errors_surface_as_exceptions() {
    let (_rt, r) = run(
        "<body><div id=a><div id=b></div></div><script>
        try { document.getElementById('b').appendChild(document.getElementById('a')); } catch (e) { console.log('caught ' + e.message); }
        </script></body>",
    );
    assert_eq!(r.console.len(), 1);
    assert!(r.console[0].1.starts_with("caught HierarchyRequestError"));
}

#[test]
fn a_second_runtime_on_one_thread_is_refused_until_the_first_is_gone() {
    let rt = start("<body></body>");
    let second = ScriptRuntime::new(
        parse_html("<body></body>").unwrap(),
        Url::parse("https://example.com/").unwrap(),
        Config::default(),
    );
    assert_eq!(second.err(), Some(ScriptError::Busy));
    let doc = rt.into_document();
    assert!(doc.len() > 1);
    let _again = start("<body></body>");
}

#[test]
fn element_click_from_a_script_queues_the_default_action() {
    let (_rt, r) = run(
        "<body><a id=a href='/x'>x</a><script>document.getElementById('a').click();</script></body>",
    );
    assert_eq!(r.clicks.len(), 1);
}

#[test]
fn platform_classes_exist_and_elements_are_instances_of_their_tag_class() {
    let (_rt, r) = run(
        "<body><input id=i><button id=b></button><form id=f></form><a id=a href='/x'></a><script>
        const d = (id) => document.getElementById(id);
        console.log([
          d('i') instanceof HTMLInputElement, d('b') instanceof HTMLButtonElement,
          d('f') instanceof HTMLFormElement, d('a') instanceof HTMLAnchorElement,
          d('i') instanceof HTMLElement, d('b') instanceof HTMLInputElement,
          typeof SVGElement, typeof DocumentFragment, typeof PointerEvent, typeof DOMException,
          typeof Blob, typeof File, typeof FileReader, typeof MessageChannel, typeof DOMParser,
          typeof WebAssembly, typeof ReadableStream,
        ].join(' '));
        </script></body>",
    );
    assert_eq!(
        r.console[0].1,
        "true true true true true false function function function function function function function function function object function"
    );
}

#[test]
fn feature_detection_for_missing_apis_answers_no() {
    let (_rt, r) = run(
        "<body><script>console.log(String('serviceWorker' in navigator) + ' ' + String('bluetooth' in navigator));</script></body>",
    );
    assert_eq!(r.console[0].1, "false false");
}

#[test]
fn attributes_are_live_so_the_clear_loop_react_uses_terminates() {
    let (_rt, r) = run("<body><div id=a x=1 y=2 z=3></div><script>
        const a = document.getElementById('a'); const at = a.attributes;
        while (at.length) a.removeAttributeNode(at[0]);
        console.log(a.outerHTML);
        </script></body>");
    assert_eq!(r.console[0].1, "<div></div>");
}

#[test]
fn form_data_blob_and_file_work_without_a_network() {
    let (_rt, r) = run("<body><form id=f><input name=u value=ann><input name=c type=checkbox><input name=k type=checkbox checked value=on></form><script>
        const fd = new FormData(document.getElementById('f'));
        fd.append('extra', '1');
        const b = new Blob(['ab', 'cd'], { type: 'text/plain' });
        const f = new File(['xyz'], 'n.txt');
        console.log([fd.get('u'), fd.has('c'), fd.get('k'), fd.getAll('extra').length, b.size, b.type, f.name, f.size].join('|'));
        </script></body>");
    assert_eq!(r.console[0].1, "ann|false|on|1|4|text/plain|n.txt|3");
}

#[test]
fn namespace_and_adjacent_insertion_helpers_exist() {
    let (_rt, r) = run("<body><div id=a><b>x</b></div><script>
        const a = document.getElementById('a');
        const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
        a.appendChild(s); s.setAttributeNS(null, 'viewBox', '0 0 1 1');
        a.insertAdjacentHTML('afterbegin', '<i>1</i>'); a.insertAdjacentHTML('beforeend', '<u>2</u>');
        console.log(a.innerHTML);
        </script></body>");
    assert!(
        r.console[0].1.starts_with("<i>1</i><b>x</b><svg"),
        "{}",
        r.console[0].1
    );
    assert!(r.console[0].1.ends_with("<u>2</u>"));
}

#[test]
fn a_web_socket_fails_to_open_instead_of_throwing() {
    let (mut rt, r) = run("<body><script>
        const w = new WebSocket('wss://app.example.com/live');
        w.onerror = () => console.log('error'); w.onclose = () => console.log('close ' + w.readyState);
        </script></body>");
    let mut net = no_net();
    let mut all: Vec<String> = r.console.iter().map(|c| c.1.clone()).collect();
    let more = rt.settle(100, &mut net);
    all.extend(more.console.iter().map(|c| c.1.clone()));
    assert_eq!(all, vec!["error".to_owned(), "close 3".to_owned()]);
}

#[test]
fn a_router_chunk_behind_a_long_table_of_dynamic_imports_is_fetched_from_the_modulepreload_hint() {
    // The entry holds 70 different dynamic imports (a table of data, not fetched ahead), and the page names the
    // one it needs with a modulepreload link. Without the hint `route-7` would never load.
    let mut table = String::new();
    for i in 0..70 {
        table.push_str(&format!(
            "routes['r{i}'] = () => import('./route-{i}.js');\n"
        ));
    }
    let main = format!(
        "const routes = {{}};\n{table}\nexport const load = (n) => routes[n]();\nload('r7').then((m) => {{ document.getElementById('o').textContent = m.name; }});"
    );
    let mut rt = start(
        "<head><link rel=modulepreload href='/main.js'><link rel=modulepreload href='/route-7.js'></head><body><p id=o></p><script type=module>import('/main.js')</script></body>",
    );
    let mut net = Canned::with(&[
        ("https://app.example.com/main.js", 200, main.as_str()),
        (
            "https://app.example.com/route-7.js",
            200,
            "export const name = 'route seven';",
        ),
    ]);
    let r = rt.run_page_scripts(&mut net);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "route seven");
    // The 69 routes nobody asked for were not fetched.
    assert_eq!(
        net.seen.len(),
        2,
        "{:?}",
        net.seen.iter().map(|q| &q.url).collect::<Vec<_>>()
    );
}

#[test]
fn a_stylesheet_or_preload_link_a_script_adds_answers_with_load() {
    // The bundler's preload helper adds a <link> and waits for its `load` event before it lets a
    // route render; with no layout there is nothing to wait for, so the event fires at once.
    let (mut rt, r) = run("<body><p id=o>waiting</p><script>
        const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/a.css';
        l.addEventListener('load', () => { document.getElementById('o').textContent = 'loaded'; });
        document.head.appendChild(l);
        </script></body>");
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    rt.settle(100, &mut no_net());
    assert_eq!(text_of(&rt, "o"), "loaded");
}

#[test]
fn media_queries_are_answered_for_a_desktop_screen() {
    let yes = [
        "",
        "screen",
        "all",
        "only screen and (min-width: 768px)",
        "(min-width:1024px)",
        "(min-width: 64em) and (max-width: 1400px)",
        "(max-width: 600px), (min-height: 800px)",
        "not print",
        "not screen and (min-width: 9999px)",
        "(width >= 1280px)",
        "(400px < width <= 1280px)",
        "(40rem <= width)",
        "(orientation: landscape)",
        "(prefers-color-scheme: light)",
        "(prefers-reduced-motion: no-preference)",
        "(hover: hover) and (pointer: fine)",
        "(hover)",
        "(min-aspect-ratio: 3/2)",
        "(-webkit-min-device-pixel-ratio: 1)",
        "(min-resolution: 96dpi)",
        "((min-width: 100px) or (print)) and (height: 800px)",
        "not (max-width: 767px)",
        "(max-width: 100vw)",
        "(min-width: 900pt)",
        "(width > -5px)",
        "(min-width: 0)",
        "screen /* a note */ and (min-width: 1px)",
        "(dynamic-range: standard) and (color-gamut: srgb) and (grid: 0)",
        "(device-aspect-ratio: 16/10)",
    ];
    let no = [
        "print",
        "(max-width: 767px)",
        "(min-width: 1400px)",
        "(width < 1280px)",
        "(prefers-color-scheme: dark)",
        "(prefers-reduced-motion: reduce)",
        "(prefers-reduced-motion)",
        "(pointer: coarse)",
        "(display-mode: standalone)",
        "(orientation: portrait)",
        "not screen",
        "(unheard-of: 1)",
        "not all and (unheard-of: 1)",
        "not (unheard-of)",
        "(min-width: wide)",
        "screen and",
        "(min-width: 1px",
        "(min-width: 1px) and (min-height: 1px) or (width)",
        "screen and (hover) or (width)",
        "(min-width: 100)",
        "(max-width: 1500)",
        "(min-width: 100 px)",
        "(min-width: 100dpi)",
        "(color: 8px)",
        "not and",
        "not only",
        "screen and(min-width: 1px)",
        "not(width < 1px)",
        "(100px < width > 50px)",
        "(inverted-colors: none)",
    ];
    let asked: Vec<String> = yes.iter().chain(&no).map(|q| format!("'{q}'")).collect();
    let (rt, r) = run(&format!(
        "<p id=o></p><script>
        const q = [{}];
        document.getElementById('o').textContent = q.filter((x) => matchMedia(x).matches).join('|') + '#' + (matchMedia('PRINT').media) + (window.matchMedia('(MIN-WIDTH: 1024PX)') instanceof MediaQueryList);
        </script>",
        asked.join(",")
    ));
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), format!("{}#PRINTtrue", yes.join("|")));
}

#[test]
fn layout_shaped_members_answer_without_layout_and_scrolling_is_remembered() {
    let (rt, r) = run("<body><div id=d></div><input id=i value=hello><textarea id=t>abc</textarea><p id=o></p><script>
        const d = document.getElementById('d');
        d.scrollTo({ top: 120 }); d.scrollBy({ top: 30 });
        const i = document.getElementById('i'); i.setSelectionRange(1, 3);
        const t = document.getElementById('t');
        const io = new IntersectionObserver((es) => { document.getElementById('o').dataset.seen = String(es[0].isIntersecting); });
        io.observe(d);
        document.getElementById('o').textContent = [d.scrollTop, d.scrollHeight, i.selectionStart, i.selectionEnd, t.selectionEnd, i.checkValidity(), WebSocket.OPEN, typeof ResizeObserver].join(',');
        </script></body>");
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "150,0,1,3,3,true,1,function");
}

#[test]
fn intersection_observers_report_everything_as_in_view_because_there_is_no_layout() {
    let (mut rt, r) = run("<body><div id=d></div><p id=o></p><script>
        new IntersectionObserver((es) => { document.getElementById('o').textContent = 'in view ' + es.length; }).observe(document.getElementById('d'));
        </script></body>");
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    rt.settle(100, &mut no_net());
    assert_eq!(text_of(&rt, "o"), "in view 1");
}

#[test]
fn a_router_that_lists_each_lazy_route_twice_still_gets_its_chunks_fetched_ahead() {
    // 30 routes, each named twice (a preload map and the import itself): 60 occurrences, 30 distinct.
    let mut table = String::new();
    for i in 0..30 {
        table.push_str(&format!(
            "routes['r{i}'] = () => import('./route-{i}.js'); routes['again{i}'] = () => import('./route-{i}.js');\n"
        ));
    }
    let main = format!(
        "const routes = {{}};\n{table}\nroutes['r3']().then((m) => {{ document.getElementById('o').textContent = m.name; }});"
    );
    let mut rt = start("<body><p id=o></p><script type=module>import('/main.js')</script></body>");
    let mut net = Canned::with(&[
        ("https://app.example.com/main.js", 200, main.as_str()),
        (
            "https://app.example.com/route-3.js",
            200,
            "export const name = 'route three';",
        ),
    ]);
    let r = rt.run_page_scripts(&mut net);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "route three");
}

/// A network whose sockets are scripted: it accepts every open, echoes text as `echo:<text>`, and
/// remembers what the page sent.
#[derive(Default)]
struct Sockets {
    open: Vec<u32>,
    sent: Vec<(u32, Vec<u8>, bool)>,
    inbox: Vec<(u32, crate::WsEvent)>,
    refuse: bool,
    closed: Vec<(u32, u16, String)>,
}

impl Net for Sockets {
    fn fetch(&mut self, _req: FetchRequest) -> Result<FetchResponse, String> {
        Err("no fetch here".into())
    }

    fn ws_open(&mut self, id: u32, _url: &str, _protocols: &[String]) -> Result<String, String> {
        if self.refuse {
            return Err("refused by the policy door".into());
        }
        self.open.push(id);
        Ok(String::new())
    }

    fn ws_send(&mut self, id: u32, data: &[u8], binary: bool) -> Result<(), String> {
        self.sent.push((id, data.to_vec(), binary));
        if !binary {
            let text = format!("echo:{}", String::from_utf8_lossy(data));
            self.inbox.push((id, crate::WsEvent::Text(text)));
        }
        Ok(())
    }

    fn ws_close(&mut self, id: u32, code: u16, reason: &str) {
        self.open.retain(|o| *o != id);
        self.closed.push((id, code, reason.to_owned()));
    }

    fn ws_poll(&mut self, _wait_ms: u32) -> Vec<(u32, crate::WsEvent)> {
        std::mem::take(&mut self.inbox)
    }

    fn ws_any_open(&self) -> bool {
        !self.open.is_empty()
    }
}

const SOCKET_PAGE: &str = r#"<html><body><p id="out"></p><script>
const out = document.getElementById('out');
const log = [];
const ws = new WebSocket('wss://app.example.com/live');
ws.onopen = () => { log.push('open:' + ws.readyState); ws.send('hi'); };
ws.onmessage = (e) => { log.push('msg:' + e.data); out.textContent = log.join(',');
  if (e.data === 'echo:hi') ws.close(1000, 'done'); };
ws.onclose = (e) => { log.push('close:' + e.code + ':' + e.wasClean); out.textContent = log.join(','); };
</script></body></html>"#;

#[test]
fn a_websocket_opens_sends_hears_and_closes_through_the_host() {
    let mut rt = start(SOCKET_PAGE);
    let mut net = Sockets::default();
    rt.run_page_scripts(&mut net);
    let report = rt.listen(0, &mut net);
    assert!(report.messages >= 1);
    assert_eq!(net.sent.len(), 1);
    assert_eq!(net.sent[0].1, b"hi");
    assert_eq!(net.closed.len(), 1);
    let text = text_of(&rt, "out");
    assert!(text.starts_with("open:1,msg:echo:hi"), "{text}");
}

#[test]
fn a_refused_websocket_gives_error_then_close_and_never_open() {
    let html = r#"<html><body><p id="out"></p><script>
const log = [];
const ws = new WebSocket('wss://elsewhere.example.net/x');
ws.onopen = () => log.push('open');
ws.onerror = () => log.push('error');
ws.onclose = (e) => { log.push('close:' + e.code); document.getElementById('out').textContent = log.join(','); };
</script></body></html>"#;
    let mut rt = start(html);
    let mut net = Sockets {
        refuse: true,
        ..Sockets::default()
    };
    rt.run_page_scripts(&mut net);
    rt.listen(0, &mut net);
    let text = text_of(&rt, "out");
    assert_eq!(text, "error,close:1006");
}

#[test]
fn a_host_without_sockets_makes_every_websocket_fail() {
    let html = r#"<html><body><p id="out"></p><script>
const ws = new WebSocket('wss://app.example.com/live');
ws.onclose = () => { document.getElementById('out').textContent = 'closed:' + ws.readyState; };
</script></body></html>"#;
    let (rt, _) = run(html);
    assert_eq!(text_of(&rt, "out"), "closed:3");
}

#[test]
fn on_handlers_are_properties_and_events_are_detectable() {
    let (rt, r) = run(r#"<html><body><p id="o"></p><input id="i"><script>
const out = [];
out.push('oninput' in document, 'oninput' in document.createElement('textarea'), 'onclick' in window);
const i = document.getElementById('i');
out.push(i.oninput === null);
i.oninput = (e) => { out.push('prop:' + e.target.value); };
i.addEventListener('input', () => out.push('listener'));
i.value = 'x';
i.dispatchEvent(new Event('input', { bubbles: true }));
i.oninput = null;
i.dispatchEvent(new Event('input', { bubbles: true }));
window.onclick = () => out.push('window click');
document.body.dispatchEvent(new Event('click', { bubbles: true }));
document.getElementById('o').textContent = out.join(',');
</script></body></html>"#);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(
        text_of(&rt, "o"),
        "true,true,true,true,listener,prop:x,listener,window click"
    );
}

#[test]
fn dates_read_sqlite_text_and_print_english_locale_forms() {
    let (rt, r) = run(r#"<html><body><p id="o"></p><script>
const a = new Date('2026-12-09 02:10:52');
const b = new Date(1765249000000);
document.getElementById('o').textContent = [
  a.toISOString(), Date.parse('2026-12-09 02:10') === Date.parse('2026-12-09T02:10:00Z'), new Date('2026-12-09T02:10:52.702868Z').getTime(),
  b instanceof Date, typeof Date(), b.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }),
  b.toLocaleDateString([], { day: 'numeric', month: 'long' }), new Date('nonsense').toLocaleTimeString(),
].join('|');
</script></body></html>"#);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(
        text_of(&rt, "o"),
        "2026-12-09T02:10:52.000Z|true|1796782252702|true|string|02:56 AM|December 9|Invalid Date"
    );
}

/// Runs `script` over a small page and returns what it wrote into `#o`.
fn wrote(script: &str) -> String {
    let (rt, r) = run(&format!(
        "<body><p id=o></p><div id=d><p id=a class=x>one</p></div><template id=t><li>item</li><template><b>deep</b></template></template>\
         <script>const out = []; const $ = (s) => document.querySelector(s); const say = () => {{ $('#o').textContent = out.join(' | '); }}; {script}</script></body>"
    ));
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    text_of(&rt, "o")
}

#[test]
fn a_watcher_is_told_of_nodes_added_and_taken_away() {
    let out = wrote(
        "new MutationObserver((list) => { for (const r of list) out.push(r.type + ' ' + r.target.id + ' +' + [...r.addedNodes].map((n) => n.nodeName) + ' -' + [...r.removedNodes].map((n) => n.nodeName)); say(); })\
         .observe($('#d'), { childList: true });\
         const s = document.createElement('span'); $('#d').appendChild(s); s.remove(); $('#a').textContent = 'not watched: no subtree'; $('#d').innerHTML = '<i></i>';",
    );
    assert_eq!(
        out,
        "childList d +SPAN - | childList d + -SPAN | childList d +I -P"
    );
}

#[test]
fn a_watcher_of_a_subtree_hears_of_attributes_and_text() {
    let out = wrote(
        "new MutationObserver((list) => { for (const r of list) out.push(r.type + ' ' + r.attributeName + ' ' + r.oldValue); say(); })\
         .observe($('#d'), { subtree: true, attributeOldValue: true, attributeFilter: ['class'], characterDataOldValue: true });\
         const a = $('#a'); a.setAttribute('title', 'filtered out'); a.classList.add('y'); a.firstChild.nodeValue = 'two';",
    );
    assert_eq!(out, "attributes class x | characterData null one");
}

#[test]
fn a_watcher_that_stops_hears_no_more_and_can_take_what_is_waiting() {
    let out = wrote(
        "const mo = new MutationObserver(() => { out.push('told'); say(); }); mo.observe($('#d'), { childList: true });\
         $('#d').appendChild(document.createElement('b')); out.push('took ' + mo.takeRecords().length); mo.disconnect();\
         $('#d').appendChild(document.createElement('b')); say();\
         try { mo.observe($('#d'), {}); } catch (e) { out.push(e.name); say(); }",
    );
    assert_eq!(out, "took 1 | TypeError");
}

#[test]
fn a_watcher_that_changes_what_it_watches_is_cut_off() {
    let (_rt, r) = run(
        "<body><div id=d></div><script>new MutationObserver(() => { document.getElementById('d').appendChild(document.createElement('i')); })\
         .observe(document.getElementById('d'), { childList: true }); document.getElementById('d').appendChild(document.createElement('i'));</script></body>",
    );
    assert!(
        r.errors.iter().any(|e| e.contains("kept changing")),
        "{:?}",
        r.errors
    );
}

#[test]
fn what_is_in_a_template_is_its_content_and_copies_with_it() {
    let out = wrote(
        "const t = $('#t'); out.push(t.children.length + ' ' + t.content.nodeType + ' ' + t.content.children.length);\
         const copy = t.content.cloneNode(true); out.push(copy.querySelector('template').content.querySelector('b').textContent);\
         $('#d').appendChild(copy); out.push($('#d').children.length + ' left ' + copy.childNodes.length + ' still ' + t.content.children.length);\
         const made = document.createElement('template'); made.innerHTML = '<tr><td>cell</td></tr>'; out.push(made.content.firstChild.tagName + ' ' + made.innerHTML);\
         $('#d').innerHTML = '<template><u>kept</u></template>'; out.push($('#d').innerHTML); say();",
    );
    assert_eq!(
        out,
        "0 11 2 | deep | 3 left 0 still 2 | TR <tr><td>cell</td></tr> | <template><u>kept</u></template>"
    );
}

#[test]
fn a_template_cannot_be_put_inside_its_own_content() {
    let out = wrote(
        "const t = $('#t'); for (const into of [t.content, t.content.querySelector('template').content]) {\
         try { into.appendChild(t); out.push('LET'); } catch (e) { out.push('refused'); } }\
         const f = document.createDocumentFragment(); try { f.appendChild(f); } catch (e) {} out.push(t.outerHTML.length > 0); say();",
    );
    assert_eq!(out, "refused | refused | true");
}

#[test]
fn a_fragment_moves_what_it_holds_and_the_watcher_hears_it() {
    let out = wrote(
        "new MutationObserver((list) => { out.push(list.map((r) => r.target.id + ':' + r.addedNodes.length).join()); say(); }).observe($('#d'), { childList: true });\
         const f = document.createDocumentFragment(); f.append(document.createElement('i'), document.createElement('b'));\
         $('#d').insertBefore(f, $('#a')); out.push($('#d').firstElementChild.tagName + ' ' + f.childNodes.length);",
    );
    assert_eq!(out, "I 0 | d:2");
}

#[test]
fn one_target_does_not_hear_another_s_events() {
    let out = wrote(
        "const a = new XMLHttpRequest(); const b = new XMLHttpRequest();\
         a.addEventListener('ping', () => out.push('a')); b.addEventListener('ping', () => out.push('b'));\
         a.upload.addEventListener('ping', () => out.push('upload'));\
         b.dispatchEvent(new Event('ping')); say();",
    );
    assert_eq!(out, "b");
}

#[test]
fn an_attribute_selector_can_ignore_case_and_htmx_s_lookup_is_answered() {
    let out = wrote(
        "out.push(document.querySelectorAll('[class=\"X\" i]').length + ' ' + document.querySelectorAll('[class=\"X\"]').length);\
         $('#a').setAttribute('hx-on:click', 'x');\
         const q = new XPathEvaluator().createExpression('.//*[@*[ starts-with(name(), \"hx-on:\") or starts-with(name(), \"data-hx-on:\")]]');\
         const it = q.evaluate(document.body); out.push(it.iterateNext().id + ' ' + it.iterateNext());\
         try { new XPathEvaluator().createExpression('//a'); } catch (e) { out.push(e.name); } say();",
    );
    assert_eq!(out, "1 0 | a null | NotSupportedError");
}

#[test]
fn a_range_s_fragment_holds_its_nodes() {
    let out = wrote(
        "const f = document.createRange().createContextualFragment('<b id=cf>hi</b>'); out.push(f.nodeName + ' ' + (Node.DOCUMENT_FRAGMENT_NODE === f.nodeType));\
         $('#d').appendChild(f); out.push(document.getElementById('cf').textContent); say();",
    );
    assert_eq!(out, "#document-fragment true | hi");
}

/// A watcher that only listens is told however often the page changes.
#[test]
fn a_watcher_that_changes_nothing_is_not_cut_off() {
    let out = wrote(
        "let n = 0; new MutationObserver((list) => { n += list.length; }).observe($('#d'), { childList: true });\
         (async () => { for (let i = 0; i < 1200; i++) { $('#d').appendChild(document.createElement('i')); await null; } out.push(n); say(); })();",
    );
    assert_eq!(out, "1200");
}

#[test]
fn a_page_s_own_clicks_do_not_start_the_count_again() {
    let (_rt, r) = run(
        "<body><div id=d></div><script>let n = 0; const d = document.getElementById('d');\
         new MutationObserver(() => { if (n++ < 5000) { d.setAttribute('a', n); d.click(); } }).observe(d, { attributes: true }); d.setAttribute('a', '0');</script></body>",
    );
    assert!(
        r.errors.iter().any(|e| e.contains("kept changing")),
        "{:?}",
        r.errors
    );
}

/// A script stopped mid-way takes the queued telling with it. The next call starts again.
#[test]
fn a_stopped_script_does_not_silence_watchers_for_good() {
    let (mut rt, _) = run(
        "<body><p id=o></p><div id=d></div><button id=b></button><script>const d = document.getElementById('d');\
         new MutationObserver(() => { document.getElementById('o').textContent = 'told'; }).observe(d, { childList: true });\
         document.getElementById('b').onclick = () => d.appendChild(document.createElement('i'));\
         Promise.resolve().then(() => { for (;;) {} }); d.appendChild(document.createElement('i'));</script></body>",
    );
    let button = by_id(&rt, "b");
    rt.click(button, &mut no_net());
    assert_eq!(text_of(&rt, "o"), "told");
}

#[test]
fn templates_count_towards_how_deep_a_tree_goes() {
    let (_rt, r) = run(
        "<body><p id=o></p><script>let at = document.body; let got = 'no limit';\
         try { for (let i = 0; i < 5000; i++) { const t = document.createElement('template'); at.appendChild(t); at = t.content; } } catch (e) { got = 'stopped'; }\
         document.getElementById('o').textContent = got;</script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&_rt, "o"), "stopped");
}

/// A watcher that writes after an `await` has nothing queued when its telling ends.
#[test]
fn a_watcher_that_feeds_itself_later_is_cut_off_too() {
    let (_rt, r) = run(
        "<body><div id=d></div><script>const d = document.getElementById('d'); let n = 0;\
         new MutationObserver(async () => { await null; if (n < 30000) d.setAttribute('a', ++n); }).observe(d, { attributes: true }); d.setAttribute('a', '0');</script></body>",
    );
    assert!(
        r.errors.iter().any(|e| e.contains("kept changing")),
        "{:?}",
        r.errors
    );
}

#[test]
fn a_listener_can_be_put_where_it_never_could_be_heard() {
    let out = wrote(
        "const f = () => {}; Element.prototype.onwheel = null; HTMLElement.prototype.addEventListener('x', f);\
         const add = document.addEventListener; add('x', f); EventTarget.prototype.addEventListener.call(undefined, 'y', f);\
         new Text('a').onclick = f; out.push('fine'); say();",
    );
    assert_eq!(out, "fine");
}

#[test]
fn a_page_that_measures_for_ever_stops_being_laid_out() {
    use std::cell::Cell;
    use std::rc::Rc;
    let layouts = Rc::new(Cell::new(0));
    let counted = Rc::clone(&layouts);
    let cfg = Config {
        layout: Some(Layout {
            lay_out: Rc::new(move |doc| {
                counted.set(counted.get() + 1);
                let found = ElementBox {
                    shown: true,
                    rect: [0.0, 0.0, f64::from(counted.get()), 1.0],
                    offset: [0.0, 0.0, f64::from(counted.get()), 1.0],
                    ..ElementBox::default()
                };
                Some(
                    doc.descendants(doc.root())
                        .into_iter()
                        .map(|n| (n, found.clone()))
                        .collect(),
                )
            }),
            sheets: Rc::new(|| 0),
        }),
        ..Config::default()
    };
    let html = "<p id=o></p><script>
        const o = document.getElementById('o');
        for (let i = 0; i < 600; i++) { o.setAttribute('n', i); o.offsetWidth; o.offsetWidth; }
        o.textContent = o.offsetWidth + ',' + document.createElement('b').offsetWidth;
        </script>";
    let doc = parse_html(html).unwrap();
    let url = Url::parse("http://example.com/").unwrap();
    let mut rt = ScriptRuntime::new(doc, url, cfg).unwrap();
    let report = rt.run_page_scripts(&mut no_net());
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(layouts.get(), 500);
    assert_eq!(text_of(&rt, "o"), "500,0");
    assert!(report.unsupported.iter().any(|w| w.contains("layout")));
}

mod idb;
mod platform;
mod reach;
mod slow;
mod workers;

#[test]
fn an_arrow_in_an_arrow_keeps_the_methods_this() {
    let (rt, report) = run("<p id=a></p><script>
      const out = [];
      class Base { kind() { return 'base'; } }
      class Table extends Base {
        constructor() { super(); this.mark = '*'; }
        kind() { return 'table'; }
        nested() { return [[1, 2]].map((row) => row.map((c) => this.mark + c)).join(); }
        deeper() { return [1].map((a) => [a].map((b) => [b].map(() => this.mark))).join(); }
        through() { const run = (pick) => () => pick([1]); return run((r) => r.map(() => this.mark))().join(); }
        above() { return [1].map(() => [1].map(() => super.kind())).join(); }
        later() { return (async () => [1].map(async () => (await null, this.mark))[0])(); }
      }
      const t = new Table();
      out.push(t.nested(), t.deeper(), t.through(), t.above());
      function Old() { this.v = 2; this.got = (() => [1].map(() => this.v))(); }
      out.push(new Old().got.join());
      const plain = { v: 3, m() { return (() => function () { return (() => (() => this)())(); })().call({ v: 4 }).v; } };
      out.push(plain.m());
      function computed() { const n = 'made'; class K { [n]() {} static [(() => n + 'Too')()]() {} } return Object.getOwnPropertyNames(K.prototype)[1] + ' ' + ('madeToo' in K); }
      out.push(computed());
      t.later().then((v) => { out.push(v); document.getElementById('a').textContent = out.join(' '); });
    </script>");
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(text_of(&rt, "a"), "*1,*2 * * base 2 4 made true *");
}
mod compat;
mod cssom;
mod custom;
mod dates;
mod documents;
mod elements;
mod shadow;
mod streams;

#[test]
fn a_second_failure_like_the_first_is_still_told() {
    let mut rt = start(
        "<body><script>
         setTimeout(function a() { throw new Error('boom') }, 1);
         setTimeout(function c() { Promise.reject(new Error('boom')) }, 2);
         </script></body>",
    );
    let mut net = no_net();
    let mut r = rt.run_page_scripts(&mut net);
    r.merge(rt.settle(100, &mut net));
    assert_eq!(
        r.errors.iter().filter(|e| e.contains("boom")).count(),
        2,
        "{:?}",
        r.errors
    );
}

#[test]
fn a_stack_shows_no_token_from_the_address() {
    let mut rt = start(
        "<body><script type=module src='/m.js?sig=MODSECRET'></script>
         <script type=module>setTimeout(function later() { null.x }, 1)</script></body>",
    );
    let mut net = Canned::with(&[(
        "https://app.example.com/m.js?sig=MODSECRET",
        200,
        "setTimeout(function inner() { null.x }, 1)",
    )]);
    let mut r = rt.run_page_scripts(&mut net);
    r.merge(rt.settle(100, &mut net));
    let all = r.errors.join("\n");
    assert!(
        all.contains("at inner (https://app.example.com/m.js:1:"),
        "{all}"
    );
    assert!(
        all.contains("at later (https://app.example.com/a/b:1:"),
        "{all}"
    );
    assert!(!all.contains("MODSECRET") && !all.contains("q=1"), "{all}");
}

#[test]
fn a_class_field_may_write_to_its_class() {
    let (rt, report) = run("<p id=a></p><script>
      class A { id = (A.next = (A.next || 0) + 1); }
      class B extends A { #mine = Object.defineProperty(B, 'seen', { value: true, configurable: true }); gone = delete B.seen; }
      class C { static n = (C.first = 1); static { C.second = 2; } again = (C.count = (C.count || 0) + 1) > 1 ? 0 : (C.made = new C()).again; }
      new A(); new B(); new C();
      document.getElementById('a').textContent = [new A().id, new B().gone, C.first + C.second, typeof C.made].join();
    </script>");
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(text_of(&rt, "a"), "3,true,3,object");
}

#[test]
fn an_editor_may_lend_an_element_the_rectangle_of_its_range() {
    // What Slate does to scroll to the caret. The range must not ask the element back for ever.
    let (rt, r) = run("<body><p id=o>waiting</p><div id=d>words</div><script>
const d = document.getElementById('d'), range = document.createRange();
range.selectNodeContents(d);
d.getBoundingClientRect = range.getBoundingClientRect.bind(range);
const rect = d.getBoundingClientRect();
delete d.getBoundingClientRect;
document.getElementById('o').textContent = 'measured ' + typeof rect.width;
</script></body>");
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "measured number");
}

#[test]
fn a_range_copies_what_lies_between_its_ends() {
    let (rt, r) = run(
        "<body><p id=o></p><div id=d><p class=a>one <b>two</b></p><p>three</p><p>four</p></div><script>
const d = document.getElementById('d'), range = document.createRange();
const show = () => { const h = document.createElement('div'); h.appendChild(range.cloneContents()); return h.innerHTML; };
const out = [];
range.setStart(d.firstChild.firstChild, 2); range.setEnd(d.children[2].firstChild, 2); out.push(show());
range.setStart(d.children[1].firstChild, 1); range.setEnd(d.children[1].firstChild, 4); out.push(show());
range.selectNodeContents(d.children[1]); out.push(show());
out.push(d.textContent);
document.getElementById('o').textContent = out.join(' | ');
</script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(
        text_of(&rt, "o"),
        "<p class=\"a\">e <b>two</b></p><p>three</p><p>fo</p> | hre | three | one twothreefour"
    );
}

#[test]
fn a_range_in_a_wide_and_deep_document_is_copied_in_one_pass() {
    let (rt, r) = run("<body><p id=o></p><div id=d></div><script>
let at = document.getElementById('d');
for (let i = 0; i < 400; i++) { at.appendChild(document.createElement('b')).textContent = 'w'; at = at.appendChild(document.createElement('i')); }
at.textContent = 'bottom';
const range = document.createRange();
range.setStart(at.firstChild, 3); range.setEnd(document.getElementById('d'), 2);
const h = document.createElement('div'); h.appendChild(range.cloneContents());
const wide = document.createElement('div');
for (let i = 0; i < 4000; i++) wide.appendChild(document.createElement('p'));
document.body.appendChild(wide);
range.selectNodeContents(wide);
const all = range.cloneContents().childNodes.length;
document.getElementById('o').textContent = h.textContent + ' ' + all;
</script></body>");
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "tom 4000");
}
