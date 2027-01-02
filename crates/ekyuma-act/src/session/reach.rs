//! Whether a person could use what an agent is about to use. A browser hands a click to what is
//! on top and in view, and a test that passes on a control nobody could reach has tested nothing.
//!
//! What is judged: hidden by a stylesheet, inside `inert`, behind a modal dialog, and, for a
//! click, `pointer-events: none`. What is not: something lying over it (`docs/techdebt`). The
//! caller can insist with `force`, since what stylesheets hide is a good guess and not a drawing.

use ekyuma_dom::NodeId;

use super::{ActError, Session};
use ekyuma_net::Resolve;

impl<R: Resolve> Session<R> {
    /// Let the next actions use what a person could not.
    pub fn set_force(&mut self, force: bool) {
        self.force = force;
    }

    /// `pointer` is for what is done with the mouse.
    pub(super) fn require_reach(&self, id: NodeId, pointer: bool) -> Result<(), ActError> {
        if self.force {
            return Ok(());
        }
        let Some(page) = &self.page else {
            return Err(ActError::NoPage);
        };
        let doc = &page.document;
        // A file box is hidden on most sites and filled all the same.
        if doc.tag(id) == Some("input")
            && doc
                .attr(id, "type")
                .is_some_and(|t| t.eq_ignore_ascii_case("file"))
        {
            return Ok(());
        }
        let (hidden, dead) = &self.out_of_reach;
        if hidden.contains(&id) {
            return Err(ActError::Blocked("the page's styles hide it"));
        }
        let modal = self.runtime.as_ref().and_then(|rt| rt.modal());
        let (mut in_modal, mut at) = (false, Some(id));
        while let Some(n) = at {
            if doc.attr(n, "inert").is_some() {
                return Err(ActError::Blocked("the page has made it inert"));
            }
            in_modal |= Some(n) == modal;
            at = doc.parent(n).or_else(|| doc.shadow_host(n));
        }
        if modal.is_some() && !in_modal {
            return Err(ActError::Blocked("a dialog is open in front of it"));
        }
        if pointer && dead.contains(&id) {
            return Err(ActError::Blocked("it lets the pointer pass through"));
        }
        Ok(())
    }

    /// What a person could have typed: no more than `maxlength`, counted as a browser counts.
    pub(super) fn within_length(&self, id: NodeId, text: &str) -> String {
        let most = self.page.as_ref().and_then(|p| {
            let doc = &p.document;
            let takes = doc.tag(id) == Some("textarea")
                || matches!(
                    doc.attr(id, "type")
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str(),
                    "" | "text" | "search" | "url" | "tel" | "email" | "password"
                );
            doc.attr(id, "maxlength")
                .filter(|_| takes)
                .and_then(|m| m.trim().parse::<usize>().ok())
        });
        let Some(most) = most else {
            return text.to_owned();
        };
        let mut length = 0;
        text.chars()
            .take_while(|c| {
                length += c.len_utf16();
                length <= most
            })
            .collect()
    }

    /// Say which parts of this page the engine leaves empty, so that a test which finds nothing
    /// there knows why.
    pub(super) fn note_what_is_not_loaded(&mut self) {
        let Some(page) = &self.page else {
            return;
        };
        let doc = &page.document;
        let shown = |tag: &str| {
            doc.elements_by_tag(tag)
                .into_iter()
                .any(|id| ekyuma_snapshot::is_placed(doc, id))
        };
        let notes: Vec<&str> = [
            (
                "iframe",
                "the page has a frame, whose page is not loaded here",
            ),
            ("canvas", "the page has a canvas, which is not drawn here"),
            ("video", "the page has a video, which does not play here"),
            ("audio", "the page has audio, which does not play here"),
        ]
        .into_iter()
        .filter(|(tag, _)| shown(tag))
        .map(|(_, note)| note)
        .collect();
        for note in notes {
            self.console("unsupported", note);
        }
    }
}
