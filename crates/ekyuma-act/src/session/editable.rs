//! Typing into a box the page made editable (`contenteditable`): the composers that chat, mail and
//! post editors are built from.

use ekyuma_dom::NodeId;
use ekyuma_net::Resolve;

use super::scripts::{LISTEN_ACT_MS, SETTLE_ACT_MS};
use super::{ActError, Outcome, Session};

impl<R: Resolve> Session<R> {
    /// Type `text` over all that the box holds. A secret is never typed here: what is written in
    /// an editable box is part of the page, where its scripts and the next snapshot read it.
    pub(super) fn fill_editable(&mut self, id: NodeId, text: &str) -> Result<Outcome, ActError> {
        if self.runtime.is_some() && self.focus_field(id)? {
            return Err(ActError::PageMoved);
        }
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        if doc.attr(id, "aria-disabled") == Some("true")
            || doc.attr(id, "aria-readonly") == Some("true")
        {
            return Err(ActError::Disabled);
        }
        if self.runtime.is_none() {
            if let Some(page) = self.page.as_mut() {
                page.document
                    .set_text_content(id, text)
                    .map_err(|_| ActError::NotApplicable("the page is too large to write in"))?;
            }
            return Ok(self.outcome(false));
        }
        // Selected first and typed after, so that an editor has heard of the selection.
        let epoch = self.epoch;
        let report = self
            .with_runtime(|rt, net| {
                let mut r = rt.select_editable(id, net);
                r.merge(rt.settle(SETTLE_ACT_MS, net));
                r
            })
            .expect("checked");
        if self.after_scripts(report)? || self.epoch != epoch {
            return Err(ActError::PageMoved);
        }
        let (typed, report) = self
            .with_runtime(|rt, net| {
                let (typed, mut r) = rt.type_editable(id, text, net);
                r.merge(rt.settle(SETTLE_ACT_MS, net));
                r.merge(rt.listen(LISTEN_ACT_MS, net));
                (typed, r)
            })
            .expect("checked");
        let navigated = self.after_scripts(report)?;
        if !typed {
            return Err(ActError::NotApplicable(
                "the page replaced the box when it was used; take a snapshot and fill it again",
            ));
        }
        Ok(self.outcome(navigated || self.epoch != epoch))
    }
}
