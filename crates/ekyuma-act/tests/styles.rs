//! What the page's stylesheets keep from view is not offered to the agent.
#![cfg(feature = "screenshot")]

mod common;

use common::{app, page, reference, session};
use ekyuma_act::Action;

fn css(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

const PAGE: &str = "<link rel=stylesheet href=/app.css>\
    <nav><a href=/a>Desktop</a><div class=md-off><a href=/b>Phone menu</a></div></nav>\
    <div id=modal class=closed><h2>Delete everything?</h2><button>Delete</button></div>\
    <input type=checkbox id=t><label for=t>More</label><div class=more><a href=/c>Extra</a></div>\
    <button onclick=\"document.getElementById('modal').className=''\">Open</button>\
    <button>Save<span class=md-off> draft</span></button>\
    <img src=/pic.png>";

const SHEET: &str =
    ".closed, .md-off, .more { display: none } #t:checked ~ .more { display: block }";

#[test]
fn a_snapshot_leaves_out_what_the_stylesheets_hide() {
    let (port, log) = app(|req| match req.path.as_str() {
        "/app.css" => css(SHEET),
        _ => page(PAGE),
    });
    let mut s = session(&[port]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();

    let before = s.snapshot(10_000).unwrap();
    assert!(before.contains("visibility: styled"), "{before}");
    assert!(before.contains("Desktop"), "{before}");
    for gone in ["Phone menu", "Delete", "Extra", "draft"] {
        assert!(!before.contains(gone), "{gone} in {before}");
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
    for shown in ["Delete everything?", "button \"Delete\"", "Extra"] {
        assert!(after.contains(shown), "no {shown} in {after}");
    }

    // The sheet is asked for once, and nothing else the page names is asked for.
    let asked: Vec<String> = log.lock().unwrap().iter().map(|r| r.path.clone()).collect();
    assert_eq!(asked, ["/", "/app.css"]);
}

#[test]
fn a_reference_to_something_since_hidden_no_longer_works() {
    let (port, _) = app(|_| {
        page(
            "<style>.gone { display: none }</style><button id=x>Pay</button>\
             <button onclick=\"document.getElementById('x').className='gone'\">Close</button>",
        )
    });
    let mut s = session(&[port]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Click {
        reference: reference(&snap, "button \"Close\""),
    })
    .unwrap();
    let pay = Action::Click {
        reference: reference(&snap, "button \"Pay\""),
    };
    assert!(s.act(pay).is_err());
}

#[test]
fn a_page_hidden_whole_or_without_its_sheet_is_still_read() {
    let (port, _) = app(|req| match req.path.as_str() {
        "/loading" => page("<style>body { visibility: hidden }</style><button>Go</button>"),
        "/app.css" => "HTTP/1.1 500 No\r\nContent-Length: 0\r\n\r\n".to_owned(),
        _ => page("<link rel=stylesheet href=/app.css><button class=md-off>Go</button>"),
    });
    let mut s = session(&[port]);
    for path in ["/loading", "/broken"] {
        s.open(&format!("http://127.0.0.1:{port}{path}")).unwrap();
        let snap = s.snapshot(10_000).unwrap();
        assert!(snap.contains("button \"Go\""), "{snap}");
    }
}
