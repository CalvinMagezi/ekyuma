# What uploads do not do yet

- A script can send an attached file only inside a `FormData`. It cannot read it, so a page that
  previews, resizes, hashes or cuts a file into chunks before sending it gets an error, and so does a
  `fetch` or XHR with the file as the whole body (the usual upload to a signed storage address).
- A script cannot rename an attached file: it is sent under the name the host gave.
- A Blob a script made from bytes cannot be uploaded (a resized photo, a generated PDF): Blobs here
  hold text, so it is refused rather than sent wrong. A preview address for an attached file loads
  nothing.
- A service worker is not asked about a request with a `FormData` body; it goes to the network.
- A lane holds at most 10 MiB of files, sent whole on the `init` line.
- A site the file was allowed to go to can show its contents back, and a snapshot or a recording
  then holds them. File contents are not blanked as secrets are.
- A script that sets a file box's value to empty, or resets its form, empties it; one that replaces
  the box with a copy does not move the file over.
- The `accept` attribute is not enforced (browsers treat it as a hint to the file picker), and there
  is no drag and drop.
