# Writing in an editable box is a short version of a browser's editing

`fill` on a `contenteditable` box selects all it holds, tells the page with `beforeinput`, and if the
page leaves the edit to the browser, puts the text there and fires `input`. Checked against Chromium
in `conformance/compare/compose.html`, and by hand with ProseMirror, TipTap, Lexical, Slate and
Quill. What is left out:

- **Only the whole box is replaced.** There is no typing at a place in the text, no key that edits
  (`press` of a letter or Backspace says so), and no bold, lists or other commands
  (`execCommand` is not there).
- **Enter starts a new paragraph** when the page leaves it alone. Shift+Enter cannot be asked for.
  Nested inline elements at the caret are not split. In a `plaintext-only` box Chromium puts a
  line break in the text instead, and here it is a new `<div>`.
- **The markup after a fill can differ**: two lines in a `<pre>` or a `<span>` box make new
  elements where Chromium writes `<br>`, formatting around the old words is dropped, and a
  trailing space stays a plain space.
- **`<body contenteditable>` is not offered**, and an editable heading, cell or list item keeps
  what it is and is marked `editable`.
- **No `textInput` event and no composition events.** An editor that listens only for those hears
  the `input` event and the change in the page.
- **An editor in a frame** (TinyMCE's classic mode, CKEditor 4) is not reached, as no frame is.
- **`designMode`** is not read.
- **`fill_secret` is refused.** What is in an editable box is page text, which scripts and the next
  snapshot read.

Close each when a real page needs it.
