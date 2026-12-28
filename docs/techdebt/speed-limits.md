# The `speed` op: what it does not see

- Web fonts: every face a page names is fetched, where a browser fetches the ones in use. They are
  listed apart (`web_fonts_up_to`) and left out of the total and the times.
- Lazy scripts: a module reached only by `import()` is fetched ahead and left out unless the page
  imported it within ten seconds of page time. A part a browser loads later than that is not counted.
- `loading="lazy"` pictures are not counted, though a browser fetches those near the first screen.
- Scripts are run by Boa, which is far slower than a browser's engine, so no script run time is
  reported. A page that does heavy work on a cheap phone is not flagged, only its script bytes.
- No picture is compared with the size it is shown at.
- Times are not simulated by loading again on a slow line. They are worked out from one visit, so a
  page that asks for more when a request times out is not seen. Use the `network` op for that.
- WebSocket traffic is not counted.
- Gzip savings are worked out. Brotli's are not.
- What blocks the first paint is read from the HTML as it arrived: `@import` and scripts added by
  scripts are not followed.
- A visit leaves the run changed: the HTTP cache is emptied and service workers are dropped.
