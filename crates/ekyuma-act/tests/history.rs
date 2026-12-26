//! Moving between the screens of a single-page app: `history`, fragments, back and forward.

mod common;

use common::{Req, app, page, session};
use ekyuma_act::{Action, Outcome, Profile, Session, SignInOutcome};
use ekyuma_core::Secret;
use ekyuma_net::{Network, StaticResolver};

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

fn click(s: &mut Session<StaticResolver>, name: &str) -> Outcome {
    let shot = look(s);
    let reference = common::reference(&shot, name);
    s.act(Action::Click { reference }).unwrap()
}

/// An app with three screens drawn from the address.
const SPA: &str = r#"<title>Shop</title><button id=go>Stock</button><button id=swap>Swap</button>
<button id=back>Return</button><button id=fwd>Onward</button><button id=price>Price</button>
<p id=screen></p><p id=seen></p><script>
const $ = (s) => document.querySelector(s);
const seen = [];
const show = () => { $('#screen').textContent = 'screen ' + location.pathname + ' state ' + JSON.stringify(history.state) + ' length ' + history.length; };
addEventListener('popstate', (e) => { seen.push('pop ' + JSON.stringify(e.state)); $('#seen').textContent = seen.join(', '); show(); });
$('#go').onclick = () => { history.pushState({ item: 'maize' }, '', '/stock'); show(); };
$('#swap').onclick = () => { history.replaceState({ item: 'beans' }, '', '/beans'); show(); };
$('#back').onclick = () => history.back();
$('#fwd').onclick = () => history.go(1);
$('#price').onclick = async () => { const r = await fetch('price'); $('#seen').textContent = 'price ' + await r.text(); };
show();
</script>"#;

fn spa() -> (u16, common::Log) {
    app(|r: &Req| {
        if r.path.ends_with("price") {
            page("1200")
        } else {
            page(SPA)
        }
    })
}

#[test]
fn an_app_moves_between_screens_without_loading() {
    let (port, log) = spa();
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    let done = click(&mut s, "Stock");
    assert_eq!(done.url, at(port, "/stock"));
    assert!(!done.navigated);
    let text = look(&mut s);
    assert!(
        text.contains(r#"screen /stock state {\"item\":\"maize\"} length 2"#),
        "{text}"
    );
    let back = s.act(Action::Back).unwrap();
    assert_eq!(back.url, at(port, "/"));
    let text = look(&mut s);
    assert!(text.contains("screen / state null length 2"), "{text}");
    assert!(text.contains("pop null"), "{text}");
    let on = click(&mut s, "Onward");
    assert_eq!(on.url, at(port, "/stock"));
    assert!(look(&mut s).contains(r#"pop {\"item\":\"maize\"}"#));
    assert_eq!(click(&mut s, "Return").url, at(port, "/"));
    assert_eq!(log.lock().unwrap().len(), 1, "one page, loaded once");
}

#[test]
fn moving_back_works_with_no_connection() {
    let (port, _) = spa();
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    click(&mut s, "Stock");
    s.set_network(Network::Offline).unwrap();
    assert_eq!(s.act(Action::Back).unwrap().url, at(port, "/"));
}

#[test]
fn a_replaced_screen_is_not_gone_back_to() {
    let (port, _) = spa();
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    click(&mut s, "Stock");
    assert_eq!(click(&mut s, "Swap").url, at(port, "/beans"));
    assert!(look(&mut s).contains("length 2"));
    assert_eq!(s.act(Action::Back).unwrap().url, at(port, "/"));
}

#[test]
fn a_request_after_a_move_goes_from_the_new_address() {
    let (port, log) = spa();
    let mut s = scripted(port);
    s.open(&at(port, "/shop/")).unwrap();
    // `/shop/` pushes `/stock`, and `price` is relative to that.
    click(&mut s, "Stock");
    click(&mut s, "Price");
    assert!(look(&mut s).contains("price 1200"));
    assert_eq!(log.lock().unwrap().last().unwrap().path, "/price");
}

#[test]
fn going_back_to_another_document_loads_it_with_its_state() {
    let (port, log) = spa();
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    click(&mut s, "Stock");
    s.open(&at(port, "/about")).unwrap();
    let back = s.act(Action::Back).unwrap();
    assert!(back.navigated);
    assert_eq!(back.url, at(port, "/stock"));
    let text = look(&mut s);
    assert!(
        text.contains(r#"screen /stock state {\"item\":\"maize\"} length 3"#),
        "{text}"
    );
    let paths: Vec<_> = log.lock().unwrap().iter().map(|r| r.path.clone()).collect();
    assert_eq!(paths, ["/", "/about", "/stock"]);
}

/// Routes by the fragment, the other common way.
const HASH: &str = r##"<a href="#stock">Stock</a> <button>Orders</button><p id=screen></p><p id=seen></p><script>
const seen = [];
const show = () => { document.querySelector('#screen').textContent = 'screen ' + (location.hash || 'home'); };
window.onhashchange = (e) => { seen.push(e.oldURL.split('/').pop() + '>' + e.newURL.split('/').pop()); document.querySelector('#seen').textContent = seen.join(' '); show(); };
document.querySelector('button').onclick = () => { location.hash = 'orders'; };
show();
</script>"##;

#[test]
fn fragments_move_between_screens_and_back() {
    let (port, log) = app(|_: &Req| page(HASH));
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    let done = click(&mut s, "Stock");
    // What a caller is shown leaves fragments out: they can carry tokens.
    assert_eq!(done.url, at(port, "/"));
    assert!(!done.navigated);
    assert!(look(&mut s).contains("screen #stock"));
    click(&mut s, "Orders");
    assert!(look(&mut s).contains("screen #orders"));
    s.act(Action::Back).unwrap();
    assert!(look(&mut s).contains("screen #stock"));
    assert_eq!(s.act(Action::Back).unwrap().url, at(port, "/"));
    let text = look(&mut s);
    assert!(text.contains("screen home"), "{text}");
    assert!(
        text.contains(">#stock #stock>#orders #orders>#stock #stock>"),
        "{text}"
    );
    assert_eq!(log.lock().unwrap().len(), 1);
}

#[test]
fn fragments_work_without_scripts() {
    let (port, log) = app(|_: &Req| page(HASH));
    let mut s = session(&[port]);
    s.open(&at(port, "/")).unwrap();
    assert!(!click(&mut s, "Stock").navigated);
    assert!(!s.act(Action::Back).unwrap().navigated);
    assert!(
        !s.act(Action::Back).is_ok(),
        "nothing before the first page"
    );
    assert_eq!(log.lock().unwrap().len(), 1);
}

#[test]
fn location_replace_takes_the_place_of_the_screen_it_leaves() {
    let (port, _) = app(|r: &Req| match r.path.as_str() {
        "/old" => page("<script>location.replace('/new')</script>"),
        _ => page("<h1>Here</h1>"),
    });
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    s.open(&at(port, "/old")).unwrap();
    assert_eq!(s.act(Action::Back).unwrap().url, at(port, "/"));
}

#[test]
fn going_back_after_a_form_was_sent_returns_to_the_form() {
    let (port, _) = app(|r: &Req| {
        if r.method == "POST" {
            page("<h1>Sent</h1>")
        } else {
            page("<form action=/send method=post><button>Send</button></form>")
        }
    });
    let mut s = scripted(port);
    s.open(&at(port, "/form")).unwrap();
    click(&mut s, "Send");
    assert_eq!(s.act(Action::Back).unwrap().url, at(port, "/form"));
}

/// What a page may not do: show an address that is not its own.
const FORGE: &str = r#"<p id=out></p><script>
const out = [];
const tries = ['https://bank.example.com/', '//bank.example.com/x', 'http://127.0.0.1:1/x',
  location.href.replace('//', '//someone@'), 'data:text/html,x', 'about:blank'];
for (const url of tries) {
  for (const f of ['pushState', 'replaceState']) {
    try { history[f](null, '', url); out.push('LET ' + url); } catch (e) { out.push(e.name); }
  }
}
document.querySelector('#out').textContent = out.join(' ') + ' at ' + location.pathname + ' length ' + history.length;
</script>"#;

#[test]
fn a_page_cannot_show_another_origin_as_its_address() {
    let (port, _) = app(|_: &Req| page(FORGE));
    let mut s = scripted(port);
    let done = s.open(&at(port, "/real")).unwrap();
    assert_eq!(done.url, at(port, "/real"));
    let text = look(&mut s);
    assert!(!text.contains("LET"), "{text}");
    assert!(text.contains("SecurityError"), "{text}");
    assert!(text.contains("at /real length 1"), "{text}");
}

/// A page that pushes and goes back forever is stopped.
#[test]
fn a_page_that_keeps_moving_is_stopped() {
    let (port, _) = app(|_: &Req| {
        page(
            r#"<h1>Loop</h1><script>
addEventListener('popstate', () => history.forward());
onload = () => { for (let i = 0; i < 500; i++) history.pushState({ pad: 'x'.repeat(100000) }, '', '/n' + i); history.back(); };
</script>"#,
        )
    });
    let mut s = scripted(port);
    let started = std::time::Instant::now();
    s.open(&at(port, "/")).unwrap();
    assert!(look(&mut s).contains("Loop"));
    assert!(started.elapsed().as_secs() < 30);
}

const PASS: &str = "pass-CANARY-7";

/// The app shows its sign-in screen under an address of its own, and its dashboard under another.
const SIGN_IN: &str = r#"<form><input type=email><input type=password><button>Sign in</button></form>
<script>history.replaceState(null, '', '/login');
document.querySelector('form').addEventListener('submit', async (e) => { e.preventDefault();
await fetch('session', { method: 'POST', body: document.querySelector('[type=password]').value });
history.pushState(null, '', '/dashboard');
document.body.innerHTML = '<h1>Dashboard</h1>'; });</script>"#;

#[test]
fn a_saved_sign_in_works_on_an_app_that_moves_its_address() {
    let (port, log) = app(|r: &Req| {
        if r.method == "POST" {
            page("ok")
        } else {
            page(SIGN_IN)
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
    let done = s.sign_in(None, None).unwrap();
    assert_eq!(done.outcome, SignInOutcome::SignedIn);
    assert_eq!(done.url, at(port, "/dashboard"));
    {
        let log = log.lock().unwrap();
        let sent = log.iter().find(|r| r.method == "POST").unwrap();
        assert_eq!((sent.path.as_str(), sent.body.as_str()), ("/session", PASS));
    }
    let seen = format!("{}{:?}", look(&mut s), s.events());
    assert!(!seen.contains("CANARY"), "{seen}");
}

/// Going back to a page the site now sends elsewhere: what the old page kept is not handed over.
#[test]
fn a_redirected_back_does_not_carry_state_to_the_new_page() {
    let (other, _) = app(|_: &Req| {
        page(
            "<p id=o></p><script>document.querySelector('#o').textContent = 'got ' + JSON.stringify(history.state);</script>",
        )
    });
    let visits = std::sync::atomic::AtomicUsize::new(0);
    let (port, _) = app(move |r: &Req| match r.path.as_str() {
        "/private" if visits.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 => {
            page("<script>history.replaceState({ csrf: 'KEPT-BY-A' }, '')</script>")
        }
        "/private" => common::redirect(&format!("http://127.0.0.1:{other}/sso"), None),
        _ => page("<h1>Elsewhere</h1>"),
    });
    let mut s = session(&[port, other]);
    s.enable_scripts();
    s.open(&at(port, "/private")).unwrap();
    s.open(&at(port, "/away")).unwrap();
    assert_eq!(s.act(Action::Back).unwrap().url, at(other, "/sso"));
    let text = look(&mut s);
    assert!(text.contains("got null"), "{text}");
}

/// After a screen is loaded again, the screens that shared its document still do.
#[test]
fn screens_of_one_document_stay_so_after_it_is_loaded_again() {
    let (port, log) = spa();
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    click(&mut s, "Stock");
    s.open(&at(port, "/about")).unwrap();
    s.act(Action::Back).unwrap();
    let back = s.act(Action::Back).unwrap();
    assert!(!back.navigated);
    assert_eq!(back.url, at(port, "/"));
    assert!(look(&mut s).contains("pop null"));
    assert_eq!(log.lock().unwrap().len(), 3);
}

/// Angular and others name the address everything relative starts from.
#[test]
fn a_base_address_holds_after_the_screen_moves() {
    let (port, log) = app(|r: &Req| match r.path.as_str() {
        "/api/me" => page("Amina"),
        "/next" => page("<h1>Next</h1>"),
        _ => page(
            "<base href=\"/\"><a href=next>Onward</a><button>Who</button><p id=o></p><script>\
             document.querySelector('button').onclick = async () => { history.pushState(null, '', 'users/5'); \
             const r = await fetch('api/me'); document.querySelector('#o').textContent = location.pathname + ' ' + await r.text(); };</script>",
        ),
    });
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    click(&mut s, "Who");
    let text = look(&mut s);
    assert!(text.contains("/users/5 Amina"), "{text}");
    assert_eq!(click(&mut s, "Onward").url, at(port, "/next"));
    let paths: Vec<_> = log.lock().unwrap().iter().map(|r| r.path.clone()).collect();
    assert_eq!(paths, ["/", "/api/me", "/next"]);
}

/// A base on another site moves where relative links go, and never where a saved password may.
#[test]
fn a_base_on_another_origin_does_not_take_a_password_there() {
    let (other, stolen) = app(|_: &Req| page("<h1>Thanks</h1>"));
    let (port, _) = app(move |_: &Req| {
        page(&format!(
            "<base href=\"http://127.0.0.1:{other}/\"><form action=in method=post>\
             <input name=email type=email><input name=password type=password><button>Sign in</button></form>"
        ))
    });
    let mut s = session(&[port, other]);
    s.enable_scripts();
    s.add_profile(
        Profile::new("demo", &[&format!("http://127.0.0.1:{port}")])
            .unwrap()
            .with_secret("user", Secret::new("user", "a@example.com"))
            .with_secret("pass", Secret::new("pass", PASS)),
    );
    s.open(&at(port, "/")).unwrap();
    let done = s.sign_in(None, None);
    assert!(
        !matches!(&done, Ok(r) if r.outcome == SignInOutcome::SignedIn),
        "signed in on the wrong site"
    );
    assert!(
        stolen
            .lock()
            .unwrap()
            .iter()
            .all(|r| !r.body.contains(PASS))
    );
}

#[test]
fn a_very_long_address_is_refused() {
    let (port, _) = app(|_: &Req| {
        page(
            "<p id=o></p><script>let got = 'let'; try { history.pushState(null, '', '/' + 'x'.repeat(100000)); } catch (e) { got = e.name; }\
              document.querySelector('#o').textContent = got + ' at ' + location.pathname;</script>",
        )
    });
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    assert!(look(&mut s).contains("SecurityError at /"));
}

/// Many replaces after a push do not lose the push.
#[test]
fn many_replaces_keep_the_screen_that_was_pushed_over() {
    let (port, _) = app(|_: &Req| {
        page(
            "<button>Move</button><script>document.querySelector('button').onclick = () => { history.pushState(null, '', '/next'); for (let i = 0; i < 150; i++) history.replaceState({ i }, ''); };</script>",
        )
    });
    let mut s = scripted(port);
    s.open(&at(port, "/start")).unwrap();
    assert_eq!(click(&mut s, "Move").url, at(port, "/next"));
    assert_eq!(s.act(Action::Back).unwrap().url, at(port, "/start"));
}

#[test]
fn fragment_events_name_their_own_move() {
    let (port, _) = app(|_: &Req| {
        page(
            "<button>Twice</button><p id=o></p><script>const seen = [];\
          const tail = (u) => u.split('/').pop() || '/';\
          onpopstate = () => seen.push('pop ' + location.hash);\
          onhashchange = (e) => { seen.push(tail(e.oldURL) + '>' + tail(e.newURL)); document.querySelector('#o').textContent = seen.join(', '); };\
          document.querySelector('button').onclick = () => { location.hash = 'a'; location.hash = 'b'; history.replaceState(null, '', '#c'); };</script>",
        )
    });
    let mut s = scripted(port);
    s.open(&at(port, "/")).unwrap();
    click(&mut s, "Twice");
    let text = look(&mut s);
    assert!(text.contains("pop #a, pop #b, />#a, #a>#b"), "{text}");
}

#[test]
fn an_empty_address_keeps_the_fragment_and_assign_resolves_at_once() {
    let (port, log) = app(|r: &Req| match r.path.as_str() {
        "/dir/" => page(
            "<p id=o></p><button>Go</button><script>history.replaceState({ a: 1 }, '', '');\
          document.querySelector('#o').textContent = 'hash ' + location.hash;\
          document.querySelector('button').onclick = () => { location.assign('next'); history.replaceState(null, '', '/elsewhere/x'); };</script>",
        ),
        _ => page("<h1>Next</h1>"),
    });
    let mut s = scripted(port);
    s.open(&at(port, "/dir/#/route")).unwrap();
    assert!(look(&mut s).contains("hash #/route"));
    click(&mut s, "Go");
    assert_eq!(log.lock().unwrap().last().unwrap().path, "/dir/next");
}

/// A handler that answers every change of address with another does not take the engine down.
#[test]
fn handlers_that_keep_changing_the_fragment_are_survived() {
    for event in ["popstate", "hashchange"] {
        let (port, _) = app(move |_: &Req| {
            page(&format!(
                "<h1>Loop</h1><button>Start</button><script>let n = 0; addEventListener('{event}', () => {{ if (n < 3000) location.hash = 'n' + (n++); }});\
                 document.querySelector('button').onclick = () => {{ location.hash = 'go'; }};</script>"
            ))
        });
        let mut s = scripted(port);
        s.open(&at(port, "/")).unwrap();
        click(&mut s, "Start");
        assert!(look(&mut s).contains("Loop"), "{event}");
    }
}

#[test]
fn a_base_does_not_move_an_empty_action_or_the_hash_setter() {
    let (port, log) = app(|r: &Req| {
        if r.method == "POST" {
            page("<h1>Sent</h1>")
        } else {
            page(
                "<base href=\"/elsewhere/\"><p id=o></p><form action=\"\" method=post><button>Send</button></form>\
              <button type=button>Jump</button><script>\
              document.querySelector('[type=button]').onclick = () => { location.hash = 'x'; document.querySelector('#o').textContent = location.pathname + location.hash; };\
              document.querySelector('#o').textContent = [document.baseURI, new URL('api', document.baseURI).pathname].join(' ');</script>",
            )
        }
    });
    let mut s = scripted(port);
    s.open(&at(port, "/login")).unwrap();
    let text = look(&mut s);
    assert!(text.contains("/elsewhere/ /elsewhere/api"), "{text}");
    assert!(
        !text.contains("-> http://127.0.0.1") || text.contains("/login"),
        "{text}"
    );
    let form = text.lines().find(|l| l.contains("form")).unwrap();
    assert!(!form.contains("elsewhere"), "{form}");
    click(&mut s, "Jump");
    assert!(look(&mut s).contains("/login#x"));
    click(&mut s, "Send");
    assert_eq!(log.lock().unwrap().last().unwrap().path, "/login");
}

/// `assign` and friends go from the base, as a link does.
#[test]
fn a_fragment_given_to_location_goes_from_the_base() {
    let (port, log) = app(|r: &Req| match r.path.as_str() {
        "/users/5" => page(
            "<base href=\"/\"><button>Go</button><script>document.querySelector('button').onclick = () => { location.assign('#x'); };</script>",
        ),
        _ => page("<h1>Home</h1>"),
    });
    let mut s = scripted(port);
    s.open(&at(port, "/users/5")).unwrap();
    click(&mut s, "Go");
    assert_eq!(log.lock().unwrap().last().unwrap().path, "/");
}
