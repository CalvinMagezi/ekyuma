# Why is this app slow or heavy?

One request answers it. Open the page (sign in first if it needs it), then ask:

```json
{"op": "speed"}
{"op": "speed", "url": "https://app.example.com/stock", "baseline": {"page": "..."}}
```

`speed` loads the page as a first visit: nothing cached, no service worker, cookies and storage
kept. Run with `policy.scripts` on, or script files are not counted. The requests are real and count
against the run's budgets.

| Field | What it is | Default |
|---|---|---|
| `url` | The page to visit | the open one |
| `width` | The window's width, 200 to 1920. Scripts and `@media` rules see it, pictures are chosen for it, and the window is put back afterwards | 390, a phone |
| `pictures` | Also fetch the pictures and fonts a browser would | `true` |
| `baseline` | The `baseline` of an earlier answer, or that whole answer | none |

## What the answer holds

- `summary`: one sentence with the weight and the time on 3g.
- `findings`: what to fix, each with the files concerned, and the saving where it can be worked out.
- `any_browser`: properties of the site, which hold in a real browser. Weight by kind, the
  heaviest files, what holds back the first paint, what a service worker downloads on top, and
  estimated seconds on `3g` and `2g`.
- `ekyuma_only`: measured on this machine. Slowest requests, failures, page errors.
- `notes`: what was left out, and why.
- `changes`: with a baseline, what was added, removed, grew, shrank or newly blocks.
- `baseline`: keep it and send it next time. A file whose content hash changed is still matched.

## Which numbers to trust

Sizes are what crossed the wire, with their headers and gzip, without TLS. On HQ's own web app (a
React app with a service worker) the files and bytes came within 3% of what Chromium downloaded,
web fonts aside. A browser that is sent Brotli gets less.

The seconds are worked out, not measured: round trips and bytes on a plainly bad line (3g: 400 ms,
50 kB a second; 2g: 800 ms, 12.5 kB a second). They leave out the server's thinking time and the
phone's time to run scripts, so a real phone takes longer. Use them to compare one build with
another, and to see which files the time goes on.

Times in `ekyuma_only` are from the machine Ekyuma runs on. They show a slow endpoint. They do not
show what a user far from the server waits.

What it does not see is in [techdebt/speed-limits.md](techdebt/speed-limits.md).
