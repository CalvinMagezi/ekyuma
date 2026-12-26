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
