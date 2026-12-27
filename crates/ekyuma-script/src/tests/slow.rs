//! Answers that take the page's own time to arrive.

use super::*;

/// Every address answers with its own path, after the time written in it: `/900` takes 900 ms.
/// `/900/lost` fails after that long instead.
#[derive(Default)]
struct Slow {
    took: u32,
}

impl Net for Slow {
    fn fetch(&mut self, req: FetchRequest) -> Result<FetchResponse, String> {
        let url = Url::parse(&req.url).unwrap();
        let path = url.path().to_owned();
        let mut parts = path.split('/').skip(1);
        self.took = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        if parts.next() == Some("lost") {
            return Err("the connection dropped".to_owned());
        }
        Ok(FetchResponse {
            status: 200,
            headers: Vec::new(),
            body: path,
            url: req.url,
            redirected: false,
            kind: "basic",
        })
    }

    fn took_ms(&mut self) -> u32 {
        self.took
    }
}

fn play(script: &str, budget_ms: u32) -> (ScriptRuntime, Slow, Report) {
    let mut net = Slow::default();
    let html = format!(
        "<p id=out></p><script>const out = []; const say = (t) => {{ out.push(t); document.getElementById('out').textContent = out.join(', '); }};\n{script}</script>"
    );
    let mut rt = start(&html);
    let mut r = rt.run_page_scripts(&mut net);
    r.merge(rt.settle(budget_ms, &mut net));
    (rt, net, r)
}

#[test]
fn answers_and_timers_happen_in_the_order_of_their_times() {
    let (rt, _, r) = play(
        "setTimeout(() => say('timer 100'), 100); setTimeout(() => say('timer 700'), 700);
         fetch('/900').then((r) => r.text()).then(say);
         fetch('/300').then((r) => r.text()).then(say);
         fetch('/700').then((r) => r.text()).then(say);
         fetch('/400/lost').catch((e) => say(e.message));",
        2_000,
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(
        text_of(&rt, "out"),
        "timer 100, /300, the connection dropped, timer 700, /700, /900"
    );
}

#[test]
fn a_page_settles_only_when_what_it_asked_for_has_arrived() {
    // Far past the settle budget, and one request after another.
    let (rt, _, _) = play(
        "(async () => { await fetch('/8000'); say('first'); await fetch('/9000'); say('second'); })();",
        1_000,
    );
    assert_eq!(text_of(&rt, "out"), "first, second");
}

#[test]
fn a_timeout_shorter_than_the_connection_gives_the_request_up() {
    let (rt, _, r) = play(
        "const c = new AbortController(); setTimeout(() => c.abort(), 1000);
         fetch('/5000', { signal: c.signal }).then(() => say('arrived'), (e) => say(e.name));
         fetch('/5000', { signal: AbortSignal.timeout(2000) }).then(() => say('arrived'), (e) => say(e.name));
         fetch('/500', { signal: AbortSignal.timeout(2000) }).then((r) => r.text()).then(say, (e) => say(e.name));
         const x = new XMLHttpRequest(); x.open('GET', '/5000'); x.timeout = 3000;
         x.ontimeout = () => say('xhr timeout ' + x.status); x.onload = () => say('xhr arrived'); x.send();
         const y = new XMLHttpRequest(); y.open('GET', '/600'); y.timeout = 3000;
         y.ontimeout = () => say('late timeout'); y.onload = () => say('xhr ' + y.responseText); y.send();",
        6_000,
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(
        text_of(&rt, "out"),
        "/500, xhr /600, AbortError, TimeoutError, xhr timeout 0"
    );
}

#[test]
fn a_module_that_waits_at_its_top_level_finishes() {
    let mut net = Slow::default();
    let mut rt = start(
        "<p id=out></p><script type=module>const r = await fetch('/4000'); document.getElementById('out').textContent = await r.text();</script>",
    );
    let r = rt.run_page_scripts(&mut net);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "out"), "/4000");
}

#[test]
fn a_connection_that_goes_takes_what_was_on_its_way() {
    let mut net = Slow::default();
    let mut rt = start(
        "<p id=out></p><script>fetch('/900000').then(() => { document.getElementById('out').textContent = 'arrived'; }, (e) => { document.getElementById('out').textContent = e.message; });</script>",
    );
    rt.run_page_scripts(&mut net);
    rt.settle(1_000, &mut net);
    assert_eq!(text_of(&rt, "out"), "", "still on its way");
    assert!(rt.timers_pending());
    rt.set_online(false, &mut net);
    assert_eq!(text_of(&rt, "out"), "the run is offline");
    assert!(!rt.timers_pending());
}

#[test]
fn a_request_given_up_is_not_waited_for_or_counted() {
    let (mut rt, mut net, _) = play(
        "const c = new AbortController(); fetch('/30000', { signal: c.signal }).catch(() => say('gave up'));
         setTimeout(() => { c.abort(); say('shown'); setTimeout(() => say('gone'), 5000); }, 500);",
        1_000,
    );
    // The toast is still up when the page has settled.
    assert_eq!(text_of(&rt, "out"), "shown, gave up");
    let r = rt.advance(60_000, &mut net);
    assert_eq!(r.messages, 0);
}

#[test]
fn a_request_reused_shows_only_the_newest_answer() {
    for script in [
        "x.open('GET', '/900'); x.send(); x.open('GET', '/300'); x.send();",
        "x.open('GET', '/0'); x.send(); x.open('GET', '/300'); x.send();",
    ] {
        let (rt, _, r) = play(
            &format!(
                "const x = new XMLHttpRequest(); x.onload = () => say(x.responseText);\n{script}"
            ),
            2_000,
        );
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(text_of(&rt, "out"), "/300", "{script}");
    }
}
