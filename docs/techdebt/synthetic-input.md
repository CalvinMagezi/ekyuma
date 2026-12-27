# Clicks and typing are a short version of what a browser sends

The agent's click, fill and press tell a page the events most pages listen for. They leave out:

- Coordinates. Every mouse event says 0, 0, so a slider or a canvas cannot be worked.
- One key per character. Typing is one keydown named `Unidentified`, one `input` and one keyup, so a
  field that filters characters as they are typed sees only the result.
- Tab does not move the focus by itself.
- A closed dialog opened with `showModal` does not make the rest of the page inert.
- `prompt` can only be answered with its own default.
- Required fields and patterns are not checked before a form is sent.

Fix each when a real page needs it.
