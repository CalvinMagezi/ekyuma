# A server that says a password back: what still gets through

Once a secret has been sent, the policy door takes it out of every later answer of the run: bodies,
header values, addresses a redirect led to and socket messages. The page reads `[secret:pass]`.

What this does not reach:

- A password shorter than six characters, or one plain word of fewer than sixteen letters, is left
  alone. `password` or `admin` is also part of ordinary markup and scripts, and replacing it there
  would break the page. A user name (the secret labelled `user`) is never taken out: pages are meant
  to say who is signed in.
- A server that changes the value before saying it back (upper case, reversed, one character at a
  time, its own encoding) is not recognised. A page's scripts choose what they ask for, so an
  endpoint like that on an allowed origin still gives the value away.
- A message split over two socket frames is joined first, but a value split over two messages is not.
- An answer that came before the secret was first sent is not cleaned. A page that shows a stored
  password without being sent one is read as it is.
