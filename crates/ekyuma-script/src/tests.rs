use ekyuma_dom::{NodeId, parse_html};
use url::Url;

use crate::{Config, Report, ScriptError, ScriptRuntime};

fn start(html: &str) -> ScriptRuntime {
    ScriptRuntime::new(
        parse_html(html).unwrap(),
        Url::parse("https://app.example.com/a/b?q=1#h").unwrap(),
        Config::default(),
    )
    .unwrap()
}

fn no_fetch(_: &str) -> Result<String, String> {
    Err("no network in this test".into())
}

fn run(html: &str) -> (ScriptRuntime, Report) {
    let mut rt = start(html);
    let r = rt.run_page_scripts(&mut no_fetch);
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
    let (prevented, r) = rt.click(by_id(&rt, "a"));
    assert!(prevented);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "out"), "clicked click true");
}

#[test]
fn an_uncancelled_click_is_not_prevented() {
    let (mut rt, _) = run("<body><button id=b>x</button></body>");
    let (prevented, _) = rt.click(by_id(&rt, "b"));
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
    rt.click(by_id(&rt, "inner"));
    assert_eq!(text_of(&rt, "log"), "capture,inner,outer,body");
}

#[test]
fn inline_onclick_attributes_work() {
    let (mut rt, _) = run(
        "<body><button id=b onclick=\"document.getElementById('o').textContent='ran'\">x</button><i id=o></i></body>",
    );
    rt.click(by_id(&rt, "b"));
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
    let r = rt.advance(1000);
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
    let r = rt.settle(5000);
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
fn external_scripts_come_through_the_fetch_hook() {
    let mut rt = start(
        "<body><p id=x></p><script src='/app.js'></script><script src='https://cdn.example.net/x.js'></script></body>",
    );
    let mut asked = Vec::new();
    let r = rt.run_page_scripts(&mut |u: &str| {
        asked.push(u.to_owned());
        if u.ends_with("/app.js") {
            Ok("document.getElementById('x').textContent = 'from file'".into())
        } else {
            Err("refused by the policy door".into())
        }
    });
    assert_eq!(
        asked,
        [
            "https://app.example.com/app.js",
            "https://cdn.example.net/x.js"
        ]
    );
    assert_eq!(r.scripts_run, 1);
    assert_eq!(r.errors.len(), 1);
    assert!(r.errors[0].contains("could not be loaded"));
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
fn module_scripts_are_named_as_unsupported() {
    let (_rt, r) = run(
        "<body><script type=module>import x from './x.js'</script><script type=application/json>{}</script></body>",
    );
    assert_eq!(r.scripts_run, 0);
    assert_eq!(r.unsupported, ["module scripts"]);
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
    assert_eq!(r.navigation.as_deref(), Some("/next"));
}

#[test]
fn the_network_is_not_available_to_scripts() {
    let (rt, r) = run(
        "<body><pre id=o></pre><script>
        fetch('/x').catch((e) => { document.getElementById('o').textContent = 'rejected: ' + e.name; });
        try { new XMLHttpRequest(); } catch (e) { console.log('xhr ' + e.name); }
        </script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "rejected: TypeError");
    assert_eq!(r.console, [("log".to_owned(), "xhr TypeError".to_owned())]);
}

#[test]
fn page_scripts_never_see_a_secret_value() {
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
    rt.set_secret_fields([p]);
    let r = rt.run_page_scripts(&mut no_fetch);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    rt.click(b);
    assert_eq!(text_of(&rt, "o"), "typed-user//false");
}

#[test]
fn value_and_checked_set_by_a_script_are_kept_for_the_session() {
    let mut rt = start(
        "<body><input id=i><input id=c type=checkbox><button id=b>go</button><script>document.getElementById('b').addEventListener('click', () => { document.getElementById('i').value = 'set by page'; document.getElementById('c').checked = true; });</script></body>",
    );
    rt.run_page_scripts(&mut no_fetch);
    let (i, c, b) = (by_id(&rt, "i"), by_id(&rt, "c"), by_id(&rt, "b"));
    rt.click(b);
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
        try { a.querySelector('p + p'); } catch (e) { msg += ' threw'; }
        document.getElementById('o').textContent = msg;
        </script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "2 1 threw");
}

#[test]
fn console_is_counted_and_clipped() {
    let long = "x".repeat(500);
    let (_rt, r) = run(&format!(
        "<body><script>console.log('hello', {{a: 1}}); console.error('{long}'); for (let i = 0; i < 400; i++) console.warn(i);</script></body>"
    ));
    assert_eq!(r.console.len(), 200);
    assert_eq!(
        r.console[0],
        ("log".to_owned(), "hello {\"a\":1}".to_owned())
    );
    assert_eq!(r.console[1].1.len(), 200);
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
