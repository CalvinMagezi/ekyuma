# WebSocket limits

What `WebSocket` does and does not do in a page that runs scripts (0.1.4).

- The handshake key comes from the run's clock and the masking key from a counter, never from the
  machine, so a run replays. Neither protects anything (the mask only exists so proxies do not
  misread frames). A server that insists on random-looking keys would see the pattern.
- A page cannot send binary data (`ArrayBuffer`, typed arrays): the shim throws a `TypeError`.
  Receiving binary works as an `ArrayBuffer` when the page set `binaryType = 'arraybuffer'`;
  otherwise the page gets a `Blob`.
- No `permessage-deflate`, no extensions. A server that insists on them fails the handshake.
- A socket is listened to only while a call from the host is running (`open`, `act`, `snapshot`,
  and `wait`). Between calls a server's messages wait in the kernel buffer, so a page does not see
  one until the next call. That keeps the run single-threaded and deterministic.
- 1 MiB per message and the lane's byte budget apply; going over ends the socket.
