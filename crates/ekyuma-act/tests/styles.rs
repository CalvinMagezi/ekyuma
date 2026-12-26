//! What the page's stylesheets keep from view is marked, so the agent can tell it from the screen.
#![cfg(feature = "screenshot")]

mod common;

use common::{app, page, reference, session};
use ekyuma_act::{Action, Profile};
use ekyuma_core::Secret;

fn css(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// The one line that has `needle`.
fn line<'a>(snapshot: &'a str, needle: &str) -> &'a str {
    snapshot
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle}:\n{snapshot}"))
}

const PAGE: &str = "<link rel=stylesheet href=app.css>\
    <nav><a href=/a>Desktop</a><div class=md-off><a href=/b>Phone menu</a></div></nav>\
    <div class=closed id=modal><h2>Delete everything?</h2><button>Confirm</button></div>\
    <input type=checkbox id=t><label for=t>More</label><div class=more><a href=/c>Extra</a></div>\
    <button onclick=\"history.pushState({}, '', '/deep/er');document.getElementById('modal').className=''\">Open</button>";

const SHEET: &str =
    ".closed, .md-off, .more { display: none } #t:checked ~ .more { display: block }";

#[test]
fn a_snapshot_marks_what_the_stylesheets_hide() {
    let (port, log) = app(|req| match req.path.as_str() {
        "/app.css" => css(SHEET),
        _ => page(PAGE),
    });
    let mut s = session(&[port]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();

    let before = s.snapshot(10_000).unwrap();
    assert!(before.contains("visibility: styled"), "{before}");
    for hidden in [
        "Phone menu",
        "Delete everything?",
        "button \"Confirm\"",
        "Extra",
    ] {
        assert!(line(&before, hidden).contains(" hidden"), "{before}");
    }
    for shown in ["Desktop", "button \"Open\"", "checkbox"] {
        assert!(!line(&before, shown).contains(" hidden"), "{before}");
    }

    s.act(Action::Click {
        reference: reference(&before, "button \"Open\""),
    })
    .unwrap();
    s.act(Action::Check {
        reference: reference(&before, "checkbox"),
        checked: true,
    })
    .unwrap();
    let after = s.snapshot(10_000).unwrap();
    for shown in ["Delete everything?", "button \"Confirm\"", "Extra"] {
        assert!(!line(&after, shown).contains(" hidden"), "{after}");
    }

    // The sheet is asked for once, even after the address moved, and nothing else is.
    let asked: Vec<String> = log.lock().unwrap().iter().map(|r| r.path.clone()).collect();
    assert_eq!(asked, ["/", "/app.css"]);
}

#[test]
fn an_old_reference_still_names_the_same_thing_after_something_is_hidden() {
    let (port, log) = app(|_| {
        page(
            "<style>.gone { display: none }</style>\
             <ul><li id=alice><form action=/alice method=post><button>Delete</button></form></li>\
             <li><form action=/bob method=post><button>Delete</button></form></li></ul>\
             <button onclick=\"document.getElementById('alice').className='gone'\">Filter</button>",
        )
    });
    let mut s = session(&[port]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let alice = reference(&snap, "button \"Delete\"");
    s.act(Action::Click {
        reference: reference(&snap, "button \"Filter\""),
    })
    .unwrap();
    s.act(Action::Click { reference: alice }).unwrap();
    assert_eq!(log.lock().unwrap().last().unwrap().path, "/alice");
}

#[test]
fn a_lost_sheet_is_said_and_a_secret_in_an_address_is_not_sent() {
    const CANARY: &str = "canary 51ab@w+rd!X";
    let (port, log) = app(|req| match req.path.as_str() {
        "/app.css" => "HTTP/1.1 500 No\r\nContent-Length: 0\r\n\r\n".to_owned(),
        _ => page(&format!(
            "<link rel=stylesheet href=/app.css><link rel=stylesheet href=\"/echo.css?k={CANARY}\">\
             <button>Go</button>"
        )),
    });
    let mut s = session(&[port]);
    let origin = format!("http://127.0.0.1:{port}");
    s.add_profile(
        Profile::new("shop", &[&origin])
            .unwrap()
            .with_secret("pin", Secret::new("pin", CANARY)),
    );
    s.open(&format!("{origin}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    assert!(snap.contains("2 of them could not be had"), "{snap}");
    assert!(!line(&snap, "button \"Go\"").contains(" hidden"), "{snap}");
    s.snapshot(10_000).unwrap();
    let asked: Vec<String> = log.lock().unwrap().iter().map(|r| r.path.clone()).collect();
    assert_eq!(asked, ["/", "/app.css"]);
}
