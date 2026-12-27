// The CSS object model, as far as writing styles goes: `style.sheet`, `insertRule`, constructed and
// adopted stylesheets. CSS-in-JS libraries put a page's styles in through these, and leave the
// `style` element's text empty, so what they write is handed to the document for drawing.
(function (g) {
  'use strict';
  const { N, wrap } = g.__domBridge;
  delete g.__domBridge;
  const global = (name, value) => Object.defineProperty(g, name, { value, writable: true, configurable: true });
  const fail = (message, name) => { throw new g.DOMException(message, name); };

  // Where a string, a comment or a bracket ends does not say where a rule does, so all three are
  // followed. `cut` is called for every character that is in none of them.
  const scan = (css, cut) => {
    let quote = '';
    let round = 0;
    for (let i = 0; i < css.length; i += 1) {
      const c = css[i];
      if (c === '\\') { i += 1; continue; }
      if (quote) { if (c === quote) quote = ''; continue; }
      if (c === '"' || c === "'") quote = c;
      else if (c === '/' && css[i + 1] === '*') { const end = css.indexOf('*/', i + 2); i = end < 0 ? css.length : end + 1; }
      else if (c === '(' || c === '[') round += 1;
      else if (c === ')' || c === ']') round -= 1;
      else if (round <= 0) cut(c, i);
    }
  };

  // The rules of a sheet or of a block, each as it was written. A rule left open is closed.
  const split = (css) => {
    const rules = [];
    let from = 0;
    let depth = 0;
    const take = (to, closing = '') => {
      const rule = css.slice(from, to).replace(/^(\s|\/\*[\s\S]*?\*\/|<!--|-->)+/, '').trim();
      if (rule && rule !== ';') rules.push(rule + closing);
      from = to;
    };
    scan(css, (c, i) => {
      if (c === '{') depth += 1;
      else if (c === '}') { depth -= 1; if (depth <= 0) { depth = 0; take(i + 1); } }
      else if (c === ';' && depth === 0) take(i + 1);
    });
    take(css.length, '}'.repeat(depth));
    return rules;
  };

  // What comes before a rule's block, and what is inside it.
  const parts = (text) => {
    let open = -1;
    scan(text, (c, i) => { if (c === '{' && open < 0) open = i; });
    if (open < 0) return [text.replace(/;\s*$/, ''), null];
    const end = text.lastIndexOf('}');
    return [text.slice(0, open).trim(), text.slice(open + 1, end < open ? text.length : end).trim()];
  };

  const dashed = (name) => (name.startsWith('--') ? name : name === 'cssFloat' ? 'float' : name.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase()).replace(/^(webkit|moz|ms)-/, '-$1-'));

  const declarations = (body) => {
    const all = [];
    let from = 0;
    const take = (to) => {
      const one = body.slice(from, to).replace(/\/\*[\s\S]*?\*\//g, '').trim();
      from = to + 1;
      const colon = one.indexOf(':');
      if (colon < 1) return;
      const name = one.slice(0, colon).trim();
      let value = one.slice(colon + 1).trim();
      const important = /!\s*important$/i.test(value);
      if (important) value = value.replace(/!\s*important$/i, '').trim();
      all.push([name.startsWith('--') ? name : name.toLowerCase(), value, important ? 'important' : '']);
    };
    scan(body, (c, i) => { if (c === ';') take(i); });
    take(body.length);
    return all;
  };

  const style = (rule, body) => {
    let list = declarations(body);
    const text = () => list.map(([n, v, p]) => n + ': ' + v + (p ? ' !important' : '') + ';').join(' ');
    const find = (name) => list.findIndex((d) => d[0] === name);
    const wrote = () => rule.__rewrite(text());
    const own = {
      getPropertyValue(name) { const i = find(String(name)); return i < 0 ? '' : list[i][1]; },
      getPropertyPriority(name) { const i = find(String(name)); return i < 0 ? '' : list[i][2]; },
      setProperty(name, value, priority) {
        const n = String(name);
        if (value === null || value === undefined || value === '') { own.removeProperty(n); return; }
        const entry = [n, String(value), priority ? 'important' : ''];
        const i = find(n);
        if (i < 0) list.push(entry); else list[i] = entry;
        wrote();
      },
      removeProperty(name) {
        const i = find(String(name));
        if (i < 0) return '';
        const [[, was]] = list.splice(i, 1);
        wrote();
        return was;
      },
      item(i) { return list[i] ? list[i][0] : ''; },
    };
    return new Proxy(own, {
      get(o, key) {
        if (key === 'cssText') return text();
        if (key === 'length') return list.length;
        if (key === 'parentRule') return rule;
        if (typeof key !== 'string' || key in o) return o[key];
        if (/^\d+$/.test(key)) return o.item(Number(key));
        return o.getPropertyValue(dashed(key));
      },
      set(o, key, value) {
        if (key === 'cssText') { list = declarations(String(value)); wrote(); } else if (typeof key === 'string') o.setProperty(dashed(key), value);
        return true;
      },
    });
  };

  // A list of rules, which the sheet or the rule that holds it changes in place.
  const ruleList = () => {
    const list = [];
    Object.defineProperty(list, 'item', { value: (i) => list[i] || null });
    return list;
  };
  const addTo = (list, owner, parent, rule, index) => {
    if (index < 0 || index > list.length || !Number.isInteger(index)) fail('The index is not in the list', 'IndexSizeError');
    const found = split(String(rule));
    if (found.length !== 1 || (found[0][0] !== '@' && !found[0].includes('{'))) fail('Not one CSS rule', 'SyntaxError');
    const made = makeRule(found[0], owner, parent);
    list.splice(index, 0, made);
    return made;
  };
  const removeFrom = (list, index) => {
    if (!(index >= 0 && index < list.length)) fail('The index is not in the list', 'IndexSizeError');
    list.splice(index, 1);
  };

  class CSSRule {
    constructor(text, sheet, parent) { this.__text = text; this.parentStyleSheet = sheet; this.parentRule = parent; }
    get cssText() { return this.__text; }
    set cssText(_v) {}
    __changed() { if (this.parentRule) this.parentRule.__regroup(); else this.parentStyleSheet.__resync(); }
    __rewrite(body) { this.__text = parts(this.__text)[0] + ' { ' + body + ' }'; this.__changed(); }
  }
  const TYPES = { STYLE_RULE: 1, CHARSET_RULE: 2, IMPORT_RULE: 3, MEDIA_RULE: 4, FONT_FACE_RULE: 5, PAGE_RULE: 6, KEYFRAMES_RULE: 7, KEYFRAME_RULE: 8, NAMESPACE_RULE: 10, SUPPORTS_RULE: 12 };
  for (const [name, value] of Object.entries(TYPES)) { CSSRule[name] = value; CSSRule.prototype[name] = value; }

  class CSSStyleRule extends CSSRule {
    get type() { return 1; }
    get selectorText() { return parts(this.__text)[0]; }
    set selectorText(v) { this.__text = String(v) + ' { ' + parts(this.__text)[1] + ' }'; this.__changed(); }
    get style() { return this.__style || (this.__style = style(this, parts(this.__text)[1] || '')); }
    set style(v) { this.style.cssText = v; }
  }
  class CSSKeyframeRule extends CSSStyleRule {
    get type() { return 8; }
    get keyText() { return this.selectorText; }
    set keyText(v) { this.selectorText = v; }
  }
  class CSSFontFaceRule extends CSSStyleRule { get type() { return 5; } }
  class CSSPageRule extends CSSStyleRule { get type() { return 6; } }
  class CSSImportRule extends CSSRule {
    get type() { return 3; }
    get href() { const m = /@import\s+(?:url\(\s*)?["']?([^"')\s]+)/i.exec(this.__text); return m ? m[1] : ''; }
  }
  class CSSStatementRule extends CSSRule { get type() { return /^@charset/i.test(this.__text) ? 2 : /^@namespace/i.test(this.__text) ? 10 : 0; } }
  class CSSGroupingRule extends CSSRule {
    get cssRules() {
      if (!this.__rules) {
        this.__rules = ruleList();
        for (const one of split(parts(this.__text)[1] || '')) this.__rules.push(makeRule(one, this.parentStyleSheet, this));
      }
      return this.__rules;
    }
    insertRule(rule, index = 0) { addTo(this.cssRules, this.parentStyleSheet, this, rule, Number(index)); this.__regroup(); return Number(index); }
    deleteRule(index) { removeFrom(this.cssRules, Number(index)); this.__regroup(); }
    __regroup() { this.__rewrite(this.cssRules.map((r) => r.cssText).join(' ')); }
    get conditionText() { return parts(this.__text)[0].replace(/^@[\w-]+\s*/, ''); }
  }
  class CSSConditionRule extends CSSGroupingRule {}
  class CSSMediaRule extends CSSConditionRule {
    get type() { return 4; }
    get media() { const mediaText = this.conditionText; return { mediaText, length: mediaText ? mediaText.split(',').length : 0 }; }
  }
  class CSSSupportsRule extends CSSConditionRule { get type() { return 12; } }
  class CSSKeyframesRule extends CSSGroupingRule {
    get type() { return 7; }
    get name() { return this.conditionText; }
    appendRule(rule) { this.insertRule(rule, this.cssRules.length); }
    findRule(key) { return this.cssRules.find((r) => r.keyText === String(key)) || null; }
  }

  function makeRule(text, sheet, parent) {
    const [head, body] = parts(text);
    const at = head.startsWith('@') ? head.slice(1).split(/[\s({]/)[0].toLowerCase().replace(/^-\w+-/, '') : '';
    let Kind = CSSStyleRule;
    if (at === 'media') Kind = CSSMediaRule;
    else if (at === 'supports') Kind = CSSSupportsRule;
    else if (at === 'keyframes') Kind = CSSKeyframesRule;
    else if (at === 'font-face') Kind = CSSFontFaceRule;
    else if (at === 'page') Kind = CSSPageRule;
    else if (at === 'import') Kind = CSSImportRule;
    else if (at) Kind = body === null ? CSSStatementRule : CSSGroupingRule;
    else if (parent instanceof CSSKeyframesRule) Kind = CSSKeyframeRule;
    return new Kind(text, sheet, parent);
  }

  // ---- sheets
  const owned = new WeakMap();
  // The document's list and each shadow root's. All of them style the one page that is shown.
  const lists = new Map();
  const listed = () => Array.from(lists.values()).flat();
  // A sheet for some media only says so where it is adopted: there is no element to say it.
  const whole = (s) => {
    const text = s.__texts().join('\n');
    return s.__media && !/[{};]/.test(s.__media) ? '@media ' + s.__media + ' {' + text + '}' : text;
  };
  // Changes are handed to the document together, once the script that makes them is done (or asks
  // for a measure): a library puts a page's rules in one at a time, hundreds of them.
  const stale = new Set();
  let adoptedStale = false;
  let queued = false;
  const flush = () => {
    queued = false;
    for (const sheet of stale) if (sheet.__current()) { N('sheetset', sheet.__owner.__id, sheet.__disabled ? [] : sheet.__texts()); sheet.__sent = true; }
    stale.clear();
    if (!adoptedStale) return;
    adoptedStale = false;
    for (const [owner, list] of lists) {
      N('adopted', Array.from(new Set(list)).filter((s) => s instanceof CSSStyleSheet && !s.disabled).map(whole), owner === g.document ? null : owner.__id);
    }
  };
  // Taken now, so a page that replaces them does not stop its own styles.
  const soon = Promise.resolve();
  const { then } = Promise.prototype;
  const later = () => { if (!queued) { queued = true; then.call(soon, flush); } };
  const sayAdopted = () => { adoptedStale = true; later(); };
  Object.defineProperty(g, '__flushStyles', { value: flush });

  class StyleSheet {
    get type() { return 'text/css'; }
  }
  class CSSStyleSheet extends StyleSheet {
    constructor(options) {
      super();
      this.__rules = ruleList();
      this.__owner = null;
      // The `style` element's text the rules came from, and whether the document has them.
      this.__source = null;
      this.__sent = false;
      this.__constructed = true;
      this.__disabled = !!(options && options.disabled);
      this.__media = options && typeof options.media === 'string' ? options.media : '';
    }
    get ownerNode() { return this.__owner; }
    get ownerRule() { return null; }
    get parentStyleSheet() { return null; }
    get href() { return this.__owner && this.__owner.localName === 'link' ? this.__owner.href : null; }
    get title() { return this.__owner ? this.__owner.getAttribute('title') : null; }
    get media() { const mediaText = this.__owner ? this.__owner.getAttribute('media') || '' : this.__media; return { mediaText, length: mediaText ? mediaText.split(',').length : 0 }; }
    get cssRules() { return this.__rules; }
    get rules() { return this.__rules; }
    get disabled() { return this.__disabled; }
    set disabled(v) { this.__disabled = !!v; this.__resync(); }
    __texts() { return this.__rules.map((r) => r.cssText); }
    // Whether this is still the sheet of its element: new text there makes a new one.
    __current() { return this.__owner !== null && this.__owner.localName === 'style' && N('text', this.__owner.__id) === this.__source; }
    __resync() {
      if (this.__current()) { stale.add(this); later(); }
      if (listed().includes(this)) sayAdopted();
    }
    // Whether the document's copy of this sheet can take one change on its own.
    __follows() { return this.__sent && !this.__disabled && !stale.has(this) && this.__current(); }
    insertRule(rule, index = 0) {
      const at = Number(index);
      const made = addTo(this.__rules, this, null, rule, at);
      if (this.__follows()) N('sheetinsert', this.__owner.__id, at, made.cssText); else this.__resync();
      return at;
    }
    deleteRule(index) {
      const at = Number(index);
      removeFrom(this.__rules, at);
      if (this.__follows()) N('sheetdelete', this.__owner.__id, at); else this.__resync();
    }
    addRule(selector, block, index) { this.insertRule(selector + ' { ' + (block || '') + ' }', index === undefined ? this.__rules.length : index); return -1; }
    removeRule(index = 0) { this.deleteRule(index); }
    replaceSync(css) {
      if (!this.__constructed) fail('Only a constructed stylesheet can be replaced', 'NotAllowedError');
      this.__rules.length = 0;
      for (const one of split(String(css))) if (!/^@import\b/i.test(one)) this.__rules.push(makeRule(one, this, null));
      this.__resync();
    }
    replace(css) { try { this.replaceSync(css); } catch (e) { return Promise.reject(e); } return Promise.resolve(this); }
  }

  const sheetOf = (element) => {
    if (!element.isConnected) return null;
    const isStyle = element.localName === 'style';
    const source = isStyle ? N('text', element.__id) : '';
    let sheet = owned.get(element);
    if (!sheet || sheet.__source !== source) {
      sheet = new CSSStyleSheet();
      sheet.__constructed = false;
      sheet.__owner = element;
      sheet.__source = source;
      for (const one of split(source)) sheet.__rules.push(makeRule(one, sheet, null));
      owned.set(element, sheet);
    }
    return sheet;
  };
  Object.defineProperty(g.HTMLStyleElement.prototype, 'sheet', { configurable: true, enumerable: true, get() { return sheetOf(this); } });
  Object.defineProperty(g.HTMLStyleElement.prototype, 'disabled', {
    configurable: true,
    enumerable: true,
    get() { const s = sheetOf(this); return s ? s.disabled : false; },
    set(v) { const s = sheetOf(this); if (s) s.disabled = v; },
  });
  // A linked sheet's rules are read where the page is drawn, and are not given to its scripts.
  Object.defineProperty(g.HTMLLinkElement.prototype, 'sheet', { configurable: true, enumerable: true, get() { return /(^|\s)stylesheet(\s|$)/i.test(this.getAttribute('rel') || '') ? sheetOf(this) : null; } });

  Object.defineProperty(g.Document.prototype, 'styleSheets', {
    configurable: true,
    get() {
      const list = ruleList();
      for (const element of g.document.querySelectorAll('style,link')) { const sheet = element.sheet; if (sheet) list.push(sheet); }
      return list;
    },
  });
  const watched = (list) => new Proxy(list, {
    set(o, key, value) { o[key] = value; sayAdopted(); return true; },
    deleteProperty(o, key) { delete o[key]; sayAdopted(); return true; },
  });
  const views = new WeakMap();
  for (const owner of [g.Document.prototype, g.ShadowRoot.prototype]) {
    Object.defineProperty(owner, 'adoptedStyleSheets', {
      configurable: true,
      get() {
        if (!views.has(this)) { lists.set(this, []); views.set(this, watched(lists.get(this))); }
        return views.get(this);
      },
      set(v) {
        lists.set(this, Array.from(v));
        views.set(this, watched(lists.get(this)));
        sayAdopted();
      },
    });
  }

  for (const [name, value] of Object.entries({ CSSRule, CSSStyleRule, CSSMediaRule, CSSSupportsRule, CSSKeyframesRule, CSSKeyframeRule, CSSFontFaceRule, CSSImportRule, CSSPageRule, CSSGroupingRule, CSSConditionRule, StyleSheet, CSSStyleSheet })) global(name, value);
})(globalThis);
