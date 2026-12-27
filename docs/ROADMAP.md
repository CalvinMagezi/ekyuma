# Roadmap

Estimates are in agent-assisted working time with a person reviewing, and are low confidence beyond the
first two stages. Replace them with the measured pace at the end of stage 1.

| Stage | What | Estimate | Gate to continue |
|---|---|---|---|
| E0 | Feasibility spikes (render, JavaScript on React, fork) | done | Numbers in `DESIGN.md` |
| E1 | **Reader and actor, no page scripts.** Fetch under policy, parse, style, layout, semantic snapshot with stable refs, typed actions (click, fill, submit forms over HTTP), cookies, the event log, secret labels, a tool server, server-rendered pages and forms | about 3 weeks | 50 lanes in under 2 GB; snapshot golden tests; a canary-secret test shows the secret in no output |
| E2 | **Page scripts.** DOM bindings on Boa for what React needs (document, elements, events, a first MutationObserver, timers on a virtual clock, fetch through the policy door, storage, URL, history) | 6 to 10 weeks | A TodoMVC and a React Router demo run; then a real sign-in page boots in under 5 s p95 and under 150 MB |
| E2.x | *Progress on E2:* E2.1 done (DOM edit API, selectors, `ekyuma-script` with timers, events and click, scripts through the policy door, off by default). E2.2 done (`fetch`, `XMLHttpRequest`, `URL`, secret placeholders swapped at the door). E2.3 `history` and `MutationObserver` done, and React Router, Alpine, htmx and Stimulus pages run. Next: ES module gaps, E2.4 the TodoMVC gate. See `techdebt/script-limits.md`. | | |
| E3 | **A corpus of real flows.** Interactive pages of the host's own apps; a CDP shim so existing specs run; the web-platform ratchet starts | 6 to 10 weeks | Corpus flows pass in both engines, or each failure is a classified difference |
| E4 | **Replay and fork.** Virtual clock, recorded network, event-sourced run log, forked lanes | 3 to 4 weeks | The same run replays identically over 100 repeats; 50 forked lanes from one signed-in page |
| E4.1 | *Fork done on Linux and Android* (`fork` op, `ekyuma-fork`): 8 branches open at once, 32 a run. Still open for the E4 gate: macOS, and measuring 50 lanes | | |
| E5 | **Differential loop** against Chromium, nightly then continuous | ongoing | Divergences fall over weeks; the ratchet only rises |
| E6 | **Viewer.** A window to watch and take over a lane, tiles for a host application, a timeline and replay | 2 to 3 weeks | A day of real use |
| E7 | Optional: render a host application's own UI in the engine | open | Only if typing, scrolling and memory are good |

## Kill and fallback criteria

- After E2, if the sign-in page cannot boot within the limits on Boa, try the QuickJS backend. If that works,
  ship E3 with it as the default and say so. If neither works, stop at E1 (reader, actor, server-rendered
  pages) and use another browser for single-page apps.
- If the ratchet has not risen for a month of working time, the loop is not working: look at the test
  oracle, not at the agents.
- A Chromium lane is never removed from the host's release gate.
