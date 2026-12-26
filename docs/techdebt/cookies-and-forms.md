# Cookie and form behaviour that is simpler than a browser's

What `ekyuma-act` does not do yet, each one a known gap rather than a surprise:

- **Cookie `Expires`** is ignored (only `Max-Age` sets a lifetime), so a cookie that relies on
  `Expires` lives for the session. Parsing HTTP dates needs a small date parser; add it with the first
  target that depends on it.
- **`SameSite`** is enforced as Chromium does it: `Lax` when a cookie names none, two minutes of
  leeway for such a cookie on another site's form post, `None` only with `Secure`, and a site is the
  scheme with the registrable domain, from the public suffix list compiled in (the `psl` crate, so
  the list is as old as the build). `Partitioned` is ignored: such a cookie goes in the one jar, where
  Chromium keeps one per top-level site.
- **Form validation.** `required`, `pattern` and friends do not block a submit, because they are run
  by the browser before sending and a server must check anyway.
- **Forms:** `multipart/form-data` (file upload) and `text/plain` are refused as unsupported; image
  submit buttons send no coordinates; `dirname` fields are not added.
- **History** is in `history-limits.md`.
