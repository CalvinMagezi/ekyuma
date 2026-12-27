# Which of a page's own elements are offered as controls is a guess

Besides links and form controls, a snapshot offers elements with a widget `role`, an `onclick`
attribute, a `tabindex`, a hand pointer (outermost element only), or, with scripts on, a press
listener, an `onclick` property or a React press prop. What the guess gets wrong:

- **Not offered:** an element pressed only through a listener on its parent, with no role and no hand
  pointer. So is one that has a press listener of its own and also holds other controls.
- **Offered, though pressing does nothing:** a box with a listener that only watches its children, or
  one kept in the tab order for scrolling.
- A pointer set only by `:hover` is not seen.

Close this when a way to press what is read (by its words) exists.
