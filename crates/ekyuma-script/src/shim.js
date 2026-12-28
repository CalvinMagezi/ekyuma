// The page's view of the world. Written in JavaScript over one native, `__ek(op, ...args)`, which
// reaches the Rust arena DOM. Nodes are numbers there; wrappers here are cached by number so a node
// is always the same object.
(function (g) {
  'use strict';
  const ek = g.__ek;
  const applyOf = Reflect.apply;
  delete g.__ek;
  // Change watching. Everything a script does to the tree goes through `N`, so the records are
  // made here, and only once a page is watching.
  const observers = [];
  let watching = false;
  // What `custom.js` needs to hear of, once a page has defined an element of its own.
  let custom = null;
  // The fragments templates hold, and every shadow root made.
  const inert = new WeakSet();
  const roots = [];
  let clickFromPage;
  const CHANGES = { __proto__: null, append: 1, insert: 1, detach: 1, setattr: 1, rmattr: 1, setdata: 1, settext: 1, setinner: 1 };
  // What `tree.js` needs to hear of before a node leaves where it is, for the iterators at it.
  let leaving = null;
  const REMOVES = { __proto__: null, append: 1, insert: 1, detach: 1, settext: 1, setinner: 1 };
  const N = (op, ...a) => {
    if (REMOVES[op]) {
      if (others) keepOwner(op, a);
      if (leaving) leaving(op, a);
    }
    return watching && CHANGES[op] ? mutate(op, a) : ek(op, ...a);
  };
  // The documents made beside the page's own, and which of them made a node that is in none.
  const documents = new WeakSet();
  const madeBy = new WeakMap();
  let others = false;
  const beside = (d) => others && d !== document && documents.has(d);
  const owned = (d, node) => { if (beside(d)) madeBy.set(node, d); return node; };
  const foreign = (node) => others && beside(node.ownerDocument || node);
  // A node that leaves a tree stays in that tree's document, so which one is noted as it goes.
  const keepOwner = (op, a) => {
    // `innerHTML` on a template replaces what its contents hold.
    const emptied = () => (op === 'setinner' && ek('content', a[0]) >= 0 ? ek('content', a[0]) : a[0]);
    const going = op === 'detach' ? [a[0]] : op === 'settext' || op === 'setinner' ? kidsOf(emptied()) : ek('type', a[1]) === 11 ? kidsOf(a[1]) : [a[1]];
    for (const id of going) {
      if (ek('parent', id) < 0) continue;
      const node = wrap(id);
      const d = node.ownerDocument;
      if (beside(d)) madeBy.set(node, d); else madeBy.delete(node);
    }
  };
  // A form's `childNodes`, and every element's `attributes`, are the same object every time, as in
  // a browser: a sanitizer tells a form that hides its own members by exactly that.
  const childLists = new WeakMap();
  const attributeMaps = new WeakMap();
  const cache = new Map();
  // Taken before any page script, so a page cannot change what these do.
  const eachEntry = Function.prototype.call.bind(Map.prototype.forEach);
  const keysOf = Object.keys;
  const startsWith = Function.prototype.call.bind(String.prototype.startsWith);
  const mapGet = Function.prototype.call.bind(Map.prototype.get);
  const describe = Object.getOwnPropertyDescriptor;
  const owns = Function.prototype.call.bind(Object.prototype.hasOwnProperty);
  // What an object holds itself, read without running any of the page's code.
  const plain = (o, k) => { const d = describe(o, k); return d && owns(d, 'value') ? d.value : undefined; };
  // Past this many, a page is saying nothing by listening.
  const MAX_PRESSABLE = 20000;
  // What a person does to press something, and the names React gives the same.
  const PRESSES = ['click', 'mousedown', 'mouseup', 'pointerdown', 'pointerup'];
  const REACT_PRESSES = ['onClick', 'onMouseDown', 'onMouseUp', 'onPointerDown', 'onPointerUp'];
  // By target: nodes by number, and anything else held weakly, so a request that is done with can
  // go along with its listeners.
  const byTarget = () => {
    const numbered = new Map();
    const held = new WeakMap();
    // Only an object can be held weakly. A node with no number, or no target at all, goes with the
    // numbers.
    const of = (k) => (k !== null && (typeof k === 'object' || typeof k === 'function') ? held : numbered);
    return { get: (k) => of(k).get(k), set: (k, v) => { of(k).set(k, v); }, eachNumbered: (f) => { eachEntry(numbered, f); } };
  };
  const listeners = byTarget();
  // An error nothing caught, told as a browser's console tells it: its kind and where it was thrown.
  const say = (x) => {
    let told = 'an error that could not be read';
    try {
      if (x instanceof Error) {
        // The frames of this file say nothing about the page, so they are left out.
        const where = String(x.stack).split('\n').map((l) => l.trim()).filter((l) => l && !l.includes('(unknown at') && !l.includes('(native)'));
        told = where.length ? String(x) + ' | ' + where.slice(0, 5).join(' / ') : String(x);
      } else told = String(x && x.message || x);
    } catch (_e) { /* the page's own error object would not say */ }
    ek('error', told);
  };
  let now = 0;
  let nextTimer = 1;
  const timers = [];
  let seed = N('seed') >>> 0 || 1;

    // A stylesheet or module hint added by a script answers with `load`: there is no layout to wait
  // for, and a page (a router's preload helper, for one) that waits for the event would wait forever.
  function linkInserted(parent, c) {
    if (!c || c.nodeType !== 1 || c.tagName !== 'LINK' || !parent.isConnected) return;
    const rel = String(c.getAttribute('rel') || '').toLowerCase().split(/\s+/);
    if (!(rel.includes('stylesheet') || rel.includes('modulepreload') || rel.includes('preload'))) return;
    g.setTimeout(() => {
      const e = new Event('load');
      const f = c.onload;
      if (typeof f === 'function') { try { f.call(c, e); } catch (x) { say(x); } }
      c.dispatchEvent(e);
    }, 0);
  }
class EventTarget {
    addEventListener(type, fn, opts) {
      if (typeof fn !== 'function' && !(fn && typeof fn.handleEvent === 'function')) return;
      const capture = typeof opts === 'boolean' ? opts : !!(opts && opts.capture);
      const once = !!(opts && typeof opts === 'object' && opts.once);
      // A signal takes the listener off again.
      const signal = opts && typeof opts === 'object' ? opts.signal : undefined;
      if (signal) {
        if (signal.aborted) return;
        signal.addEventListener('abort', () => this.removeEventListener(type, fn, capture));
      }
      const key = handlerKey(this);
      let byType = listeners.get(key);
      if (!byType) listeners.set(key, (byType = new Map()));
      let list = byType.get(type);
      if (!list) byType.set(type, (list = []));
      if (!list.some((l) => l.fn === fn && l.capture === capture)) list.push({ fn, capture, once });
    }
    removeEventListener(type, fn, opts) {
      const capture = typeof opts === 'boolean' ? opts : !!(opts && opts.capture);
      const byType = listeners.get(handlerKey(this));
      const list = byType && byType.get(type);
      if (list) {
        const i = list.findIndex((l) => l.fn === fn && l.capture === capture);
        if (i >= 0) list.splice(i, 1);
      }
    }
    dispatchEvent(ev) {
      ev.__target = this;
      const path = [];
      // Out of a shadow tree and into its host, for events that may leave: the browser's own, and
      // those made `composed`.
      const leaves = ev instanceof UIEvent || ev.composed;
      // A light child that a slot shows is on its way to its host through the shadow tree, which it
      // therefore leaves whatever the event is.
      let slotted = 0;
      for (let n = this; n;) {
        path.push(n);
        const slot = slotOf(n);
        if (slot) { slotted++; n = slot; } else if (n.parentNode) n = n.parentNode;
        else if (n.__host && (leaves || slotted-- > 0)) n = n.__host;
        else n = null;
      }
      if (path[path.length - 1] === document) path.push(g);
      ev.__path = path;
      // A tick box is ticked, and a label passes the click on, around the listeners.
      const after = activation && ev.type === 'click' && ev instanceof MouseEvent ? activation(this, ev) : null;
      // capture, target, bubble
      ev.__phase = 1;
      for (let i = path.length - 1; i > 0 && !ev.__stop; i--) fire(path[i], ev, true);
      ev.__phase = 2;
      if (!ev.__stop) fire(this, ev, null);
      ev.__phase = 3;
      if (ev.bubbles) for (let i = 1; i < path.length && !ev.__stop; i++) fire(path[i], ev, false);
      ev.__phase = 0;
      ev.__current = null;
      ev.__stop = ev.__stopNow = false;
      if (after) after(ev.defaultPrevented);
      return !ev.defaultPrevented;
    }
  }
  let activation = null;

  // `el.oninput = fn` style handlers, and the `'oninput' in document` test that React and others use to
  // decide whether an event exists at all. They run after the listeners of the same node.
  const handlers = byTarget();
  const HANDLER_EVENTS = ['input', 'beforeinput', 'change', 'click', 'dblclick', 'auxclick', 'contextmenu', 'keydown', 'keyup', 'keypress', 'focus', 'blur', 'focusin', 'focusout', 'submit', 'reset', 'select', 'invalid', 'mousedown', 'mouseup', 'mousemove', 'mouseover', 'mouseout', 'mouseenter', 'mouseleave', 'pointerdown', 'pointerup', 'pointermove', 'pointerover', 'pointerout', 'pointerenter', 'pointerleave', 'pointercancel', 'touchstart', 'touchend', 'touchmove', 'touchcancel', 'wheel', 'scroll', 'copy', 'cut', 'paste', 'drag', 'dragstart', 'dragend', 'dragenter', 'dragleave', 'dragover', 'drop', 'animationstart', 'animationend', 'animationiteration', 'transitionend', 'compositionstart', 'compositionupdate', 'compositionend', 'toggle', 'resize', 'selectionchange', 'hashchange', 'popstate', 'beforeunload', 'unload', 'pagehide', 'pageshow', 'visibilitychange', 'online', 'offline', 'storage'];
  // What a target's listeners are filed under: a node by its number, anything else by itself. A
  // socket has a number too, and one XHR must not hear another's events.
  function handlerKey(t) { return t === g ? -2 : t instanceof Node ? t.__id : t; }
  for (const t of HANDLER_EVENTS) {
    const accessor = {
      configurable: true,
      enumerable: true,
      get() { const m = handlers.get(handlerKey(this)); return (m && m[t]) || null; },
      set(f) {
        const k = handlerKey(this);
        let m = handlers.get(k);
        if (!m) handlers.set(k, (m = {}));
        m[t] = typeof f === 'function' ? f : null;
      },
    };
    Object.defineProperty(EventTarget.prototype, 'on' + t, accessor);
    Object.defineProperty(g, 'on' + t, accessor);
  }

  function fire(node, ev, capturePhase) {
    ev.__current = node;
    const key = handlerKey(node);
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
          say(e);
        }
        if (ev.__stopNow) { ev.__stop = true; return; }
      }
    }
    if (capturePhase !== true && !ev.__stopNow) {
      const hm = handlers.get(key);
      const hf = hm && hm[ev.type];
      if (typeof hf === 'function') {
        try { if (hf.call(node, ev) === false) ev.preventDefault(); } catch (e) { say(e); }
      }
    }
    // Markup read into a document beside the page runs nothing, its `on…` attributes included.
    if (capturePhase !== true && node !== g && node.nodeType === 1 && !foreign(node)) {
      const code = N('attr', node.__id, 'on' + ev.type);
      if (code !== null) {
        try {
          const f = new Function('event', code);
          if (f.call(node, ev) === false) ev.preventDefault();
        } catch (e) {
          say(e);
        }
      }
    }
  }

  // What a dispatch says about an event is read through the prototype, so a page may lay its own
  // answer over one event (a delegating framework does this with `currentTarget`).
  class Event {
    constructor(type, init) {
      this.type = String(type);
      this.bubbles = !!(init && init.bubbles);
      this.cancelable = !!(init && init.cancelable);
      this.composed = !!(init && init.composed);
      this.isTrusted = false;
      this.timeStamp = now;
      this.__prevented = false;
      this.__target = null;
      this.__current = null;
      this.__phase = 0;
    }
    get target() { return this.__target; }
    get srcElement() { return this.__target; }
    get currentTarget() { return this.__current; }
    get eventPhase() { return this.__phase; }
    get defaultPrevented() { return this.__prevented; }
    get returnValue() { return !this.__prevented; }
    set returnValue(v) { if (v === false) this.preventDefault(); }
    get cancelBubble() { return !!this.__stop; }
    set cancelBubble(v) { if (v) this.__stop = true; }
    preventDefault() { if (this.cancelable) this.__prevented = true; }
    stopPropagation() { this.__stop = true; }
    stopImmediatePropagation() { this.__stop = true; this.__stopNow = true; }
    composedPath() { return (this.__path || []).slice(); }
  }
  for (const [i, n] of ['NONE', 'CAPTURING_PHASE', 'AT_TARGET', 'BUBBLING_PHASE'].entries()) Event[n] = Event.prototype[n] = i;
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
    get childNodes() {
      const list = childLists.get(this) || [];
      let i = 0;
      for (let c = this.firstChild; c; c = c.nextSibling) list[i++] = c;
      list.length = i;
      return list;
    }
    get children() { return this.childNodes.filter((c) => c.nodeType === 1); }
    get firstElementChild() { return this.children[0] || null; }
    get lastElementChild() { const c = this.children; return c[c.length - 1] || null; }
    get nextElementSibling() { let n = this.nextSibling; while (n && n.nodeType !== 1) n = n.nextSibling; return n; }
    get previousElementSibling() { let n = this.previousSibling; while (n && n.nodeType !== 1) n = n.previousSibling; return n; }
    get childElementCount() { return this.children.length; }
    get ownerDocument() {
      if (documents.has(this)) return null;
      if (!others) return document;
      let top = wrap(N('top', this.__id));
      while (top.__host) top = wrap(N('top', top.__host.__id));
      return documents.has(top) ? top : madeBy.get(top) || document;
    }
    get isConnected() { for (let n = this; n; n = n.parentNode || n.__host) if (n === document) return true; return false; }
    get textContent() { return this.nodeType === 3 || this.nodeType === 8 ? N('data', this.__id) : N('text', this.__id); }
    set textContent(v) { N('settext', this.__id, v == null ? '' : String(v)); }
    get nodeValue() { return this.nodeType === 3 || this.nodeType === 8 ? N('data', this.__id) : null; }
    set nodeValue(v) { if (this.nodeType === 3 || this.nodeType === 8) N('setdata', this.__id, String(v)); }
    get nodeName() { return this.nodeType === 1 ? this.tagName : this.nodeType === 3 ? '#text' : this.nodeType === 8 ? '#comment' : this.nodeType === 11 ? '#document-fragment' : this.nodeType === 10 ? N('tag', this.__id) : '#document'; }
    appendChild(c) { N('append', this.__id, c.__id); linkInserted(this, c); return c; }
    insertBefore(c, ref) { N('insert', this.__id, c.__id, ref ? ref.__id : -1); linkInserted(this, c); return c; }
    removeChild(c) { if (c.parentNode !== this) throw new Error('NotFoundError: not a child'); N('detach', c.__id); return c; }
    // The old node goes before the new one comes, so that an iterator on it then meets the new.
    replaceChild(n, old) {
      if (!old || old.parentNode !== this) throw new Error('NotFoundError: not a child');
      if (n === old) return old;
      if (documents.has(n) || n.contains(this)) throw new Error('HierarchyRequestError: it cannot go there');
      const next = old.nextSibling === n ? n.nextSibling : old.nextSibling;
      this.removeChild(old);
      this.insertBefore(n, next);
      return old;
    }
    remove() { N('detach', this.__id); }
    contains(o) { for (let n = o; n; n = n.parentNode) if (n === this) return true; return false; }
    hasChildNodes() { return this.firstChild !== null; }
    cloneNode(deep) {
      const copy = wrap(N('clone', this.__id, !!deep));
      if (foreign(this)) return owned(this.ownerDocument, copy);
      // A copy of what a template holds stays as it is until it is put into the page.
      return custom && !inert.has(this.getRootNode()) ? upgraded(copy) : copy;
    }
    getRootNode(o) { let n = this; while (n.parentNode || (o && o.composed && n.__host)) n = n.parentNode || n.__host; return n; }
    append(...xs) { for (const x of xs) this.appendChild(typeof x === 'object' ? x : document.createTextNode(String(x))); }
    prepend(...xs) { const f = this.firstChild; for (const x of xs) this.insertBefore(typeof x === 'object' ? x : document.createTextNode(String(x)), f); }
    before(...xs) { const p = this.parentNode; if (p) for (const x of xs) p.insertBefore(typeof x === 'object' ? x : document.createTextNode(String(x)), this); }
    after(...xs) { const p = this.parentNode; const n = this.nextSibling; if (p) for (const x of xs) p.insertBefore(typeof x === 'object' ? x : document.createTextNode(String(x)), n); }
    replaceWith(...xs) {
      const p = this.parentNode;
      if (!p) return;
      const nodes = xs.map((x) => (typeof x === 'object' ? x : document.createTextNode(String(x))));
      if (nodes.some((n) => documents.has(n) || n.contains(p))) throw new Error('HierarchyRequestError: it cannot go there');
      let next = this.nextSibling;
      while (next && nodes.includes(next)) next = next.nextSibling;
      p.removeChild(this);
      for (const n of nodes) p.insertBefore(n, next);
    }
    replaceChildren(...xs) { this.textContent = ''; this.append(...xs); }
    querySelector(s) { return wrap(N('qs', this.__id, String(s), true)[0] ?? -1); }
    querySelectorAll(s) { return N('qs', this.__id, String(s), false).map(wrap); }
    getElementsByTagName(t) { return t === '*' ? this.querySelectorAll('*') : this.querySelectorAll(String(t)); }
    getElementsByClassName(c) { return this.querySelectorAll(String(c).split(/\s+/).filter(Boolean).map((x) => '.' + x).join('')); }
  }
  Node.ELEMENT_NODE = 1; Node.TEXT_NODE = 3; Node.COMMENT_NODE = 8; Node.DOCUMENT_NODE = 9; Node.DOCUMENT_FRAGMENT_NODE = 11;

  class CharacterData extends Node {
    get data() { return N('data', this.__id); }
    set data(v) { N('setdata', this.__id, String(v)); }
    get length() { return this.data.length; }
  }
  class Text extends CharacterData {}
  class Comment extends CharacterData {}

  const DOM_STRING_ATTRS = ['id', 'title', 'lang', 'dir', 'name', 'type', 'href', 'src', 'alt', 'placeholder', 'rel', 'target', 'action', 'method', 'for', 'role', 'content', 'htmlFor:for', 'className:class', 'tabIndex:tabindex', 'accessKey:accesskey', 'acceptCharset:accept-charset'];
  // `crossOrigin` is how loaders set the attribute that says how a script or a link is fetched.
  const crossOrigin = {
    configurable: true,
    get() { const v = this.getAttribute('crossorigin'); return v === null ? null : v.toLowerCase() === 'use-credentials' ? 'use-credentials' : 'anonymous'; },
    set(v) { if (v === null || v === undefined) this.removeAttribute('crossorigin'); else this.setAttribute('crossorigin', v); },
  };
  const BOOL_ATTRS = ['disabled', 'hidden', 'readonly:readOnly', 'required', 'multiple', 'selected', 'autofocus', 'open', 'checked:defaultChecked', 'async', 'defer'];

  // The CSS properties a page may ask about with `'transform' in el.style`, and what a few of them
  // are when nothing sets them. Animation and slider libraries choose what to do from both.
  const kebab = (k) => k.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase()).replace(/^(webkit|moz|ms)-/, '-$1-');
  const INITIAL = {
    'align-content': 'normal', 'align-items': 'normal', 'align-self': 'auto', 'animation': '', 'animation-delay': '0s', 'animation-duration': '0s', 'animation-name': 'none', 'background': '', 'background-color': 'rgba(0, 0, 0, 0)', 'background-image': 'none', 'background-position': '0% 0%', 'background-size': 'auto',
    'border': '', 'border-bottom-width': '0px', 'border-color': '', 'border-left-width': '0px', 'border-radius': '0px', 'border-right-width': '0px', 'border-style': '', 'border-top-width': '0px', 'border-width': '', 'bottom': 'auto', 'box-shadow': 'none', 'box-sizing': 'content-box', 'clip': 'auto', 'clip-path': 'none', 'color': 'rgb(0, 0, 0)', 'column-gap': 'normal', 'cursor': 'auto', 'direction': 'ltr', 'display': '',
    'filter': 'none', 'flex': '', 'flex-basis': 'auto', 'flex-direction': 'row', 'flex-grow': '0', 'flex-shrink': '1', 'flex-wrap': 'nowrap', 'float': 'none', 'font': '', 'font-family': 'serif', 'font-size': '16px', 'font-style': 'normal', 'font-weight': '400', 'gap': 'normal', 'grid': '', 'grid-template-columns': 'none', 'height': 'auto', 'justify-content': 'normal', 'left': 'auto', 'letter-spacing': 'normal', 'line-height': 'normal',
    'margin': '', 'margin-bottom': '0px', 'margin-left': '0px', 'margin-right': '0px', 'margin-top': '0px', 'max-height': 'none', 'max-width': 'none', 'min-height': '0px', 'min-width': '0px', 'object-fit': 'fill', 'opacity': '1', 'order': '0', 'outline': '', 'overflow': 'visible', 'overflow-x': 'visible', 'overflow-y': 'visible', 'padding': '', 'padding-bottom': '0px', 'padding-left': '0px', 'padding-right': '0px', 'padding-top': '0px',
    'perspective': 'none', 'pointer-events': 'auto', 'position': '', 'right': 'auto', 'rotate': 'none', 'row-gap': 'normal', 'scale': 'none', 'scroll-behavior': 'auto', 'scroll-snap-type': 'none', 'text-align': 'start', 'text-decoration': '', 'text-overflow': 'clip', 'text-transform': 'none', 'top': 'auto', 'touch-action': 'auto', 'transform': 'none', 'transform-origin': '50% 50% 0px', 'transform-style': 'flat',
    'transition': 'all', 'transition-delay': '0s', 'transition-duration': '0s', 'translate': 'none', 'user-select': 'auto', 'vertical-align': 'baseline', 'visibility': '', 'white-space': 'normal', 'width': 'auto', 'will-change': 'auto', 'word-break': 'normal', 'z-index': 'auto', 'zoom': '1',
  };
  // Properties with no one initial value worth answering with, which `in` must still know.
  const MORE = new Set(('animation-timing-function aspect-ratio backdrop-filter backface-visibility background-clip border-bottom-left-radius border-bottom-right-radius border-top-left-radius border-top-right-radius caret-color contain container content fill inset isolation mask mix-blend-mode object-position offset overscroll-behavior place-items resize stroke table-layout text-indent text-shadow transition-property transition-timing-function writing-mode '
    + '-webkit-transform -webkit-transition -webkit-animation -webkit-filter -webkit-backface-visibility -webkit-perspective -webkit-transform-origin').split(' '));
  const isProperty = (k) => typeof k === 'string' && (k === 'cssFloat' || MORE.has(kebab(k)) || Object.prototype.hasOwnProperty.call(INITIAL, kebab(k)));
  function styleProxy(el) {
    const read = () => { const m = new Map(); for (const part of (N('attr', el.__id, 'style') || '').split(';')) { const i = part.indexOf(':'); if (i > 0) m.set(part.slice(0, i).trim().toLowerCase(), part.slice(i + 1).trim()); } return m; };
    const write = (m) => { const s = [...m].map(([k, v]) => k + ': ' + v + ';').join(' '); if (s) N('setattr', el.__id, 'style', s); else N('rmattr', el.__id, 'style'); };
    return new Proxy({}, {
      has: (_, k) => isProperty(k) || k === 'cssText' || k === 'setProperty' || k === 'removeProperty' || k === 'getPropertyValue',
      get(_, k) {
        if (k === 'cssText') return N('attr', el.__id, 'style') || '';
        if (k === 'setProperty') return (p, v) => { if (v === undefined) return; const m = read(); if (v === '' || v === null) m.delete(String(p).toLowerCase()); else m.set(String(p).toLowerCase(), String(v)); write(m); };
        if (k === 'removeProperty') return (p) => { const m = read(); const old = m.get(String(p).toLowerCase()) || ''; m.delete(String(p).toLowerCase()); write(m); return old; };
        if (k === 'getPropertyValue') return (p) => read().get(String(p).toLowerCase()) || '';
        if (k === Symbol.toStringTag) return 'CSSStyleDeclaration';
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
      [Symbol.toStringTag]: 'DOMTokenList',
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

  // Where an element is, when the host lays pages out. Without that there is no answer, and
  // everything measures zero.
  function boxOf(el) {
    g.__flushStyles();
    const b = N('box', el.__id);
    return b === null ? null : { shown: b[0], x: b[1], y: b[2], width: b[3], height: b[4], left: b[5], top: b[6], offsetWidth: b[7], offsetHeight: b[8], clientWidth: b[9], clientHeight: b[10], scrollWidth: b[11], scrollHeight: b[12], display: b[13], visible: b[14], position: b[15] };
  }
  // `html` read as `context` would read it, so that inside SVG or MathML it stays what it is.
  const readAs = (context, html) => {
    const d = context.ownerDocument || context;
    const element = context.nodeType === 1;
    const holder = element && context.__ns ? d.createElementNS(context.namespaceURI, context.localName)
      : d.createElement(element && context.localName !== 'html' && !context.localName.includes('-') ? context.localName : 'body');
    holder.innerHTML = String(html);
    return [...(holder.localName === 'template' ? holder.content : holder).childNodes];
  };
  const NAMESPACES = [null, 'http://www.w3.org/1999/xhtml', 'http://www.w3.org/2000/svg', 'http://www.w3.org/1998/Math/MathML'];
  const attrName = (el, n) => (el.__ns ? String(n) : String(n).toLowerCase());
  class Element extends Node {
    get tagName() { const t = N('tag', this.__id); return this.__ns ? t : t.toUpperCase(); }
    get namespaceURI() { return NAMESPACES[this.__ns || 1]; }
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
    get attributes() {
      let map = attributeMaps.get(this);
      if (map) return map;
      const id = this.__id;
      const fresh = () => { const a = N('attrs', id); const out = []; for (let i = 0; i < a.length; i += 2) out.push({ name: a[i], value: a[i + 1] }); return out; };
      map = new Proxy([], {
        // A sanitizer asks whether it is a `NamedNodeMap`.
        getPrototypeOf: () => g.NamedNodeMap.prototype,
        get(_, k) {
          if (k === Symbol.toStringTag) return 'NamedNodeMap';
          const a = fresh();
          if (k === 'item') return (i) => a[i] || null;
          if (k === 'getNamedItem') return (n) => a.find((x) => x.name === String(n).toLowerCase()) || null;
          const v = a[k];
          return typeof v === 'function' ? v.bind(a) : v;
        },
        has(_, k) { return k in fresh(); },
      });
      attributeMaps.set(this, map);
      return map;
    }
    getAttribute(n) { return N('attr', this.__id, attrName(this, n)); }
    setAttribute(n, v) { N('setattr', this.__id, attrName(this, n), String(v)); }
    removeAttribute(n) { N('rmattr', this.__id, attrName(this, n)); }
    hasAttribute(n) { return N('attr', this.__id, attrName(this, n)) !== null; }
    removeAttributeNode(a) { this.removeAttribute(a.name); return a; }
    getAttributeNode(n) { const v = this.getAttribute(n); return v === null ? null : { name: attrName(this, n), value: v }; }
    setAttributeNode(a) { this.setAttribute(a.name, a.value); return null; }
    setAttributeNS(_ns, n, v) { this.setAttribute(String(n).replace(/^.*:/, ''), v); }
    getAttributeNS(_ns, n) { return this.getAttribute(n); }
    removeAttributeNS(_ns, n) { this.removeAttribute(n); }
    hasAttributeNS(_ns, n) { return this.hasAttribute(n); }
    hasAttributes() { return this.attributes.length > 0; }
    insertAdjacentHTML(pos, html) {
      const outside = pos === 'beforebegin' || pos === 'afterend';
      const kids = readAs(outside ? this.parentNode || this : this, html);
      if (pos === 'beforeend') for (const k of kids) this.appendChild(k);
      else if (pos === 'afterbegin') { const f = this.firstChild; for (const k of kids) this.insertBefore(k, f); }
      else if (pos === 'beforebegin') { const p = this.parentNode; if (p) for (const k of kids) p.insertBefore(k, this); }
      else if (pos === 'afterend') { const p = this.parentNode; const n = this.nextSibling; if (p) for (const k of kids) p.insertBefore(k, n); }
    }
    insertAdjacentElement(pos, el) { if (pos === 'beforeend') this.appendChild(el); else if (pos === 'afterbegin') this.insertBefore(el, this.firstChild); else if (pos === 'beforebegin' && this.parentNode) this.parentNode.insertBefore(el, this); else if (pos === 'afterend' && this.parentNode) this.parentNode.insertBefore(el, this.nextSibling); return el; }
    toggleAttribute(n, force) { const has = this.hasAttribute(n); const want = force === undefined ? !has : !!force; if (want && !has) this.setAttribute(n, ''); if (!want && has) this.removeAttribute(n); return want; }
    getAttributeNames() { return this.attributes.map((a) => a.name); }
    get innerHTML() { return N('inner', this.__id, foreign(this)); }
    set innerHTML(v) { N('setinner', this.__id, String(v), foreign(this)); }
    get outerHTML() { return N('outer', this.__id, foreign(this)); }
    set outerHTML(v) {
      const p = this.parentNode;
      if (!p) return;
      if (documents.has(p)) throw new Error('NoModificationAllowedError: a document holds one element');
      this.replaceWith(...readAs(p, v));
    }
    get innerText() { return renderedText(this); }
    set innerText(v) { this.textContent = v; }
    matches(s) { return N('matches', this.__id, String(s)); }
    closest(s) { return wrap(N('closest', this.__id, String(s))); }
    click() {
      if (this.disabled) return;
      if (clickFromPage(this.__id) || resends(this)) return;
      // The form is noted now: a library sends one by clicking a button it takes out again at once.
      let form = null;
      if ((this.localName === 'button' || this.localName === 'input') && this.isConnected) {
        const own = this.getAttribute('form');
        form = own === null ? this.closest('form') : this.getRootNode().querySelector('form[id="' + g.CSS.escape(own) + '"]');
      }
      N('defaultclick', this.__id, form ? form.__id : -1);
    }
    focus() {}
    blur() {}
    scrollIntoView() {}
    getBoundingClientRect() { const b = boxOf(this); return b ? new g.DOMRect(b.x, b.y, b.width, b.height) : new g.DOMRect(); }
    getClientRects() { const b = boxOf(this); return b && b.shown ? [new g.DOMRect(b.x, b.y, b.width, b.height)] : []; }
    get offsetWidth() { return boxOf(this)?.offsetWidth ?? 0; } get offsetHeight() { return boxOf(this)?.offsetHeight ?? 0; }
    get offsetLeft() { return boxOf(this)?.left ?? 0; } get offsetTop() { return boxOf(this)?.top ?? 0; }
    get clientWidth() { return boxOf(this)?.clientWidth ?? 0; } get clientHeight() { return boxOf(this)?.clientHeight ?? 0; }
    get scrollWidth() { return boxOf(this)?.scrollWidth ?? 0; } get scrollHeight() { return boxOf(this)?.scrollHeight ?? 0; }
    // Pages ask this to learn whether an element is on screen at all, so it is the body or nothing.
    get offsetParent() { const b = boxOf(this); return b && b.shown && b.position !== 'fixed' && this.localName !== 'body' && this.localName !== 'html' ? document.body : null; }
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
  // The text as it is laid out: without what is not shown, a line for each block. An element that
  // is not shown itself answers with all its text, as in a browser. Walked with a list of its own,
  // since a page can nest deeper than the engine lets a function call itself.
  function renderedText(root) {
    const own = boxOf(root);
    if (!root.isConnected || !own || own.display === 'none') return root.textContent;
    let out = '';
    let owed = 0;
    const add = (raw, kept) => {
      let text = raw;
      if (!kept && (out === '' || owed || out.endsWith('\n') || out.endsWith(' '))) text = text.replace(/^ /, '');
      if (text === '') return;
      if (owed && out !== '') out = (out.endsWith(' ') ? out.slice(0, -1) : out) + '\n'.repeat(owed);
      owed = 0;
      out += text;
    };
    const closed = (el) => el.localName === 'details' && !el.hasAttribute('open');
    // What is still to be done, the next last: a node, or the end of one.
    const todo = [];
    const enter = (el, seen, kept) => {
      const inside = el.childNodes;
      for (let i = inside.length - 1; i >= 0; i--) {
        if (inside[i].nodeType !== 1 && closed(el)) continue;
        todo.push([inside[i], seen, kept]);
      }
    };
    enter(root, own.visible, /^(pre|textarea)$/.test(root.localName));
    while (todo.length) {
      const [node, seen, kept] = todo.pop();
      if (typeof node === 'number') { owed = Math.max(owed, node); continue; }
      if (node === '\t') { add('\t', true); continue; }
      if (node.nodeType === 3) { if (seen) add(kept ? node.data : node.data.replace(/[ \t\n\r\f]+/g, ' '), kept); continue; }
      if (node.nodeType !== 1 || /^(script|style|template|noscript)$/.test(node.localName)) continue;
      if (node.localName === 'br') { add('\n', true); continue; }
      const box = boxOf(node);
      const display = box ? box.display : '';
      if (display === 'none') continue;
      const lines = node.localName === 'p' ? 2 : /^(block|flex|grid|list-item|table|table-row|table-caption)$/.test(display) ? 1 : 0;
      if (lines) { owed = Math.max(owed, lines); todo.push([lines]); }
      else if (display === 'table-cell' && node.nextElementSibling) todo.push(['\t']);
      enter(node, !box || box.visible, kept || node.localName === 'pre' || node.localName === 'textarea');
    }
    return out.endsWith(' ') ? out.slice(0, -1) : out;
  }

  // Only a custom element's class may construct one, through its `super()`.
  class HTMLElement extends Element {
    constructor() {
      const made = custom && custom.construct(new.target);
      if (!made) throw new TypeError('Illegal constructor');
      return made;
    }
  }
  const upgraded = (node) => { if (custom) custom.walk(node, custom.upgrade); return node; };
  // Constraint validation. The host knows the rules (`validity.rs`); only what a page said with
  // `setCustomValidity` is kept here.
  const complaints = new WeakMap();
  const FAULTS = ['valueMissing', 'typeMismatch', 'patternMismatch', 'tooLong', 'tooShort', 'rangeUnderflow', 'rangeOverflow', 'stepMismatch', 'badInput', 'customError'];
  const WHY = { __proto__: null, valueMissing: 'Please fill out this field.', typeMismatch: 'Please enter a value of the right kind.', patternMismatch: 'Please match the requested format.', tooShort: 'Please lengthen this text.', rangeUnderflow: 'Value is too low.', rangeOverflow: 'Value is too high.', stepMismatch: 'Please enter a valid step of the value.' };
  const judged = (el) => ek('faults', el.__id);
  const validityOf = (el) => {
    const found = judged(el);
    const state = {};
    for (const f of FAULTS) state[f] = false;
    if (found) for (const f of found) state[f] = true;
    state.customError = found !== null && complaints.has(el);
    state.valid = !state.customError && (found === null || found.length === 0);
    return state;
  };
  const complaintOf = (el) => {
    const found = judged(el);
    if (found === null) return '';
    return complaints.get(el) || (found.length ? WHY[found[0]] || 'Invalid value.' : '');
  };
  const unfit = (el) => { const found = judged(el); return found !== null && (found.length > 0 || complaints.has(el)); };
  // The controls of a form, and the custom elements in it, that would stop it being sent. Each is
  // told so, as a browser tells it.
  const invalidIn = (form) => {
    const wrong = [];
    for (const el of form.elements) if (/^(input|select|textarea|button)$/.test(el.localName) && unfit(el)) wrong.push(el);
    if (custom) wrong.push(...custom.invalid(form));
    const heard = wrong.filter((el) => el.dispatchEvent(new g.Event('invalid', { cancelable: true })));
    return { wrong, heard };
  };
  const allValid = (form) => invalidIn(form).wrong.length === 0;
  // Whether a browser would refuse to send this form, saying why in the log when it would.
  const holdsBack = (form, submitter) => {
    if (form.hasAttribute('novalidate') || (submitter && submitter.hasAttribute('formnovalidate'))) return false;
    const { wrong } = invalidIn(form);
    if (!wrong.length) return false;
    const first = wrong[0];
    const named = first.getAttribute('name') || first.getAttribute('id') || first.getAttribute('type') || first.localName;
    N('log', 'held', 'the form was not sent: "' + named + '": ' + (complaintOf(first) || first.validationMessage || 'Invalid value.'));
    return true;
  };
  // Every member answers for the document it is asked of: the page's own, or one made beside it.
  const childNamed = (d, name) => { const root = d.documentElement; return root ? root.children.find((c) => c.localName === name) || null : null; };
  class Document extends Node {
    get documentElement() { return beside(this) ? this.children[0] || null : wrap(N('qs', 0, 'html', true)[0] ?? -1); }
    get head() { return beside(this) ? childNamed(this, 'head') : wrap(N('qs', 0, 'head', true)[0] ?? -1); }
    get body() { return beside(this) ? childNamed(this, 'body') : wrap(N('qs', 0, 'body', true)[0] ?? -1); }
    get doctype() {
      const found = this.childNodes.find((c) => c.nodeType === 10) || null;
      if (found) Object.defineProperty(found, 'name', { value: N('tag', found.__id), configurable: true });
      return found;
    }
    get title() { const t = this.querySelector('title'); return t ? t.textContent.trim().replace(/\s+/g, ' ') : ''; }
    set title(v) { let t = this.querySelector('title'); if (!t) { t = this.createElement('title'); const h = this.head; if (h) h.appendChild(t); } t.textContent = String(v); }
    get implementation() { return implementation; }
    get readyState() { return beside(this) ? 'complete' : state; }
    // A document with no page of its own has no cookies.
    get cookie() { return beside(this) ? '' : N('cookieget'); }
    set cookie(v) { if (!beside(this)) N('cookieset', String(v)); }
    get URL() { return g.location.href; }
    get location() { return beside(this) ? null : g.location; }
    get defaultView() { return beside(this) ? null : g; }
    get activeElement() { return this.body; }
    get currentScript() { return beside(this) ? null : currentScript; }
    createElement(t) { const made = wrap(N('create', String(t))); return beside(this) ? owned(this, made) : upgraded(made); }
    createElementNS(ns, t) {
      const name = String(t).replace(/^.*:/, '');
      const at = NAMESPACES.indexOf(ns === null || ns === undefined ? null : String(ns));
      if (at === 2 || at === 3) return owned(this, wrap(N('createns', name, at)));
      const made = wrap(N('create', name));
      return beside(this) ? owned(this, made) : upgraded(made);
    }
    // A copy for another document runs no element's code; one for the page is upgraded.
    importNode(n, deep) { const copy = wrap(N('clone', n.__id, !!deep)); return beside(this) ? owned(this, copy) : upgraded(copy); }
    adoptNode(n) { if (n.parentNode) n.remove(); if (beside(this)) madeBy.set(n, this); else madeBy.delete(n); return n; }
    elementFromPoint() { return null; }
    createRange() { return { setStart() {}, setEnd() {}, selectNodeContents() {}, collapse() {}, detach() {}, getBoundingClientRect: () => ({ top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 }), createContextualFragment: (h) => { const t = document.createElement('template'); t.innerHTML = String(h); return t.content; } }; }
    createTextNode(s) { return owned(this, wrap(N('textnode', String(s)))); }
    createComment(s) { return owned(this, wrap(N('commentnode', String(s)))); }
    createDocumentFragment() { return owned(this, wrap(N('fragment'))); }
    getElementById(i) { return beside(this) ? this.querySelector('[id="' + g.CSS.escape(String(i)) + '"]') : wrap(N('byid', String(i))); }
    createEvent(t) { return new Event(''); }
    hasFocus() { return true; }
  }

  // A document beside the page's own: nothing in it runs, loads or is upgraded.
  const another = (id) => {
    const made = wrap(id);
    documents.add(made);
    inert.add(made);
    others = true;
    return made;
  };
  const implementation = {
    createHTMLDocument(title) {
      const made = another(N('parsedoc', '<!DOCTYPE html><html><head></head><body></body></html>'));
      if (title !== undefined) { const t = made.createElement('title'); t.appendChild(made.createTextNode(String(title))); made.head.appendChild(t); }
      return made;
    },
    createDocument(ns, name) {
      const made = another(N('newdoc'));
      if (name) made.appendChild(made.createElementNS(ns, name));
      return made;
    },
    hasFeature: () => true,
    [Symbol.toStringTag]: 'DOMImplementation',
  };

  function wrap(id) {
    if (id === undefined || id === null || id < 0) return null;
    let w = cache.get(id);
    if (!w) {
      const t = N('type', id);
      let P = t === 3 ? Text : t === 8 ? Comment : t === 9 ? Document : t === 11 ? DocumentFragment : Node;
      let ns = 1;
      if (t === 1) {
        ns = N('ns', id);
        const tag = N('tag', id);
        if (ns === 1) P = TAG_CLASS[tag] || (tag.includes('-') || !g.HTMLUnknownElement ? HTMLElement : g.HTMLUnknownElement);
        else P = ns === 2 ? (tag === 'svg' ? SVGSVGElement : SVGElement) : Element;
      }
      w = Object.create(P.prototype);
      Object.defineProperty(w, '__id', { value: id });
      // Only HTML elements fold the case of names.
      if (ns !== 1) Object.defineProperty(w, '__ns', { value: ns });
      else if (t === 1 && N('tag', id) === 'form') childLists.set(w, []);
      cache.set(id, w);
    }
    return w;
  }

  // What one change did, seen from before and after it.
  const kidsOf = (id) => { const out = []; for (let c = ek('first', id); c >= 0; c = ek('next', c)) out.push(c); return out; };
  function mutate(op, a) {
    const records = [];
    const record = (type, target, more) => records.push({ type, target, added: [], removed: [], prev: -1, next: -1, name: null, old: null, ...more });
    const taken = (node) => {
      const parent = ek('parent', node);
      if (parent >= 0) record('childList', parent, { removed: [node], prev: ek('prev', node), next: ek('next', node) });
    };
    const id = a[0];
    let result;
    if (op === 'append' || op === 'insert') {
      const child = a[1];
      const ref = op === 'insert' ? a[2] : -1;
      const fragment = ek('type', child) === 11;
      const moved = fragment ? kidsOf(child) : [child];
      const parentBefore = ek('parent', child);
      const prevBefore = ek('prev', child);
      const nextBefore = ek('next', child);
      result = ek(op, ...a);
      if (ref === child) return result;
      if (fragment) { if (moved.length) record('childList', child, { removed: moved }); }
      else if (parentBefore >= 0) record('childList', parentBefore, { removed: [child], prev: prevBefore, next: nextBefore });
      if (moved.length) record('childList', id, { added: moved, prev: ek('prev', moved[0]), next: ek('next', moved[moved.length - 1]) });
    } else if (op === 'detach') {
      taken(id);
      result = ek(op, ...a);
    } else if (op === 'setattr' || op === 'rmattr') {
      const name = String(a[1]);
      const old = ek('attr', id, name);
      result = ek(op, ...a);
      if (op === 'setattr' || old !== null) record('attributes', id, { name, old });
    } else {
      const type = ek('type', id);
      if (type === 3 || type === 8) {
        const old = ek('data', id);
        result = ek(op, ...a);
        record('characterData', id, { old });
      } else {
        const target = op === 'setinner' && ek('content', id) >= 0 ? ek('content', id) : id;
        const removed = kidsOf(target);
        result = ek(op, ...a);
        const added = kidsOf(target);
        if (removed.length || added.length) record('childList', target, { added, removed });
      }
    }
    for (const r of records) offer(r);
    if (custom) custom.changes(records, op === 'setinner');
    return result;
  }

  const thenOf = Function.prototype.call.bind(Promise.prototype.then);
  const settled = Promise.resolve();
  // A watcher that changes what it watches would otherwise never let go. `rounds` counts tellings
  // that led straight to another, `total` all of them since the host last asked for anything: one
  // that writes after an `await` has nothing queued when its telling ends.
  let rounds = 0;
  let total = 0;
  let delivering = false;
  const MAX_ROUNDS = 1000;
  const MAX_TOTAL = 10000;
  const MAX_RECORDS = 100000;
  const nodeList = (ids) => { const list = ids.map(wrap); list.item = (i) => list[i] || null; return list; };

  function offer(r) {
    for (let i = 0; i < observers.length; i++) {
      const mo = observers[i];
      let wanted = false;
      let old = false;
      for (let at = r.target, direct = true; at >= 0; at = ek('parent', at), direct = false) {
        const options = mo.__targets.get(at);
        if (!options || (!direct && !options.subtree)) continue;
        if (!options[r.type]) continue;
        if (r.type === 'attributes' && options.attributeFilter && !options.attributeFilter.includes(r.name)) continue;
        wanted = true;
        if (r.type === 'attributes' ? options.attributeOldValue : r.type === 'characterData' && options.characterDataOldValue) old = true;
      }
      if (!wanted || mo.__records.length >= MAX_RECORDS) continue;
      mo.__records.push({
        type: r.type, target: wrap(r.target), addedNodes: nodeList(r.added), removedNodes: nodeList(r.removed),
        previousSibling: wrap(r.prev), nextSibling: wrap(r.next), attributeName: r.name, attributeNamespace: null,
        oldValue: old ? r.old : null,
      });
      if (!delivering) { delivering = true; thenOf(settled, deliver); }
    }
  }

  function deliver() {
    delivering = false;
    rounds += 1;
    total += 1;
    if (rounds > MAX_ROUNDS || total > MAX_TOTAL) {
      for (const mo of observers) mo.__records.length = 0;
      if (rounds === MAX_ROUNDS + 1 || total === MAX_TOTAL + 1) ek('error', 'a change watcher kept changing what it watches; it was not told again');
      return;
    }
    for (const mo of observers.slice()) {
      const records = mo.__records.splice(0);
      if (!records.length) continue;
      try { mo.__callback.call(mo, records, mo); } catch (e) { say(e); }
    }
    // Nothing the watchers did is waiting to be told, so they are not feeding themselves.
    if (!delivering) rounds = 0;
  }

  class MutationObserver {
    constructor(callback) {
      if (typeof callback !== 'function') throw new TypeError('MutationObserver needs a function');
      this.__callback = callback;
      this.__targets = new Map();
      this.__records = [];
    }
    observe(target, options) {
      if (!target || typeof target.__id !== 'number') throw new TypeError('MutationObserver can only watch a node');
      const o = Object.assign({}, options);
      if (o.attributes === undefined && (o.attributeFilter || o.attributeOldValue !== undefined)) o.attributes = true;
      if (o.characterData === undefined && o.characterDataOldValue !== undefined) o.characterData = true;
      if (!o.childList && !o.attributes && !o.characterData) throw new TypeError('MutationObserver was given nothing to watch for');
      if (o.attributeFilter) o.attributeFilter = Array.from(o.attributeFilter, (n) => String(n).toLowerCase());
      this.__targets.set(target.__id, o);
      if (!observers.includes(this)) observers.push(this);
      watching = true;
    }
    disconnect() {
      this.__targets.clear();
      this.__records.length = 0;
      const i = observers.indexOf(this);
      if (i >= 0) observers.splice(i, 1);
      watching = observers.length > 0 || custom !== null;
    }
    takeRecords() { return this.__records.splice(0); }
  }

  // What is inside a `<template>` is a fragment of its own, not the element's children.
  const contentOf = { get() { const held = wrap(N('content', this.__id)); inert.add(held); return held; }, configurable: true };
  const TAG_CLASS = { __proto__: null };
  const tagClasses = {};
  for (const [cls, tags] of Object.entries({
    HTMLInputElement: 'input', HTMLButtonElement: 'button', HTMLFormElement: 'form', HTMLAnchorElement: 'a',
    HTMLTextAreaElement: 'textarea', HTMLSelectElement: 'select', HTMLOptionElement: 'option', HTMLLabelElement: 'label',
    HTMLImageElement: 'img', HTMLDivElement: 'div', HTMLSpanElement: 'span', HTMLParagraphElement: 'p',
    HTMLTemplateElement: 'template', HTMLScriptElement: 'script', HTMLStyleElement: 'style', HTMLLinkElement: 'link',
    HTMLBodyElement: 'body', HTMLHeadElement: 'head', HTMLHtmlElement: 'html', HTMLIFrameElement: 'iframe',
    HTMLCanvasElement: 'canvas', HTMLTableElement: 'table', HTMLUListElement: 'ul', HTMLLIElement: 'li',
  })) {
    const C = { [cls]: class extends HTMLElement {} }[cls];
    tagClasses[cls] = C;
    for (const t of tags.split(' ')) TAG_CLASS[t] = C;
  }
  Object.defineProperty(tagClasses.HTMLTemplateElement.prototype, 'content', contentOf);
  for (const cls of ['HTMLScriptElement', 'HTMLLinkElement']) Object.defineProperty(tagClasses[cls].prototype, 'crossOrigin', crossOrigin);
  class SVGElement extends Element {
    get ownerSVGElement() { for (let p = this.parentNode; p && p.nodeType === 1; p = p.parentNode) if (p.localName === 'svg') return p; return null; }
    getBBox() { const b = boxOf(this); return b ? new g.DOMRect(b.x, b.y, b.width, b.height) : new g.DOMRect(); }
    getTotalLength() { return 0; }
    getComputedTextLength() { return 0; }
  }
  class SVGSVGElement extends SVGElement {}
  class DocumentFragment extends Node {
    getElementById(i) { return this.querySelectorAll('[id]').find((e) => e.id === String(i)) || null; }
  }
  // A host's shadow tree. It has no parent: events and `isConnected` go on through `host`.
  const shadows = new WeakMap();
  // The slot that shows `n`, a child of a shadow host.
  const slotOf = (n) => {
    const root = n.parentNode && shadows.get(n.parentNode);
    if (!root || (n.nodeType !== 1 && n.nodeType !== 3)) return null;
    const name = n.nodeType === 1 ? n.getAttribute('slot') || '' : '';
    return root.querySelectorAll('slot').find((s) => (s.getAttribute('name') || '') === name) || null;
  };
  class ShadowRoot extends DocumentFragment {
    get host() { return this.__host; }
    get mode() { return this.__mode; }
    get innerHTML() { return this.childNodes.map((c) => (c.nodeType === 1 ? c.outerHTML : c.nodeType === 8 ? '<!--' + c.data + '-->' : c.data.replace(/&/g, '&amp;').replace(/</g, '&lt;'))).join(''); }
    set innerHTML(v) { N('setinner', this.__id, String(v)); }
    get activeElement() { return null; }
  }
  Object.defineProperty(Element.prototype, 'attachShadow', {
    configurable: true,
    writable: true,
    value(init) {
      const mode = init && init.mode;
      if (mode !== 'open' && mode !== 'closed') throw new TypeError('A shadow root is open or closed');
      const id = N('shadow', this.__id);
      const root = Object.create(ShadowRoot.prototype);
      for (const [name, value] of Object.entries({ __id: id, __host: this, __mode: mode })) Object.defineProperty(root, name, { value });
      cache.set(id, root);
      shadows.set(this, root);
      roots.push(root);
      return root;
    },
  });
  Object.defineProperty(Element.prototype, 'shadowRoot', { configurable: true, enumerable: true, get() { const r = shadows.get(this); return r && r.mode === 'open' ? r : null; } });
  g.ShadowRoot = ShadowRoot;
  class PointerEvent extends MouseEvent {}
  class DOMException extends Error {
    constructor(m, n) { super(m); this.name = n || 'Error'; this.code = 0; }
  }
  // The files the agent put in a file box are the host's: a script has a file's name, type and size
  // and can send it in a `FormData`, but never reads what is in it.
  const held = new WeakMap();
  const unreadable = () => new DOMException('The host holds this file: a script can send it in a form but not read it.', 'NotReadableError');
  class Blob {
    constructor(parts, o) {
      // Blobs here are text. One made from bytes is marked, so that it is never sent as if it held them.
      this.__t = (parts || []).map((p) => { if (held.has(p)) throw unreadable(); if (p instanceof ArrayBuffer || ArrayBuffer.isView(p) || (p && p.__binary)) this.__binary = true; return typeof p === 'string' ? p : p && p.__t !== undefined ? p.__t : String(p); }).join('');
      this.type = (o && o.type) || '';
    }
    get size() { return this.__t.length; }
    text() { return Promise.resolve(this.__t); }
    arrayBuffer() { return Promise.resolve(new g.TextEncoder().encode(this.__t).buffer); }
    slice(a, b, t) { const x = new Blob([this.__t.slice(a, b)], { type: t || '' }); if (this.__binary) x.__binary = true; return x; }
  }
  class File extends Blob {
    constructor(parts, name, o) { super(parts, o); this.name = String(name); this.lastModified = (o && o.lastModified) || 0; }
  }
  class HostFile extends File {
    constructor(label, name, type, size) { super([], name, { type }); held.set(this, label); Object.defineProperty(this, '__size', { value: size }); Object.defineProperty(this, '__held', { value: true }); }
    get size() { return this.__size; }
    text() { return Promise.reject(unreadable()); }
    arrayBuffer() { return Promise.reject(unreadable()); }
    slice() { throw unreadable(); }
  }
  const failRead = (reader) => {
    reader.error = unreadable();
    Promise.resolve().then(() => { for (const t of ['error', 'loadend']) { const e = new Event(t); if (reader['on' + t]) reader['on' + t]({ target: reader }); reader.dispatchEvent(e); } });
  };
  class FileReader extends EventTarget {
    readAsArrayBuffer(b) { if (held.has(b)) { failRead(this); return; } this.result = new g.TextEncoder().encode(b.__t).buffer; Promise.resolve().then(() => { if (this.onload) this.onload({ target: this }); this.dispatchEvent(new Event('load')); }); }
    readAsText(b) { if (held.has(b)) { failRead(this); return; } this.result = b.__t; Promise.resolve().then(() => { if (this.onload) this.onload({ target: this }); this.dispatchEvent(new Event('load')); }); }
    readAsDataURL(b) { if (held.has(b)) { failRead(this); return; } this.result = 'data:' + (b.type || 'application/octet-stream') + ';base64,' + g.btoa(b.__t); Promise.resolve().then(() => { if (this.onload) this.onload({ target: this }); this.dispatchEvent(new Event('load')); }); }
  }
  let building = new WeakSet();
  class FormData {
    constructor(form, submitter) {
      this.__e = [];
      if (form === undefined) return;
      if (!form || form.localName !== 'form') throw new TypeError('FormData takes a form');
      if (building.has(form)) throw new g.DOMException('The form is being read already', 'InvalidStateError');
      for (const el of form.elements) {
        const n = el.getAttribute('name');
        if (!n || el.disabled || el.localName === 'fieldset' || el.localName === 'output' || el.localName === 'object') continue;
        const ty = el.type;
        if ((ty === 'checkbox' || ty === 'radio') && !el.checked) continue;
        if (el.localName === 'button' || ty === 'submit' || ty === 'button' || ty === 'reset' || ty === 'image') { if (el === submitter) this.__e.push([n, el.value]); continue; }
        if (ty === 'file') {
          // An empty box sends an empty file, as in a browser.
          const chosen = el.files;
          for (const f of chosen && chosen.length ? chosen : [new File([], '', { type: 'application/octet-stream' })]) this.__e.push([n, f]);
          continue;
        }
        if (el.localName === 'select') { for (const o of el.selectedOptions) this.__e.push([n, o.value]); continue; }
        this.__e.push([n, el.value]);
      }
      if (custom) custom.formValues(form, this);
      // Listeners may add what the form's own fields do not hold.
      const ev = new g.Event('formdata', { bubbles: true });
      Object.defineProperty(ev, 'formData', { value: this });
      building.add(form);
      try { form.dispatchEvent(ev); } finally { building.delete(form); }
    }
    append(k, v, fileName) { this.__e.push([String(k), v, fileName === undefined ? undefined : String(fileName)]); }
    set(k, v, fileName) { this.delete(k); this.append(k, v, fileName); }
    // Five strings an entry for the host, which encodes the body: kind, name and what the kind needs.
    __parts() {
      const flat = [];
      for (const [k, v, fileName] of this.__e) {
        if (held.has(v)) flat.push('f', k, held.get(v), '', '');
        else if (v instanceof Blob && v.__binary) throw new TypeError('bytes cannot be uploaded from a script: only text, and the files the host holds');
        else if (v instanceof Blob) flat.push('b', k, fileName !== undefined ? fileName : v instanceof File ? v.name : 'blob', v.type || 'application/octet-stream', v.__t);
        else flat.push('t', k, String(v), '', '');
      }
      return flat;
    }
    get(k) { const e = this.__e.find((x) => x[0] === String(k)); return e ? e[1] : null; }
    getAll(k) { return this.__e.filter((x) => x[0] === String(k)).map((x) => x[1]); }
    has(k) { return this.__e.some((x) => x[0] === String(k)); }
    delete(k) { this.__e = this.__e.filter((x) => x[0] !== String(k)); }
    forEach(f) { for (const [k, v] of this.__e) f(v, k, this); }
    entries() { return this.__e.map((x) => [x[0], x[1]])[Symbol.iterator](); }
    keys() { return this.__e.map((x) => x[0])[Symbol.iterator](); }
    values() { return this.__e.map((x) => x[1])[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
  }
  class MessagePort extends EventTarget {
    postMessage(d) { const o = this.__o; Promise.resolve().then(() => { const e = new Event('message'); e.data = d; if (o.onmessage) o.onmessage(e); o.dispatchEvent(e); }); }
    start() {} close() {}
  }
  class MessageChannel {
    constructor() { this.port1 = new MessagePort(); this.port2 = new MessagePort(); this.port1.__o = this.port2; this.port2.__o = this.port1; }
  }
  const XML_TYPES = ['text/xml', 'application/xml', 'application/xhtml+xml', 'image/svg+xml'];
  class DOMParser {
    parseFromString(s, type) {
      const t = String(type);
      if (t === 'text/html') return another(N('parsedoc', String(s)));
      if (!XML_TYPES.includes(t)) throw new TypeError('parseFromString: ' + t + ' is not a type it reads');
      // There is no XML parser: the markup is read as HTML and its first element made the root.
      const made = another(N('newdoc'));
      const holder = another(N('parsedoc', '')).body;
      holder.innerHTML = String(s).replace(/<\?[\s\S]*?\?>|<!DOCTYPE[^>]*>/gi, '');
      const root = holder.childNodes.find((c) => c.nodeType === 1);
      if (root) made.appendChild(root);
      return made;
    }
  }
  const stream = (name) => ({ [name]: class { constructor() { throw new TypeError(name + ' is not available'); } } })[name];
  g.CompressionStream = stream('CompressionStream'); g.DecompressionStream = stream('DecompressionStream');
  g.WebAssembly = { Module: class Module { constructor() { throw new g.WebAssembly.CompileError('WebAssembly is not available'); } }, Instance: class Instance {}, CompileError: class CompileError extends Error {}, RuntimeError: class RuntimeError extends Error {}, LinkError: class LinkError extends Error {}, compile() { return Promise.reject(new g.WebAssembly.CompileError('WebAssembly is not available')); }, instantiate() { return Promise.reject(new g.WebAssembly.CompileError('WebAssembly is not available')); }, validate: () => false };
  g.Image = function Image() { return g.document.createElement('img'); };
  g.Option = function Option(text, value) { const o = g.document.createElement('option'); if (text !== undefined) o.textContent = text; if (value !== undefined) o.setAttribute('value', value); return o; };
  for (const [k, v] of Object.entries({ ...tagClasses, SVGElement, SVGSVGElement, DocumentFragment, PointerEvent, DOMException, Blob, File, FileReader, FormData, MessagePort, MessageChannel, DOMParser })) {
    Object.defineProperty(g, k, { value: v, writable: true, configurable: true });
  }

  let state = 'loading';
  let currentScript = null;
  const document = wrap(0);
  documents.add(document);
  g.window = g; g.self = g; g.top = g; g.parent = g; g.frames = g;
  g.document = document;
  // As in a browser, nothing above the window can be given another prototype. A `Proxy` there
  // would be asked about every name a script does not define, and so would read, word for word,
  // the text of another origin's file loaded as a script.
  {
    const protoOf = Object.getPrototypeOf;
    const setObject = Object.setPrototypeOf;
    const setReflect = Reflect.setPrototypeOf;
    const accessor = Object.getOwnPropertyDescriptor(Object.prototype, '__proto__');
    const above = protoOf(g);
    // Checked after the change, not by what it was made to: a `Proxy` around the window is
    // another object that hands the change on to it.
    const guarded = (set) => {
      let answer;
      let moved = false;
      try { answer = set(); } finally {
        if (protoOf(g) !== above) { setObject(g, above); moved = true; }
      }
      return moved ? null : { answer };
    };
    const refuse = () => { throw new TypeError('Immutable prototype object'); };
    Object.setPrototypeOf = { setPrototypeOf(o, p) { const done = guarded(() => setObject(o, p)); return done ? done.answer : refuse(); } }.setPrototypeOf;
    Reflect.setPrototypeOf = { setPrototypeOf(o, p) { const done = guarded(() => setReflect(o, p)); return done ? done.answer : false; } }.setPrototypeOf;
    if (accessor && accessor.set) {
      const set = accessor.set;
      const with_ = { set __proto__(p) { const self = this; if (!guarded(() => applyOf(set, self, [p]))) refuse(); } };
      Object.defineProperty(Object.prototype, '__proto__', { get: accessor.get, set: Object.getOwnPropertyDescriptor(with_, '__proto__').set, enumerable: false, configurable: true });
    }
  }
  for (const [k, v] of Object.entries({ EventTarget, Event, CustomEvent, UIEvent, MouseEvent, KeyboardEvent, InputEvent, Node, CharacterData, Text, Comment, Element, HTMLElement, Document })) {
    Object.defineProperty(g, k, { value: v, writable: true, configurable: true });
  }
  // Window is an event target: borrow the methods.
  // A page calls them bare (`addEventListener('online', ...)`), with no `this`: that means the window.
  for (const m of ['addEventListener', 'removeEventListener', 'dispatchEvent']) {
    const own = EventTarget.prototype[m];
    g[m] = { [m](...a) { return own.apply(this ?? g, a); } }[m];
  }
  Object.defineProperty(document, '__setState', { value: (s) => { state = s; } });
  Object.defineProperty(g, '__ekSetScript', { value: (id) => { currentScript = wrap(id); } });

  const part = (n) => N('urlpart', n);
  g.location = {
    get href() { return part('href'); },
    get origin() { return part('origin'); }, get protocol() { return part('protocol'); },
    get host() { return part('host'); }, get hostname() { return part('hostname'); },
    get port() { return part('port'); }, get pathname() { return part('pathname'); },
    get search() { return part('search'); }, get hash() { return part('hash'); },
    set href(v) { goTo(String(v), false); },
    // Alone among these, the fragment setter goes from the page's own address, not its base.
    set hash(v) { const h = String(v); goTo(h.startsWith('#') ? h : '#' + h, false, true); },
    assign(v) { goTo(String(v), false); }, replace(v) { goTo(String(v), true); }, reload() {}, toString() { return part('href'); },
  };

  // The history of this run, as far as this document knows it. The session holds the entries.
  const toText = JSON.stringify;
  const fromText = JSON.parse;
  let histLength = N('histlength') || 1;
  let histIndex = N('histindex') || 0;
  const revive = (text) => { if (text === null || text === undefined) return null; try { return fromText(text); } catch (_e) { return null; } };
  let histState = revive(N('histstate'));
  const MAX_STATE = 1024 * 1024;
  function change(replace, data, url) {
    let text = null;
    if (data !== undefined && data !== null) {
      text = toText(data);
      if (text === undefined || text.length > MAX_STATE) throw new g.DOMException('The state cannot be saved', 'DataCloneError');
    }
    const to = url === undefined || url === null || String(url) === '' ? part('href') : String(url);
    if (!N(replace ? 'replacestate' : 'pushstate', to, text)) {
      throw new g.DOMException('A page may only show addresses of its own origin', 'SecurityError');
    }
    histState = revive(text);
    if (!replace) { histIndex += 1; histLength = histIndex + 1; }
  }
  // `popstate` comes at once. `hashchange` waits its turn on the timer queue, as in a browser,
  // and carries the two addresses of its own move, whatever the address is by then.
  function moved(oldUrl) {
    const newUrl = part('href');
    const pop = new g.Event('popstate');
    pop.state = histState;
    g.dispatchEvent(pop);
    const hashOf = (u) => u.indexOf('#') < 0 ? '' : u.slice(u.indexOf('#'));
    if (hashOf(oldUrl) === hashOf(newUrl)) return;
    const changed = () => {
      const ev = new g.Event('hashchange');
      ev.oldURL = oldUrl; ev.newURL = newUrl;
      g.dispatchEvent(ev);
    };
    timers.push({ id: nextTimer++, at: now, fn: changed, a: [], every: -1 });
  }
  // A change of fragment alone loads nothing.
  function goTo(to, replace, fromAddress) {
    const before = part('href');
    const bare = (u) => u.indexOf('#') < 0 ? u : u.slice(0, u.indexOf('#'));
    let next;
    try { next = N('urlparse', to, fromAddress ? before : N('base'))[0]; } catch (_e) { next = null; }
    if (next !== null && next.indexOf('#') >= 0 && bare(next) === bare(before)) {
      if (next === before) return;
      change(replace, null, next);
      moved(before);
      return;
    }
    // Resolved now: the address may move again before the session follows this.
    N('nav', next === null ? to : next, replace);
  }
  g.history = {
    get length() { return histLength; },
    get state() { return histState; },
    scrollRestoration: 'auto',
    pushState(data, _title, url) { change(false, data, url); },
    replaceState(data, _title, url) { change(true, data, url); },
    back() { N('go', -1); },
    forward() { N('go', 1); },
    go(n) { N('go', Number(n) || 0); },
  };
  g.navigator = { userAgent: N('useragent'), language: 'en', languages: ['en'], platform: '', onLine: N('online'), cookieEnabled: N('cookies'), webdriver: false };
  // The window is the size the host gives it, and changes only when the host says so. A media
  // query is answered true, false, or null for a question not known here, which never matches,
  // negated or not.
  let winW = N('windowwidth'), winH = N('windowheight');
  const MEDIA_SIZES = { resolution: 1, '-webkit-device-pixel-ratio': 1, color: 8, 'color-index': 0, monochrome: 0, grid: 0 };
  const MEDIA_WORDS = { 'prefers-color-scheme': 'light', 'prefers-reduced-motion': 'no-preference', 'prefers-reduced-transparency': 'no-preference', 'prefers-contrast': 'no-preference', 'forced-colors': 'none', pointer: 'fine', 'any-pointer': 'fine', hover: 'hover', 'any-hover': 'hover', 'display-mode': 'browser', update: 'fast', scripting: 'enabled', 'color-gamut': 'srgb', 'dynamic-range': 'standard', 'overflow-block': 'scroll', 'overflow-inline': 'scroll' };
  // How many CSS pixels one of each length is, and how many dots per pixel one of each resolution.
  const MEDIA_LENGTHS = { px: 1, em: 16, rem: 16, ch: 8, ex: 8, pt: 4 / 3, pc: 16, in: 96, cm: 96 / 2.54, mm: 96 / 25.4, q: 96 / 101.6 };
  // Everything a media query reads that follows the window's size.
  function sizeMedia() {
    MEDIA_SIZES.width = MEDIA_SIZES['device-width'] = winW;
    MEDIA_SIZES.height = MEDIA_SIZES['device-height'] = winH;
    MEDIA_SIZES['aspect-ratio'] = MEDIA_SIZES['device-aspect-ratio'] = winW / winH;
    MEDIA_WORDS.orientation = winW > winH ? 'landscape' : 'portrait';
    MEDIA_LENGTHS.vw = winW / 100;
    MEDIA_LENGTHS.vh = winH / 100;
    MEDIA_LENGTHS.vmin = Math.min(winW, winH) / 100;
    MEDIA_LENGTHS.vmax = Math.max(winW, winH) / 100;
  }
  sizeMedia();
  const MEDIA_DENSITIES = { dppx: 1, x: 1, dpi: 1 / 96, dpcm: 2.54 / 96 };
  const known = (table, name) => Object.prototype.hasOwnProperty.call(table, name);
  // NaN for a value the feature does not take: a length needs its unit, a count must have none.
  function mediaNumber(name, value) {
    const ratio = name.endsWith('aspect-ratio') && /^(\d*\.?\d+)\s*\/\s*(\d*\.?\d+)$/.exec(value);
    if (ratio) return Number(ratio[1]) / Number(ratio[2]);
    const m = /^([+-]?(?:\d*\.)?\d+(?:e[+-]?\d+)?)([a-z]*)$/.exec(value);
    if (!m) return NaN;
    const n = Number(m[1]), unit = m[2];
    const units = name.endsWith('width') || name.endsWith('height') ? MEDIA_LENGTHS : name === 'resolution' ? MEDIA_DENSITIES : null;
    if (!units) return unit ? NaN : n;
    if (known(units, unit)) return n * units[unit];
    return !unit && n === 0 ? 0 : NaN;
  }
  function mediaCompare(name, op, value) {
    if (!known(MEDIA_SIZES, name)) return null;
    const have = MEDIA_SIZES[name], want = mediaNumber(name, value);
    if (Number.isNaN(want)) return null;
    return op === '>=' ? have >= want : op === '<=' ? have <= want : op === '>' ? have > want : op === '<' ? have < want : have === want;
  }
  function mediaFeature(text) {
    const colon = text.indexOf(':');
    if (colon >= 0) {
      let name = text.slice(0, colon).trim();
      const value = text.slice(colon + 1).trim();
      const bound = /^(-webkit-)?(min|max)-(.*)$/.exec(name);
      if (bound) return mediaCompare((bound[1] || '') + bound[3], bound[2] === 'min' ? '>=' : '<=', value);
      if (known(MEDIA_SIZES, name)) return mediaCompare(name, '=', value);
      return known(MEDIA_WORDS, name) ? MEDIA_WORDS[name] === value : null;
    }
    const parts = text.split(/\s*(<=|>=|<|>|=)\s*/);
    if (parts.length === 1) {
      const name = parts[0];
      if (known(MEDIA_SIZES, name)) return MEDIA_SIZES[name] !== 0;
      return known(MEDIA_WORDS, name) ? MEDIA_WORDS[name] !== 'none' && MEDIA_WORDS[name] !== 'no-preference' : null;
    }
    // Ranges: `width >= 40em`, `40em <= width`, `400px < width <= 700px`.
    const flip = { '<': '>', '>': '<', '<=': '>=', '>=': '<=', '=': '=' };
    if (parts.length === 3) {
      return known(MEDIA_SIZES, parts[0]) ? mediaCompare(parts[0], parts[1], parts[2]) : mediaCompare(parts[2], flip[parts[1]], parts[0]);
    }
    if (parts.length !== 5 || parts[1][0] !== parts[3][0] || parts[1] === '=') return null;
    return mediaAll([mediaCompare(parts[2], flip[parts[1]], parts[0]), mediaCompare(parts[2], parts[3], parts[4])]);
  }
  const mediaAll = (list) => (list.includes(false) ? false : list.includes(null) ? null : true);
  const mediaAny = (list) => (list.includes(true) ? true : list.includes(null) ? null : false);
  const mediaNot = (answer) => (answer === null ? null : !answer);
  // Words and bracketed groups, a group without its own brackets.
  function mediaTokens(text) {
    const tokens = [];
    let depth = 0, held = '';
    const word = () => { for (const w of held.split(/\s+/)) if (w) tokens.push({ word: w }); held = ''; };
    for (const c of text) {
      // `and(` is a function to CSS, not the word and a group.
      if (c === '(') { if (depth === 0) { if (/[^\s)]$/.test(held)) return null; word(); } else held += c; depth += 1; }
      else if (c === ')') { depth -= 1; if (depth < 0) return null; if (depth === 0) { tokens.push({ group: held.trim() }); held = ''; } else held += c; }
      else held += c;
    }
    if (depth !== 0) return null;
    word();
    return tokens;
  }
  // `(a) and (b)`, `(a) or (b)`, `not (a)`: never `and` and `or` side by side.
  function mediaCondition(tokens, deep) {
    if (!tokens || !tokens.length || deep > 8) return null;
    const one = (t) => {
      if (!t || t.group === undefined) return null;
      return t.group.startsWith('(') || t.group.startsWith('not ') ? mediaCondition(mediaTokens(t.group), deep + 1) : mediaFeature(t.group);
    };
    if (tokens[0].word === 'not') return tokens.length === 2 ? mediaNot(one(tokens[1])) : null;
    const joiner = tokens.length > 1 ? tokens[1].word : 'and';
    if (joiner !== 'and' && joiner !== 'or') return null;
    const answers = [];
    for (let i = 0; i < tokens.length; i += 2) {
      if (i && tokens[i - 1].word !== joiner) return null;
      answers.push(one(tokens[i]));
    }
    return joiner === 'and' ? mediaAll(answers) : mediaAny(answers);
  }
  function mediaQuery(text) {
    const tokens = mediaTokens(text);
    if (!tokens) return null;
    let at = 0, negate = false;
    if (tokens[at] && (tokens[at].word === 'not' || tokens[at].word === 'only') && tokens[at + 1] && tokens[at + 1].word !== undefined) {
      negate = tokens[at].word === 'not';
      at += 1;
    }
    if (!tokens[at] || tokens[at].word === undefined || tokens[at].word === 'not') return mediaCondition(tokens.slice(at), 0);
    if (['and', 'or', 'only', 'layer'].includes(tokens[at].word)) return null;
    const type = tokens[at].word === 'screen' || tokens[at].word === 'all';
    const rest = tokens.slice(at + 1);
    let answer = type;
    // After a media type only `and` may follow.
    if (rest.length) answer = rest[0].word === 'and' && !rest.some((t) => t.word === 'or') ? mediaAll([type, mediaCondition(rest.slice(1), 0)]) : null;
    return negate ? mediaNot(answer) : answer;
  }
  // The queries somebody listens to, to be told when the window changes their answer.
  const listened = [];
  const MAX_LISTENED = 500;
  function answerOf(media) {
    const text = media.slice(0, 1000).replace(/\/\*[\s\S]*?\*\//g, ' ').toLowerCase().trim();
    // A comma means "or". An empty query matches.
    return !text || text.split(',').some((q) => mediaQuery(q.trim()) === true);
  }
  class MediaQueryList {
    constructor(media) {
      this.media = String(media);
      this.__onchange = null;
      this.__listeners = [];
      this.__last = answerOf(this.media);
    }
    get matches() { return answerOf(this.media); }
    get onchange() { return this.__onchange; }
    set onchange(f) { this.__onchange = typeof f === 'function' ? f : null; if (this.__onchange) listen(this); }
    addEventListener(type, f) { if (type === 'change') this.addListener(f); }
    removeEventListener(type, f) { if (type === 'change') this.removeListener(f); }
    addListener(f) {
      if ((typeof f !== 'function' && !(f && typeof f.handleEvent === 'function')) || this.__listeners.includes(f)) return;
      this.__listeners.push(f);
      listen(this);
    }
    removeListener(f) {
      const at = this.__listeners.indexOf(f);
      if (at >= 0) this.__listeners.splice(at, 1);
    }
  }
  function listen(list) {
    if (listened.length < MAX_LISTENED && !listened.includes(list)) {
      list.__last = list.matches;
      listened.push(list);
    }
  }
  function tellMedia() {
    for (let i = 0; i < listened.length; i += 1) {
      const list = listened[i];
      const now = list.matches;
      if (now === list.__last) continue;
      list.__last = now;
      const event = new Event('change');
      event.matches = now;
      event.media = list.media;
      const all = [list.__onchange];
      for (let j = 0; j < list.__listeners.length; j += 1) all.push(list.__listeners[j]);
      for (let j = 0; j < all.length; j += 1) {
        const f = all[j];
        if (!f) continue;
        try { if (typeof f === 'function') f.call(list, event); else f.handleEvent(event); } catch (e) { g.reportError(e); }
      }
    }
  }
  const screen = { colorDepth: 24 };
  const visual = { scale: 1, offsetLeft: 0, offsetTop: 0, pageLeft: 0, pageTop: 0, addEventListener() {}, removeEventListener() {} };
  function sizeWindow() {
    screen.width = screen.availWidth = visual.width = g.innerWidth = g.outerWidth = winW;
    screen.height = screen.availHeight = visual.height = g.innerHeight = g.outerHeight = winH;
  }
  g.screen = screen;
  sizeWindow();
  g.devicePixelRatio = 1; g.scrollX = 0; g.scrollY = 0;
  g.scrollTo = g.scroll = g.scrollBy = g.focus = g.blur = () => {};
  // Only what layout says: whether an element is shown, and how it is placed.
  // What the host knows of an element's style: what layout found, then what the element says
  // itself, then the value a property has when nothing sets it. A stylesheet's other values are
  // not read here.
  g.getComputedStyle = (el) => {
    if (!el || typeof el.__id !== 'number') throw new TypeError('getComputedStyle needs an element');
    const b = boxOf(el);
    const known = b && b.display ? { display: b.display, visibility: b.visible ? 'visible' : 'hidden', position: b.position } : {};
    const own = styleProxy(el);
    // What the element says itself, without the priority, and from a `margin` or `padding` that
    // names all four sides at once.
    const inline = (name) => {
      let set = own.getPropertyValue(name);
      const side = !set && /^(margin|padding)-(top|right|bottom|left)$/.exec(name);
      if (side) {
        const all = own.getPropertyValue(side[1]).replace(/\s*!important\s*$/i, '').split(/\s+/).filter(Boolean);
        const at = { top: 0, right: 1, bottom: 2, left: 3 }[side[2]];
        set = all[at] ?? all[at - 2] ?? all[0] ?? '';
      }
      return set.replace(/\s*!important\s*$/i, '');
    };
    const value = (name) => (Object.prototype.hasOwnProperty.call(known, name) ? known[name]
      : inline(name) || (Object.prototype.hasOwnProperty.call(INITIAL, name) ? INITIAL[name] : ''));
    const base = { getPropertyValue: (p) => value(String(p)), length: 0, [Symbol.toStringTag]: 'CSSStyleDeclaration' };
    return new Proxy(base, {
      has: (target, k) => isProperty(k) || k in target,
      // An ordinary object's own names (`toString`, `hasOwnProperty`) stay what they are.
      get: (target, k) => (typeof k !== 'string' || k in target ? target[k] : isProperty(k) || k.startsWith('-') ? value(k === 'cssFloat' ? 'float' : kebab(k)) : undefined),
      set: () => false,
    });
  };
  g.MediaQueryList = MediaQueryList;
  g.matchMedia = (q) => new MediaQueryList(q);
  g.MutationObserver = MutationObserver;
  g.WebKitMutationObserver = MutationObserver;
  // Only the one shape of question htmx asks: elements with an attribute starting with a prefix.
  g.XPathEvaluator = class XPathEvaluator {
    createExpression(expression) {
      const text = String(expression);
      const prefixes = [...text.matchAll(/starts-with\(name\(\),\s*["']([^"']+)["']\)/g)].map((m) => m[1]);
      if (!text.startsWith('.//*') || !prefixes.length) throw new g.DOMException('XPath is not supported here', 'NotSupportedError');
      return {
        evaluate(context) {
          const found = context.querySelectorAll('*').filter((e) => e.getAttributeNames().some((n) => prefixes.some((p) => n.startsWith(p))));
          let i = 0;
          return { iterateNext: () => found[i++] || null };
        },
      };
    }
  };
  // Nothing scrolls, so everything that is laid out counts as inside the viewport (a page that
  // renders rows only once they are "visible" would otherwise render none). A size is told once,
  // when the element is first watched: with no layout there is none to tell.
  g.ResizeObserver = class ResizeObserver {
    constructor(cb) { this.cb = cb; this.seen = new Set(); }
    observe(el) {
      if (this.seen.has(el)) return;
      this.seen.add(el);
      g.setTimeout(() => {
        if (!this.seen.has(el)) return;
        const b = boxOf(el);
        if (!b || !b.shown) return;
        const content = [{ inlineSize: b.clientWidth, blockSize: b.clientHeight }];
        this.cb([{ target: el, contentRect: new g.DOMRect(0, 0, b.clientWidth, b.clientHeight), contentBoxSize: content, borderBoxSize: [{ inlineSize: b.offsetWidth, blockSize: b.offsetHeight }], devicePixelContentBoxSize: content }], this);
      }, 0);
    }
    unobserve(el) { this.seen.delete(el); }
    disconnect() { this.seen.clear(); }
  };
  g.IntersectionObserver = class IntersectionObserver {
    constructor(cb, opts) { this.cb = cb; this.root = (opts && opts.root) || null; this.rootMargin = (opts && opts.rootMargin) || '0px'; this.thresholds = [0]; this.seen = new Set(); }
    observe(el) {
      if (this.seen.has(el)) return;
      this.seen.add(el);
      g.setTimeout(() => { if (!this.seen.has(el)) return; const r = el.getBoundingClientRect(); this.cb([{ target: el, isIntersecting: true, intersectionRatio: 1, time: now, boundingClientRect: r, intersectionRect: r, rootBounds: null }], this); }, 0);
    }
    unobserve(el) { this.seen.delete(el); }
    disconnect() { this.seen.clear(); }
    takeRecords() { return []; }
  };
  g.PerformanceObserver = class PerformanceObserver { constructor(cb) { this.cb = cb; } observe() {} disconnect() {} takeRecords() { return []; } static get supportedEntryTypes() { return []; } };

  // Layout-shaped members answer what a page with no layout can honestly say: zero, nothing scrolled.
  {
    const scroll = new WeakMap();
    const sc = (el) => { let m = scroll.get(el); if (!m) scroll.set(el, (m = { x: 0, y: 0 })); return m; };
    const def = (proto, name, desc) => { if (!Object.getOwnPropertyDescriptor(proto, name)) Object.defineProperty(proto, name, { configurable: true, ...('value' in desc ? { writable: true } : {}), ...desc }); };
    const E = Element.prototype;
    const num = (v) => (Number.isFinite(+v) ? +v : 0);
    def(E, 'scrollTop', { get() { return sc(this).y; }, set(v) { sc(this).y = Math.max(0, num(v)); } });
    def(E, 'scrollLeft', { get() { return sc(this).x; }, set(v) { sc(this).x = Math.max(0, num(v)); } });
    for (const p of ['scrollHeight', 'scrollWidth', 'clientTop', 'clientLeft', 'offsetTop', 'offsetLeft']) def(E, p, { get() { return 0; } });
    def(E, 'offsetParent', { get() { return null; } });
    def(E, 'scrollTo', { value(a, b) { const m = sc(this); if (a && typeof a === 'object') { if (a.left !== undefined) m.x = Math.max(0, num(a.left)); if (a.top !== undefined) m.y = Math.max(0, num(a.top)); } else if (a !== undefined) { m.x = Math.max(0, num(a)); m.y = Math.max(0, num(b)); } } });
    def(E, 'scroll', { value(...a) { return this.scrollTo(...a); } });
    def(E, 'scrollBy', { value(a, b) { const m = sc(this); if (a && typeof a === 'object') { m.x = Math.max(0, m.x + num(a.left)); m.y = Math.max(0, m.y + num(a.top)); } else { m.x = Math.max(0, m.x + num(a)); m.y = Math.max(0, m.y + num(b)); } } });
    def(E, 'scrollIntoViewIfNeeded', { value() {} });
    def(E, 'getClientRects', { value() { return []; } });
    for (const m of ['setPointerCapture', 'releasePointerCapture']) def(E, m, { value() {} });
    def(E, 'hasPointerCapture', { value() { return false; } });
    def(E, 'getAnimations', { value() { return []; } });
    def(E, 'animate', { value() { const done = Promise.resolve(); const a = { finished: done, ready: done, playState: 'finished', currentTime: 0, onfinish: null, oncancel: null, cancel() {}, finish() {}, play() {}, pause() {}, reverse() {}, addEventListener() {}, removeEventListener() {} }; g.setTimeout(() => { if (typeof a.onfinish === 'function') a.onfinish({ type: 'finish' }); }, 0); return a; } });
    def(E, 'checkVisibility', { value() { for (let n = this; n && n.nodeType === 1; n = n.parentNode) { if (n.hasAttribute('hidden') || n.getAttribute('aria-hidden') === 'true' || /display:\s*none/i.test(n.getAttribute('style') || '')) return false; } return true; } });
    def(E, 'insertAdjacentText', { value(pos, text) { this.insertAdjacentElement(pos, document.createTextNode(String(text))); } });
    def(E, 'normalize', { value() {} });
    def(E, 'isSameNode', { value(o) { return this === o; } });
    def(E, 'isEqualNode', { value(o) { return !!o && this.nodeType === o.nodeType && this.nodeType === 1 ? this.outerHTML === o.outerHTML : this === o || (!!o && this.nodeValue === o.nodeValue && this.nodeType === o.nodeType); } });
    def(E, 'compareDocumentPosition', { value(o) { if (this === o) return 0; if (this.contains(o)) return 20; if (o.contains(this)) return 10; const all = document.querySelectorAll('*'); const a = all.indexOf(this); const b = all.indexOf(o); return (a < b ? 4 : 2) | 32; } });
    def(E, 'contentEditable', { get() { return this.getAttribute('contenteditable') || 'inherit'; }, set(v) { this.setAttribute('contenteditable', String(v)); } });
    def(E, 'isContentEditable', { get() { const v = this.getAttribute('contenteditable'); return v === '' || v === 'true'; } });
    def(E, 'draggable', { get() { return this.getAttribute('draggable') === 'true'; }, set(v) { this.setAttribute('draggable', v ? 'true' : 'false'); } });
    def(E, 'slot', { get() { return this.getAttribute('slot') || ''; }, set(v) { this.setAttribute('slot', String(v)); } });
    def(E, 'prefix', { get() { return null; } });
    def(Node.prototype, 'baseURI', { get() { return N('base'); } });
    def(E, 'outerText', { get() { return this.innerText; }, set(v) { this.textContent = v; } });

    const validation = (proto) => {
      def(proto, 'checkValidity', { value() { if (!unfit(this)) return true; this.dispatchEvent(new g.Event('invalid', { cancelable: true })); return false; } });
      def(proto, 'reportValidity', { value() { return this.checkValidity(); } });
      def(proto, 'setCustomValidity', { value(message) { const said = String(message); if (said) complaints.set(this, said); else complaints.delete(this); } });
      def(proto, 'validity', { get() { return validityOf(this); } });
      def(proto, 'validationMessage', { get() { return complaintOf(this); } });
      def(proto, 'willValidate', { get() { return judged(this) !== null; } });
    };

    // Fields: the selection is remembered.
    const sel = new WeakMap();
    const selOf = (el) => { let m = sel.get(el); if (!m) sel.set(el, (m = { s: null, e: null, d: 'none' })); return m; };
    const len = (el) => String(el.value || '').length;
    for (const [proto, kinds] of [[g.HTMLInputElement && g.HTMLInputElement.prototype, 'input'], [g.HTMLTextAreaElement && g.HTMLTextAreaElement.prototype, 'textarea']]) {
      if (!proto) continue;
      def(proto, 'selectionStart', { get() { const m = selOf(this); return m.s === null ? len(this) : Math.min(m.s, len(this)); }, set(v) { selOf(this).s = num(v); } });
      def(proto, 'selectionEnd', { get() { const m = selOf(this); return m.e === null ? len(this) : Math.min(m.e, len(this)); }, set(v) { selOf(this).e = num(v); } });
      def(proto, 'selectionDirection', { get() { return selOf(this).d; } });
      def(proto, 'setSelectionRange', { value(a, b, d) { const m = selOf(this); m.s = num(a); m.e = num(b); m.d = d || 'none'; } });
      def(proto, 'select', { value() { const m = selOf(this); m.s = 0; m.e = len(this); } });
      def(proto, 'setRangeText', { value(text, a, b) { const v = String(this.value || ''); const m = selOf(this); const s = a === undefined ? (m.s === null ? v.length : m.s) : num(a); const e = b === undefined ? (m.e === null ? v.length : m.e) : num(b); this.value = v.slice(0, s) + String(text) + v.slice(e); m.s = m.e = s + String(text).length; } });
      validation(proto);
      def(proto, 'labels', { get() { const id = this.getAttribute('id'); const out = id ? document.querySelectorAll('label[for="' + id + '"]') : []; const p = this.closest('label'); if (p) out.push(p); return out; } });
      for (const a of ['min', 'max', 'step', 'pattern', 'autocomplete']) def(proto, a, { get() { return this.getAttribute(a) || ''; }, set(v) { this.setAttribute(a, String(v)); } });
      def(proto, 'maxLength', { get() { const v = this.getAttribute('maxlength'); return v === null ? -1 : num(v); }, set(v) { this.setAttribute('maxlength', String(v)); } });
      def(proto, 'defaultValue', { get() { return kinds === 'textarea' ? this.textContent : (this.getAttribute('value') || ''); }, set(v) { if (kinds === 'textarea') this.textContent = String(v); else this.setAttribute('value', String(v)); } });
    }
    const inp = g.HTMLInputElement && g.HTMLInputElement.prototype;
    if (inp) {
      def(inp, 'valueAsNumber', { get() { const n = parseFloat(this.value); return Number.isNaN(n) ? NaN : n; }, set(v) { this.value = String(v); } });
      def(inp, 'indeterminate', { get() { return false; }, set() {} });
      def(inp, 'files', {
        get() {
          if ((this.getAttribute('type') || '').toLowerCase() !== 'file') return null;
          const flat = N('files', this.__id);
          const list = [];
          for (let i = 0; i < flat.length; i += 4) list.push(new HostFile(flat[i], flat[i + 1], flat[i + 2], flat[i + 3]));
          list.item = (i) => list[i] || null;
          return list;
        },
        set() {},
      });
      for (const m of ['stepUp', 'stepDown']) def(inp, m, { value() {} });
    }
    const ta = g.HTMLTextAreaElement && g.HTMLTextAreaElement.prototype;
    if (ta) {
      def(ta, 'rows', { get() { return num(this.getAttribute('rows')) || 2; }, set(v) { this.setAttribute('rows', String(v)); } });
      def(ta, 'cols', { get() { return num(this.getAttribute('cols')) || 20; }, set(v) { this.setAttribute('cols', String(v)); } });
      def(ta, 'textLength', { get() { return len(this); } });
    }
    for (const name of ['HTMLButtonElement', 'HTMLSelectElement', 'HTMLFieldSetElement', 'HTMLOutputElement']) {
      const proto = g[name] && g[name].prototype;
      if (!proto) continue;
      validation(proto);
    }
    const form = g.HTMLFormElement && g.HTMLFormElement.prototype;
    if (form) {
      def(form, 'encType', { get() { return this.getAttribute('enctype') || 'application/x-www-form-urlencoded'; } });
      def(form, 'checkValidity', { value() { return allValid(this); } });
      def(form, 'reportValidity', { value() { return allValid(this); } });
      def(form, 'requestSubmit', { value(submitter) { if (firing.has(this.__id) || holdsBack(this, submitter)) return; const ev = new Event('submit', { bubbles: true, cancelable: true }); if (submitter) ev.submitter = submitter; if (!tell(this, ev)) this.submit(); } });
    }

    // The document: what is true of a page that is loaded, visible and has no layout.
    const D = document;
    const defd = (name, desc) => { if (!(name in D)) Object.defineProperty(D, name, { configurable: true, ...desc }); };
    defd('visibilityState', { get() { return 'visible'; } });
    defd('hidden', { get() { return false; } });
    defd('referrer', { get() { return ''; } });
    defd('domain', { get() { return g.location.hostname; } });
    defd('characterSet', { get() { return 'UTF-8'; } });
    defd('contentType', { get() { return 'text/html'; } });
    defd('compatMode', { get() { return 'CSS1Compat'; } });
    defd('documentURI', { get() { return g.location.href; } });
    defd('doctype', { get() { return null; } });
    defd('dir', { get() { return ''; } });
    defd('scrollingElement', { get() { return D.documentElement; } });
    defd('fullscreenElement', { get() { return null; } });
    defd('forms', { get() { return D.querySelectorAll('form'); } });
    defd('links', { get() { return D.querySelectorAll('a[href],area[href]'); } });
    defd('images', { get() { return D.querySelectorAll('img'); } });
    defd('scripts', { get() { return D.querySelectorAll('script'); } });
    defd('fonts', { get() { return { ready: Promise.resolve(), status: 'loaded', load() { return Promise.resolve([]); }, check() { return true; }, addEventListener() {}, removeEventListener() {}, forEach() {} }; } });
    if (!D.getElementsByName) D.getElementsByName = (n) => D.querySelectorAll('[name="' + String(n).replace(/"/g, '') + '"]');
    if (!D.elementsFromPoint) D.elementsFromPoint = () => [];
    if (!D.getSelection) D.getSelection = () => g.getSelection();
  }
  g.getSelection = () => ({ rangeCount: 0, isCollapsed: true, type: 'None', anchorNode: null, focusNode: null, anchorOffset: 0, focusOffset: 0, toString: () => '', removeAllRanges() {}, addRange() {}, removeRange() {}, collapse() {}, getRangeAt() { throw new Error('IndexSizeError'); } });
  g.reportError = (e) => { say(e); };
  g.print = () => {};
  g.open = () => null;
  g.close = () => {};
  g.visualViewport = visual;
  g.DOMRect = class DOMRect { constructor(x = 0, y = 0, w = 0, h = 0) { this.x = x; this.y = y; this.width = w; this.height = h; this.top = Math.min(y, y + h); this.left = Math.min(x, x + w); this.right = Math.max(x, x + w); this.bottom = Math.max(y, y + h); } toJSON() { return { ...this }; } };
  g.NodeFilter = { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 0xffffffff, SHOW_ELEMENT: 1, SHOW_TEXT: 4, SHOW_COMMENT: 128 };
  for (const [name, base] of [['FocusEvent', 'UIEvent'], ['WheelEvent', 'MouseEvent'], ['TouchEvent', 'UIEvent'], ['DragEvent', 'MouseEvent'], ['CompositionEvent', 'UIEvent'], ['ClipboardEvent', 'Event'], ['StorageEvent', 'Event'], ['HashChangeEvent', 'Event'], ['PopStateEvent', 'Event'], ['ErrorEvent', 'Event'], ['ProgressEvent', 'Event']]) {
    if (g[name]) continue;
    const B = g[base];
    const C = { [name]: class extends B { constructor(t, init) { super(t, init); if (init) for (const k of Object.keys(init)) if (!(k in this)) this[k] = init[k]; } } }[name];
    g[name] = C;
  }
  // Names a page tests with instanceof or reads constants from; none of these can be built by a page.
  for (const n of ['NodeList', 'HTMLCollection', 'DOMTokenList', 'NamedNodeMap', 'DOMImplementation', 'CSSStyleDeclaration', 'Attr', 'DOMStringMap', 'ShadowRoot', 'HTMLDialogElement']) if (!g[n]) g[n] = class { constructor() { throw new TypeError('Illegal constructor'); } };
  Object.setPrototypeOf(implementation, g.DOMImplementation.prototype);
  g.navigator.hardwareConcurrency = 1;
  g.navigator.maxTouchPoints = 0;
  g.navigator.vendor = '';
  g.navigator.sendBeacon = () => false;
  g.navigator.permissions = { query: () => Promise.resolve({ state: 'denied', addEventListener() {}, removeEventListener() {} }) };
  g.navigator.clipboard = { writeText: () => Promise.reject(new DOMException('Clipboard access is not allowed here', 'NotAllowedError')), readText: () => Promise.reject(new DOMException('Clipboard access is not allowed here', 'NotAllowedError')), write: () => Promise.reject(new DOMException('Clipboard access is not allowed here', 'NotAllowedError')), read: () => Promise.reject(new DOMException('Clipboard access is not allowed here', 'NotAllowedError')) };

  const console = {};
  for (const level of ['log', 'info', 'debug', 'warn', 'error', 'trace']) {
    console[level] = (...a) => N('log', level, a.map((x) => { try { return typeof x === 'string' ? x : x instanceof Error ? String(x) + ' | ' + String(x.stack).split('\n').slice(0, 5).join(' / ') : JSON.stringify(x); } catch (_e) { return String(x); } }).join(' '));
  }
  console.assert = (c, ...a) => { if (!c) console.error('Assertion failed', ...a); };
  console.dir = console.table = console.group = console.groupEnd = console.time = console.timeEnd = () => {};
  g.console = console;

  // The host carries each origin's storage from one page to the next. It is handed over pair by
  // pair, so nothing a page does to JSON or to Array changes what is carried.
  const MapOf = Map;
  const eachOf = Function.prototype.call.bind(Map.prototype.forEach);
  const STORE_LIMIT = 5 * 1024 * 1024; // characters of keys and values, as browsers allow
  const stores = {};
  const store = (kind) => {
    const m = new MapOf();
    let size = 0;
    const cost = (k) => (m.has(k) ? k.length + m.get(k).length : 0);
    for (let i = 0; ; i++) {
      const k = N('storedkey', kind, i);
      if (k === null) break;
      const v = N('storedvalue', kind, i);
      m.set(k, v);
      size += k.length + v.length;
    }
    stores[kind] = m;
    return {
      get length() { return m.size; },
      getItem: (k) => (m.has(String(k)) ? m.get(String(k)) : null),
      setItem: (k, v) => {
        const key = String(k);
        const value = String(v);
        const next = size - cost(key) + key.length + value.length;
        if (next > STORE_LIMIT) throw new DOMException('The storage quota has been reached', 'QuotaExceededError');
        m.set(key, value);
        size = next;
      },
      removeItem: (k) => { const key = String(k); size -= cost(key); m.delete(key); },
      clear: () => { m.clear(); size = 0; },
      key: (i) => [...m.keys()][i] ?? null,
    };
  };
  g.localStorage = store('local');
  g.sessionStorage = store('session');

  // Timers run on a virtual clock the host advances; nothing waits for real time.
  g.setTimeout = (fn, ms, ...a) => { const id = nextTimer++; timers.push({ id, at: now + Math.max(0, +ms || 0), fn, a, every: -1 }); return id; };
  g.setInterval = (fn, ms, ...a) => { const id = nextTimer++; const d = Math.max(1, +ms || 0); timers.push({ id, at: now + d, fn, a, every: d }); return id; };
  g.clearTimeout = g.clearInterval = (id) => { const i = timers.findIndex((t) => t.id === id); if (i >= 0) timers.splice(i, 1); };
  g.requestAnimationFrame = (fn) => g.setTimeout(() => fn(now), 16);
  g.cancelAnimationFrame = g.clearTimeout;
  g.requestIdleCallback = (fn) => g.setTimeout(() => fn({ didTimeout: false, timeRemaining: () => 0 }), 1);
  g.cancelIdleCallback = g.clearTimeout;
  // The engine's own promise and `then`, taken now: a library may replace either (Dexie does), and its
  // replacement schedules with `queueMicrotask`.
  const settled = Promise.resolve();
  const then = Promise.prototype.then;
  if (typeof g.queueMicrotask !== 'function') {
    g.queueMicrotask = (f) => {
      if (typeof f !== 'function') throw new TypeError('queueMicrotask takes a function');
      applyOf(then, settled, [() => f()]);
    };
  }
  g.performance = { now: () => now, timeOrigin: N('epoch'), mark() {}, measure() {}, getEntriesByType: () => [], getEntriesByName: () => [], getEntries: () => [], clearMarks() {}, clearMeasures() {}, toJSON: () => ({}) };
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
      // Bytes are read back as the text they came from: bodies here are text.
      if (held.has(body)) throw unreadable();
      const given = body != null && body.__t === undefined && g.ReadableStream && body instanceof g.ReadableStream;
      if (given) Object.defineProperty(this, '__given', { value: body, configurable: true });
      if (given) Object.defineProperty(this, '__stream', { value: body, writable: true });
      this.__body = body == null || given ? '' : body && body.__t !== undefined ? body.__t
        : body instanceof ArrayBuffer || ArrayBuffer.isView(body) ? new g.TextDecoder().decode(body) : String(body);
      this.status = init.status === undefined ? 200 : init.status;
      if (this.status !== 0 && !(this.status >= 101 && this.status <= 599)) throw new RangeError('A response status is between 200 and 599');
      this.statusText = init.statusText || '';
      this.ok = this.status >= 200 && this.status < 300;
      this.headers = new Headers(init.headers);
      this.url = init.url || '';
      this.redirected = false;
      this.type = 'default';
      this.bodyUsed = false;
    }
    // The whole body in one piece, however it is read. Reading any of it uses it up.
    get body() {
      if (this.__stream) return this.__stream;
      if (this.__body === '') return null;
      const whole = this.__body;
      const stream = new g.ReadableStream({
        pull: (c) => {
          this.bodyUsed = true;
          c.enqueue(new g.TextEncoder().encode(whole));
          c.close();
        },
      }, { highWaterMark: 0 });
      Object.defineProperty(stream, '__t', { value: whole });
      Object.defineProperty(this, '__stream', { value: stream, writable: true });
      return stream;
    }
    // A body is read once, as in a browser: a worker that forgets to `clone` fails here too.
    text() {
      if (this.bodyUsed) return Promise.reject(new TypeError('The body was already used'));
      this.bodyUsed = true;
      if (!this.__given) return Promise.resolve(this.__body);
      // Made from a stream the page wrote: read it to its end.
      const reader = this.__given.getReader();
      const decoder = new g.TextDecoder();
      let whole = '';
      const more = () => reader.read().then(({ value, done }) => {
        if (done) return whole + decoder.decode();
        whole += typeof value === 'string' ? value : decoder.decode(value, { stream: true });
        return more();
      });
      return more();
    }
    json() { return this.text().then((t) => JSON.parse(t)); }
    arrayBuffer() { return this.text().then((t) => new g.TextEncoder().encode(t).buffer); }
    blob() { return this.text().then((t) => new g.Blob([t], { type: this.headers.get('content-type') || '' })); }
    clone() {
      if (this.bodyUsed) throw new TypeError('A used response cannot be cloned');
      let body = this.__body;
      if (this.__given) {
        // One stream cannot be read twice: each gets a branch of it.
        const [mine, theirs] = this.__given.tee();
        Object.defineProperty(this, '__given', { value: mine, configurable: true });
        this.__stream = mine;
        body = theirs;
      }
      const r = new Response(body, { status: this.status, statusText: this.statusText, headers: this.headers, url: this.url });
      r.type = this.type;
      r.redirected = this.redirected;
      return r;
    }
    static json(data, init) {
      const r = new Response(JSON.stringify(data), init);
      if (!r.headers.has('content-type')) r.headers.set('content-type', 'application/json');
      return r;
    }
    static error() { const r = new Response(null, { status: 0 }); r.type = 'error'; return r; }
    static redirect(url, status) { return new Response(null, { status: status || 302, headers: { location: new g.URL(url, N('base')).href } }); }
  }
  class URLSearchParams {
    constructor(init) {
      // Set by the URL these belong to, to hear about a change.
      Object.defineProperty(this, '__changed', { writable: true, value: null });
      this.__l = [];
      if (init && typeof init === 'object' && typeof init[Symbol.iterator] === 'function') for (const [k, v] of init) this.__l.push([String(k), String(v)]);
      else if (init && typeof init === 'object') for (const k of Object.keys(init)) this.__l.push([k, String(init[k])]);
      else if (init !== undefined) this.__read(String(init));
    }
    __read(query) {
      this.__l = [];
      for (const part of query.replace(/^\?/, '').split('&')) {
        if (!part) continue;
        const i = part.indexOf('=');
        const dec = (x) => { try { return decodeURIComponent(x.replace(/\+/g, ' ')); } catch (_e) { return x.replace(/\+/g, ' '); } };
        this.__l.push([dec(i < 0 ? part : part.slice(0, i)), i < 0 ? '' : dec(part.slice(i + 1))]);
      }
    }
    __wrote() { if (this.__changed) this.__changed(); }
    get size() { return this.__l.length; }
    append(k, v) { this.__l.push([String(k), String(v)]); this.__wrote(); }
    delete(k, v) { const key = String(k); this.__l = this.__l.filter((p) => p[0] !== key || (v !== undefined && p[1] !== String(v))); this.__wrote(); }
    get(k) { const p = this.__l.find((x) => x[0] === String(k)); return p ? p[1] : null; }
    getAll(k) { return this.__l.filter((p) => p[0] === String(k)).map((p) => p[1]); }
    has(k, v) { return this.__l.some((p) => p[0] === String(k) && (v === undefined || p[1] === String(v))); }
    set(k, v) {
      const key = String(k);
      const i = this.__l.findIndex((p) => p[0] === key);
      if (i < 0) this.__l.push([key, String(v)]);
      else { this.__l[i][1] = String(v); this.__l = this.__l.filter((p, j) => p[0] !== key || j === i); }
      this.__wrote();
    }
    sort() { this.__l.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)); this.__wrote(); }
    forEach(f) { for (const [k, v] of this.__l) f(v, k, this); }
    entries() { return this.__l[Symbol.iterator](); }
    keys() { return this.__l.map((p) => p[0])[Symbol.iterator](); }
    values() { return this.__l.map((p) => p[1])[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
    toString() { const e = (x) => encodeURIComponent(x).replace(/[!'()~]/g, (c) => '%' + c.charCodeAt(0).toString(16).toUpperCase()).replace(/%20/g, '+'); return this.__l.map(([k, v]) => e(k) + '=' + e(v)).join('&'); }
  }
  // An address whose parts can be written, with its query kept in step with `searchParams`.
  const URL_PARTS = ['origin', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'username', 'password'];
  class URL {
    #p;
    #q;
    constructor(url, base) {
      this.#p = N('urlparse', String(url), base === undefined ? undefined : String(base));
      this.#q = new URLSearchParams(this.#p[7]);
      this.#q.__changed = () => { this.#p = N('urlset', this.#p[0], 'search', this.#q.toString()); };
    }
    #write(part, v) {
      this.#p = N('urlset', this.#p[0], part, String(v));
      if (part === 'href' || part === 'search') this.#q.__read(this.#p[7]);
    }
    get href() { return this.#p[0]; }
    set href(v) { this.#write('href', v); }
    get searchParams() { return this.#q; }
    toString() { return this.#p[0]; }
    toJSON() { return this.#p[0]; }
    static parse(url, base) { try { return new URL(url, base); } catch (_e) { return null; } }
    static canParse(url, base) { return URL.parse(url, base) !== null; }
    static {
      URL_PARTS.forEach((name, i) => Object.defineProperty(this.prototype, name, {
        configurable: true,
        enumerable: true,
        get() { return this.#p[i + 1]; },
        set: name === 'origin' ? undefined : function (v) { this.#write(name, v); },
      }));
    }
  }
  g.Headers = Headers; g.Response = Response; g.URLSearchParams = URLSearchParams; g.URL = URL;
  // A widget that previews a chosen file gets an address that loads nothing, and goes on to send it.
  URL.createObjectURL = (b) => { if (!held.has(b)) throw new TypeError('object addresses are not available'); return 'blob:ekyuma/held'; };
  URL.revokeObjectURL = () => {};
  g.Request = class Request {
    constructor(input, init) {
      init = init || {};
      const from = typeof input === 'object' && input !== null && 'url' in input ? input : null;
      this.url = from ? from.url : new URL(String(input), N('base')).href;
      this.method = String(init.method || (from && from.method) || 'GET').toUpperCase();
      this.headers = new Headers(init.headers || (from && from.headers));
      this.body = init.body === undefined ? from && from.body : init.body;
      for (const [name, usual] of [['mode', 'cors'], ['destination', ''], ['credentials', 'same-origin'], ['cache', 'default'], ['redirect', 'follow'], ['referrer', 'about:client'], ['integrity', '']]) {
        this[name] = init[name] !== undefined ? init[name] : from && from[name] !== undefined ? from[name] : usual;
      }
      this.signal = init.signal || (from && from.signal) || { aborted: false, addEventListener() {}, removeEventListener() {} };
    }
    // A worker reads the body of a request it is asked about.
    text() { return Promise.resolve(this.body === undefined || this.body === null ? '' : String(this.body)); }
    json() { return this.text().then((t) => JSON.parse(t)); }
    arrayBuffer() { return this.text().then((t) => new g.TextEncoder().encode(t).buffer); }
    clone() { return new Request(this); }
  };
  const abortReason = (name, message) => new g.DOMException(message, name);
  g.AbortSignal = class AbortSignal extends EventTarget {
    constructor() { super(); this.aborted = false; this.reason = undefined; this.onabort = null; }
    throwIfAborted() { if (this.aborted) throw this.reason; }
    static abort(reason) { const c = new g.AbortController(); c.abort(reason); return c.signal; }
    static timeout(ms) { const c = new g.AbortController(); g.setTimeout(() => c.abort(abortReason('TimeoutError', 'The operation timed out.')), ms); return c.signal; }
    static any(signals) {
      const c = new g.AbortController();
      for (const s of signals) {
        if (s.aborted) { c.abort(s.reason); break; }
        s.addEventListener('abort', () => c.abort(s.reason), { once: true });
      }
      return c.signal;
    }
  };
  g.AbortController = class AbortController {
    constructor() { this.signal = new g.AbortSignal(); }
    abort(reason) {
      const s = this.signal;
      if (s.aborted) return;
      s.aborted = true;
      s.reason = reason === undefined ? abortReason('AbortError', 'The operation was aborted.') : reason;
      const e = new Event('abort');
      if (typeof s.onabort === 'function') { try { s.onabort.call(s, e); } catch (x) { say(x); } }
      s.dispatchEvent(e);
    }
  };
  const inflight = new Map();
  // Stop waiting for a request's answer. Whether there was one still to come.
  const giveUp = (id) => {
    if (!inflight.delete(id)) return false;
    N('abort', id);
    return true;
  };
  function sendRequest(method, url, headers, body, mode, credentials, redirect, done, cache) {
    if (held.has(body)) throw new TypeError('a file the host holds can only be sent in a FormData');
    // A `FormData` goes to the host in parts, apart from the text bodies.
    let form = null;
    if (body instanceof FormData) { form = body.__parts(); body = null; }
    const flat = [];
    for (const [k, v] of headers) flat.push(String(k), String(v));
    const id = N('fetch', method, String(url), flat, body === null || body === undefined ? null : String(body), String(mode), String(credentials), String(redirect), String(cache || 'default'), form);
    inflight.set(id, done);
    return id;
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
      else if (body !== undefined && body !== null && typeof body !== 'string' && !(body instanceof FormData)) { throw new TypeError('only text request bodies are supported'); }
      if (typeof body === 'string' && !headers.has('content-type')) headers.set('content-type', 'text/plain;charset=UTF-8');
      const signal = init.signal || (req && req.signal);
      if (signal && signal.aborted) throw signal.reason;
      const redirect = String(init.redirect || (req && req.redirect) || 'follow');
      let mode = String(init.mode || (req && req.mode) || 'cors');
      // As in a browser: changing anything about a page load makes it an ordinary request.
      if (mode === 'navigate' && Object.keys(init).length) mode = 'same-origin';
      const credentials = String(init.credentials || (req && req.credentials) || 'same-origin');
      let over = null;
      const id = sendRequest(method, url, headers, body === undefined ? null : body, mode, credentials, redirect, (ok, status, text, finalUrl, hs, redirected, kind) => {
        if (over) signal.removeEventListener('abort', over);
        if (!ok) { reject(new TypeError(text || 'network error')); return; }
        const r = new Response(text, { status, headers: hs, url: finalUrl });
        // A worker's one still says where it leads, so that passing it on sends the page there.
        r.type = kind;
        r.redirected = redirected;
        resolve(r);
      }, init.cache || (req && req.cache));
      // A request given up before its answer arrives fails now, and the answer is thrown away.
      if (signal && signal.addEventListener) {
        over = () => { if (giveUp(id)) reject(signal.reason); };
        signal.addEventListener('abort', over, { once: true });
      }
    } catch (e) { reject(e); }
  });
  g.XMLHttpRequest = class XMLHttpRequest extends EventTarget {
    constructor() { super(); this.readyState = 0; this.status = 0; this.statusText = ''; this.responseText = ''; this.response = ''; this.responseURL = ''; this.responseType = ''; this.__h = new Headers(); this.__rh = new Headers(); this.upload = new EventTarget(); this.timeout = 0; this.withCredentials = false; }
    open(method, url, async) { if (async === false) throw new Error('synchronous requests are not supported'); this.__giveUp(); this.__m = String(method).toUpperCase(); this.__u = String(url); this.readyState = 1; this.__ready(); }
    setRequestHeader(k, v) { this.__h.append(k, v); }
    getResponseHeader(k) { return this.__rh.get(k); }
    getAllResponseHeaders() { let s = ''; this.__rh.forEach((v, k) => { s += k + ': ' + v + '\r\n'; }); return s; }
    overrideMimeType() {}
    abort() {
      this.__aborted = true;
      if (this.__giveUp()) this.__over('abort');
      if (this.readyState === 4) this.readyState = 0;
    }
    // Stop waiting for the answer. Whether there was one still to come.
    __giveUp() {
      if (this.__timer !== undefined) g.clearTimeout(this.__timer);
      this.__timer = undefined;
      const id = this.__id;
      this.__id = undefined;
      return id !== undefined && giveUp(id);
    }
    __over(how) { this.readyState = 4; this.status = 0; this.__ready(); this.__fire(how); this.__fire('loadend'); }
    __ready() { const f = this.onreadystatechange; if (typeof f === 'function') { try { f.call(this); } catch (e) { say(e); } } this.dispatchEvent(new Event('readystatechange')); }
    __fire(t) { const f = this['on' + t]; const ev = new Event(t); if (typeof f === 'function') { try { f.call(this, ev); } catch (e) { say(e); } } this.dispatchEvent(ev); }
    send(body) {
      const credentials = this.withCredentials ? 'include' : 'same-origin';
      this.__giveUp();
      this.__aborted = false;
      this.__id = sendRequest(this.__m, this.__u, this.__h, body === undefined ? null : body, 'cors', credentials, 'follow', (ok, status, text, finalUrl, hs) => {
        this.__giveUp();
        if (this.__aborted) return;
        if (!ok) { this.__over('error'); return; }
        this.status = status; this.statusText = ''; this.responseURL = finalUrl; this.__rh = hs;
        this.responseText = text; this.response = this.responseType === 'json' ? (() => { try { return JSON.parse(text); } catch (_e) { return null; } })() : text;
        this.readyState = 4; this.__ready(); this.__fire('load'); this.__fire('loadend');
      });
      if (this.timeout > 0) this.__timer = g.setTimeout(() => { this.__timer = undefined; if (this.__giveUp()) this.__over('timeout'); }, this.timeout);
    }
  };
  g.XMLHttpRequest.UNSENT = 0; g.XMLHttpRequest.OPENED = 1; g.XMLHttpRequest.DONE = 4;
  // Sockets are the host's: the page's calls queue, the host does them through the policy door and
  // hands back events (`api.wsEvent`). Nothing arrives except while the engine is being used.
  const sockets = new Map();
  g.WebSocket = class WebSocket extends EventTarget {
    constructor(url, protocols) {
      super();
      const list = protocols === undefined ? [] : Array.isArray(protocols) ? protocols.map(String) : [String(protocols)];
      if (new Set(list).size !== list.length) throw new g.DOMException('The subprotocol list has a repeat', 'SyntaxError');
      this.__id = N('wsopen', String(url), list.join(','));
      this.url = N('urlparse', String(url), N('base'))[0].replace(/^http/, 'ws');
      this.readyState = 0; this.bufferedAmount = 0; this.protocol = ''; this.extensions = ''; this.binaryType = 'blob';
      this.onopen = this.onmessage = this.onerror = this.onclose = null;
      sockets.set(this.__id, this);
    }
    send(data) {
      if (this.readyState === 0) throw new g.DOMException('Still in CONNECTING state', 'InvalidStateError');
      if (this.readyState !== 1) return;
      if (typeof data !== 'string') {
        if (data && typeof data === 'object' && !(data instanceof g.Blob) && 'byteLength' in data) throw new TypeError('binary WebSocket messages are not supported by this engine');
        if (held.has(data)) throw unreadable();
        data = data instanceof g.Blob ? data.__t : String(data);
      }
      N('wssend', this.__id, data);
    }
    close(code, reason) {
      if (code !== undefined && code !== 1000 && !(code >= 3000 && code <= 4999)) throw new g.DOMException('The close code must be 1000 or between 3000 and 4999', 'InvalidAccessError');
      if (this.readyState === 2 || this.readyState === 3) return;
      const was = this.readyState;
      this.readyState = 2;
      N('wsclose', this.__id, code === undefined ? 1005 : code, reason === undefined ? '' : String(reason));
      if (was === 0) g.setTimeout(() => this.__finish(1006, '', false), 0);
    }
    __fire(e) { const f = this['on' + e.type]; if (typeof f === 'function') { try { f.call(this, e); } catch (x) { say(x); } } this.dispatchEvent(e); }
    __finish(code, reason, clean) {
      if (this.readyState === 3) return;
      this.readyState = 3;
      sockets.delete(this.__id);
      const e = new Event('close'); e.code = code; e.reason = reason; e.wasClean = clean;
      this.__fire(e);
    }
  };
  for (const [k, v] of [['CONNECTING', 0], ['OPEN', 1], ['CLOSING', 2], ['CLOSED', 3]]) { g.WebSocket[k] = v; g.WebSocket.prototype[k] = v; }
  g.Worker = class { constructor() { throw new TypeError('Worker is not available'); } };
  // ---- small platform pieces apps expect to find
  g.TextEncoder = class TextEncoder {
    get encoding() { return 'utf-8'; }
    encode(str = '') {
      const s = String(str); const out = [];
      for (let i = 0; i < s.length; i++) {
        let c = s.codePointAt(i);
        if (c > 0xffff) i++;
        if (c >= 0xd800 && c <= 0xdfff) c = 0xfffd;
        if (c < 0x80) out.push(c);
        else if (c < 0x800) out.push(0xc0 | (c >> 6), 0x80 | (c & 63));
        else if (c < 0x10000) out.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
        else out.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 63), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
      }
      return Uint8Array.from(out);
    }
    encodeInto(str, dest) { const b = this.encode(str); const n = Math.min(b.length, dest.length); dest.set(b.subarray(0, n)); return { read: str.length, written: n }; }
  };
  g.TextDecoder = class TextDecoder {
    constructor(label) { this.encoding = String(label || 'utf-8').toLowerCase(); }
    decode(buf, options) {
      let b = buf === undefined ? new Uint8Array(0) : buf instanceof Uint8Array ? buf : new Uint8Array(buf.buffer || buf, buf.byteOffset || 0, buf.byteLength);
      // With `stream`, a character cut in two waits for the rest of itself.
      if (this.__rest) { const whole = new Uint8Array(this.__rest.length + b.length); whole.set(this.__rest); whole.set(b, this.__rest.length); b = whole; this.__rest = null; }
      let end = b.length;
      if (options && options.stream) {
        let at = end - 1;
        while (at >= 0 && at > end - 4 && (b[at] & 0xc0) === 0x80) at -= 1;
        const lead = at >= 0 ? b[at] : 0;
        const need = lead >= 0xf0 ? 4 : lead >= 0xe0 ? 3 : lead >= 0xc0 ? 2 : 1;
        if (end - at < need) { this.__rest = b.slice(at); end = at; }
      }
      const out = [];
      for (let i = 0; i < end;) {
        const c = b[i++];
        let cp;
        if (c < 0x80) cp = c;
        else if (c >= 0xc0 && c < 0xe0 && i < end) cp = ((c & 31) << 6) | (b[i++] & 63);
        else if (c >= 0xe0 && c < 0xf0 && i + 1 < end) { cp = ((c & 15) << 12) | ((b[i] & 63) << 6) | (b[i + 1] & 63); i += 2; }
        else if (c >= 0xf0 && i + 2 < end) { cp = ((c & 7) << 18) | ((b[i] & 63) << 12) | ((b[i + 1] & 63) << 6) | (b[i + 2] & 63); i += 3; }
        else cp = 0xfffd;
        out.push(String.fromCodePoint(cp));
      }
      return out.join('');
    }
  };
  const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  g.btoa = (s) => {
    s = String(s); const out = [];
    for (let i = 0; i < s.length; i += 3) {
      const a = s.charCodeAt(i), b = s.charCodeAt(i + 1), c = s.charCodeAt(i + 2);
      if (a > 255 || b > 255 || c > 255) throw new Error('InvalidCharacterError');
      out.push(B64[a >> 2] + B64[((a & 3) << 4) | ((b || 0) >> 4)] + (i + 1 < s.length ? B64[((b & 15) << 2) | ((c || 0) >> 6)] : '=') + (i + 2 < s.length ? B64[c & 63] : '='));
    }
    return out.join('');
  };
  g.atob = (s) => {
    s = String(s).replace(/[\s=]+/g, ''); const out = [];
    for (let i = 0; i < s.length; i += 4) {
      const n = [0, 1, 2, 3].map((k) => (i + k < s.length ? B64.indexOf(s[i + k]) : -1));
      if (n[0] < 0 || n[1] < 0) throw new Error('InvalidCharacterError');
      out.push(String.fromCharCode((n[0] << 2) | (n[1] >> 4)));
      if (n[2] >= 0) out.push(String.fromCharCode(((n[1] & 15) << 4) | (n[2] >> 2)));
      if (n[3] >= 0) out.push(String.fromCharCode(((n[2] & 3) << 6) | n[3]));
    }
    return out.join('');
  };
  g.crypto = {
    getRandomValues(a) { for (let i = 0; i < a.length; i++) a[i] = Math.floor(Math.random() * 256 ** (a.BYTES_PER_ELEMENT || 1)); return a; },
    randomUUID() { const h = () => Math.floor(Math.random() * 65536).toString(16).padStart(4, '0'); return h() + h() + '-' + h() + '-4' + h().slice(1) + '-a' + h().slice(1) + '-' + h() + h() + h(); },
  };
  g.BroadcastChannel = class BroadcastChannel { constructor(n) { this.name = n; } postMessage() {} close() {} addEventListener() {} removeEventListener() {} };
  g.Event.prototype.initEvent = function (t, b, c) { this.type = t; this.bubbles = !!b; this.cancelable = !!c; };
  g.CSS = { supports: () => false, escape: (s) => String(s) };
  g.postMessage = function (data) { g.setTimeout(() => { const ev = new Event('message'); ev.data = data; ev.origin = g.location.origin; g.dispatchEvent(ev); }, 0); };
  // A small English-only Intl: enough for apps that format dates and numbers, never a source of
  // locale-dependent behaviour (a run is the same on every machine).
  if (typeof g.Intl === 'undefined') {
    const pad = (n, w = 2) => String(n).padStart(w, '0');
    const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
    class DateTimeFormat {
      constructor(_l, o) { this.o = o || {}; }
      format(d) {
        const x = d === undefined ? new Date() : new Date(d); const o = this.o;
        if (o.month === 'long' || o.month === 'short') { const m = MONTHS[x.getUTCMonth()]; return (o.month === 'short' ? m.slice(0, 3) : m) + (o.day ? ' ' + x.getUTCDate() : '') + (o.year ? ', ' + x.getUTCFullYear() : ''); }
        if (o.hour || o.timeStyle) return pad(x.getUTCHours()) + ':' + pad(x.getUTCMinutes());
        return x.getUTCFullYear() + '-' + pad(x.getUTCMonth() + 1) + '-' + pad(x.getUTCDate());
      }
      formatToParts(d) { return [{ type: 'literal', value: this.format(d) }]; }
      resolvedOptions() { return { locale: 'en', calendar: 'gregory', numberingSystem: 'latn', timeZone: 'UTC' }; }
      static supportedLocalesOf() { return ['en']; }
    }
    // English numbers, as `en-US` writes them. Other locales are not told apart.
    const SYMBOLS = { __proto__: null, USD: '$', EUR: '€', GBP: '£', JPY: '¥', INR: '₹', KRW: '₩', VND: '₫', ILS: '₪', CNY: 'CN¥', CAD: 'CA$', AUD: 'A$', NZD: 'NZ$', HKD: 'HK$', MXN: 'MX$', BRL: 'R$', TWD: 'NT$', XAF: 'FCFA', XCD: 'EC$' };
    const PLACES = { __proto__: null, BIF: 0, CLP: 0, DJF: 0, GNF: 0, ISK: 0, JPY: 0, KMF: 0, KRW: 0, PYG: 0, RWF: 0, UGX: 0, VND: 0, VUV: 0, XAF: 0, XOF: 0, XPF: 0, BHD: 3, IQD: 3, JOD: 3, KWD: 3, LYD: 3, OMR: 3, TND: 3 };
    const halfUp = (n, places) => {
      const written = String(n);
      return written.includes('e') ? n : Number(Math.round(Number(written + 'e' + places)) + 'e-' + places);
    };
    const UNITS = { __proto__: null, byte: ' byte', kilobyte: ' kB', megabyte: ' MB', gigabyte: ' GB', terabyte: ' TB', percent: '%', kilometer: ' km', meter: ' m', mile: ' mi', kilogram: ' kg', gram: ' g', second: ' sec', minute: ' min', hour: ' hr', celsius: '°C', fahrenheit: '°F', 'kilometer-per-hour': ' km/h' };
    const thousands = (digits) => digits.replace(/\B(?=(\d{3})+(?!\d))/g, ',');
    class NumberFormat {
      constructor(_l, o) { this.o = o || {}; }
      format(value) {
        const o = this.o;
        let n = Number(value);
        if (Number.isNaN(n)) return 'NaN';
        const money = o.style === 'currency';
        const code = money ? String(o.currency || '').toUpperCase() : '';
        const percent = o.style === 'percent';
        if (percent) n *= 100;
        const neg = n < 0 || Object.is(n, -0);
        n = Math.abs(n);
        let scale = '';
        let places = money ? (PLACES[code] === undefined ? 2 : PLACES[code]) : percent ? 0 : 3;
        let least = money ? places : 0;
        if (o.notation === 'compact' && Number.isFinite(n)) {
          let at = 0;
          while (at < 4 && Math.round(n) >= 1000) { n /= 1000; at += 1; }
          scale = ['', 'K', 'M', 'B', 'T'][at];
          places = n < 10 ? 1 : 0;
          least = 0;
        }
        if (o.maximumFractionDigits !== undefined) { places = Number(o.maximumFractionDigits); least = Math.min(least, places); }
        if (o.minimumFractionDigits !== undefined) { least = Number(o.minimumFractionDigits); places = Math.max(places, least); }
        let body;
        if (!Number.isFinite(n)) body = '∞';
        else {
          let [i, f = ''] = halfUp(n, Math.min(places, 20)).toFixed(Math.min(places, 20)).split('.');
          while (f.length > least && f.endsWith('0')) f = f.slice(0, -1);
          while (i.length < (o.minimumIntegerDigits || 1)) i = '0' + i;
          body = (o.useGrouping === false ? i : thousands(i)) + (f ? '.' + f : '') + scale;
        }
        const zero = !/[1-9∞]/.test(body);
        const sign = neg && !zero && o.signDisplay !== 'never' ? '-' : (o.signDisplay === 'always' || (o.signDisplay === 'exceptZero' && !zero)) ? '+' : '';
        if (money) {
          const symbol = o.currencyDisplay === 'code' ? undefined : SYMBOLS[code];
          return sign + (symbol === undefined ? code + '\u00a0' : symbol) + body;
        }
        const unit = o.style === 'unit' ? String(o.unit) : '';
        return sign + body + (percent ? '%' : unit ? (UNITS[unit] === undefined ? ' ' + unit : UNITS[unit]) : '');
      }
      formatToParts(n) { return [{ type: 'literal', value: this.format(n) }]; }
      resolvedOptions() { return { locale: 'en', numberingSystem: 'latn' }; }
      static supportedLocalesOf() { return ['en']; }
    }
    class Collator { constructor(_l, o) { this.o = o || {}; } compare(a, b) { a = String(a); b = String(b); if (this.o.sensitivity === 'base' || this.o.sensitivity === 'accent') { a = a.toLowerCase(); b = b.toLowerCase(); } return a < b ? -1 : a > b ? 1 : 0; } resolvedOptions() { return { locale: 'en' }; } static supportedLocalesOf() { return ['en']; } }
    class PluralRules { select(n) { return n === 1 ? 'one' : 'other'; } resolvedOptions() { return { locale: 'en' }; } static supportedLocalesOf() { return ['en']; } }
    class RelativeTimeFormat {
      constructor(_l, o) { this.o = o || {}; }
      format(v, u) {
        v = Number(v);
        const one = String(u).replace(/s$/, '');
        if (this.o.numeric === 'auto' && Math.abs(v) <= 1 && Number.isInteger(v)) {
          if (v === 0) return one === 'second' ? 'now' : one === 'day' ? 'today' : 'this ' + one;
          if (one === 'day') return v < 0 ? 'yesterday' : 'tomorrow';
          if (/^(week|month|quarter|year)$/.test(one)) return (v < 0 ? 'last ' : 'next ') + one;
        }
        const a = Math.abs(v);
        const unit = one + (a === 1 ? '' : 's');
        const said = new NumberFormat().format(a);
        return v < 0 || Object.is(v, -0) ? said + ' ' + unit + ' ago' : 'in ' + said + ' ' + unit;
      }
      static supportedLocalesOf() { return ['en']; }
    }
    class ListFormat { constructor(_l, o) { this.o = o || {}; } format(l) { l = [...l]; const w = this.o.type === 'disjunction' ? 'or' : 'and'; return l.length < 3 ? l.join(' ' + w + ' ') : l.slice(0, -1).join(', ') + ', ' + w + ' ' + l[l.length - 1]; } static supportedLocalesOf() { return ['en']; } }
    class Segmenter { segment(s) { const out = Array.from(String(s)).map((c, i) => ({ segment: c, index: i, input: s })); return out; } static supportedLocalesOf() { return ['en']; } }
    // Boa has no locale data: Date's locale methods would print the long `toString` form. These give
    // the English forms a page expects, in UTC (the run has no time zone of its own).
    const clock12 = (x, o) => {
      const h = x.getUTCHours();
      const twentyFour = o.hour12 === false || o.hourCycle === 'h23' || o.hourCycle === 'h24';
      const hh = twentyFour ? pad(h) : (o.hour === '2-digit' ? pad(h % 12 || 12) : String(h % 12 || 12));
      return hh + ':' + pad(x.getUTCMinutes()) + (twentyFour ? '' : (h < 12 ? ' AM' : ' PM'));
    };
    const dayText = (x, o) => {
      if (o.month === 'long' || o.month === 'short') {
        const m = MONTHS[x.getUTCMonth()];
        return (o.weekday ? ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'][x.getUTCDay()] + ', ' : '') + (o.month === 'short' ? m.slice(0, 3) : m) + (o.day ? ' ' + x.getUTCDate() : '') + (o.year ? ', ' + x.getUTCFullYear() : '');
      }
      return (x.getUTCMonth() + 1) + '/' + x.getUTCDate() + '/' + x.getUTCFullYear();
    };
    // Browsers also read `2026-12-09 02:10:52` (a space, no zone: SQLite's form) and any number of fraction digits. Boa does not.
    const NativeDate = g.Date;
    const fixDate = (v) => {
      if (typeof v !== 'string') return v;
      const m = /^(\d{4}-\d\d-\d\d)[T ](\d\d:\d\d(?::\d\d)?)(?:\.(\d+))?(Z|[+-]\d\d:?\d\d)?$/.exec(v.trim());
      if (!m) return v;
      // Three fractional digits is all Boa reads; a space or a missing zone means UTC here.
      return m[1] + 'T' + m[2] + (m[3] ? '.' + (m[3] + '00').slice(0, 3) : '') + (m[4] || 'Z');
    };
    const PatchedDate = new Proxy(NativeDate, {
      construct(t, a, nt) { return Reflect.construct(t, a.length === 1 ? [fixDate(a[0])] : a, nt === PatchedDate ? t : nt); },
      get(t, k, r) { return k === 'parse' ? (v) => t.parse(fixDate(String(v))) : Reflect.get(t, k, t); },
    });
    g.Date = PatchedDate;
    const dp = Date.prototype;
    Object.defineProperty(dp, 'toLocaleTimeString', { configurable: true, writable: true, value(_l, o) { return Number.isNaN(this.getTime()) ? 'Invalid Date' : clock12(this, o || {}); } });
    Object.defineProperty(dp, 'toLocaleDateString', { configurable: true, writable: true, value(_l, o) { return Number.isNaN(this.getTime()) ? 'Invalid Date' : dayText(this, o || {}); } });
    Object.defineProperty(dp, 'toLocaleString', { configurable: true, writable: true, value(_l, o) { return Number.isNaN(this.getTime()) ? 'Invalid Date' : dayText(this, o || {}) + ', ' + clock12(this, o || {}); } });
    Object.defineProperty(Number.prototype, 'toLocaleString', { configurable: true, writable: true, value(l, o) { return new NumberFormat(l, o).format(Number.prototype.valueOf.call(this)); } });
    Object.defineProperty(BigInt.prototype, 'toLocaleString', { configurable: true, writable: true, value() { const text = String(BigInt.prototype.valueOf.call(this)); return text[0] === '-' ? '-' + thousands(text.slice(1)) : thousands(text); } });
    g.Intl = { DateTimeFormat, NumberFormat, Collator, PluralRules, RelativeTimeFormat, ListFormat, Segmenter, getCanonicalLocales: (l) => [].concat(l || []), supportedValuesOf: () => [] };
  }
  // Deterministic Math.random: the seed is a run input.
  Math.random = () => { seed ^= seed << 13; seed >>>= 0; seed ^= seed >>> 17; seed ^= seed << 5; seed >>>= 0; return seed / 4294967296; };

  // Forms whose `submit` listeners are running. As in a browser, such a form is not sent again from
  // inside one; a timer or a promise that runs later is free to.
  const firing = new Set();
  function tell(form, ev) {
    firing.add(form.__id);
    try { form.dispatchEvent(ev); } finally { firing.delete(form.__id); }
    return ev.defaultPrevented;
  }
  function resends(el) {
    const type = (el.getAttribute('type') || '').toLowerCase();
    const sends = el.localName === 'button' ? type !== 'button' && type !== 'reset'
      : el.localName === 'input' && (type === 'submit' || type === 'image');
    if (!sends) return false;
    const own = el.getAttribute('form');
    const form = own ? document.getElementById(own) : el.closest('form');
    return !!form && firing.has(form.__id);
  }

  const api = {
      deliver(id, ok, status, text, finalUrl, flat, redirected, kind) {
        const done = inflight.get(id);
        inflight.delete(id);
        if (!done) return;
        const hs = new Headers();
        for (let i = 0; i + 1 < flat.length; i += 2) hs.append(flat[i], flat[i + 1]);
        done(ok, status, text, finalUrl, hs, redirected === true, kind);
      },
      wsEvent(id, kind, a, b) {
        const w = sockets.get(id);
        if (!w) return;
        if (kind === 'open') { if (w.readyState !== 0) return; w.readyState = 1; w.protocol = a || ''; w.__fire(new Event('open')); }
        else if (kind === 'text' || kind === 'binary') {
          if (w.readyState !== 1) return;
          const e = new Event('message'); e.origin = new URL(w.url).origin.replace(/^http/, 'ws'); e.lastEventId = ''; e.source = null; e.ports = [];
          if (kind === 'text') e.data = a;
          else if (w.binaryType === 'arraybuffer') e.data = new Uint8Array(a).buffer;
          else e.data = new g.Blob([String.fromCharCode(...a)]);
          w.__fire(e);
        }
        else if (kind === 'error') { w.__fire(new Event('error')); }
        else if (kind === 'close') { w.__finish(a, b.slice(1), b[0] === '1'); }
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
          try { t.fn(...t.a); } catch (e) { say(e); }
          N('tick');
        }
        now = target;
        return fired;
      },
      pending() { return timers.length; },
      nextDue() {
        let due = -1;
        for (let i = 0; i < timers.length; i++) if (due < 0 || timers[i].at < due) due = timers[i].at;
        return due < 0 ? -1 : Math.max(0, due - now);
      },
      click(id) {
        const el = wrap(id);
        // As in a browser, a switched-off control hears nothing.
        const field = el.closest && el.closest('button, input, select, textarea');
        if (field && field.hasAttribute('disabled')) return false;
        const ev = new MouseEvent('click', { bubbles: true, cancelable: true, composed: true });
        ev.isTrusted = true;
        el.dispatchEvent(ev);
        // A summary opens and shuts its details.
        const summary = !ev.defaultPrevented && el.closest && el.closest('summary');
        const details = summary && summary.parentElement;
        if (details && details.localName === 'details') {
          if (details.hasAttribute('open')) details.removeAttribute('open'); else details.setAttribute('open', '');
          details.dispatchEvent(new Event('toggle'));
        }
        return ev.defaultPrevented;
      },
      // A form sent by its button or by Enter tells the page first, which may cancel it.
      submitForm(form, submitter) {
        const el = wrap(form);
        const ev = new Event('submit', { bubbles: true, cancelable: true });
        ev.isTrusted = true;
        if (submitter >= 0) ev.submitter = wrap(submitter);
        return tell(el, ev);
      },
      fireInput(id) {
        const el = wrap(id);
        const ev = new InputEvent('input', { bubbles: true, composed: true });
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
      // The session moved through history, or a link changed the fragment: the address and the
      // entry are already the new ones.
      traversed() {
        histLength = N('histlength') || 1;
        histIndex = N('histindex') || 0;
        histState = revive(N('histstate'));
        moved(N('histfrom'));
      },
      resize() {
        const w = N('windowwidth'), h = N('windowheight');
        if (w === winW && h === winH) return;
        winW = w;
        winH = h;
        sizeMedia();
        sizeWindow();
        tellMedia();
        g.dispatchEvent(new Event('resize'));
      },
      setOnline(v) {
        if (g.navigator.onLine === v) return;
        g.navigator.onLine = v;
        g.dispatchEvent(new Event(v ? 'online' : 'offline'));
      },
      // `ek` itself: spreading arguments would go through the page's array iterator.
      dumpStorage(kind) { eachOf(stores[kind], (v, k) => { ek('keep', k, v); }); },
  };
  // A click the page makes itself is not the host asking: it must not start the count again.
  const clickNow = api.click;
  clickFromPage = (id) => applyOf(clickNow, api, [id]);
  // Each call from the host starts the watchers' count again, and forgets a telling that a
  // stopped script took down with it. Not spread: that would go through the page's array iterator.
  for (const key of Object.keys(api)) {
    const call = api[key];
    api[key] = function () {
      rounds = 0; total = 0; delivering = false; building = new WeakSet();
      if (custom) custom.reset();
      return applyOf(call, api, arguments);
    };
  }
  // Which elements are listened to for a press, as their numbers: by `addEventListener`, by an
  // `onclick` property, or by what React rendered them with. React listens at the root for all of
  // its elements, so only its own record says which one is meant. Added last and fixed in place,
  // so a page cannot answer for the engine.
  Object.defineProperty(api, 'clickable', {
    value: () => {
      let found = '';
      let count = 0;
      const add = (id) => { if (count < MAX_PRESSABLE && id >= 0) { count++; found += id + ','; } };
      listeners.eachNumbered((byType, id) => {
        try {
          for (let i = 0; i < PRESSES.length; i++) {
            const list = mapGet(byType, PRESSES[i]);
            if (list && list.length) { add(id); return; }
          }
        } catch (_e) { /* one element's record is not worth the others' */ }
      });
      handlers.eachNumbered((m, id) => {
        for (let i = 0; i < PRESSES.length; i++) if (plain(m, PRESSES[i])) { add(id); return; }
      });
      eachEntry(cache, (w, id) => {
        try {
          const keys = keysOf(w);
          for (let i = 0; i < keys.length; i++) {
            if (!startsWith(keys[i], '__reactProps') && !startsWith(keys[i], '__reactEventHandlers')) continue;
            const props = plain(w, keys[i]);
            for (let j = 0; props && j < REACT_PRESSES.length; j++) if (typeof plain(props, REACT_PRESSES[j]) === 'function') { add(id); return; }
          }
        } catch (_e) { /* as above */ }
      });
      return found;
    },
  });
  Object.defineProperty(g, '__ek', { value: api });
  g.isSecureContext = ek('secure');
  Object.defineProperty(g, '__domBridge', { configurable: true, value: { N, foreign, onLeaving: (f) => { leaving = f; }, wrap, TAG_CLASS, tagClasses, setActivation: (f) => { activation = f; }, say, roots, shadowOf: (el) => shadows.get(el) || null, setCustom: (c) => { custom = c; watching = true; } } });
  // What the files run straight after this one need from the host. Each takes what it needs, and
  // the last removes these before any page script runs.
  Object.defineProperty(g, '__hostBridge', {
    configurable: true,
    value: {
      cached: ek('secure'),
      cache: (...a) => ek('cache', ...a),
      call: (kind, a, b) => ek('hostcall', kind, a === undefined ? '' : String(a), b === undefined ? '' : String(b)),
      sw: (...a) => ek('sw', ...a),
      known: () => ek('workers'),
      controller: () => ek('controller'),
      scope: () => ek('sw', 'scope'),
      script: () => ek('sw', 'script'),
      client: () => ek('sw', 'client'),
      base: () => ek('base'),
      error: (m) => { ek('error', m); },
      node: (id) => wrap(id),
      modal: (el, open) => { ek('modal', el.__id, open); },
      holdsBack: (form, submitter) => holdsBack(form, submitter),
      dialog: (kind, message) => ek('dialog', kind, message),
      accepts: () => ek('accepts'),
    },
  });
  Object.defineProperty(g, '__idbBridge', {
    configurable: true,
    value: {
      read: (i) => { const k = ek('storedkey', 'idb', i); return k === null ? null : [k, ek('storedvalue', 'idb', i)]; },
      keep: (k, v) => { ek('keep', k, v); },
      due: () => { ek('due'); },
      error: (m) => { ek('error', m); },
      database: () => ek('database'),
    },
  });
})(globalThis);
