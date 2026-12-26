// The Cache API over the host's store (`cache.rs`), the same for a page and its service worker.
(function (g) {
  'use strict';
  const bridge = g.__hostBridge;
  if (!bridge.cached) return; // not a secure context: a browser has no `caches` there either
  const host = bridge.cache;
  const { Request, Response, Headers, DOMException, URL } = g;

  const flat = (headers) => {
    const out = [];
    headers.forEach((v, k) => { out.push(k, v); });
    return out;
  };
  const headersOf = (list) => {
    const h = new Headers();
    for (let i = 0; i + 1 < list.length; i += 2) h.append(list[i], list[i + 1]);
    return h;
  };
  const toRequest = (input) => (input instanceof Request ? input : new Request(input));
  const bare = (url, ignoreSearch) => {
    const u = url.split('#')[0];
    return ignoreSearch ? u.split('?')[0] : u;
  };

  // Where in cache `name` the entries that answer `request` are.
  function places(name, request, options) {
    const o = options || {};
    const rows = host('index', name);
    const out = [];
    if (request !== undefined && request.method !== 'GET' && !o.ignoreMethod) return out;
    const wanted = request === undefined ? null : bare(request.url, o.ignoreSearch);
    for (let i = 0; i < rows.length; i++) {
      const [url, , requestHeaders, vary] = rows[i];
      if (wanted !== null) {
        if (bare(url, o.ignoreSearch) !== wanted) continue;
        if (vary && !o.ignoreVary) {
          const stored = headersOf(requestHeaders);
          const same = vary.split(',').map((x) => x.trim()).filter(Boolean).every((h) => h !== '*' && stored.get(h) === request.headers.get(h));
          if (!same) continue;
        }
      }
      out.push(i);
    }
    return out;
  }
  function response(row) {
    const [, , , status, statusText, headers, body, url, redirected] = row;
    const r = new Response(body, { status, statusText, headers: headersOf(headers) });
    r.url = url;
    r.redirected = redirected;
    r.type = status === 0 ? 'opaque' : url ? 'basic' : 'default';
    return r;
  }
  const quota = (f) => {
    try { return f(); } catch (e) {
      if (String(e && e.message).startsWith('QuotaExceededError')) throw new DOMException('The cache is full', 'QuotaExceededError');
      throw e;
    }
  };

  function checkStorable(request) {
    if (request.method !== 'GET') throw new TypeError('Only a GET request can be cached');
    if (!/^https?:/.test(request.url)) throw new TypeError('Only an http or https address can be cached');
  }
  function store(name, request, res, body) {
    for (const i of places(name, request).reverse()) host('remove', name, i);
    quota(() => host('put', name, request.url.split('#')[0], request.method, flat(request.headers), res.status, String(res.statusText || ''), flat(res.headers), body, String(res.url || ''), res.redirected === true));
  }

  class Cache {
    #name;
    constructor(name) { this.#name = name; }
    async match(input, options) {
      const [i] = places(this.#name, toRequest(input), options);
      return i === undefined ? undefined : response(host('get', this.#name, i));
    }
    async matchAll(input, options) {
      const request = input === undefined ? undefined : toRequest(input);
      return places(this.#name, request, options).map((i) => response(host('get', this.#name, i)));
    }
    async keys(input, options) {
      const request = input === undefined ? undefined : toRequest(input);
      const rows = host('index', this.#name);
      return places(this.#name, request, options).map((i) => new Request(rows[i][0], { method: rows[i][1], headers: headersOf(rows[i][2]) }));
    }
    async put(input, res) {
      const request = toRequest(input);
      checkStorable(request);
      if (!(res instanceof Response)) throw new TypeError('put takes a Response');
      if (res.status === 206) throw new TypeError('A partial response cannot be cached');
      if (String(res.headers.get('vary')).split(',').some((v) => v.trim() === '*')) throw new TypeError('A response that varies on everything cannot be cached');
      if (res.bodyUsed) throw new TypeError('The response body was already used');
      store(this.#name, request, res, await res.text());
    }
    async add(input) { return this.addAll([input]); }
    async addAll(inputs) {
      const requests = Array.from(inputs, toRequest);
      requests.forEach(checkStorable);
      // All of them or none: every response is had before any is kept.
      const got = await Promise.all(requests.map(async (request) => {
        const res = await g.fetch(request);
        if (!res.ok) throw new TypeError('A request to cache failed with status ' + res.status);
        return [request, res, await res.text()];
      }));
      for (const [request, res, body] of got) store(this.#name, request, res, body);
    }
    async delete(input, options) {
      const found = places(this.#name, toRequest(input), options);
      for (const i of found.slice().reverse()) host('remove', this.#name, i);
      return found.length > 0;
    }
  }

  class CacheStorage {
    async open(name) { quota(() => host('open', String(name))); return new Cache(String(name)); }
    async has(name) { return host('has', String(name)); }
    async delete(name) { return host('delete', String(name)); }
    async keys() { return host('names'); }
    async match(input, options) {
      const only = options && options.cacheName;
      const request = toRequest(input);
      for (const name of only === undefined ? host('names') : [String(only)]) {
        const [i] = places(name, request, options);
        if (i !== undefined) return response(host('get', name, i));
      }
      return undefined;
    }
  }

  g.Cache = Cache;
  g.CacheStorage = CacheStorage;
  Object.defineProperty(g, 'caches', { configurable: true, enumerable: true, value: new CacheStorage() });
})(globalThis);
