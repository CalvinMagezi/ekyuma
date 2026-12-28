# What a saved check can still get wrong

`save_check` judges what it writes by shape and by what the run typed. These get past it:

- A word on a page, or in an address, that is a person's name or otherwise private without looking
  so. A test account with made-up data is the fix, and reading the file before it is committed.
- A name the page builds from what was typed in a way that shares no whole word with it, such as
  initials.
- `keep` is what the caller says is not private, and the caller is often a model.

And it holds back more than it has to:

- A button whose name has a long number in it (`Delete invoice 100231`) is refused, not named by part,
  because a part can match a different button. `keep` allows it.
- A check cannot upload a file, so a run that attached one has to leave that step out.
- What an agent only read (`snapshot`, `wait`) is not a step. The check waits for each thing it needs,
  so a run that depended on a fixed pause may need an `expect` added by hand.
- Typing into the same box twice is saved as two steps.

A thing told apart only by its number is still the wrong one if its likes changed places.
