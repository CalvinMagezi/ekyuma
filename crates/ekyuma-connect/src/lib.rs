//! The connector: the one place the engine dials a socket.
//!
//! It accepts a [`Pinned`] from the policy door and connects to that address and no other. It sends
//! the URL's host as the `Host` header and the TLS name, speaks HTTP/1.1 with `Connection: close`
//! and no compression (the byte count is the byte count), reads the body through the door's byte
//! budget, and never follows a redirect by itself: [`Connector::get`] asks the door for each hop.
//!
//! Time comes from a [`Clock`] the caller supplies, so a recorded run replays the same budget.

mod cache;
mod clock;
mod connector;
mod cors;
mod echo;
mod http;
mod ledger;
mod system_resolver;
mod tape;
mod text;
mod tls;
mod tokens;
mod unpack;
mod ws;

pub use clock::{Clock, FixedClock, MonotonicClock, SteppedClock};
pub use connector::{
    CacheUse, Connector, CookieStore, FetchError, Method, Request, Response, Step,
};
pub use cors::{Asker, Blocked, Credentials, Mode, Tainting, forbidden_header};
pub use ledger::{Keeping, Spent, address_key};
pub use system_resolver::SystemResolver;
pub use tape::{Exchange, Failure, Frame, Heard, Tape};
pub use text::decode;
pub use ws::{
    MAX_MESSAGE as WS_MAX_MESSAGE, Message as WsMessage, WebSocket, accept_key as ws_accept_key,
    upgrade_origin_url,
};
