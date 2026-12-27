//! What a page hears when the agent clicks, types and presses keys, and what the agent is told
//! when that does not work.

mod common;

use common::{app, page, reference, session};
use ekyuma_act::{ActError, Action, Session};
use ekyuma_net::StaticResolver;

fn open(body: &'static str) -> (Session<StaticResolver>, String) {
    let (port, _) = app(move |_| page(body));
    let mut s = session(&[port]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    let snap = s.snapshot(10_000).unwrap();
    (s, snap)
}

fn after(s: &mut Session<StaticResolver>, action: Action) -> String {
    s.act(action).unwrap();
    s.snapshot(10_000).unwrap()
}

#[test]
fn a_click_is_heard_as_a_browser_tells_it() {
    let (mut s, snap) = open(
        r#"<button id=b>Menu</button><p id=out></p><script>
  const seen = [];
  const b = document.getElementById('b');
  for (const t of ['pointerdown','mousedown','focus','pointerup','mouseup','click'])
    b.addEventListener(t, () => { seen.push(t); document.getElementById('out').textContent = seen.join(' '); });
</script>"#,
    );
    let snap = after(
        &mut s,
        Action::Click {
            reference: reference(&snap, "button \"Menu\""),
        },
    );
    assert!(
        snap.contains("pointerdown mousedown focus pointerup mouseup click"),
        "{snap}"
    );
}

#[test]
fn a_box_is_ticked_before_the_page_hears_of_it() {
    // The second box keeps the old value beside the element, as React does, and reports a change
    // only when the two differ.
    let (mut s, snap) = open(
        r#"<label><input type=checkbox id=a> Plain</label>
<label><input type=checkbox id=b> Tracked</label>
<label><input type=checkbox id=c> Refused</label><p id=out>-</p><script>
  const out = document.getElementById('out');
  const a = document.getElementById('a');
  a.addEventListener('click', () => { out.textContent = 'plain ' + a.checked; });
  const b = document.getElementById('b');
  const native = Object.getOwnPropertyDescriptor(Element.prototype, 'checked');
  let last = false;
  Object.defineProperty(b, 'checked', { get() { return native.get.call(this); }, set(v) { last = v; native.set.call(this, v); } });
  b.addEventListener('click', () => { if (b.checked !== last) { last = b.checked; out.textContent = 'tracked ' + last; } });
  document.getElementById('c').addEventListener('click', (e) => e.preventDefault());
</script>"#,
    );
    let plain = reference(&snap, "checkbox \"Plain\"");
    let now = after(
        &mut s,
        Action::Check {
            reference: plain.clone(),
            checked: true,
        },
    );
    assert!(now.contains("plain true"), "{now}");
    assert!(now.contains("checkbox \"Plain\" checked"), "{now}");
    let now = after(&mut s, Action::Click { reference: plain });
    assert!(now.contains("plain false"), "{now}");

    let now = after(
        &mut s,
        Action::Check {
            reference: reference(&now, "checkbox \"Tracked\""),
            checked: true,
        },
    );
    assert!(now.contains("tracked true"), "{now}");

    let refused = s.act(Action::Check {
        reference: reference(&now, "checkbox \"Refused\""),
        checked: true,
    });
    assert!(
        matches!(refused, Err(ActError::NotApplicable(m)) if m.contains("did not let it change")),
        "{refused:?}"
    );
}

#[test]
fn a_label_and_a_custom_switch_can_be_pressed() {
    let (mut s, snap) = open(
        r#"<label for=a><span id=l tabindex=0>Terms</span></label><input type=checkbox id=a aria-label=Agree>
<div role=switch aria-checked=false id=s aria-label=Sound></div><script>
  const s = document.getElementById('s');
  s.onclick = () => s.setAttribute('aria-checked', s.getAttribute('aria-checked') === 'true' ? 'false' : 'true');
  document.getElementById('l').addEventListener('click', () => 0);
</script>"#,
    );
    let now = after(
        &mut s,
        Action::Click {
            reference: reference(&snap, "clickable \"Terms\""),
        },
    );
    assert!(now.contains("checkbox \"Agree\" checked"), "{now}");
    let now = after(
        &mut s,
        Action::Check {
            reference: reference(&now, "switch \"Sound\""),
            checked: true,
        },
    );
    assert!(now.contains("switch \"Sound\" checked"), "{now}");
}

#[test]
fn typing_is_heard_by_key_and_blur_listeners() {
    let (mut s, snap) = open(
        r#"<input aria-label=Search id=q><input aria-label=Other id=o><p id=out></p><p id=left></p><script>
  const q = document.getElementById('q');
  q.addEventListener('keyup', () => { document.getElementById('out').textContent = 'looking for ' + q.value; });
  q.addEventListener('blur', () => { document.getElementById('left').textContent = 'left search, now in ' + document.activeElement.id; });
</script>"#,
    );
    let now = after(
        &mut s,
        Action::Fill {
            reference: reference(&snap, "textbox \"Search\""),
            text: "beans".into(),
        },
    );
    assert!(now.contains("looking for beans"), "{now}");
    let now = after(
        &mut s,
        Action::Fill {
            reference: reference(&now, "textbox \"Other\""),
            text: "x".into(),
        },
    );
    assert!(now.contains("left search, now in o"), "{now}");
}

#[test]
fn keys_reach_the_page_and_then_do_what_they_do() {
    let (mut s, snap) = open(
        r#"<input aria-label=Tag id=t><textarea aria-label=Note></textarea><button id=open>Help</button>
<dialog id=d><p>Some help</p><form method=dialog><button value=ok>Got it</button></form></dialog>
<p id=out>-</p><script>
  const out = document.getElementById('out');
  const t = document.getElementById('t');
  t.addEventListener('keydown', (e) => { if (e.key === 'Enter' && e.keyCode === 13) out.textContent = 'added ' + t.value; });
  document.getElementById('open').addEventListener('click', () => document.getElementById('d').showModal());
  document.getElementById('d').addEventListener('close', () => { out.textContent = 'closed ' + document.getElementById('d').returnValue; });
</script>"#,
    );
    let tag = reference(&snap, "textbox \"Tag\"");
    s.act(Action::Fill {
        reference: tag.clone(),
        text: "red".into(),
    })
    .unwrap();
    // Outside a form, Enter is only the key: no error.
    let now = after(
        &mut s,
        Action::Press {
            reference: tag.clone(),
            key: "enter".into(),
        },
    );
    assert!(now.contains("added red"), "{now}");
    s.act(Action::Press {
        reference: reference(&now, "textbox \"Note\""),
        key: "Enter".into(),
    })
    .unwrap();

    assert!(!now.contains("Some help"), "{now}");
    let shown = after(
        &mut s,
        Action::Click {
            reference: reference(&now, "button \"Help\""),
        },
    );
    assert!(shown.contains("Some help"), "{shown}");
    let now = after(
        &mut s,
        Action::Press {
            reference: reference(&shown, "button \"Got it\""),
            key: "Escape".into(),
        },
    );
    assert!(!now.contains("Some help"), "{now}");

    let shown = after(
        &mut s,
        Action::Click {
            reference: reference(&now, "button \"Help\""),
        },
    );
    let now = after(
        &mut s,
        Action::Click {
            reference: reference(&shown, "button \"Got it\""),
        },
    );
    assert!(now.contains("closed ok"), "{now}");
    assert!(!now.contains("Some help"), "{now}");

    let unknown = s.act(Action::Press {
        reference: tag,
        key: "Hyper".into(),
    });
    assert!(matches!(unknown, Err(ActError::Unsupported(m)) if m.contains("Enter")));
}

#[test]
fn pop_ups_are_answered_no_unless_asked_and_are_listed() {
    let (mut s, snap) = open(
        r#"<button id=b>Delete</button><p id=out>kept</p><script>
  document.getElementById('b').addEventListener('click', () => {
    if (confirm('Delete everything?')) document.getElementById('out').textContent = 'deleted';
    alert('done');
  });
</script>"#,
    );
    let button = reference(&snap, "button \"Delete\"");
    let now = after(
        &mut s,
        Action::Click {
            reference: button.clone(),
        },
    );
    assert!(now.contains("kept"), "{now}");
    let shown = s.take_dialogs();
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert_eq!(
        (shown[0].kind, shown[0].message.as_str(), shown[0].accepted),
        ("confirm", "Delete everything?", false)
    );
    assert_eq!(shown[1].kind, "alert");

    s.set_accept_dialogs(true);
    let now = after(&mut s, Action::Click { reference: button });
    assert!(now.contains("deleted"), "{now}");
    assert!(s.take_dialogs()[0].accepted);
}

#[test]
fn a_wrong_value_is_refused_with_the_shape_the_field_takes() {
    let (mut s, snap) = open(
        r#"<input type=date aria-label=Day><input type=number aria-label=Count>
<select aria-label=Size><option value=s>Small</option><option value=l>Large</option></select>"#,
    );
    let day = reference(&snap, "textbox \"Day\"");
    let refused = s.act(Action::Fill {
        reference: day.clone(),
        text: "12/05/2026".into(),
    });
    assert!(
        matches!(refused, Err(ActError::BadValue(m)) if m.contains("YYYY-MM-DD")),
        "{refused:?}"
    );
    s.act(Action::Fill {
        reference: day,
        text: "2026-05-12".into(),
    })
    .unwrap();
    let refused = s.act(Action::Fill {
        reference: reference(&snap, "textbox \"Count\""),
        text: "1,000".into(),
    });
    assert!(matches!(refused, Err(ActError::BadValue(_))), "{refused:?}");

    // The case need not match, and the snapshot then shows what was chosen.
    let now = after(
        &mut s,
        Action::Select {
            reference: reference(&snap, "combobox \"Size\""),
            option: "large".into(),
        },
    );
    assert!(now.contains("combobox \"Size\" value=\"l\""), "{now}");
    assert!(now.contains("option \"Large\" checked"), "{now}");
    assert!(now.contains("option \"Small\" unchecked"), "{now}");
}
