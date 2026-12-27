// Where the tree's members live, and walking it. Libraries read a browser's own getters off the
// prototype that has them there (`Object.getOwnPropertyDescriptor(Element.prototype, …).get`), so
// each has to be on that prototype and not only be inherited by it.
(function (g) {
  'use strict';
  const { Node, CharacterData, Element, HTMLElement, SVGElement, Document, DocumentFragment } = g;
  const move = (from, names, to) => {
    for (const name of names) {
      const desc = Object.getOwnPropertyDescriptor(from, name);
      if (!desc) continue;
      for (const proto of to) if (!Object.getOwnPropertyDescriptor(proto, name)) Object.defineProperty(proto, name, desc);
      if (!to.includes(from)) delete from[name];
    }
  };
  const PARENTS = [Element.prototype, Document.prototype, DocumentFragment.prototype];
  const CHILDREN = [Element.prototype, CharacterData.prototype];
  move(Node.prototype, ['children', 'firstElementChild', 'lastElementChild', 'childElementCount', 'append', 'prepend', 'replaceChildren', 'querySelector', 'querySelectorAll'], PARENTS);
  move(Node.prototype, ['getElementsByTagName', 'getElementsByClassName'], [Element.prototype, Document.prototype]);
  move(Node.prototype, ['getElementById'], [Document.prototype]);
  move(Node.prototype, ['nextElementSibling', 'previousElementSibling', 'before', 'after', 'replaceWith', 'remove'], CHILDREN);
  move(Element.prototype, ['isSameNode', 'isEqualNode', 'compareDocumentPosition', 'normalize'], [Node.prototype]);
  // What an SVG element has of these as well as an HTML one.
  move(Element.prototype, ['style', 'dataset', 'tabIndex', 'focus', 'blur', 'autofocus'], [HTMLElement.prototype, SVGElement.prototype]);
  move(Element.prototype, ['accessKey', 'click', 'contentEditable', 'dir', 'draggable', 'hidden', 'innerText', 'isContentEditable', 'lang', 'offsetHeight', 'offsetLeft', 'offsetParent', 'offsetTop', 'offsetWidth', 'outerText', 'title'], [HTMLElement.prototype]);

  // ---- text
  const method = (proto, name, value) => Object.defineProperty(proto, name, { configurable: true, writable: true, value });
  const chars = CharacterData.prototype;
  const offset = (node, at) => {
    const i = at >>> 0;
    if (i > node.data.length) throw new g.DOMException('The offset is past the end', 'IndexSizeError');
    return i;
  };
  method(chars, 'substringData', function (at, count) { const i = offset(this, at); return this.data.slice(i, i + (count >>> 0)); });
  method(chars, 'replaceData', function (at, count, text) { const i = offset(this, at); this.data = this.data.slice(0, i) + String(text) + this.data.slice(i + (count >>> 0)); });
  method(chars, 'appendData', function (text) { this.data += String(text); });
  method(chars, 'insertData', function (at, text) { this.replaceData(at, 0, text); });
  method(chars, 'deleteData', function (at, count) { this.replaceData(at, count, ''); });
  method(g.Text.prototype, 'splitText', function (at) {
    const i = offset(this, at);
    const rest = document.createTextNode(this.data.slice(i));
    if (this.parentNode) this.parentNode.insertBefore(rest, this.nextSibling);
    this.data = this.data.slice(0, i);
    return rest;
  });

  // ---- walking
  const ACCEPT = 1;
  const REJECT = 2;
  const SKIP = 3;
  // What `whatToShow` and the page's own filter say of one node.
  const ask = (walk, node) => {
    if (!((walk.whatToShow >>> (node.nodeType - 1)) & 1)) return SKIP;
    const f = walk.filter;
    return f === null ? ACCEPT : typeof f === 'function' ? f(node) : f.acceptNode(node);
  };
  const set = (walk, root, whatToShow, filter) => {
    if (!(root instanceof Node)) throw new TypeError('The root is not a node');
    walk.root = root;
    walk.whatToShow = whatToShow === undefined ? 0xffffffff : whatToShow >>> 0;
    walk.filter = filter === undefined ? null : filter;
  };
  class TreeWalker {
    constructor(root, whatToShow, filter) { set(this, root, whatToShow, filter); this.currentNode = root; }
    __to(node) { this.currentNode = node; return node; }
    parentNode() {
      let node = this.currentNode;
      while (node && node !== this.root) {
        node = node.parentNode;
        if (node && ask(this, node) === ACCEPT) return this.__to(node);
      }
      return null;
    }
    __children(first) {
      let node = first ? this.currentNode.firstChild : this.currentNode.lastChild;
      while (node) {
        const answer = ask(this, node);
        if (answer === ACCEPT) return this.__to(node);
        const child = answer === SKIP ? (first ? node.firstChild : node.lastChild) : null;
        if (child) { node = child; continue; }
        while (node) {
          const sibling = first ? node.nextSibling : node.previousSibling;
          if (sibling) { node = sibling; break; }
          const parent = node.parentNode;
          if (!parent || parent === this.root || parent === this.currentNode) return null;
          node = parent;
        }
      }
      return null;
    }
    __siblings(next) {
      let node = this.currentNode;
      if (node === this.root) return null;
      for (;;) {
        let sibling = next ? node.nextSibling : node.previousSibling;
        while (sibling) {
          node = sibling;
          const answer = ask(this, node);
          if (answer === ACCEPT) return this.__to(node);
          sibling = next ? node.firstChild : node.lastChild;
          if (answer === REJECT || !sibling) sibling = next ? node.nextSibling : node.previousSibling;
        }
        node = node.parentNode;
        if (!node || node === this.root || ask(this, node) === ACCEPT) return null;
      }
    }
    firstChild() { return this.__children(true); }
    lastChild() { return this.__children(false); }
    nextSibling() { return this.__siblings(true); }
    previousSibling() { return this.__siblings(false); }
    nextNode() {
      let node = this.currentNode;
      let answer = ACCEPT;
      for (;;) {
        while (answer !== REJECT && node.firstChild) {
          node = node.firstChild;
          answer = ask(this, node);
          if (answer === ACCEPT) return this.__to(node);
        }
        let sibling = null;
        for (let at = node; at && at !== this.root; at = at.parentNode) {
          sibling = at.nextSibling;
          if (sibling) break;
        }
        if (!sibling) return null;
        node = sibling;
        answer = ask(this, node);
        if (answer === ACCEPT) return this.__to(node);
      }
    }
    previousNode() {
      let node = this.currentNode;
      while (node !== this.root) {
        let sibling = node.previousSibling;
        while (sibling) {
          node = sibling;
          let answer = ask(this, node);
          while (answer !== REJECT && node.lastChild) { node = node.lastChild; answer = ask(this, node); }
          if (answer === ACCEPT) return this.__to(node);
          sibling = node.previousSibling;
        }
        if (node === this.root || !node.parentNode) return null;
        node = node.parentNode;
        if (ask(this, node) === ACCEPT) return this.__to(node);
      }
      return null;
    }
  }
  // The iterators on each root, which are moved off a node before it leaves, so that they keep
  // their place. Held weakly: one the page has let go of need not be moved, and none is dropped
  // while it can still be used, since an iterator that loses its place ends a sanitizer early.
  const byRoot = new WeakMap();
  const Weak = WeakRef;
  const deref = Function.prototype.call.bind(WeakRef.prototype.deref);
  const { wrap, onLeaving } = g.__domBridge;
  const lastIn = (node) => { let at = node; while (at.lastChild) at = at.lastChild; return at; };
  const off = (it, gone) => {
    if (it.pointerBeforeReferenceNode) {
      let next = null;
      for (let at = gone; at && at !== it.root && !next; at = at.parentNode) next = at.nextSibling;
      if (next) { it.referenceNode = next; return; }
      it.pointerBeforeReferenceNode = false;
    }
    it.referenceNode = gone.previousSibling ? lastIn(gone.previousSibling) : gone.parentNode;
  };
  // Only iterators rooted above `gone` can be on it.
  const goes = (gone) => {
    // Many iterators may share a root, and most are nowhere near the node that leaves. One at its
    // root cannot be, a node with no children holds only itself, and several often stand together.
    const leaf = !gone.firstChild;
    let last = null;
    let holds = false;
    const isOn = (at) => {
      if (leaf) return at === gone;
      if (at !== last) { last = at; holds = gone.contains(at); }
      return holds;
    };
    for (let root = gone.parentNode; root; root = root.parentNode) {
      const held = byRoot.get(root);
      if (!held) continue;
      let kept = 0;
      for (let i = 0; i < held.length; i++) {
        const it = deref(held[i]);
        if (!it) continue;
        held[kept++] = held[i];
        if (it.referenceNode !== it.root && isOn(it.referenceNode)) off(it, gone);
      }
      held.length = kept;
    }
  };
  const leaving = (op, a) => {
    if (op === 'settext' || op === 'setinner') {
      const node = wrap(a[0]);
      // `innerHTML` on a template replaces what its contents hold.
      const held = op === 'setinner' && node.localName === 'template' ? node.content : node;
      for (const child of [...held.childNodes]) goes(child);
      return;
    }
    const node = wrap(op === 'detach' ? a[0] : a[1]);
    if (!node) return;
    if (node.parentNode) goes(node);
    else if (node.nodeType === 11) for (const child of [...node.childNodes]) goes(child);
  };

  class NodeIterator {
    constructor(root, whatToShow, filter) {
      set(this, root, whatToShow, filter);
      this.referenceNode = root;
      this.pointerBeforeReferenceNode = true;
      let held = byRoot.get(root);
      if (!held) byRoot.set(root, (held = []));
      held.push(new Weak(this));
      onLeaving(leaving);
    }
    __after(node) {
      if (node.firstChild) return node.firstChild;
      for (let at = node; at && at !== this.root; at = at.parentNode) if (at.nextSibling) return at.nextSibling;
      return null;
    }
    __before(node) {
      if (node === this.root) return null;
      let at = node.previousSibling;
      if (!at) return node.parentNode;
      while (at.lastChild) at = at.lastChild;
      return at;
    }
    __step(forward) {
      let node = this.referenceNode;
      let before = this.pointerBeforeReferenceNode;
      for (;;) {
        // The first step towards the side the pointer is on only crosses the node it is at.
        if (before === forward) before = !forward;
        else node = forward ? this.__after(node) : this.__before(node);
        if (!node) return null;
        if (ask(this, node) === ACCEPT) break;
      }
      this.referenceNode = node;
      this.pointerBeforeReferenceNode = before;
      return node;
    }
    nextNode() { return this.__step(true); }
    previousNode() { return this.__step(false); }
    detach() {}
  }
  method(Document.prototype, 'createTreeWalker', (root, whatToShow, filter) => new TreeWalker(root, whatToShow, filter));
  method(Document.prototype, 'createNodeIterator', (root, whatToShow, filter) => new NodeIterator(root, whatToShow, filter));
  method(g, 'TreeWalker', TreeWalker);
  method(g, 'NodeIterator', NodeIterator);
})(globalThis);
