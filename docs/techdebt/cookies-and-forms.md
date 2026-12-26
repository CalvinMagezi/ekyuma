# Cookie and form behaviour that is simpler than a browser's

What `ekyuma-act` does not do yet, each one a known gap rather than a surprise:

- **Cookie `Expires`** is ignored (only `Max-Age` sets a lifetime), so a cookie that relies on
  `Expires` lives for the session. Parsing HTTP dates needs a small date parser; add it with the first
  target that depends on it.
- **`SameSite`** is not enforced. Every request is a top-level navigation the agent chose, so `Lax`
  would be sent on a GET anyway; a cross-site `POST` would not carry a `Lax` cookie in a browser and
  does here. A page's script has more roads now than a navigation: a WebSocket to another site, a
  script tag, and a `credentials: 'include'` fetch to a server that echoes any origin all carry
  cookies a browser would keep back as `Lax`. CORS limits what comes back from a `fetch`; it does
  nothing for the other two. This is the next thing to close, and needs the public suffix list below.
- **Public suffix list.** A `Domain` of a bare suffix with no dot (`com`) is refused, but `co.uk` is
  accepted. Use the real list before engines run against arbitrary sites.
- **Form validation.** `required`, `pattern` and friends do not block a submit, because they are run
  by the browser before sending and a server must check anyway.
- **Forms:** `multipart/form-data` (file upload) and `text/plain` are refused as unsupported; image
  submit buttons send no coordinates; `dirname` fields are not added.
- **History** is in `history-limits.md`.
