# A server that says a password back: what still gets through

Once a secret has been sent, the policy door takes it out of every later answer of the run: bodies,
headers, addresses a redirect led to and socket messages. The page reads `[secret:pass]`. From then
on a page's `Range` header is not passed on, and a form that holds such a label is not sent.

What this does not reach:

- A password shorter than six characters, or one plain word or number of fewer than sixteen
  characters, is left alone. `password` or `123456` is also part of ordinary markup and scripts, and
  replacing it there would break the page. A user name (the secret labelled `user`) is never taken out: pages are meant
  to say who is signed in.
- A server that changes the value before saying it back (upper case, reversed, one character at a
  time, its own encoding) is not recognised. A page's scripts choose what they ask for, so an
  endpoint like that on an allowed origin still gives the value away.
- The replacement itself answers a guess. A page's script that has a list of likely passwords can
  send the list to an endpoint that repeats it and see which line came back changed. A password from
  a password manager is on no such list; a short PIN is.
- A page chooses how the value is framed in a request it writes. It is encoded in a form or JSON
  body, but a server that splits other text apart gives back pieces that are not recognised.
- A message split over two socket frames is joined first, but a value split over two messages is not.
- An answer that came before the secret was first sent is not cleaned. A page that shows a stored
  password without being sent one is read as it is.
- Looking for the value costs memory: up to about nine times an answer's size while it is read, in a
  run that has sent a password. A very large answer full of escapes could press a phone's limit.
- A script that reads a label out of the page and posts it itself sends the label. Only the engine's
  own form sending refuses.
