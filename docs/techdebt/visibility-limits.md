# The `hidden` mark is a good guess, not what a browser drew

A snapshot styles the page with the screenshot engine and marks `hidden` what `display: none` or
`visibility: hidden` keeps from view. It only marks: everything is still listed and can still be
acted on, so a wrong answer never takes a control away. What the mark gets wrong:

- **Not marked, though a person cannot see it:** `opacity: 0`, a size of zero, clipping, things moved
  off the screen or covered by others. Real boxes are the fix.
- **Marked, though a browser would show it:** anything revealed by an animation or a transition, by
  `:hover`, `:focus` or `:target`, by `:has()` (the engine drops the whole rule), or by a preference
  such as reduced motion.
- **Container queries are asked of the window.** The engine answers none, so each is read as a media
  query. That is right for the container that holds a whole app, and can be wrong either way for a
  narrow panel inside one. A query by name alone, or about style or scrolling, is not applied.
- **The window is always 1280 by 800**, as `window.innerWidth` is. A `screenshot` of another width can
  show a different menu from the one the snapshot marks.
- Popovers are never marked, because whether one is open is not tracked.
- A name leaves out words hidden by attribute or by stylesheet, so it has the same blind spots as the
  mark above.
- The sign-in step and the picture still go by the page's attributes alone, and the picture still
  applies a sheet whatever its `media` says.

- A sheet that a script puts in place when it arrives is read only for the two common spellings,
  `onload="this.media=..."` and `onload="this.rel='stylesheet'"`.

A build without the `screenshot` feature never applies stylesheets, and neither does a page past
20,000 elements or 2 MB of CSS written in the page. A linked sheet that would pass 2 MB, or whose
nested rules multiply past 512, is left out and counted with the sheets that could not be had, so
marks can then be wrong either way. The `visibility` line says which it was. A sheet is fetched at the first snapshot, not when the page loads, so a run that goes
offline before its first snapshot does not get it.

The pass parses and styles the page again for every snapshot and every action by reference: a few
milliseconds on a small page, 8 ms with Bootstrap and about 200 ms at 20,000 elements, in a release
build on one cloud machine. The nesting limit stops the known way of writing a sheet that never
finishes. Past that only the lane's CPU cap stops a slow one, and it is off unless the host passes
`--max-cpu-secs`. Sheets
count against the run's requests and data, as in a browser. A page whose styles crash the engine now
does so at `snapshot`, not only at `screenshot`.

`getComputedStyle` knows what layout found, the element's own `style` and initial values. A value
that only a stylesheet sets (other than `display`, `visibility` and `position`) reads as the initial
one, and only `margin` and `padding` shorthands are taken apart.
