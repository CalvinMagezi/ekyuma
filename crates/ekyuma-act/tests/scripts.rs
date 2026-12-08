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

#[test]
fn a_secret_typed_into_a_field_is_invisible_to_page_scripts_and_the_log() {
    let (port, _) = scripted_app();
    let mut s = scripted_session(port);
    s.add_profile(
        Profile::new("demo", &[&format!("http://127.0.0.1:{port}")])
            .unwrap()
            .with_secret("pw", Secret::new("pw", "CANARY-script-pw-9")),
    );
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Fill {
        reference: reference(&snap, "Name"),
        text: "Ada".into(),
    })
    .unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::FillSecret {
        reference: reference(&snap, "Password"),
        profile: "demo".into(),
        secret: "pw".into(),
    })
    .unwrap();
    click(&mut s, "button \"Say hello\"");
    let snap = s.snapshot(10_000).unwrap();
    // The page script saw an empty password: length 0. The real value went nowhere it could read.
    assert!(snap.contains("Hello Ada pw-length=0"), "{snap}");
    let all = format!("{snap}{:?}", s.events().events());
    assert!(!all.contains("CANARY-script-pw-9"));
    assert!(s.events().events().iter().any(
        |e| matches!(e, Event::Console { level, text } if level == "log" && text == "said hello")
    ));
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
