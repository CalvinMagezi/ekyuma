// What every page needs of its database before it asks for one: the structured clone, which messages
// use too, the mark on proxies, and stand-ins for the database's names. The database itself
// (`idb.js`) is read and run when a page first asks for one of them: it is a third of all the script
// here, and most pages never do.
(function (g) {
  'use strict';
  const bridge = g.__idbBridge;
  delete g.__idbBridge;
  const api = g.__ek;
  const { DOMException, Event, EventTarget, Blob, File, Node } = g;
  const stringify = JSON.stringify;
  const parse = JSON.parse;
  const define = Object.defineProperty;
  const Key = g.CryptoKey;

  const MAX_LENGTH = 1000000; // elements of one array that is copied or used as a key
  const fail = (name, message) => new DOMException(message || name, name);

  // A proxy cannot be copied, and saving one (a Vue or MobX object) is a bug a test should meet.
  const proxies = new WeakSet();
  const NativeProxy = g.Proxy;
  const marked = (p) => { proxies.add(p); return p; };
  const revocable = (target, handler) => { const r = NativeProxy.revocable(target, handler); proxies.add(r.proxy); return r; };
  g.Proxy = new NativeProxy(NativeProxy, {
    construct: (_, [target, handler]) => marked(new NativeProxy(target, handler)),
    get: (target, key) => (key === 'revocable' ? revocable : Reflect.get(target, key)),
  });

  // ---- the structured clone, as text ----
  // A flat table of the objects met, each naming the others by number, so that neither the copy nor
  // the parser that reads it back goes any deeper for a deeply nested value.

  const toBase64 = g.btoa;
  const fromBase64 = g.atob;
  const bytesToText = (bytes) => {
    const parts = [];
    // Three bytes make four characters, so whole threes join up.
    for (let i = 0; i < bytes.length; i += 6000) parts.push(toBase64(String.fromCharCode.apply(null, bytes.subarray(i, i + 6000))));
    return parts.join('');
  };
  const textToBytes = (text) => {
    const out = new Uint8Array(Math.floor((text.replace(/=+$/, '').length * 3) / 4));
    let at = 0;
    for (let i = 0; i < text.length; i += 8000) {
      const s = fromBase64(text.slice(i, i + 8000));
      for (let j = 0; j < s.length; j++) out[at++] = s.charCodeAt(j);
    }
    return out;
  };
  const VIEWS = { Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array, DataView };
  const LONE = /\p{Surrogate}/u;

  function encode(value) {
    const seen = new Map();
    const nodes = [];
    const jobs = []; // objects met and not yet written out
    const enc = (v) => {
      if (v === null || typeof v === 'boolean') return v;
      // Half a surrogate pair does not survive the engine's JSON parser, so such a string goes as numbers.
      if (typeof v === 'string') return LONE.test(v) ? ['q', Array.from({ length: v.length }, (_, i) => v.charCodeAt(i))] : v;
      if (typeof v === 'number') return Number.isFinite(v) && !Object.is(v, -0) ? v : ['#', Object.is(v, -0) ? '-0' : String(v)];
      if (v === undefined) return ['u'];
      if (typeof v === 'bigint') return ['n', String(v)];
      if (typeof v !== 'object' || proxies.has(v)) throw fail('DataCloneError', 'This value cannot be copied');
      let id = seen.get(v);
      if (id === undefined) {
        if (v === g || v instanceof EventTarget || (Node && v instanceof Node) || v instanceof Promise || v instanceof WeakMap || v instanceof WeakSet || (Key && v instanceof Key)) {
          throw fail('DataCloneError', 'This object cannot be copied');
        }
        id = nodes.length;
        nodes.push(null);
        seen.set(v, id);
        jobs.push(v);
      }
      return ['r', id];
    };
    const node = (v) => {
      if (Array.isArray(v)) {
        if (v.length > MAX_LENGTH) throw fail('DataCloneError', 'The array is too long to copy');
        const keys = Object.keys(v);
        // Without holes or extra properties the keys are the places.
        if (keys.length === v.length && (!v.length || keys[v.length - 1] === String(v.length - 1))) return ['a', keys.map((k) => enc(v[k]))];
        return ['A', v.length, keys.map((k) => [k, enc(v[k])])];
      }
      if (v instanceof Date) return ['d', Number.isNaN(v.getTime()) ? null : v.getTime()];
      if (v instanceof RegExp) return ['x', v.source, v.flags];
      if (v instanceof Map) {
        const out = [];
        for (const [k, x] of v) out.push([enc(k), enc(x)]);
        return ['m', out];
      }
      if (v instanceof Set) {
        const out = [];
        for (const x of v) out.push(enc(x));
        return ['s', out];
      }
      if (v instanceof ArrayBuffer) return ['b', bytesToText(new Uint8Array(v))];
      if (ArrayBuffer.isView(v)) {
        const name = Object.keys(VIEWS).find((n) => v instanceof VIEWS[n]) || 'Uint8Array';
        return ['t', name, bytesToText(new Uint8Array(v.buffer, v.byteOffset, v.byteLength))];
      }
      // A copy would be an empty file, and would be sent as one.
      if (v.__held) throw fail('DataCloneError', 'The host holds this file: it cannot be copied');
      if (File && v instanceof File) return ['F', v.name, v.type, v.lastModified, v.__t];
      if (Blob && v instanceof Blob) return ['B', v.type, v.__t];
      if (v instanceof Error) return ['e', v.name, v.message];
      if (v instanceof Number || v instanceof String || v instanceof Boolean) return ['w', enc(v.valueOf())];
      return ['o', Object.keys(v).map((k) => [k, enc(v[k])])];
    };
    const root = enc(value);
    // The list grows as it is walked.
    for (let i = 0; i < jobs.length; i++) nodes[i] = node(jobs[i]);
    return [root, nodes];
  }

  const put = (o, k, x) => Object.defineProperty(o, k, { value: x, enumerable: true, writable: true, configurable: true });
  function decode([root, nodes]) {
    const made = new Array(nodes.length);
    const dec = (d) => {
      if (d === null || typeof d !== 'object') return d;
      switch (d[0]) {
        case 'u': return undefined;
        case '#': return Number(d[1]);
        case 'q': return d[1].map((c) => String.fromCharCode(c)).join('');
        case 'n': return BigInt(d[1]);
        default: return made[d[1]];
      }
    };
    // First every object, empty, then what each holds.
    for (let i = 0; i < nodes.length; i++) {
      const d = nodes[i];
      switch (d[0]) {
        case 'a': made[i] = new Array(d[1].length); break;
        case 'A': made[i] = new Array(d[1]); break;
        case 'o': made[i] = {}; break;
        case 'd': made[i] = new Date(d[1] === null ? NaN : d[1]); break;
        case 'x': made[i] = new RegExp(d[1], d[2]); break;
        case 'm': made[i] = new Map(); break;
        case 's': made[i] = new Set(); break;
        case 'b': made[i] = textToBytes(d[1]).buffer; break;
        case 't': { const View = VIEWS[d[1]] || Uint8Array; made[i] = new View(textToBytes(d[2]).buffer); break; }
        case 'F': made[i] = new File([d[4]], d[1], { type: d[2], lastModified: d[3] }); break;
        case 'B': made[i] = new Blob([d[2]], { type: d[1] }); break;
        case 'e': made[i] = new Error(d[2]); made[i].name = d[1]; break;
        case 'w': made[i] = Object(dec(d[1])); break;
        default: made[i] = undefined;
      }
    }
    for (let i = 0; i < nodes.length; i++) {
      const d = nodes[i];
      const o = made[i];
      if (d[0] === 'a') for (let j = 0; j < d[1].length; j++) o[j] = dec(d[1][j]);
      // Defined, not assigned: a stored "__proto__" is a property, never the prototype.
      else if (d[0] === 'A') for (const [k, x] of d[2]) put(o, k, dec(x));
      else if (d[0] === 'o') for (const [k, x] of d[1]) put(o, k, dec(x));
      else if (d[0] === 'm') for (const [k, x] of d[1]) o.set(dec(k), dec(x));
      else if (d[0] === 's') for (const x of d[1]) o.add(dec(x));
    }
    return dec(root);
  }

  const toText = (value) => stringify(encode(value));
  const fromText = (text) => decode(parse(text));

  // ---- the database, when first asked for ----
  // Its names each stand for what the database will put behind them. They stay getters for good: the
  // engine remembers where a property was, and one redefined from a getter to a value reads wrong at
  // a place that has read it before.
  const real = { __proto__: null }; // by name
  // What a page has put under a name itself is left there.
  const install = (name, value) => { if (!(name in real)) real[name] = value; };
  // Taken now, so that reading it late does not build it from what the page has put here since.
  const own = Function.prototype.call.bind(Object.prototype.hasOwnProperty);
  const entries = Object.entries;
  let database = null;
  let loading = false;
  const open = () => {
    // Reading it can run page code (an array's iterator), which may ask again: one database only.
    if (database || loading) return;
    loading = true;
    try {
      database = bridge.database()({ define, own, entries, bridge, install, fail, toText, fromText, stringify, DOMException, Event, EventTarget, Blob });
    } finally {
      loading = false;
    }
  };
  for (const name of ['indexedDB', 'IDBFactory', 'IDBDatabase', 'IDBObjectStore', 'IDBIndex', 'IDBCursor', 'IDBCursorWithValue', 'IDBTransaction', 'IDBRequest', 'IDBOpenDBRequest', 'IDBKeyRange', 'IDBVersionChangeEvent']) {
    const stored = name === 'indexedDB';
    define(g, name, {
      configurable: true,
      enumerable: stored,
      get: () => { if (!(name in real)) open(); return real[name]; },
      set: stored ? undefined : (value) => { real[name] = value; },
    });
  }

  // The same copy the database takes, for pages that ask for it by name.
  g.structuredClone = (v) => decode(encode(v));
  // And as text, for messages between a page and its worker.
  define(g, '__clone', { configurable: true, value: { toText, fromText } });

  // A page that never asked for its database leaves what was stored as it found it.
  const carry = () => {
    for (let i = 0; ; i++) {
      const pair = bridge.read(i);
      if (!pair) return;
      bridge.keep(pair[0], pair[1]);
    }
  };
  const web = api.dumpStorage;
  api.dumpStorage = (kind) => (kind !== 'idb' ? web(kind) : database ? database.dump() : carry());
  api.task = () => {
    api.pending(); // starts the watchers' count again, as every task does
    if (database && database.step()) bridge.due();
  };
})(globalThis);
