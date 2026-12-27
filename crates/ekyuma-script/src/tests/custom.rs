//! Custom elements, as web component libraries use them.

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
fn an_element_is_upgraded_and_told_what_happens_to_it() {
    let said = says(
        "<x-hi id=h name=ada></x-hi>",
        "class Hi extends HTMLElement {\
           static get observedAttributes() { return ['name']; }\
           seen = 0;\
           constructor() { super(); say('made', this.localName); }\
           connectedCallback() { say('in'); this.textContent = 'hi ' + this.getAttribute('name'); }\
           disconnectedCallback() { say('out'); }\
           attributeChangedCallback(n, was, is) { say(n, was, is); }\
         }\
         customElements.whenDefined('x-hi').then(() => say('defined'));\
         customElements.define('x-hi', Hi);\
         const h = $('h'); say(h instanceof Hi, h.seen, h.textContent);\
         h.setAttribute('name', 'grace'); h.setAttribute('other', '1'); h.remove(); document.body.appendChild(h);",
    );
    assert_eq!(
        said,
        "made x-hi;name  ada;in;true 0 hi ada;name ada grace;out;in;defined;"
    );
}

#[test]
fn elements_made_later_are_upgraded_wherever_they_go() {
    let said = says(
        "<template id=t><x-b></x-b></template><div id=d></div>",
        "class B extends HTMLElement {\
           connectedCallback() { say('in', this.parentNode.id || this.parentNode.nodeName); }\
         }\
         customElements.define('x-b', B);\
         say(document.createElement('x-b') instanceof B, new B().localName);\
         $('d').innerHTML = '<x-b></x-b>';\
         const copy = document.importNode($('t').content, true); say(copy.firstChild instanceof B);\
         const host = document.createElement('div'); const root = host.attachShadow({ mode: 'open' });\
         root.innerHTML = '<x-b></x-b>'; say(root.firstChild instanceof B); document.body.appendChild(host);\
         say($('t').content.firstChild instanceof B, customElements.get('x-b') === B);\
         try { new HTMLElement(); } catch (e) { say(e.name); }\
         try { customElements.define('x-b', class extends HTMLElement {}); } catch (e) { say(e.name); }",
    );
    assert_eq!(
        said,
        "true x-b;in d;true;true;in #document-fragment;false true;TypeError;NotSupportedError;"
    );
}

#[test]
fn a_form_takes_what_its_elements_give_and_a_page_may_put_its_own_methods() {
    let said = says(
        "<form id=f><input name=a value=1><x-f name=b></x-f></form>",
        "class F extends HTMLElement { static formAssociated = true;\
           constructor() { super(); this.i = this.attachInternals(); }\
           connectedCallback() { this.i.setFormValue('2'); say(this.i.form.id); } }\
         customElements.define('x-f', F);\
         const f = $('f'); f.addEventListener('formdata', (e) => e.formData.append('c', '3'));\
         say(new URLSearchParams(new FormData(f)).toString());\
         f.reportValidity = () => false; say(f.reportValidity());\
         say(document.createElement('button').validity.valid);",
    );
    assert_eq!(said, "f;a=1&b=2&c=3;false;true;");
}

#[test]
fn a_click_is_composed_so_a_component_library_can_follow_it_out_of_a_shadow_tree() {
    let said = says(
        "<div id=h></div>",
        "const root = $('h').attachShadow({ mode: 'open' }); root.innerHTML = '<button>go</button>';\
         root.firstChild.addEventListener('click', (e) => say(e.composed, e.composedPath().at(-1) === window));\
         root.firstChild.click();",
    );
    assert_eq!(said, "true true;");
}

#[test]
fn a_deep_tree_of_components_draws_to_the_bottom() {
    let said = says(
        "<x-n n=60></x-n>",
        "customElements.define('x-n', class extends HTMLElement {\
           connectedCallback() { const n = +this.getAttribute('n');\
             if (n) this.innerHTML = '<x-n n=' + (n - 1) + '></x-n>'; else say('bottom'); } });",
    );
    assert_eq!(said, "bottom;");
}

#[test]
fn elements_are_upgraded_when_a_browser_would_upgrade_them() {
    let said = says(
        "<template id=t><x-a></x-a></template>",
        "const early = document.createElement('x-a'); const loose = document.createElement('div'); loose.append(early);\
         class A extends HTMLElement {} customElements.define('x-a', A);\
         say(early instanceof A);\
         const d = document.createElement('div'); d.innerHTML = '<x-a></x-a>'; say(d.firstChild instanceof A);\
         say($('t').content.cloneNode(true).firstChild instanceof A);\
         say(document.importNode($('t').content, true).firstChild instanceof A);\
         say(d.cloneNode(true).firstChild instanceof A);\
         say(document.createElementNS('http://www.w3.org/1999/xhtml', 'x-a') instanceof A);\
         document.body.append(loose); say(early instanceof A);",
    );
    assert_eq!(said, "false;true;false;true;true;true;true;");
}

#[test]
fn a_form_asks_its_components_whether_it_may_be_sent() {
    let said = says(
        "<form id=f><x-f></x-f></form>",
        "let i; customElements.define('x-f', class extends HTMLElement { static formAssociated = true;\
           constructor() { super(); i = this.attachInternals(); } });\
         say($('f').checkValidity()); i.setValidity({ valueMissing: true }, 'need');\
         say($('f').checkValidity()); i.setValidity({}); say($('f').reportValidity());",
    );
    assert_eq!(said, "true;false;true;");
}
