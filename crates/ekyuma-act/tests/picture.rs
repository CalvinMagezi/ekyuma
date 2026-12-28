//! What a picture is drawn from: the form as the agent left it, and no secret.

mod common;

use common::{app, page, reference, session};
use ekyuma_act::{ActError, Action, Profile};
#[cfg(feature = "screenshot")]
use ekyuma_act::{Session, ShotOptions};
#[cfg(feature = "screenshot")]
use ekyuma_connect::{Connector, FixedClock};
use ekyuma_core::Secret;
#[cfg(feature = "screenshot")]
use ekyuma_net::{Door, Policy, StaticResolver};

const CANARY: &str = "canary-9f2c-secret";

fn profile(port: u16) -> Profile {
    let origin = format!("http://127.0.0.1:{port}");
    Profile::new("shop", &[&origin])
        .unwrap()
        .with_secret("pin", Secret::new("pin", CANARY))
}

#[test]
fn a_picture_shows_what_was_typed_and_blanks_every_secret() {
    let (port, _) = app(|req| {
        page(&format!(
            "<!-- {CANARY} --><script>var s = '{CANARY}'</script><noscript>x</noscript>\
             <p title='{CANARY}'>echo {CANARY} {}</p>\
             <form><input name=who><input name=pw type=password><input name=old type=password value=hunter2>\
             <input name=plain><textarea name=note></textarea><input type=checkbox name=ok>\
             <select name=unit><option>pieces</option><option>kilos</option></select></form>",
            req.path.len()
        ))
    });
    let mut s = session(&[port]);
    s.add_profile(profile(port));
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    let fields: Vec<String> = snap
        .lines()
        .filter(|l| l.contains("textbox"))
        .map(|l| l[l.rfind(" [e").unwrap() + 2..l.len() - 1].to_owned())
        .collect();
    let text = |reference: &str, text: &str| Action::Fill {
        reference: reference.to_owned(),
        text: text.to_owned(),
    };
    s.act(text(&fields[0], "Amina")).unwrap();
    s.act(text(&fields[1], "typed-password")).unwrap();
    s.act(Action::FillSecret {
        reference: fields[3].clone(),
        profile: "shop".into(),
        secret: "pin".into(),
    })
    .unwrap();
    s.act(Action::Check {
        reference: reference(&snap, "checkbox"),
        checked: true,
    })
    .unwrap();
    s.act(Action::Select {
        reference: reference(&snap, "combobox"),
        option: "kilos".into(),
    })
    .unwrap();

    let picture = s.picture().unwrap();
    let html = picture.document.outer_html(picture.document.root());
    for hidden in [
        CANARY,
        "typed-password",
        "hunter2",
        "<script",
        "<noscript",
        "<!--",
    ] {
        assert!(!html.contains(hidden), "{hidden} in {html}");
    }
    for shown in [
        "value=\"Amina\"",
        "checked=\"\"",
        "<option selected=\"\">kilos",
        "value=\"••••••••\"",
    ] {
        assert!(html.contains(shown), "no {shown} in {html}");
    }
}

#[test]
fn a_secret_split_across_elements_stops_the_picture() {
    let (port, _) = app(|_| {
        let (a, b) = CANARY.split_at(6);
        page(&format!("<p><b>{a}</b><i>{b}</i></p>"))
    });
    let mut s = session(&[port]);
    s.add_profile(profile(port));
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    assert!(matches!(s.picture(), Err(ActError::SecretVisible)));
}

#[test]
fn there_is_no_picture_without_a_page() {
    let mut s = session(&[]);
    assert!(matches!(s.picture(), Err(ActError::NoPage)));
}

#[cfg(feature = "screenshot")]
mod drawn {
    use super::*;
    use ekyuma_act::ShotOptions;
    use ekyuma_core::Secret;

    fn shoot(body: String, secret: &str) -> (Result<(), ActError>, String) {
        let (port, log) = app(move |_| page(&body));
        let origin = format!("http://127.0.0.1:{port}");
        let mut s = session(&[port]);
        s.add_profile(
            Profile::new("shop", &[&origin])
                .unwrap()
                .with_secret("pin", Secret::new("pin", secret)),
        );
        s.open(&format!("{origin}/")).unwrap();
        let out = s.screenshot(ShotOptions::default()).map(|_| ());
        let asked = log.lock().unwrap().len().to_string();
        (out, asked)
    }

    #[test]
    fn a_page_without_the_secret_is_drawn() {
        let body = format!("<p>{CANARY}</p><noscript>{CANARY}</noscript>");
        assert!(shoot(body, CANARY).0.is_ok());
    }

    #[test]
    fn a_secret_broken_up_by_gaps_or_hidden_pieces_stops_the_picture() {
        let (a, b) = CANARY.split_at(9);
        for body in [
            format!("<b>{a}</b><span hidden>x</span><b>{b}</b>"),
            format!("<p>{a}&#8203;{b}</p>"),
            format!("<p>{a}<span> </span>\n {b}</p>"),
        ] {
            assert!(
                matches!(shoot(body.clone(), CANARY).0, Err(ActError::SecretVisible)),
                "{body}"
            );
        }
    }

    #[test]
    fn markup_hidden_in_noscript_is_not_drawn() {
        let body = format!("<noscript>&#99;{} </noscript><p>ok</p>", &CANARY[1..]);
        assert!(shoot(body, CANARY).0.is_ok());
    }
}

#[test]
fn a_picture_copy_has_no_noscript_at_all() {
    let (port, _) = app(|_| page("<noscript><p>&#99;anary</p></noscript><p>ok</p>"));
    let mut s = session(&[port]);
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let picture = s.picture().unwrap();
    let html = picture.document.outer_html(picture.document.root());
    assert!(!html.contains("noscript"), "{html}");
}

/// A run that has spent its budget cannot ask again, and the page it is still on keeps its look.
#[cfg(feature = "screenshot")]
#[test]
fn a_refused_load_leaves_the_open_page_with_its_styles() {
    let (port, log) = app(|req| match req.path.as_str() {
        "/a.css" => {
            let css = "body{background:#c00}";
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nContent-Length: {}\r\n\r\n{css}",
                css.len()
            )
        }
        _ => page("<link rel=stylesheet href=/a.css><p>hello</p>"),
    });
    let base = format!("http://127.0.0.1:{port}");
    let mut policy = Policy::listed().allow_private(&base).unwrap();
    policy.max_requests = 2;
    let mut s = Session::new(
        Connector::new().unwrap(),
        Door::new(policy, StaticResolver::new(), 0),
        Box::new(FixedClock::at(0)),
    );
    s.open(&format!("{base}/")).unwrap();
    let first = s.screenshot(ShotOptions::default()).unwrap();
    assert_eq!(first.missing, 0);

    assert!(s.open(&format!("{base}/next")).is_err());
    let second = s.screenshot(ShotOptions::default()).unwrap();
    assert_eq!(second.missing, 0);
    assert!(second.png == first.png, "the page was drawn differently");
    assert_eq!(log.lock().unwrap().len(), 2);
}
