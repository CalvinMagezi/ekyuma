//! A look at the open page before and after something happens on it, at phone and wide sizes.

#![cfg(feature = "screenshot")]

mod common;

use common::{app, page, reference, session};
use ekyuma_act::compare::{Verdict, compare, verdict};
use ekyuma_act::{ActError, Action, Profile, Window};
use ekyuma_core::Secret;

const APP: &str = r#"<!doctype html><meta name=viewport content='width=device-width'>
<title>Herd</title><nav id=nav></nav><p id=seen></p><button id=go>Add row</button>
<button id=save>Save</button>
<script>
  const phone = matchMedia('(max-width: 600px)');
  function draw() {
    document.getElementById('nav').innerHTML = phone.matches ? '<button>Menu</button>' : '<a href=/a>Animals</a>';
    document.getElementById('seen').textContent = 'Window ' + innerWidth;
  }
  phone.addEventListener('change', draw);
  addEventListener('resize', draw);
  draw();
  document.getElementById('go').addEventListener('click', () => {
    document.getElementById('save').style.marginLeft = '-60px';
  });
</script>"#;

#[test]
fn a_page_is_looked_at_in_both_sizes_and_told_what_a_click_broke() {
    let (port, _) = app(|_| page(APP));
    let mut s = session(&[port]);
    s.enable_scripts();
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();

    let before = s.look(&[390, 1280]).unwrap();
    let names = |at: usize| {
        before[at]
            .items
            .iter()
            .map(|i| i.name.clone())
            .collect::<Vec<_>>()
    };
    assert!(names(0).iter().any(|n| n == "Menu"), "{:?}", names(0));
    assert!(names(0).iter().any(|n| n == "Window 390"), "{:?}", names(0));
    assert!(names(1).iter().any(|n| n == "Animals"), "{:?}", names(1));
    // The window the run had is put back.
    assert_eq!(s.window(), Window::default());
    assert!(s.snapshot(10_000).unwrap().contains("Window 1280"));

    let snap = s.snapshot(10_000).unwrap();
    s.act(Action::Click {
        reference: reference(&snap, "Add row"),
    })
    .unwrap();
    let after = s.look(&[390]).unwrap();
    let found = compare(&before[0], &after[0]);
    assert_eq!(verdict(&[found]), Verdict::Broke);
}

#[test]
fn a_window_size_nobody_has_is_refused() {
    let (port, _) = app(|_| page("<p>Hello</p>"));
    let mut s = session(&[port]);
    assert!(matches!(s.look(&[390]), Err(ActError::NoPage)));
    s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
    for widths in [&[][..], &[5], &[390, 99_999], &[390, 500, 800, 1280]] {
        assert!(matches!(s.look(widths), Err(ActError::BadSize)));
    }
    let odd = Window {
        width: 390,
        height: 0,
    };
    assert!(matches!(s.set_window(odd), Err(ActError::BadSize)));
    assert_eq!(s.window(), Window::default());
}

const PASSWORD: &str = "Zq7!river-canary-9x";

#[test]
fn a_secret_a_page_spreads_about_never_comes_out_of_a_look() {
    let (a, b) = PASSWORD.split_at(8);
    for body in [
        // In an attribute, broken up so that replacing cannot find it.
        format!("<button aria-label='{a}&#x200b;{b}'>x</button>"),
        format!("<button aria-label='{a} {b}'>x</button>"),
        // Between a word and a picture's alt, two buttons, and two ids.
        format!("<a href=x>{a}<img alt='{b}'></a>"),
        format!("<button aria-label='{a}'>x</button><button aria-label='{b}'>y</button>"),
        format!("<button id='{a}'>x</button><button id='{b}'>y</button>"),
    ] {
        let html = format!("<!doctype html>{body}");
        let (port, _) = app(move |_| page(&html));
        let origin = format!("http://127.0.0.1:{port}");
        let mut s = session(&[port]);
        s.add_profile(
            Profile::new("p", &[&origin])
                .unwrap()
                .with_secret("pass", Secret::new("pass", PASSWORD)),
        );
        s.open(&format!("http://127.0.0.1:{port}/")).unwrap();
        match s.look(&[390]) {
            Err(ActError::SecretVisible) => {}
            Ok(looks) => {
                let out = format!("{looks:?}");
                let closed: String = out.chars().filter(|c| c.is_alphanumeric()).collect();
                assert!(!closed.contains("Zq7river"), "{body}\n{out}");
                assert!(!closed.contains("canary9x"), "{body}\n{out}");
            }
            Err(e) => panic!("{body}: {e}"),
        }
    }
}
