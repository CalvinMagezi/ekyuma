//! Structure, not pixels: what a page offers an agent, as a tree of roles, names, states and
//! references.
//!
//! Every string in a snapshot came from a page and is untrusted. Hidden content (the `hidden`
//! attribute, `aria-hidden`, inline `display:none` or `visibility:hidden`, scripts, styles,
//! comments) never appears. Until layout lands, visibility comes from those attributes alone and the
//! snapshot says so in [`Snapshot::visibility`].

mod audit;
mod build;
mod diff;
mod names;
mod render;
mod text;
mod widgets;

pub use audit::{Finding, audit};
pub use build::{Overrides, Styled, Value, is_placed, is_shown, snapshot};
pub use diff::{Diff, diff};
pub use render::{View, full, render, view};
pub use text::shown_text;
pub use widgets::{is_disabled, is_editable, is_write_locked};

use std::collections::HashMap;

use ekyuma_dom::NodeId;

/// One thing on the page. `reference` is set on what an agent can act on.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapNode {
    pub role: &'static str,
    pub name: String,
    pub reference: Option<String>,
    /// What a field holds. A secret is shown as `[secret:<name>]`, never as its value.
    pub value: Option<String>,
    pub checked: Option<bool>,
    pub level: Option<u8>,
    pub href: Option<String>,
    pub disabled: bool,
    pub required: bool,
    /// The page's stylesheets keep it from view.
    pub hidden: bool,
    /// `selected`, `expanded`, `collapsed`, `pressed`, `current`: what the page says of a widget.
    pub states: Vec<&'static str>,
    /// Something to tell a control with no name apart by: its `id` or first class.
    pub hint: Option<String>,
    pub children: Vec<SnapNode>,
}

impl SnapNode {
    pub(crate) fn new(role: &'static str, name: String) -> Self {
        Self {
            role,
            name,
            reference: None,
            value: None,
            checked: None,
            level: None,
            href: None,
            disabled: false,
            required: false,
            hidden: false,
            states: Vec::new(),
            hint: None,
            children: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    /// The page URL in display form (`ekyuma_net::display_url`).
    pub url: String,
    pub title: Option<String>,
    /// Which navigation this snapshot belongs to. References carry it, so a reference from an
    /// earlier page is recognised as stale.
    pub epoch: u32,
    pub visibility: String,
    pub nodes: Vec<SnapNode>,
    pub(crate) refs: HashMap<String, NodeId>,
}

impl Snapshot {
    /// The DOM node a reference names, or why it cannot be used.
    pub fn resolve(&self, reference: &str) -> Result<NodeId, RefError> {
        if let Some(id) = self.refs.get(reference) {
            return Ok(*id);
        }
        let epoch = reference
            .strip_prefix('e')
            .and_then(|r| r.split_once('-'))
            .and_then(|(e, _)| e.parse::<u32>().ok());
        match epoch {
            Some(e) if e != self.epoch => Err(RefError::Stale),
            Some(_) => Err(RefError::Unknown),
            None => Err(RefError::Malformed),
        }
    }

    pub fn reference_count(&self) -> usize {
        self.refs.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefError {
    /// From an earlier page: navigate happened since.
    Stale,
    /// From this page's epoch, but not in this snapshot (the element is gone or hidden).
    Unknown,
    Malformed,
}

impl std::fmt::Display for RefError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            RefError::Stale => "reference is from an earlier page; take a new snapshot",
            RefError::Unknown => "no such reference on this page",
            RefError::Malformed => "not a reference",
        })
    }
}

impl std::error::Error for RefError {}
