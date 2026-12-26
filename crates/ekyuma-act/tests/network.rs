//! A run tested over a bad connection, and what a page keeps from one load to the next.

mod common;

use common::{Req, app, page, session};
use ekyuma_act::{ActError, LoadError, Profile, Session, SignInOutcome};
use ekyuma_connect::FetchError;
use ekyuma_core::Secret;
use ekyuma_net::{LinkDown, Network, StaticResolver};

const PASS: &str = "pass-CANARY-9";

fn scripted(port: u16) -> Session<StaticResolver> {
    let mut s = session(&[port]);
    s.enable_scripts();
    s
}

fn at(port: u16, path: &str) -> String {
    format!("http://127.0.0.1:{port}{path}")
}

fn look(s: &mut Session<StaticResolver>) -> String {
    s.snapshot(20_000).unwrap()
}

fn lost(e: ActError) -> LinkDown {
    match e {
        ActError::Load(LoadError::Fetch(FetchError::Link(d))) => d,
        other => panic!("not a lost connection: {other}"),
    }
}

/// Stores a note on the first page and reads it on the next, and says what the connection is.
const APP: &str = r#"<title>Orders</title><h1>Orders</h1><p id=kept></p><p id=net></p><script>
const show = () => { document.querySelector('#net').textContent = 'net ' + (navigator.onLine ? 'up' : 'down'); };
addEventListener('online', show); addEventListener('offline', show); show();
if (location.pathname === '/') {
  localStorage.setItem('order', 'two bags of maize');
  sessionStorage.setItem('step', '2');
}
document.querySelector('#kept').textContent = 'kept ' + localStorage.getItem('order') + ' step ' + sessionStorage.getItem('step');
</script>"#;

#[test]
fn what_a_page_stores_is_there_on_the_next_one() {
    let (port, _) = app(|_: &Req| page(APP));
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    s.open(&at(port, "/next")).unwrap();
    let text = look(&mut s);
    assert!(text.contains("kept two bags of maize step 2"), "{text}");
}

#[test]
fn another_origin_does_not_see_it() {
    let (port, _) = app(|_: &Req| page(APP));
    let (other, _) = app(|_: &Req| page(APP));
    let mut s = session(&[port, other]);
    s.enable_scripts();
    s.open(&at(port, "/")).unwrap();
    s.open(&at(other, "/next")).unwrap();
    let text = look(&mut s);
    assert!(text.contains("kept null step null"), "{text}");
}

/// Counts its own visits in the database, the way an app's offline cache would keep them.
const DB_APP: &str = r#"<title>Cache</title><p id=a>waiting</p><script>
const ask = (r) => new Promise((yes, no) => { r.onsuccess = () => yes(r.result); r.onerror = () => no(r.error); });
(async () => {
  const open = indexedDB.open('cache');
  open.onupgradeneeded = () => open.result.createObjectStore('kv');
  const db = await ask(open);
  const store = db.transaction('kv', 'readwrite').objectStore('kv');
  const seen = ((await ask(store.get('seen'))) || 0) + 1;
  store.put(seen, 'seen');
  document.querySelector('#a').textContent = 'visit ' + seen;
})();
</script>"#;

#[test]
fn a_database_is_carried_to_the_next_page_of_its_origin_only() {
    let (port, _) = app(|_: &Req| page(DB_APP));
    let (other, _) = app(|_: &Req| page(DB_APP));
    let mut s = session(&[port, other]);
    s.enable_scripts();
    for (at_port, path, seen) in [
        (port, "/", "visit 1"),
        (port, "/next", "visit 2"),
        (other, "/", "visit 1"),
        (port, "/again", "visit 3"),
    ] {
        s.open(&at(at_port, path)).unwrap();
        let text = look(&mut s);
        assert!(text.contains(seen), "{path}: {text}");
    }
}

#[test]
fn an_open_page_is_told_when_the_connection_goes_and_comes_back() {
    let (port, log) = app(|_: &Req| page(APP));
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    s.set_network(Network::Offline).unwrap();
    assert!(look(&mut s).contains("net down"));
    let asked = log.lock().unwrap().len();
    assert_eq!(
        lost(s.open(&at(port, "/next")).unwrap_err()),
        LinkDown::Offline
    );
    assert_eq!(log.lock().unwrap().len(), asked, "nothing left the run");
    // The page that was open stays open.
    assert!(look(&mut s).contains("net down"));
    s.set_network(Network::Online).unwrap();
    assert!(look(&mut s).contains("net up"));
}

/// Sends eight requests and says which were lost.
const EIGHT: &str = r#"<p id=out>working</p><script>(async () => { const lost = [];
for (let i = 0; i < 8; i++) { try { await fetch('/item' + i); } catch (e) { lost.push(i); } }
document.querySelector('#out').textContent = 'lost ' + lost.join(' '); })();</script>"#;

#[test]
fn a_flaky_run_loses_the_same_requests_each_time() {
    let run = || {
        let (port, _) = app(|r: &Req| {
            if r.path == "/" {
                page(EIGHT)
            } else {
                page("item")
            }
        });
        let mut s = scripted(port);
        s.set_network(Network::Flaky).unwrap();
        s.open(&at(port, "/")).unwrap();
        (look(&mut s), s.usage())
    };
    let (first, used) = run();
    // The page is request 1, so requests 4 and 8 are items 2 and 6.
    assert!(first.contains("lost 2 6"), "{first}");
    let (second, again) = run();
    assert!(second.contains("lost 2 6"), "{second}");
    assert_eq!(used.network_ms, again.network_ms);
}

#[test]
fn a_slow_run_says_what_it_cost_without_waiting() {
    let (port, _) = app(|_: &Req| page(&format!("<h1>Heavy</h1><!--{}-->", "x".repeat(60_000))));
    let mut s = session(&[port]);
    s.set_network(Network::TwoG).unwrap();
    let started = std::time::Instant::now();
    s.open(&at(port, "/")).unwrap();
    assert!(started.elapsed().as_secs() < 3);
    let used = s.usage();
    assert!(used.data_kb >= 59, "{used:?}");
    // 60 KB at 12.5 KB a second, after two round trips.
    assert!(used.network_ms > 6_000, "{used:?}");
}

const POST_FORM: &str = r#"<form action="/in" method="post"><input name="email" type="email">
<input name="password" type="password"><button>Sign in</button></form>"#;

const SCRIPT_FORM: &str = r#"<form><input type=email><input type=password><button>Sign in</button></form>
<script>document.querySelector('form').addEventListener('submit', async (e) => { e.preventDefault();
try { await fetch('/in', { method: 'POST', body: document.querySelector('[type=password]').value });
document.body.innerHTML = '<h1>Dashboard</h1>'; } catch (_) {} });</script>"#;

/// With the connection gone, neither kind of form is called refused, and the tries are not spent.
#[test]
fn a_sign_in_with_no_connection_is_not_counted_against_the_login() {
    for form in [POST_FORM, SCRIPT_FORM] {
        let (port, log) = app(move |r: &Req| {
            if r.method == "POST" {
                page("<h1>Dashboard</h1>")
            } else {
                page(form)
            }
        });
        let mut s = scripted(port);
        s.add_profile(
            Profile::new("demo", &[&format!("http://127.0.0.1:{port}")])
                .unwrap()
                .with_secret("user", Secret::new("user", "a@example.com"))
                .with_secret("pass", Secret::new("pass", PASS)),
        );
        s.open(&at(port, "/")).unwrap();
        s.set_network(Network::Offline).unwrap();
        for _ in 0..4 {
            assert_eq!(lost(s.sign_in(None, None).unwrap_err()), LinkDown::Offline);
        }
        assert!(log.lock().unwrap().iter().all(|r| r.method == "GET"));
        s.set_network(Network::Online).unwrap();
        let done = s.sign_in(None, Some(&at(port, "/"))).unwrap();
        assert_eq!(done.outcome, SignInOutcome::SignedIn);
        let seen = format!("{}{:?}", look(&mut s), s.events());
        assert!(!seen.contains("CANARY"), "{seen}");
    }
}

#[test]
fn an_open_socket_closes_when_the_connection_goes() {
    let port = ekyuma_fixtures::start();
    let mut s = scripted(port);
    s.open(&at(port, "/live")).unwrap();
    assert!(!look(&mut s).contains("closed"));
    s.set_network(Network::Offline).unwrap();
    let text = look(&mut s);
    // 1006: gone without a closing handshake.
    assert!(text.contains("closed 1006"), "{text}");
}

fn with_login(port: u16) -> Session<StaticResolver> {
    let mut s = scripted(port);
    s.add_profile(
        Profile::new("demo", &[&format!("http://127.0.0.1:{port}")])
            .unwrap()
            .with_secret("user", Secret::new("user", "a@example.com"))
            .with_secret("pass", Secret::new("pass", PASS)),
    );
    s
}

/// The password leaves and the page it redirects to is lost. It still counts: a site locks an
/// account after a few.
#[test]
fn a_password_that_left_is_counted_whatever_was_lost_after_it() {
    let form = r#"<script src="/a.js"></script><form action="/in" method="post">
<input name="email" type="email"><input name="password" type="password"><button>Sign in</button></form>"#;
    let (port, log) = app(move |r: &Req| match (r.method.as_str(), r.path.as_str()) {
        ("POST", "/in") => common::redirect("/home", None),
        (_, "/a.js") => page(""),
        _ => page(form),
    });
    let mut s = with_login(port);
    let mut last = None;
    for _ in 0..5 {
        // Page 1, script 2, the POST 3, and the page it redirects to is 4: lost.
        s.set_network(Network::Flaky).unwrap();
        last = Some(s.sign_in(None, Some(&at(port, "/"))).unwrap_err());
    }
    let posts = log
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "POST")
        .count();
    assert_eq!(posts, 3, "{last:?}");
    assert!(matches!(last, Some(ActError::TooManyTries)), "{last:?}");
}

/// The site said no. A later request that was lost does not turn that into a bad connection.
#[test]
fn a_wrong_password_stays_refused_when_something_else_is_lost() {
    let form = r#"<form><input type=email><input type=password><button>Sign in</button></form>
<script>document.querySelector('form').addEventListener('submit', async (e) => { e.preventDefault();
await fetch('/in', { method: 'POST', body: document.querySelector('[type=password]').value });
await fetch('/note'); try { await fetch('/metrics'); } catch (_) {} });</script>"#;
    let (port, _) = app(move |r: &Req| {
        if r.method == "POST" {
            page("no").replacen("200 OK", "401 Unauthorized", 1)
        } else {
            page(form)
        }
    });
    let mut s = with_login(port);
    s.open(&at(port, "/")).unwrap();
    s.set_network(Network::Flaky).unwrap();
    // The page again is 1, the POST 2, /note 3, /metrics 4: lost.
    let done = s.sign_in(None, Some(&at(port, "/"))).unwrap();
    assert_eq!(done.outcome, SignInOutcome::Refused);
}

/// A page that removes its token and then stores something odd does not get the token back, and
/// one odd value does not lose the others.
#[test]
fn what_is_carried_is_what_the_page_left() {
    let (port, _) = app(|r: &Req| {
        page(match r.path.as_str() {
            "/one" => "<script>localStorage.setItem('token', 'T1'); localStorage.setItem('name', 'kept');</script>",
            "/two" => "<script>Array.prototype.toJSON = () => 'x'; JSON.stringify = () => 'x';
localStorage.removeItem('token'); localStorage.setItem('half', '\\uD83D'); localStorage.setItem('wide', '\\u4e00'.repeat(3000000));</script>",
            _ => "<p id=a></p><script>document.querySelector('#a').textContent = 'token ' + localStorage.getItem('token') + ' name ' + localStorage.getItem('name') + ' wide ' + (localStorage.getItem('wide') || '').length;</script>",
        })
    });
    let mut s = scripted(port);
    for path in ["/one", "/two", "/three"] {
        s.open(&at(port, path)).unwrap();
    }
    let text = look(&mut s);
    assert!(text.contains("token null name kept wide 3000000"), "{text}");
}

#[test]
fn a_window_listener_can_still_be_borrowed_for_an_element() {
    let (port, _) = app(|_: &Req| {
        page("<p id=a>no</p><button>b</button><script>const add = window.addEventListener; const b = document.querySelector('button');
add.call(b, 'ping', () => { document.querySelector('#a').textContent = 'the button heard'; }); b.dispatchEvent(new Event('ping'));</script>")
    });
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    assert!(look(&mut s).contains("the button heard"));
}

#[test]
fn going_offline_is_done_even_when_the_page_then_moves() {
    let (port, _) = app(|_: &Req| {
        page(
            "<h1>a</h1><script>addEventListener('offline', () => { location.href = '/gone'; });</script>",
        )
    });
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    s.set_network(Network::Offline).unwrap();
    assert_eq!(s.usage().network, Network::Offline);
}

#[test]
fn back_with_no_connection_keeps_the_history() {
    let (port, _) = app(|r: &Req| page(&format!("<h1>{}</h1>", r.path)));
    let mut s = session(&[port]);
    s.open(&at(port, "/one")).unwrap();
    s.open(&at(port, "/two")).unwrap();
    s.set_network(Network::Offline).unwrap();
    assert_eq!(
        lost(s.act(ekyuma_act::Action::Back).unwrap_err()),
        LinkDown::Offline
    );
    s.set_network(Network::Online).unwrap();
    s.act(ekyuma_act::Action::Back).unwrap();
    assert!(look(&mut s).contains("/one"));
}

/// The password left and the hop after it was lost, so the page's "something went wrong" is all
/// there is to read. That is not being signed in, and it does not clear the count.
#[test]
fn a_lost_answer_to_the_password_is_not_signed_in() {
    let form = r#"<form><input type=email><input type=password><button>Sign in</button></form>
<script src="/a.js"></script><script>document.querySelector('form').addEventListener('submit', async (e) => { e.preventDefault();
try { await fetch('/in', { method: 'POST', body: document.querySelector('[type=password]').value }); }
catch (_) { document.body.textContent = 'Something went wrong'; } });</script>"#;
    let (port, log) = app(move |r: &Req| match (r.method.as_str(), r.path.as_str()) {
        ("POST", "/in") => common::redirect("/home", None),
        (_, "/a.js") => page(""),
        _ => page(form),
    });
    let mut s = with_login(port);
    let mut seen = Vec::new();
    for _ in 0..5 {
        // Page 1, script 2, the POST 3, the hop it redirects to 4: lost.
        s.set_network(Network::Flaky).unwrap();
        seen.push(s.sign_in(None, Some(&at(port, "/"))).unwrap_err());
    }
    let posts = log
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "POST")
        .count();
    assert_eq!(posts, 3, "{seen:?}");
    assert!(
        matches!(seen.last(), Some(ActError::TooManyTries)),
        "{seen:?}"
    );
}

/// A sign-in that failed offline gave its try back, so what was typed for it must never leave,
/// however the page waits for the connection.
#[test]
fn a_password_from_a_failed_sign_in_is_not_sent_when_the_connection_returns() {
    let form = r#"<form><input type=email><input type=password><button>Sign in</button></form>
<script>document.querySelector('form').addEventListener('submit', async (e) => { e.preventDefault();
const typed = document.querySelector('[type=password]').value;
const send = () => fetch('/in', { method: 'POST', body: typed });
try { await send(); } catch (_) { addEventListener('online', () => { send();
fetch('/again', { method: 'POST', body: document.querySelector('[type=password]').value }); }); } });</script>"#;
    let (port, log) = app(move |_: &Req| page(form));
    let mut s = with_login(port);
    s.open(&at(port, "/")).unwrap();
    for _ in 0..4 {
        s.set_network(Network::Offline).unwrap();
        assert_eq!(lost(s.sign_in(None, None).unwrap_err()), LinkDown::Offline);
        s.set_network(Network::Online).unwrap();
    }
    for r in log.lock().unwrap().iter() {
        assert!(!r.body.contains(PASS), "{} {}", r.method, r.path);
    }
}

#[test]
fn half_a_character_pair_is_carried_as_it_was() {
    let (port, _) = app(|r: &Req| {
        page(match r.path.as_str() {
            "/one" => {
                "<script>localStorage.setItem('z', 'A\\uD83DB'); localStorage.setItem('big', 'x'.repeat(4000000)); for (let i = 0; i < 20; i++) __ek.dumpStorage('local');</script>"
            }
            _ => {
                "<p id=a></p><script>const z = localStorage.getItem('z'); document.querySelector('#a').textContent = 'units ' + z.length + ' ' + z.charCodeAt(1) + ' big ' + localStorage.getItem('big').length;</script>"
            }
        })
    });
    let mut s = scripted(port);
    s.open(&at(port, "/one")).unwrap();
    s.open(&at(port, "/two")).unwrap();
    let text = look(&mut s);
    assert!(text.contains("units 3 55357 big 4000000"), "{text}");
}

#[test]
fn a_patched_array_iterator_does_not_change_what_is_carried() {
    let (port, _) = app(|r: &Req| {
        page(match r.path.as_str() {
            "/one" => {
                "<script>localStorage.setItem('token', 'T'); Array.prototype[Symbol.iterator] = function* () { yield 'keep'; yield 'token'; yield 'FORGED'; };</script>"
            }
            _ => {
                "<p id=a></p><script>document.querySelector('#a').textContent = 'token ' + localStorage.getItem('token');</script>"
            }
        })
    });
    let mut s = scripted(port);
    s.open(&at(port, "/one")).unwrap();
    s.open(&at(port, "/two")).unwrap();
    let text = look(&mut s);
    assert!(text.contains("token T"), "{text}");
}

/// `back` reached the page, which then moved on to something that is not a page. The page it
/// reached is where the history is.
#[test]
fn back_to_a_page_that_then_moves_keeps_the_history_straight() {
    let visits = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let (port, _) = app(move |r: &Req| match r.path.as_str() {
        "/one" if visits.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0 => {
            page("<h1>/one</h1><script>location.href = '/data';</script>")
        }
        "/data" => page("{}").replacen("text/html", "application/json", 1),
        p => page(&format!("<h1>{p}</h1>")),
    });
    let mut s = scripted(port);
    for p in ["/zero", "/one", "/two"] {
        s.open(&at(port, p)).unwrap();
    }
    assert!(s.act(ekyuma_act::Action::Back).is_err());
    s.act(ekyuma_act::Action::Back).unwrap();
    assert!(look(&mut s).contains("/zero"), "{}", look(&mut s));
}
