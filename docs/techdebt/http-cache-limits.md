# The HTTP cache: what it leaves out

A run keeps what a server marked `Cache-Control: max-age` of ten minutes or more and uses it again,
and asks about anything else with an `ETag` or `Last-Modified`. No clock is read, so a replay asks for
what the recording did. It is kept in memory for the run, per top-level
site, up to 32 MB.

It is simpler than a browser's, and where it differs it mostly spends more data:

- A lifetime under ten minutes counts as none, and there is no freshness from `Expires` or guessed
  from `Last-Modified`, and no `immutable` or `stale-while-revalidate`: those ask the server again.
- A run longer than a copy's lifetime goes on using it, where a browser would ask again. That is the
  one way it spends less.
- With the connection offline nothing comes from it. Only a service worker's caches do.
- A request with a login, `Authorization` or a range goes straight to the server.

Fix when a real app's numbers are off because of one of these.
