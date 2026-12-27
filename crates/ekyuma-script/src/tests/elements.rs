//! Each tag's own interface, and what an event answers, as page libraries rely on them.

use super::{run, text_of};

/// The page writes what it found into `#o`; a script error fails the test.
fn says(body: &str, script: &str) -> String {
    let (rt, r) = run(&format!(
        "<body><pre id=o></pre>{body}<script>const $ = (id) => document.getElementById(id);\
         const say = (...a) => {{ $('o').textContent += a.join(' ') + ';'; }};{script}</script></body>"
    ));
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    text_of(&rt, "o")
}

#[test]
fn a_fields_members_are_on_its_own_interface() {
    let said = says(
        "<input id=i value=a><textarea id=t>b</textarea><div id=d></div>",
        "const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;\
         set.call($('i'), 'typed'); say($('i').value, $('i').defaultValue, $('i').type);\
         say(Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').get.call($('t')));\
         say('value' in $('d'), 'checked' in $('d'), 'value' in $('i'), $('d') instanceof HTMLDivElement);",
    );
    assert_eq!(said, "typed a text;b;false false true true;");
}

#[test]
fn a_select_answers_with_what_is_picked() {
    let said = says(
        "<form id=f><select id=s name=s><option>one</option><option value=2 selected>two</option></select></form>",
        "const s = $('s'); say(s.value, s.selectedIndex, s.options.length, s.selectedOptions[0].text);\
         s.selectedIndex = 0; say(s.value, s.options[0].selected, s.options[1].selected);\
         s.value = 'nothing'; say(s.value === '', s.selectedIndex);\
         s.options[1].selected = true; say(new FormData($('f')).get('s'), $('f').elements.s === s);",
    );
    assert_eq!(said, "2 1 2 two;one true false;true -1;2 true;");
}

#[test]
fn ticks_happen_around_the_click() {
    let said = says(
        "<input type=checkbox id=c><label id=l for=c>name</label>\
         <input type=radio name=g id=a checked><input type=radio name=g id=b>",
        "const c = $('c'); const heard = [];\
         for (const t of ['click', 'input', 'change']) c.addEventListener(t, () => heard.push(t + ':' + c.checked));\
         c.click(); say(...heard); heard.length = 0;\
         $('l').click(); say(c.checked);\
         c.addEventListener('click', (e) => e.preventDefault(), { once: true }); heard.length = 0; c.click(); say(c.checked, ...heard);\
         $('b').click(); say($('a').checked, $('b').checked); $('a').checked = true; say($('b').checked);",
    );
    assert_eq!(
        said,
        "click:true input:true change:true;false;false click:true;false true;false;"
    );
}

#[test]
fn a_page_may_lay_its_own_current_target_over_an_event() {
    let said = says(
        "<div id=d><button id=b></button></div>",
        "document.addEventListener('click', (e) => {\
           let at = e.target; Object.defineProperty(e, 'currentTarget', { configurable: true, get: () => at });\
           say(e.currentTarget.id, e.eventPhase);\
         });\
         $('d').addEventListener('click', (e) => say(e.currentTarget.id, e.eventPhase));\
         $('b').click();\
         const c = new AbortController(); $('d').addEventListener('click', () => say('gone'), { signal: c.signal });\
         c.abort(); $('d').dispatchEvent(new Event('click'));",
    );
    assert_eq!(said, "d 3;b 3;d 2;");
}

#[test]
fn a_link_gives_its_address_whole_and_in_parts() {
    let said = says(
        "<a id=a href='../c?x=1#y'>c</a><img id=i src=p.png><form id=f></form>",
        "const a = $('a'); say(a.href, a.pathname, a.search, a.hash, a.host, a.protocol, a.origin, String(a) === a.href);\
         say($('i').src); say($('f').action, $('f').method);",
    );
    assert_eq!(
        said,
        "https://app.example.com/c?x=1#y /c ?x=1 #y app.example.com https: https://app.example.com true;\
         https://app.example.com/a/p.png;https://app.example.com/a/b?q=1#h get;"
    );
}

#[test]
fn svg_elements_keep_their_names_and_are_told_apart() {
    let said = says(
        "<svg id=s viewBox='0 0 1 1'><path id=p /></svg>",
        "const ns = 'http://www.w3.org/2000/svg';\
         const made = document.createElementNS(ns, 'linearGradient'); made.setAttribute('gradientUnits', 'userSpaceOnUse'); $('s').appendChild(made);\
         say(made instanceof SVGElement, made.tagName, made.namespaceURI === ns, made.getAttribute('gradientUnits'), made.ownerSVGElement === $('s'));\
         say($('p') instanceof SVGElement, $('p') instanceof HTMLElement, $('s').getAttribute('viewBox'), $('s').outerHTML.includes('<linearGradient gradientUnits='));",
    );
    assert_eq!(
        said,
        "true linearGradient true userSpaceOnUse true;true false 0 0 1 1 true;"
    );
}

#[test]
fn an_address_can_be_written_part_by_part() {
    let said = says(
        "<a id=a href='/c?x=1#y'>c</a>",
        "const a = $('a'); a.search = '?z=2'; a.hash = ''; a.pathname = '/d e'; say(a.getAttribute('href'));\
         const u = new URL('https://example.com/p'); u.searchParams.set('q', 'a b&c'); u.searchParams.append('n', \"it's (1)\");\
         say(u.href, u.search);\
         u.search = 'k=1'; say(u.searchParams.get('k'), u.searchParams.has('q'));\
         u.port = '8443'; u.hash = 'top'; u.protocol = 'gopher'; say(u.toString());\
         u.href = 'https://example.org/?w=2'; say(u.host, u.searchParams.get('w'), URL.canParse('nope'), URL.parse('nope'));\
         say(new URLSearchParams(new URLSearchParams('a=1&a=2')).toString(), new URLSearchParams({ b: 3 }).size);",
    );
    assert_eq!(
        said,
        "https://app.example.com/d%20e?z=2;\
         https://example.com/p?q=a+b%26c&n=it%27s+%281%29 ?q=a+b%26c&n=it%27s+%281%29;\
         1 false;https://example.com:8443/p?k=1#top;example.org 2 false ;a=1&a=2 1;"
    );
}

#[test]
fn a_form_not_yet_in_the_page_still_knows_its_fields() {
    let said = says(
        "",
        "const f = document.createElement('form');\
         f.innerHTML = '<input name=q value=a><input type=radio name=g value=a><input type=radio name=g value=b checked>';\
         say(f.elements.length, new URLSearchParams(new FormData(f)).toString());\
         say(f.elements.g.value, f.elements.namedItem('g').length, f.elements.q.value);\
         f.elements.g.value = 'a'; say(f.elements.g[0].checked, f.elements.g[1].checked, f.elements.g[0].form === f);",
    );
    assert_eq!(said, "3 q=a&g=b;b 2 a;true false true;");
}

#[test]
fn reset_forgets_what_was_written() {
    let said = says(
        "<form id=f><input name=t value=a><input type=hidden id=h name=h><select id=s name=s multiple><option>a</option></select>\
         <select id=m name=m><option>x</option><option selected>y</option></select></form>",
        "$('f').elements.t.value = 'typed'; $('m').value = 'x'; $('f').reset();\
         say($('f').elements.t.value, $('m').value, $('s').selectedIndex);\
         $('h').value = '42'; say($('h').value, new URLSearchParams(new FormData($('f'))).toString());",
    );
    assert_eq!(said, "a y -1;42 t=a&h=42&m=y;");
}

#[test]
fn members_are_read_off_the_prototype_a_browser_has_them_on() {
    let said = says(
        "<div id=d><span>a</span>b<!--c--></div>",
        "const get = (C, n) => Object.getOwnPropertyDescriptor(C.prototype, n).get;\
         const d = $('d'); say(get(Node, 'parentNode').call(d) === document.body, get(Element, 'firstElementChild').call(d).tagName,\
         get(Element, 'children').call(d).length, typeof get(HTMLElement, 'offsetWidth'), 'click' in Element.prototype,\
         Element.prototype.querySelectorAll.call(d, 'span').length, document.children.length, 'adoptedStyleSheets' in Document.prototype);\
         const t = d.childNodes[1]; t.appendData('cd'); const rest = t.splitText(1); say(t.data, rest.data, d.childNodes.length);\
         rest.remove(); say(t.previousElementSibling.tagName, d.textContent);",
    );
    assert_eq!(said, "true SPAN 1 function false 1 1 true;b cd 4;SPAN ab;");
}

#[test]
fn a_tree_is_walked_and_filtered() {
    let said = says(
        "<div id=d><p>a<b>b</b></p><ul><li>c</li></ul></div>",
        "const d = $('d');\
         const w = document.createTreeWalker(d, NodeFilter.SHOW_ELEMENT, { acceptNode: (n) => n.tagName === 'UL' ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT });\
         const seen = []; while (w.nextNode()) seen.push(w.currentNode.tagName); say(...seen);\
         say(w.previousNode().tagName, w.parentNode().tagName, w.lastChild().tagName, String(w.previousSibling()), w.currentNode.tagName);\
         const texts = document.createNodeIterator(d, NodeFilter.SHOW_TEXT); const read = []; let n;\
         while ((n = texts.nextNode())) read.push(n.data); say(...read); say(texts.previousNode().data, texts.previousNode().data);",
    );
    assert_eq!(said, "P B;P DIV P null P;a b c;c b;");
}

#[test]
fn a_selector_asks_what_the_fields_hold_now() {
    let said = says(
        "<form id=f><input type=checkbox id=c><input id=t placeholder=x><input id=d disabled>\
         <select><option>a</option><option id=b>b</option></select></form>",
        "const f = $('f'); const all = (s) => f.querySelectorAll(s).map((e) => e.id || e.tagName).join();\
         say(all(':checked'), all(':placeholder-shown'), all(':disabled'));\
         $('c').checked = true; $('t').value = 'y'; $('b').selected = true;\
         say(all(':checked'), all(':placeholder-shown') === '', $('c').matches(':enabled:checked'), $('t').closest('form:has(> :checked)').id);",
    );
    assert_eq!(said, "OPTION t d;c,b true true f;");
}
