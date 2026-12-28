# Web Crypto offers only part of the standard

`crypto.subtle` digests (SHA-1, SHA-2), makes and checks HMAC, derives with PBKDF2 and checks RSA
and ECDSA signatures made elsewhere. It does not encrypt or decrypt, sign with a private key, agree
keys (ECDH), derive with HKDF, or read `spki` and `pkcs8` keys. Each of those rejects with
`NotSupportedError`, which shows in `problems` if the page does not catch it.

Random values come from the run's seed, as everything random here does, so keys a page makes are
repeatable. Do not use a run to make a key that must stay secret.

`BroadcastChannel` and `navigator.locks` reach the one page. A service worker does not hear them.
