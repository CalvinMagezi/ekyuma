# Recording and replaying a run: what it leaves out

`ekyuma --record FILE` keeps every HTTP answer a run gets, and `ekyuma --replay FILE` gives them back
with no network: no name is looked up and no socket is opened.

**The file is as private as the account it was made with.** It has no request headers or bodies, no
cookie values, and the profiles' secrets are blanked where they are written as they are, as in an
address or a form, as in HTML or JSON, or in base64. A token a server gives is replaced by
`recorded` when something says it is one: a cookie, a credential header, a field, parameter or meta
tag with a name such as `access_token` or `csrf-token`, or the shape of a JWT (which keeps what it
says and loses its signature). It does have what the pages showed.

Still in the file: a token under a name not on that list (`tokens.rs`), one shorter than 12
characters, one with no digit or no letter, one with a dot in it found only in a page's text (such as
a link's parameter), one sent by the caller in the path of an address, one that was in an
earlier step's answer before anything named it, and anything personal a page or a JWT says. A
secret written some other way (in a picture, a compressed file, a page in UTF-16, split into pieces,
or with an HTML name such as `&pound;` beyond the five basic ones) is not found. A page that checks
the form of a token it was given can act differently in a replay.

- Requests are matched by method and address, in order, and not by their bodies. A step that sends
  something different gets the answer the recorded step got.
- A replayed WebSocket delivers each recorded message once the page has sent as many as it had sent
  when the message came, and the run has got as far (page time, the host's requests and the run's
  own), and in the order they came across sockets. What the
  page sends is not compared. A replay that makes fewer requests of the worker can see a message
  later, and one that stops sooner not at all. A recording with WebSockets cannot be played by
  0.1.13 or before.
- A request that failed after its name was looked up (refused, cut off, a bad answer) fails the
  same way in a replay. A name that could not be looked up is not in the file: a replay says the
  recording has no answer to it.
- A recorded run and its replay keep their own time: it starts at the same instant and moves only by
  what the run does (timers, `wait`, `sign_in`), so `Date.now()`, cookie expiry and addresses with
  the time in them come out the same. Pages are always in UTC, whatever the machine's time zone,
  and `Math.random` is also the same from run to run. So in these
  runs a cookie does not expire just because the machine was slow, and a `wait` with timers and no
  socket does not take real time. The run's time budget is still real time, so a run near that
  limit can stop on one machine and not another.
- A recording made by 0.1.12 or before was not made this way: a page that puts the time in an
  address may not find its answer.
- A cookie or token a page's own script reads has the value `recorded`.
