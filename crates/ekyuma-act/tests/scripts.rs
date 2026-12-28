//! Scripts on: pages that change themselves, answer clicks and typing, and load more scripts.

mod common;

use common::{Req, app, page, reference, session};
use ekyuma_act::{Action, Profile, Session};
use ekyuma_core::{Event, Secret};
use ekyuma_net::StaticResolver;

const APP: &str = r#"<title>App</title><h1>Counter</h1>
<p id=count>Count: 0</p><button id=inc>Add one</button>
<label>Name <input id=name></label><p id=hello></p>
<label>Password <input id=pw type=password></label>
<button id=go>Say hello</button>
<a id=next href="/two">Two</a>
<script>
  let n = 0;
  document.getElementById('inc').addEventListener('click', () => { n++; document.getElementById('count').textContent = 'Count: ' + n; });
  document.getElementById('name').addEventListener('input', (e) => { document.getElementById('hello').textContent = 'Typing: ' + e.target.value; });
  document.getElementById('go').addEventListener('click', () => {
    const pw = document.getElementById('pw').value;
    document.getElementById('hello').textContent = 'Hello ' + document.getElementById('name').value + ' pw-length=' + pw.length;
    console.log('said hello');
  });
  setTimeout(() => { const p = document.createElement('p'); p.textContent = 'Loaded later'; document.body.appendChild(p); }, 500);
</script>
<script src="/app.js"></script>
<script src="http://192.0.2.1/other.js"></script>"#;

fn js(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/javascript\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn scripted_app() -> (u16, common::Log) {
    app(|r: &Req| match r.path.as_str() {
        "/app.js" => js("document.title = 'App (script ran)';"),
        "/two" => page("<title>Two</title><h1>Two</h1>"),
        _ => page(APP),
    })
}

fn scripted_session(port: u16) -> Session<StaticResolver> {
    let mut s = session(&[port]);
    s.enable_scripts();
    s
}

fn click(s: &mut Session<StaticResolver>, needle: &str) {
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Click {
        reference: reference(&snap, needle),
    })
    .unwrap();
}

#[test]
fn scripts_are_off_unless_asked() {
    let (port, _) = scripted_app();
    let mut s = session(&[port]);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    assert!(snap.contains("Count: 0"), "{snap}");
    assert!(!snap.contains("Loaded later"));
    assert!(
        s.events()
            .events()
            .iter()
            .all(|e| !matches!(e, Event::Console { .. }))
    );
}

#[test]
fn a_page_settles_after_load_and_loads_its_scripts_through_the_door() {
    let (port, log) = scripted_app();
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    assert!(snap.contains("Loaded later"), "{snap}");
    assert!(snap.contains("App (script ran)"), "{snap}");
    assert!(log.lock().unwrap().iter().any(|r| r.path == "/app.js"));
    // The cross-origin script was refused by the door, and the refusal is in the log.
    let refused = s
        .events()
        .events()
        .iter()
        .filter(|e| matches!(e, Event::Refused { .. }))
        .count();
    assert_eq!(refused, 1);
    assert!(s.events().events().iter().any(
        |e| matches!(e, Event::Console { level, text } if level == "error" && text.contains("could not be loaded"))
    ));
}

#[test]
fn clicks_run_listeners_and_the_snapshot_shows_the_result() {
    let (port, _) = scripted_app();
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    click(&mut s, "button \"Add one\"");
    click(&mut s, "button \"Add one\"");
    assert!(s.snapshot(10_000).unwrap().contains("Count: 2"));
}

#[test]
fn typing_fires_input_events() {
    let (port, _) = scripted_app();
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Fill {
        reference: reference(&snap, "Name"),
        text: "Ada".into(),
    })
    .unwrap();
    assert!(s.snapshot(10_000).unwrap().contains("Typing: Ada"));
}

const LOGIN_PAGE: &str = r#"<title>Login</title><h1>Sign in</h1>
<label>Email <input id=email></label><label>Password <input id=pw type=password></label>
<button id=go>Sign in</button><p id=status>idle</p>
<script>
  document.getElementById('go').addEventListener('click', async () => {
    const pw = document.getElementById('pw').value;
    if (pw.length < 8) { document.getElementById('status').textContent = 'too short'; return; }
    const r = await fetch('/api/login', { method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ email: document.getElementById('email').value, password: pw }) });
    const j = await r.json();
    document.getElementById('status').textContent = j.ok ? 'welcome ' + j.who : 'denied';
    console.log('shown to the page: ' + pw);
  });
</script>"#;

fn login_app() -> (u16, common::Log) {
    app(|r: &Req| match (r.method.as_str(), r.path.as_str()) {
        ("POST", "/api/login") => {
            let ok = r.body.contains("\"email\":\"ada@example.com\"")
                && r.body
                    .contains("\"password\":\"pa\\\"ss\\\\word-CANARY-7\"");
            let body = if ok {
                "{\"ok\":true,\"who\":\"Ada\"}"
            } else {
                "{\"ok\":false}"
            };
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: sid=1; Path=/\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        }
        _ => page(LOGIN_PAGE),
    })
}

fn sign_in(port: u16) -> (Session<StaticResolver>, String) {
    let mut s = scripted_session(port);
    let origin = format!("http://127.0.0.1:{port}");
    s.add_profile(
        Profile::new("demo", &[&origin])
            .unwrap()
            .with_secret("email", Secret::new("email", "ada@example.com"))
            .with_secret("pw", Secret::new("pw", "pa\"ss\\word-CANARY-7")),
    );
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    for (field, label) in [("Email", "email"), ("Password", "pw")] {
        s.act(Action::FillSecret {
            reference: reference(&snap, field),
            profile: "demo".into(),
            secret: label.into(),
        })
        .unwrap();
    }
    (s, snap)
}

#[test]
fn a_script_driven_login_sends_the_real_secret_and_nothing_shows_it() {
    let (port, log) = login_app();
    let (mut s, _) = sign_in(port);
    click(&mut s, "button \"Sign in\"");
    let snap = s.snapshot(10_000).unwrap();
    assert!(snap.contains("welcome Ada"), "{snap}");
    // The server got the real password, JSON-escaped; the page only ever held a placeholder.
    let posted = log
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.method == "POST")
        .cloned()
        .unwrap();
    assert!(
        posted.body.contains("pa\\\"ss\\\\word-CANARY-7"),
        "{}",
        posted.body
    );
    assert!(!posted.body.contains('\u{E000}'));
    let all = format!("{snap}{:?}", s.events().events());
    assert!(!all.contains("CANARY"), "{all}");
    assert!(!all.contains('\u{E000}'), "a placeholder reached an output");
    // The page copied its placeholder into the console; the log shows it as [secret].
    assert!(s.events().events().iter().any(
        |e| matches!(e, Event::Console { text, .. } if text == "shown to the page: [secret]")
    ));
}

#[test]
fn a_secret_is_refused_when_a_script_sends_it_to_an_origin_the_profile_does_not_list() {
    // The door allows both servers; the profile lists only the page's own origin.
    let (api_port, api_log) = app(|_| {
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"ok\":true}".to_owned()
    });
    let page_html = LOGIN_PAGE.replace(
        "'/api/login'",
        &format!("'http://127.0.0.1:{api_port}/api/login'"),
    );
    let (port, _) = app(move |_| page(&page_html));
    let mut s = session(&[port, api_port]);
    s.enable_scripts();
    s.add_profile(
        Profile::new("demo", &[&format!("http://127.0.0.1:{port}")])
            .unwrap()
            .with_secret("email", Secret::new("email", "ada@example.com"))
            .with_secret("pw", Secret::new("pw", "pa\"ss\\word-CANARY-7")),
    );
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    for (field, label) in [("Email", "email"), ("Password", "pw")] {
        s.act(Action::FillSecret {
            reference: reference(&snap, field),
            profile: "demo".into(),
            secret: label.into(),
        })
        .unwrap();
    }
    click(&mut s, "button \"Sign in\"");
    let snap = s.snapshot(10_000).unwrap();
    assert!(!snap.contains("welcome"), "{snap}");
    assert!(
        api_log.lock().unwrap().is_empty(),
        "nothing reached the other origin"
    );
    assert!(!format!("{:?}", s.events().events()).contains("CANARY"));
}

#[test]
fn a_script_can_fetch_with_the_session_cookies_and_the_door_still_decides() {
    let (port, log) = app(|r: &Req| {
        match r.path.as_str() {
        "/set" => "HTTP/1.1 200 OK\r\nSet-Cookie: sid=abc; Path=/\r\nContent-Type: text/html\r\nContent-Length: 0\r\n\r\n".to_owned(),
        "/data" => {
            let seen = r.headers.get("cookie").cloned().unwrap_or_default();
            let body = format!("cookie={seen}");
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        }
        _ => page(
            "<p id=o>waiting</p><script>fetch('/set').then(() => fetch('/data')).then((r) => r.text()).then((t) => { document.getElementById('o').textContent = t; }); fetch('http://192.0.2.7/x').catch(() => { console.log('blocked'); });</script>",
        ),
    }
    });
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    assert!(s.snapshot(10_000).unwrap().contains("cookie=sid=abc"));
    assert!(log.lock().unwrap().iter().any(|r| r.path == "/data"));
    assert!(
        s.events()
            .events()
            .iter()
            .any(|e| matches!(e, Event::Refused { .. }))
    );
    assert!(
        s.events()
            .events()
            .iter()
            .any(|e| matches!(e, Event::Console { text, .. } if text == "blocked"))
    );
}

#[test]
fn a_script_can_send_the_page_somewhere_else() {
    let (port, _) = app(|r: &Req| match r.path.as_str() {
        "/two" => page("<title>Two</title><h1>Two</h1>"),
        _ => page(
            "<button id=b>Go</button><script>document.getElementById('b').addEventListener('click', () => { location.href = '/two'; });</script>",
        ),
    });
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let out = s
        .act(Action::Click {
            reference: reference(&snap, "button \"Go\""),
        })
        .unwrap();
    assert!(out.navigated);
    assert!(out.url.ends_with("/two"), "{}", out.url);
}

#[test]
fn a_page_that_keeps_redirecting_itself_is_stopped() {
    let (port, _) = app(|_| {
        page("<script>setTimeout(() => { location.href = '/'; }, 10);</script><p>again</p>")
    });
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    assert!(s.events().events().iter().any(
        |e| matches!(e, Event::Console { level, text } if level == "error" && text.contains("kept navigating"))
    ));
}

#[test]
fn a_cancelled_link_click_does_not_navigate_and_an_ordinary_one_does() {
    let (port, _) = app(|r: &Req| match r.path.as_str() {
        "/two" => page("<title>Two</title><h1>Two</h1>"),
        _ => page(
            "<a id=a href=/two>Stay</a><a id=b href=/two>Go</a><script>document.getElementById('a').addEventListener('click', (e) => e.preventDefault());</script>",
        ),
    });
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let stay = s
        .act(Action::Click {
            reference: reference(&snap, "link \"Stay\""),
        })
        .unwrap();
    assert!(!stay.navigated);
    let go = s
        .act(Action::Click {
            reference: reference(&snap, "link \"Go\""),
        })
        .unwrap();
    assert!(go.navigated);
}

#[test]
fn ticking_a_box_is_a_click_to_the_page() {
    let (port, _) = app(|_| {
        page(
            "<input type=checkbox id=c><label for=c>News</label><p id=o>heard</p><script>\
             const c = document.getElementById('c');\
             c.addEventListener('click', () => { document.getElementById('o').textContent += ' click:' + c.checked; });\
             </script>",
        )
    });
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let tick = |s: &mut Session<StaticResolver>, checked| {
        let snap = s.snapshot(10_000).unwrap();
        s.act(Action::Check {
            reference: reference(&snap, "checkbox"),
            checked,
        })
        .unwrap();
        s.snapshot(10_000).unwrap()
    };
    assert!(tick(&mut s, true).contains("heard click:true\""));
    // Already ticked: nothing more happens.
    assert!(tick(&mut s, true).contains("heard click:true\""));
    let off = tick(&mut s, false);
    assert!(off.contains("heard click:true click:false"), "{off}");
    assert!(off.contains("unchecked"), "{off}");
    // A click on the box or its label ticks it once, not twice.
    click(&mut s, "checkbox");
    let on = s.snapshot(10_000).unwrap();
    assert!(on.contains("click:false click:true\""), "{on}");
    assert!(on.contains("checkbox \"News\" checked"), "{on}");
}

#[test]
fn a_button_that_disables_itself_or_a_box_that_locks_is_not_refused() {
    let (port, log) = app(|_| {
        page(
            "<form method=post action=/save><button onclick=\"this.disabled = true\">Save</button></form>\
             <input type=checkbox id=c><label for=c>News</label><select id=s name=s><option>x</option></select>\
             <script>document.getElementById('c').onchange = (e) => { e.target.disabled = true; };</script>",
        )
    });
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Check {
        reference: reference(&snap, "checkbox"),
        checked: true,
    })
    .unwrap();
    // As in a browser, a button disabled by its own listener sends nothing.
    click(&mut s, "button \"Save\"");
    assert!(!log.lock().unwrap().iter().any(|r| r.method == "POST"));
}

#[test]
fn a_secret_reaches_its_origin_under_any_profile_name() {
    let (port, log) = app(|r: &Req| match r.path.as_str() {
        "/save" => page("<h1>Saved</h1>"),
        _ => page(
            "<form><label>Password <input type=password name=p></label><button>Send</button></form><script>\
             document.querySelector('form').addEventListener('submit', (ev) => { ev.preventDefault();\
             fetch('/save', { method: 'POST', body: new URLSearchParams(new FormData(ev.target)) }); });</script>",
        ),
    });
    let mut s = scripted_session(port);
    let origin = format!("http://127.0.0.1:{port}");
    s.add_profile(
        Profile::new("my shop (test)~'!", &[&origin])
            .unwrap()
            .with_secret("pass", Secret::new("pass", "word-CANARY-9")),
    );
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::FillSecret {
        reference: reference(&snap, "Password"),
        profile: "my shop (test)~'!".into(),
        secret: "pass".into(),
    })
    .unwrap();
    click(&mut s, "button \"Send\"");
    let posted = log
        .lock()
        .unwrap()
        .iter()
        .any(|r| r.method == "POST" && r.body.contains("p=word-CANARY-9"));
    assert!(posted, "{:?}", s.events().events());
}

const WIDGETS: &str = r#"<title>Widgets</title><p id=out>nothing</p>
<div id=plain>Delivery</div>
<div id=prop>By property</div>
<div id=react>Rendered by React</div>
<button id=off disabled>Next</button>
<details><summary>More</summary><a href="/two">Inside</a></details>
<script>
  const say = (t) => () => { document.getElementById('out').textContent = t; };
  document.getElementById('plain').addEventListener('click', say('plain pressed'));
  document.getElementById('prop').onclick = say('property pressed');
  const react = document.getElementById('react');
  react['__reactProps$test'] = { onClick: say('react pressed') };
  document.body.addEventListener('click', (e) => { if (e.target === react) react['__reactProps$test'].onClick(); });
  document.getElementById('off').addEventListener('click', say('a disabled button was heard'));
</script>"#;

#[test]
fn what_the_page_listens_to_is_offered_and_pressed() {
    let (port, _) = app(|_| page(WIDGETS));
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    for (name, said) in [
        ("clickable \"Delivery\"", "plain pressed"),
        ("clickable \"By property\"", "property pressed"),
        ("clickable \"Rendered by React\"", "react pressed"),
    ] {
        click(&mut s, name);
        let snap = s.snapshot(10_000).unwrap();
        assert!(snap.contains(said), "{snap}");
    }
    click(&mut s, "button \"More\"");
    let snap = s.snapshot(10_000).unwrap();
    assert!(snap.contains("button \"More\" expanded"), "{snap}");
}

#[test]
fn a_disabled_button_hears_nothing() {
    let (port, _) = app(|_| page(WIDGETS));
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let refused = s.act(Action::Click {
        reference: reference(&snap, "button \"Next\""),
    });
    assert!(matches!(refused, Err(ekyuma_act::ActError::Disabled)));
    let snap = s.snapshot(10_000).unwrap();
    assert!(!snap.contains("was heard"), "{snap}");
}

#[test]
fn a_page_cannot_crash_or_silence_the_list_of_what_it_listens_to() {
    const HOSTILE: &str = r#"<p id=out>nothing</p><div id=a>Real control</div><div id=b>Trap</div>
<script>
  EventTarget.prototype.addEventListener.call(999999999, 'click', () => 1);
  try { __ek.clickable = () => '4000000000'; } catch (e) {}
  document.getElementById('a').onclick = () => {};
  Object.defineProperty(document.getElementById('b'), '__reactProps$x', { enumerable: true, get() { throw new Error('no'); } });
  Map.prototype.get = () => { throw new Error('no'); };
</script>"#;
    let (port, _) = app(|_| page(HOSTILE));
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    assert!(snap.contains("clickable \"Real control\""), "{snap}");
    assert!(!snap.contains("clickable \"Trap\""), "{snap}");
}

#[test]
fn a_field_in_a_disabled_fieldset_takes_no_typing() {
    let (port, _) = app(|_| page("<fieldset disabled><input aria-label=Name></fieldset>"));
    let mut s = session(&[port]);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let refused = s.act(Action::Fill {
        reference: reference(&snap, "textbox \"Name\""),
        text: "Ann".into(),
    });
    assert!(matches!(refused, Err(ekyuma_act::ActError::Disabled)));
}

#[test]
fn a_page_reads_its_cookies_but_not_the_ones_marked_http_only() {
    let (port, log) = app(|req| match req.path.as_str() {
        "/" => {
            let body = "<p id=o></p><script>\
                const o = document.getElementById('o');\
                o.textContent = 'sees [' + document.cookie + '] ' + navigator.cookieEnabled;\
                document.cookie = 'csrf=' + document.cookie.split('=')[1] + '-back; Path=/';\
                fetch('/next').then(() => { o.textContent += ' then [' + document.cookie + ']'; });\
                </script>";
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                 Set-Cookie: sid=CANARYSESSION; HttpOnly; Path=/\r\n\
                 Set-Cookie: token=abc; Path=/\r\n\r\n{body}",
                body.len()
            )
        }
        _ => "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\
              Set-Cookie: late=1; Path=/\r\n\r\nok"
            .to_owned(),
    });
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    assert!(snap.contains("sees [token=abc] true"), "{snap}");
    assert!(
        snap.contains("then [token=abc; csrf=abc-back; late=1]"),
        "{snap}"
    );
    assert!(!snap.contains("CANARY"), "{snap}");
    let sent = log
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.path == "/next")
        .map(|r| r.headers["cookie"].clone())
        .unwrap();
    assert_eq!(sent, "sid=CANARYSESSION; token=abc; csrf=abc-back");
}

/// What a developer looks for when a page misbehaves is all in one place, a server that is not
/// there included.
#[test]
fn problems_name_the_error_the_bad_answer_and_the_request_nothing_answered() {
    let gone = common::unused_port();
    let body = format!(
        "<title>p</title><script>
         fetch('/api?token=abc');
         fetch('http://127.0.0.1:{gone}/x').catch(() => {{}});
         setTimeout(function later() {{ null.x }}, 5);
         </script>"
    );
    let (port, _) = app(move |r: &Req| match r.path.split('?').next() {
        Some("/api") => {
            "HTTP/1.1 500 Oh no\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}"
                .to_owned()
        }
        _ => page(&body),
    });
    let mut s = session(&[port, gone]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let found = ekyuma_core::Problems::read(s.events().events());
    assert_eq!(found.errors.len(), 1, "{found:?}");
    assert!(found.errors[0].text.starts_with("TypeError: "), "{found:?}");
    assert!(found.errors[0].text.contains("at later ("), "{found:?}");
    let answered: Vec<_> = found
        .requests
        .iter()
        .map(|b| (b.status, b.error.is_some()))
        .collect();
    assert_eq!(answered, [(Some(500), false), (None, true)], "{found:?}");
    assert!(!found.requests[0].url.contains("abc"), "{found:?}");
}

#[test]
fn a_button_a_library_puts_in_clicks_and_takes_out_still_sends_the_form_and_says_which_it_was() {
    let (port, log) = app(|_: &Req| {
        page(
            "<form method=post action=/save><input name=x value=1><button id=no form=nowhere hidden></button></form>\
             <button id=b>Delete</button><button id=e>Elsewhere</button>\
             <script>\
             const make = () => { const s = document.createElement('button'); s.type = 'submit';\
               s.name = 'action'; s.value = 'delete'; document.forms[0].append(s); s.click(); s.remove(); };\
             document.getElementById('b').onclick = make;\
             document.getElementById('e').onclick = () => document.getElementById('no').click();\
             </script>",
        )
    });
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    click(&mut s, "Elsewhere");
    assert!(!log.lock().unwrap().iter().any(|r| r.method == "POST"));
    click(&mut s, "Delete");
    let posted: Vec<String> = log
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "POST")
        .map(|r| r.body.clone())
        .collect();
    assert_eq!(posted, ["x=1&action=delete"]);
}

#[test]
fn waiting_on_a_polling_page_keeps_its_timers_to_real_time() {
    let (port, log) = app(|r: &Req| match r.path.as_str() {
        "/poll" => page("x"),
        _ => {
            page("<title>p</title><p>hi</p><script>setInterval(() => fetch('/poll'), 200)</script>")
        }
    });
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let before = log.lock().unwrap().len();
    let began = std::time::Instant::now();
    while began.elapsed().as_millis() < 1_000 {
        s.wait(250).unwrap();
    }
    // About five in a second. A timer run ahead of the clock made hundreds.
    let polls = log.lock().unwrap().len() - before;
    assert!((2..=10).contains(&polls), "{polls}");
}

#[test]
fn a_link_to_the_page_s_own_address_loads_it_again() {
    let loads = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let seen = loads.clone();
    let (port, _) = app(move |_: &Req| {
        let n = seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        page(&format!(
            "<title>n</title><p>load {n}</p><a href=/n>Again</a>"
        ))
    });
    let mut s = scripted_session(port);
    s.open(&format!("http://127.0.0.1:{port}/n")).unwrap();
    click(&mut s, "link \"Again\"");
    let snap = s.snapshot(10_000).unwrap();
    assert!(snap.contains("load 2"), "{snap}");
    assert!(s.act(Action::Back).is_err(), "it was not a step forward");
}
