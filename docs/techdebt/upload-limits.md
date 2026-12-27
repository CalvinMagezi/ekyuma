# What uploads do not do yet

- Page scripts do not see an attached file: `input.files` is empty and `new FormData(form)` leaves it
  out, so an app that uploads with `fetch` or `XMLHttpRequest` sends no file. Only a form the browser
  itself submits carries one.
- A lane holds at most 10 MiB of files, sent whole on the `init` line.
- The `accept` attribute is not enforced (browsers treat it as a hint to the file picker), and there
  is no drag and drop.
