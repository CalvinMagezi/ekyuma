# Recording and replaying a run: what it leaves out

`ekyuma --record FILE` keeps every HTTP answer a run gets, and `ekyuma --replay FILE` gives them back
with no network: no name is looked up and no socket is opened.

**The file is as private as the account it was made with.** It has no request headers or bodies, no
cookie values, and the profiles' secrets are blanked where they are written as they are, as in an
address or a form, as in HTML or JSON, or in base64. It does have what the pages showed, and any token a
server put in an answer. A secret written some other way (in a picture, a compressed file, a page in
UTF-16, split into pieces, or with an HTML name such as `&pound;` beyond the five basic ones) is not
found.

- Requests are matched by method and address, in order, and not by their bodies. A step that sends
  something different gets the answer the recorded step got.
- WebSockets are not recorded, and a replayed run cannot open one.
- A request that failed when recording (refused, dropped, no such host) is not in the file. A replay
  says the recording has no answer to it, or gives the answer a later try of the same address got.
- The clock is the machine's. A page that shows the time, or acts on it, can differ between runs.
  `Math.random` is already the same from run to run.
- A cookie a page's own script reads has the value `recorded`.
