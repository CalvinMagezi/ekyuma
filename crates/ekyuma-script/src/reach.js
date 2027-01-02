// The smaller things pages lean on: `CSS.supports`, ranges and the selection, `XMLSerializer`, a
// canvas that takes drawing calls, `elementFromPoint`, `compareDocumentPosition`, and errors nothing
// caught reaching `window`.
(function (g) {
  'use strict';
  const { boxOf, isProperty, onUncaught } = g.__reachBridge;
  delete g.__reachBridge;
  const global = (name, value) => Object.defineProperty(g, name, { value, writable: true, configurable: true });
  const define = (on, name, value) => Object.defineProperty(on, name, { value, writable: true, configurable: true });
  const document = g.document;
  const { Node, Element } = g;
  const fail = (name, message) => { throw new g.DOMException(message, name); };

  // ---- CSS.supports: whether the property is one the engine knows. Values are not judged.
  const declares = (property, value) => {
    const name = String(property).trim().toLowerCase();
    // A `-webkit-` name Chrome still takes is a property it knows with the prefix on.
    const known = () => isProperty(name) || (name.startsWith('-webkit-') && isProperty(name.slice(8)));
    return String(value).trim() !== '' && (name.startsWith('--') || (!/^-(moz|ms|o)-/.test(name) && known()));
  };
  // A condition such as `(display: grid) and (not (gap: 1px))` or `selector(a > b)`.
  const condition = (text, deep = 0) => {
    // Deeper than any stylesheet writes, and well short of the engine's own limit on recursion.
    if (deep > 30) return false;
    let at = 0;
    const space = () => { while (/\s/.test(text[at] || '')) at += 1; };
    const word = (w) => { space(); if (text.slice(at, at + w.length).toLowerCase() !== w) return false; at += w.length; return true; };
    const group = () => {
      let depth = 0;
      const start = at;
      for (; at < text.length; at += 1) {
        if (text[at] === '(') depth += 1;
        else if (text[at] === ')' && --depth === 0) { at += 1; return text.slice(start + 1, at - 1); }
      }
      return null;
    };
    const one = (depth) => {
      if (depth > 20 || deep > 30) return null;
      if (word('not')) { const r = one(depth + 1); return r === null ? null : !r; }
      if (word('selector')) {
        space();
        const inner = group();
        if (inner === null) return null;
        try { document.querySelector(inner); return true; } catch (_e) { return false; }
      }
      space();
      if (text[at] !== '(') return null;
      const inner = group();
      if (inner === null) return null;
      if (/^\s*(\(|not\b)/i.test(inner)) return condition(inner, deep + 1 + depth);
      const colon = inner.indexOf(':');
      return colon > 0 && declares(inner.slice(0, colon), inner.slice(colon + 1));
    };
    let result = one(0);
    for (let n = 0; result !== null && n < 50; n += 1) {
      space();
      if (at >= text.length) return result;
      const and = word('and');
      if (!and && !word('or')) return false;
      const next = one(0);
      if (next === null) return false;
      result = and ? result && next : result || next;
    }
    return false;
  };
  g.CSS.supports = function supports(property, value) {
    if (arguments.length > 1) return declares(property, value);
    const text = String(property).trim();
    if (condition(text) === true) return true;
    // Without its brackets, one declaration is read too.
    const colon = text.indexOf(':');
    return !text.startsWith('(') && colon > 0 && declares(text.slice(0, colon), text.slice(colon + 1));
  };

  // ---- the order of two nodes
  const chain = (node) => { const out = []; for (let n = node; n; n = n.parentNode) out.push(n); return out; };
  define(Node.prototype, 'compareDocumentPosition', function compareDocumentPosition(other) {
    if (!(other instanceof Node)) throw new TypeError('compareDocumentPosition needs a node');
    if (other === this) return 0;
    const mine = chain(this);
    const theirs = chain(other);
    // Two trees apart have an order, but it says nothing.
    if (mine[mine.length - 1] !== theirs[theirs.length - 1]) return 1 | 32 | 2;
    let i = mine.length - 1;
    let j = theirs.length - 1;
    while (i >= 0 && j >= 0 && mine[i] === theirs[j]) { i -= 1; j -= 1; }
    if (i < 0) return 16 | 4; // `other` is inside this one.
    if (j < 0) return 8 | 2; // This one is inside `other`.
    for (let n = mine[i].nextSibling; n; n = n.nextSibling) if (n === theirs[j]) return 4;
    return 2;
  });
  // Elements were given one of their own.
  delete Element.prototype.compareDocumentPosition;

  // ---- ranges and the selection
  const lengthOf = (node) => (node.nodeType === 3 || node.nodeType === 8 ? node.data.length : node.childNodes.length);
  const indexOf = (node) => { let i = 0; for (let n = node.previousSibling; n; n = n.previousSibling) i += 1; return i; };
  const rootOf = (node) => { let n = node; while (n.parentNode) n = n.parentNode; return n; };
  // Whether the point (a, i) is before (b, j): -1, 0 or 1. Both are in one tree.
  const order = (a, i, b, j) => {
    if (a === b) return Math.sign(i - j);
    const down = chain(b);
    const at = down.indexOf(a);
    if (at > 0) return i <= indexOf(down[at - 1]) ? -1 : 1;
    if (chain(a).includes(b)) return -order(b, j, a, i);
    return a.compareDocumentPosition(b) & 4 ? -1 : 1;
  };
  // The node after all of `node`, in document order.
  const following = (node) => { let n = node; while (n && !n.nextSibling) n = n.parentNode; return n && n.nextSibling; };
  // The first node at or after the boundary point (node, offset), for a node that holds others.
  const boundary = (node, offset) => node.childNodes[offset] || following(node);
  const textual = (node) => node.nodeType === 3 || node.nodeType === 8;
  const nowhere = () => new g.DOMRect();
  const boxRect = Element.prototype.getBoundingClientRect;
  class Range {
    constructor() { this.startContainer = this.endContainer = document; this.startOffset = this.endOffset = 0; }
    get collapsed() { return this.startContainer === this.endContainer && this.startOffset === this.endOffset; }
    get commonAncestorContainer() { const end = new Set(chain(this.endContainer)); return chain(this.startContainer).find((n) => end.has(n)) || this.startContainer; }
    #check(node, offset) {
      if (!(node instanceof Node)) throw new TypeError('a range is set in a node');
      const n = Number(offset);
      if (!(n >= 0 && n <= lengthOf(node))) fail('IndexSizeError', 'There is no such offset in the node');
      return Math.floor(n);
    }
    // A start after the end, or in another tree, takes the other end with it.
    setStart(node, offset) {
      const n = this.#check(node, offset);
      const lost = rootOf(node) !== rootOf(this.endContainer) || order(node, n, this.endContainer, this.endOffset) > 0;
      this.startContainer = node; this.startOffset = n;
      if (lost) { this.endContainer = node; this.endOffset = n; }
    }
    setEnd(node, offset) {
      const n = this.#check(node, offset);
      const lost = rootOf(node) !== rootOf(this.startContainer) || order(node, n, this.startContainer, this.startOffset) < 0;
      this.endContainer = node; this.endOffset = n;
      if (lost) { this.startContainer = node; this.startOffset = n; }
    }
    #beside(node) { if (!node.parentNode) fail('InvalidNodeTypeError', 'The node has no parent'); return [node.parentNode, indexOf(node)]; }
    setStartBefore(node) { const [p, i] = this.#beside(node); this.setStart(p, i); }
    setStartAfter(node) { const [p, i] = this.#beside(node); this.setStart(p, i + 1); }
    setEndBefore(node) { const [p, i] = this.#beside(node); this.setEnd(p, i); }
    setEndAfter(node) { const [p, i] = this.#beside(node); this.setEnd(p, i + 1); }
    selectNode(node) { const [p, i] = this.#beside(node); this.setStart(p, i); this.setEnd(p, i + 1); }
    selectNodeContents(node) { this.setStart(node, 0); this.setEnd(node, lengthOf(node)); }
    collapse(toStart) {
      if (toStart) { this.endContainer = this.startContainer; this.endOffset = this.startOffset; }
      else { this.startContainer = this.endContainer; this.startOffset = this.endOffset; }
    }
    cloneRange() { const r = new Range(); r.startContainer = this.startContainer; r.startOffset = this.startOffset; r.endContainer = this.endContainer; r.endOffset = this.endOffset; return r; }
    detach() {}
    // A copy of what is between the ends: the elements cut through are copied without what lies
    // outside. Editors read this to find where in their own text the caret stands. Each side is
    // walked once down its chain and along siblings, so a long or deep document costs its size.
    cloneContents() {
      this.#settle();
      const whole = document.createDocumentFragment();
      const a = this.startContainer; const b = this.endContainer;
      const i = this.startOffset; const j = this.endOffset;
      const cut = (node, from, to) => { const c = node.cloneNode(false); c.data = node.data.slice(from, to); return c; };
      if (a === b && textual(a)) { whole.appendChild(cut(a, i, j)); return whole; }
      // From the container up to, not including, what holds both ends.
      const starts = chain(a); const ends = chain(b);
      const held = new Set(ends);
      let s = 0;
      while (!held.has(starts[s])) s += 1;
      const common = starts[s];
      const left = starts.slice(0, s);
      const right = ends.slice(0, ends.indexOf(common));
      // One side: copy the element cut through at each level, with what lies inward of the path.
      // A loop, not a function calling itself: pages nest deeper than the engine recurses.
      const side = (path, offset, forward, into) => {
        const after = [];
        let at = into;
        for (let k = path.length - 1; k >= 0; k--) {
          const node = path[k];
          if (k === 0 && textual(node)) {
            at.appendChild(forward ? cut(node, offset, node.data.length) : cut(node, 0, offset));
            break;
          }
          const copy = node.cloneNode(false);
          at.appendChild(copy);
          at = copy;
          if (k === 0) {
            const kids = node.childNodes;
            for (let x = forward ? offset : 0, end = forward ? kids.length : offset; x < end; x++) copy.appendChild(kids[x].cloneNode(true));
          } else if (forward) {
            after.push([copy, path[k - 1]]);
          } else {
            for (let n = node.firstChild; n && n !== path[k - 1]; n = n.nextSibling) copy.appendChild(n.cloneNode(true));
          }
        }
        // What follows the path goes in once the copy of the path is there to follow.
        for (const [copy, on] of after) for (let n = on.nextSibling; n; n = n.nextSibling) copy.appendChild(n.cloneNode(true));
      };
      const first = left[left.length - 1];
      const last = right[right.length - 1];
      if (first) side(left, i, true, whole);
      let n = first ? first.nextSibling : common.childNodes[i];
      const stop = last || common.childNodes[j] || null;
      for (; n && n !== stop; n = n.nextSibling) whole.appendChild(n.cloneNode(true));
      if (last) side(right, j, false, whole);
      return whole;
    }
    // One walk in document order, from the node the range starts at to the one it stops before.
    toString() {
      this.#settle();
      const start = this.startContainer;
      const end = this.endContainer;
      const first = textual(start) ? start : boundary(start, this.startOffset);
      const stop = textual(end) ? following(end) : boundary(end, this.endOffset);
      const stack = [this.commonAncestorContainer];
      let out = '';
      let inside = false;
      while (stack.length) {
        const node = stack.pop();
        if (node === stop) break;
        if (node === first) inside = true;
        if (inside && node.nodeType === 3) out += node.data.slice(node === start ? this.startOffset : 0, node === end ? this.endOffset : node.data.length);
        const children = node.childNodes;
        for (let i = children.length - 1; i >= 0; i -= 1) stack.push(children[i]);
      }
      return out;
    }
    // The document may have changed under the range: its ends are held inside what is there.
    #settle() {
      this.startOffset = Math.min(this.startOffset, lengthOf(this.startContainer));
      this.endOffset = Math.min(this.endOffset, lengthOf(this.endContainer));
      if (rootOf(this.startContainer) !== rootOf(this.endContainer)) { this.endContainer = this.startContainer; this.endOffset = this.startOffset; }
    }
    getBoundingClientRect() {
      const node = this.startContainer.nodeType === 1 ? this.startContainer : this.startContainer.parentNode;
      // The engine's own measure: an editor lends an element its range's rectangle for a moment,
      // to scroll to the caret, and asking the element then would ask the range again for ever.
      return node && node.nodeType === 1 ? Reflect.apply(boxRect, node, []) : nowhere();
    }
    getClientRects() { return [this.getBoundingClientRect()]; }
    createContextualFragment(html) {
      const t = document.createElement('template');
      t.innerHTML = String(html);
      return t.content;
    }
  }
  global('Range', Range);
  define(document, 'createRange', () => new Range());

  class Selection {
    #range = null;
    #backwards = false;
    get rangeCount() { return this.#range ? 1 : 0; }
    get isCollapsed() { return !this.#range || this.#range.collapsed; }
    get type() { return !this.#range ? 'None' : this.#range.collapsed ? 'Caret' : 'Range'; }
    get anchorNode() { const r = this.#range; return r ? (this.#backwards ? r.endContainer : r.startContainer) : null; }
    get anchorOffset() { const r = this.#range; return r ? (this.#backwards ? r.endOffset : r.startOffset) : 0; }
    get focusNode() { const r = this.#range; return r ? (this.#backwards ? r.startContainer : r.endContainer) : null; }
    get focusOffset() { const r = this.#range; return r ? (this.#backwards ? r.startOffset : r.endOffset) : 0; }
    #told = false;
    #was = [null, 0, null, 0];
    #set(range, backwards) {
      this.#range = range;
      this.#backwards = !!backwards;
      const now = [this.anchorNode, this.anchorOffset, this.focusNode, this.focusOffset];
      // Setting what is already selected is no change, so a handler that does it does not loop.
      if (this.#told || now.every((v, i) => v === this.#was[i])) return;
      this.#told = true;
      g.setTimeout(() => {
        this.#told = false;
        this.#was = [this.anchorNode, this.anchorOffset, this.focusNode, this.focusOffset];
        document.dispatchEvent(new g.Event('selectionchange'));
      }, 0);
    }
    getRangeAt(i) { if (!this.#range || Number(i) !== 0) fail('IndexSizeError', 'There is no such range'); return this.#range; }
    addRange(range) { if (!this.#range && range instanceof Range) this.#set(range); }
    removeRange(range) { if (this.#range === range) this.#set(null); }
    removeAllRanges() { if (this.#range) this.#set(null); }
    empty() { this.removeAllRanges(); }
    collapse(node, offset) {
      if (!node) { this.removeAllRanges(); return; }
      const r = new Range(); r.setStart(node, offset || 0); r.collapse(true); this.#set(r);
    }
    setPosition(node, offset) { this.collapse(node, offset); }
    collapseToStart() { if (!this.#range) fail('InvalidStateError', 'Nothing is selected'); const r = this.#range.cloneRange(); r.collapse(true); this.#set(r); }
    collapseToEnd() { if (!this.#range) fail('InvalidStateError', 'Nothing is selected'); const r = this.#range.cloneRange(); r.collapse(false); this.#set(r); }
    selectAllChildren(node) { const r = new Range(); r.selectNodeContents(node); this.#set(r); }
    setBaseAndExtent(a, i, b, j) {
      const r = new Range(); r.setStart(a, i);
      const probe = new Range(); probe.setStart(b, j);
      const backwards = order(b, j, a, i) < 0;
      if (backwards) { r.setEnd(a, i); r.setStart(b, j); } else r.setEnd(b, j);
      this.#set(r, backwards);
    }
    containsNode(node, partly) {
      const r = this.#range;
      if (!r || !node.parentNode) return false;
      const i = indexOf(node);
      const starts = order(node.parentNode, i, r.startContainer, r.startOffset);
      const ends = order(node.parentNode, i + 1, r.endContainer, r.endOffset);
      return partly ? order(node.parentNode, i + 1, r.startContainer, r.startOffset) > 0 && order(node.parentNode, i, r.endContainer, r.endOffset) < 0 : starts >= 0 && ends <= 0;
    }
    toString() { return this.#range ? this.#range.toString() : ''; }
  }
  global('Selection', Selection);
  const selection = new Selection();
  g.getSelection = () => selection;

  // ---- XMLSerializer
  const VOID = new Set('area base br col embed hr img input link meta source track wbr'.split(' '));
  const escape = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  const quote = (s) => escape(s).replace(/"/g, '&quot;').replace(/\n/g, '&#10;').replace(/\t/g, '&#9;');
  class XMLSerializer {
    serializeToString(root) {
      if (!(root instanceof Node)) throw new TypeError('only a node can be serialized');
      const out = [];
      // Text to write as it stands, or a node with the namespace around it.
      const stack = [[root, null]];
      while (stack.length) {
        const [node, around] = stack.pop();
        if (typeof node === 'string') { out.push(node); continue; }
        if (node.nodeType === 3) { out.push(escape(node.data)); continue; }
        if (node.nodeType === 8) { out.push('<!--' + node.data + '-->'); continue; }
        if (node.nodeType === 10) { out.push('<!DOCTYPE ' + node.name + '>'); continue; }
        const children = node.nodeType === 1 && node.localName === 'template' && node.content ? node.content.childNodes : node.childNodes;
        if (node.nodeType !== 1) {
          for (let i = children.length - 1; i >= 0; i -= 1) stack.push([children[i], around]);
          continue;
        }
        const namespace = node.namespaceURI;
        const name = node.localName;
        out.push('<' + name);
        if (namespace !== around && !node.hasAttribute('xmlns')) out.push(' xmlns="' + quote(String(namespace || '')) + '"');
        for (const attribute of node.getAttributeNames()) out.push(' ' + attribute + '="' + quote(node.getAttribute(attribute)) + '"');
        const html = namespace === 'http://www.w3.org/1999/xhtml';
        if (!children.length && (!html || VOID.has(name))) { out.push(html ? ' />' : '/>'); continue; }
        out.push('>');
        stack.push(['</' + name + '>', namespace]);
        for (let i = children.length - 1; i >= 0; i -= 1) stack.push([children[i], namespace]);
      }
      return out.join('');
    }
  }
  global('XMLSerializer', XMLSerializer);

  // ---- a canvas that takes drawing calls and draws nothing, so that a page with a chart goes on.
  const DRAWING = ('arc arcTo beginPath bezierCurveTo clearRect clip closePath drawImage drawFocusIfNeeded ellipse fill fillRect fillText '
    + 'lineTo moveTo putImageData quadraticCurveTo rect reset resetTransform restore rotate roundRect save scale setLineDash setTransform '
    + 'stroke strokeRect strokeText transform translate').split(' ');
  const image = (w, h) => {
    const width = Math.floor(Math.abs(Number(w))) || 0;
    const height = Math.floor(Math.abs(Number(h))) || 0;
    if (!width || !height) fail('IndexSizeError', 'The area has no size');
    if (width * height > 4194304) fail('RangeError', 'The area is too large for this engine');
    return { width, height, data: new Uint8ClampedArray(width * height * 4), colorSpace: 'srgb' };
  };
  const gradient = () => ({ addColorStop() {} });
  const context = (canvas) => {
    const c = {
      canvas, fillStyle: '#000000', strokeStyle: '#000000', lineWidth: 1, lineCap: 'butt', lineJoin: 'miter', miterLimit: 10, lineDashOffset: 0,
      font: '10px sans-serif', textAlign: 'start', textBaseline: 'alphabetic', direction: 'inherit', globalAlpha: 1, globalCompositeOperation: 'source-over',
      shadowBlur: 0, shadowColor: 'rgba(0, 0, 0, 0)', shadowOffsetX: 0, shadowOffsetY: 0, imageSmoothingEnabled: true, filter: 'none',
      // Half the font size a letter: near enough for a chart to lay out its labels.
      measureText(text) {
        const size = Number((/(\d{1,4}(\.\d{1,4})?)px/.exec(String(this.font).slice(0, 200)) || [0, 10])[1]);
        const width = String(text).length * size / 2;
        return { width, actualBoundingBoxLeft: 0, actualBoundingBoxRight: width, actualBoundingBoxAscent: size * 0.8, actualBoundingBoxDescent: size * 0.2, fontBoundingBoxAscent: size * 0.8, fontBoundingBoxDescent: size * 0.2 };
      },
      createLinearGradient: gradient, createRadialGradient: gradient, createConicGradient: gradient,
      createPattern: () => ({ setTransform() {} }),
      createImageData: (w, h) => (typeof w === 'object' && w ? image(w.width, w.height) : image(w, h)),
      getImageData: (_x, _y, w, h) => image(w, h),
      getTransform: () => ({ a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 }),
      getLineDash: () => [], isPointInPath: () => false, isPointInStroke: () => false, getContextAttributes: () => ({ alpha: true }),
    };
    for (const name of DRAWING) c[name] = () => {};
    return c;
  };
  const contexts = new WeakMap();
  const canvas = g.HTMLCanvasElement.prototype;
  for (const [name, initial] of [['width', 300], ['height', 150]]) {
    Object.defineProperty(canvas, name, {
      configurable: true,
      get() { const n = parseInt(this.getAttribute(name), 10); return n >= 0 ? n : initial; },
      set(v) { this.setAttribute(name, String(Number(v) >>> 0)); },
    });
  }
  define(canvas, 'getContext', function getContext(kind) {
    if (String(kind) !== '2d') return null;
    if (!contexts.has(this)) contexts.set(this, context(this));
    return contexts.get(this);
  });
  define(canvas, 'toDataURL', () => 'data:,');
  define(canvas, 'toBlob', (done) => { g.setTimeout(() => done(null), 0); });

  // ---- what is at a point, by the boxes layout found. Stacking order is not worked out: of the
  // elements there, the last in the document wins.
  const at = (x, y) => {
    const found = [];
    for (const el of document.querySelectorAll('body, body *')) {
      const box = boxOf(el);
      if (box && box.shown && box.visible !== false && box.width > 0 && box.height > 0 && x >= box.x && y >= box.y && x < box.x + box.width && y < box.y + box.height) found.push(el);
    }
    found.reverse();
    if (x >= 0 && y >= 0 && x < g.innerWidth && y < g.innerHeight && document.documentElement) found.push(document.documentElement);
    return found;
  };
  define(document, 'elementsFromPoint', (x, y) => at(Number(x), Number(y)));
  define(document, 'elementFromPoint', (x, y) => at(Number(x), Number(y))[0] || null);

  // ---- an error nothing caught reaches `window`. The page may have thrown anything, or replaced
  // these, so nothing here may throw back into whatever was running.
  const { ErrorEvent, dispatchEvent } = g;
  let telling = false;
  onUncaught((error) => {
    // An error from inside one of these is recorded and no more.
    if (telling) return;
    telling = true;
    try {
      let message = 'Uncaught exception';
      try { message = 'Uncaught ' + String(error); } catch (_e) { /* it would not be written */ }
      if (typeof g.onerror === 'function') { try { g.onerror.call(g, message, g.location.href, 0, 0, error); } catch (_e) { /* told already */ } }
      const event = new ErrorEvent('error', { cancelable: true });
      Object.assign(event, { message, error, filename: g.location.href, lineno: 0, colno: 0 });
      dispatchEvent.call(g, event);
    } catch (_e) { /* the page's own handlers are all this is for */ } finally { telling = false; }
  });
})(globalThis);
