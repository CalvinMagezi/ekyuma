//! What the page's stylesheets keep from view is marked, so the agent can tell it from the screen.
#![cfg(feature = "screenshot")]

mod common;

use common::{app, page, reference, session};
use ekyuma_act::{ActError, Action, Profile};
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
    // It is still Alice's button, and as it is now out of view it takes insisting to press it.
    let hidden = s.act(Action::Click {
        reference: alice.clone(),
    });
    assert!(matches!(hidden, Err(ActError::Blocked(_))), "{hidden:?}");
    s.set_force(true);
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

#[test]
fn a_page_measures_itself_with_its_own_sheets() {
    let (port, log) = app(|req| match req.path.as_str() {
        "/app.css" => css(
            "body { margin: 0 } #row { display: flex } #side { width: 240px; height: 50px } \
             #main { flex: 1 } .closed { display: none }",
        ),
        _ => page(
            "<link rel=stylesheet href=app.css><div id=row><div id=side></div><div id=main></div></div>\
             <div id=menu class=closed>Menu</div><input type=checkbox id=t><p id=o></p><script>\
             const $ = (id) => document.getElementById(id);\
             const said = [$('side').offsetWidth, $('main').getBoundingClientRect().left, $('main').clientWidth,\
               $('menu').offsetParent === null, getComputedStyle($('menu')).display, $('side').offsetParent === document.body,\
               document.documentElement.clientWidth, $('menu').getClientRects().length];\
             $('side').style.width = '300px'; said.push($('main').clientWidth);\
             $('menu').className = ''; said.push($('menu').offsetParent !== null, $('menu').offsetWidth);\
             new ResizeObserver((es) => { $('o').textContent += ' watched ' + es[0].contentRect.width; }).observe($('main'));\
             $('o').textContent = said.join(',');\
             </script>",
        ),
    });
    let mut s = session(&[port]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let seen = s.snapshot(10_000).unwrap();
    assert!(
        seen.contains("240,240,1040,true,none,true,1280,0,980,true,1280 watched 980"),
        "{seen}"
    );
    // Measuring asks for nothing: the one sheet was had before the script ran.
    let asked: Vec<String> = log.lock().unwrap().iter().map(|r| r.path.clone()).collect();
    assert_eq!(asked, ["/", "/app.css"]);
}

#[test]
fn what_the_agent_ticks_is_measured() {
    let (port, _log) = app(|_| {
        page(
            "<style>#m { display: none } #c:checked ~ #m { display: block; width: 50px }</style>\
             <input type=checkbox id=c><div id=m>Menu</div><p id=o></p><script>\
             const $ = (id) => document.getElementById(id);\
             const tell = () => { $('o').textContent = 'menu ' + $('m').offsetWidth; };\
             tell(); $('c').addEventListener('change', tell);\
             </script>",
        )
    });
    let mut s = session(&[port]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let before = s.snapshot(10_000).unwrap();
    assert!(before.contains("menu 0"), "{before}");
    s.act(Action::Check {
        reference: reference(&before, "checkbox"),
        checked: true,
    })
    .unwrap();
    let after = s.snapshot(10_000).unwrap();
    assert!(after.contains("menu 50"), "{after}");
}

#[test]
fn what_a_script_writes_into_a_sheet_hides_too() {
    let (port, _log) = app(|_| {
        page(
            "<div class=a>Inserted away</div><div class=b>Adopted away</div><div>Kept</div><script>\
             const tag = document.head.appendChild(document.createElement('style'));\
             tag.sheet.insertRule('.a { display: none }');\
             const made = new CSSStyleSheet(); made.replaceSync('.b { display: none }');\
             document.adoptedStyleSheets = [made];\
             </script>",
        )
    });
    let mut s = session(&[port]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    for hidden in ["Inserted away", "Adopted away"] {
        assert!(line(&snap, hidden).contains(" hidden"), "{snap}");
    }
    assert!(!line(&snap, "Kept").contains(" hidden"), "{snap}");
}

#[test]
fn a_shadow_trees_styles_stay_in_it_and_its_host_and_slots_are_styled() {
    let (port, log) = app(|r| match r.method.as_str() {
        "POST" => page("<h1>Sent</h1>"),
        _ => page(
            "<p>Page paragraph</p><div id=a><i>Slotted off</i><b>Slotted on</b></div><div id=shut></div>\
             <form method=post action=/send><input type=hidden name=a value=1><div id=inner></div><button>Buy</button></form>\
             <script>\
             const open = (id, html) => { const r = document.getElementById(id).attachShadow({ mode: 'open' }); r.innerHTML = html; return r; };\
             const root = open('a', '<style>p { display: none } ::slotted(i) { display: none }</style><p>Inner paragraph</p><slot></slot>');\
             const sheet = new CSSStyleSheet(); sheet.replaceSync(':host(:not([open])) { display: none }');\
             open('shut', '<h2>Closed dialog</h2>').adoptedStyleSheets = [sheet];\
             open('inner', '<input name=internal value=x><p>Kept paragraph</p>');\
             </script>",
        ),
    });
    let mut s = session(&[port]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    for hidden in ["Inner paragraph", "Slotted off", "Closed dialog"] {
        assert!(line(&snap, hidden).contains(" hidden"), "{snap}");
    }
    for shown in [
        "Page paragraph",
        "Slotted on",
        "Kept paragraph",
        "button \"Buy\"",
    ] {
        assert!(!line(&snap, shown).contains(" hidden"), "{snap}");
    }
    // A form does not take the fields a shadow tree inside it has.
    s.act(Action::Click {
        reference: reference(&snap, "button \"Buy\""),
    })
    .unwrap();
    let posted = log
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.method == "POST")
        .cloned();
    assert_eq!(posted.expect("the form was sent").body, "a=1");
}
