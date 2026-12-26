# Recording and replaying a run: what it leaves out

`ekyuma --record FILE` keeps every HTTP answer a run gets, and `ekyuma --replay FILE` gives them back
with no network: no name is looked up and no socket is opened.

**The file is as private as the account it was made with.** It has no request headers or bodies, no
cookie values and none of the profiles' secrets in the spellings the log blanks. It does have what the
pages showed, and any token a server put in an answer. A secret a server sends back compressed inside a
file, or encoded some other way, is not found.

- Requests are matched by method and address, in order, and not by their bodies. A step that sends
  something different gets the answer the recorded step got.
- WebSockets are not recorded, and a replayed run cannot open one.
- A request that failed when recording (refused, dropped, no such host) is not in the file, so a replay
  says the recording has no answer to it.
- The clock is the machine's. A page that shows the time, or acts on it, can differ between runs.
  `Math.random` is already the same from run to run.
- A cookie a page's own script reads has the value `recorded`.
