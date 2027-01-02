//! Writing in the boxes chat, mail and post editors are built from (`contenteditable`).

mod common;

use common::{app, page, reference, session};
use ekyuma_act::{ActError, Action, Profile, Session};
use ekyuma_core::Secret;
use ekyuma_net::StaticResolver;

fn open(body: &'static str, scripts: bool) -> (Session<StaticResolver>, u16) {
    let (port, _) = app(move |_| page(body));
    let mut s = session(&[port]);
    if scripts {
        s.enable_scripts();
    }
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    (s, port)
}

fn look(s: &mut Session<StaticResolver>) -> String {
    s.snapshot(10_000).unwrap()
}

fn fill(s: &mut Session<StaticResolver>, named: &str, text: &str) -> Result<(), ActError> {
    let reference = reference(&look(s), named);
    s.act(Action::Fill {
        reference,
        text: text.into(),
    })
    .map(|_| ())
}

#[test]
fn a_composer_with_no_role_is_offered_and_written_in() {
    let (mut s, _) = open(
        r#"<div id=c contenteditable data-placeholder="Write a message"></div><button id=send disabled>Send</button>
<p id=sent></p><script>
const box = document.getElementById('c'), send = document.getElementById('send');
box.addEventListener('input', () => { send.disabled = !box.textContent.trim(); });
send.onclick = () => { document.getElementById('sent').textContent = 'sent: ' + box.textContent; box.textContent = ''; };
</script>"#,
        true,
    );
    let before = look(&mut s);
    assert!(
        before.contains("textbox \"Write a message\" [e"),
        "{before}"
    );
    let first = reference(&before, "textbox");

    fill(&mut s, "textbox", "see you at noon").unwrap();
    let typed = look(&mut s);
    assert!(
        typed.contains("textbox \"Write a message\" value=\"see you at noon\""),
        "{typed}"
    );
    // What is written in the box is not part of what names it.
    assert_eq!(reference(&typed, "textbox"), first);

    let send = reference(&typed, "button \"Send\"");
    s.act(Action::Click { reference: send }).unwrap();
    let sent = look(&mut s);
    assert!(sent.contains("sent: see you at noon"), "{sent}");
}

#[test]
fn a_box_is_written_in_on_a_page_without_scripts() {
    let (mut s, _) = open(
        r#"<div contenteditable=true aria-label=Note><p>old</p></div>"#,
        false,
    );
    fill(&mut s, "textbox \"Note\"", "new").unwrap();
    let now = look(&mut s);
    assert!(now.contains("textbox \"Note\" value=\"new\""), "{now}");
}

#[test]
fn a_secret_is_never_typed_into_an_editable_box() {
    let (mut s, port) = open(
        r#"<div contenteditable role=textbox aria-label=Note></div>"#,
        true,
    );
    let origin = format!("http://127.0.0.1:{port}");
    s.add_profile(
        Profile::new("staging", &[&origin])
            .unwrap()
            .with_secret("pass", Secret::new("pass", "CANARY-pa55")),
    );
    let note = reference(&look(&mut s), "textbox \"Note\"");
    let refused = s.act(Action::FillSecret {
        reference: note,
        profile: "staging".into(),
        secret: "pass".into(),
    });
    assert!(
        matches!(refused, Err(ActError::NotApplicable(_))),
        "{refused:?}"
    );
    let now = look(&mut s);
    assert!(!now.contains("CANARY") && !now.contains("secret:"), "{now}");
}

#[test]
fn a_read_only_box_and_a_box_not_to_be_edited_are_left_alone() {
    let (mut s, _) = open(
        r#"<div contenteditable aria-label=Kept aria-readonly=true>kept</div>
<div contenteditable=false role=textbox aria-label=Shown>shown</div>"#,
        true,
    );
    assert!(matches!(
        fill(&mut s, "textbox \"Kept\"", "x"),
        Err(ActError::Disabled)
    ));
    assert!(matches!(
        fill(&mut s, "textbox \"Shown\"", "x"),
        Err(ActError::NotApplicable(_))
    ));
    let now = look(&mut s);
    assert!(now.contains("kept") && now.contains("shown"), "{now}");
}

#[test]
fn enter_in_a_box_inside_a_form_sends_nothing() {
    let (mut s, _) = open(
        r#"<form id=f><div contenteditable aria-label=Reply></div><button>Post</button></form>
<p id=out>waiting</p><script>
document.getElementById('f').addEventListener('submit', (e) => { e.preventDefault(); document.getElementById('out').textContent = 'form sent'; });
</script>"#,
        true,
    );
    fill(&mut s, "textbox \"Reply\"", "line").unwrap();
    let reference = reference(&look(&mut s), "textbox \"Reply\"");
    s.act(Action::Press {
        reference: reference.clone(),
        key: "Enter".into(),
    })
    .unwrap();
    let now = look(&mut s);
    assert!(now.contains("waiting"), "{now}");
    // A single key does not edit, and the agent is told so rather than left to think it did.
    let key = s.act(Action::Press {
        reference,
        key: "a".into(),
    });
    assert!(matches!(key, Err(ActError::NotApplicable(_))), "{key:?}");
}

#[test]
fn a_box_swapped_for_another_when_it_is_used_is_reported() {
    let (mut s, _) = open(
        r#"<div id=w><div contenteditable aria-label=Draft></div></div><script>
document.querySelector('[contenteditable]').addEventListener('focus', () => {
  document.getElementById('w').innerHTML = '<div contenteditable aria-label="Editor"></div>';
});
</script>"#,
        true,
    );
    assert!(matches!(
        fill(&mut s, "textbox \"Draft\"", "x"),
        Err(ActError::NotApplicable(_))
    ));
    fill(&mut s, "textbox \"Editor\"", "x").unwrap();
}

#[test]
fn a_long_document_is_still_listed_part_by_part() {
    let (mut s, _) = open(
        r#"<div contenteditable aria-label=Document><h2>Plan</h2><ul><li>seed</li><li>soil</li></ul><p><a href=/more>more</a></p></div>"#,
        true,
    );
    let shot = look(&mut s);
    for part in [
        "textbox \"Document\"",
        "heading",
        "seed",
        "soil",
        "link \"more\"",
    ] {
        assert!(shot.contains(part), "{part} missing:\n{shot}");
    }
}

#[test]
fn a_long_text_is_typed_in_good_time() {
    let (mut s, _) = open(r#"<div contenteditable aria-label=Long>x</div>"#, true);
    let started = std::time::Instant::now();
    fill(&mut s, "textbox \"Long\"", &"a".repeat(100_000)).unwrap();
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
}

#[test]
fn a_box_the_page_says_is_not_to_be_written_in_is_left_alone() {
    let (mut s, _) = open(
        r#"<div aria-disabled=TRUE><div contenteditable aria-label=Inside>kept</div></div>
<div contenteditable aria-label=Own aria-readonly=true>still</div>"#,
        true,
    );
    for named in ["textbox \"Inside\"", "textbox \"Own\""] {
        assert!(matches!(fill(&mut s, named, "x"), Err(ActError::Disabled)));
        let reference = reference(&look(&mut s), named);
        s.act(Action::Press {
            reference,
            key: "Enter".into(),
        })
        .unwrap();
    }
    let now = look(&mut s);
    assert!(
        now.contains("value=\"kept\"") && now.contains("value=\"still\""),
        "{now}"
    );
}

#[test]
fn what_the_page_does_on_focus_is_judged_before_typing() {
    let (mut s, _) = open(
        r#"<div id=a contenteditable aria-label=Shut></div><div id=b contenteditable aria-label=Jumps></div><input id=c aria-label=Other>
<script>
document.getElementById('a').addEventListener('focus', (e) => e.target.setAttribute('inert', ''));
document.getElementById('b').addEventListener('focus', () => document.getElementById('c').focus());
</script>"#,
        true,
    );
    assert!(matches!(
        fill(&mut s, "textbox \"Shut\"", "x"),
        Err(ActError::Blocked(_))
    ));
    assert!(matches!(
        fill(&mut s, "textbox \"Jumps\"", "x"),
        Err(ActError::NotApplicable(_))
    ));
}

#[test]
fn a_title_or_cell_that_can_be_rewritten_stays_a_title_or_cell() {
    let (mut s, _) = open(
        r#"<h1 contenteditable>Plan</h1><table><tr><td contenteditable>12</td></tr></table>"#,
        true,
    );
    let shot = look(&mut s);
    assert!(
        shot.contains("heading \"Plan\"") && shot.contains("cell \"12\""),
        "{shot}"
    );
    fill(&mut s, "heading \"Plan\"", "Harvest").unwrap();
    fill(&mut s, "cell \"12\"", "40").unwrap();
    let now = look(&mut s);
    assert!(
        now.contains("heading \"Harvest\"") && now.contains("cell \"40\""),
        "{now}"
    );
}
