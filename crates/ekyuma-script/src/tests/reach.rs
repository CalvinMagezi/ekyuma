//! Smaller things pages lean on.

use super::{no_net, run, text_of};

fn says(body: &str, script: &str) -> String {
    let (mut rt, r) = run(&format!(
        "<body><pre id=o></pre>{body}<script>const say = (...a) => {{ document.getElementById('o').textContent += a.join(' ') + ';'; }};{script}</script></body>"
    ));
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    rt.settle(1000, &mut no_net());
    text_of(&rt, "o")
}

#[test]
fn an_element_is_a_name_on_window_unless_something_else_is() {
    let said = says(
        "<div id=chart></div><div id=location></div>",
        "say(chart.tagName, window.chart === document.getElementById('chart'), 'chart' in window, typeof nothing, typeof location.href);\
         var chart = 5; say(chart, window instanceof Object, typeof window.addEventListener);",
    );
    assert_eq!(said, "DIV true true undefined string;5 true function;");
}

#[test]
fn an_element_an_earlier_script_made_is_a_name_too() {
    let said = says(
        "<script>document.body.insertAdjacentHTML('beforeend', '<div id=later></div>')</script>",
        "say(later.tagName, window.later.id);",
    );
    assert_eq!(said, "DIV later;");
}

#[test]
fn focus_moves_when_a_script_asks() {
    let said = says(
        "<input id=a><input id=b>",
        "say(document.activeElement.tagName); b.addEventListener('focus', () => say('focused'));\
         document.getElementById('b').focus(); say(document.activeElement.id); b.blur(); say(document.activeElement.tagName);",
    );
    assert_eq!(said, "BODY;focused;b;BODY;");
}

#[test]
fn a_range_and_the_selection_hold_text() {
    let said = says(
        "<p id=p>one <b id=b>two</b> three</p>",
        "const r = document.createRange(); r.selectNodeContents(p); say(r.toString());\
         r.setStart(p.firstChild, 2); r.setEnd(b.firstChild, 2); say(r.toString());\
         const s = getSelection(); say(s.type, s.rangeCount); s.selectAllChildren(b); say(s.toString(), s.type, s.anchorNode === b);\
         s.removeAllRanges(); say(s.rangeCount, window.getSelection() === s);\
         say(p.compareDocumentPosition(b), b.compareDocumentPosition(p), p.firstChild.compareDocumentPosition(b), b.compareDocumentPosition(p.firstChild));",
    );
    assert_eq!(
        said,
        "one two three;e tw;None 0;two Range true;0 true;20 10 4 2;"
    );
}

#[test]
fn css_is_asked_about_and_xml_is_written() {
    let said = says(
        "<div id=d><br><svg id=s width=10><rect x=1></rect></svg>a &amp; b</div>",
        "say(CSS.supports('display', 'grid'), CSS.supports('(position: sticky) and (not (nonsense: 1))'), CSS.supports('nonsense', '1'), CSS.supports('selector(a > b)'), CSS.supports('--x', '1'));\
         say(new XMLSerializer().serializeToString(d));",
    );
    assert_eq!(
        said,
        "true true false true true;<div xmlns=\"http://www.w3.org/1999/xhtml\" id=\"d\"><br /><svg xmlns=\"http://www.w3.org/2000/svg\" id=\"s\" width=\"10\"><rect x=\"1\"/></svg>a &amp; b</div>;"
    );
}

#[test]
fn a_chart_library_draws_on_a_canvas_and_goes_on() {
    let said = says(
        "<canvas id=c></canvas><div id=d></div>",
        "const x = c.getContext('2d'); x.font = '20px serif'; x.beginPath(); x.moveTo(0, 0); x.fillRect(0, 0, 1, 1);\
         say(x.measureText('abcd').width, x.getImageData(0, 0, 2, 2).data.length, c.getContext('2d') === x, c.getContext('webgl'), d.getContext && d.getContext('2d'), c.toDataURL());",
    );
    assert_eq!(said, "40 16 true   data:,;");
}

#[test]
fn an_uncaught_error_in_a_listener_reaches_window() {
    let (mut rt, _) = run(
        "<body><pre id=o></pre><script>const say = (t) => { document.getElementById('o').textContent += t + ';'; };\
         window.onerror = (message) => say('handler ' + message);\
         window.addEventListener('error', (e) => say('listener ' + e.error.message));\
         window.addEventListener('error', () => { throw new Error('again') });\
         document.addEventListener('ping', () => { throw new Error('boom') });\
         document.dispatchEvent(new Event('ping'));</script>",
    );
    rt.settle(1000, &mut no_net());
    assert_eq!(
        text_of(&rt, "o"),
        "handler Uncaught Error: boom;listener boom;"
    );
}
