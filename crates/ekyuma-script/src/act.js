// What a page is told when the agent acts on it, in the order a browser tells it. Run straight after
// the shim and before any page script, so what this file holds is the engine's own.
(function (g) {
  'use strict';
  const api = g.__ek;
  const bridge = g.__hostBridge;
  const applyOf = Reflect.apply;
  const assign = Object.assign;
  const { MouseEvent, PointerEvent, KeyboardEvent, FocusEvent, Event } = g;
  const dispatch = g.EventTarget.prototype.dispatchEvent;

  // Fire one event as the engine, and say whether nothing cancelled it.
  function fire(target, Kind, type, init) {
    const ev = new Kind(type, init);
    assign(ev, init);
    ev.isTrusted = true;
    applyOf(dispatch, target, [ev]);
    return !ev.defaultPrevented;
  }

  // Focus.
  let focused = null;
  function takesFocus(el) {
    const n = el.localName;
    if (n === 'input' || n === 'textarea' || n === 'select' || n === 'button') return !el.hasAttribute('disabled') && !(n === 'input' && el.getAttribute('type') === 'hidden');
    if (n === 'a' && el.hasAttribute('href')) return true;
    return n === 'summary' || el.hasAttribute('tabindex') || el.hasAttribute('contenteditable');
  }
  function move(to) {
    const was = focused;
    if (was === to) return;
    focused = to;
    if (was && was.isConnected) {
      fire(was, FocusEvent, 'blur', { relatedTarget: to });
      fire(was, FocusEvent, 'focusout', { bubbles: true, relatedTarget: to });
    }
    // A blur listener may have moved focus somewhere else by now.
    if (to && focused === to) {
      fire(to, FocusEvent, 'focus', { relatedTarget: was });
      fire(to, FocusEvent, 'focusin', { bubbles: true, relatedTarget: was });
    }
  }
  const element = g.Element.prototype;
  element.focus = function focus() { if (this.isConnected && takesFocus(this)) move(this); };
  element.blur = function blur() { if (focused === this) move(null); };
  Object.defineProperty(g.Document.prototype, 'activeElement', { configurable: true, get() { return focused && focused.isConnected ? focused : this.body; } });
  const nearestFocus = (el) => { for (let n = el; n && n.nodeType === 1; n = n.parentNode) if (takesFocus(n)) return n; return null; };

  // Dialogs in the page.
  const modals = [];
  const dialog = g.HTMLDialogElement.prototype;
  dialog.returnValue = '';
  dialog.show = function show() { this.setAttribute('open', ''); };
  dialog.showModal = function showModal() { this.setAttribute('open', ''); if (modals.indexOf(this) < 0) modals.push(this); };
  dialog.close = function close(value) {
    if (!this.hasAttribute('open')) return;
    if (value !== undefined && value !== null) this.returnValue = String(value);
    this.removeAttribute('open');
    const at = modals.indexOf(this);
    if (at >= 0) modals.splice(at, 1);
    g.queueMicrotask(() => fire(this, Event, 'close', {}));
  };

  // The browser's own pop-ups. Nobody is there to read them, so they are kept for the agent, and
  // answered no unless the agent said yes beforehand.
  const say = (kind, message) => bridge.dialog(kind, message === undefined ? '' : String(message));
  g.alert = function alert(message) { say('alert', message); };
  g.confirm = function confirm(message) { say('confirm', message); return bridge.accepts(); };
  g.prompt = function prompt(message, fallback) {
    say('prompt', message);
    if (!bridge.accepts()) return null;
    return fallback === undefined ? '' : String(fallback);
  };

  // What the agent does. A call from the host starts the watchers' count again, and `pending` is
  // the call that does only that.
  const fresh = () => { api.pending(); };
  const MOUSE = { bubbles: true, cancelable: true, button: 0, detail: 1, clientX: 0, clientY: 0, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
  const POINTER = { ...MOUSE, pointerId: 1, pointerType: 'mouse', isPrimary: true };

  const clickNow = api.click;
  api.click = (id) => {
    fresh();
    const el = bridge.node(id);
    const field = el.closest && el.closest('button, input, select, textarea');
    if (field && field.hasAttribute('disabled')) return false;
    fire(el, PointerEvent, 'pointerover', POINTER);
    fire(el, PointerEvent, 'pointerenter', { ...POINTER, bubbles: false });
    fire(el, MouseEvent, 'mouseover', MOUSE);
    fire(el, MouseEvent, 'mouseenter', { ...MOUSE, bubbles: false });
    // A page that cancels `pointerdown` hears no mouse events and keeps the focus where it was.
    const mouse = fire(el, PointerEvent, 'pointerdown', { ...POINTER, buttons: 1 });
    if (mouse && fire(el, MouseEvent, 'mousedown', { ...MOUSE, buttons: 1 })) move(nearestFocus(el));
    fire(el, PointerEvent, 'pointerup', POINTER);
    if (mouse) fire(el, MouseEvent, 'mouseup', MOUSE);
    // One that took the element away on the way down gets no click.
    if (!el.isConnected) return true;
    const stopped = applyOf(clickNow, api, [id]);
    if (!stopped) press(el);
    return stopped;
  };
  // A click on a label is a click on the box it names, or puts the cursor in its field.
  function press(el) {
    const label = el.closest('label');
    if (!label || el.closest('input, select, textarea, button, a')) return;
    const named = label.getAttribute('for');
    const field = named === null ? label.querySelector('input, select, textarea') : g.document.getElementById(named);
    // Only a real field: anything else could sit inside the label and be pressed again and again.
    if (!field || (field.localName !== 'input' && field.localName !== 'select' && field.localName !== 'textarea')) return;
    const type = String(field.getAttribute('type') || '').toLowerCase();
    if (type === 'checkbox' || type === 'radio') api.click(field.__id);
    else if (takesFocus(field)) move(field);
  }

  // Enter or Space on a button: the page hears a click and no mouse.
  api.keyClick = (id) => {
    fresh();
    const el = bridge.node(id);
    const field = el.closest && el.closest('button, input, select, textarea');
    if (field && field.hasAttribute('disabled')) return false;
    return applyOf(clickNow, api, [id]);
  };

  // Put the cursor in a field, before its new value is written, so what the page does on focus
  // cannot wipe what is typed.
  api.focusField = (id) => {
    fresh();
    const el = bridge.node(id);
    if (takesFocus(el)) move(el);
  };

  const changeNow = api.fireInput;
  api.fireInput = (id) => {
    fresh();
    const el = bridge.node(id);
    if (takesFocus(el)) move(el);
    const type = String(el.getAttribute('type') || '').toLowerCase();
    const typed = el.localName === 'textarea' || (el.localName === 'input' && type !== 'checkbox' && type !== 'radio');
    // As a phone's keyboard reports typing: a key with no name, then what changed.
    const key = { bubbles: true, cancelable: true, key: 'Unidentified', code: '', keyCode: 229, which: 229 };
    if (typed) fire(el, KeyboardEvent, 'keydown', key);
    applyOf(changeNow, api, [id]);
    if (typed) fire(el, KeyboardEvent, 'keyup', key);
  };

  const CODES = { __proto__: null, Enter: 13, Escape: 27, ' ': 32, Tab: 9, Backspace: 8, Delete: 46, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Home: 36, End: 35, PageUp: 33, PageDown: 34 };
  // Press one key on an element. Answers whether the page dealt with it, so the default is skipped.
  api.key = (id, key) => {
    fresh();
    const el = bridge.node(id);
    if (takesFocus(el)) move(el);
    const code = CODES[key] || key.toUpperCase().charCodeAt(0);
    const name = key === ' ' ? 'Space' : key.length === 1 ? 'Key' + key.toUpperCase() : key;
    const init = { bubbles: true, cancelable: true, key, code: name, keyCode: code, which: code, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
    let went = fire(el, KeyboardEvent, 'keydown', init);
    if (went && (key === 'Enter' || key.length === 1)) went = fire(el, KeyboardEvent, 'keypress', init);
    fire(el, KeyboardEvent, 'keyup', init);
    if (went && key === 'Escape') {
      for (let i = modals.length - 1; i >= 0; i--) {
        const open = modals[i];
        if (!open.isConnected || !open.hasAttribute('open')) continue;
        if (fire(open, Event, 'cancel', { cancelable: true })) open.close();
        return true;
      }
    }
    return !went;
  };

  // A form with `method="dialog"` shuts its dialog and goes nowhere, whoever sends it.
  function shut(form, by) {
    const method = String((by && by.getAttribute('formmethod')) || form.getAttribute('method') || '').toLowerCase();
    if (method !== 'dialog') return false;
    const open = form.closest('dialog');
    if (open) open.close(by ? by.getAttribute('value') : undefined);
    return true;
  }
  // `requestSubmit` ends in `submit` too.
  const submitNative = element.submit;
  element.submit = function submit() { if (!shut(this, null)) applyOf(submitNative, this, []); };
  const sendNow = api.submitForm;
  api.submitForm = (form, submitter) => {
    if (applyOf(sendNow, api, [form, submitter])) return true;
    return shut(bridge.node(form), submitter >= 0 ? bridge.node(submitter) : null);
  };
})(globalThis);
