//! Looks at pages laid out for real, and what is told when one differs from another.

use ekyuma_dom::Window;
use ekyuma_render::compare::{Findings, Verdict, compare, inspect, report, verdict};
use ekyuma_render::{Look, measure};

const PHONE: Window = Window {
    width: 390,
    height: 844,
};

fn look_in(body: &str, window: Window) -> Look {
    let html = format!(
        "<!doctype html><meta name=viewport content='width=device-width'>\
         <style>body{{margin:0;font:16px sans-serif}}</style>{body}"
    );
    let document = ekyuma_dom::parse_html(&html).expect("parses");
    measure(&document, "http://example.com/", window, &mut |_| None)
        .expect("lays out")
        .0
}

fn look(body: &str) -> Look {
    look_in(body, PHONE)
}

fn said(lines: &[ekyuma_render::compare::Line]) -> String {
    lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn told(before: &str, after: &str) -> Findings {
    compare(&look(before), &look(after))
}

const PAGE: &str = "<h1>Today</h1><p>Three records from this morning.</p>\
    <button>Save</button> <button id=c>Cancel</button><h2>Invoices</h2><p>None yet.</p>\
    <p><a href=/help>Help</a></p>";

#[test]
fn the_same_page_looks_the_same() {
    let found = told(PAGE, PAGE);
    assert!(found.broke.is_empty() && found.changed.is_empty() && found.fixed.is_empty());
    assert_eq!(verdict(std::slice::from_ref(&found)), Verdict::Same);
    assert_eq!(
        report(&[found], true),
        "At 390 wide (phone): looks the same.\n"
    );
}

#[test]
fn a_button_pulled_over_another_is_broke() {
    let found = told(PAGE, &PAGE.replace("id=c", "id=c style=margin-left:-60px"));
    assert_eq!(
        said(&found.broke),
        "The button \"Save\" and the button \"Cancel\" overlap."
    );
    assert!(
        said(&found.changed).contains("The button \"Cancel\" moved"),
        "{}",
        said(&found.changed)
    );
}

#[test]
fn a_fault_that_was_there_before_is_not_news_and_its_repair_is() {
    let bad = PAGE.replace("id=c", "id=c style=margin-left:-60px");
    let still = told(&bad, &bad.replace("None yet.", "One."));
    assert!(still.broke.is_empty(), "{}", said(&still.broke));
    assert_eq!(still.already.len(), 1);
    assert_eq!(
        said(&still.changed),
        "Words changed: the text \"None yet.\" now reads \"One.\"."
    );
    let fixed = told(&bad, PAGE);
    assert_eq!(
        said(&fixed.fixed),
        "The button \"Save\" and the button \"Cancel\" no longer overlap."
    );
}

#[test]
fn what_one_change_pushes_down_is_told_once() {
    let after = PAGE.replace(
        "<h1>Today</h1>",
        "<div style=height:80px>Notice</div><h1>Today</h1>",
    );
    let found = told(PAGE, &after);
    assert!(found.broke.is_empty());
    let changed = said(&found.changed);
    assert!(changed.contains("New: the text \"Notice\"."), "{changed}");
    let moved: Vec<&str> = changed.lines().filter(|l| l.contains(" moved ")).collect();
    assert_eq!(moved.len(), 1, "{changed}");
    assert!(moved[0].contains("others moved 80px down"), "{changed}");
}

#[test]
fn something_gone_or_hidden_is_told() {
    for after in [
        PAGE.replace("<button>Save</button>", ""),
        PAGE.replace("<button>Save", "<button style=display:none>Save"),
        PAGE.replace("<button>Save", "<button style=visibility:hidden>Save"),
        PAGE.replace("<button>Save", "<button style=opacity:0>Save"),
    ] {
        let found = told(PAGE, &after);
        assert!(
            said(&found.changed).contains("Gone: the button \"Save\"."),
            "{after}\n{}",
            said(&found.changed)
        );
    }
}

#[test]
fn a_page_that_scrolls_sideways_or_cuts_things_off_is_broke() {
    let wide = told(
        PAGE,
        &format!("{PAGE}<div style=width:600px>A very wide row</div>"),
    );
    assert_eq!(wide.broke.len(), 1, "{}", said(&wide.broke));
    assert!(
        wide.broke[0]
            .text
            .starts_with("The page scrolls sideways: it is 600 wide")
    );

    let cut = told(
        "<div style='width:300px'><button>Send the report</button></div>",
        "<div style='width:60px;overflow:hidden;white-space:nowrap'><button>Send the report</button></div>",
    );
    assert!(
        said(&cut.broke).contains("The button \"Send the report\" is cut off."),
        "{}",
        said(&cut.broke)
    );

    let spill = told(
        "<div style=height:60px>Short.</div><p>Next paragraph of words.</p>",
        "<div style=height:20px>A long run of words that wraps onto several lines of this narrow \
         phone screen and then some more of them.</div><p>Next paragraph of words.</p>",
    );
    assert!(
        said(&spill.broke).contains("overlap"),
        "{}",
        said(&spill.broke)
    );
}

#[test]
fn a_page_with_no_viewport_is_said_to_be_shrunk_on_a_phone() {
    let bare = ekyuma_dom::parse_html("<p>Hello</p>").expect("parses");
    let (look, _) = measure(&bare, "http://example.com/", PHONE, &mut |_| None).unwrap();
    assert!(said(&inspect(&look).broke).contains("viewport"));
}

#[test]
fn what_is_laid_on_something_on_purpose_is_not_a_fault() {
    for page in [
        // An icon in a search box, and a label resting in a field.
        "<div style=position:relative><input style=width:240px;height:36px;padding-left:30px>\
         <svg width=14 height=14 style=position:absolute;left:8px;top:11px></svg></div>",
        "<div style=position:relative><input id=e style=height:40px;width:200px>\
         <label for=e style=position:absolute;left:10px;top:10px>Email</label></div>",
        // A caption on a picture, and a count on the corner of a button.
        "<div style=position:relative><img alt=Farm style=width:100%;height:180px;display:block>\
         <h2 style=position:absolute;bottom:8px;left:12px;margin:0>Good morning</h2></div>",
        "<div style=position:relative;display:inline-block><button style=padding:8px>Alerts</button>\
         <span style=position:absolute;top:-6px;right:-6px;background:red>3</span></div>",
        // Kept out of sight: for screen readers, a closed side menu, a shut answer, later slides.
        "<a href=/a>Stock <span style=position:absolute;width:1px;height:1px;overflow:hidden>now</span></a>\
         <div style=position:fixed;left:-260px;width:250px><a href=/z>Menu link</a></div>\
         <div style=max-height:0;overflow:hidden><p>Shut answer</p></div>\
         <div style=overflow:hidden;white-space:nowrap><div style=display:inline-block;width:300px>One</div>\
         <div style=display:inline-block;width:300px>Two</div><div style=display:inline-block;width:300px>Three</div></div>",
        // A table that scrolls on its own, and a link that wraps beside other words.
        "<div style=overflow-x:auto><table style=width:900px><tr><td>First</td><td>Far away</td></tr></table></div>\
         <p>Read <b>this</b> and <a href=/b>a link long enough to wrap onto the next line of a narrow \
         phone screen</a> today.</p>",
    ] {
        let found = inspect(&look(page));
        assert!(found.broke.is_empty(), "{page}\n{}", said(&found.broke));
    }
}

#[test]
fn a_transform_counts_as_the_eye_sees_it() {
    let shut = look(
        "<div style=position:absolute;left:0;top:0;width:200px;transform:translateX(-100%)>\
         <a href=/a>Drawer link</a></div>\
         <div style=position:fixed;right:0;top:0;width:200px;transform:translateX(100%)>\
         <a href=/b>Other drawer</a></div><p>Words</p>",
    );
    assert_eq!(shut.items.len(), 1, "{:?}", shut.items);
    assert_eq!(shut.scrolls_to, None);
    let centred = look(
        "<div style=position:absolute;left:50%;transform:translate(-50%,0)><button>Ok</button></div>",
    );
    let [x, _, w, _] = centred.items[0].at;
    assert!((x + w / 2 - 195).abs() <= 3, "{x} {w}");
}

#[test]
fn words_a_box_keeps_to_itself_are_not_listed_and_words_it_cuts_are_told() {
    let hidden = look(
        "<label style=position:absolute;width:1px;height:1px;overflow:hidden;white-space:nowrap>\
         Message the herd</label><input>",
    );
    assert!(
        hidden
            .items
            .iter()
            .all(|i| i.kind != ekyuma_render::Kind::Text),
        "{:?}",
        hidden.items
    );
    let cut = look(
        "<p style=height:12px;overflow:hidden;width:200px>Forty two litres this morning, \
         and forty five yesterday evening at the second gate.</p>",
    );
    assert!(said(&inspect(&cut).broke).contains("cut off"));
    let dotted = look(
        "<p style=width:120px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis>\
         Forty two litres this morning at the gate</p>",
    );
    assert!(inspect(&dotted).broke.is_empty(), "{:?}", dotted.faults);
}

#[test]
fn a_label_too_long_for_its_button_is_told() {
    let long = "Send the whole order to the dairy now";
    for style in [
        "width:90px;white-space:nowrap;overflow:hidden",
        "width:90px;white-space:nowrap",
        "width:90px;height:20px",
    ] {
        let found = inspect(&look(&format!("<button style='{style}'>{long}</button>")));
        assert!(!found.broke.is_empty(), "{style}");
    }
    for fine in [
        "<button>Send the whole order to the dairy now</button>",
        "<button style=width:90px>Send the order</button>",
        "<button style=width:90px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis>\
         Send the whole order to the dairy now</button>",
        "<button style=width:44px;height:44px><span style=position:absolute;width:1px;height:1px;\
         overflow:hidden;white-space:nowrap>Close the whole panel</span>x</button>",
        "<a href=/a style=display:block;width:44px;height:44px;text-indent:-9999px;overflow:hidden>Home</a>",
    ] {
        let found = inspect(&look(fine));
        assert!(found.broke.is_empty(), "{fine}\n{}", said(&found.broke));
    }
}

#[test]
fn what_scrolls_inside_a_page_held_still_is_not_cut_off() {
    let rows = "<p>Forty litres</p>".repeat(60);
    let app = format!(
        "<div style=height:844px;overflow:hidden><main style=height:100%;overflow:auto>{rows}</main></div>\
         <nav style=position:fixed;bottom:0;left:0;right:0;background:#fff><a href=/a>Herd</a></nav>"
    );
    let shell = look(&app);
    assert_eq!(shell.items.len(), 61);
    assert!(inspect(&shell).broke.is_empty(), "{:?}", shell.faults);
}

#[test]
fn many_faults_of_one_kind_do_not_hide_another() {
    let cut = "<p style=height:6px;overflow:hidden>Cut card</p>".repeat(130);
    let found = look(&format!(
        "{cut}<button>Save</button> <button style=margin-left:-40px>Cancel</button>"
    ));
    assert!(found.faults_capped);
    let told = inspect(&found);
    assert!(said(&told.broke).contains("overlap"));
}

#[test]
fn a_missing_picture_in_a_link_is_named_once() {
    let found = look("<a href=/a><img src=/no.png alt=Logo></a>");
    let link = found
        .items
        .iter()
        .find(|i| i.kind == ekyuma_render::Kind::Link)
        .unwrap();
    assert_eq!(link.name, "Logo");
}

#[test]
fn styles_follow_the_window_the_look_is_taken_in() {
    let body =
        "<style>@media (max-width:600px){nav{display:none}}</style><nav><a href=/a>Herd</a></nav>";
    assert!(look(body).items.is_empty());
    let wide = look_in(body, Window::default());
    assert_eq!(wide.items.len(), 1);
}

#[test]
fn looks_handed_back_with_nonsense_in_them_are_compared_safely() {
    let mut before = look(PAGE);
    before.items[0].at = [i32::MIN, i32::MAX, i32::MAX, i32::MIN];
    before.faults = serde_json::from_str(r#"[{"fault":"overlap","a":99999,"b":0}]"#).unwrap();
    before.scrolls_to = Some(u32::MAX);
    let after = look(PAGE);
    let _ = report(&[compare(&before, &after), compare(&after, &before)], true);
}
