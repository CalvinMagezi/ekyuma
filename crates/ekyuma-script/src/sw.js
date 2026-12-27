// The world a service worker runs in: its own runtime, with no document. `worker.rs` sends it
// one event at a time and reads what it answered.
(function (g) {
  'use strict';
  const bridge = g.__hostBridge;
  delete g.__hostBridge;
  const clone = g.__clone;
  delete g.__clone;
  const api = g.__ek;
  const { Request, Response, Headers, Event, DOMException, URL } = g;

  // Code asks `typeof window` or `typeof document` to learn where it is.
  for (const name of ['window', 'document', 'localStorage', 'sessionStorage', 'XMLHttpRequest', 'indexedDB']) {
    Object.defineProperty(g, name, { configurable: true, writable: true, value: undefined });
  }

  class ExtendableEvent extends Event {
    constructor(type, init) { super(type, init); this.__waits = []; }
    waitUntil(p) { this.__waits.push(Promise.resolve(p)); }
  }
  class FetchEvent extends ExtendableEvent {
    constructor(type, init) {
      super(type, init);
      this.request = init.request;
      this.clientId = init.clientId || '';
      this.resultingClientId = init.resultingClientId || '';
      this.preloadResponse = Promise.resolve(undefined);
      this.__answer = null;
      this.__over = false;
    }
    respondWith(p) {
      if (this.__over || this.__answer) throw new DOMException('respondWith was already called or is too late', 'InvalidStateError');
      this.__answer = Promise.resolve(p);
      this.stopImmediatePropagation();
    }
  }

  const client = {
    id: 'page',
    type: 'window',
    frameType: 'top-level',
    visibilityState: 'visible',
    focused: true,
    get url() { return bridge.client(); },
    postMessage(data) { bridge.sw('post', clone.toText(data)); },
    focus() { return Promise.resolve(this); },
    navigate() { return Promise.reject(new TypeError('a worker cannot move the page here')); },
  };
  g.clients = {
    claim() { bridge.sw('claim'); return Promise.resolve(); },
    matchAll() { return Promise.resolve(client.url ? [client] : []); },
    get(id) { return Promise.resolve(id === client.id && client.url ? client : undefined); },
    openWindow() { return Promise.reject(new DOMException('No window can be opened here', 'InvalidAccessError')); },
  };
  g.registration = {
    scope: bridge.scope(),
    active: { scriptURL: bridge.script(), state: 'activated' },
    installing: null,
    waiting: null,
    navigationPreload: { enable: () => Promise.resolve(), disable: () => Promise.resolve(), setHeaderValue: () => Promise.resolve() },
    update: () => Promise.resolve(),
    unregister: () => Promise.resolve(false),
    showNotification: () => Promise.resolve(),
    getNotifications: () => Promise.resolve([]),
    pushManager: { getSubscription: () => Promise.resolve(null), subscribe: () => Promise.reject(new DOMException('Push is not available here', 'NotAllowedError')) },
    addEventListener() {},
    removeEventListener() {},
  };
  g.skipWaiting = () => { bridge.sw('skip'); return Promise.resolve(); };
  g.importScripts = () => { throw new DOMException('importScripts is not supported by this engine', 'NetworkError'); };
  g.ExtendableEvent = ExtendableEvent;
  g.FetchEvent = FetchEvent;
  g.ServiceWorkerGlobalScope = class ServiceWorkerGlobalScope {};
  // The page's names are on the worker too, but it is not a window and should not say so.
  Object.defineProperty(g, Symbol.toStringTag, { value: 'ServiceWorkerGlobalScope', configurable: true });
  g.oninstall = g.onactivate = g.onfetch = g.onmessage = null;

  function dispatch(ev) {
    g.dispatchEvent(ev);
    const handler = g['on' + ev.type];
    if (typeof handler === 'function' && !ev.__stopNow) {
      try { handler.call(g, ev); } catch (e) { bridge.error(String(e && e.message || e)); }
    }
  }
  const why = (e) => String((e && e.message) || e);
  const finish = (...a) => bridge.sw('done', ...a);

  // `install` and `activate`: over when everything given to `waitUntil` is.
  api.swLifecycle = (id, type) => {
    const ev = new ExtendableEvent(type);
    dispatch(ev);
    Promise.all(ev.__waits).then(() => finish(id, 'ok'), (e) => finish(id, 'failed', why(e)));
  };
  api.swFetch = (id, url, method, flat, body, mode, destination, credentials, redirect, cache) => {
    const headers = new Headers();
    for (let i = 0; i + 1 < flat.length; i += 2) headers.append(flat[i], flat[i + 1]);
    const request = new Request(url, { method, headers, body: body === null ? undefined : body });
    request.mode = mode;
    request.credentials = credentials;
    // As in a browser: a navigation passed to `fetch` hands a redirect back instead of following it
    // (its `redirect` is `manual`), so the page is loaded at the address it was sent to.
    request.redirect = redirect;
    request.destination = destination;
    request.cache = cache;
    const navigating = mode === 'navigate';
    const ev = new FetchEvent('fetch', { request, clientId: navigating ? '' : client.id, resultingClientId: navigating ? client.id : '', cancelable: true });
    dispatch(ev);
    ev.__over = true;
    if (!ev.__answer) {
      // A handler that cancelled the request without answering it fails it.
      finish(id, ev.defaultPrevented ? 'failed' : 'network', 'the worker cancelled the request');
      return;
    }
    ev.__answer.then(async (res) => {
      if (!(res instanceof Response)) throw new TypeError('respondWith was given something that is not a Response');
      if (res.type === 'error') throw new TypeError('the worker answered with a network error');
      if (res.bodyUsed) throw new TypeError('the worker answered with a body already used');
      const out = [];
      res.headers.forEach((v, k) => { out.push(k, v); });
      finish(id, 'response', String(res.url || ''), res.status, String(res.statusText || ''), out, await res.text(), res.redirected === true);
    }).catch((e) => finish(id, 'failed', why(e)));
  };
  api.swMessage = (id, data, port) => {
    const ev = new ExtendableEvent('message');
    ev.data = clone.fromText(data);
    ev.source = client;
    ev.origin = new URL(bridge.script()).origin;
    // The page's end of a `MessageChannel`: what is posted here arrives at its other end.
    ev.ports = port ? [{ postMessage: (d) => { bridge.sw('post', clone.toText(d), port); }, start() {}, close() {} }] : [];
    dispatch(ev);
    Promise.all(ev.__waits).then(() => finish(id, 'ok'), (e) => finish(id, 'failed', why(e)));
  };
})(globalThis);
