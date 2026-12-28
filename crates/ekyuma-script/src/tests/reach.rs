//! Smaller things pages lean on.

use super::{no_net, run, text_of};

fn says(body: &str, script: &str) -> String {
    let (mut rt, r) = run(&format!(
        "<body><pre id=o></pre>{body}<script>const say = (...a) => {{ document.getElementById('o').textContent += a.join(' ') + ';'; }}; const el = (id) => document.getElementById(id);{script}</script></body>"
    ));
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    rt.settle(1000, &mut no_net());
    text_of(&rt, "o")
}

#[test]
fn focus_moves_when_a_script_asks() {
    let said = says(
        "<input id=a><input id=b>",
        "const b = el('b'); say(document.activeElement.tagName); b.addEventListener('focus', () => say('focused'));\
         document.getElementById('b').focus(); say(document.activeElement.id); b.blur(); say(document.activeElement.tagName);",
    );
    assert_eq!(said, "BODY;focused;b;BODY;");
}

#[test]
fn a_range_and_the_selection_hold_text() {
    let said = says(
        "<p id=p>one <b id=b>two</b> three</p>",
        "const p = el('p'); const b = el('b'); const r = document.createRange(); r.selectNodeContents(p); say(r.toString());\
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
         say(new XMLSerializer().serializeToString(el('d')));",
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
        "const c = el('c'); const d = el('d'); const x = c.getContext('2d'); x.font = '20px serif'; x.beginPath(); x.moveTo(0, 0); x.fillRect(0, 0, 1, 1);\
         say(x.measureText('abcd').width, x.getImageData(0, 0, 2, 2).data.length, c.getContext('2d') === x, c.getContext('webgl'), d.getContext && d.getContext('2d'), c.toDataURL(), c.width, c.height);",
    );
    assert_eq!(said, "40 16 true   data:, 300 150;");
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

#[test]
fn a_thrown_value_of_any_kind_leaves_events_running_and_a_script_error_is_told() {
    let (mut rt, _) = run(
        "<body><pre id=o></pre><script>const say = (t) => { document.getElementById('o').textContent += t + ';'; };\
         window.addEventListener('error', (e) => say(e.message));\
         document.addEventListener('ping', () => { throw Object.create(null) });\
         document.addEventListener('ping', () => say('next listener'));\
         document.dispatchEvent(new Event('ping')); say('went on');</script>\
         <script>throw new Error('top')</script>",
    );
    rt.settle(1000, &mut no_net());
    assert_eq!(
        text_of(&rt, "o"),
        "Uncaught exception;next listener;went on;Uncaught Error: top;"
    );
}

#[test]
fn a_large_range_is_read_in_one_pass_and_outlives_what_was_in_it() {
    let said = says(
        "<div id=d></div>",
        "const d = document.getElementById('d'); d.innerHTML = 'x<b></b>'.repeat(3000);\
         const r = document.createRange(); r.selectNodeContents(d); say(r.toString().length);\
         r.setStart(d.firstChild, 1); r.setEnd(d.lastChild, 0); say(r.toString().length);\
         d.textContent = ''; say(r.toString().length);\
         let told = 0; document.addEventListener('selectionchange', () => { told += 1; getSelection().collapse(d, 0); });\
         getSelection().collapse(d, 0); setTimeout(() => say('told', told), 50);",
    );
    assert_eq!(said, "3000;2999;0;told 1;");
}
