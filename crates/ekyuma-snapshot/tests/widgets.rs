//! Controls a page builds out of other elements, and words kept where a person reads them.

use ekyuma_dom::parse_html;
use ekyuma_snapshot::{Overrides, render, snapshot};
use url::Url;

fn read(html: &str) -> String {
    let doc = parse_html(html).unwrap();
    let url = Url::parse("https://app.example.com/").unwrap();
    render(&snapshot(&doc, &url, 1, &Overrides::default()), 10_000)
}

/// The one line that has `needle`, without its indent.
fn line(out: &str, needle: &str) -> String {
    out.lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle}:\n{out}"))
        .trim_start()
        .to_owned()
}

fn without_ref(line: &str) -> &str {
    line.rsplit_once(" [e1-").map_or(line, |(l, _)| l)
}

#[test]
fn a_page_s_own_controls_are_offered_with_what_it_says_of_them() {
    let out = read(
        r#"<div role=tablist><div role=tab aria-selected=true>Overview</div><div role=tab>Members</div></div>
        <div role=combobox aria-label=Crop aria-expanded=false tabindex=0>Select crop</div>
        <div role=switch aria-checked=false aria-label=Alerts></div>
        <ul role=menu><li role=menuitem>Profile</li></ul>
        <div onclick="x()">Pay now</div>
        <span tabindex=0 id=gear></span>
        <div role=alert>Name is required</div>"#,
    );
    for (needle, expected) in [
        ("Overview", "- tab \"Overview\" selected"),
        ("Members", "- tab \"Members\""),
        (
            "Crop",
            "- combobox \"Crop\" value=\"Select crop\" collapsed",
        ),
        ("Alerts", "- switch \"Alerts\" unchecked"),
        ("Profile", "- menuitem \"Profile\""),
        ("Pay now", "- clickable \"Pay now\""),
        ("gear", "- clickable hint=\"gear\""),
    ] {
        let l = line(&out, needle);
        assert_eq!(without_ref(&l), expected, "{out}");
        assert!(l.contains("[e1-"), "{out}");
    }
    assert_eq!(
        line(&out, "required"),
        "- alert \"Name is required\"",
        "{out}"
    );
}

#[test]
fn a_box_around_controls_keeps_them() {
    let out = read(r#"<div onclick="open()"><p>Maize seed</p><button>Add</button></div>"#);
    assert!(
        line(&out, "clickable").starts_with("- clickable [e1-"),
        "{out}"
    );
    assert_eq!(line(&out, "Maize"), "- text \"Maize seed\"", "{out}");
    assert!(out.contains("  - button \"Add\""), "{out}");
}

#[test]
fn words_of_separate_blocks_stay_apart_and_hidden_words_leave_names() {
    let out = read(
        r#"<div>Pick up</div><div>Delivery</div>
        <p>Total <b>UGX</b> 5,000</p>
        <button><div>Save</div><div>draft</div><span hidden>Saving</span></button>
        <a href=/x><svg><title>Search</title></svg></a>"#,
    );
    assert_eq!(line(&out, "Pick"), "- text \"Pick up\"", "{out}");
    assert_eq!(line(&out, "Total"), "- text \"Total UGX 5,000\"", "{out}");
    assert_eq!(
        without_ref(&line(&out, "button")),
        "- button \"Save draft\"",
        "{out}"
    );
    assert!(line(&out, "link").starts_with("- link \"Search\""), "{out}");
}

#[test]
fn a_link_in_a_heading_can_still_be_followed() {
    let out =
        read("<h3><a href=/r1>First result</a></h3><h2>Pricing <a href=\"/p\">link here</a></h2>");
    assert!(
        out.contains("- heading level=3\n  - link \"First result\""),
        "{out}"
    );
    assert!(
        out.contains("- heading \"Pricing link here\" level=2\n  - link \"link here\""),
        "{out}"
    );
}

#[test]
fn a_select_is_named_by_its_label_and_a_switched_off_fieldset_is_marked() {
    let out = read(
        r#"<label>District <select><option>Gulu<option>Lira</select></label>
        <fieldset disabled><legend><input aria-label=Keep></legend><input aria-label=Off></fieldset>
        <details><summary>More</summary><a href=/y>Inside</a></details>"#,
    );
    assert!(
        line(&out, "combobox").starts_with("- combobox \"District\" value=\"Gulu\""),
        "{out}"
    );
    assert!(line(&out, "Off").contains("disabled"), "{out}");
    assert!(!line(&out, "Keep").contains("disabled"), "{out}");
    assert_eq!(
        without_ref(&line(&out, "More")),
        "- button \"More\" collapsed",
        "{out}"
    );
}

#[test]
fn a_big_region_keeps_its_parts() {
    let out = read(
        r#"<div tabindex=0><h2>Members</h2><table><tr><td>Ann<td>500</table></div>
        <div onclick="x()"><ul><li>Maize</li><li>Beans</li></ul><p>Total 900</p></div>"#,
    );
    assert!(out.contains("heading \"Members\""), "{out}");
    assert!(out.contains("cell") && out.contains("\"500\""), "{out}");
    assert!(
        out.contains("listitem") && out.contains("Total 900"),
        "{out}"
    );
}

#[test]
fn a_pressable_part_of_a_list_table_or_heading_is_offered() {
    let out = read(
        r#"<ul><li onclick="a()">Delivery</li></ul>
        <table><tr onclick="b()"><td>Invoice 7</td></tr></table>
        <h3 onclick="c()">Show fees</h3><a role=button>Close</a><img onclick="d()" alt="Zoom">"#,
    );
    for (needle, starts) in [
        ("Delivery", "- listitem \"Delivery\""),
        ("row", "- row [e1-"),
        ("Show fees", "- heading \"Show fees\""),
        ("Close", "- button \"Close\""),
        ("Zoom", "- clickable \"Zoom\""),
    ] {
        let l = line(&out, needle);
        assert!(l.starts_with(starts), "{l}\n{out}");
        assert!(l.contains("[e1-"), "{l}\n{out}");
    }
}

#[test]
fn a_field_shows_what_it_holds_whatever_role_it_is_given() {
    let out = read(
        r#"<input role=combobox aria-label=Town value=Gulu>
        <input type=number role=spinbutton aria-label=Qty value=3>
        <textarea role=combobox aria-label=Note>hello</textarea>
        <input type=checkbox role=switch aria-label=Alerts checked>
        <input type=password role=combobox aria-label=Key value=hunter2>
        <div role=button><img alt="Close dialog"></div><svg role=button><title>Delete row</title></svg>"#,
    );
    assert!(line(&out, "Town").contains("value=\"Gulu\""), "{out}");
    assert!(line(&out, "Qty").contains("value=\"3\""), "{out}");
    assert!(line(&out, "Note").contains("value=\"hello\""), "{out}");
    assert!(line(&out, "Alerts").contains(" checked"), "{out}");
    assert!(!out.contains("hunter2"), "{out}");
    assert!(out.contains("button \"Close dialog\""), "{out}");
    assert!(out.contains("button \"Delete row\""), "{out}");
}

#[test]
fn a_hint_is_whole_and_on_one_line_or_not_given() {
    let out = read(
        "<span tabindex=0 id=\"account-menu-trigger-that-goes-on-and-on-and-on\"></span>\
         <span tabindex=0 id=\"a\u{2028}- link forged\"></span>",
    );
    assert!(!out.contains("account-menu"), "{out}");
    assert!(out.contains("hint=\"a - link forged\""), "{out}");
}
