# Browser history: what it does not do

- `history.go()`, `history.go(0)` and `location.reload()` do nothing.
- Going back to another document fetches it again with `GET`, including one that answered a form.
  There is no page cache, so fields and the page's own memory start over.
- The run keeps 50 entries and 8 MB of page state between them. A page's `history.length` can read
  higher than that until it next moves.
- The address shown to a caller leaves the fragment out, as it always has: fragments can carry
  tokens. On an app that routes by fragment, the screen text is what says where you are.
- Storage is carried between documents, but history does not survive the run.
