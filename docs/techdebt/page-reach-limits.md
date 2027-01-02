# Smaller page features that only go part of the way

- A canvas takes 2D drawing calls and draws nothing. `toDataURL` answers an empty address, `toBlob`
  answers null and there is no WebGL. A chart does not show in a screenshot.
- An element's `id` is not a name on `window`. A browser keeps those names on an object above the
  window, and this engine does not let anything go there (`shim.js` says why). Names put on the
  window itself broke `var app = app || {}` and hid real window names, so none are.
- `CSS.supports` judges the property name only, not the value.
- `elementFromPoint` does not work out stacking order: of the elements at a point, the last in the
  document wins.
- `XMLSerializer` does not invent namespace prefixes, and `Range` cannot change the document
  (`deleteContents`, `insertNode`, `surroundContents`, `cloneContents`, `extractContents`) or
  compare points (`compareBoundaryPoints`, `comparePoint`, `isPointInRange`, `intersectsNode`).
  A selection has no `extend`, `modify` or `deleteFromDocument`. A range whose nodes are removed
  is held inside what is left, not moved as a browser moves it.
- `window` hears of errors thrown by scripts, listeners and timers, but there is no
  `unhandledrejection`.
- Still not there: popovers, a worker made from a blob address, and `beforeinput` on fields (an
  editable box has it, see `editable-limits.md`).
