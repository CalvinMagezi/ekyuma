# What uploads do not do yet

- Page scripts do not see an attached file: `input.files` is empty and `new FormData(form)` leaves it
  out, so an app that uploads with `fetch` or `XMLHttpRequest` sends no file. Only a form the browser
  itself submits carries one.
- A lane holds at most 10 MiB of files, sent whole on the `init` line.
- A site the file was allowed to go to can show its contents back, and a snapshot or a recording
  then holds them. File contents are not blanked as secrets are.
- A script that sets a file box's value to empty, or resets its form, empties it; one that replaces
  the box with a copy does not move the file over.
- The `accept` attribute is not enforced (browsers treat it as a hint to the file picker), and there
  is no drag and drop.
