# Ekyuma against Chromium

The same pages and the same steps, run in both, so that a test which passes in one and fails in the
other is seen here before someone's app test meets it.

| File | What it is |
|---|---|
| `<case>.html` | a small made-up page that reports what happens with `console.log` |
| `<case>.steps.json` | what a test does to it, naming controls by role and name |
| `<case>.chromium.txt` | what Chromium did, written by `scripts/compare-chromium.cjs` |
| `<case>.ekyuma.txt` | what Ekyuma does where that is not the same. No file means no difference |

`cargo test -p ekyuma-tool --test compare` runs every case in Ekyuma and needs no browser. It fails
when Ekyuma's answers change, whether for the worse or the better.

## Changing it

- A new case: add the `.html` and `.steps.json`, then `node scripts/compare-chromium.cjs <case>`
  (needs Playwright and its Chromium) and `EKYUMA_COMPARE_BLESS=1 cargo test -p ekyuma-tool --test
  compare`.
- A difference fixed: bless, and check that only the lines you meant have left the `.ekyuma.txt`.
- Read the diff before committing it. A new difference is a fault unless it is in the table below.

## What still differs

| Case | Difference | Why |
|---|---|---|
| `cannot-use` | a button marked `aria-disabled` can be pressed | a browser fires the click too; only Playwright waits for it |
| `covered` | a button under an overlay can be pressed | no hit testing yet (`docs/techdebt/reach-limits.md`) |
| `dom` | ranges, selection, `XMLSerializer`, `window.origin`, named access, `CSS.supports`, `elementFromPoint`, focus, `compareDocumentPosition`, filling an editable box | not built yet |
| `events` | no `beforeinput`; `change` fires at the fill, not on leaving the field | not built yet |
| `gaps-in-use` | no canvas, popover or worker from a blob | not built yet |
| `language` | one locale, no time zones, no word or slash dates, no `crypto.subtle` | not built yet |
| `platform` | the names it lists | not built yet |
| `timing` | a frame runs after a zero timeout; an uncaught error in a listener is not told to `window` | not built yet |
