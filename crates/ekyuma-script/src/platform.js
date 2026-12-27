// Web Crypto, Web Locks, broadcast channels and `self.origin`. Sign-in libraries stand on the first
// two, and on the third to tell the app's other parts that someone signed in. Keys are held here;
// the arithmetic is in `crypto.rs`. Random bytes come from the run's seed, so a run repeats.
(function (g) {
  'use strict';
  const bridge = g.__cryptoBridge;
  delete g.__cryptoBridge;
  const native = (...a) => { try { return bridge(...a); } catch (e) { throw new g.DOMException(e.message, 'OperationError'); } };
  // The run's own seeded numbers, whatever the page later puts in their place.
  const rand = Math.random;
  const global = (name, value) => Object.defineProperty(g, name, { value, writable: true, configurable: true });
  const error = (name, message) => new g.DOMException(message, name);
  const unsupported = (what) => error('NotSupportedError', what + ' is not offered by this engine');

  Object.defineProperty(g, 'origin', {
    configurable: true,
    get: () => g.location.origin,
    set(v) { Object.defineProperty(g, 'origin', { value: v, writable: true, configurable: true, enumerable: true }); },
  });

  // ---- random values
  const INTEGERS = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, BigInt64Array, BigUint64Array];
  const random = (length) => { const out = new Uint8Array(length); for (let i = 0; i < length; i++) out[i] = Math.floor(rand() * 256); return out; };
  class Crypto {
    getRandomValues(a) {
      if (!INTEGERS.some((type) => a instanceof type)) throw error('TypeMismatchError', 'Only whole-number arrays can be filled');
      if (a.byteLength > 65536) throw error('QuotaExceededError', 'At most 65536 bytes at once');
      new Uint8Array(a.buffer, a.byteOffset, a.byteLength).set(random(a.byteLength));
      return a;
    }
    randomUUID() {
      const b = random(16);
      b[6] = (b[6] & 0x0f) | 0x40;
      b[8] = (b[8] & 0x3f) | 0x80;
      const h = Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
      return h.slice(0, 8) + '-' + h.slice(8, 12) + '-' + h.slice(12, 16) + '-' + h.slice(16, 20) + '-' + h.slice(20);
    }
  }
  const crypto = new Crypto();
  global('Crypto', Crypto);
  global('crypto', crypto);

  // ---- keys
  // What a key holds, and what it may be used for, is kept beside it. The checks read this copy, so
  // writing to a key's own properties changes nothing. The map's methods are taken now, so that a
  // page which replaces them later is not handed what is inside.
  const material = new WeakMap();
  const call = Function.prototype.call;
  const look = call.bind(WeakMap.prototype.get);
  const put = call.bind(WeakMap.prototype.set);
  const isKey = call.bind(WeakMap.prototype.has, material);
  class CryptoKey {
    constructor() { throw new TypeError('Illegal constructor'); }
  }
  const makeKey = (type, extractable, algorithm, usages, data) => {
    const key = Object.create(CryptoKey.prototype);
    for (const [name, value] of [['type', type], ['extractable', !!extractable], ['algorithm', algorithm], ['usages', usages]]) Object.defineProperty(key, name, { value, enumerable: true });
    put(material, key, { data, type, extractable: !!extractable, name: algorithm.name, hash: algorithm.hash && algorithm.hash.name, curve: algorithm.namedCurve, usages: Array.from(usages) });
    return key;
  };

  const HASHES = ['SHA-1', 'SHA-256', 'SHA-384', 'SHA-512'];
  const BLOCK = { 'SHA-1': 512, 'SHA-256': 512, 'SHA-384': 1024, 'SHA-512': 1024 };
  const NAMES = ['HMAC', 'PBKDF2', 'ECDSA', 'RSASSA-PKCS1-v1_5', 'RSA-PSS', ...HASHES];
  const named = (algorithm) => {
    const given = typeof algorithm === 'string' ? { name: algorithm } : Object.assign({}, algorithm, { name: algorithm && algorithm.name, hash: algorithm && algorithm.hash, namedCurve: algorithm && algorithm.namedCurve });
    if (typeof given.name !== 'string') throw new TypeError('an algorithm needs a name');
    const name = NAMES.find((n) => n.toLowerCase() === given.name.toLowerCase());
    if (!name) throw unsupported(given.name);
    given.name = name;
    return given;
  };
  const hashOf = (algorithm) => {
    const name = named(algorithm).name;
    if (!HASHES.includes(name)) throw unsupported(name + ' as a hash');
    return name;
  };
  // A copy, so that what the page writes afterwards changes nothing.
  const bytes = (data) => {
    if (ArrayBuffer.isView(data)) return data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength);
    if (data instanceof ArrayBuffer) return data.slice(0);
    throw new TypeError('expected an ArrayBuffer or a view of one');
  };
  const fromBase64Url = (s) => {
    if (typeof s !== 'string' || !/^[A-Za-z0-9_-]*={0,2}$/.test(s)) throw error('DataError', 'The key is not base64url');
    return Uint8Array.from(g.atob(s.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0)).buffer;
  };
  const toBase64Url = (buffer) => g.btoa(String.fromCharCode(...new Uint8Array(buffer))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  const allow = (usages, allowed) => {
    const list = Array.from(usages || []);
    if (list.some((u) => !allowed.includes(u))) throw error('SyntaxError', 'A usage this key cannot have');
    return list;
  };
  const use = (key, algorithm, usage) => {
    if (!isKey(key)) throw new TypeError('that is not a CryptoKey');
    const held = look(material, key);
    if (held.name !== algorithm.name) throw error('InvalidAccessError', 'The key is for another algorithm');
    if (!held.usages.includes(usage)) throw error('InvalidAccessError', 'The key cannot be used to ' + usage);
    return held;
  };
  const scheme = (held, algorithm) => {
    const hash = held.hash;
    if (held.name === 'RSA-PSS') {
      if (algorithm.saltLength !== Number(hash.slice(4)) / 8) throw unsupported('A salt that is not as long as the hash');
      return 'PSS ' + hash;
    }
    return 'PKCS1 ' + hash;
  };

  const importHmac = (data, algorithm, extractable, usages) => {
    const hash = hashOf(algorithm.hash);
    if (!data.byteLength) throw error('DataError', 'An HMAC key cannot be empty');
    if (!usages || !Array.from(usages).length) throw error('SyntaxError', 'A secret key needs a usage');
    return makeKey('secret', extractable, { name: 'HMAC', hash: { name: hash }, length: data.byteLength * 8 }, allow(usages, ['sign', 'verify']), data);
  };
  const importPoint = (point, algorithm, extractable, usages) => {
    const curve = algorithm.namedCurve;
    const size = curve === 'P-256' ? 32 : curve === 'P-384' ? 48 : 0;
    if (!size) throw unsupported('The curve ' + curve);
    if (point.byteLength !== 1 + 2 * size || new Uint8Array(point)[0] !== 4) throw error('DataError', 'Not a point of ' + curve);
    return makeKey('public', extractable, { name: 'ECDSA', namedCurve: curve }, allow(usages, ['verify']), point);
  };

  const jwkImport = (jwk, algorithm, extractable, usages) => {
    if (!jwk || typeof jwk !== 'object') throw new TypeError('expected a JSON web key');
    if (extractable && jwk.ext === false) throw error('DataError', 'The key may not be exported');
    if (algorithm.name === 'HMAC') {
      if (jwk.kty !== 'oct') throw error('DataError', 'Not a secret key');
      return importHmac(fromBase64Url(jwk.k), algorithm, extractable, usages);
    }
    if (jwk.d !== undefined) throw unsupported('A private key');
    if (algorithm.name === 'ECDSA') {
      if (jwk.kty !== 'EC' || jwk.crv !== algorithm.namedCurve) throw error('DataError', 'Not a key of that curve');
      const x = new Uint8Array(fromBase64Url(jwk.x));
      const y = new Uint8Array(fromBase64Url(jwk.y));
      const point = new Uint8Array(1 + x.length + y.length);
      point[0] = 4; point.set(x, 1); point.set(y, 1 + x.length);
      return importPoint(point.buffer, algorithm, extractable, usages);
    }
    if (algorithm.name === 'RSASSA-PKCS1-v1_5' || algorithm.name === 'RSA-PSS') {
      if (jwk.kty !== 'RSA') throw error('DataError', 'Not an RSA key');
      const n = fromBase64Url(jwk.n);
      const e = fromBase64Url(jwk.e);
      const hash = hashOf(algorithm.hash);
      return makeKey('public', extractable, { name: algorithm.name, hash: { name: hash }, modulusLength: n.byteLength * 8, publicExponent: new Uint8Array(e.slice(0)) }, allow(usages, ['verify']), { n, e });
    }
    throw unsupported('Importing that key');
  };

  // Every method answers with a promise, and refuses through it.
  const later = (work) => new Promise((resolve, reject) => { try { resolve(work()); } catch (e) { reject(e); } });
  class SubtleCrypto {
    digest(algorithm, data) { return later(() => native('digest', hashOf(algorithm), bytes(data))); }
    importKey(format, data, algorithm, extractable, usages) {
      return later(() => {
        const a = named(algorithm);
        if (format === 'jwk') return jwkImport(data, a, extractable, usages);
        if (format !== 'raw') throw unsupported('The key format ' + format);
        const raw = bytes(data);
        if (a.name === 'HMAC') return importHmac(raw, a, extractable, usages);
        if (a.name === 'PBKDF2') {
          if (extractable) throw error('SyntaxError', 'A password cannot be exported');
          return makeKey('secret', false, { name: 'PBKDF2' }, allow(usages, ['deriveBits', 'deriveKey']), raw);
        }
        if (a.name === 'ECDSA') return importPoint(raw, a, extractable, usages);
        throw unsupported('Importing a raw ' + a.name + ' key');
      });
    }
    exportKey(format, key) {
      return later(() => {
        if (!isKey(key)) throw new TypeError('that is not a CryptoKey');
        const held = look(material, key);
        if (!held.extractable) throw error('InvalidAccessError', 'The key is not extractable');
        const { data, name } = held;
        if (format === 'raw' && (name === 'HMAC' || name === 'ECDSA')) return data.slice(0);
        if (format !== 'jwk') throw unsupported('The key format ' + format);
        const base = { ext: true, key_ops: held.usages.slice() };
        if (name === 'HMAC') return Object.assign(base, { kty: 'oct', k: toBase64Url(data), alg: 'HS' + (held.hash === 'SHA-1' ? '1' : held.hash.slice(4)) });
        if (name === 'ECDSA') {
          const half = (data.byteLength - 1) / 2;
          return Object.assign(base, { kty: 'EC', crv: held.curve, x: toBase64Url(data.slice(1, 1 + half)), y: toBase64Url(data.slice(1 + half)) });
        }
        return Object.assign(base, { kty: 'RSA', n: toBase64Url(data.n), e: toBase64Url(data.e) });
      });
    }
    generateKey(algorithm, extractable, usages) {
      return later(() => {
        const a = named(algorithm);
        if (a.name !== 'HMAC') throw unsupported('Making a ' + a.name + ' key');
        const hash = hashOf(a.hash);
        const bits = a.length === undefined ? BLOCK[hash] : Number(a.length);
        if (!(bits > 0) || bits % 8 || bits > 8192) throw unsupported('A key of that length');
        return importHmac(random(bits / 8).buffer, a, extractable, usages);
      });
    }
    sign(algorithm, key, data) {
      return later(() => {
        const a = named(algorithm);
        if (a.name !== 'HMAC') throw unsupported('Signing with ' + a.name);
        const held = use(key, a, 'sign');
        return native('sign', held.hash, held.data, bytes(data));
      });
    }
    verify(algorithm, key, signature, data) {
      return later(() => {
        const a = named(algorithm);
        const held = use(key, a, 'verify');
        const sig = bytes(signature);
        if (a.name === 'HMAC') return native('verify', held.hash, held.data, bytes(data), sig);
        if (a.name === 'ECDSA') return native('ecdsa', held.curve + ' ' + hashOf(a.hash), held.data, sig, bytes(data));
        return native('rsa', scheme(held, a), held.data.n, held.data.e, sig, bytes(data));
      });
    }
    deriveBits(algorithm, key, length) {
      return later(() => derive(algorithm, key, length, 'deriveBits'));
    }
    deriveKey(algorithm, key, wanted, extractable, usages) {
      return later(() => {
        const a = named(wanted);
        if (a.name !== 'HMAC') throw unsupported('Deriving a ' + a.name + ' key');
        const hash = hashOf(a.hash);
        const bits = derive(algorithm, key, a.length === undefined ? BLOCK[hash] : a.length, 'deriveKey');
        return importHmac(bits, a, extractable, usages);
      });
    }
    encrypt() { return later(() => { throw unsupported('Encryption'); }); }
    decrypt() { return later(() => { throw unsupported('Decryption'); }); }
    wrapKey() { return later(() => { throw unsupported('Wrapping a key'); }); }
    unwrapKey() { return later(() => { throw unsupported('Unwrapping a key'); }); }
  }
  const derive = (algorithm, key, length, usage) => {
    const a = named(algorithm);
    if (a.name !== 'PBKDF2') throw unsupported('Deriving with ' + a.name);
    const password = use(key, a, usage).data;
    if (typeof length !== 'number' || !(length >= 0) || length % 8) throw error('OperationError', 'The length must be a whole number of bytes');
    const rounds = Number(a.iterations);
    if (!(rounds >= 1)) throw error('OperationError', 'iterations must be at least 1');
    return native('pbkdf2', hashOf(a.hash), password, bytes(a.salt), rounds, length / 8);
  };
  global('CryptoKey', CryptoKey);
  global('SubtleCrypto', SubtleCrypto);
  // As in a browser, only a secure page is given `subtle` and the locks.
  const at = g.location;
  const secure = at.protocol === 'https:' || (at.protocol === 'http:' && (['localhost', '127.0.0.1', '[::1]'].includes(at.hostname) || at.hostname.endsWith('.localhost')));
  if (secure) {
    Object.defineProperty(crypto, 'subtle', { value: new SubtleCrypto(), enumerable: true });
  }

  // ---- broadcast channels: the other channels of the same name in this page hear a message.
  class MessageEvent extends g.Event {
    constructor(type, init) {
      super(type, init);
      const given = init || {};
      for (const [name, usual] of [['data', null], ['origin', ''], ['lastEventId', ''], ['source', null], ['ports', []]]) this[name] = given[name] === undefined ? usual : given[name];
    }
  }
  global('MessageEvent', MessageEvent);
  const channels = new Map();
  global('BroadcastChannel', class BroadcastChannel extends g.EventTarget {
    #closed = false;
    #handler = null;
    #listener = (e) => { if (typeof this.#handler === 'function') this.#handler.call(this, e); };
    constructor(name) {
      super();
      if (name === undefined) throw new TypeError('a channel needs a name');
      Object.defineProperty(this, 'name', { value: String(name), enumerable: true });
      this.onmessageerror = null;
      if (!channels.has(this.name)) channels.set(this.name, new Set());
      channels.get(this.name).add(this);
    }
    get onmessage() { return this.#handler; }
    // Takes its place among the listeners when first set, as in a browser.
    set onmessage(handler) {
      if (this.#handler === null) this.addEventListener('message', this.#listener);
      this.#handler = typeof handler === 'function' ? handler : null;
      if (this.#handler === null) this.removeEventListener('message', this.#listener);
    }
    postMessage(data) {
      if (this.#closed) throw error('InvalidStateError', 'The channel is closed');
      // Refused even when nobody is listening, and copied now so that a later change is not seen.
      const first = g.structuredClone(data);
      const others = Array.from(channels.get(this.name)).filter((c) => c !== this);
      const copies = others.map((_, i) => (i ? g.structuredClone(first) : first));
      others.forEach((other, i) => g.setTimeout(() => other.__hear(copies[i]), 0));
    }
    __hear(data) {
      if (!this.#closed) this.dispatchEvent(new MessageEvent('message', { data, origin: g.location.origin }));
    }
    close() {
      this.#closed = true;
      const same = channels.get(this.name);
      if (same) { same.delete(this); if (!same.size) channels.delete(this.name); }
    }
  });

  // ---- web locks, within this page: for each name, those holding it and those in line.
  const names = new Map();
  const lockOf = (name) => {
    if (!names.has(name)) names.set(name, { held: new Set(), waiting: [], at: 0 });
    return names.get(name);
  };
  const free = (lock, mode) => !lock.held.size || (mode === 'shared' && lock.held.values().next().value.mode === 'shared');
  const queued = (lock) => lock.waiting.length - lock.at;
  const grant = (request) => {
    lockOf(request.name).held.add(request);
    g.queueMicrotask(() => {
      let result;
      try { result = Promise.resolve(request.callback(Object.freeze({ name: request.name, mode: request.mode }))); } catch (e) { result = Promise.reject(e); }
      result.then((v) => { release(request); request.resolve(v); }, (e) => { release(request); request.reject(e); });
    });
  };
  // Those first in line go first: nothing passes one that is still waiting. The line is read from
  // `at`, and cut when most of it has been read, so that a long one stays quick.
  const serve = (name) => {
    const lock = names.get(name);
    if (!lock) return;
    while (queued(lock) && free(lock, lock.waiting[lock.at].mode)) {
      const request = lock.waiting[lock.at++];
      request.settle();
      grant(request);
    }
    if (lock.at > 64 && lock.at * 2 > lock.waiting.length) { lock.waiting.splice(0, lock.at); lock.at = 0; }
    if (!lock.held.size && !queued(lock)) names.delete(name);
  };
  const release = (request) => {
    const lock = names.get(request.name);
    if (lock && lock.held.delete(request)) serve(request.name);
  };
  class LockManager {
    request(name, options, callback) {
      if (typeof options === 'function') { callback = options; options = {}; }
      options = options || {};
      return new Promise((resolve, reject) => {
        name = String(name);
        if (typeof callback !== 'function') throw new TypeError('a lock needs a callback');
        const mode = options.mode === undefined ? 'exclusive' : options.mode;
        if (mode !== 'exclusive' && mode !== 'shared') throw new TypeError('no such lock mode');
        if (name.startsWith('-') || (options.steal && (mode !== 'exclusive' || options.ifAvailable)) || (options.signal && (options.steal || options.ifAvailable))) throw error('NotSupportedError', 'Those lock options do not go together');
        const request = { name, mode, callback, resolve, reject, settle() {} };
        if (options.signal) {
          const signal = options.signal;
          if (signal.aborted) throw signal.reason;
          const over = () => {
            const lock = names.get(name);
            const i = lock ? lock.waiting.indexOf(request, lock.at) : -1;
            if (i < 0) return;
            lock.waiting.splice(i, 1);
            reject(signal.reason);
            serve(name);
          };
          signal.addEventListener('abort', over, { once: true });
          request.settle = () => signal.removeEventListener('abort', over);
        }
        if (options.steal) {
          const lock = lockOf(name);
          for (const other of lock.held) other.reject(error('AbortError', 'The lock was taken'));
          lock.held.clear();
          grant(request);
          return;
        }
        const lock = lockOf(name);
        if (options.ifAvailable && (!free(lock, mode) || queued(lock))) {
          g.queueMicrotask(() => { try { resolve(callback(null)); } catch (e) { reject(e); } });
          return;
        }
        lock.waiting.push(request);
        serve(name);
      });
    }
    query() {
      const told = (list) => list.map((l) => ({ name: l.name, mode: l.mode, clientId: 'ekyuma' }));
      const all = Array.from(names.values());
      return Promise.resolve({ held: told(all.flatMap((l) => Array.from(l.held))), pending: told(all.flatMap((l) => l.waiting.slice(l.at))) });
    }
  }
  global('LockManager', LockManager);
  // A service worker's world has no navigator of the page's kind, or has one.
  if (g.navigator && secure) g.navigator.locks = new LockManager();
})(globalThis);
