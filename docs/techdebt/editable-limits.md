# Writing in an editable box is a short version of a browser's editing

`fill` on a `contenteditable` box selects all it holds, tells the page with `beforeinput`, and if the
page leaves the edit to the browser, puts the text there and fires `input`. Checked against Chromium
in `conformance/compare/compose.html`, and by hand with ProseMirror, TipTap, Lexical, Slate and
Quill. What is left out:

- **Only the whole box is replaced.** There is no typing at a place in the text, no key that edits
  (`press` of a letter or Backspace says so), and no bold, lists or other commands
  (`execCommand` is not there).
- **Enter starts a new line** when the page leaves it alone. Shift+Enter cannot be asked for.
  Nested inline elements at the caret are not split.
- **No `textInput` event and no composition events.** An editor that listens only for those hears
  the `input` event and the change in the page.
- **An editor in a frame** (TinyMCE's classic mode, CKEditor 4) is not reached, as no frame is.
- **`designMode`** is not read.
- **`fill_secret` is refused.** What is in an editable box is page text, which scripts and the next
  snapshot read.

Close each when a real page needs it.
