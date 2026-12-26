//! What a picture is drawn from: the form as the agent left it, and no secret.

mod common;

use common::{app, page, reference, session};
use ekyuma_act::{ActError, Action, Profile};
use ekyuma_core::Secret;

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
    for hidden in [CANARY, "typed-password", "hunter2", "<script", "<!--"] {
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
