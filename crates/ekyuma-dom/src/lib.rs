//! A page: fetched through the policy door, decoded, and parsed into an arena DOM.
//!
//! The DOM is plain data in a `Vec`, addressed by [`NodeId`], so it can be cloned, compared and
//! serialised, and so a page forked into a lane copies cheaply. Nothing in this crate runs page
//! code, and every string in a [`Document`] came from the page and is untrusted.

mod dom;
mod edit;
mod page;
mod parse;
mod select;
mod text;

pub use dom::{Document, Element, Namespace, NodeId, NodeKind};

/// The elements a page's styles keep from view.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Unseen {
    /// Not there at all (`display: none`), with everything inside.
    pub gone: std::collections::HashSet<NodeId>,
    /// Takes its place but cannot be seen (`visibility: hidden`). What is inside may set itself
    /// visible again, so each element answers for itself.
    pub invisible: std::collections::HashSet<NodeId>,
}
pub use edit::{EditError, MAX_NODES};
pub use page::{LoadError, Page, TextError, fetch_bytes, fetch_text, load, load_request};
pub use parse::{MAX_DEPTH, ParseError, parse_html};
pub use select::{Selector, SelectorError};
pub use text::decode;
