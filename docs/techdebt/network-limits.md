# Testing a bad network: what it does not model

The `network` op and `policy.network` test a run offline or on a slow or dropping connection.

- Nothing waits. `network_ms` is worked out from the bytes, one request after another, so it is high
  for a page a browser would load in parallel. A page's own timers never see the delay.
- A slow link does not make a request time out, and a dropped one is lost before it is sent, never
  after the server has it.
- `data_kb` counts HTTP bytes without TLS or TCP. Ekyuma asks for gzip and not Brotli, so a site
  that sends a phone browser Brotli costs a little more here.
- There is no HTTP cache and no service worker, so a page cannot yet be loaded again offline.
- `localStorage`, `sessionStorage` and IndexedDB are carried between pages of an origin, in memory.
  They end with the run, so a phone that loses power cannot be tested.
- IndexedDB runs in the page. It holds 8 million characters and runs 100,000 requests a page, far
  less than a browser. What a transaction had not committed when the page is left is dropped. There
  is one page at a time, so two tabs contending for a version cannot be tested. `getAll` takes a
  range and a count, not an options object, and handlers on a transaction or a database do not see
  the capture phase. A `Blob` holds text, as elsewhere here. Binary values are slow, about five
  seconds a megabyte, and past about five megabytes the engine's loop limit stops the script.
- The speeds are chosen to be plainly bad. They are not measurements of any carrier.
