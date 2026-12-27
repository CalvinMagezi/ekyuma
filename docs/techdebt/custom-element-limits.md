# Web components: what is missing

A form that a page sends the browser's own way (no script cancels `submit`) leaves out what custom
elements add: the values of form-associated elements and anything a `formdata` listener appends.
`new FormData(form)` in a script has both, so pages that send what they build themselves are right.
Fixing it means the session asking the page for the extra pairs before it builds the request.

Validity is only partly kept: a form asks its custom elements, but native fields always answer that
they are valid and `setCustomValidity` on them does nothing.

Also not there: `formResetCallback`, `formAssociatedCallback`, `formDisabledCallback`,
`adoptedCallback`, form-associated elements in `form.elements`, the `ElementInternals` and
`FormDataEvent` globals, the `:defined` selector in `querySelector`, customised built-in elements
(`is="..."`), and event retargeting at a shadow boundary.

More than eight callbacks deep, an upgrade waits for the outer ones to finish, where a browser runs
it at once.
