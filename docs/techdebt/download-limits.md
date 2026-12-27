# What downloads do not do yet

- A file is held in memory until the lane closes, at most the bytes the host allowed for the run.
- Only secrets written plainly in a file are blanked. A PDF or a zip packs its text, so a login a site
  echoes into one is not seen. A blanked file no longer matches the site's bytes (`altered` says so),
  and a short secret could match by chance inside a binary file.
- Files a page script makes itself (`blob:` and `data:` links, the usual client-side CSV export) are
  not kept.
- A file a service worker answers with is still `not_html`, and a `download` link goes to the network,
  not through the worker.
- Blanking secrets in a large file takes many times its size in memory, which is why a run holds at
  most 16 MiB of files.
- The answer to a request that carried a login is never kept as a file.
- A `download` link to another origin is followed as an ordinary link, as browsers do.
