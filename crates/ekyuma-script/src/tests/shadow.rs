//! Shadow trees: apart from the page to its scripts, part of it to whoever looks.

use super::{run, text_of};

#[test]
fn a_shadow_tree_is_apart_to_scripts_and_events_leave_it() {
    let (rt, r) = run(
        "<body><div id=h><em>light</em></div><pre id=o></pre><script>\
         const say = (...a) => { document.getElementById('o').textContent += a.join(' ') + ';'; };\
         const host = document.getElementById('h'); const root = host.attachShadow({ mode: 'open' });\
         root.innerHTML = '<button id=b>go</button><slot></slot>';\
         const b = root.getElementById('b');\
         say(host.shadowRoot === root, root.host === host, b.getRootNode() === root, b.isConnected, b.getRootNode({ composed: true }) === document);\
         say(document.getElementById('b'), document.querySelector('button'), host.children.length);\
         document.addEventListener('click', () => say('heard')); host.addEventListener('note', () => say('note'));\
         b.click(); b.dispatchEvent(new CustomEvent('note', { bubbles: true }));\
         b.dispatchEvent(new CustomEvent('note', { bubbles: true, composed: true }));\
         const closed = document.createElement('div'); closed.attachShadow({ mode: 'closed' }); say(closed.shadowRoot);\
         </script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    // Nothing outside finds what is inside; a plain event stays in the shadow tree unless
    // `composed`, and the two `null`s print as nothing.
    assert_eq!(
        text_of(&rt, "o"),
        "true true true true true;  1;heard;note;;"
    );
    let shown = rt.with_document(|d| {
        let page = d.composed();
        page.inner_html(page.element_by_id("h").unwrap())
    });
    assert_eq!(
        shown,
        "<button id=\"b\">go</button><slot><em>light</em></slot>"
    );
}

#[test]
fn a_slotted_click_goes_through_the_shadow_tree_and_hosts_keep_their_place() {
    let (rt, r) = run(
        "<body><div id=h><button id=b>press</button></div><input id=i><pre id=o></pre><script>\
         const say = (...a) => { document.getElementById('o').textContent += a.join(' ') + ';'; };\
         const host = document.getElementById('h'); const root = host.attachShadow({ mode: 'closed' });\
         root.innerHTML = '<section id=w><slot></slot></section>';\
         root.getElementById('w').addEventListener('click', () => say('wrap'));\
         host.addEventListener('click', () => say('host'));\
         document.getElementById('b').click();\
         try { root.appendChild(host); say('moved'); } catch (e) { say('kept'); }\
         try { document.getElementById('i').attachShadow({ mode: 'open' }); say('took'); } catch (e) { say('refused'); }\
         say(root.querySelectorAll(':root').length, document.querySelectorAll(':root').length);\
         </script></body>",
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(text_of(&rt, "o"), "wrap;host;kept;refused;0 1;");
}

#[test]
fn many_rules_put_in_one_at_a_time_are_taken() {
    let (rt, r) = run("<body><h1>t</h1><script>\
         const s = new CSSStyleSheet({ media: 'print' }); document.adoptedStyleSheets = [s];\
         for (let i = 0; i < 3000; i++) s.insertRule('.c' + i + ' { color: rgb(0, 0, 0); padding: 0 0 0 0; margin: 0; }', i);\
         </script></body>");
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    let css = rt.with_document(|d| {
        let styled = d.for_style();
        styled.text_content(styled.elements_by_tag("style")[0])
    });
    assert!(css.starts_with("@media print {.c0 "), "{}", &css[..40]);
    assert!(css.contains(".c2999 "));
}
