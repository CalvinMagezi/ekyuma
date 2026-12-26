# One-step sign-in: what it cannot do yet

`Session::sign_in` (the worker's `sign_in` op) is a set of rules about what a sign-in form looks like.

- Visibility is read from attributes, as in a snapshot. A form hidden only by a stylesheet counts as
  shown, so a page that keeps a hidden sign-up form beside its sign-in form answers `not_a_sign_in`.
- "Signed in" means the password box is gone, the login was not answered with a status of 400 or
  more, and the page offers no "Log in" or "Try again". A page that replaces its form with an error
  in other words still reads as signed in: look at the page afterwards.
- A signed-in page that keeps a "Log in" link reads as refused.
- Without scripts, a form drawn by the page is not there, and the answer is `no_form`.
- It reads English button words ("Sign in", "Log in").
- It does not press "Continue with Google" and the like, type one-time codes or pass robot checks.
- One action follows at most 16 clicks a page's script asks for. A page that needs more stops short.
- A page that sends the password while it is being typed counts as a try and answers `page_moved` if
  that leaves the page, even when the site let it in.
