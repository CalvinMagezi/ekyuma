// Each tag's own interface, as HTML gives it: the members a field, a link or a select has, on that
// element's prototype and nowhere else. Libraries read them from there (React takes the `value`
// setter off `HTMLInputElement.prototype` to type into a field), and tell elements apart by which
// of them an element has.
(function (g) {
  'use strict';
  // `cssom.js`, which runs next, takes the bridge away.
  const { N, wrap, TAG_CLASS, tagClasses, setActivation } = g.__domBridge;
  const HTMLElement = g.HTMLElement;
  const define = (proto, name, desc) => Object.defineProperty(proto, name, { configurable: true, enumerable: true, ...desc });
  const global = (name, value) => Object.defineProperty(g, name, { value, writable: true, configurable: true });
  const attr = (el, name) => N('attr', el.__id, name);
  const setAttr = (el, name, v) => N('setattr', el.__id, name, String(v));
  const toggle = (el, name, on) => { if (on) N('setattr', el.__id, name, ''); else N('rmattr', el.__id, name); };
  const text = (proto, prop, name, missing = '') => define(proto, prop, { get() { const v = attr(this, name); return v === null ? missing : v; }, set(v) { setAttr(this, name, v); } });
  const flag = (proto, prop, name) => define(proto, prop, { get() { return attr(this, name) !== null; }, set(v) { toggle(this, name, v); } });

  // ---- which class a tag gets
  const TAGS = {
    HTMLAnchorElement: 'a', HTMLAreaElement: 'area', HTMLAudioElement: 'audio', HTMLBaseElement: 'base', HTMLBodyElement: 'body',
    HTMLBRElement: 'br', HTMLButtonElement: 'button', HTMLCanvasElement: 'canvas', HTMLDataElement: 'data', HTMLDataListElement: 'datalist',
    HTMLDetailsElement: 'details', HTMLDialogElement: 'dialog', HTMLDivElement: 'div', HTMLDListElement: 'dl', HTMLEmbedElement: 'embed',
    HTMLFieldSetElement: 'fieldset', HTMLFormElement: 'form', HTMLHeadElement: 'head', HTMLHeadingElement: 'h1 h2 h3 h4 h5 h6',
    HTMLHRElement: 'hr', HTMLHtmlElement: 'html', HTMLIFrameElement: 'iframe', HTMLImageElement: 'img', HTMLInputElement: 'input',
    HTMLLabelElement: 'label', HTMLLegendElement: 'legend', HTMLLIElement: 'li', HTMLLinkElement: 'link', HTMLMapElement: 'map',
    HTMLMenuElement: 'menu', HTMLMetaElement: 'meta', HTMLMeterElement: 'meter', HTMLModElement: 'del ins', HTMLObjectElement: 'object',
    HTMLOListElement: 'ol', HTMLOptGroupElement: 'optgroup', HTMLOptionElement: 'option', HTMLOutputElement: 'output',
    HTMLParagraphElement: 'p', HTMLPictureElement: 'picture', HTMLPreElement: 'pre listing xmp', HTMLProgressElement: 'progress',
    HTMLQuoteElement: 'blockquote q', HTMLScriptElement: 'script', HTMLSelectElement: 'select', HTMLSlotElement: 'slot',
    HTMLSourceElement: 'source', HTMLSpanElement: 'span', HTMLStyleElement: 'style', HTMLTableCaptionElement: 'caption',
    HTMLTableCellElement: 'td th', HTMLTableColElement: 'col colgroup', HTMLTableElement: 'table', HTMLTableRowElement: 'tr',
    HTMLTableSectionElement: 'tbody thead tfoot', HTMLTemplateElement: 'template', HTMLTextAreaElement: 'textarea',
    HTMLTimeElement: 'time', HTMLTitleElement: 'title', HTMLTrackElement: 'track', HTMLUListElement: 'ul', HTMLVideoElement: 'video',
  };
  class HTMLMediaElement extends HTMLElement {}
  class HTMLUnknownElement extends HTMLElement {}
  global('HTMLMediaElement', HTMLMediaElement);
  global('HTMLUnknownElement', HTMLUnknownElement);
  const C = Object.create(null);
  for (const [name, tags] of Object.entries(TAGS)) {
    let cls = tagClasses[name];
    if (!cls) {
      const base = name === 'HTMLAudioElement' || name === 'HTMLVideoElement' ? HTMLMediaElement : HTMLElement;
      cls = { [name]: class extends base {} }[name];
    }
    C[name] = cls;
    for (const t of tags.split(' ')) TAG_CLASS[t] = cls;
    global(name, cls);
  }
  Object.setPrototypeOf(C.HTMLAudioElement.prototype, HTMLMediaElement.prototype);
  Object.setPrototypeOf(C.HTMLVideoElement.prototype, HTMLMediaElement.prototype);
  // Elements HTML knows that have no interface of their own.
  for (const t of 'abbr acronym address article aside b basefont bdi bdo big center cite code dd dfn dt em figcaption figure footer header hgroup i kbd main mark nav nobr noembed noframes noscript rb rp rt rtc ruby s samp search section small strike strong sub summary sup tt u var wbr'.split(' ')) TAG_CLASS[t] = HTMLElement;
  const HTMLInput = C.HTMLInputElement.prototype;
  const HTMLArea = C.HTMLTextAreaElement.prototype;
  const HTMLSelect = C.HTMLSelectElement.prototype;
  const HTMLOption = C.HTMLOptionElement.prototype;
  const HTMLButton = C.HTMLButtonElement.prototype;
  const HTMLForm = C.HTMLFormElement.prototype;

  // ---- what the fields hold
  const INPUT_TYPES = new Set('hidden text search tel url email password date month week time datetime-local number range color checkbox radio file submit image reset button'.split(' '));
  const inputType = (el) => { const t = String(attr(el, 'type') || '').toLowerCase(); return INPUT_TYPES.has(t) ? t : 'text'; };
  const typed = (el) => N('getvalue', el.__id);
  define(HTMLInput, 'type', { get() { return inputType(this); }, set(v) { setAttr(this, 'type', v); } });
  define(HTMLInput, 'value', {
    get() {
      const t = inputType(this);
      if (t === 'file') return '';
      const v = typed(this);
      if (v !== null) return v;
      const own = attr(this, 'value');
      return own !== null ? own : t === 'checkbox' || t === 'radio' ? 'on' : '';
    },
    set(v) {
      const t = inputType(this);
      const s = v === null ? '' : String(v);
      // These keep the value in the attribute.
      if (t === 'hidden' || t === 'submit' || t === 'button' || t === 'reset' || t === 'image' || t === 'checkbox' || t === 'radio') setAttr(this, 'value', s);
      else N('setvalue', this.__id, s);
    },
  });
  text(HTMLInput, 'defaultValue', 'value');
  flag(HTMLInput, 'defaultChecked', 'checked');
  const isChecked = (el) => { const c = N('getchecked', el.__id); return c === null ? attr(el, 'checked') !== null : c; };
  // A form and its fields find each other within their own tree, which may not be in the page yet.
  const tree = (el) => { let r = el; while (r.parentNode) r = r.parentNode; return r; };
  // The other radios of a group give up their tick when one takes it.
  const owner = (el) => {
    const named = attr(el, 'form');
    if (named !== null) { const f = tree(el).querySelectorAll('form').find((x) => attr(x, 'id') === named); return f || null; }
    return el.closest('form');
  };
  const group = (el) => {
    const name = attr(el, 'name');
    if (!name) return [];
    const form = owner(el);
    return tree(el).querySelectorAll('input').filter((o) => o !== el && inputType(o) === 'radio' && attr(o, 'name') === name && owner(o) === form);
  };
  const setChecked = (el, on) => {
    N('setchecked', el.__id, !!on);
    if (on && inputType(el) === 'radio') for (const o of group(el)) N('setchecked', o.__id, false);
  };
  define(HTMLInput, 'checked', { get() { return isChecked(this); }, set(v) { setChecked(this, v); } });
  define(HTMLInput, 'valueAsNumber', {
    get() {
      const t = inputType(this);
      const v = this.value;
      if (t === 'number' || t === 'range') return v.trim() === '' ? NaN : Number(v);
      if (t === 'date' || t === 'datetime-local') return v ? Date.parse(t === 'date' ? v + 'T00:00:00Z' : v + 'Z') : NaN;
      if (t === 'time') { const m = /^(\d\d):(\d\d)(?::(\d\d(?:\.\d+)?))?$/.exec(v); return m ? (m[1] * 3600 + m[2] * 60 + Number(m[3] || 0)) * 1000 : NaN; }
      return NaN;
    },
    set(v) {
      const t = inputType(this);
      if (Number.isNaN(Number(v))) { this.value = ''; return; }
      if (t === 'date') this.value = new Date(Number(v)).toISOString().slice(0, 10);
      else if (t === 'datetime-local') this.value = new Date(Number(v)).toISOString().slice(0, 16);
      else if (t === 'time') this.value = new Date(Number(v)).toISOString().slice(11, 16);
      else this.value = String(v);
    },
  });
  define(HTMLInput, 'valueAsDate', {
    get() { const t = inputType(this); if (t !== 'date' && t !== 'time') return null; const n = this.valueAsNumber; return Number.isNaN(n) ? null : new Date(n); },
    set(v) { this.valueAsNumber = v === null ? NaN : v.getTime(); },
  });

  define(HTMLArea, 'type', { get() { return 'textarea'; } });
  define(HTMLArea, 'value', { get() { const v = typed(this); return v !== null ? v : this.textContent; }, set(v) { N('setvalue', this.__id, v === null ? '' : String(v)); } });

  const optionText = (o) => o.textContent.replace(/[\t\n\f\r ]+/g, ' ').trim();
  const optionValue = (o) => { const v = attr(o, 'value'); return v !== null ? v : optionText(o); };
  const selectOf = (o) => { let p = o.parentNode; if (p && p.localName === 'optgroup') p = p.parentNode; return p && p.localName === 'select' ? p : null; };
  // Which options are picked. A script's or the agent's choice is held as the value chosen.
  const picked = (select) => {
    const options = select.querySelectorAll('option');
    const multiple = attr(select, 'multiple') !== null;
    const chosen = typed(select);
    if (chosen !== null) { const i = options.findIndex((o) => optionValue(o) === chosen); return i < 0 ? [] : [options[i]]; }
    const marked = options.filter((o) => attr(o, 'selected') !== null);
    if (multiple) return marked;
    if (marked.length) return [marked[marked.length - 1]];
    const first = options.find((o) => attr(o, 'disabled') === null);
    return first ? [first] : [];
  };
  // Several controls under one name, which for radios has the value of the ticked one.
  const radios = (same) => {
    const list = same.slice();
    list.item = (i) => list[i] ?? null;
    const radio = (x) => x.localName === 'input' && inputType(x) === 'radio';
    Object.defineProperty(list, 'value', {
      configurable: true,
      get() { const on = same.find((x) => radio(x) && isChecked(x)); return on ? on.value : ''; },
      set(v) { const to = same.find((x) => radio(x) && x.value === String(v)); if (to) setChecked(to, true); },
    });
    return list;
  };
  const listOf = (items, extra) => {
    const list = items.slice();
    list.item = (i) => list[i] ?? null;
    const named = (n) => {
      const same = items.filter((x) => attr(x, 'id') === n || attr(x, 'name') === n);
      return same.length > 1 ? radios(same) : same[0] || null;
    };
    list.namedItem = (n) => named(String(n));
    for (const x of items) {
      const n = attr(x, 'name') || attr(x, 'id');
      if (n && !(n in list)) Object.defineProperty(list, n, { configurable: true, get: () => named(n) });
    }
    return Object.assign(list, extra);
  };
  define(HTMLSelect, 'type', { get() { return attr(this, 'multiple') !== null ? 'select-multiple' : 'select-one'; } });
  define(HTMLSelect, 'options', { get() { return listOf(this.querySelectorAll('option')); } });
  define(HTMLSelect, 'length', { get() { return this.querySelectorAll('option').length; } });
  define(HTMLSelect, 'selectedOptions', { get() { return listOf(picked(this)); } });
  define(HTMLSelect, 'selectedIndex', {
    get() { const p = picked(this); return p.length ? this.querySelectorAll('option').indexOf(p[0]) : -1; },
    set(i) { const o = this.querySelectorAll('option')[i]; N('setvalue', this.__id, o ? optionValue(o) : '\u0000none'); },
  });
  define(HTMLSelect, 'value', {
    get() { const p = picked(this); return p.length ? optionValue(p[0]) : ''; },
    set(v) { N('setvalue', this.__id, String(v)); },
  });
  Object.defineProperty(HTMLSelect, 'add', { configurable: true, writable: true, value(o, before) { const at = typeof before === 'number' ? this.querySelectorAll('option')[before] : before; if (at) at.parentNode.insertBefore(o, at); else this.appendChild(o); } });
  Object.defineProperty(HTMLSelect, 'remove', { configurable: true, writable: true, value(i) { if (i === undefined) { N('detach', this.__id); return; } const o = this.querySelectorAll('option')[i]; if (o) o.remove(); } });

  define(HTMLOption, 'value', { get() { return optionValue(this); }, set(v) { setAttr(this, 'value', v); } });
  define(HTMLOption, 'text', { get() { return optionText(this); }, set(v) { this.textContent = v; } });
  define(HTMLOption, 'label', { get() { return attr(this, 'label') ?? optionText(this); }, set(v) { setAttr(this, 'label', v); } });
  flag(HTMLOption, 'defaultSelected', 'selected');
  define(HTMLOption, 'index', { get() { const s = selectOf(this); return s ? s.querySelectorAll('option').indexOf(this) : 0; } });
  define(HTMLOption, 'selected', {
    get() { const s = selectOf(this); return s ? picked(s).includes(this) : attr(this, 'selected') !== null; },
    set(v) {
      const s = selectOf(this);
      if (!s || attr(s, 'multiple') !== null) { toggle(this, 'selected', v); return; }
      if (v) N('setvalue', s.__id, optionValue(this));
    },
  });

  define(HTMLButton, 'type', { get() { const t = String(attr(this, 'type') || '').toLowerCase(); return t === 'reset' || t === 'button' ? t : 'submit'; }, set(v) { setAttr(this, 'type', v); } });
  text(HTMLButton, 'value', 'value');
  for (const name of ['HTMLDataElement', 'HTMLOutputElement', 'HTMLParamElement']) if (C[name]) text(C[name].prototype, 'value', 'value');
  for (const name of ['HTMLLIElement', 'HTMLProgressElement', 'HTMLMeterElement']) {
    define(C[name].prototype, 'value', { get() { const v = Number(attr(this, 'value')); return Number.isNaN(v) ? 0 : v; }, set(v) { setAttr(this, 'value', v); } });
  }
  define(C.HTMLOutputElement.prototype, 'value', { get() { return this.textContent; }, set(v) { this.textContent = v; } });
  for (const proto of [HTMLInput, HTMLArea, HTMLSelect, HTMLButton, C.HTMLOutputElement.prototype, C.HTMLFieldSetElement.prototype]) {
    define(proto, 'form', { get() { return owner(this); } });
  }
  define(HTMLOption, 'form', { get() { const s = selectOf(this); return s ? owner(s) : null; } });

  // ---- labels
  const LABELABLE = 'button,input:not([type=hidden]),meter,output,progress,select,textarea';
  const labelled = (label) => {
    const id = attr(label, 'for');
    if (id !== null) { const el = g.document.getElementById(id); return el && el.matches('button,input,meter,output,progress,select,textarea') ? el : null; }
    return label.querySelector(LABELABLE);
  };
  define(C.HTMLLabelElement.prototype, 'control', { get() { return labelled(this); } });
  define(C.HTMLLabelElement.prototype, 'htmlFor', { get() { return attr(this, 'for') ?? ''; }, set(v) { setAttr(this, 'for', v); } });

  // ---- forms
  define(HTMLForm, 'elements', {
    get() {
      const id = attr(this, 'id');
      const all = tree(this).querySelectorAll('input,select,textarea,button,fieldset,output,object');
      return listOf(all.filter((el) => (attr(el, 'form') === null ? el.closest('form') === this : attr(el, 'form') === id)));
    },
  });
  define(HTMLForm, 'length', { get() { return this.elements.length; } });
  Object.defineProperty(HTMLForm, 'submit', { configurable: true, writable: true, value() { N('submit', this.__id); } });
  Object.defineProperty(HTMLForm, 'reset', {
    configurable: true, writable: true,
    value() {
      const ev = new g.Event('reset', { bubbles: true, cancelable: true });
      if (!this.dispatchEvent(ev)) return;
      for (const f of this.elements) {
        if (f.localName === 'input' && (f.type === 'checkbox' || f.type === 'radio')) N('setchecked', f.__id, attr(f, 'checked') !== null);
        // Forgetting what was written, not writing the default over it: a hidden field's own
        // value and a select's marked options show again.
        else if (f.localName === 'input' || f.localName === 'textarea' || f.localName === 'select') N('unsetvalue', f.__id);
      }
    },
  });
  define(HTMLForm, 'method', { get() { const m = String(attr(this, 'method') || '').toLowerCase(); return m === 'post' || m === 'dialog' ? m : 'get'; }, set(v) { setAttr(this, 'method', v); } });

  // ---- addresses, which an element gives back whole
  const parse = (v) => { try { return N('urlparse', v, N('base')); } catch (_e) { return null; } };
  const address = (proto, prop, name, missing) => define(proto, prop, {
    get() { const v = attr(this, name); if (v === null) return missing ? missing() : ''; const p = parse(v); return p ? p[0] : v; },
    set(v) { setAttr(this, name, v); },
  });
  for (const cls of ['HTMLAnchorElement', 'HTMLAreaElement']) {
    const proto = C[cls].prototype;
    address(proto, 'href', 'href');
    const PARTS = ['origin', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'username', 'password'];
    const AT = { origin: 1, protocol: 2, host: 3, hostname: 4, port: 5, pathname: 6, search: 7, hash: 8, username: 9, password: 10 };
    for (const part of PARTS) {
      define(proto, part, {
        get() { const v = attr(this, 'href'); const p = v === null ? null : parse(v); return p ? p[AT[part]] : part === 'protocol' ? ':' : ''; },
        set: part === 'origin' ? undefined : function (v) {
          const at = attr(this, 'href'); const p = at === null ? null : parse(at);
          if (p) setAttr(this, 'href', N('urlset', p[0], part, String(v))[0]);
        },
      });
    }
    Object.defineProperty(proto, 'toString', { configurable: true, writable: true, value() { return this.href; } });
    text(proto, 'download', 'download');
  }
  address(C.HTMLLinkElement.prototype, 'href', 'href');
  address(C.HTMLBaseElement.prototype, 'href', 'href', () => g.location.href);
  for (const cls of ['HTMLImageElement', 'HTMLScriptElement', 'HTMLIFrameElement', 'HTMLSourceElement', 'HTMLEmbedElement', 'HTMLTrackElement', 'HTMLAudioElement', 'HTMLVideoElement', 'HTMLInputElement']) address(C[cls].prototype, 'src', 'src');
  address(HTMLForm, 'action', 'action', () => g.location.href);
  address(HTMLInput, 'formAction', 'formaction', () => g.location.href);
  address(HTMLButton, 'formAction', 'formaction', () => g.location.href);

  // ---- what a click does before and after the listeners hear it
  const interactive = 'a[href],button,input,select,textarea,label,details';
  setActivation((target, ev) => {
    if (target.nodeType !== 1) return null;
    if (target.localName === 'input') {
      const type = inputType(target);
      if (type !== 'checkbox' && type !== 'radio') return null;
      if (attr(target, 'disabled') !== null) return null;
      const before = isChecked(target);
      const others = type === 'radio' ? group(target).filter(isChecked) : [];
      setChecked(target, type === 'radio' ? true : !before);
      return (cancelled) => {
        if (cancelled) {
          N('setchecked', target.__id, before);
          for (const o of others) N('setchecked', o.__id, true);
        } else if (before !== isChecked(target) && target.isConnected) {
          target.dispatchEvent(new g.Event('input', { bubbles: true }));
          target.dispatchEvent(new g.Event('change', { bubbles: true }));
        }
      };
    }
    // A click on a label is a click on the field it names.
    for (let n = target; n && n.nodeType === 1; n = n.parentNode) {
      if (n.localName === 'label') {
        const control = labelled(n);
        if (!control || control === target || control.contains(target)) return null;
        return (cancelled) => { if (!cancelled) control.click(); };
      }
      if (n.matches(interactive)) return null;
    }
    return null;
  });
})(globalThis);
