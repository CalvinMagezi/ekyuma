# Testing a bad network: what it does not model

The `network` op and `policy.network` test a run offline or on a slow or dropping connection.

- Nothing waits. `network_ms` is worked out from the bytes, one request after another, so it is high
  for a page a browser would load in parallel. A page's own timers never see the delay.
- A slow link does not make a request time out, and a dropped one is lost before it is sent, never
  after the server has it.
- `data_kb` counts HTTP bytes without TLS or TCP, and Ekyuma asks for nothing compressed, so text
  pages cost more here than on a phone browser. Asking for gzip would fix both the count and the
  real cost.
- There is no HTTP cache, no service worker and no IndexedDB, so an app built to work offline cannot
  be tested here yet.
- `localStorage` and `sessionStorage` are carried between pages of an origin, in memory. They end
  with the run, so a phone that loses power cannot be tested.
- The speeds are chosen to be plainly bad. They are not measurements of any carrier.
