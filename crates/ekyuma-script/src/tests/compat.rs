//! Old and odd corners of the web that popular libraries stand on.

use super::{run, text_of};

fn says(body: &str, script: &str) -> String {
    let (rt, r) = run(&format!(
        "<body><pre id=o></pre>{body}<script>const $ = (id) => document.getElementById(id);\
         const say = (...a) => {{ $('o').textContent += a.join(' ') + ';'; }};{script}</script></body>"
    ));
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    text_of(&rt, "o")
}

#[test]
fn the_older_string_functions_browsers_keep_are_there() {
    let said = says(
        "",
        "say('plugin'.substr(1, 3), '  a '.trimLeft().trimRight(), escape('a b'), unescape('%41'));",
    );
    assert_eq!(said, "lug a a%20b A;");
}

#[test]
fn an_animation_library_can_ask_about_styles() {
    let said = says(
        "<div id=d style='opacity: 0.5'></div>",
        "const d = $('d'); say('transform' in d.style, 'webkitTransform' in d.style, 'nonsense' in d.style);\
         const c = getComputedStyle(d); say(c.opacity, c.transform, c.getPropertyValue('z-index'), 'transform' in c);\
         d.style.setProperty('opacity', ''); say(JSON.stringify(d.getAttribute('style')));",
    );
    assert_eq!(said, "true true false;0.5 none auto true;null;");
}

#[test]
fn a_web_object_says_what_it_is() {
    let said = says(
        "<div id=d></div>",
        "const is = (v) => Object.prototype.toString.call(v).slice(8, -1);\
         say(is($('d')), is(document), is(window), is(new FormData()), is(new URLSearchParams()), is(new Blob([])), is($('d').style), is({}), is([]));",
    );
    assert_eq!(
        said,
        "HTMLDivElement HTMLDocument Window FormData URLSearchParams Blob CSSStyleDeclaration Object Array;"
    );
}

#[test]
fn a_function_in_a_block_of_strict_code_stays_in_the_block() {
    let said = says(
        "",
        "(() => { 'use strict';\
           function o() { return 'big'; }\
           function a(e) { if (e) { function o() { return 'inner'; } return o(); } return o(); }\
           say(a(0), a(1)); })();\
         const e = () => 'outer'; class A { m() { if (0) { function e() {} } return e(); } }\
         say(new A().m());\
         function loose() { if (1) { function seen() { return 'seen'; } } return seen(); } say(loose());",
    );
    assert_eq!(said, "big inner;outer;seen;");
}

#[test]
fn computed_style_is_still_an_ordinary_object_to_ask() {
    let said = says(
        "<div id=d style='margin: 1px 2px; opacity: .2 !important'></div>",
        "const c = getComputedStyle($('d'));\
         say(c.marginTop, c.marginLeft, c.opacity, c.hasOwnProperty('nonsense'), c.nonsense, String(c));\
         try { getComputedStyle(null); } catch (e) { say(e.name); }",
    );
    assert_eq!(
        said,
        "1px 2px .2 false  [object CSSStyleDeclaration];TypeError;"
    );
}
