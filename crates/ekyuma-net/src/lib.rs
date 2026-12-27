//! The policy door: the only way the engine reaches the network.
//!
//! Nothing here opens a socket. The door decides whether a URL may be fetched, which address the
//! connection must use, and whether the run still has request, byte and time budget. A connector (a
//! later slice) accepts only a [`Pinned`] value, and only the [`Door`] can make one.
//!
//! Time, and the answers to DNS questions, come from the caller, so a recorded run replays the same
//! way.

pub mod addr;
mod budget;
mod door;
mod link;
mod policy;
mod redact;
mod refusal;
mod resolve;

pub use budget::{Budget, Share};
pub use door::{Door, Pinned};
pub use link::{Link, LinkDown, Network};
pub use policy::{Origin, Policy, Scheme, Scope, Target};
pub use redact::{display_url, looks_like_token, redact_places, redact_url, sensitive_name};
pub use refusal::Refusal;
pub use resolve::{Resolve, ResolveFailure, StaticResolver};
