# Smaller page features that only go part of the way

- A canvas takes 2D drawing calls and draws nothing. `toDataURL` answers an empty address, `toBlob`
  answers null and there is no WebGL. A chart does not show in a screenshot.
- `window.someId` is set up before each script runs. An element added later by a timer or an event
  handler is found with `getElementById`, not by its bare name.
- `CSS.supports` judges the property name only, not the value.
- `elementFromPoint` does not work out stacking order: of the elements at a point, the last in the
  document wins.
- `XMLSerializer` does not invent namespace prefixes, and `Range` cannot change the document
  (`deleteContents`, `insertNode`, `surroundContents`).
- Still not there: popovers, filling a `contenteditable`, a worker made from a blob address and
  `beforeinput`.
