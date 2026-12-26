// The page's side of service workers. Registering asks the host, which fetches the script and
// runs it apart (`worker.rs`); what comes back arrives through `__ek.workerEvent`.
(function (g) {
  'use strict';
  const bridge = g.__hostBridge;
  delete g.__hostBridge;
  const clone = g.__clone;
  delete g.__clone;
  if (!bridge.cached) return;
  const api = g.__ek;
  const { Event, EventTarget, DOMException, URL } = g;

  const registrations = new Map(); // by scope
  const waiting = new Map(); // host call number to what to do with its answer
  const ports = new Map(); // ports sent to a worker, by number
  let lastPort = 0;
  let controller = null;
  let readyNow;
  const ready = new Promise((yes) => { readyNow = yes; });

  const call = (kind, a, b) => new Promise((yes, no) => { waiting.set(bridge.call(kind, a, b), [yes, no]); });

  class Target extends EventTarget {
    emit(ev) {
      this.dispatchEvent(ev);
      const handler = this['on' + ev.type];
      if (typeof handler === 'function') {
        try { handler.call(this, ev); } catch (e) { bridge.error(String(e && e.message || e)); }
      }
    }
  }
  class ServiceWorker extends Target {
    constructor(scriptURL, scope, state) {
      super();
      this.scriptURL = scriptURL;
      this.state = state || 'activated';
      this.onstatechange = null;
      this.onerror = null;
      this.__scope = scope;
    }
    postMessage(data, transfer) {
      const sent = Array.isArray(transfer) ? transfer : (transfer && transfer.transfer) || [];
      let port = 0;
      if (sent[0] && typeof sent[0].postMessage === 'function' && ports.size < 1000) {
        port = ++lastPort;
        ports.set(port, sent[0]);
      }
      const to = (this.state === 'installed' ? 'w' : 'a') + port + ' ' + this.__scope;
      call('post', clone.toText(data), to).catch(() => {});
    }
    __become(state) {
      if (this.state === state) return;
      this.state = state;
      this.emit(new Event('statechange'));
    }
  }
  class ServiceWorkerRegistration extends Target {
    constructor(scope) {
      super();
      this.scope = scope;
      this.active = null;
      this.installing = null;
      this.waiting = null;
      this.onupdatefound = null;
      this.updateViaCache = 'imports';
      this.navigationPreload = { enable: () => Promise.resolve(), disable: () => Promise.resolve(), setHeaderValue: () => Promise.resolve() };
      this.pushManager = { getSubscription: () => Promise.resolve(null), subscribe: () => Promise.reject(new DOMException('Push is not available here', 'NotAllowedError')), permissionState: () => Promise.resolve('denied') };
    }
    update() {
      return call('update', this.scope).then(() => this);
    }
    unregister() {
      return call('unregister', this.scope).then(() => { registrations.delete(this.scope); return true; });
    }
    showNotification() { return Promise.reject(new TypeError('No notification permission')); }
    getNotifications() { return Promise.resolve([]); }
  }
  function registrationAt(scope) {
    let r = registrations.get(scope);
    if (!r) registrations.set(scope, (r = new ServiceWorkerRegistration(scope)));
    return r;
  }
  function activated(scriptURL, scope) {
    const r = registrationAt(scope);
    if (r.waiting && r.waiting.scriptURL === scriptURL) {
      const next = r.waiting;
      r.waiting = null;
      if (r.active) r.active.__become('redundant');
      r.active = next;
      next.__become('activated');
    } else if (!r.active || r.active.scriptURL !== scriptURL) {
      r.active = new ServiceWorker(scriptURL, scope);
    }
    readyNow(r);
    return r;
  }
  // A newer worker has installed: told the way a browser tells it, so a page can offer a reload.
  function newer(scriptURL, scope) {
    const r = registrationAt(scope);
    const next = new ServiceWorker(scriptURL, scope, 'installing');
    r.installing = next;
    r.emit(new Event('updatefound'));
    r.installing = null;
    r.waiting = next;
    next.__become('installed');
  }

  class ServiceWorkerContainer extends Target {
    constructor() { super(); this.oncontrollerchange = null; this.onmessage = null; this.onmessageerror = null; }
    get controller() { return controller; }
    get ready() { return ready; }
    register(scriptURL, options) {
      let script;
      let scope;
      try {
        script = new URL(String(scriptURL), bridge.base());
        scope = new URL(options && options.scope !== undefined ? String(options.scope) : './', options && options.scope !== undefined ? bridge.base() : script.href);
      } catch (e) { return Promise.reject(new TypeError('The worker address is not valid')); }
      if (options && options.type === 'module') return Promise.reject(new TypeError('Module service workers are not supported by this engine'));
      const origin = new URL(bridge.base()).origin;
      if (script.origin !== origin || scope.origin !== origin) return Promise.reject(new DOMException('A worker and its scope must be of the page’s own origin', 'SecurityError'));
      // The host answers once the worker has installed, after saying what became of it.
      return call('register', script.href, scope.href).then(() => registrationAt(scope.href));
    }
    getRegistration(url) {
      const at = new URL(url === undefined ? '' : String(url), bridge.base()).href;
      let best;
      for (const r of registrations.values()) if (at.startsWith(r.scope) && (!best || r.scope.length > best.scope.length)) best = r;
      return Promise.resolve(best);
    }
    getRegistrations() { return Promise.resolve([...registrations.values()]); }
    startMessages() {}
  }
  const container = new ServiceWorkerContainer();
  g.ServiceWorker = ServiceWorker;
  g.ServiceWorkerRegistration = ServiceWorkerRegistration;
  g.ServiceWorkerContainer = ServiceWorkerContainer;
  g.navigator.serviceWorker = container;

  // What an earlier page of this origin registered, and whether this page is controlled.
  const known = bridge.known();
  for (let i = 0; i + 2 < known.length; i += 3) {
    const r = activated(known[i], known[i + 1]);
    if (known[i + 2]) r.waiting = new ServiceWorker(known[i], known[i + 1], 'installed');
    if (bridge.controller() === known[i + 1]) controller = r.active;
  }

  api.workerAnswer = (id, ok, message) => {
    const w = waiting.get(id);
    waiting.delete(id);
    if (!w) return;
    if (ok) w[0]();
    else if (message.startsWith('SecurityError: ')) w[1](new DOMException(message.slice(15), 'SecurityError'));
    else w[1](new TypeError(message));
  };
  api.workerEvent = (kind, a, b) => {
    if (kind === 'controller') {
      controller = a ? activated(a, b).active : null;
      container.emit(new Event('controllerchange'));
    } else if (kind === 'waiting') {
      newer(a, b);
    } else if (kind === 'activated') {
      activated(a, b);
    } else if (kind === 'port') {
      const port = ports.get(b);
      if (port) port.postMessage(clone.fromText(a));
    } else if (kind === 'message') {
      const ev = new Event('message');
      ev.data = clone.fromText(a);
      ev.origin = new URL(bridge.base()).origin;
      ev.source = controller;
      ev.ports = [];
      container.emit(ev);
    }
  };
})(globalThis);
