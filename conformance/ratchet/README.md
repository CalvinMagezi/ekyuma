# The ratchet

`passing.txt` lists, one per line, every test that passes: `wpt/<path>`, `test262/<path>` or
`html5lib/<file>#<index>`. CI runs the corpus and fails if any listed test no longer passes, or if a
passing test is missing from the list when the runner is asked to update it.

**The list only grows.** To remove a line, say why in the pull request and get it approved. Making the engine
better means making this file longer.

The runners are added in stage E2 and E3. Until then the file is empty.
