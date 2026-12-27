//! Documents beside the page's own, and what HTML sanitizers stand on.

use super::{run, text_of};

fn says(body: &str, script: &str) -> String {
    let (rt, r) = run(&format!(
        "<body><pre id=o></pre>{body}<script>const $ = (id) => document.getElementById(id);\
         const say = (...a) => {{ $('o').textContent += a.join(' ') + ';'; }};\
         const read = (s) => new DOMParser().parseFromString(s, 'text/html');{script}</script></body>"
    ));
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    text_of(&rt, "o")
}

#[test]
fn a_parsed_document_is_its_own() {
    let said = says(
        "<p id=here></p>",
        "const d = read('<title>T</title><meta charset=utf-8><p id=in>x</p>');\
         say(d.nodeType, d.title, d.head.children.length, d.body.innerHTML);\
         say(d.getElementById('in').ownerDocument === d, $('in') === null, d.getElementById('here'));\
         say(d.createElement('b').ownerDocument === d, document.ownerDocument, $('here').ownerDocument === document);\
         say(JSON.stringify(d.cookie), d.defaultView);\
         const h = document.implementation.createHTMLDocument('H'); h.body.innerHTML = '<i>y</i>';\
         say(h.title, h.body.innerHTML, document.querySelectorAll('i').length);",
    );
    assert_eq!(
        said,
        "9 T 2 <p id=\"in\">x</p>;true true ;true  true;\"\" ;H <i>y</i> 0;"
    );
}

#[test]
fn what_a_parsed_document_holds_never_runs() {
    let said = says(
        "",
        "const d = read('<body><script>say(\"parsed\")<\\/script>');\
         document.body.appendChild(d.querySelector('script'));\
         const t = document.createElement('div'); t.innerHTML = '<script>say(\"inner\")<\\/script>';\
         document.body.appendChild(t.firstChild.cloneNode(true));\
         const h = document.implementation.createHTMLDocument(''); h.body.innerHTML = '<script>say(\"held\")<\\/script>';\
         document.body.appendChild(document.importNode(h.querySelector('script'), true));\
         const made = h.createElement('script'); made.textContent = 'say(\"made\")'; document.body.appendChild(made);",
    );
    assert_eq!(said, "made;");
}

#[test]
fn nothing_in_another_document_is_upgraded() {
    let said = says(
        "",
        "customElements.define('x-a', class extends HTMLElement { constructor() { super(); say('made'); } });\
         const d = read('<x-a></x-a>'); d.body.innerHTML = '<x-a></x-a>'; d.createElement('x-a');\
         d.body.firstChild.cloneNode(true); d.importNode(d.body.firstChild, true); say('quiet');\
         document.importNode(d.body.firstChild, true);",
    );
    assert_eq!(said, "quiet;made;");
}

#[test]
fn an_iterator_keeps_its_place_when_a_sanitizer_takes_its_node() {
    let said = says(
        "",
        "const d = document.createElement('div'); d.innerHTML = '<a></a><b><c></c></b><e></e>';\
         const walk = document.createNodeIterator(d, NodeFilter.SHOW_ELEMENT); let n;\
         while ((n = walk.nextNode())) { say(n.localName);\
           if (n.localName === 'b') { while (n.firstChild) d.insertBefore(n.firstChild, n.nextSibling); n.remove(); }\
           if (n.localName === 'a') n.remove(); }\
         say(d.innerHTML);",
    );
    assert_eq!(said, "div;a;b;c;e;<c></c><e></e>;");
}

#[test]
fn a_form_hides_nothing_by_giving_new_lists() {
    let said = says(
        "",
        "const d = document.createElement('div'); d.innerHTML = '<form a=1></form>'; const f = d.firstChild;\
         say(f.childNodes === f.childNodes, f.attributes === f.attributes);\
         f.appendChild(document.createElement('input')); f.setAttribute('b', '2');\
         say(f.childNodes.length, f.attributes.length);",
    );
    assert_eq!(said, "true true;1 2;");
}

#[test]
fn a_sanitizer_can_read_an_svg_as_a_document() {
    let said = says(
        "",
        "const d = new DOMParser().parseFromString('<?xml version=\"1.0\"?><svg viewBox=\"0 0 1 1\"><path/></svg>', 'image/svg+xml');\
         say(d.documentElement.localName, d.documentElement.namespaceURI, d.documentElement.getAttributeNode('viewBox').name);\
         try { read('x'); new DOMParser().parseFromString('x', 'text/plain'); } catch (e) { say(e.name); }",
    );
    assert_eq!(said, "svg http://www.w3.org/2000/svg viewBox;TypeError;");
}
