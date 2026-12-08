// The page's view of the world. Written in JavaScript over one native, `__ek(op, ...args)`, which
// reaches the Rust arena DOM. Nodes are numbers there; wrappers here are cached by number so a node
// is always the same object.
(function (g) {
  'use strict';
  const ek = g.__ek;
  delete g.__ek;
  const N = (op, ...a) => ek(op, ...a);
  const cache = new Map();
  const listeners = new Map();
  let now = 0;
  let nextTimer = 1;
  const timers = [];
  let seed = N('seed') >>> 0 || 1;

  class EventTarget {
    addEventListener(type, fn, opts) {
      if (typeof fn !== 'function' && !(fn && typeof fn.handleEvent === 'function')) return;
      const capture = typeof opts === 'boolean' ? opts : !!(opts && opts.capture);
      const once = !!(opts && typeof opts === 'object' && opts.once);
      const key = this === g ? -2 : this.__id;
      let byType = listeners.get(key);
      if (!byType) listeners.set(key, (byType = new Map()));
      let list = byType.get(type);
      if (!list) byType.set(type, (list = []));
      if (!list.some((l) => l.fn === fn && l.capture === capture)) list.push({ fn, capture, once });
    }
    removeEventListener(type, fn, opts) {
      const capture = typeof opts === 'boolean' ? opts : !!(opts && opts.capture);
      const byType = listeners.get(this === g ? -2 : this.__id);
      const list = byType && byType.get(type);
      if (list) {
        const i = list.findIndex((l) => l.fn === fn && l.capture === capture);
        if (i >= 0) list.splice(i, 1);
      }
    }
    dispatchEvent(ev) {
      ev.target = this;
      const path = [];
      for (let n = this; n; n = n.parentNode) path.push(n);
      if (path[path.length - 1] === document) path.push(g);
      ev.__path = path;
      // capture, target, bubble
      for (let i = path.length - 1; i > 0 && !ev.__stop; i--) fire(path[i], ev, true);
      if (!ev.__stop) fire(this, ev, null);
      if (ev.bubbles) for (let i = 1; i < path.length && !ev.__stop; i++) fire(path[i], ev, false);
      ev.currentTarget = null;
      return !ev.defaultPrevented;
    }
  }

  function fire(node, ev, capturePhase) {
    ev.currentTarget = node;
    const key = node === g ? -2 : node.__id;
    const byType = listeners.get(key);
    const list = byType && byType.get(ev.type);
    if (list) {
      for (const l of list.slice()) {
        if (capturePhase !== null && l.capture !== capturePhase) continue;
        if (l.once) node.removeEventListener(ev.type, l.fn, l.capture);
        try {
          if (typeof l.fn === 'function') l.fn.call(node, ev);
          else l.fn.handleEvent(ev);
        } catch (e) {
          N('error', String(e && e.message || e));
        }
        if (ev.__stopNow) { ev.__stop = true; return; }
      }
    }
    if (capturePhase !== true && node !== g && node.nodeType === 1) {
      const code = N('attr', node.__id, 'on' + ev.type);
      if (code !== null) {
        try {
          const f = new Function('event', code);
          if (f.call(node, ev) === false) ev.preventDefault();
        } catch (e) {
          N('error', String(e && e.message || e));
        }
      }
    }
  }

  class Event {
    constructor(type, init) {
      this.type = String(type);
      this.bubbles = !!(init && init.bubbles);
      this.cancelable = !!(init && init.cancelable);
      this.defaultPrevented = false;
      this.target = null;
      this.currentTarget = null;
      this.isTrusted = false;
      this.timeStamp = now;
    }
    preventDefault() { if (this.cancelable) this.defaultPrevented = true; }
    stopPropagation() { this.__stop = true; }
    stopImmediatePropagation() { this.__stop = true; this.__stopNow = true; }
    composedPath() { return (this.__path || []).slice(); }
  }
  class CustomEvent extends Event {
    constructor(type, init) { super(type, init); this.detail = init && init.detail !== undefined ? init.detail : null; }
  }
  class UIEvent extends Event {}
  class MouseEvent extends UIEvent {
    constructor(type, init) { super(type, init); this.button = (init && init.button) || 0; this.detail = (init && init.detail) || 0; }
  }
  class KeyboardEvent extends UIEvent {
    constructor(type, init) { super(type, init); this.key = (init && init.key) || ''; this.code = (init && init.code) || ''; }
  }
  class InputEvent extends UIEvent {
    constructor(type, init) { super(type, init); this.data = (init && init.data) || null; }
  }

  const proto = { 1: null, 3: null, 8: null, 9: null, 10: null };
  class Node extends EventTarget {
    get nodeType() { return N('type', this.__id); }
    get parentNode() { return wrap(N('parent', this.__id)); }
    get parentElement() { const p = this.parentNode; return p && p.nodeType === 1 ? p : null; }
    get firstChild() { return wrap(N('first', this.__id)); }
    get lastChild() { return wrap(N('last', this.__id)); }
    get nextSibling() { return wrap(N('next', this.__id)); }
    get previousSibling() { return wrap(N('prev', this.__id)); }
    get childNodes() { const out = []; for (let c = this.firstChild; c; c = c.nextSibling) out.push(c); return out; }
    get children() { return this.childNodes.filter((c) => c.nodeType === 1); }
    get firstElementChild() { return this.children[0] || null; }
    get lastElementChild() { const c = this.children; return c[c.length - 1] || null; }
    get nextElementSibling() { let n = this.nextSibling; while (n && n.nodeType !== 1) n = n.nextSibling; return n; }
    get previousElementSibling() { let n = this.previousSibling; while (n && n.nodeType !== 1) n = n.previousSibling; return n; }
    get childElementCount() { return this.children.length; }
    get ownerDocument() { return document; }
    get isConnected() { for (let n = this; n; n = n.parentNode) if (n === document) return true; return false; }
    get textContent() { return this.nodeType === 3 || this.nodeType === 8 ? N('data', this.__id) : N('text', this.__id); }
    set textContent(v) { N('settext', this.__id, v == null ? '' : String(v)); }
    get nodeValue() { return this.nodeType === 3 || this.nodeType === 8 ? N('data', this.__id) : null; }
    set nodeValue(v) { if (this.nodeType === 3 || this.nodeType === 8) N('setdata', this.__id, String(v)); }
    get nodeName() { return this.nodeType === 1 ? this.tagName : this.nodeType === 3 ? '#text' : this.nodeType === 8 ? '#comment' : '#document'; }
    appendChild(c) { N('append', this.__id, c.__id); return c; }
    insertBefore(c, ref) { N('insert', this.__id, c.__id, ref ? ref.__id : -1); return c; }
    removeChild(c) { if (c.parentNode !== this) throw new Error('NotFoundError: not a child'); N('detach', c.__id); return c; }
    replaceChild(n, old) { this.insertBefore(n, old); this.removeChild(old); return old; }
    remove() { N('detach', this.__id); }
    contains(o) { for (let n = o; n; n = n.parentNode) if (n === this) return true; return false; }
    hasChildNodes() { return this.firstChild !== null; }
    cloneNode(deep) { return wrap(N('clone', this.__id, !!deep)); }
    getRootNode() { let n = this; while (n.parentNode) n = n.parentNode; return n; }
    append(...xs) { for (const x of xs) this.appendChild(typeof x === 'object' ? x : document.createTextNode(String(x))); }
    prepend(...xs) { const f = this.firstChild; for (const x of xs) this.insertBefore(typeof x === 'object' ? x : document.createTextNode(String(x)), f); }
    before(...xs) { const p = this.parentNode; if (p) for (const x of xs) p.insertBefore(typeof x === 'object' ? x : document.createTextNode(String(x)), this); }
    after(...xs) { const p = this.parentNode; const n = this.nextSibling; if (p) for (const x of xs) p.insertBefore(typeof x === 'object' ? x : document.createTextNode(String(x)), n); }
    replaceWith(...xs) { this.before(...xs); this.remove(); }
    replaceChildren(...xs) { this.textContent = ''; this.append(...xs); }
    querySelector(s) { return wrap(N('qs', this.__id, String(s), true)[0] ?? -1); }
    querySelectorAll(s) { return N('qs', this.__id, String(s), false).map(wrap); }
    getElementsByTagName(t) { return t === '*' ? this.querySelectorAll('*') : this.querySelectorAll(String(t)); }
    getElementsByClassName(c) { return this.querySelectorAll(String(c).split(/\s+/).filter(Boolean).map((x) => '.' + x).join('')); }
  }
  Node.ELEMENT_NODE = 1; Node.TEXT_NODE = 3; Node.COMMENT_NODE = 8; Node.DOCUMENT_NODE = 9;

  class CharacterData extends Node {
    get data() { return N('data', this.__id); }
    set data(v) { N('setdata', this.__id, String(v)); }
    get length() { return this.data.length; }
  }
  class Text extends CharacterData {}
  class Comment extends CharacterData {}

  const DOM_STRING_ATTRS = ['id', 'title', 'lang', 'dir', 'name', 'type', 'href', 'src', 'alt', 'placeholder', 'rel', 'target', 'action', 'method', 'for', 'role', 'content', 'htmlFor:for', 'className:class', 'tabIndex:tabindex', 'accessKey:accesskey', 'acceptCharset:accept-charset'];
  const BOOL_ATTRS = ['disabled', 'hidden', 'readonly:readOnly', 'required', 'multiple', 'selected', 'autofocus', 'open', 'checked:defaultChecked', 'async', 'defer'];

  function styleProxy(el) {
    const read = () => { const m = new Map(); for (const part of (N('attr', el.__id, 'style') || '').split(';')) { const i = part.indexOf(':'); if (i > 0) m.set(part.slice(0, i).trim().toLowerCase(), part.slice(i + 1).trim()); } return m; };
    const write = (m) => { const s = [...m].map(([k, v]) => k + ': ' + v + ';').join(' '); if (s) N('setattr', el.__id, 'style', s); else N('rmattr', el.__id, 'style'); };
    const kebab = (k) => k.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase());
    return new Proxy({}, {
      get(_, k) {
        if (k === 'cssText') return N('attr', el.__id, 'style') || '';
        if (k === 'setProperty') return (p, v) => { const m = read(); m.set(String(p).toLowerCase(), String(v)); write(m); };
        if (k === 'removeProperty') return (p) => { const m = read(); const old = m.get(String(p).toLowerCase()) || ''; m.delete(String(p).toLowerCase()); write(m); return old; };
        if (k === 'getPropertyValue') return (p) => read().get(String(p).toLowerCase()) || '';
        if (typeof k !== 'string') return undefined;
        return read().get(kebab(k)) || '';
      },
      set(_, k, v) {
        if (k === 'cssText') { if (v) N('setattr', el.__id, 'style', String(v)); else N('rmattr', el.__id, 'style'); return true; }
        const m = read();
        if (v === '' || v == null) m.delete(kebab(String(k))); else m.set(kebab(String(k)), String(v));
        write(m);
        return true;
      },
    });
  }

  function classList(el) {
    const get = () => (N('attr', el.__id, 'class') || '').split(/\s+/).filter(Boolean);
    const set = (a) => N('setattr', el.__id, 'class', a.join(' '));
    return {
      get length() { return get().length; },
      contains: (c) => get().includes(c),
      add: (...cs) => { const a = get(); for (const c of cs) if (!a.includes(c)) a.push(c); set(a); },
      remove: (...cs) => set(get().filter((c) => !cs.includes(c))),
      toggle: (c, force) => { const a = get(); const has = a.includes(c); const want = force === undefined ? !has : !!force; if (want && !has) a.push(c); if (!want && has) a.splice(a.indexOf(c), 1); set(a); return want; },
      replace: (o, n) => { const a = get(); const i = a.indexOf(o); if (i < 0) return false; a[i] = n; set(a); return true; },
      item: (i) => get()[i] ?? null,
      toString: () => get().join(' '),
      [Symbol.iterator]: () => get()[Symbol.iterator](),
    };
  }

  class Element extends Node {
    get tagName() { return N('tag', this.__id).toUpperCase(); }
    get localName() { return N('tag', this.__id); }
    get id() { return N('attr', this.__id, 'id') || ''; }
    set id(v) { N('setattr', this.__id, 'id', String(v)); }
    get className() { return N('attr', this.__id, 'class') || ''; }
    set className(v) { N('setattr', this.__id, 'class', String(v)); }
    get classList() { return classList(this); }
    get style() { return styleProxy(this); }
    get dataset() {
      const el = this;
      return new Proxy({}, {
        get: (_, k) => (typeof k === 'string' ? N('attr', el.__id, 'data-' + k.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase())) ?? undefined : undefined),
        set: (_, k, v) => { N('setattr', el.__id, 'data-' + String(k).replace(/[A-Z]/g, (c) => '-' + c.toLowerCase()), String(v)); return true; },
        deleteProperty: (_, k) => { N('rmattr', el.__id, 'data-' + String(k).replace(/[A-Z]/g, (c) => '-' + c.toLowerCase())); return true; },
        has: (_, k) => typeof k === 'string' && N('attr', el.__id, 'data-' + k.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase())) !== null,
      });
    }
    get attributes() { const a = N('attrs', this.__id); const out = []; for (let i = 0; i < a.length; i += 2) out.push({ name: a[i], value: a[i + 1] }); return out; }
    getAttribute(n) { return N('attr', this.__id, String(n).toLowerCase()); }
    setAttribute(n, v) { N('setattr', this.__id, String(n).toLowerCase(), String(v)); }
    removeAttribute(n) { N('rmattr', this.__id, String(n).toLowerCase()); }
    hasAttribute(n) { return N('attr', this.__id, String(n).toLowerCase()) !== null; }
    toggleAttribute(n, force) { const has = this.hasAttribute(n); const want = force === undefined ? !has : !!force; if (want && !has) this.setAttribute(n, ''); if (!want && has) this.removeAttribute(n); return want; }
    getAttributeNames() { return this.attributes.map((a) => a.name); }
    get innerHTML() { return N('inner', this.__id); }
    set innerHTML(v) { N('setinner', this.__id, String(v)); }
    get outerHTML() { return N('outer', this.__id); }
    get innerText() { return this.textContent; }
    set innerText(v) { this.textContent = v; }
    matches(s) { return N('matches', this.__id, String(s)); }
    closest(s) { return wrap(N('closest', this.__id, String(s))); }
    click() { if (this.disabled) return; if (!api.click(this.__id)) N('defaultclick', this.__id); }
    focus() {}
    blur() {}
    scrollIntoView() {}
    getBoundingClientRect() { return { x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 }; }
    get value() { const v = N('getvalue', this.__id); return v === null ? (this.localName === 'textarea' ? this.textContent : (N('attr', this.__id, 'value') ?? '')) : v; }
    set value(v) { N('setvalue', this.__id, String(v)); }
    get checked() { const c = N('getchecked', this.__id); return c === null ? N('attr', this.__id, 'checked') !== null : c; }
    set checked(v) { N('setchecked', this.__id, !!v); }
    get form() { return this.closest('form'); }
    get options() { return this.querySelectorAll('option'); }
    get selectedIndex() { const o = this.options; const v = this.value; return o.findIndex((x) => x.value === v); }
    submit() { N('submit', this.__id); }
    get offsetWidth() { return 0; } get offsetHeight() { return 0; } get clientWidth() { return 0; } get clientHeight() { return 0; }
  }
  for (const spec of DOM_STRING_ATTRS) {
    const [prop, attr] = spec.includes(':') ? spec.split(':') : [spec, spec];
    if (!Object.getOwnPropertyDescriptor(Element.prototype, prop)) {
      Object.defineProperty(Element.prototype, prop, {
        get() { return N('attr', this.__id, attr) ?? ''; },
        set(v) { N('setattr', this.__id, attr, String(v)); },
        configurable: true,
      });
    }
  }
  for (const spec of BOOL_ATTRS) {
    const [attr, prop] = spec.includes(':') ? spec.split(':') : [spec, spec];
    Object.defineProperty(Element.prototype, prop === attr ? attr : prop, {
      get() { return N('attr', this.__id, attr) !== null; },
      set(v) { if (v) N('setattr', this.__id, attr, ''); else N('rmattr', this.__id, attr); },
      configurable: true,
    });
  }
  Object.defineProperty(Element.prototype, 'text', { get() { return this.textContent; }, set(v) { this.textContent = v; }, configurable: true });
  class HTMLElement extends Element {}
  class Document extends Node {
    get documentElement() { return wrap(N('qs', 0, 'html', true)[0] ?? -1); }
    get head() { return wrap(N('qs', 0, 'head', true)[0] ?? -1); }
    get body() { return wrap(N('qs', 0, 'body', true)[0] ?? -1); }
    get title() { const t = wrap(N('qs', 0, 'title', true)[0] ?? -1); return t ? t.textContent.trim().replace(/\s+/g, ' ') : ''; }
    set title(v) { let t = wrap(N('qs', 0, 'title', true)[0] ?? -1); if (!t) { t = this.createElement('title'); const h = this.head; if (h) h.appendChild(t); } t.textContent = String(v); }
    get readyState() { return state; }
    get cookie() { return ''; }
    set cookie(_v) {}
    get URL() { return g.location.href; }
    get location() { return g.location; }
    get defaultView() { return g; }
    get activeElement() { return this.body; }
    get currentScript() { return currentScript; }
    createElement(t) { return wrap(N('create', String(t))); }
    createTextNode(s) { return wrap(N('textnode', String(s))); }
    createComment(s) { return wrap(N('commentnode', String(s))); }
    createDocumentFragment() { return this.createElement('template'); }
    getElementById(i) { return wrap(N('byid', String(i))); }
    createEvent(t) { return new Event(''); }
    hasFocus() { return true; }
  }

  function wrap(id) {
    if (id === undefined || id === null || id < 0) return null;
    let w = cache.get(id);
    if (!w) {
      const t = N('type', id);
      const P = t === 1 ? HTMLElement : t === 3 ? Text : t === 8 ? Comment : t === 9 ? Document : Node;
      w = Object.create(P.prototype);
      Object.defineProperty(w, '__id', { value: id });
      cache.set(id, w);
    }
    return w;
  }

  let state = 'loading';
  let currentScript = null;
  const document = wrap(0);
  g.window = g; g.self = g; g.top = g; g.parent = g; g.frames = g;
  g.document = document;
  for (const [k, v] of Object.entries({ EventTarget, Event, CustomEvent, UIEvent, MouseEvent, KeyboardEvent, InputEvent, Node, CharacterData, Text, Comment, Element, HTMLElement, Document })) {
    Object.defineProperty(g, k, { value: v, writable: true, configurable: true });
  }
  // Window is an event target: borrow the methods.
  for (const m of ['addEventListener', 'removeEventListener', 'dispatchEvent']) g[m] = EventTarget.prototype[m];
  Object.defineProperty(document, '__setState', { value: (s) => { state = s; } });
  Object.defineProperty(g, '__ekSetScript', { value: (id) => { currentScript = wrap(id); } });

  const part = (n) => N('urlpart', n);
  g.location = {
    get href() { return part('href'); }, set href(v) { N('nav', String(v)); },
    get origin() { return part('origin'); }, get protocol() { return part('protocol'); },
    get host() { return part('host'); }, get hostname() { return part('hostname'); },
    get port() { return part('port'); }, get pathname() { return part('pathname'); },
    get search() { return part('search'); }, get hash() { return part('hash'); },
    assign(v) { N('nav', String(v)); }, replace(v) { N('nav', String(v)); }, reload() {}, toString() { return part('href'); },
  };
  g.history = { length: 1, state: null, pushState() {}, replaceState() {}, back() {}, forward() {}, go() {} };
  g.navigator = { userAgent: N('useragent'), language: 'en', languages: ['en'], platform: '', onLine: true, cookieEnabled: false, webdriver: false };
  g.screen = { width: 1280, height: 800, availWidth: 1280, availHeight: 800, colorDepth: 24 };
  g.innerWidth = 1280; g.innerHeight = 800; g.devicePixelRatio = 1; g.scrollX = 0; g.scrollY = 0;
  g.scrollTo = g.scroll = g.scrollBy = g.focus = g.blur = () => {};
  g.getComputedStyle = () => ({ getPropertyValue: () => '', display: '', visibility: '' });
  g.matchMedia = (q) => ({ matches: false, media: String(q), addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} });
  g.MutationObserver = class { observe() {} disconnect() {} takeRecords() { return []; } };
  g.ResizeObserver = g.IntersectionObserver = g.MutationObserver;

  const console = {};
  for (const level of ['log', 'info', 'debug', 'warn', 'error', 'trace']) {
    console[level] = (...a) => N('log', level, a.map((x) => { try { return typeof x === 'string' ? x : JSON.stringify(x); } catch (_e) { return String(x); } }).join(' '));
  }
  console.assert = (c, ...a) => { if (!c) console.error('Assertion failed', ...a); };
  console.dir = console.table = console.group = console.groupEnd = console.time = console.timeEnd = () => {};
  g.console = console;

  const store = () => {
    const m = new Map();
    return {
      get length() { return m.size; },
      getItem: (k) => (m.has(String(k)) ? m.get(String(k)) : null),
      setItem: (k, v) => { m.set(String(k), String(v)); },
      removeItem: (k) => { m.delete(String(k)); },
      clear: () => m.clear(),
      key: (i) => [...m.keys()][i] ?? null,
    };
  };
  g.localStorage = store();
  g.sessionStorage = store();

  // Timers run on a virtual clock the host advances; nothing waits for real time.
  g.setTimeout = (fn, ms, ...a) => { const id = nextTimer++; timers.push({ id, at: now + Math.max(0, +ms || 0), fn, a, every: -1 }); return id; };
  g.setInterval = (fn, ms, ...a) => { const id = nextTimer++; const d = Math.max(1, +ms || 0); timers.push({ id, at: now + d, fn, a, every: d }); return id; };
  g.clearTimeout = g.clearInterval = (id) => { const i = timers.findIndex((t) => t.id === id); if (i >= 0) timers.splice(i, 1); };
  g.requestAnimationFrame = (fn) => g.setTimeout(() => fn(now), 16);
  g.cancelAnimationFrame = g.clearTimeout;
  g.requestIdleCallback = (fn) => g.setTimeout(() => fn({ didTimeout: false, timeRemaining: () => 0 }), 1);
  g.cancelIdleCallback = g.clearTimeout;
  if (typeof g.queueMicrotask !== 'function') g.queueMicrotask = (f) => Promise.resolve().then(f);
  g.performance = { now: () => now, timeOrigin: N('epoch'), mark() {}, measure() {} };
  // ---- network: requests go to the host, which applies the policy door; replies come back through
  // `__ek.deliver`. Nothing here opens a connection.
  class Headers {
    constructor(init) {
      this.__m = new Map();
      if (init instanceof Headers) init.forEach((v, k) => this.set(k, v));
      else if (Array.isArray(init)) for (const [k, v] of init) this.append(k, v);
      else if (init && typeof init === 'object') for (const k of Object.keys(init)) this.set(k, init[k]);
    }
    append(k, v) { k = String(k).toLowerCase(); const old = this.__m.get(k); this.__m.set(k, old === undefined ? String(v) : old + ', ' + String(v)); }
    set(k, v) { this.__m.set(String(k).toLowerCase(), String(v)); }
    get(k) { const v = this.__m.get(String(k).toLowerCase()); return v === undefined ? null : v; }
    has(k) { return this.__m.has(String(k).toLowerCase()); }
    delete(k) { this.__m.delete(String(k).toLowerCase()); }
    forEach(f) { for (const [k, v] of this.__m) f(v, k, this); }
    entries() { return this.__m.entries(); }
    keys() { return this.__m.keys(); }
    values() { return this.__m.values(); }
    [Symbol.iterator]() { return this.__m.entries(); }
  }
  class Response {
    constructor(body, init) {
      init = init || {};
      this.__body = body == null ? '' : String(body);
      this.status = init.status === undefined ? 200 : init.status;
      this.statusText = init.statusText || '';
      this.ok = this.status >= 200 && this.status < 300;
      this.headers = new Headers(init.headers);
      this.url = init.url || '';
      this.redirected = false;
      this.type = 'basic';
      this.bodyUsed = false;
    }
    text() { this.bodyUsed = true; return Promise.resolve(this.__body); }
    json() { this.bodyUsed = true; try { return Promise.resolve(JSON.parse(this.__body)); } catch (e) { return Promise.reject(e); } }
    clone() { return new Response(this.__body, { status: this.status, statusText: this.statusText, headers: this.headers, url: this.url }); }
    arrayBuffer() { return Promise.reject(new TypeError('binary bodies are not supported')); }
    blob() { return Promise.reject(new TypeError('binary bodies are not supported')); }
  }
  class URLSearchParams {
    constructor(init) {
      this.__l = [];
      if (typeof init === 'string') {
        for (const part of init.replace(/^\?/, '').split('&')) {
          if (!part) continue;
          const i = part.indexOf('=');
          const dec = (x) => { try { return decodeURIComponent(x.replace(/\+/g, ' ')); } catch (_e) { return x; } };
          this.__l.push([dec(i < 0 ? part : part.slice(0, i)), i < 0 ? '' : dec(part.slice(i + 1))]);
        }
      } else if (Array.isArray(init)) for (const [k, v] of init) this.__l.push([String(k), String(v)]);
      else if (init && typeof init === 'object') for (const k of Object.keys(init)) this.__l.push([k, String(init[k])]);
    }
    append(k, v) { this.__l.push([String(k), String(v)]); }
    delete(k) { this.__l = this.__l.filter((p) => p[0] !== k); }
    get(k) { const p = this.__l.find((x) => x[0] === k); return p ? p[1] : null; }
    getAll(k) { return this.__l.filter((p) => p[0] === k).map((p) => p[1]); }
    has(k) { return this.__l.some((p) => p[0] === k); }
    set(k, v) { const i = this.__l.findIndex((p) => p[0] === k); if (i < 0) this.__l.push([String(k), String(v)]); else { this.__l[i][1] = String(v); this.__l = this.__l.filter((p, j) => p[0] !== k || j === i); } }
    forEach(f) { for (const [k, v] of this.__l) f(v, k, this); }
    entries() { return this.__l[Symbol.iterator](); }
    keys() { return this.__l.map((p) => p[0])[Symbol.iterator](); }
    values() { return this.__l.map((p) => p[1])[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
    toString() { const e = (x) => encodeURIComponent(x).replace(/%20/g, '+'); return this.__l.map(([k, v]) => e(k) + '=' + e(v)).join('&'); }
  }
  class URL {
    constructor(url, base) {
      const p = N('urlparse', String(url), base === undefined ? undefined : String(base));
      [this.href, this.origin, this.protocol, this.host, this.hostname, this.port, this.pathname, this.search, this.hash, this.username, this.password] = p;
      this.searchParams = new URLSearchParams(this.search);
    }
    toString() { return this.href; }
    toJSON() { return this.href; }
  }
  g.Headers = Headers; g.Response = Response; g.URLSearchParams = URLSearchParams; g.URL = URL;
  g.Request = class Request {
    constructor(input, init) {
      init = init || {};
      this.url = typeof input === 'object' && input !== null && 'url' in input ? input.url : String(input);
      this.method = String(init.method || (input && input.method) || 'GET').toUpperCase();
      this.headers = new Headers(init.headers || (input && input.headers));
      this.body = init.body === undefined ? (input && input.body) : init.body;
    }
  };
  g.AbortController = class AbortController {
    constructor() { const l = []; this.signal = { aborted: false, addEventListener: (_t, f) => l.push(f), removeEventListener() {}, throwIfAborted() { if (this.aborted) throw new Error('aborted'); } }; this.__l = l; }
    abort() { this.signal.aborted = true; for (const f of this.__l) { try { f(); } catch (_e) {} } }
  };
  const inflight = new Map();
  function sendRequest(method, url, headers, body, done) {
    const flat = [];
    for (const [k, v] of headers) flat.push(String(k), String(v));
    const id = N('fetch', method, String(url), flat, body === null || body === undefined ? null : String(body));
    inflight.set(id, done);
  }
  g.fetch = (input, init) => new Promise((resolve, reject) => {
    try {
      init = init || {};
      const req = typeof input === 'object' && input !== null ? input : null;
      const url = req && 'url' in req ? req.url : String(input);
      const method = String(init.method || (req && req.method) || 'GET').toUpperCase();
      const headers = new Headers(init.headers || (req && req.headers));
      let body = init.body !== undefined ? init.body : req && req.body;
      if (body instanceof URLSearchParams) { if (!headers.has('content-type')) headers.set('content-type', 'application/x-www-form-urlencoded;charset=UTF-8'); body = body.toString(); }
      else if (body !== undefined && body !== null && typeof body !== 'string') { throw new TypeError('only text request bodies are supported'); }
      if (typeof body === 'string' && !headers.has('content-type')) headers.set('content-type', 'text/plain;charset=UTF-8');
      if (init.signal && init.signal.aborted) throw new Error('The operation was aborted');
      sendRequest(method, url, headers, body === undefined ? null : body, (ok, status, text, finalUrl, hs) => {
        if (!ok) { reject(new TypeError(text || 'network error')); return; }
        const r = new Response(text, { status, headers: hs, url: finalUrl });
        resolve(r);
      });
    } catch (e) { reject(e); }
  });
  g.XMLHttpRequest = class XMLHttpRequest extends EventTarget {
    constructor() { super(); this.readyState = 0; this.status = 0; this.statusText = ''; this.responseText = ''; this.response = ''; this.responseURL = ''; this.responseType = ''; this.__h = new Headers(); this.__rh = new Headers(); this.timeout = 0; this.withCredentials = false; }
    open(method, url, async) { if (async === false) throw new Error('synchronous requests are not supported'); this.__m = String(method).toUpperCase(); this.__u = String(url); this.readyState = 1; this.__ready(); }
    setRequestHeader(k, v) { this.__h.append(k, v); }
    getResponseHeader(k) { return this.__rh.get(k); }
    getAllResponseHeaders() { let s = ''; this.__rh.forEach((v, k) => { s += k + ': ' + v + '\r\n'; }); return s; }
    overrideMimeType() {}
    abort() { this.__aborted = true; }
    __ready() { const f = this.onreadystatechange; if (typeof f === 'function') { try { f.call(this); } catch (e) { N('error', String(e && e.message || e)); } } this.dispatchEvent(new Event('readystatechange')); }
    __fire(t) { const f = this['on' + t]; const ev = new Event(t); if (typeof f === 'function') { try { f.call(this, ev); } catch (e) { N('error', String(e && e.message || e)); } } this.dispatchEvent(ev); }
    send(body) {
      sendRequest(this.__m, this.__u, this.__h, body === undefined ? null : body, (ok, status, text, finalUrl, hs) => {
        if (this.__aborted) return;
        if (!ok) { this.readyState = 4; this.__ready(); this.__fire('error'); this.__fire('loadend'); return; }
        this.status = status; this.statusText = ''; this.responseURL = finalUrl; this.__rh = hs;
        this.responseText = text; this.response = this.responseType === 'json' ? (() => { try { return JSON.parse(text); } catch (_e) { return null; } })() : text;
        this.readyState = 4; this.__ready(); this.__fire('load'); this.__fire('loadend');
      });
    }
  };
  g.XMLHttpRequest.UNSENT = 0; g.XMLHttpRequest.OPENED = 1; g.XMLHttpRequest.DONE = 4;
  g.WebSocket = class { constructor() { throw new TypeError('WebSocket is not available'); } };
  g.Worker = class { constructor() { throw new TypeError('Worker is not available'); } };
  g.alert = g.confirm = g.prompt = () => undefined;

  // Deterministic Math.random: the seed is a run input.
  Math.random = () => { seed ^= seed << 13; seed >>>= 0; seed ^= seed >>> 17; seed ^= seed << 5; seed >>>= 0; return seed / 4294967296; };

  const api = {
      deliver(id, ok, status, text, finalUrl, flat) {
        const done = inflight.get(id);
        inflight.delete(id);
        if (!done) return;
        const hs = new Headers();
        for (let i = 0; i + 1 < flat.length; i += 2) hs.append(flat[i], flat[i + 1]);
        done(ok, status, text, finalUrl, hs);
      },
      advance(ms) {
        const target = now + ms;
        let fired = 0;
        for (;;) {
          let best = -1;
          for (let i = 0; i < timers.length; i++) if (timers[i].at <= target && (best < 0 || timers[i].at < timers[best].at)) best = i;
          if (best < 0 || fired++ >= 10000) break;
          const t = timers[best];
          now = Math.max(now, t.at);
          if (t.every >= 0) t.at = now + t.every; else timers.splice(best, 1);
          try { t.fn(...t.a); } catch (e) { N('error', String(e && e.message || e)); }
          N('tick');
        }
        now = target;
        return fired;
      },
      pending() { return timers.length; },
      click(id) {
        const el = wrap(id);
        const ev = new MouseEvent('click', { bubbles: true, cancelable: true });
        ev.isTrusted = true;
        el.dispatchEvent(ev);
        return ev.defaultPrevented;
      },
      fireInput(id) {
        const el = wrap(id);
        const ev = new InputEvent('input', { bubbles: true });
        el.dispatchEvent(ev);
        el.dispatchEvent(new Event('change', { bubbles: true }));
      },
      lifecycle() {
        document.__setState('interactive');
        document.dispatchEvent(new Event('DOMContentLoaded', { bubbles: true }));
        document.__setState('complete');
        g.dispatchEvent(new Event('load'));
      },
      setScript(id) { currentScript = id < 0 ? null : wrap(id); },
  };
  Object.defineProperty(g, '__ek', { value: api });
})(globalThis);
