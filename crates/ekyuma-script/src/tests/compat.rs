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
    assert_eq!(said, "true false false;0.5 none auto true;null;");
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
