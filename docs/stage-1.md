# Stage 1 plan: reader and actor, no page scripts

Goal (from `ROADMAP.md`): fetch a page under policy, parse, style and lay it out, give an agent a
semantic snapshot with stable element references, let it act (click, fill, submit forms over HTTP),
keep cookies, record every step in the event log, label secrets, and serve all of it as a tool.
No page scripts yet: server-rendered pages and forms only.

Gate: 50 lanes in under 2 GB on a Mac, snapshot golden tests pass, and a canary-secret test shows the
secret in no output.

## Slices, in order

Each slice is one pull request with tests. Later slices depend on earlier ones. Slices 1 to 6 are
`v0.1.0`, the first version HQ takes (`RELEASING.md`).

1. **`ekyuma-net`: the policy door.** `Policy` (allowed origins, request count, byte and time budgets),
   URL checks (scheme, userinfo, ports), address classification (loopback, private, link-local, carrier
   NAT, unique-local, multicast, documentation, IPv4-mapped IPv6), the address pinned after the check so
   a changed DNS answer cannot change it, no redirect followed without a fresh check. Hostile tests:
   redirect to loopback, DNS rebinding, `http://user@host`, decimal and hex IPv4 forms, IPv6 zone ids.
   Nothing else in the workspace may open a socket; add a test that greps for it.
2. **`ekyuma-dom`: a page.** The connector (the one file allowed to open a socket, listed in
   `tests/no_sockets.rs`) dials only the address a `Pinned` names, with the TLS name and `Host` of the
   URL, and counts bytes through the door. Parse with html5ever into a DOM that keeps the response
   headers and the final URL. Record `Navigate`, `Request` and `Response` events. Style and layout
   (Stylo, Taffy through Blitz; the paint crate needs an older render-trait version than the newest CPU
   backend, so pin) are a separate crate, `ekyuma-layout`, after `v0.1.0`: a snapshot needs the DOM, not
   pixels, so visibility in `v0.1.0` comes from the `hidden` attribute, `aria-hidden` and inline
   `display:none`, and the snapshot says so.
3. **`ekyuma-snapshot`: structure, not pixels.** A semantic tree (role, name, state, link target, form
   values) with stable `ref` ids that survive unrelated changes and are invalidated on navigation, a
   token budget, a diff against the previous snapshot, and visible text only (hidden text, comments
   and scripts stripped). Password fields and labelled secrets print as `[secret:<name>]`. Golden tests
   on a set of fixture pages.
4. **`ekyuma-act`: typed actions.** `click` (follow a link), `fill`, `select`, `press` (submit), `submit`
   over HTTP with the page's form encoding, a cookie jar per lane (separate jars, origin-scoped),
   history. `fill` takes either text or a `Secret` and checks the page origin against the profile's
   pinned origins at the moment of the fill. Each action records an `Action` event.
5. **`ekyuma-lane`: lanes and accounting.** One lane is one page process with CPU, memory and time caps,
   started from a policy. Spawn 50 on a Mac and measure. A test with a scripted caller that tries every
   route to a canary secret (snapshot, event log, error text, cookies, history) fails if it appears
   anywhere.
6. **`ekyuma-tool`: the tool server.** A stdio JSON-lines server and an MCP wrapper: `open`, `snapshot`,
   `act`, `log`, `close`. A host starts it as a worker and speaks only this protocol. One crate, no
   extra surface.

## Rules for this stage

- Do not add page scripts, a window, or paint beyond what a test needs.
- Every new dependency is pinned and listed with a reason in `docs/DEPENDENCIES.md`.
- Anything left undone gets a file in `docs/techdebt/`.
- Measure on Linux first and write the numbers into `docs/DESIGN.md`; the Mac measurement is a separate
  checkbox in the pull request and stays open until a person runs it.
