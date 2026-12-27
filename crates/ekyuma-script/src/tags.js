// What `Object.prototype.toString.call` says of the web's own objects. Libraries tell a Blob, a
// FormData or an element from a plain object by it, and copy whatever says "Object" key by key.
(function (g) {
  'use strict';
  // The names that were there before the DOM was written, which have tags of their own.
  const before = new Set(g.__before);
  delete g.__before;
  const tag = (on, name) => {
    if (on && !Object.prototype.hasOwnProperty.call(on, Symbol.toStringTag)) Object.defineProperty(on, Symbol.toStringTag, { value: name, configurable: true });
  };
  for (const key of Object.getOwnPropertyNames(g)) {
    if (before.has(key) || !/^[A-Z]/.test(key)) continue;
    const made = Object.getOwnPropertyDescriptor(g, key).value;
    // An alias (`Image`, a prefixed name) keeps the name of the class it stands for.
    if (typeof made === 'function' && made.prototype && made.name === key) tag(made.prototype, key);
  }
  tag(g, 'Window');
  tag(g.document, 'HTMLDocument');
  tag(g.navigator, 'Navigator');
  tag(g.location, 'Location');
  tag(g.localStorage, 'Storage');
  tag(g.sessionStorage, 'Storage');
  tag(g.history, 'History');
})(globalThis);
