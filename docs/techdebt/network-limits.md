# Testing a bad network: what it does not model

The `network` op and `policy.network` test a run offline or on a slow or dropping connection.

- Nothing waits in real time. A slow link holds each answer to `fetch` and `XMLHttpRequest` until
  the page's own clock gets there, so a timeout the page or its service worker set fires first. Each
  request is timed by itself: requests made together do not share the bandwidth, so a timeout that
  only a crowded link would trip does not trip here. The document, scripts, stylesheets, pictures and
  WebSockets are not held, and time the page spends loading them is not on its clock.
- `network_ms` is worked out from the bytes, one request after another, so it is high for a page a
  browser would load in parallel.
- A load or an action waits for up to 60 seconds of page time for answers on their way; `wait` goes
  on from there.
- `flaky` loses a request before it is sent and `lossy` loses the answer after the server has it,
  every fourth one. Neither cuts an answer off part way, and WebSockets are not made lossy. A
  request that a server sent part of an answer to still costs what arrived.
- `data_kb` counts HTTP bytes without TLS or TCP. Ekyuma asks for gzip and not Brotli, so a site
  that sends a phone browser Brotli costs a little more here.
- A page loads again offline only through its service worker: the HTTP cache
  (`http-cache-limits.md`) is not used with no connection.
- Service workers and the Cache API keep text: a cached image or font comes back damaged, so a
  worker's copy of one is left unused. A worker may read up to 8 MB in one answer, and an origin's
  caches hold 48 MB. They last as long as the run.
- A worker runs only while it is asked something. It has no `importScripts` (which rules out apps
  built to load Workbox that way), no module workers, no IndexedDB, no WebSocket, no push,
  notifications or background sync. `register` answers once the worker has installed, where a
  browser answers sooner. A page's request does not say what it is for beyond `script`. A form sent
  with POST goes straight to the server, so a worker never sees what was typed into a form.
- An opaque response (another origin's, fetched in `no-cors` mode) holds nothing here, not even out
  of sight. A worker that passes one on makes the engine ask the server itself, so a script from a
  server that sends no CORS headers is asked for twice, and a worker's copy of it is no use with no
  connection. A copy fetched in `cors` mode from a server that allows it works as in a browser.
- When a redirect leads where a worker fetched, the page is sent there and asked for it again, so
  a server sees that request twice. An address that works only once shows the second answer.
- A worker is not given another origin's page that a redirect led to, only the redirect. A browser
  would give it one whose server allows that, and the worker could serve it under its own address.
  Cache Storage, which the page shares with its worker, keeps only the redirect too.
- `localStorage`, `sessionStorage` and IndexedDB are carried between pages of an origin, in memory.
  They end with the run, so a phone that loses power cannot be tested.
- IndexedDB runs in the page. It holds 8 million characters and runs 100,000 requests a page, far
  less than a browser. What a transaction had not committed when the page is left is dropped. There
  is one page at a time, so two tabs contending for a version cannot be tested. `getAll` takes a
  range and a count, not an options object, and handlers on a transaction or a database do not see
  the capture phase. A `Blob` holds text, as elsewhere here. Binary values are slow, about five
  seconds a megabyte, and past about five megabytes the engine's loop limit stops the script.
- The speeds are chosen to be plainly bad. They are not measurements of any carrier.
- The `usage` op names HTTP requests only. WebSocket bytes are in `data_kb` but in no address, and
  past 5,000 requests no more are listed.
- A lost or dropped answer after a redirect is logged at the address first asked for.
