// Web streams, as far as pages use them: a response's body read in pieces, and the pipelines that
// frameworks build to hand a rendered page from the server's text to what draws it. Byte streams
// read into the caller's buffer (`byob`) are not offered.
(function (g) {
  'use strict';
  const global = (name, value) => Object.defineProperty(g, name, { value, writable: true, configurable: true });
  const hidden = (o, name, value) => Object.defineProperty(o, name, { value, writable: true });
  // A promise settled from outside. Nobody need be listening when it fails.
  const later = () => {
    let resolve;
    let reject;
    const promise = new Promise((a, b) => { resolve = a; reject = b; });
    promise.catch(() => {});
    return { promise, resolve, reject };
  };
  const call = (object, name, ...args) => {
    try { return Promise.resolve(object && object[name] ? object[name](...args) : undefined); } catch (e) { return Promise.reject(e); }
  };
  const bytes = (chunk) => (chunk && chunk.byteLength !== undefined ? chunk.byteLength : 0);
  const measure = (strategy, chunk) => (strategy && strategy.size ? strategy.size(chunk) : 1);

  // ---- reading
  const finish = (s) => {
    s.__state = 'closed';
    for (const read of s.__reads.splice(0)) read.resolve({ value: undefined, done: true });
    if (s.__reader) s.__reader.__closed.resolve(undefined);
  };
  const fail = (s, reason) => {
    if (s.__state !== 'readable') return;
    s.__state = 'errored';
    s.__error = reason;
    s.__queue = [];
    s.__size = 0;
    for (const read of s.__reads.splice(0)) read.reject(reason);
    if (s.__reader) s.__reader.__closed.reject(reason);
  };
  const desired = (s) => (s.__state === 'errored' ? null : s.__state === 'closed' ? 0 : s.__water - s.__size);
  const pull = (s) => {
    if (!s.__started || s.__state !== 'readable' || s.__closing || !(s.__reads.length || desired(s) > 0)) return;
    if (s.__pulling) { s.__again = true; return; }
    if (!s.__source || !s.__source.pull) return;
    s.__pulling = true;
    call(s.__source, 'pull', s.__controller).then(() => {
      s.__pulling = false;
      if (s.__again) { s.__again = false; pull(s); }
    }, (e) => fail(s, e));
  };
  class ReadableStreamDefaultController {
    constructor(stream) { hidden(this, '__stream', stream); }
    get desiredSize() { return desired(this.__stream); }
    enqueue(chunk) {
      const s = this.__stream;
      if (s.__state !== 'readable' || s.__closing) throw new TypeError('The stream is not open for more');
      if (s.__reads.length) s.__reads.shift().resolve({ value: chunk, done: false });
      else { const size = measure(s.__strategy, chunk); s.__queue.push([chunk, size]); s.__size += size; }
      pull(s);
    }
    close() {
      const s = this.__stream;
      if (s.__state !== 'readable' || s.__closing) throw new TypeError('The stream is not open');
      s.__closing = true;
      if (!s.__queue.length) finish(s);
    }
    error(reason) { fail(this.__stream, reason); }
  }
  const read = (s) => {
    s.__disturbed = true;
    if (s.__state === 'errored') return Promise.reject(s.__error);
    if (s.__queue.length) {
      const [value, size] = s.__queue.shift();
      s.__size -= size;
      if (s.__closing && !s.__queue.length) finish(s); else pull(s);
      return Promise.resolve({ value, done: false });
    }
    if (s.__state === 'closed') return Promise.resolve({ value: undefined, done: true });
    const waiting = later();
    s.__reads.push(waiting);
    pull(s);
    return waiting.promise;
  };
  const cancel = (s, reason) => {
    s.__disturbed = true;
    if (s.__state === 'errored') return Promise.reject(s.__error);
    if (s.__state === 'closed') return Promise.resolve(undefined);
    s.__queue = [];
    s.__size = 0;
    finish(s);
    return call(s.__source, 'cancel', reason).then(() => undefined);
  };
  class ReadableStreamDefaultReader {
    constructor(stream) {
      if (stream.__reader) throw new TypeError('The stream already has a reader');
      hidden(this, '__stream', stream);
      hidden(this, '__closed', later());
      stream.__reader = this;
      if (stream.__state === 'closed') this.__closed.resolve(undefined);
      if (stream.__state === 'errored') this.__closed.reject(stream.__error);
    }
    get closed() { return this.__closed.promise; }
    read() { return this.__stream ? read(this.__stream) : Promise.reject(new TypeError('The reader was released')); }
    cancel(reason) { return this.__stream ? cancel(this.__stream, reason) : Promise.reject(new TypeError('The reader was released')); }
    releaseLock() {
      const s = this.__stream;
      if (!s) return;
      const gone = new TypeError('The reader was released');
      for (const waiting of s.__reads.splice(0)) waiting.reject(gone);
      this.__closed.reject(gone);
      s.__reader = null;
      this.__stream = null;
    }
  }
  class ReadableStream {
    constructor(source, strategy) {
      const src = source || {};
      for (const [name, value] of Object.entries({
        __source: src, __strategy: strategy || null, __queue: [], __size: 0, __reads: [], __state: 'readable', __error: undefined,
        __reader: null, __started: false, __closing: false, __pulling: false, __again: false, __disturbed: false,
        __water: strategy && strategy.highWaterMark !== undefined ? +strategy.highWaterMark : src.type === 'bytes' ? 0 : 1,
      })) hidden(this, name, value);
      if (src.type === 'bytes') this.__strategy = { size: bytes };
      const controller = new ReadableStreamDefaultController(this);
      hidden(this, '__controller', controller);
      const start = src.start ? src.start(controller) : undefined;
      Promise.resolve(start).then(() => { this.__started = true; pull(this); }, (e) => fail(this, e));
    }
    get locked() { return this.__reader !== null; }
    getReader(options) {
      if (options && options.mode === 'byob') throw new TypeError('A byob reader is not available');
      return new ReadableStreamDefaultReader(this);
    }
    cancel(reason) { return this.locked ? Promise.reject(new TypeError('The stream is locked')) : cancel(this, reason); }
    tee() {
      const reader = this.getReader();
      const ends = [];
      let reading = false;
      const branch = () => new ReadableStream({
        start(c) { ends.push(c); },
        pull() {
          if (reading) return undefined;
          reading = true;
          return reader.read().then(({ value, done }) => {
            reading = false;
            for (const end of ends) {
              try { if (done) end.close(); else end.enqueue(value); } catch (_e) { /* that branch was cancelled */ }
            }
          }, (e) => { for (const end of ends) end.error(e); });
        },
      });
      return [branch(), branch()];
    }
    pipeTo(destination, options) {
      const o = options || {};
      if (this.locked || destination.locked) return Promise.reject(new TypeError('The stream is locked'));
      const reader = this.getReader();
      const writer = destination.getWriter();
      const done = () => { reader.releaseLock(); writer.releaseLock(); };
      const step = () => reader.read().then(
        ({ value, done: end }) => {
          if (end) return o.preventClose ? undefined : writer.close();
          return writer.write(value).then(step, (e) => (o.preventCancel ? Promise.resolve() : reader.cancel(e)).then(() => { throw e; }));
        },
        (e) => (o.preventAbort ? Promise.resolve() : writer.abort(e)).then(() => { throw e; }),
      );
      return step().then(done, (e) => { done(); throw e; });
    }
    pipeThrough(pair, options) {
      this.pipeTo(pair.writable, options).catch(() => {});
      return pair.readable;
    }
    values(options) {
      const reader = this.getReader();
      return {
        next: () => reader.read().then((r) => { if (r.done) reader.releaseLock(); return r; }),
        return: (value) => {
          const stopped = options && options.preventCancel ? Promise.resolve() : reader.cancel(value);
          reader.releaseLock();
          return stopped.then(() => ({ done: true, value }));
        },
        [Symbol.asyncIterator]() { return this; },
      };
    }
    static from(items) {
      const it = items[Symbol.asyncIterator] ? items[Symbol.asyncIterator]() : items[Symbol.iterator]();
      return new ReadableStream({
        pull: (c) => Promise.resolve(it.next()).then(({ value, done }) => (done ? c.close() : Promise.resolve(value).then((v) => c.enqueue(v)))),
        cancel: (reason) => (it.return ? it.return(reason) : undefined),
      }, { highWaterMark: 0 });
    }
  }
  ReadableStream.prototype[Symbol.asyncIterator] = ReadableStream.prototype.values;

  // ---- writing. Each piece waits for the one before it; no backpressure is held against a writer.
  const broke = (s, reason) => {
    if (s.__state === 'errored' || s.__state === 'closed') return;
    s.__state = 'errored';
    s.__error = reason;
    if (s.__writer) s.__writer.__closed.reject(reason);
  };
  const queue = (s, work) => {
    const next = s.__tail.then(() => (s.__state === 'errored' ? Promise.reject(s.__error) : work()));
    s.__tail = next.catch((e) => broke(s, e));
    return next;
  };
  const write = (s, chunk) => {
    if (s.__state !== 'writable') return Promise.reject(s.__error || new TypeError('The stream is closed'));
    return queue(s, () => call(s.__sink, 'write', chunk, s.__controller));
  };
  const close = (s) => {
    if (s.__state !== 'writable') return Promise.reject(s.__error || new TypeError('The stream is closed'));
    s.__state = 'closing';
    return queue(s, () => call(s.__sink, 'close').then(() => {
      s.__state = 'closed';
      if (s.__writer) s.__writer.__closed.resolve(undefined);
    }));
  };
  const abort = (s, reason) => {
    if (s.__state === 'closed' || s.__state === 'errored') return Promise.resolve(undefined);
    broke(s, reason === undefined ? new g.DOMException('The stream was aborted', 'AbortError') : reason);
    return call(s.__sink, 'abort', reason).then(() => undefined);
  };
  class WritableStreamDefaultWriter {
    constructor(stream) {
      if (stream.__writer) throw new TypeError('The stream already has a writer');
      hidden(this, '__stream', stream);
      hidden(this, '__closed', later());
      stream.__writer = this;
      if (stream.__state === 'closed') this.__closed.resolve(undefined);
      if (stream.__state === 'errored') this.__closed.reject(stream.__error);
    }
    get closed() { return this.__closed.promise; }
    get ready() { const s = this.__stream; return s && s.__state === 'errored' ? Promise.reject(s.__error) : s ? s.__begun : Promise.reject(new TypeError('The writer was released')); }
    get desiredSize() { const s = this.__stream; return !s || s.__state === 'errored' ? null : s.__state === 'closed' ? 0 : 1; }
    write(chunk) { return this.__stream ? write(this.__stream, chunk) : Promise.reject(new TypeError('The writer was released')); }
    close() { return this.__stream ? close(this.__stream) : Promise.reject(new TypeError('The writer was released')); }
    abort(reason) { return this.__stream ? abort(this.__stream, reason) : Promise.reject(new TypeError('The writer was released')); }
    releaseLock() { if (this.__stream) { this.__stream.__writer = null; this.__stream = null; } }
  }
  class WritableStream {
    constructor(sink) {
      for (const [name, value] of Object.entries({ __sink: sink || {}, __state: 'writable', __error: undefined, __writer: null })) hidden(this, name, value);
      const controller = { error: (e) => broke(this, e) };
      hidden(this, '__controller', controller);
      const begun = Promise.resolve(this.__sink.start ? this.__sink.start(controller) : undefined).then(() => undefined);
      hidden(this, '__begun', begun);
      hidden(this, '__tail', begun.catch((e) => broke(this, e)));
    }
    get locked() { return this.__writer !== null; }
    getWriter() { return new WritableStreamDefaultWriter(this); }
    abort(reason) { return this.locked ? Promise.reject(new TypeError('The stream is locked')) : abort(this, reason); }
    close() { return this.locked ? Promise.reject(new TypeError('The stream is locked')) : close(this); }
  }

  class TransformStream {
    constructor(transformer, writableStrategy, readableStrategy) {
      const t = transformer || {};
      let out;
      const readable = new ReadableStream({ start(c) { out = c; }, cancel: (reason) => call(t, 'cancel', reason) }, readableStrategy);
      const controller = {
        get desiredSize() { return out.desiredSize; },
        enqueue: (chunk) => out.enqueue(chunk),
        error: (e) => out.error(e),
        terminate: () => { try { out.close(); } catch (_e) { /* already closed */ } },
      };
      const failing = (e) => { out.error(e); throw e; };
      const writable = new WritableStream({
        start: () => (t.start ? t.start(controller) : undefined),
        write: (chunk) => (t.transform ? call(t, 'transform', chunk, controller).catch(failing) : controller.enqueue(chunk)),
        close: () => call(t, 'flush', controller).then(controller.terminate, failing),
        abort: (reason) => out.error(reason),
      });
      this.readable = readable;
      this.writable = writable;
    }
  }

  class TextEncoderStream extends TransformStream {
    constructor() {
      const encoder = new g.TextEncoder();
      super({ transform(chunk, c) { c.enqueue(encoder.encode(chunk)); } });
    }
    get encoding() { return 'utf-8'; }
  }
  class TextDecoderStream extends TransformStream {
    constructor(label, options) {
      const decoder = new g.TextDecoder(label, options);
      super({
        transform(chunk, c) { const text = decoder.decode(chunk, { stream: true }); if (text) c.enqueue(text); },
        flush(c) { const text = decoder.decode(); if (text) c.enqueue(text); },
      });
    }
    get encoding() { return 'utf-8'; }
  }
  class ByteLengthQueuingStrategy {
    constructor(init) { this.highWaterMark = init.highWaterMark; }
    size(chunk) { return bytes(chunk); }
  }
  class CountQueuingStrategy {
    constructor(init) { this.highWaterMark = init.highWaterMark; }
    size() { return 1; }
  }

  for (const [name, value] of Object.entries({ ReadableStream, ReadableStreamDefaultReader, ReadableStreamDefaultController, WritableStream, WritableStreamDefaultWriter, TransformStream, TextEncoderStream, TextDecoderStream, ByteLengthQueuingStrategy, CountQueuingStrategy })) global(name, value);
})(globalThis);
