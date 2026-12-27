# What "could a person use this" does not see

An action is refused as `blocked` for a control that a stylesheet hides, that is inside `inert`,
behind a modal dialog, or (for a click) has `pointer-events: none`. A form with a field a browser
would refuse is not sent.

- **Something lying over a control is not seen.** A cookie banner or a full-screen overlay without a
  modal dialog or `inert` lets the click through here and stops it in a browser. This needs hit
  testing with the stacking order. Close it when layout can say what is on top at a point.
- **`opacity: 0`, zero size and off the screen** are not judged, as in `visibility-limits.md`.
- **What styles hide is a guess** (`visibility-limits.md`), so a control can be refused that a browser
  would show. `force` on the action uses it anyway. A build without `screenshot` applies no sheets.
- **A page's styles are read at the last snapshot or action**, so a listener that hides a control is
  seen at the next one.
- **`minlength` is judged against the value the page wrote**, not against whether a person typed: a
  value set by a script and too short holds the form here, where a browser sends it.
- **A `pattern` has no time limit of its own.** One that backtracks without end holds the lane, as
  a page's own regular expression can, until the host's limit ends it.
- **`innerText` ignores `text-transform` and `white-space`** other than in `pre` and `textarea`, and
  costs several times `textContent` on a long page.
- **Thousands of radios in one form** are judged slowly: each looks up its group again.
- **`:invalid`, `:valid` and the pop-up bubble** are not there.

Close `covered` in `conformance/compare/` with the first point.
