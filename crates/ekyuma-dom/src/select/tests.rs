//! The selector engine.

use crate::parse_html;

fn ids(html: &str, sel: &str) -> Vec<String> {
    let d = parse_html(html).unwrap();
    d.query_selector_all(d.root(), sel)
        .unwrap()
        .into_iter()
        .map(|n| d.attr(n, "id").unwrap_or("?").to_string())
        .collect()
}

const PAGE: &str = "<body><div id=a class='x y'><p id=b>t</p><span id=c class=y></span></div>\
    <ul><li id=l1>1<li id=l2>2<li id=l3 data-k='v-1'>3</ul><a id=lnk href='/docs/a.pdf'></a></body>";

#[test]
fn basics() {
    assert_eq!(ids(PAGE, "#a"), ["a"]);
    assert_eq!(ids(PAGE, ".y"), ["a", "c"]);
    assert_eq!(ids(PAGE, "div.x.y"), ["a"]);
    assert_eq!(ids(PAGE, "p"), ["b"]);
    assert_eq!(ids(PAGE, "li"), ["l1", "l2", "l3"]);
}

#[test]
fn combinators_and_lists() {
    assert_eq!(ids(PAGE, "div p"), ["b"]);
    assert_eq!(ids(PAGE, "div > span"), ["c"]);
    assert_eq!(ids(PAGE, "body > p"), Vec::<String>::new());
    assert_eq!(ids(PAGE, "p, span"), ["b", "c"]);
    assert_eq!(ids(PAGE, "body div .y"), ["c"]);
}

#[test]
fn attributes_and_pseudos() {
    assert_eq!(ids(PAGE, "[data-k]"), ["l3"]);
    assert_eq!(ids(PAGE, "[data-k='v-1']"), ["l3"]);
    assert_eq!(ids(PAGE, "a[href$='.pdf']"), ["lnk"]);
    assert_eq!(ids(PAGE, "a[href^=\"/docs\"]"), ["lnk"]);
    assert_eq!(ids(PAGE, "li:first-child"), ["l1"]);
    assert_eq!(ids(PAGE, "li:last-child"), ["l3"]);
    assert_eq!(ids(PAGE, "li:not(:first-child)"), ["l2", "l3"]);
}

#[test]
fn unsupported_is_an_error() {
    let d = parse_html(PAGE).unwrap();
    for s in [
        "",
        "div >",
        "[",
        "a,",
        "p:nope",
        "li:nth-child(x)",
        ":has(:has(p))",
        "p)",
        ":not(",
    ] {
        assert!(d.query_selector_all(d.root(), s).is_err(), "{s}");
    }
    let deep = ":not(".repeat(20) + "p" + &")".repeat(20);
    assert!(d.query_selector_all(d.root(), &deep).is_err());
}

#[test]
fn siblings_and_places() {
    assert_eq!(ids(PAGE, "p + span"), ["c"]);
    assert_eq!(ids(PAGE, "li ~ li"), ["l2", "l3"]);
    assert_eq!(ids(PAGE, "li:nth-child(2)"), ["l2"]);
    assert_eq!(ids(PAGE, "li:nth-child(odd)"), ["l1", "l3"]);
    assert_eq!(ids(PAGE, "li:nth-child(-n + 2)"), ["l1", "l2"]);
    assert_eq!(ids(PAGE, "li:nth-last-child(1)"), ["l3"]);
    assert_eq!(ids(PAGE, "li:nth-child(1 of [data-k])"), ["l3"]);
    assert_eq!(ids(PAGE, "span:first-of-type"), ["c"]);
    assert_eq!(ids(PAGE, "p:only-of-type, li:only-child"), ["b"]);
}

#[test]
fn lists_inside_and_what_is_inside() {
    assert_eq!(ids(PAGE, ":is(p, span):not(.y)"), ["b"]);
    assert_eq!(ids(PAGE, "div:has(> span)"), ["a"]);
    assert_eq!(ids(PAGE, "li:has(+ li)"), ["l1", "l2"]);
    assert_eq!(ids(PAGE, "div:has(p ~ .y)"), ["a"]);
    assert_eq!(ids(PAGE, "span:empty"), ["c"]);
    assert_eq!(
        ids(PAGE, "li:hover, a::before, p:focus"),
        Vec::<String>::new()
    );
}

#[test]
fn escapes_and_case() {
    let page =
        "<div id='a:b' class='w-1/2 é'></div><svg id=s><linearGradient id=g viewBox=1 /></svg>";
    assert_eq!(ids(page, "#a\\:b"), ["a:b"]);
    assert_eq!(ids(page, ".w-1\\/2"), ["a:b"]);
    assert_eq!(ids(page, ".é"), ["a:b"]);
    assert_eq!(ids(page, "#\\61 \\:b"), ["a:b"]);
    assert_eq!(ids(page, "DIV"), ["a:b"]);
    assert_eq!(ids(page, "linearGradient"), ["g"]);
    assert_eq!(ids(page, "lineargradient"), Vec::<String>::new());
}

#[test]
fn fields() {
    let page = "<form><fieldset disabled id=fs><legend><input id=in></legend><input id=off></fieldset>\
        <input type=checkbox id=c checked><input id=t placeholder=x required>\
        <select id=s><option id=o1>one</option><option id=o2>two</option></select></form>";
    assert_eq!(ids(page, ":disabled"), ["fs", "off"]);
    assert_eq!(ids(page, "input:enabled"), ["in", "c", "t"]);
    assert_eq!(ids(page, ":checked"), ["c", "o1"]);
    assert_eq!(ids(page, ":required"), ["t"]);
    assert_eq!(ids(page, ":placeholder-shown"), ["t"]);
}
