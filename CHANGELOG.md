# Changelog

One section per released version, newest first, headed `## X.Y.Z`. The section for the version in
`Cargo.toml` becomes the release notes (`scripts/ci/release-notes.sh`). A version with no notes is
refused by CI. While the workspace version is 0.0.0 nothing is released.

## 0.1.16

Agents can write in the boxes that chat, mail and post composers use, and more pages draw as they should.

Writing:

- `act` `fill` now works in `contenteditable` boxes, including those built on ProseMirror, TipTap, Lexical, Slate and Quill. The page hears the same kind of input events as in a browser.
- Snapshots list such a box as a `textbox` with its text as the value. An editable heading, cell or list item keeps its role and gains the state `editable`.
- Secrets still cannot be typed into these boxes. What they do not do yet is in `docs/techdebt/editable-limits.md`.

Screenshots:

- A page with an intro animation no longer comes out black.
- A page keeps its styles after a run has spent its time or request budget.
- Chinese, Japanese, Korean and emoji text draws. The program grows by about 5 MB.

## 0.1.15

A web app can be tested from a file, with a reason when it fails, and Ekyuma can say what a change broke and why a page is slow.

Testing a web app:

- `ekyuma check` walks an app from a file, by the names on the screen. A failure says what was looked for, what was near, and which errors and requests broke on the way.
- One check file can play several people at once, each with a browser and login of their own.
- A run can be saved as a check file with the new `save_check` op. Typed values are swapped for made-up ones, and anything that looks personal is refused.
- A new `audit` op, and an `expect_accessible` step, find controls with no name, images with no `alt`, broken labels and the like.

Seeing what changed, and speed:

- New `layout` and `layout_diff` ops say what overlaps, is cut off or moved, at phone and wide sizes. A run can set its window size.
- A new `speed` op says what a page weighs, what holds back the first paint, what to fix and how long it would take on 3g and 2g.

More like Chrome:

- Pressing a hidden, covered or otherwise blocked control now fails with code `blocked` (`act` takes `force`), and a form a browser would hold back is reported as not sent. Snapshots call number fields `spinbutton` and search fields `searchbox`. Checks written against the old behaviour can now fail.
- Failures that may be Ekyuma's own limit say so.
- Pages get Web Crypto, `BroadcastChannel`, locks, `Intl` dates and time zones, ranges and selection, a canvas and `CSS.supports`. Set `time_zone` in the policy, or pages run in UTC.

Many runs at once:

- When memory runs short, the process that reads pages is ended before its host.
- A memory-capped lane under a large host program keeps its room for deeply nested pages, and a too-deep page is named correctly on a Mac.

## 0.1.14

More sites open and react as they do in a browser, long pages are easier to read, and replays cover more.

Security:

- HTML sanitizers such as DOMPurify clean their input, where they returned it unchanged before.

Pages:

- Angular sites open instead of crashing the script engine.
- GSAP animations, Swiper sliders and code that uses older string functions now run.
- Clicks, typing and key presses reach a page as a browser's would, and `alert`, `confirm` and `prompt` are reported. `act` takes `accept_dialogs`.
- Page scripts can upload the files the agent attached, only to the sites listed for each. A script cannot read what is in them.

Agents:

- Tabs, menus, option lists, switches and other controls a page builds itself are offered in a snapshot.
- A long page can be searched with `find` and read in parts with `from`. Snapshots are shorter per row, and their text has changed shape, so check anything that matches it exactly.

Recording and replay:

- A request that failed is recorded and fails the same way in a replay.
- WebSockets are recorded and played back. A recording that holds them cannot be played by 0.1.13 or older.
- A branch that is stuck is given up on in time, and no longer takes the whole lane with it.

## 0.1.13

More of the web works, pictures look closer to a browser's, poor connections are tested better, and several holes are closed.

Security:

- Recordings no longer keep the tokens a server hands out, as far as they can be recognised. They still replay, and stay private files.
- A hostile page can no longer forge lines, buttons or addresses in what the agent reads.
- A password a site echoes back no longer reaches page scripts, storage, Cache Storage or recordings.
- Secure cookies can no longer be changed over plain HTTP, more inside-network addresses are refused, and redirects no longer pass a page's full address to other sites.

Pages and agents:

- Next.js, MUI and Radix pages load, styles added by scripts are honoured, and pages can read their own cookies and use shadow DOM.
- A run can be branched with `fork`: try several paths from one half-filled form or signed-in page without starting over. Branches cannot affect each other. Linux and Android only.
- A new `pdf` op keeps the whole page as a PDF, as pictures on A4 sheets, for a receipt or a confirmation. It does not read PDFs.
- A recorded run and its replay now show pages the same times, so an app that puts the time in a request replays.
- On a Mac, a page that holds more than 2 GB is now stopped and reported, instead of filling the machine.
- React 19 and Solid pages work instead of rendering blank, and `sign_in` works on pages with an optional code box.
- `form.elements`, `form.reset()` and radio buttons behave as in a browser, and a button that disables itself when pressed is no longer reported as refused.
- Agents can press tabs, menus, suggestions, switches and other controls a page builds itself, and a disabled control no longer reacts to a click.
- An agent can upload files the host gave the lane, only to the sites listed for each.
- Ekyuma can keep the files a run is handed (PDFs, exports), within limits the host sets, and hand them over on request.
- A new `problems` op answers what went wrong in a run: console errors, uncaught errors with the file that threw, and requests that failed or were refused.
- A page whose script nests deeply (bundled or generated code) no longer ends the run.
- A page that crashes or hangs the engine now gets a clear error, and the run carries on in a fresh lane. A fresh lane has lost its page, cookies and stored data.

Poor connections:

- A slow or dropping test link now sets off a page's and its service worker's timeouts, and `AbortSignal.timeout` and XHR `timeout` work.
- Kept or tagged files are no longer downloaded again in a run. There is a new `lossy` network, where answers are lost after the server has the request, and a new `usage` op for what a run cost.

Speed and size:

- Snapshots of long lists and tables are many times faster (3,000 rows: 0.7 s to 0.04 s on a test machine).
- Pages with scripts start about a fifth faster.
- The program is about 1 MB smaller. Pages no longer have `Temporal`.

Pictures:

- Screenshots use fonts with the widths of Arial, Times and Courier, so lines wrap where they do in other browsers.
- Screenshots show menu spacing, gradient headings, clamped text, switches, form fields, sprite icons, soft glows, responsive images, video posters and the alt text of images that did not load.

## 0.1.12

Offline apps run, a run can be replayed, and sites are kept apart.

- Another site can no longer use your sign-ins by sending a request from its page. Cookies now follow `SameSite` as Chrome applies it, with `Lax` when a cookie says nothing, and a shared suffix such as `co.uk` or `github.io` is nobody's domain. A sign-in that relied on a cookie crossing sites now needs `SameSite=None; Secure`, as it would in Chrome.
- A page can no longer read another site with your cookies unless that site says it may. Ekyuma now holds page scripts to the same cross-site rules (CORS) as a browser, preflights included. A test that passed here because nothing was enforced can now fail, as it would in Chrome or Firefox.
- Page scripts no longer see `Set-Cookie`, so an `HttpOnly` cookie stays out of their reach, and they cannot set `Origin`, `Referer` or `Cookie` themselves.
- A page can no longer read another site's file by loading it as a script: a data file, or anything a server marks as not a script, is refused, and the window's prototype cannot be swapped to watch what a script reads.
- `redirect: 'manual'` and `'error'` stop at the redirect, as in a browser, and `crossorigin` on a script tag is honoured.
- A login a page writes back with its marks changed (as HTML, as JSON, or as a form sends it) is blanked too, and one secret inside another no longer leaves part of itself showing.
- A run can be recorded and played again with no network: `ekyuma --record FILE`, then `--replay FILE`. The file holds the answers the run got, without cookie values or your logins. It is private: it has what the pages showed.
- The worker runs on Android with a memory cap (`--max-memory-mb`), so a host on a phone can hold a lane to a limit. CI now builds and links for 64-bit Android, not only type-checks.
- An arrow function inside another arrow function keeps the `this` of the method around it. Before, code like `rows.map((r) => r.map((c) => this.draw(c)))` failed, or read `undefined` without an error.
- A computed class method name, `class K { [key]() {} }`, reads `key` correctly.
- Apps with a service worker can be opened again with no connection. Service workers and the Cache API work as they do in a browser for the parts an offline app uses: install and update, `skipWaiting`, `clients.claim`, answering requests and page loads, and messages between the page and the worker.
- Pages have `isSecureContext`, a `Request` can be read with `text()` and `json()`, and a `Response` has a `body`.
- Pages have IndexedDB, and it is kept from one page of a site to the next. An app that caches its data there, as many offline-first apps do, can now be tested. idb-keyval, idb and Dexie behave as they do in Chromium.
- `crypto.subtle` is now absent instead of empty, so a library that looks for it takes its fallback instead of failing.
- `queueMicrotask` keeps working when a library replaces `Promise`.

## 0.1.11

Pages can ask how big they are.

- Scripts can ask what size the screen is: `matchMedia` answers for a 1280 by 800 desktop. Before, every query was false, so an app chose its narrow layout.
- Scripts can measure the page: `getBoundingClientRect`, `offsetWidth` and their neighbours, `getComputedStyle` display, visibility and position, and `ResizeObserver` answer from the page laid out with its stylesheets. Before, everything was zero.

## 0.1.10

Pages that build and lay themselves out as apps do.

- Pages laid out by container queries are read and drawn with their wide layout: a sidebar is no longer missing from a picture or marked `hidden`. The window stands in for the container.
- A snapshot marks `hidden` what the page's stylesheets hide: closed menus and pop-ups, the other screen size's navigation. Before, only the `hidden` attribute and inline styles counted, so a Tailwind or Bootstrap app looked as if everything were on screen at once. The stylesheets are now fetched for a snapshot, and count toward the run's data.
- Pages built with Alpine, htmx and Stimulus work. `MutationObserver` reports changes to the page. Before, it accepted a watcher and never told it anything.
- `<template>` has `content`, and copies keep what is inside it. `createDocumentFragment` gives a real fragment. Before, Alpine's lists and conditions stayed empty.
- One request object no longer hears another's events, `[name=value i]` selectors work, and htmx's attribute lookup is answered.

## 0.1.9

Single-page apps, and less data.

- Pages are asked for with gzip and unpacked here, so a run uses less data, and `data_kb` and `network_ms` follow what crossed the connection. What compressed replies unpack to, added up over a run, is held to the run's byte budget, so a small booby-trapped reply cannot fill the machine.
- Single-page apps can move between their screens. `history.pushState`, `replaceState`, `back`, `forward` and `go` work, as do hash links and `location.hash`, with `popstate` and `hashchange`. Before, the calls did nothing and a hash link was ignored.
- `back` moves within a loaded page without loading it again, so it works offline. It now returns to the form after one was sent, and a jump to a `#section` is a step of its own, as in any browser.
- `<base href>` is honoured: links, forms, scripts and requests resolve from it, as in any browser. Apps built with Angular name one.

## 0.1.8

Bad networks, and saved data.

- A run can be tested offline, on 2g or 3g, or on a connection that drops every fourth request: `policy.network` at `init`, and the new op `network` to change it during the run. The same steps lose the same requests every time.
- Such a run's replies carry `data_kb`, the data used so far, and on a slow connection `network_ms`, an estimate of the time it added. Nothing waits for it.
- A request the connection lost answers `offline` or `dropped`. A sign-in that failed that way is not called refused, and it uses up a try only if the password had already left. `signed_in` is not reported when the connection lost the answer to the password, and the count of tries is cleared only when the site did answer it.
- A sign-in that sent nothing, or lost its connection, takes the password back out of the page. A handler that waits for the network or a timer cannot send it later. A page that is open is told through `navigator.onLine` and the `online` and `offline` events, and its WebSockets close.
- `localStorage` and `sessionStorage` are now carried from one page to the next of the same origin. Before, both were empty after every navigation, so an app that kept its sign-in or a basket there lost it.
- `addEventListener` called without `window.` in front of it now works. Before, it threw, and the script stopped there.
- A `back` that cannot load its page keeps the history, so it can be tried again. Before, the entries were lost.

## 0.1.7

One-step sign-in.

- New op `sign_in` (`{"op":"sign_in","profile":"demo","url":"https://app.example.com/login"}`, both optional) finds the form, types the profile's `user` and `pass`, sends it and answers with `signed_in`, `refused`, `needs_code` or `robot_check`. It handles an email and password on one page or two, a form behind a "Log in" link, and forms a page sends itself. A password sent three times without getting in is not sent again on that lane.
- With scripts on, clicking a submit button or pressing Enter now fires the form's `submit` event first, as browsers do, and does not send the form when a listener cancels it. Before, a React sign-in form was skipped and sent the plain way.
- A form that would put a secret in the address (no `method="post"`) is refused with `secret_in_address`, whatever a script has made of the box by then.
- A redirect can no longer carry a login to another origin: a 307 or 308 that would take the body there is refused, and headers that held a secret are dropped.
- The address an answer or the log reports is scrubbed of secrets, as a snapshot is.
- Visibility is still read from attributes, so a form hidden only by a stylesheet counts as shown.

## 0.1.6

Pictures on request.

- New op `screenshot` (`{"op":"screenshot","width":390,"height":844,"full_page":false}`) answers with a PNG in base64, plus its size, how many resources were missing and whether a tall page was cut at 8,000 pixels. Default window 1280 by 800.
- New crate `ekyuma-render`: the page is styled, laid out and painted by Blitz and Vello on the CPU, with stylesheets, images and web fonts fetched through the policy door. Page text is set in compiled-in fonts, so it draws the same on every machine (SVG text is the exception).
- A picture is drawn from a copy of the page with the form as the agent left it, password fields and profile secrets masked, known secrets replaced in text and attributes, and `noscript` left out. If a secret is broken up where it cannot be replaced, the answer is `secret_visible` and no picture is made.
- The `screenshot` feature of `ekyuma-tool` is on by default. A host that builds without it gets `unsupported` for the op and a much smaller worker.
- The snapshot still decides visibility from attributes only. Known limits: `docs/techdebt/screenshot-limits.md`.

## 0.1.5

Found by sending a chat message in HQ's web app: the Send button never turned on.

- `oninput`, `onchange`, `onclick` and the other `on<event>` members exist on elements, `document` and `window`, and handlers assigned to them run (after the node's listeners). Before this `'oninput' in document` was false, so React decided the browser had no `input` event and never saw typing.
- `Date` reads `2026-12-09 02:10:52` (SQLite's form: a space, no zone) and ISO text with any number of fraction digits, both as UTC. Boa read neither, so a page showed "Invalid Date" for stored times.
- `toLocaleTimeString`, `toLocaleDateString` and `toLocaleString` give the English forms (`02:56 AM`, `December 9`, `12/9/2026`) in UTC instead of the long `toString` form.
- Known limits: `docs/techdebt/script-limits.md`.

## 0.1.4

HQ's chat sends a message over a WebSocket. This version makes that work.

- `WebSocket` is real: the page opens `ws:` and `wss:` addresses through the policy door (checked as the `http:` or `https:` origin they upgrade from, with the lane's cookies and byte and time budgets), sends text, hears text and binary, and closes. A refused or broken socket gives `error` then `close` 1006; a host with no sockets still sees one that fails.
- `ekyuma-connect` speaks RFC 6455: handshake with the accept key checked, masked client frames, fragments joined, ping answered, close answered, 1 MiB per message, a server that breaks the rules is cut off. SHA-1 for the accept key is written here (no new dependency).
- A secret placeholder is refused in a socket's address and payload.
- New op `wait` (`{"op":"wait","ms":N}`): listens on the page's sockets and runs its timers for up to N ms (at most 30 s) and returns early once something happened. A reply that arrives after a click is read with `wait`, then `snapshot`.
- The fixture app has `/live` and a `/ws` echo socket; transcript `conformance/protocol/sockets.jsonl`.
- Known limits: `docs/techdebt/websocket-limits.md`.

## 0.1.3

Found by running HQ's own built web app (chat, vault, settings) in the engine. All three pages now
render with their data; sending a chat message still needs a WebSocket (next).

- `<link rel=modulepreload>` hints are fetched (with the static graph under each), so a router's lazy route chunk is found when the page names it.
- A file's lazy imports count as data only past 64 different specifiers, counted once each: a router that names each route twice no longer looks like a table.
- Only paths are fetched ahead; the scanner no longer asks for `/assets/,` when minified code has `from` before a quote.
- A `<link>` a script adds (stylesheet, preload, modulepreload) answers with `load`. A bundler's preload helper waits for it, so before this a lazily loaded route never rendered.
- `WebSocket.CONNECTING`, `OPEN`, `CLOSING` and `CLOSED`. A page that tests `readyState !== WebSocket.OPEN` took the wrong branch and sent on a socket that did not exist.
- Platform members pages assume: element scroll position and `scrollTo`/`scrollBy`, `animate`, pointer capture, input selection (`selectionStart`, `setSelectionRange`, `select`), validity (always valid), `form.requestSubmit`, `reset`, `elements`, `IntersectionObserver` (everything in view), `ResizeObserver`, `PerformanceObserver`, `document.visibilityState`, `fonts`, `forms`, `links`, `getSelection`, `navigator.clipboard` (refuses), `permissions`, more event classes, `DOMRect`, `NodeFilter`.
- An error report keeps 800 characters (a console line keeps 200), so a stack says which function failed. A module that never finishes is reported instead of looking like a page that did nothing.

## 0.1.2

- Page scripts, off unless a lane sends `"scripts": true` in `init` (protocol stays 1: the field is optional and a host that never sends it sees nothing new).
- `ekyuma-script`: Boa with a DOM written in JavaScript over one native; elements, text, events with capture and bubble, `onclick` attributes, `classList`, `style`, `dataset`, `querySelector`, timers on a virtual clock, `location`, storage, a seeded `Math.random`, and a `console` that is recorded (200 entries, 200 characters).
- `ekyuma-dom`: an edit API (`create_element`, `append_child`, `insert_before`, `detach`, `set_attr`, `set_inner_html`, `clone_node`, `inner_html`, `outer_html`) with cycle, node (500,000) and depth (2,000) checks, a selector engine (`query_selector_all`, `closest`), and `fetch_text` for scripts.
- `fetch`, `XMLHttpRequest` (asynchronous), `Headers`, `Response`, `URL` and `URLSearchParams` for page scripts, through the policy door with the lane's cookie jar. `ekyuma-connect` sends PUT, PATCH and DELETE too.
- A field holding a secret reads to page scripts as a placeholder. The real value replaces it only inside a request to an origin the profile lists, so a page that signs in with `fetch` works and no script, console line or snapshot ever holds the secret.
- ES modules: `type=module` scripts and their static and literal dynamic imports are fetched through the door before the script runs, then linked and evaluated (400 files, 16 MB at most).
- Unhandled promise rejections and thrown errors are reported in the log with a short stack, so a page whose startup fails no longer looks like a page that did nothing.
- Platform surface that real apps assume: per-tag element classes (`HTMLInputElement`, `HTMLButtonElement`, and so on), `FormData`, `Blob`, `File`, `FileReader`, `MessageChannel`, `DOMParser`, `DOMException`, `TextEncoder`, `TextDecoder`, `btoa`, `atob`, `structuredClone`, a small English-only `Intl`, a `WebSocket` that fails to open, live `attributes`, `createElementNS`, `insertAdjacentHTML`. Feature detection answers no for what is missing (`'serviceWorker' in navigator` is false).
- Measured on HQ's own built web app (prerendered, then React hydrates): the real sign-in screen renders and a click changes state, about 0.5 s to open on Linux.
- Scripts are fetched through the policy door like any request; refusals are logged. See `docs/techdebt/script-limits.md` for what is not there yet (layout, binary bodies, import maps).
- New fixture pages `/app` and `/app.js`, and a transcript `conformance/protocol/scripts.jsonl`.

## 0.1.1

- `ekyuma_tool::run_worker(args)`: the worker's entry point as a library function, so a host can run the worker as a subcommand of its own binary instead of installing a second one. The `ekyuma` binary is now one line over it. Protocol version is still 1.

## 0.1.0

First version HQ can build in. Stage 1 of the roadmap: no layout and no scripts yet, so it reads and
acts on server-rendered pages. Tool protocol version 1.

- The policy door (`ekyuma-net`), the secret and event log core (`ekyuma-core`), CI guards.

- Release path: a version bump plus its changelog section is released from `main` by CI.
- The connector (`ekyuma-connect`): dials only what the door pinned, HTTP/1.1 over rustls, bytes counted as they arrive.
- The page (`ekyuma-dom`): decode, html5ever into an arena DOM, a loader that logs every hop with queries and token-like path segments redacted. Pages nested over 2,000 deep are refused.
- The snapshot (`ekyuma-snapshot`): roles, names, states and stable references, secrets shown as labels, a character budget, a diff, display URLs with credential-looking values masked.
- Actions (`ekyuma-act`): click, fill, select, check, press Enter, submit, back; a cookie jar per session; profiles whose labelled secrets are typed only on listed origins (checked at fill and again at send) and scrubbed from everything an agent reads. Debug output of requests, responses and the jar shows no values.
- The tool worker (`ekyuma-tool`, binary `ekyuma`): one process per lane, JSON-lines protocol version 1 (init, open, snapshot, diff, act, log, close), CPU and memory caps, replayable transcripts in `conformance/protocol/`, and `ekyuma-fixtures`, a local test site.
