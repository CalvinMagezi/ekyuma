# One-step sign-in: what it cannot do yet

`Session::sign_in` (the worker's `sign_in` op) is a set of rules about what a sign-in form looks like.

- Visibility is read from attributes, as in a snapshot. A form hidden only by a stylesheet counts as
  shown, so a page that keeps a hidden sign-up form beside its sign-in form answers `not_a_sign_in`.
- "Signed in" means the password box is gone and the status is not 401 or 403. A page that replaces
  its form with an error and no password box reads as signed in: look at the page afterwards.
- Without scripts, a form drawn by the page is not there, and the answer is `no_form`.
- It reads English button words ("Sign in", "Log in").
- It does not press "Continue with Google" and the like, type one-time codes or pass robot checks.
