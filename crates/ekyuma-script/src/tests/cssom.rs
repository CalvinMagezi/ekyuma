//! `style.sheet`, `insertRule` and adopted stylesheets, as CSS-in-JS libraries use them.

use super::{run, text_of};
use crate::ScriptRuntime;

/// The page writes what it found into `#o`; a script error fails the test.
fn page(head: &str, script: &str) -> (ScriptRuntime, String) {
    let (rt, r) = run(&format!(
        "<head>{head}</head><body><pre id=o></pre><script>\
         const say = (...a) => {{ document.getElementById('o').textContent += a.join(' ') + ';'; }};{script}</script></body>"
    ));
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    let said = text_of(&rt, "o");
    (rt, said)
}

/// The text of every sheet as whatever draws the page is given it.
fn drawn(rt: &ScriptRuntime) -> String {
    rt.with_document(|d| {
        let styled = d.for_style();
        let sheets = styled.elements_by_tag("style");
        let texts: Vec<_> = sheets.iter().map(|s| styled.text_content(*s)).collect();
        texts.join("|")
    })
}

#[test]
fn rules_inserted_into_a_sheet_are_drawn_and_leave_the_element_empty() {
    let (rt, said) = page(
        "",
        "const tag = document.createElement('style'); say(tag.sheet === null); document.head.appendChild(tag);\
         const s = tag.sheet; s.insertRule('.a { color: red }');\
         s.insertRule('@media (min-width: 1px) { .b { color: blue } }', s.cssRules.length);\
         s.insertRule('.c{content:\"}\"}', 1); s.deleteRule(0);\
         say(s.cssRules.length, s.cssRules[0].selectorText, s.cssRules[1].cssRules[0].style.color, tag.textContent.length);\
         say(document.styleSheets[0] === s, s.ownerNode === tag);\
         for (const bad of ['', '.x', 'a{} b{}']) { try { s.insertRule(bad); say('took', bad); } catch (e) { say(e.name); } }\
         try { s.deleteRule(9); } catch (e) { say(e.name); }",
    );
    assert_eq!(
        said,
        "true;2 .c blue 0;true true;SyntaxError;SyntaxError;SyntaxError;IndexSizeError;"
    );
    assert_eq!(
        drawn(&rt),
        ".c{content:\"}\"}\n@media (min-width: 1px) { .b { color: blue } }"
    );
}

#[test]
fn a_written_sheet_reads_and_changes_what_its_element_said() {
    let (rt, said) = page(
        "<style id=s>/* a */ .a { margin-top: 1px; color: red !important } @keyframes k { from { left: 0 } }</style>",
        "const tag = document.getElementById('s'); const r = tag.sheet.cssRules;\
         say(r.length, r[0].style.marginTop, r[0].style.getPropertyPriority('color'), r[1].name, r[1].cssRules[0].keyText);\
         r[0].style.setProperty('--gap', '2px'); r[0].style.marginTop = ''; say(r[0].style.length);",
    );
    assert_eq!(said, "2 1px important k from;2;");
    assert_eq!(
        drawn(&rt),
        ".a { color: red !important; --gap: 2px; }\n@keyframes k { from { left: 0 } }"
    );
}

#[test]
fn new_text_makes_a_new_sheet_and_disabling_empties_it() {
    let (rt, said) = page(
        "<style id=s>.a{}</style>",
        "const tag = document.getElementById('s'); const old = tag.sheet; old.insertRule('.b{}', 1);\
         tag.textContent = '.c{}'; old.insertRule('.d{}'); say(tag.sheet === old, tag.sheet.cssRules.length);",
    );
    assert_eq!(said, "false 1;");
    assert_eq!(drawn(&rt), ".c{}");
    // One runtime to a thread.
    drop(rt);
    let (rt, _) = page(
        "<style id=s>.a{}</style>",
        "document.getElementById('s').sheet.disabled = true;",
    );
    assert_eq!(drawn(&rt), "");
}

#[test]
fn adopted_sheets_are_drawn_after_the_pages_own() {
    let (rt, said) = page(
        "<style>.a{}</style>",
        "const one = new CSSStyleSheet(); one.replaceSync('.b{}');\
         const two = new CSSStyleSheet(); two.replace('.c{}').then(() => {});\
         document.adoptedStyleSheets = [one]; document.adoptedStyleSheets.push(two);\
         one.insertRule('.d{}'); say(document.adoptedStyleSheets.length, document.styleSheets.length);",
    );
    assert_eq!(said, "2 1;");
    assert_eq!(drawn(&rt), ".a{}|.d{}\n.b{}\n.c{}");
}
