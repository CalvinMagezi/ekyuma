// IndexedDB, held in the page and carried between the pages of an origin the way localStorage is:
// the host takes it as pairs of strings when a page is left and hands it to the next one.
//
// Requests run as tasks. After each call into the page the host asks for one task at a time, with
// the promise jobs drained in between, so a transaction stays usable through the `await`s that
// follow one of its events and commits when nothing more was asked of it.
(function (g) {
  'use strict';
  const bridge = g.__idbBridge;
  delete g.__idbBridge;
  const api = g.__ek;
  const { DOMException, Event, EventTarget, Blob, File, Node } = g;
  const stringify = JSON.stringify;
  const parse = JSON.parse;

  const QUOTA = 8 * 1024 * 1024; // characters of stored keys and values
  const MAX_DEPTH = 80; // below the engine's recursion limit
  const fail = (name, message) => new DOMException(message || name, name);

  // ---- the structured clone, as text ----

  const bytesToText = (bytes) => {
    let s = '';
    for (let i = 0; i < bytes.length; i++) s += String.fromCharCode(bytes[i]);
    return g.btoa(s);
  };
  const textToBytes = (text) => {
    const s = g.atob(text);
    const out = new Uint8Array(s.length);
    for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
    return out;
  };
  const VIEWS = { Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array, DataView };

  const LONE = /\p{Surrogate}/u;

  function encode(value) {
    const seen = new Map();
    let count = 0;
    const enc = (v, depth) => {
      if (v === null || typeof v === 'boolean') return v;
      // Half a surrogate pair does not survive the engine's JSON parser, so such a string goes as numbers.
      if (typeof v === 'string') return LONE.test(v) ? ['q', Array.from({ length: v.length }, (_, i) => v.charCodeAt(i))] : v;
      if (typeof v === 'number') return Number.isFinite(v) && !Object.is(v, -0) ? v : ['#', Object.is(v, -0) ? '-0' : String(v)];
      if (v === undefined) return ['u'];
      if (typeof v === 'bigint') return ['n', String(v)];
      if (typeof v !== 'object') throw fail('DataCloneError', 'A ' + typeof v + ' cannot be copied');
      if (seen.has(v)) return ['r', seen.get(v)];
      if (depth > MAX_DEPTH) throw fail('DataCloneError', 'The value is nested too deeply');
      if (v === g || v instanceof EventTarget || (Node && v instanceof Node) || v instanceof Promise || v instanceof WeakMap || v instanceof WeakSet) {
        throw fail('DataCloneError', 'This object cannot be copied');
      }
      seen.set(v, count++);
      const d = depth + 1;
      if (Array.isArray(v)) {
        const out = [];
        for (let i = 0; i < v.length; i++) out.push(i in v ? enc(v[i], d) : ['h']);
        return ['a', out];
      }
      if (v instanceof Date) return ['d', Number.isNaN(v.getTime()) ? null : v.getTime()];
      if (v instanceof RegExp) return ['x', v.source, v.flags];
      if (v instanceof Map) {
        const out = [];
        for (const [k, x] of v) out.push([enc(k, d), enc(x, d)]);
        return ['m', out];
      }
      if (v instanceof Set) {
        const out = [];
        for (const x of v) out.push(enc(x, d));
        return ['s', out];
      }
      if (v instanceof ArrayBuffer) return ['b', bytesToText(new Uint8Array(v))];
      if (ArrayBuffer.isView(v)) {
        const name = Object.keys(VIEWS).find((n) => v instanceof VIEWS[n]) || 'Uint8Array';
        return ['t', name, bytesToText(new Uint8Array(v.buffer, v.byteOffset, v.byteLength))];
      }
      if (File && v instanceof File) return ['F', v.name, v.type, v.lastModified, v.__t];
      if (Blob && v instanceof Blob) return ['B', v.type, v.__t];
      if (v instanceof Error) return ['e', v.name, v.message];
      if (v instanceof Number || v instanceof String || v instanceof Boolean) return ['w', enc(v.valueOf(), d)];
      return ['o', Object.keys(v).map((k) => [k, enc(v[k], d)])];
    };
    return enc(value, 0);
  }

  function decode(data) {
    const refs = [];
    const keep = (x) => { refs.push(x); return x; };
    const dec = (d) => {
      if (d === null || typeof d !== 'object') return d;
      switch (d[0]) {
        case 'u': return undefined;
        case '#': return Number(d[1]);
        case 'q': return d[1].map((c) => String.fromCharCode(c)).join('');
        case 'n': return BigInt(d[1]);
        case 'r': return refs[d[1]];
        case 'a': {
          const a = keep(new Array(d[1].length));
          d[1].forEach((e, i) => { if (!(Array.isArray(e) && e[0] === 'h')) a[i] = dec(e); });
          return a;
        }
        case 'o': {
          const o = keep({});
          // Defined, not assigned: a stored "__proto__" is a property, never the prototype.
          for (const [k, x] of d[1]) Object.defineProperty(o, k, { value: dec(x), enumerable: true, writable: true, configurable: true });
          return o;
        }
        case 'd': return keep(new Date(d[1] === null ? NaN : d[1]));
        case 'x': return keep(new RegExp(d[1], d[2]));
        case 'm': {
          const m = keep(new Map());
          for (const [k, x] of d[1]) { const key = dec(k); m.set(key, dec(x)); }
          return m;
        }
        case 's': {
          const s = keep(new Set());
          for (const x of d[1]) s.add(dec(x));
          return s;
        }
        case 'b': return keep(textToBytes(d[1]).buffer);
        case 't': {
          const buffer = textToBytes(d[2]).buffer;
          const View = VIEWS[d[1]] || Uint8Array;
          return keep(new View(buffer));
        }
        case 'F': return keep(new File([d[4]], d[1], { type: d[2], lastModified: d[3] }));
        case 'B': return keep(new Blob([d[2]], { type: d[1] }));
        case 'e': { const e = keep(new Error(d[2])); e.name = d[1]; return e; }
        case 'w': return keep(Object(dec(d[1])));
        default: return undefined;
      }
    };
    return dec(data);
  }

  const toText = (value) => stringify(encode(value));
  const fromText = (text) => decode(parse(text));

  // ---- keys ----
  // A key is held as a number, a string, a Date, a Uint8Array (binary) or an array of keys.

  function asKey(v, stack) {
    if (typeof v === 'number') return Number.isNaN(v) ? undefined : v === 0 ? 0 : v;
    if (typeof v === 'string') return v;
    if (v instanceof Date) return Number.isNaN(v.getTime()) ? undefined : new Date(v.getTime());
    if (v instanceof ArrayBuffer) return new Uint8Array(v.slice(0));
    if (ArrayBuffer.isView(v)) return new Uint8Array(v.buffer.slice(v.byteOffset, v.byteOffset + v.byteLength));
    if (Array.isArray(v)) {
      const open = stack || new Set();
      if (open.has(v) || open.size > 16) return undefined;
      open.add(v);
      const out = [];
      for (let i = 0; i < v.length; i++) {
        const k = i in v ? asKey(v[i], open) : undefined;
        if (k === undefined) return undefined;
        out.push(k);
      }
      open.delete(v);
      return out;
    }
    return undefined;
  }
  function needKey(v) {
    const k = asKey(v);
    if (k === undefined) throw fail('DataError', 'The value is not a valid key');
    return k;
  }
  const rank = (k) => (typeof k === 'number' ? 1 : k instanceof Date ? 2 : typeof k === 'string' ? 3 : k instanceof Uint8Array ? 4 : 5);
  const order = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
  function cmp(a, b) {
    const ra = rank(a);
    const rb = rank(b);
    if (ra !== rb) return order(ra, rb);
    if (ra === 2) return order(a.getTime(), b.getTime());
    if (ra < 4) return order(a, b);
    const n = Math.min(a.length, b.length);
    for (let i = 0; i < n; i++) {
      const c = ra === 4 ? order(a[i], b[i]) : cmp(a[i], b[i]);
      if (c) return c;
    }
    return order(a.length, b.length);
  }
  // A key as the page sees it: its own copy.
  const outKey = (k) => (k instanceof Date ? new Date(k.getTime()) : k instanceof Uint8Array ? k.slice().buffer : Array.isArray(k) ? k.map(outKey) : k);

  class IDBKeyRange {
    constructor(lower, upper, lowerOpen, upperOpen) {
      this.lower = lower;
      this.upper = upper;
      this.lowerOpen = lowerOpen;
      this.upperOpen = upperOpen;
    }
    static only(v) { const k = needKey(v); return new IDBKeyRange(outKey(k), outKey(k), false, false); }
    static lowerBound(v, open) { return new IDBKeyRange(outKey(needKey(v)), undefined, !!open, true); }
    static upperBound(v, open) { return new IDBKeyRange(undefined, outKey(needKey(v)), true, !!open); }
    static bound(l, u, lo, uo) {
      const a = needKey(l);
      const b = needKey(u);
      const c = cmp(a, b);
      if (c > 0 || (c === 0 && (lo || uo))) throw fail('DataError', 'The range is empty');
      return new IDBKeyRange(outKey(a), outKey(b), !!lo, !!uo);
    }
    includes(v) {
      const k = needKey(v);
      const r = toRange(this);
      return !below(k, r) && !above(k, r);
    }
  }
  const ALL = { l: undefined, u: undefined, lo: false, uo: false };
  function toRange(query, optional) {
    if (query instanceof IDBKeyRange) {
      return { l: query.lower === undefined ? undefined : needKey(query.lower), u: query.upper === undefined ? undefined : needKey(query.upper), lo: query.lowerOpen, uo: query.upperOpen };
    }
    if (query === undefined || query === null) {
      if (optional) return ALL;
      throw fail('DataError', 'No key or range was given');
    }
    const k = needKey(query);
    return { l: k, u: k, lo: false, uo: false };
  }
  function below(k, r) {
    if (r.l === undefined) return false;
    const c = cmp(k, r.l);
    return c < 0 || (c === 0 && r.lo);
  }
  function above(k, r) {
    if (r.u === undefined) return false;
    const c = cmp(k, r.u);
    return c > 0 || (c === 0 && r.uo);
  }
  // The first place in a sorted list where `before` stops being true.
  function place(list, before) {
    let a = 0;
    let b = list.length;
    while (a < b) {
      const m = (a + b) >> 1;
      if (before(list[m])) a = m + 1; else b = m;
    }
    return a;
  }
  const inRange = (list, r) => list.slice(place(list, (e) => below(e.k, r)), place(list, (e) => !above(e.k, r)));

  // ---- key paths ----

  const PATH = /^([\p{ID_Start}$_][\p{ID_Continue}$\u200C\u200D]*(\.[\p{ID_Start}$_][\p{ID_Continue}$\u200C\u200D]*)*)?$/u;
  function checkPath(path) {
    const ok = Array.isArray(path) ? path.length > 0 && path.every((p) => typeof p === 'string' && PATH.test(p)) : typeof path === 'string' && PATH.test(path);
    if (!ok) throw fail('SyntaxError', 'The key path is not valid');
    return Array.isArray(path) ? path.slice() : path;
  }
  const own = Function.prototype.call.bind(Object.prototype.hasOwnProperty);
  function walk(value, path) {
    if (path === '') return value;
    let v = value;
    for (const part of path.split('.')) {
      if (typeof v === 'string' && part === 'length') v = v.length;
      else if (v === null || typeof v !== 'object') return undefined;
      else if (own(v, part)) v = v[part];
      else if (Blob && v instanceof Blob && (part === 'size' || part === 'type')) v = v[part];
      else return undefined;
    }
    return v;
  }
  function extract(value, path) {
    if (!Array.isArray(path)) return walk(value, path);
    const out = path.map((p) => walk(value, p));
    return out.some((x) => x === undefined) ? undefined : out;
  }
  // Whether a generated key can be written into the value at `path`, and writing it.
  function inject(value, path, key, write) {
    const parts = path.split('.');
    const last = parts.pop();
    let v = value;
    for (const part of parts) {
      if (v === null || typeof v !== 'object') return false;
      if (!own(v, part)) {
        if (!write) return true;
        v[part] = {};
      }
      v = v[part];
    }
    if (v === null || typeof v !== 'object') return false;
    if (write) v[last] = key;
    return true;
  }

  // ---- the data ----
  // A store's records are sorted by key, an index's entries by index key and then record key.

  const dbs = new Map();
  let loaded = false;
  let used = 0;
  const cost = (r) => (r ? r.ks.length + r.s.length + 64 : 0);

  function indexKeys(idx, value) {
    const v = extract(value, idx.keyPath);
    if (v === undefined) return [];
    if (idx.multiEntry && Array.isArray(v)) {
      const out = [];
      for (const x of v) {
        const k = asKey(x);
        if (k !== undefined && !out.some((o) => cmp(o, k) === 0)) out.push(k);
      }
      return out;
    }
    const k = asKey(v);
    return k === undefined ? [] : [k];
  }
  const entryPlace = (idx, k, p) => place(idx.entries, (e) => (cmp(e.k, k) || cmp(e.p, p)) < 0);
  function addEntries(idx, rec) {
    for (const k of rec.ix.get(idx) || []) idx.entries.splice(entryPlace(idx, k, rec.k), 0, { k, p: rec.k });
  }
  function dropEntries(idx, rec) {
    for (const k of rec.ix.get(idx) || []) {
      const i = entryPlace(idx, k, rec.k);
      if (idx.entries[i] && cmp(idx.entries[i].p, rec.k) === 0) idx.entries.splice(i, 1);
    }
  }
  const recordPlace = (store, key) => place(store.records, (r) => cmp(r.k, key) < 0);
  function find(store, key) {
    const r = store.records[recordPlace(store, key)];
    return r && cmp(r.k, key) === 0 ? r : undefined;
  }
  // The one way a record changes: put `rec` (or nothing) where `key` is, and give back what was there.
  function write(store, key, rec) {
    const i = recordPlace(store, key);
    const old = store.records[i] && cmp(store.records[i].k, key) === 0 ? store.records[i] : undefined;
    if (old) for (const idx of store.indexes.values()) dropEntries(idx, old);
    if (rec) {
      store.records.splice(i, old ? 1 : 0, rec);
      for (const idx of store.indexes.values()) addEntries(idx, rec);
    } else if (old) {
      store.records.splice(i, 1);
    }
    used += cost(rec) - cost(old);
    return old;
  }
  const newStore = (name, keyPath, autoIncrement) => ({ name, keyPath, autoIncrement, gen: 1, records: [], indexes: new Map(), deleted: false });
  const newIndex = (name, keyPath, unique, multiEntry) => ({ name, keyPath, unique, multiEntry, entries: [], deleted: false });
  const newDb = (name) => ({ name, version: 0, stores: new Map(), connections: new Set() });
  const sizeOf = (store) => store.records.reduce((n, r) => n + cost(r), 0);

  // What was carried from the last page is read the first time this page asks for a database.
  function load() {
    if (loaded) return;
    loaded = true;
    for (let i = 0; ; i++) {
      const pair = bridge.read(i);
      if (!pair) break;
      try {
        const key = parse(pair[0]);
        if (key[0] === 'db') {
          const meta = parse(pair[1]);
          const db = newDb(key[1]);
          db.version = meta.v;
          for (const [name, keyPath, auto, gen, indexes] of meta.s) {
            const store = newStore(name, keyPath, auto);
            store.gen = gen;
            for (const [n, path, unique, multi] of indexes) store.indexes.set(n, newIndex(n, path, unique, multi));
            db.stores.set(name, store);
          }
          dbs.set(db.name, db);
        } else {
          const store = dbs.get(key[1]).stores.get(key[2]);
          const k = needKey(fromText(key[3]));
          const value = fromText(pair[1]);
          const ix = new Map();
          for (const idx of store.indexes.values()) ix.set(idx, indexKeys(idx, value));
          write(store, k, { k, ks: key[3], s: pair[1], ix });
        }
      } catch (e) {
        bridge.error('IndexedDB: a stored record could not be read: ' + String(e && e.message || e));
      }
    }
  }

  function dump() {
    if (!loaded) {
      for (let i = 0; ; i++) {
        const pair = bridge.read(i);
        if (!pair) return;
        bridge.keep(pair[0], pair[1]);
      }
    }
    // The page is being left: what a transaction had not committed is not carried.
    for (let i = queue.length - 1; i >= 0; i--) queue[i].rollBack();
    queue.length = 0;
    for (const db of dbs.values()) {
      if (!db.version) continue;
      const stores = [];
      for (const s of db.stores.values()) {
        stores.push([s.name, s.keyPath, s.autoIncrement, s.gen, [...s.indexes.values()].map((x) => [x.name, x.keyPath, x.unique, x.multiEntry])]);
      }
      bridge.keep(stringify(['db', db.name]), stringify({ v: db.version, s: stores }));
      for (const s of db.stores.values()) {
        for (const r of s.records) bridge.keep(stringify(['r', db.name, s.name, r.ks]), r.s);
      }
    }
  }

  // ---- events and tasks ----

  class IDBTarget extends EventTarget {
    #listeners = [];
    addEventListener(type, fn, opts) {
      if (typeof fn !== 'function' && !(fn && typeof fn.handleEvent === 'function')) return;
      if (this.#listeners.some((l) => l.type === type && l.fn === fn)) return;
      this.#listeners.push({ type: String(type), fn, once: !!(opts && typeof opts === 'object' && opts.once) });
    }
    removeEventListener(type, fn) {
      const i = this.#listeners.findIndex((l) => l.type === type && l.fn === fn);
      if (i >= 0) this.#listeners.splice(i, 1);
    }
    dispatchEvent(ev) { emit(this, ev); return !ev.defaultPrevented; }
    // Run this target's handlers; true if one of them threw.
    __run(ev) {
      let threw = false;
      const call = (fn, self) => {
        try { fn.call(self, ev); } catch (e) { threw = true; bridge.error(String(e && e.message || e)); }
      };
      for (const l of this.#listeners.slice()) {
        if (l.type !== ev.type) continue;
        if (l.once) this.removeEventListener(l.type, l.fn);
        if (typeof l.fn === 'function') call(l.fn, this); else call(l.fn.handleEvent, l.fn);
        if (ev.__stopNow) return threw;
      }
      const handler = this['on' + ev.type];
      if (typeof handler === 'function') call(handler, this);
      return threw;
    }
  }
  function emit(target, ev, above_) {
    ev.target = target;
    let threw = false;
    for (const node of [target, ...(above_ || [])]) {
      ev.currentTarget = node;
      threw = node.__run(ev) || threw;
      if (ev.__stop) break;
    }
    ev.currentTarget = null;
    return threw;
  }
  class IDBVersionChangeEvent extends Event {
    constructor(type, init) {
      super(type, init);
      this.oldVersion = (init && init.oldVersion) || 0;
      this.newVersion = init && init.newVersion !== undefined ? init.newVersion : null;
    }
  }

  const later = []; // events owed from a call the page made
  const actives = []; // transactions that may take requests until the next task
  const activate = (tx) => { tx.active = true; actives.push(tx); };
  const opens = []; // open and delete requests
  const queue = []; // unfinished transactions, oldest first
  const wake = () => bridge.due();

  const overlaps = (a, b) => a.data === b.data && (a.mode === 'versionchange' || b.mode === 'versionchange' || a.scope.some((n) => b.scope.includes(n)));
  // A transaction waits for every older one it shares a store with, unless both only read.
  function mayRun(tx) {
    for (const other of queue) {
      if (other === tx) return true;
      if (overlaps(other, tx) && (other.mode !== 'readonly' || tx.mode !== 'readonly')) return false;
    }
    return false;
  }
  function step() {
    while (actives.length) actives.pop().active = false;
    if (later.length) { later.shift()(); return true; }
    for (let i = 0; i < opens.length; i++) {
      const o = opens[i];
      if (opens.slice(0, i).some((e) => e.name === o.name)) continue;
      if (o.run()) return true;
    }
    for (const tx of queue) {
      if (!mayRun(tx)) continue;
      if (tx.asked < tx.requests.length) tx.perform(tx.next()); else tx.finish();
      return true;
    }
    return false;
  }

  // ---- requests, transactions, stores ----

  class IDBRequest extends IDBTarget {
    constructor(source, transaction) {
      super();
      this.source = source || null;
      this.transaction = transaction || null;
      this.readyState = 'pending';
      this.__result = undefined;
      this.__error = null;
      this.onsuccess = null;
      this.onerror = null;
    }
    get result() { if (this.readyState === 'pending') throw fail('InvalidStateError', 'The request has not finished'); return this.__result; }
    get error() { if (this.readyState === 'pending') throw fail('InvalidStateError', 'The request has not finished'); return this.__error; }
    __settle(result, error) { this.readyState = 'done'; this.__result = result; this.__error = error || null; }
  }
  class IDBOpenDBRequest extends IDBRequest {
    constructor() { super(); this.onupgradeneeded = null; this.onblocked = null; }
  }

  const names = (list) => {
    const a = [...list].sort();
    a.contains = (v) => a.includes(String(v));
    a.item = (i) => (i < a.length ? a[i] : null);
    return a;
  };

  class IDBTransaction extends IDBTarget {
    constructor(db, scope, mode) {
      super();
      this.db = db;
      this.data = db.__data;
      this.scope = scope;
      this.mode = mode;
      this.error = null;
      this.durability = 'default';
      this.active = false;
      this.done = false;
      this.committed = false;
      this.committing = false;
      this.requests = [];
      this.asked = 0; // how many of them have run
      this.undo = [];
      this.handles = new Map();
      this.oncomplete = null;
      this.onerror = null;
      this.onabort = null;
      activate(this);
    }
    next() {
      const request = this.requests[this.asked];
      this.requests[this.asked++] = null;
      if (this.asked === this.requests.length) { this.requests = []; this.asked = 0; }
      return request;
    }
    get objectStoreNames() { return names(this.mode === 'versionchange' ? this.data.stores.keys() : this.scope); }
    objectStore(name) {
      if (this.done) throw fail('InvalidStateError', 'The transaction has finished');
      const n = String(name);
      const store = this.data.stores.get(n);
      if (!store || (this.mode !== 'versionchange' && !this.scope.includes(n))) throw fail('NotFoundError', 'No such object store in this transaction');
      let h = this.handles.get(store);
      if (!h) this.handles.set(store, (h = new IDBObjectStore(this, store)));
      return h;
    }
    check() {
      if (this.done || this.committing || !this.active) throw fail('TransactionInactiveError', 'The transaction is not active');
    }
    add(source, op) {
      const req = new IDBRequest(source, this);
      this.requests.push({ req, op });
      wake();
      return req;
    }
    perform({ req, op }) {
      let result;
      let error = null;
      try { result = op(); } catch (e) { error = e instanceof DOMException ? e : fail('UnknownError', String(e && e.message || e)); }
      req.__settle(result, error);
      if (!this.committing) activate(this);
      const ev = error ? new Event('error', { bubbles: true, cancelable: true }) : new Event('success');
      const threw = emit(req, ev, error ? [this, this.db] : []);
      if (this.done) return;
      if (threw) this.abortWith(fail('AbortError', 'An event handler threw'));
      else if (error && !ev.defaultPrevented) this.abortWith(error);
    }
    commit() {
      if (this.done || this.committing) throw fail('InvalidStateError', 'The transaction cannot be committed');
      this.committing = true;
      this.active = false;
      wake();
    }
    leave() {
      this.done = true;
      this.active = false;
      const i = queue.indexOf(this);
      if (i >= 0) queue.splice(i, 1);
      if (this.db.__upgrade === this) this.db.__upgrade = null;
    }
    finish() {
      this.leave();
      this.committed = true;
      this.undo = [];
      emit(this, new Event('complete'));
    }
    rollBack() {
      for (let i = this.undo.length - 1; i >= 0; i--) this.undo[i]();
      this.undo = [];
    }
    abortWith(error) {
      this.error = error;
      this.rollBack();
      this.leave();
      const pending = this.requests.slice(this.asked);
      this.requests = [];
      this.asked = 0;
      // The events come as a later task, so a page that calls `abort()` can still set handlers.
      later.push(() => {
        for (const { req } of pending) {
          req.__settle(undefined, fail('AbortError', 'The transaction was aborted'));
          emit(req, new Event('error', { bubbles: true, cancelable: true }), [this, this.db]);
        }
        emit(this, new Event('abort', { bubbles: true }), [this.db]);
      });
      wake();
    }
    abort() {
      if (this.done || this.committing) throw fail('InvalidStateError', 'The transaction cannot be aborted');
      this.abortWith(null);
    }
  }

  class IDBObjectStore {
    constructor(transaction, store) {
      this.transaction = transaction;
      this.__store = store;
      this.__indexes = new Map();
    }
    get name() { return this.__store.name; }
    get keyPath() { const p = this.__store.keyPath; return Array.isArray(p) ? p.slice() : p; }
    get autoIncrement() { return this.__store.autoIncrement; }
    get indexNames() { return names(this.__store.indexes.keys()); }
    __check(writes) {
      if (this.__store.deleted) throw fail('InvalidStateError', 'The object store was deleted');
      this.transaction.check();
      if (writes && this.transaction.mode === 'readonly') throw fail('ReadOnlyError', 'The transaction only reads');
    }
    __put(value, key, replace, source) {
      this.__check(true);
      const store = this.__store;
      const tx = this.transaction;
      if (store.keyPath !== null && key !== undefined) throw fail('DataError', 'This store takes its keys from the value');
      if (store.keyPath === null && !store.autoIncrement && key === undefined) throw fail('DataError', 'This store needs a key');
      let k = key === undefined ? undefined : needKey(key);
      // The copy is taken now: what the page changes after this call is not stored.
      const copy = fromText(toText(value));
      if (store.keyPath !== null) {
        const found = extract(copy, store.keyPath);
        if (found !== undefined) k = needKey(found);
        else if (!store.autoIncrement || !inject(copy, store.keyPath, 0, false)) throw fail('DataError', 'The value has no key');
      }
      return tx.add(source || this, () => {
        const gen = store.gen;
        let next = gen;
        let key_ = k;
        if (key_ === undefined) {
          if (gen > 9007199254740992) throw fail('ConstraintError', 'The key generator is used up');
          key_ = gen;
          next = gen + 1;
          if (store.keyPath !== null) inject(copy, store.keyPath, key_, true);
        } else if (store.autoIncrement && typeof key_ === 'number' && key_ >= gen) {
          next = Math.floor(Math.min(key_, 9007199254740992)) + 1;
        }
        const old = find(store, key_);
        if (old && !replace) throw fail('ConstraintError', 'The key is already there');
        const ix = new Map();
        for (const idx of store.indexes.values()) {
          const keys = indexKeys(idx, copy);
          ix.set(idx, keys);
          if (!idx.unique) continue;
          for (const ik of keys) {
            const e = idx.entries[place(idx.entries, (x) => cmp(x.k, ik) < 0)];
            if (e && cmp(e.k, ik) === 0 && cmp(e.p, key_) !== 0) throw fail('ConstraintError', 'A unique index already holds this value');
          }
        }
        const rec = { k: key_, ks: toText(outKey(key_)), s: toText(copy), ix };
        if (used - cost(old) + cost(rec) > QUOTA) throw fail('QuotaExceededError', 'The storage quota has been reached');
        store.gen = next;
        write(store, key_, rec);
        tx.undo.push(() => { write(store, key_, old); store.gen = gen; });
        return outKey(key_);
      });
    }
    put(value, key) { return this.__put(value, key, true); }
    add(value, key) { return this.__put(value, key, false); }
    __remove(range, source) {
      const store = this.__store;
      const tx = this.transaction;
      return tx.add(source || this, () => {
        for (const old of inRange(store.records, range)) {
          write(store, old.k, undefined);
          tx.undo.push(() => write(store, old.k, old));
        }
        return undefined;
      });
    }
    delete(query) { this.__check(true); return this.__remove(toRange(query)); }
    clear() { this.__check(true); return this.__remove(ALL); }
    __read(range, pick) {
      return this.transaction.add(this, () => pick(inRange(this.__store.records, range)));
    }
    get(query) { this.__check(); return this.__read(toRange(query), (r) => (r.length ? fromText(r[0].s) : undefined)); }
    getKey(query) { this.__check(); return this.__read(toRange(query), (r) => (r.length ? outKey(r[0].k) : undefined)); }
    getAll(query, count) { this.__check(); return this.__read(toRange(query, true), (r) => r.slice(0, count || r.length).map((x) => fromText(x.s))); }
    getAllKeys(query, count) { this.__check(); return this.__read(toRange(query, true), (r) => r.slice(0, count || r.length).map((x) => outKey(x.k))); }
    count(query) { this.__check(); return this.__read(toRange(query, true), (r) => r.length); }
    openCursor(query, direction) { return openCursor(this, this, null, query, direction, true); }
    openKeyCursor(query, direction) { return openCursor(this, this, null, query, direction, false); }
    index(name) {
      if (this.__store.deleted || this.transaction.done) throw fail('InvalidStateError', 'The object store cannot be used');
      const idx = this.__store.indexes.get(String(name));
      if (!idx) throw fail('NotFoundError', 'No such index');
      let h = this.__indexes.get(idx);
      if (!h) this.__indexes.set(idx, (h = new IDBIndex(this, idx)));
      return h;
    }
    __upgrading() {
      const tx = this.transaction;
      if (tx.mode !== 'versionchange' || this.__store.deleted) throw fail('InvalidStateError', 'Only an upgrade changes the schema');
      tx.check();
      return tx;
    }
    createIndex(name, keyPath, options) {
      const tx = this.__upgrading();
      const store = this.__store;
      const n = String(name);
      if (store.indexes.has(n)) throw fail('ConstraintError', 'The index is already there');
      const path = checkPath(keyPath);
      const multi = !!(options && options.multiEntry);
      if (multi && Array.isArray(path)) throw fail('InvalidAccessError', 'A multiEntry index takes one key path');
      const idx = newIndex(n, path, !!(options && options.unique), multi);
      store.indexes.set(n, idx);
      for (const r of store.records) {
        r.ix.set(idx, indexKeys(idx, fromText(r.s)));
        addEntries(idx, r);
      }
      tx.undo.push(() => { store.indexes.delete(n); idx.deleted = true; });
      const twice = idx.unique && idx.entries.some((e, i) => i > 0 && cmp(e.k, idx.entries[i - 1].k) === 0);
      if (twice) later.push(() => { if (!tx.done) tx.abortWith(fail('ConstraintError', 'A unique index would hold a value twice')); });
      wake();
      return this.index(n);
    }
    deleteIndex(name) {
      const tx = this.__upgrading();
      const store = this.__store;
      const n = String(name);
      const idx = store.indexes.get(n);
      if (!idx) throw fail('NotFoundError', 'No such index');
      store.indexes.delete(n);
      idx.deleted = true;
      tx.undo.push(() => {
        // Its entries are rebuilt: the records may have changed since.
        idx.deleted = false;
        idx.entries = [];
        for (const r of store.records) { r.ix.set(idx, indexKeys(idx, fromText(r.s))); addEntries(idx, r); }
        store.indexes.set(n, idx);
      });
    }
  }

  class IDBIndex {
    constructor(objectStore, idx) {
      this.objectStore = objectStore;
      this.__idx = idx;
    }
    get name() { return this.__idx.name; }
    get keyPath() { const p = this.__idx.keyPath; return Array.isArray(p) ? p.slice() : p; }
    get unique() { return this.__idx.unique; }
    get multiEntry() { return this.__idx.multiEntry; }
    __check() {
      if (this.__idx.deleted || this.objectStore.__store.deleted) throw fail('InvalidStateError', 'The index was deleted');
      this.objectStore.transaction.check();
    }
    __read(range, pick) {
      return this.objectStore.transaction.add(this, () => pick(inRange(this.__idx.entries, range)));
    }
    __value(e) { return fromText(find(this.objectStore.__store, e.p).s); }
    get(query) { this.__check(); return this.__read(toRange(query), (r) => (r.length ? this.__value(r[0]) : undefined)); }
    getKey(query) { this.__check(); return this.__read(toRange(query), (r) => (r.length ? outKey(r[0].p) : undefined)); }
    getAll(query, count) { this.__check(); return this.__read(toRange(query, true), (r) => r.slice(0, count || r.length).map((e) => this.__value(e))); }
    getAllKeys(query, count) { this.__check(); return this.__read(toRange(query, true), (r) => r.slice(0, count || r.length).map((e) => outKey(e.p))); }
    count(query) { this.__check(); return this.__read(toRange(query, true), (r) => r.length); }
    openCursor(query, direction) { return openCursor(this, this.objectStore, this.__idx, query, direction, true); }
    openKeyCursor(query, direction) { return openCursor(this, this.objectStore, this.__idx, query, direction, false); }
  }

  const DIRECTIONS = ['next', 'nextunique', 'prev', 'prevunique'];
  function openCursor(source, objectStore, idx, query, direction, withValue) {
    if (idx) source.__check(); else objectStore.__check();
    const dir = direction === undefined ? 'next' : String(direction);
    if (!DIRECTIONS.includes(dir)) throw new TypeError('Not a cursor direction');
    const cursor = new (withValue ? IDBCursorWithValue : IDBCursor)(source, objectStore, idx, toRange(query, true), dir);
    cursor.request = objectStore.transaction.add(source, () => cursor.__move(1));
    return cursor.request;
  }

  class IDBCursor {
    constructor(source, objectStore, idx, range, direction) {
      this.source = source;
      this.direction = direction;
      this.request = null;
      this.__objectStore = objectStore;
      this.__idx = idx;
      this.__range = range;
      this.__at = null; // {k, p}
      this.__got = false;
    }
    get key() { return this.__at ? outKey(this.__at.k) : undefined; }
    get primaryKey() { return this.__at ? outKey(this.__at.p) : undefined; }
    // The next place past the current one, no nearer than `key` (and `pk`) if they are given.
    __find(key, pk) {
      const idx = this.__idx;
      const list = idx ? idx.entries : this.__objectStore.__store.records;
      const pOf = (e) => (idx ? e.p : e.k);
      const r = this.__range;
      const at = this.__at;
      const forward = this.direction[0] === 'n';
      const unique = this.direction.endsWith('unique');
      const toAt = (e) => cmp(e.k, at.k) || (unique ? 0 : cmp(pOf(e), at.p));
      const toTarget = (e) => cmp(e.k, key) || (pk === undefined ? 0 : cmp(pOf(e), pk));
      let e;
      if (forward) {
        e = list[place(list, (x) => below(x.k, r) || (at !== null && toAt(x) <= 0) || (key !== undefined && toTarget(x) < 0))];
        if (!e || above(e.k, r)) return null;
      } else {
        e = list[place(list, (x) => !(above(x.k, r) || (at !== null && toAt(x) >= 0) || (key !== undefined && toTarget(x) > 0))) - 1];
        if (!e || below(e.k, r)) return null;
        // Going backwards without repeats gives the first record of each key.
        if (unique) e = list[place(list, (x) => cmp(x.k, e.k) < 0)];
      }
      return { k: e.k, p: pOf(e) };
    }
    __move(count, key, pk) {
      let at = this.__at;
      for (let i = 0; i < count; i++) {
        at = this.__find(key, pk);
        this.__at = at;
        if (!at) break;
      }
      if (!at) return null;
      this.__got = true;
      this.__loaded(at);
      return this;
    }
    __loaded() {}
    __ready(writes) {
      const store = this.__objectStore.__store;
      if (store.deleted || (this.__idx && this.__idx.deleted)) throw fail('InvalidStateError', 'The cursor’s source was deleted');
      const tx = this.__objectStore.transaction;
      tx.check();
      if (writes && tx.mode === 'readonly') throw fail('ReadOnlyError', 'The transaction only reads');
      if (!this.__got) throw fail('InvalidStateError', 'The cursor has no record');
    }
    __again(count, key, pk) {
      const req = this.request;
      this.__got = false;
      req.readyState = 'pending';
      const tx = this.__objectStore.transaction;
      tx.requests.push({ req, op: () => this.__move(count, key, pk) });
      wake();
    }
    continue(key) {
      this.__ready();
      let k;
      if (key !== undefined) {
        k = needKey(key);
        const c = cmp(k, this.__at.k);
        if (this.direction[0] === 'n' ? c <= 0 : c >= 0) throw fail('DataError', 'That key is not ahead of the cursor');
      }
      this.__again(1, k);
    }
    continuePrimaryKey(key, primaryKey) {
      this.__ready();
      if (!this.__idx || this.direction.endsWith('unique')) throw fail('InvalidAccessError', 'Only a plain index cursor takes a primary key');
      const k = needKey(key);
      const p = needKey(primaryKey);
      const c = cmp(k, this.__at.k) || cmp(p, this.__at.p);
      if (this.direction === 'next' ? c <= 0 : c >= 0) throw fail('DataError', 'That key is not ahead of the cursor');
      this.__again(1, k, p);
    }
    advance(count) {
      if (!(count >= 1)) throw new TypeError('advance takes a positive count');
      this.__ready();
      this.__again(Math.floor(count));
    }
    update(value) {
      this.__ready(true);
      if (!(this instanceof IDBCursorWithValue)) throw fail('InvalidStateError', 'A key cursor cannot update');
      const store = this.__objectStore.__store;
      const p = this.__at.p;
      if (store.keyPath === null) return this.__objectStore.__put(value, outKey(p), true, this);
      const found = asKey(extract(value, store.keyPath));
      if (found === undefined || cmp(found, p) !== 0) throw fail('DataError', 'An update keeps the record’s key');
      return this.__objectStore.__put(value, undefined, true, this);
    }
    delete() {
      this.__ready(true);
      if (!(this instanceof IDBCursorWithValue)) throw fail('InvalidStateError', 'A key cursor cannot delete');
      return this.__objectStore.__remove(toRange(outKey(this.__at.p)), this);
    }
  }
  class IDBCursorWithValue extends IDBCursor {
    __loaded(at) {
      const rec = find(this.__objectStore.__store, at.p);
      this.value = rec ? fromText(rec.s) : undefined;
    }
  }

  // ---- connections and the factory ----

  class IDBDatabase extends IDBTarget {
    constructor(data) {
      super();
      this.__data = data;
      this.__closed = false;
      this.__upgrade = null;
      this.version = data.version;
      this.onversionchange = null;
      this.onclose = null;
      this.onerror = null;
      this.onabort = null;
    }
    get name() { return this.__data.name; }
    get objectStoreNames() { return names(this.__data.stores.keys()); }
    __schema() {
      const tx = this.__upgrade;
      if (!tx || tx.done) throw fail('InvalidStateError', 'Only an upgrade changes the schema');
      tx.check();
      return tx;
    }
    createObjectStore(name, options) {
      const tx = this.__schema();
      const data = this.__data;
      const n = String(name);
      if (data.stores.has(n)) throw fail('ConstraintError', 'The object store is already there');
      const keyPath = options && options.keyPath !== undefined && options.keyPath !== null ? checkPath(options.keyPath) : null;
      const auto = !!(options && options.autoIncrement);
      if (auto && (keyPath === '' || Array.isArray(keyPath))) throw fail('InvalidAccessError', 'A generated key needs a plain key path');
      const store = newStore(n, keyPath, auto);
      data.stores.set(n, store);
      tx.undo.push(() => { used -= sizeOf(store); data.stores.delete(n); store.deleted = true; });
      return tx.objectStore(n);
    }
    deleteObjectStore(name) {
      const tx = this.__schema();
      const data = this.__data;
      const n = String(name);
      const store = data.stores.get(n);
      if (!store) throw fail('NotFoundError', 'No such object store');
      used -= sizeOf(store);
      data.stores.delete(n);
      store.deleted = true;
      tx.undo.push(() => { used += sizeOf(store); store.deleted = false; data.stores.set(n, store); });
    }
    transaction(storeNames, mode) {
      if (this.__closed) throw fail('InvalidStateError', 'The connection is closed');
      if (this.__upgrade) throw fail('InvalidStateError', 'An upgrade is running');
      const list = typeof storeNames === 'string' ? [storeNames] : [...new Set(Array.from(storeNames, String))];
      for (const n of list) if (!this.__data.stores.has(n)) throw fail('NotFoundError', 'No such object store');
      if (!list.length) throw fail('InvalidAccessError', 'A transaction needs a store');
      const m = mode === undefined ? 'readonly' : String(mode);
      if (m !== 'readonly' && m !== 'readwrite') throw new TypeError('Not a transaction mode');
      const tx = new IDBTransaction(this, list, m);
      queue.push(tx);
      wake();
      return tx;
    }
    close() {
      this.__closed = true;
      this.__data.connections.delete(this);
      wake();
    }
  }

  // Ask the connections to a database to close, and say whether any has not.
  function waitFor(o, data, newVersion) {
    if (!o.asked) {
      o.asked = true;
      const open = data ? [...data.connections] : [];
      for (const c of open) {
        if (!c.__closed) emit(c, new IDBVersionChangeEvent('versionchange', { oldVersion: data.version, newVersion }));
      }
      return 'asked';
    }
    if (!data || !data.connections.size) return 'free';
    if (o.blocked) return 'waiting';
    o.blocked = true;
    emit(o.req, new IDBVersionChangeEvent('blocked', { oldVersion: data.version, newVersion }));
    return 'asked';
  }
  const done = (o) => { opens.splice(opens.indexOf(o), 1); };
  const refuse = (req, error) => {
    req.__settle(undefined, error);
    emit(req, new Event('error', { bubbles: true, cancelable: true }));
  };

  function openStep(o) {
    const req = o.req;
    let data = dbs.get(o.name);
    if (o.upgrade) {
      const { tx, db } = o.upgrade;
      if (!tx.done) return false;
      done(o);
      req.transaction = null;
      if (!tx.committed || db.__closed) refuse(req, fail('AbortError', 'The upgrade did not finish'));
      else { req.__settle(db); emit(req, new Event('success')); }
      return true;
    }
    const current = data ? data.version : 0;
    const target = o.version === undefined ? current || 1 : o.version;
    if (target < current) {
      done(o);
      refuse(req, fail('VersionError', 'The database is at a newer version'));
      return true;
    }
    if (target === current) {
      done(o);
      const db = new IDBDatabase(data);
      data.connections.add(db);
      req.__settle(db);
      emit(req, new Event('success'));
      return true;
    }
    const wait = waitFor(o, data, target);
    if (wait !== 'free') return wait === 'asked';
    if (!data) dbs.set(o.name, (data = newDb(o.name)));
    const before = data.version;
    data.version = target;
    const db = new IDBDatabase(data);
    data.connections.add(db);
    const tx = new IDBTransaction(db, [...data.stores.keys()], 'versionchange');
    db.__upgrade = tx;
    tx.undo.push(() => {
      data.version = before;
      db.version = before;
      db.close();
      if (!before) dbs.delete(o.name);
    });
    queue.push(tx);
    req.__settle(db);
    req.transaction = tx;
    o.upgrade = { tx, db };
    const threw = emit(req, new IDBVersionChangeEvent('upgradeneeded', { oldVersion: before, newVersion: target }));
    if (threw && !tx.done) tx.abortWith(fail('AbortError', 'The upgrade handler threw'));
    return true;
  }

  function deleteStep(o) {
    const data = dbs.get(o.name);
    const wait = data ? waitFor(o, data, null) : 'free';
    if (wait !== 'free') return wait === 'asked';
    done(o);
    if (data) {
      for (const s of data.stores.values()) used -= sizeOf(s);
      dbs.delete(o.name);
    }
    o.req.__settle(undefined);
    emit(o.req, new IDBVersionChangeEvent('success', { oldVersion: data ? data.version : 0, newVersion: null }));
    return true;
  }

  class IDBFactory {
    open(name, version) {
      if (name === undefined) throw new TypeError('open needs a name');
      let v;
      if (version !== undefined) {
        v = Math.floor(Number(version));
        if (!(v >= 1 && v <= 9007199254740991)) throw new TypeError('A version is a positive whole number');
      }
      load();
      const req = new IDBOpenDBRequest();
      const o = { name: String(name), version: v, req };
      o.run = () => openStep(o);
      opens.push(o);
      wake();
      return req;
    }
    deleteDatabase(name) {
      load();
      const req = new IDBOpenDBRequest();
      const o = { name: String(name), req };
      o.run = () => deleteStep(o);
      opens.push(o);
      wake();
      return req;
    }
    databases() {
      load();
      return Promise.resolve([...dbs.values()].filter((d) => d.version).map((d) => ({ name: d.name, version: d.version })));
    }
    cmp(a, b) { return cmp(needKey(a), needKey(b)); }
  }

  for (const [name, value] of Object.entries({ IDBFactory, IDBDatabase, IDBObjectStore, IDBIndex, IDBCursor, IDBCursorWithValue, IDBTransaction, IDBRequest, IDBOpenDBRequest, IDBKeyRange, IDBVersionChangeEvent })) {
    Object.defineProperty(g, name, { configurable: true, writable: true, value });
  }
  Object.defineProperty(g, 'indexedDB', { configurable: true, enumerable: true, value: new IDBFactory() });
  // The same copy the database takes, for pages that ask for it by name.
  g.structuredClone = (v) => decode(encode(v));

  const web = api.dumpStorage;
  api.dumpStorage = (kind) => (kind === 'idb' ? dump() : web(kind));
  api.task = () => {
    api.pending(); // starts the watchers' count again, as every task does
    if (step()) wake();
  };
})(globalThis);
