# Page scripts: what they cannot do yet, and how they are bounded

Scripts are off unless a lane asks (`"scripts": true` in `init`). When on:

- **`matchMedia` answers for one screen**, 1280 by 800, light, with a mouse, whatever width a
  `screenshot` asks for. Its `change` never fires, because the window never changes.
  `calc()` in a query is not worked out, and the stylesheet engine knows fewer preferences than
  `matchMedia` does (see `visibility-limits.md`).
- **Measuring is a layout of the page as the screenshot engine draws it**, at 1280 by 800, and only
  in a build with the `screenshot` feature. What it gets wrong: nothing scrolls, so a rectangle is
  from the top of the page; a `ResizeObserver` is told a size once, when it starts watching, and its
  `contentRect` includes the padding; `offsetParent` is the body or nothing, though `offsetLeft` and
  `offsetTop` are from the true offset parent; `getComputedStyle` knows only `display`,
  `visibility` and `position`; a sheet a script adds is not seen until a snapshot has fetched it; text fields and
  buttons with no size of their own come out a few pixels off a browser's, a bare text field much wider. A page that
  changes and measures over and over is laid out again each time, up to 500 times (fewer for a very
  large page), and is then told the last sizes (the log says so). Past 2,000 inline elements, the
  rest have no rectangle. An `IntersectionObserver` still says everything is in view. A text
  area is as tall as its `rows`, whatever is in it.
- **No wall clock budget per script.** Boa has a loop iteration limit (5,000,000) and a recursion
  limit (256), which stop `while (true) {}` and runaway recursion. Nested loops can still burn CPU for
  a long time inside those limits; the worker's `RLIMIT_CPU` is the backstop. A cooperative deadline
  needs a hook Boa does not give us yet. Close this when Boa has one, or when a real page needs it.
- **The database is read when a page first asks.** A page whose first use of `indexedDB` is within a
  few frames of the recursion limit has that script ended, where reading it at the start would have
  worked. Close this if a real page does it.
- **Nesting has a ceiling.** Boa reads, compiles and walks code by recursion, so the worker serves a
  lane on a large stack (256 MB, or an eighth of `--max-memory-mb`; the pages of it that are not used
  cost nothing). On x86-64 that holds about 4,600 functions inside one another or 9,700 brackets.
  A cap under 512 MB cannot spare it, and keeps the 8 MB stack a process starts with.
  Past it the lane ends with a stack overflow, and so does a script that builds data some
  hundred thousand levels deep and walks it. The run goes on with a new lane (`lane-limits.md`), but that page cannot be read with
  scripts on. Close this when Boa bounds its own recursion.
- **`fetch` and asynchronous `XMLHttpRequest` work, `WebSocket` (works through the policy door, see `websocket-limits.md`; a host without sockets sees one that fails to open, with `error` then `close`), `EventSource`, workers and service
  workers do not.** Requests go through the policy door with the lane's cookie jar, text bodies only
  (1 MB each way), methods GET, POST, PUT, PATCH, DELETE. CORS is enforced as in a browser, preflights included, with these differences: a preflight is
  asked every time, since there is no preflight cache; `Access-Control-Allow-Headers: *` never
  covers `Authorization`, which is what the standard says and Chromium does not yet hold to. A module script or stylesheet served with
  the wrong type is still used, where a browser refuses it. A classic script from another origin
  served as JSON, HTML or XML is refused even when it is really a script or JSONP, which Chromium
  would run. A browser also makes the window's
  prototype chain unchangeable itself; here the functions that could change it are replaced and
  check the window afterwards, so a new way to set a prototype in the JavaScript engine would have
  to be covered too. Responses arrive with no network delay
  in virtual time. Binary bodies and `FormData` file parts are not there, and a response body
  arrives whole, so a stream over it gives one piece; `FormData`, `Blob` and `File` exist for text.
- **Script files go through the door, but are GET only, no `integrity`, no `defer`/`async` ordering:**
  every script runs in document order as it is found. A script
  that a timer inserts after an earlier inserted one has run may never be fetched.
- **ES modules are prefetched, not loaded lazily.** Static imports and imports written as string
  literals are fetched through the door before the module runs (400 files, 16 MB, 64 different
  literal dynamic imports per file; a file with more is treated as data and not scanned for them).
  Every `<link rel=modulepreload>` the page lists is fetched too, with the static graph under it, so
  a router's chunk behind a long table is found when the page names it. Only paths are fetched ahead
  (`./x.js`, `/x.js`, `https://...`), never a bare name. A dynamic import whose specifier is
  computed, or one past those caps, rejects. No import maps, no `import.meta.resolve`, no worker
  modules. Close this with a loader that can wait on the host once Boa's job executor allows it.
- **A field holding a secret reads as a placeholder** (`U+E000 secret:<profile>/<label> U+E001`) to page
  scripts. The host swaps it for the real value inside a request to an origin the profile lists (and
  only when the page's own origin is listed too), in headers and body, JSON-escaped or
  percent-encoded to match how the page wrote it. A placeholder in an address is refused. Code that
  transforms the value first (`btoa("user:" + pw)` for Basic auth, hashing, length-based tricks)
  sends garbage, never the secret; use a form post or a plain JSON field. Console and snapshot text
  show a copied placeholder as `[secret]`.
- **`document.cookie` is the lane's jar without the `HttpOnly` cookies**, which a page can neither
  read nor replace. `Expires` is read against the run's clock, which starts at 2026-01-01, so a date
  after that and already past by the real calendar still counts as to come. `Max-Age` is exact.
- **The CSS object model writes, and barely reads.** `insertRule`, constructed and adopted sheets
  style the page. A linked sheet's `cssRules` are empty to scripts, a rule's text is kept as written
  and not put into a browser's normal form, an invalid selector is taken and not refused, and
  `CSS.supports` answers no.
- **Selectors** know the pseudo-classes about fields and places, `:is`, `:not` and `:has`. `:hover`,
  `:focus`, `:target` and `:visited` match nothing, since no one points at the page. One not known is
  refused with an error.
- A script past 8 MB, or a module past 16 MB, is not run.
- **Shadow trees** are folded into the page for whatever shows it or acts on it, so a sheet written
  inside one styles the whole page, `:host` and `::slotted` match nothing, and events are not
  retargeted to the host.
- **No layout.** `getBoundingClientRect`, `offsetWidth` and friends return zeros; `getComputedStyle`
  returns empty values. `ResizeObserver` is inert, and `IntersectionObserver`
  reports every target as fully in view once (there is nothing to scroll into view). Scroll
  positions are remembered and nothing else about them is real. A `<link>` a script adds (stylesheet,
  preload, modulepreload) answers with `load` at once, because a bundler's preload helper waits for it.
- **`MutationObserver`** tells of what scripts change, not of what the session types into a field.
  A node taken out is no longer watched through the subtree it left, and `replaceChild` is told as
  two records where a browser gives one. After 1000 rounds in one call
  from the session, a watcher that keeps changing what it watches is not told again.
- **`XPathEvaluator`** answers one shape of question, the one htmx asks (elements with an attribute
  starting with a prefix), and refuses any other. There is no `document.evaluate`.
- **`innerHTML` scripts never run** (as in a browser); scripts added with `createElement` do.
- **One runtime per thread** (the document sits in thread-local state because Boa's native functions
  are plain function pointers and this workspace forbids `unsafe`). One lane is one process, so this
  costs nothing today. Close this if lanes ever share a process.

- **Dates**: only ISO text (and its space form) and RFC 2822 parse; text like `Dec 9, 2026` is `NaN`. Locale methods ignore the locale and zone (English, UTC); `timeZoneName` and non-English months are not produced.
