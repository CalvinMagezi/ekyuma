// Custom elements: `customElements.define`, upgrading the elements already there and the ones made
// later, and the callbacks that say when one is put in, taken out or changed. Web component
// libraries (Lit and the sites built on it) draw nothing without them.
(function (g) {
  'use strict';
  const { N, wrap, roots, shadowOf, setCustom, say, foreign } = g.__domBridge;
  const byName = new Map();
  const byClass = new Map();
  // What each element has been through ('constructing', 'custom' or 'failed'), and whether it was
  // told it is in. What its own constructor changes must not connect it half made.
  const state = new WeakMap();
  const inside = new WeakSet();
  const waiting = new Map();
  let connected = 0;
  // Callbacks that change the page call more callbacks from inside themselves. Past a few levels
  // they are queued, so that a deep tree of components does not run out of stack.
  const DEEPEST = 8;
  let depth = 0;
  let queue = [];
  const fail = (message, name) => { throw new g.DOMException(message, name); };
  const RESERVED = new Set(['annotation-xml', 'color-profile', 'font-face', 'font-face-src', 'font-face-uri', 'font-face-format', 'font-face-name', 'missing-glyph']);
  const valid = (name) => /^[a-z][^A-Z\s/>]*-[^A-Z\s/>]*$/.test(name) && !RESERVED.has(name);

  const call = (element, callback, args) => {
    if (!callback) return;
    try { callback.apply(element, args); } catch (e) { say(e); }
  };

  const definitionOf = (node) => (node.nodeType === 1 && !node.__ns ? byName.get(node.localName) : undefined);

  // Every element at and under `node`, shadow trees included, as they are now.
  const walk = (node, visit) => {
    const todo = [node];
    while (todo.length) {
      const at = todo.pop();
      if (at.nodeType === 1) visit(at);
      const next = [];
      const shadow = at.nodeType === 1 ? shadowOf(at) : null;
      if (shadow) next.push(shadow);
      for (let c = at.firstChild; c; c = c.nextSibling) next.push(c);
      while (next.length) todo.push(next.pop());
    }
  };

  const connect = (element, definition) => {
    if (inside.has(element) || !element.isConnected) return;
    inside.add(element);
    connected++;
    call(element, definition.connected, []);
  };

  const upgrade = (element) => {
    const definition = definitionOf(element);
    if (!definition) return;
    if (depth >= DEEPEST) { queue.push(element); return; }
    depth++;
    react(element, definition);
    depth--;
    if (depth === 0) while (queue.length) upgrade(queue.shift());
  };

  const react = (element, definition) => {
    if (!state.has(element)) {
      state.set(element, 'constructing');
      Object.setPrototypeOf(element, definition.ctor.prototype);
      definition.pending.push(element);
      const before = definition.pending.length;
      try {
        if (Reflect.construct(definition.ctor, []) !== element) throw new TypeError('A custom element constructor returned something else');
      } catch (e) {
        state.set(element, 'failed');
        say(e);
      }
      if (definition.pending.length === before) definition.pending.pop();
      if (state.get(element) === 'failed') return;
      state.set(element, 'custom');
      for (const name of definition.observed) {
        const value = element.getAttribute(name);
        if (value !== null) call(element, definition.changed, [name, null, value, null]);
      }
    }
    if (state.get(element) === 'custom') connect(element, definition);
  };

  // What `HTMLElement`'s constructor gives the class that called it.
  const construct = (ctor) => {
    const definition = byClass.get(ctor);
    if (!definition) return null;
    const last = definition.pending.length - 1;
    if (last >= 0 && definition.pending[last] !== null) {
      const element = definition.pending[last];
      definition.pending[last] = null;
      return element;
    }
    // `new TheClass()`, not an element that was already there.
    const element = wrap(N('create', definition.name));
    Object.setPrototypeOf(element, ctor.prototype);
    state.set(element, 'custom');
    return element;
  };

  // A tree a script made and has not put in is upgraded too. A template's is inert.
  const live = (node) => {
    let at = node;
    while (at.parentNode || at.__host) at = at.parentNode || at.__host;
    return at.nodeType !== 11 && !foreign(node);
  };

  // A script stopped at a limit leaves its counts behind; the next call from the host clears them.
  const reset = () => {
    depth = 0;
    queue = [];
    for (const definition of byName.values()) definition.pending.length = 0;
  };

  // `parsed` says the elements were just made from markup, which upgrades them where they are.
  // Anything else waits until it is in the page.
  const changes = (records, parsed) => {
    if (!byName.size) return;
    for (const r of records) {
      if (r.type === 'childList') {
        for (const id of r.removed) {
          if (connected > 0) walk(wrap(id), (element) => {
            if (!inside.has(element)) return;
            inside.delete(element);
            connected--;
            const definition = definitionOf(element);
            if (definition) call(element, definition.disconnected, []);
          });
        }
        for (const id of r.added) {
          const node = wrap(id);
          if (node.nodeType === 1 && (parsed ? live(node) : node.isConnected)) walk(node, upgrade);
        }
      } else if (r.type === 'attributes') {
        const element = wrap(r.target);
        const definition = state.get(element) === 'custom' && definitionOf(element);
        if (definition && definition.observed.has(r.name)) call(element, definition.changed, [r.name, r.old, element.getAttribute(r.name), null]);
      }
    }
  };

  // What a form-associated element gives to its form, and says about whether it may be sent.
  const attached = new WeakMap();
  const FLAGS = ['valueMissing', 'typeMismatch', 'patternMismatch', 'tooLong', 'tooShort', 'rangeUnderflow', 'rangeOverflow', 'stepMismatch', 'badInput', 'customError'];
  const internalsOf = (host) => {
    const own = { value: null, message: '', wrong: new Set(), states: new Set() };
    const valid = () => own.wrong.size === 0;
    return [own, {
      get shadowRoot() { return shadowOf(host); },
      get form() { return host.closest('form'); },
      get labels() { const id = host.getAttribute('id'); const out = id ? g.document.querySelectorAll('label[for="' + g.CSS.escape(id) + '"]') : []; const around = host.closest('label'); if (around) out.push(around); return out; },
      get states() { return own.states; },
      get validity() { const all = { valid: valid() }; for (const f of FLAGS) all[f] = own.wrong.has(f); return all; },
      get validationMessage() { return own.message; },
      get willValidate() { return !host.hasAttribute('disabled'); },
      setFormValue(value) { own.value = value; },
      setValidity(flags, message) {
        own.wrong = new Set(FLAGS.filter((f) => flags && flags[f]));
        own.message = own.wrong.size ? String(message || '') : '';
      },
      checkValidity() { if (valid()) return true; host.dispatchEvent(new g.Event('invalid', { cancelable: true })); return false; },
      reportValidity() { return this.checkValidity(); },
    }];
  };
  Object.defineProperty(g.HTMLElement.prototype, 'attachInternals', {
    configurable: true,
    writable: true,
    value() {
      if (!definitionOf(this)) fail('Only a custom element has internals', 'NotSupportedError');
      if (attached.has(this)) fail('Internals are attached already', 'NotSupportedError');
      const [own, internals] = internalsOf(this);
      attached.set(this, own);
      return internals;
    },
  });
  const formValues = (form, data) => {
    for (const element of form.querySelectorAll('*')) {
      const own = attached.get(element);
      const name = element.getAttribute('name');
      if (!own || own.value === null || own.value === undefined || element.hasAttribute('disabled')) continue;
      if (own.value instanceof g.FormData) for (const [k, v] of own.value) data.append(k, v);
      else if (name) data.append(name, own.value);
    }
  };

  // The elements in a form that have told it they may not be sent.
  const invalid = (form) => Array.from(form.querySelectorAll('*')).filter((element) => {
    const own = attached.get(element);
    return own && own.wrong.size > 0 && !element.hasAttribute('disabled');
  });

  class CustomElementRegistry {
    define(name, ctor, options) {
      const n = String(name);
      if (typeof ctor !== 'function' || !ctor.prototype) throw new TypeError('A custom element needs a class');
      if (!valid(n)) fail('Not a custom element name: ' + n, 'SyntaxError');
      if (options && options.extends) fail('Customized built-in elements are not supported', 'NotSupportedError');
      if (byName.has(n) || byClass.has(ctor)) fail('Already defined: ' + n, 'NotSupportedError');
      const proto = ctor.prototype;
      const method = (of) => (typeof proto[of] === 'function' ? proto[of] : null);
      const changed = method('attributeChangedCallback');
      const definition = {
        name: n,
        ctor,
        pending: [],
        connected: method('connectedCallback'),
        disconnected: method('disconnectedCallback'),
        changed,
        observed: new Set(changed ? Array.from(ctor.observedAttributes || [], String) : []),
      };
      byName.set(n, definition);
      byClass.set(ctor, definition);
      setCustom({ construct, changes, upgrade, walk, formValues, invalid, reset });
      // Only the elements of this name, so that many definitions do not walk a large page each.
      const found = Array.from(g.document.querySelectorAll(g.CSS.escape(n)));
      for (const root of roots) if (root.isConnected) found.push(...root.querySelectorAll(g.CSS.escape(n)));
      for (const element of found) if (element.isConnected) upgrade(element);
      const told = waiting.get(n);
      if (told) { waiting.delete(n); told.resolve(ctor); }
    }
    get(name) { const d = byName.get(String(name)); return d ? d.ctor : undefined; }
    getName(ctor) { const d = byClass.get(ctor); return d ? d.name : null; }
    upgrade(root) { walk(root, upgrade); }
    whenDefined(name) {
      const n = String(name);
      if (!valid(n)) return Promise.reject(new g.DOMException('Not a custom element name: ' + n, 'SyntaxError'));
      if (byName.has(n)) return Promise.resolve(byName.get(n).ctor);
      let told = waiting.get(n);
      if (!told) {
        let resolve;
        const promise = new Promise((r) => { resolve = r; });
        waiting.set(n, (told = { promise, resolve }));
      }
      return told.promise;
    }
  }
  Object.defineProperty(g, 'CustomElementRegistry', { value: CustomElementRegistry, writable: true, configurable: true });
  Object.defineProperty(g, 'customElements', { value: new CustomElementRegistry(), enumerable: true, configurable: true });
})(globalThis);
