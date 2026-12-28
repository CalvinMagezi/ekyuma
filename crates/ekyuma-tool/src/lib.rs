//! The worker a host starts. It reads one JSON request per line on stdin and writes one JSON reply
//! per line on stdout, over one lane's [`Session`]. Nothing else is written to stdout, and nothing
//! to stderr that came from a page or from a secret.
//!
//! A request a page does not let finish is answered `page_crashed` or `page_hung`, and the run goes
//! on with a new lane (see `supervise.rs`).
//!
//! The protocol is versioned ([`PROTOCOL`]). The first line the worker writes is
//! `{"hello":"ekyuma","protocol":N,"version":"X.Y.Z"}`; a host that does not know `N` must stop.
//! Recorded transcripts in `conformance/protocol/` pin the exact shape, and both this repository and
//! the host replay them.

mod branches;
mod check;
mod layout;
mod protocol;
mod server;
mod speed;
mod supervise;
mod tape;
mod worker;

pub use protocol::{PROTOCOL, Request, hello_line};
pub use server::{Limits, serve, serve_taped};
pub use tape::TapeFile;
pub use worker::run_worker;
