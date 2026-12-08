//! A page: fetched through the policy door, decoded, and parsed into an arena DOM.
//!
//! The DOM is plain data in a `Vec`, addressed by [`NodeId`], so it can be cloned, compared and
//! serialised, and so a page forked into a lane copies cheaply. Nothing in this crate runs page
//! code, and every string in a [`Document`] came from the page and is untrusted.

mod dom;
mod page;
mod parse;
mod text;

pub use dom::{Document, Element, Namespace, NodeId, NodeKind};
pub use page::{LoadError, Page, load, load_request};
pub use parse::{MAX_DEPTH, ParseError, parse_html};
pub use text::decode;
