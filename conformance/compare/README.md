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
| `dom` | an element's `id` is not a name on `window`; an editable box cannot be filled | `docs/techdebt/page-reach-limits.md` |
| `events` | no `beforeinput`; `change` fires at the fill, not on leaving the field | not built yet |
| `gaps-in-use` | no popover or worker from a blob | not built yet |
| `language` | French and German are written as English, and currencies and lists as `en-US` writes them | English only |
| `platform` | the names it lists | not built yet |
| `timing` | a frame runs after a zero timeout | not built yet |
