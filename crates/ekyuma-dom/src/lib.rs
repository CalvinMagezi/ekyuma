//! A page: fetched through the policy door, decoded, and parsed into an arena DOM.
//!
//! The DOM is plain data in a `Vec`, addressed by [`NodeId`], so it can be cloned, compared and
//! serialised, and so a page forked into a lane copies cheaply. Nothing in this crate runs page
//! code, and every string in a [`Document`] came from the page and is untrusted.

mod dom;
mod edit;
mod geometry;
mod page;
mod parse;
mod select;
mod shadow;
mod sheets;
mod validity;

pub use dom::{Document, Element, Namespace, NodeId, NodeKind};
pub use edit::{EditError, MAX_NODES};
pub use ekyuma_connect::decode;
pub use geometry::{ElementBox, Window};
pub use page::{
    LoadError, Page, Reply, TextError, fetch_bytes, fetch_text, is_html, load, load_reply,
    load_request, page_from, page_of,
};
pub use parse::{MAX_DEPTH, ParseError, parse_html};
pub use select::{AsWritten, FieldState, Selector, SelectorError};
pub use validity::{Held, faults};
