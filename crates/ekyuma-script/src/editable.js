// What the agent's typing does to an editable box (`contenteditable`), in the order Chromium does
// it: everything in the box is selected, the page hears `beforeinput` and may do the edit itself,
// and otherwise the text is put in place and the page hears `input`. Run after the selection is
// built and before any page script. The edits are made with the functions as they were then; a
// page that replaces the DOM's getters can still spoil the writing in its own box, and no more.
(function (g) {
  'use strict';
  const api = g.__ek;
  const bridge = g.__hostBridge;
  const applyOf = Reflect.apply;
  const document = g.document;
  const selection = g.getSelection();
  const { InputEvent, KeyboardEvent, Element, Node } = g;
  const dispatch = g.EventTarget.prototype.dispatchEvent;
  const setSelection = selection.setBaseAndExtent;
  const collapse = selection.collapse;
  const append = Node.prototype.appendChild;
  const insert = Node.prototype.insertBefore;
  const remove = Node.prototype.removeChild;
  const clone = Node.prototype.cloneNode;
  const attr = Element.prototype.getAttribute;
  const unset = Element.prototype.removeAttribute;
  const text = (s) => document.createTextNode(s);
  const element = (n) => document.createElement(n);
  const words = (a) => { const m = Object.create(null); for (const w of a.split(' ')) m[w] = true; return m; };
  // Elements nothing can be written into, and those a new line starts another of.
  const VOID = words('area base br col embed hr img input link meta source track wbr select textarea button');
  const BLOCK = words('p div li h1 h2 h3 h4 h5 h6 blockquote pre');

  // Whether what is in `node` may be typed over: the nearest `contenteditable` above it says so.
  const editable = (node) => {
    for (let n = node; n && n.nodeType === 1; n = n.parentNode) {
      const v = applyOf(attr, n, ['contenteditable']);
      if (v === null) continue;
      const said = v.toLowerCase();
      if (said === '' || said === 'true' || said === 'plaintext-only') return true;
      if (said === 'false') return false;
    }
    return false;
  };
  const box = (el) => !VOID[el.localName] && editable(el);
  // The outermost editable element around `el`, which is where the events are fired.
  const hostOf = (el) => { let h = el; while (h.parentNode && h.parentNode.nodeType === 1 && editable(h.parentNode)) h = h.parentNode; return h; };
  const locked = (n) => n.nodeType === 8 || (n.nodeType === 1 && (VOID[n.localName] || applyOf(attr, n, ['contenteditable']) === 'false'));
  // The first or last place in `el` a caret can stand, as a browser reports a selection of it all.
  const place = (el, last) => {
    let n = el;
    while (n.nodeType === 1) {
      const c = last ? n.lastChild : n.firstChild;
      if (!c || locked(c)) break;
      n = c;
    }
    const end = n.nodeType === 3 ? n.data.length : n.childNodes.length;
    return [n, last ? end : 0];
  };
  const selectAll = (el) => {
    const [a, i] = place(el, false);
    const [b, j] = place(el, true);
    applyOf(setSelection, selection, [a, i, b, j]);
  };

  // Put `lines` in place of all that `el` holds. The block the text began in is kept, as a browser
  // keeps the first paragraph, and every further line gets a block like it.
  const replace = (el, host, lines) => {
    const [start] = place(el, false);
    let block = el;
    for (let n = start; n && n !== el; n = n.parentNode) {
      if (n.nodeType === 1 && BLOCK[n.localName]) { block = n; break; }
    }
    for (let n = block; n !== el; n = n.parentNode) {
      const parent = n.parentNode;
      while (parent.firstChild !== n) applyOf(remove, parent, [parent.firstChild]);
      while (parent.lastChild !== n) applyOf(remove, parent, [parent.lastChild]);
    }
    const kept = start.nodeType === 3 && start.parentNode === block ? start : null;
    for (let c = block.firstChild; c;) {
      const next = c.nextSibling;
      if (c !== kept) applyOf(remove, block, [c]);
      c = next;
    }
    let caret = [block, 0];
    if (lines[0] !== '') {
      let first = kept;
      if (first) first.data = lines[0];
      else { first = text(lines[0]); applyOf(append, block, [first]); }
      caret = [first, lines[0].length];
    } else {
      if (kept) applyOf(remove, block, [kept]);
      if (lines.length > 1 || block !== host) applyOf(append, block, [element('br')]);
    }
    // After the block itself when it is one of the box's paragraphs, and inside the box otherwise.
    const beside = block !== host && BLOCK[block.localName];
    let after = block;
    for (let i = 1; i < lines.length; i++) {
      const line = beside ? applyOf(clone, block, [false]) : element('div');
      if (beside) applyOf(unset, line, ['id']);
      if (lines[i] === '') {
        applyOf(append, line, [element('br')]);
        caret = [line, 0];
      } else {
        const t = text(lines[i]);
        applyOf(append, line, [t]);
        caret = [t, lines[i].length];
      }
      if (beside) applyOf(insert, after.parentNode, [line, after.nextSibling]);
      else applyOf(append, block, [line]);
      after = line;
    }
    applyOf(collapse, selection, caret);
  };

  const input = (host, kind, inputType, data, cancelable, ranges) => {
    const ev = new InputEvent(kind, { bubbles: true, composed: true, cancelable, inputType, data, targetRanges: ranges });
    ev.isTrusted = true;
    applyOf(dispatch, host, [ev]);
    return !ev.defaultPrevented;
  };
  const deleteKey = (host, kind) => {
    const ev = new KeyboardEvent(kind, { bubbles: true, cancelable: true, key: 'Delete', code: 'Delete' });
    ev.keyCode = 46;
    ev.which = 46;
    ev.isTrusted = true;
    applyOf(dispatch, host, [ev]);
    return !ev.defaultPrevented;
  };

  const caretRanges = () => {
    const r = selection.getRangeAt(0);
    return [{ startContainer: r.startContainer, startOffset: r.startOffset, endContainer: r.endContainer, endOffset: r.endOffset, collapsed: r.collapsed }];
  };

  // Chromium names no target range in a box that takes plain text only.
  const targets = (el) => ((applyOf(attr, hostOf(el), ['contenteditable']) || '').toLowerCase() === 'plaintext-only' ? [] : caretRanges());

  // Start a new line at the caret, as Enter does in a box whose page leaves Enter alone: what
  // follows the caret goes to the new line.
  // Whether the page says the box is not to be written in just now, as `fill` judges it.
  const shut = (el) => {
    const says = (n, name) => (applyOf(attr, n, [name]) || '').trim().toLowerCase() === 'true';
    for (let n = el; n && n.nodeType === 1; n = n.parentNode) {
      if (says(n, 'aria-disabled') || (says(n, 'aria-readonly') && editable(n))) return true;
    }
    return false;
  };
  const newLine = (el) => {
    if (shut(el)) return;
    let at = selection.focusNode;
    let offset = selection.focusOffset;
    if (!at || !el.contains(at)) [at, offset] = place(el, true);
    applyOf(collapse, selection, [at, offset]);
    const host = hostOf(el);
    if (!input(host, 'beforeinput', 'insertParagraph', null, true, targets(el)) || !el.isConnected || !el.contains(at)) return;
    let block = el;
    for (let n = at; n && n !== el; n = n.parentNode) {
      if (n.nodeType === 1 && BLOCK[n.localName]) { block = n; break; }
    }
    const beside = block !== host && BLOCK[block.localName];
    const line = beside ? applyOf(clone, block, [false]) : element('div');
    if (beside) applyOf(unset, line, ['id']);
    // The first of the block's own children that goes to the new line.
    let from = null;
    if (at === block) {
      from = block.childNodes[offset] || null;
    } else {
      let top = at;
      while (top.parentNode !== block) top = top.parentNode;
      from = top.nextSibling;
      if (top === at && at.nodeType === 3 && offset < at.data.length) {
        if (offset === 0) from = at;
        else {
          const tail = text(at.data.slice(offset));
          at.data = at.data.slice(0, offset);
          applyOf(insert, block, [tail, from]);
          from = tail;
        }
      }
    }
    while (from) {
      const next = from.nextSibling;
      applyOf(append, line, [from]);
      from = next;
    }
    if (!line.firstChild) applyOf(append, line, [element('br')]);
    if (beside) applyOf(insert, block.parentNode, [line, block.nextSibling]);
    else applyOf(append, block, [line]);
    applyOf(collapse, selection, [line, 0]);
    input(host, 'input', 'insertParagraph', null, false, []);
  };

  const keyNow = api.key;
  api.key = (id, key) => {
    const dealt = keyNow(id, key);
    if (!dealt && key === 'Enter') {
      const el = bridge.node(id);
      if (el.isConnected && box(el)) newLine(el);
    }
    return dealt;
  };

  api.selectEditable = (id) => {
    api.pending();
    const el = bridge.node(id);
    if (el.isConnected && box(el)) selectAll(el);
  };
  // Answers 0 when typed, 1 when the box has gone, and 2 when the cursor is elsewhere.
  api.typeEditable = (id, value, lines) => {
    api.pending();
    const el = bridge.node(id);
    if (!el.isConnected || !box(el)) return 1;
    const active = document.activeElement;
    if (active && active !== document.body && !hostOf(el).contains(active)) return 2;
    // A page that moved the caret out of the box while it was being selected gets it back.
    if (!selection.anchorNode || !el.contains(selection.anchorNode) || !el.contains(selection.focusNode)) selectAll(el);
    const held = !!(el.textContent !== '' || el.firstElementChild);
    const ranges = targets(el);
    const host = hostOf(el);
    if (value === '') {
      if (deleteKey(host, 'keydown') && input(host, 'beforeinput', 'deleteContentForward', null, true, ranges)) {
        if (held) {
          replace(el, host, lines);
          input(host, 'input', 'deleteContentForward', null, false, []);
        }
      }
      deleteKey(host, 'keyup');
      return 0;
    }
    if (!input(host, 'beforeinput', 'insertText', value, true, ranges)) return 0;
    // A listener may have taken the box out of the page, and left the edit to be made.
    if (!el.isConnected || !box(el)) return 1;
    replace(el, host, lines);
    for (let i = 0; i < lines.length; i++) {
      if (i) input(host, 'input', 'insertText', null, false, []);
      if (lines[i] !== '') input(host, 'input', 'insertText', lines[i], false, []);
    }
    return 0;
  };
})(globalThis);
