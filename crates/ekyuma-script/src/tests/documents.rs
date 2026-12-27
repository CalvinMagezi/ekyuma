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

#[test]
fn an_iterator_is_never_dropped_while_others_are_made() {
    let said = says(
        "",
        "const d = document.createElement('div'); d.innerHTML = '<a></a><b></b><c></c>';\
         const walk = document.createNodeIterator(d, NodeFilter.SHOW_ELEMENT); walk.nextNode(); walk.nextNode();\
         for (let i = 0; i < 300; i++) document.createNodeIterator(document.createElement('p'));\
         for (let i = 0; i < 300; i++) document.createNodeIterator(d);\
         d.firstChild.remove(); say(walk.nextNode().localName, walk.nextNode().localName);",
    );
    assert_eq!(said, "b c;");
}

#[test]
fn an_iterator_meets_what_replaces_its_node() {
    let said = says(
        "",
        "for (const how of ['replaceWith', 'replaceChild', 'outerHTML']) {\
           const d = document.createElement('div'); d.innerHTML = '<p></p><font><img></font>';\
           const walk = document.createNodeIterator(d, NodeFilter.SHOW_ELEMENT); let n; const seen = [];\
           while ((n = walk.nextNode())) { seen.push(n.localName);\
             if (n.localName !== 'font') continue;\
             if (how === 'replaceWith') n.replaceWith(...n.childNodes);\
             else if (how === 'replaceChild') d.replaceChild(n.firstChild, n);\
             else n.outerHTML = n.innerHTML; }\
           say(seen.join(), d.innerHTML); }",
    );
    assert_eq!(
        said,
        "div,p,font,img <p></p><img>;div,p,font,img <p></p><img>;div,p,font,img <p></p><img>;"
    );
}

#[test]
fn noscript_read_beside_the_page_cannot_turn_into_markup() {
    let said = says(
        "",
        "const d = read('<body><noscript>&lt;/noscript&gt;&lt;img&gt;</noscript>');\
         say(d.body.innerHTML); d.body.innerHTML = '<noscript><b>x</b></noscript>';\
         say(d.querySelectorAll('b').length);",
    );
    assert_eq!(said, "<noscript>&lt;/noscript&gt;&lt;img&gt;</noscript>;1;");
}

#[test]
fn a_script_or_handler_in_a_beside_document_stays_dead() {
    let said = says(
        "",
        "const h = document.implementation.createHTMLDocument(''); const s = h.createElement('script');\
         s.textContent = 'say(\"ran\")'; h.body.appendChild(s); document.body.appendChild(s);\
         read('<b onclick=\"say(1)\">x</b>').querySelector('b').click();\
         h.body.innerHTML = '<b onclick=\"say(2)\">x</b>'; const b = h.body.firstChild; b.click(); b.remove(); b.click();\
         say('quiet');",
    );
    assert_eq!(said, "quiet;");
}

#[test]
fn a_node_taken_out_keeps_its_document_and_one_moved_takes_the_new() {
    let said = says(
        "",
        "customElements.define('x-a', class extends HTMLElement { constructor() { super(); say('made'); } });\
         const d = read('<div></div>'); const inner = d.querySelector('div'); inner.remove();\
         say(inner.ownerDocument === d); inner.innerHTML = '<x-a></x-a>'; say('quiet');\
         const made = d.createElement('p'); document.body.appendChild(made); made.remove();\
         say(made.ownerDocument === document);",
    );
    assert_eq!(said, "true;quiet;true;");
}

#[test]
fn what_a_sanitizer_asks_of_a_list_is_as_in_a_browser() {
    let said = says(
        "<div id=d></div>",
        "say($('d').attributes instanceof NamedNodeMap, $('d').childNodes === $('d').childNodes,\
             document.implementation instanceof DOMImplementation);",
    );
    assert_eq!(said, "true false true;");
}

#[test]
fn markup_written_over_a_node_is_read_as_its_parent_reads_it() {
    let said = says(
        "",
        "const d = read('<svg><g></g></svg>'); d.querySelector('g').outerHTML = '<style><g></g></style><path/><circle/>';\
         const s = d.querySelector('svg'); say(s.childElementCount, s.firstChild.namespaceURI, s.querySelectorAll('g').length);\
         s.insertAdjacentHTML('beforeend', '<rect/>'); say(s.lastChild.namespaceURI);",
    );
    assert_eq!(
        said,
        "3 http://www.w3.org/2000/svg 1;http://www.w3.org/2000/svg;"
    );
}

#[test]
fn noscript_in_a_loose_element_of_the_page_is_written_as_it_is() {
    let said = says(
        "",
        "const d = document.createElement('div'); d.innerHTML = '<noscript><img></noscript>';\
         say(d.firstChild.innerHTML);\
         const f = read('x'); const e = f.createElement('div'); e.innerHTML = '<noscript><img></noscript>';\
         say(e.querySelectorAll('img').length);",
    );
    assert_eq!(said, "<img>;1;");
}

#[test]
fn a_template_emptied_beside_the_page_keeps_its_nodes_dead() {
    let said = says(
        "",
        "const t = read('<template><i onclick=\"say(1)\"></i></template>').querySelector('template');\
         const i = t.content.firstChild; const walk = document.createNodeIterator(t.content, NodeFilter.SHOW_ELEMENT);\
         walk.nextNode(); walk.nextNode(); t.innerHTML = ''; i.click(); say('quiet');\
         const h = document.implementation.createHTMLDocument(''); const s = h.createElement('script');\
         h.body.appendChild(s); document.body.appendChild(s); s.textContent = 'say(\"late\")';\
         const u = h.createElement('script'); h.body.appendChild(u); u.textContent = 'say(\"used\")';\
         document.body.appendChild(u);",
    );
    assert_eq!(said, "quiet;late;");
}
