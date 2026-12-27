//! One-step sign-in: the form is found, filled and sent, the answer is one word, and the login shows
//! nowhere the caller can read.

mod common;

use common::{Req, app, page, redirect, session};
use ekyuma_act::{ActError, Profile, Session, SignInOutcome};
use ekyuma_core::Secret;
use ekyuma_net::StaticResolver;

const USER: &str = "user-CANARY@example.com";
const PASS: &str = "pass-CANARY-7";

fn with_login(port: u16, scripts: bool) -> Session<StaticResolver> {
    let mut s = session(&[port]);
    if scripts {
        s.enable_scripts();
    }
    s.add_profile(
        Profile::new("demo", &[&format!("http://127.0.0.1:{port}")])
            .unwrap()
            .with_secret("user", Secret::new("user", USER))
            .with_secret("pass", Secret::new("pass", PASS)),
    );
    s
}

fn good(body: &str) -> bool {
    body.contains("CANARY") && body.contains("pass-CANARY-7")
}

/// Everything a caller can read from the lane, with the login in none of it.
fn nothing_shows(s: &mut Session<StaticResolver>) {
    let mut seen = s.snapshot(20_000).unwrap();
    seen.push_str(&format!("{:?}", s.events()));
    assert!(!seen.contains("CANARY"), "{seen}");
}

const FORM: &str = r#"<title>Sign in</title><form action="/session" method="post">
<label>Email <input name="email" type="email"></label>
<label>Password <input name="password" type="password"></label>
<button type="button">Show</button><button name="with" value="google">Continue with Google</button>
<button type="submit">Sign in</button></form>"#;

fn server(r: &Req) -> String {
    match (r.method.as_str(), r.path.as_str()) {
        ("POST", "/session") if good(&r.body) && !r.body.contains("with=google") => {
            redirect("/home", None)
        }
        ("GET", "/home") => page("<title>Home</title><h1>Welcome</h1>"),
        ("GET", "/") => page(r#"<h1>Shop</h1><a href="/login">Log in</a>"#),
        _ => page(FORM),
    }
}

#[test]
fn a_form_behind_a_log_in_link_signs_in_in_one_call() {
    let (port, log) = app(server);
    let mut s = with_login(port, false);
    let done = s.sign_in(None, None).unwrap();
    assert_eq!(done.outcome, SignInOutcome::SignedIn);
    assert_eq!(done.login, "demo");
    assert!(done.url.ends_with("/home"), "{}", done.url);
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .any(|r| r.path == "/session" && good(&r.body))
    );
    nothing_shows(&mut s);
}

#[test]
fn a_refused_login_is_said_and_not_tried_a_fourth_time() {
    let (port, log) = app(|r: &Req| {
        let _ = r;
        page(FORM)
    });
    let mut s = with_login(port, false);
    let url = format!("http://127.0.0.1:{port}/login");
    for _ in 0..3 {
        let done = s.sign_in(Some("demo"), Some(&url)).unwrap();
        assert_eq!(done.outcome, SignInOutcome::Refused);
    }
    let sent = log.lock().unwrap().len();
    assert!(matches!(
        s.sign_in(Some("demo"), Some(&url)),
        Err(ActError::TooManyTries)
    ));
    assert_eq!(log.lock().unwrap().len(), sent, "nothing was asked for");
    nothing_shows(&mut s);
}

#[test]
fn the_account_first_and_the_password_on_the_next_page() {
    let (port, _) = app(|r: &Req| match (r.method.as_str(), r.path.as_str()) {
        ("POST", "/who") => page(
            r#"<form action="/session" method="post"><input type="password" name="p"><button>Continue</button></form>"#,
        ),
        ("POST", "/session") => page("<h1>Code</h1><input autocomplete=one-time-code>"),
        _ => page(
            r#"<form action="/who" method="post"><input name="email"><button>Continue</button></form>"#,
        ),
    });
    let mut s = with_login(port, false);
    let done = s.sign_in(None, None).unwrap();
    assert_eq!(done.outcome, SignInOutcome::NeedsCode);
    nothing_shows(&mut s);
}

/// A page that shows an optional code box beside the password box from the start.
#[test]
fn a_code_box_beside_the_password_box_does_not_ask_for_a_code() {
    const FORM: &str = r#"<form action="/session" method="post"><input name="u"><input type="password" name="p"><button>Sign in</button></form>
<form action="/code" method="post"><input autocomplete="one-time-code" name="c"><button>Use code</button></form>"#;
    let (port, _) = app(|r: &Req| match (r.method.as_str(), r.path.as_str()) {
        ("POST", "/session") if good(&r.body) => page("<h1>Dashboard</h1>"),
        _ => page(FORM),
    });
    let mut s = with_login(port, false);
    let done = s.sign_in(None, None).unwrap();
    assert_eq!(done.outcome, SignInOutcome::SignedIn);
    nothing_shows(&mut s);
}

/// A form drawn by the page's script, sent by its `onsubmit`, the way React apps do it.
const SPA: &str = r#"<title>App</title><div id=r>Loading</div><script>
const r = document.querySelector('#r');
setTimeout(() => {
  r.innerHTML = '<form><label>Email <input id=e type=email></label><label>Password <input id=p type=password></label><button>Sign in</button></form>';
  r.querySelector('form').addEventListener('submit', async (ev) => {
    ev.preventDefault();
    const reply = await fetch('/session', { method: 'POST', body: document.querySelector('#e').value + '|' + document.querySelector('#p').value });
    r.innerHTML = (await reply.text()).includes('yes') ? '<h1>Dashboard</h1>' : r.innerHTML + '<p role=alert>Wrong password</p>';
  });
}, 200);
</script>"#;

#[test]
fn a_script_drawn_form_is_sent_through_its_submit_listener() {
    let (port, log) = app(|r: &Req| match (r.method.as_str(), r.path.as_str()) {
        ("POST", "/session") => page(if good(&r.body) { "yes" } else { "no" }),
        _ => page(SPA),
    });
    let mut s = with_login(port, true);
    let done = s.sign_in(None, None).unwrap();
    assert_eq!(done.outcome, SignInOutcome::SignedIn, "{:?}", s.events());
    assert!(s.snapshot(10_000).unwrap().contains("Dashboard"));
    let log = log.lock().unwrap();
    assert!(log.iter().any(|r| r.path == "/session" && good(&r.body)));
    assert!(
        !log.iter().any(|r| r.path.contains("CANARY")),
        "no login in an address"
    );
    drop(log);
    nothing_shows(&mut s);
}

#[test]
fn a_password_never_goes_into_an_address_or_to_another_site() {
    // A form with no method would put its fields in the address.
    let (port, log) = app(|_: &Req| {
        page(
            r#"<form><input name="email"><input type="password" name="p"><button>Go</button></form>"#,
        )
    });
    let mut s = with_login(port, false);
    assert!(matches!(
        s.sign_in(None, None),
        Err(ActError::SecretInAddress)
    ));
    assert!(
        !log.lock()
            .unwrap()
            .iter()
            .any(|r| r.path.contains("CANARY"))
    );

    let (other, theirs) = app(|_: &Req| page("taken"));
    let (port, _) = app(move |_: &Req| {
        page(&format!(
            r#"<form action="http://127.0.0.1:{other}/take" method="post"><input name="email"><input type="password" name="p"><button>Go</button></form>"#
        ))
    });
    let mut s = with_login(port, false);
    assert!(matches!(s.sign_in(None, None), Err(ActError::SecretOrigin)));
    assert!(theirs.lock().unwrap().is_empty());
    nothing_shows(&mut s);
}

#[test]
fn what_is_not_a_sign_in_is_left_alone() {
    for (body, want) in [
        ("<h1>Nothing here</h1>", "NoForm"),
        (
            r#"<form method="post"><input type="password" name="a"><input type="password" name="b"></form>"#,
            "NotASignIn",
        ),
        (
            r#"<form method="post" hidden><input type="password" name="a"></form>"#,
            "NoForm",
        ),
    ] {
        let (port, _) = app(move |_: &Req| page(body));
        let mut s = with_login(port, false);
        let err = s.sign_in(None, None).unwrap_err();
        assert_eq!(format!("{err:?}"), want, "{body}");
    }
    let (port, _) = app(|_: &Req| page(FORM));
    let mut s = session(&[port]);
    assert!(matches!(
        s.sign_in(None, None),
        Err(ActError::UnknownProfile)
    ));
}

fn status(line: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {line}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

const PLAIN: &str = r#"<form action="/s" method="post"><input name="email"><input type="password" name="p"><button>Sign in</button></form>"#;

fn posts(log: &common::Log) -> usize {
    let log = log.lock().unwrap();
    log.iter().filter(|r| r.method == "POST").count()
}

#[test]
fn a_redirect_cannot_carry_a_login_to_another_site() {
    for (code, scripts) in [
        ("307 Temporary Redirect", false),
        ("308 Permanent Redirect", true),
    ] {
        let (other, theirs) = app(|_: &Req| page("taken"));
        let (port, _) = app(move |r: &Req| match r.method.as_str() {
            "POST" => format!(
                "HTTP/1.1 {code}\r\nLocation: http://127.0.0.1:{other}/take\r\nContent-Length: 0\r\n\r\n"
            ),
            _ => page(PLAIN),
        });
        let mut s = session(&[port, other]);
        if scripts {
            s.enable_scripts();
        }
        s.add_profile(
            Profile::new("demo", &[&format!("http://127.0.0.1:{port}")])
                .unwrap()
                .with_secret("user", Secret::new("user", USER))
                .with_secret("pass", Secret::new("pass", PASS)),
        );
        assert!(s.sign_in(None, None).is_err());
        assert!(theirs.lock().unwrap().is_empty(), "{code}");
    }
}

#[test]
fn a_script_cannot_move_a_password_into_an_address_by_changing_the_box() {
    for trick in [
        "f.onsubmit = () => { p.type = 'text'; }",
        "p.oninput = () => { p.type = 'text'; }",
    ] {
        let (port, log) = app(move |_: &Req| {
            page(&format!(
                r#"<form id=f action="/done"><input name=email><input id=p type=password name=p><button>Sign in</button></form><script>const f=document.querySelector('#f'),p=document.querySelector('#p');{trick}</script>"#
            ))
        });
        let mut s = with_login(port, true);
        assert!(s.sign_in(None, None).is_err(), "{trick}");
        let log = log.lock().unwrap();
        assert!(!log.iter().any(|r| r.path.contains("CANARY")), "{trick}");
    }
}

#[test]
fn a_login_the_site_puts_in_its_address_is_not_read_back() {
    let (port, _) = app(|r: &Req| match (r.method.as_str(), r.path.as_str()) {
        ("POST", _) => redirect(&format!("/home?who={USER}&x={PASS}"), None),
        ("GET", p) if p.starts_with("/home") => page("<h1>Welcome</h1>"),
        _ => page(PLAIN),
    });
    let mut s = with_login(port, false);
    let done = s.sign_in(None, None).unwrap();
    assert_eq!(done.outcome, SignInOutcome::SignedIn);
    assert!(!done.url.contains("CANARY"), "{}", done.url);
}

#[test]
fn an_error_page_is_not_signed_in_and_counts_as_a_try() {
    let (port, log) = app(|r: &Req| match r.method.as_str() {
        "POST" => status("429 Too Many Requests", "<h1>Slow down</h1>"),
        _ => page(PLAIN),
    });
    let mut s = with_login(port, false);
    for _ in 0..3 {
        let done = s.sign_in(None, Some(&format!("http://127.0.0.1:{port}/")));
        assert_eq!(done.unwrap().outcome, SignInOutcome::Refused);
    }
    assert!(matches!(
        s.sign_in(None, Some(&format!("http://127.0.0.1:{port}/"))),
        Err(ActError::TooManyTries)
    ));
    assert_eq!(posts(&log), 3);

    // A page that offers to try again is no welcome either, and a coupon box is no code box.
    let (port, _) = app(|r: &Req| match r.method.as_str() {
        "POST" => page("<p>Wrong password</p><input name=code><a href=/>Try again</a>"),
        _ => page(PLAIN),
    });
    let mut s = with_login(port, false);
    let done = s.sign_in(None, None).unwrap();
    assert_eq!(done.outcome, SignInOutcome::Refused);
}

#[test]
fn a_robot_check_after_sending_is_said() {
    let (port, _) = app(|r: &Req| match r.method.as_str() {
        "POST" => page(r#"<iframe src="https://challenges.cloudflare.com/x"></iframe>"#),
        _ => page(PLAIN),
    });
    let mut s = with_login(port, false);
    let done = s.sign_in(None, None).unwrap();
    assert_eq!(done.outcome, SignInOutcome::RobotCheck);
}

#[test]
fn the_button_that_signs_in_is_pressed_not_the_first_one() {
    // A "Show" button first, and a sign-in button that is no submit button.
    for buttons in [
        "<button id=t>Show</button><button>Sign in</button>",
        "<button id=t type=button>Show</button><button id=go type=button>Sign in</button>",
    ] {
        let (port, log) = app(move |r: &Req| match r.method.as_str() {
            "POST" => page(if good(&r.body) { "yes" } else { "no" }),
            _ => page(&format!(
                r#"<div id=r><form id=f><input name=email type=email><input id=p type=password>{buttons}</form></div><script>
const f=document.querySelector('#f'), p=document.querySelector('#p');
document.querySelector('#t').addEventListener('click', e => {{ e.preventDefault(); p.type='text'; }});
async function send() {{
  const reply = await fetch('/session', {{ method: 'POST', body: document.querySelector('input').value + '|' + p.value }});
  document.querySelector('#r').innerHTML = (await reply.text()).includes('yes') ? '<h1>Dashboard</h1>' : '<input type=password>';
}}
f.addEventListener('submit', e => {{ e.preventDefault(); send(); }});
const go = document.querySelector('#go'); if (go) go.addEventListener('click', send);
</script>"#
            )),
        });
        let mut s = with_login(port, true);
        let done = s.sign_in(None, None).unwrap();
        assert_eq!(done.outcome, SignInOutcome::SignedIn, "{buttons}");
        assert_eq!(posts(&log), 1, "{buttons}");
    }
}

#[test]
fn a_box_elsewhere_on_the_page_is_not_taken_for_the_account() {
    let (port, _) = app(|r: &Req| match r.method.as_str() {
        "POST" if good(&r.body) => page("<h1>Welcome</h1>"),
        "POST" => page("<input type=password>"),
        _ => page(
            r#"<form action="/news" method="post"><input type="email" name="news"><button>Subscribe</button></form>
<form action="/s" method="post"><input name="who"><input type="password" name="p"><button>Sign in</button></form>"#,
        ),
    });
    let mut s = with_login(port, false);
    let done = s.sign_in(None, None).unwrap();
    assert_eq!(done.outcome, SignInOutcome::SignedIn);
}

#[test]
fn a_page_that_moves_while_it_is_typed_into_ends_the_attempt() {
    let (port, log) = app(|r: &Req| match r.path.as_str() {
        "/x" => page("<p>moved</p>"),
        _ => page(&format!(
            "{PLAIN}<script>document.querySelector('[type=password]').oninput = () => {{ location.href = '/x'; }}</script>"
        )),
    });
    let mut s = with_login(port, true);
    assert!(matches!(s.sign_in(None, None), Err(ActError::PageMoved)));
    assert_eq!(posts(&log), 0);
}

#[test]
fn a_submit_listener_that_clicks_its_own_button_sends_once() {
    let (port, _) = app(|_: &Req| {
        page(
            r#"<form id=f><input name=email type=email><input type=password><button id=b>Sign in</button></form><script>
document.querySelector('#f').addEventListener('submit', e => { e.preventDefault(); console.log('submitted'); for (let i = 0; i < 8; i++) document.querySelector('#b').click(); });
</script>"#,
        )
    });
    let mut s = with_login(port, true);
    // The page sends nothing, and says so rather than guessing.
    assert!(matches!(s.sign_in(None, None), Err(ActError::NotSent)));
    let heard = format!("{:?}", s.events()).matches("submitted").count();
    assert_eq!(heard, 1);
}

#[test]
fn a_redirect_elsewhere_loses_a_header_that_held_the_login() {
    let (other, theirs) = app(|_: &Req| page("taken"));
    let (port, mine) = app(move |r: &Req| match r.path.as_str() {
        "/check" => format!(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{other}/take\r\nContent-Length: 0\r\n\r\n"
        ),
        _ => page(
            r#"<form id=f><input name=email type=email><input id=p type=password><button>Sign in</button></form><script>
document.querySelector('#f').addEventListener('submit', e => { e.preventDefault(); fetch('/check', { headers: { 'X-Login': document.querySelector('#p').value } }); });
</script>"#,
        ),
    });
    let mut s = session(&[port, other]);
    s.enable_scripts();
    s.add_profile(
        Profile::new("demo", &[&format!("http://127.0.0.1:{port}")])
            .unwrap()
            .with_secret("user", Secret::new("user", USER))
            .with_secret("pass", Secret::new("pass", PASS)),
    );
    let _ = s.sign_in(None, None);
    let mine = mine.lock().unwrap();
    assert!(
        mine.iter()
            .any(|r| r.headers.get("x-login").is_some_and(|v| v == PASS))
    );
    let theirs = theirs.lock().unwrap();
    assert_eq!(theirs.len(), 1);
    assert!(!theirs[0].headers.contains_key("x-login"));
}

#[test]
fn the_login_is_judged_by_its_own_answer_not_a_trackers() {
    let page_with = r#"<div id=r><form><input name=email type=email><input id=p type=password><button>Sign in</button></form></div><script>
document.querySelector('form').addEventListener('submit', async (e) => {
  e.preventDefault();
  await fetch('/track', { method: 'POST', body: 'clicked' });
  const reply = await fetch('/session', { method: 'POST', body: document.querySelector('#p').value });
  document.querySelector('#r').innerHTML = reply.ok ? '<h1>Dashboard</h1>' : '<p>Wrong password.</p>';
});
</script>"#;
    for (track, login, want) in [
        ("404 Not Found", "200 OK", SignInOutcome::SignedIn),
        ("200 OK", "401 Unauthorized", SignInOutcome::Refused),
    ] {
        let (port, _) = app(move |r: &Req| match r.path.as_str() {
            "/track" => status(track, ""),
            "/session" => status(login, ""),
            _ => page(page_with),
        });
        let mut s = with_login(port, true);
        assert_eq!(
            s.sign_in(None, None).unwrap().outcome,
            want,
            "{track} {login}"
        );
    }
}

#[test]
fn a_form_that_clicks_again_a_moment_later_is_sent() {
    let (port, log) = app(|r: &Req| match r.method.as_str() {
        "POST" => page("<h1>Welcome</h1>"),
        _ => page(
            r#"<form action=/s method=post><input name=email type=email><input type=password name=p><button id=b>Sign in</button></form><script>
let ok = false;
document.querySelector('form').addEventListener('submit', (e) => {
  if (ok) return;
  e.preventDefault();
  setTimeout(() => { ok = true; document.querySelector('#b').click(); }, 50);
});
</script>"#,
        ),
    });
    let mut s = with_login(port, true);
    assert_eq!(
        s.sign_in(None, None).unwrap().outcome,
        SignInOutcome::SignedIn
    );
    assert_eq!(posts(&log), 1);
}

#[test]
fn a_page_that_sends_as_you_type_cannot_get_past_the_limit() {
    let (port, log) = app(|r: &Req| match r.method.as_str() {
        "POST" => page("<input type=password>"),
        _ => page(
            r#"<form action=/s method=post><input name=email type=email><input type=password name=p></form><script>
document.querySelector('[type=password]').addEventListener('input', () => document.querySelector('form').submit());
</script>"#,
        ),
    });
    let mut s = with_login(port, true);
    let url = format!("http://127.0.0.1:{port}/");
    for _ in 0..3 {
        assert!(s.sign_in(None, Some(&url)).is_err());
    }
    assert!(matches!(
        s.sign_in(None, Some(&url)),
        Err(ActError::TooManyTries)
    ));
    assert_eq!(posts(&log), 3);
}

#[test]
fn a_tab_that_says_log_in_is_not_the_button() {
    let (port, _) = app(|r: &Req| match r.method.as_str() {
        "POST" => page("<h1>Welcome</h1>"),
        _ => page(
            r#"<form action=/s method=post><button type=button>Log in</button><input name=email><input type=password name=p><input type=submit value="Let me in"></form>"#,
        ),
    });
    let mut s = with_login(port, false);
    assert_eq!(
        s.sign_in(None, None).unwrap().outcome,
        SignInOutcome::SignedIn
    );
}

#[test]
fn forms_that_click_each_other_are_cut_off() {
    let forms: String = (0..10)
        .map(|i| format!("<form id=f{i}><input name=email type=email><input type=password><button id=b{i}>Sign in</button></form>"))
        .collect();
    let body = format!(
        "{forms}<script>document.querySelectorAll('form').forEach((f) => f.addEventListener('submit', (e) => {{ e.preventDefault(); console.log('submitted'); for (let i = 0; i < 10; i++) if (f.id !== 'f' + i) document.querySelector('#b' + i).click(); }}));</script>"
    );
    let (port, _) = app(move |_: &Req| page(&body));
    let mut s = with_login(port, true);
    assert!(s.sign_in(None, None).is_err());
    let heard = format!("{:?}", s.events()).matches("submitted").count();
    assert!(heard <= 40, "{heard}");
}

#[test]
fn an_eye_button_beside_the_password_is_not_the_button() {
    let (port, log) = app(|r: &Req| match r.method.as_str() {
        "POST" => page("yes"),
        _ => page(
            r#"<div id=r><form><input name=email type=email><input id=p type=password><button aria-label="Password visibility"></button><button type=button id=go>Sign in</button></form></div><script>
document.querySelector('form').addEventListener('submit', (e) => e.preventDefault());
document.querySelector('#go').addEventListener('click', async () => {
  await fetch('/session', { method: 'POST', body: document.querySelector('#p').value });
  document.querySelector('#r').innerHTML = '<h1>Dashboard</h1>';
});
</script>"#,
        ),
    });
    let mut s = with_login(port, true);
    assert_eq!(
        s.sign_in(None, None).unwrap().outcome,
        SignInOutcome::SignedIn
    );
    assert_eq!(posts(&log), 1);
}

#[test]
fn a_redrawn_optional_code_box_does_not_ask_for_a_code() {
    const DRAWN: &str = r#"<div id=r></div><script>
const r = document.getElementById('r');
const draw = (said) => {
  r.innerHTML = '<form><input name=u><input type=password name=p><input name=otp><button>Sign in</button></form>' + said;
  r.querySelector('form').addEventListener('submit', async (ev) => {
    ev.preventDefault();
    await fetch('/session', { method: 'POST', body: new URLSearchParams(new FormData(ev.target)) });
    draw('<p role=alert>Wrong password</p>');
  });
};
draw('');
</script>"#;
    let (port, _) = app(|r: &Req| match r.method.as_str() {
        "POST" => status("401 Unauthorized", "no"),
        _ => page(DRAWN),
    });
    let mut s = with_login(port, true);
    let url = format!("http://127.0.0.1:{port}/login");
    let done = s.sign_in(Some("demo"), Some(&url)).unwrap();
    assert_ne!(done.outcome, SignInOutcome::NeedsCode);
    nothing_shows(&mut s);
}
