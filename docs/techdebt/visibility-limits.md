# A snapshot knows what stylesheets hide, not everything a person cannot see

The snapshot styles the page with the screenshot engine and leaves out what `display: none` or
`visibility: hidden` keeps from view. It does not yet catch these, and lists such things as if they
were there:

- `opacity: 0`, a size of zero, clipping, things moved off the screen and things covered by others. A
  page can still place a control the agent may click and a person cannot see. Real boxes are the fix.
- `:has()` is not applied: the engine drops the whole rule. A rule that only hides then shows too much.
  One that hides something and shows it again through `:has()` hides what a browser would show.
- The window is always 1280 by 800, as `window.innerWidth` is. A `screenshot` of another width can
  show a different menu from the one the snapshot lists.
- Styles a script writes into a sheet (`insertRule`) are not seen. Some styling libraries do that.
- Whether a popover is open is not tracked, so popovers are always listed.
- A closed `<details>` still lists what is inside.
- A `<label>` or an `aria-labelledby` target gives its whole text, hidden parts included.
- The sign-in step and the picture still go by the page's attributes alone.

When `body` or `html` itself is hidden the page is taken to be waiting for something, and the
attributes alone are used. The `visibility` line says which was used. A build without the
`screenshot` feature never applies stylesheets.

The pass parses and styles the page again for every snapshot: about 2 ms on a small page and 8 ms
with Bootstrap, in a release build on one cloud machine. Stylesheets are fetched once per page, count
against the run's requests and data as they would in a browser, and a sheet that could not be had is
not asked for again until the next page. A page whose styles crash the engine now does so at
`snapshot`, not only at `screenshot`.
