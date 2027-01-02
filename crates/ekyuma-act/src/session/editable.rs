//! Typing into a box the page made editable (`contenteditable`): the composers that chat, mail and
//! post editors are built from.

use ekyuma_dom::NodeId;
use ekyuma_net::Resolve;
use ekyuma_script::Typed;
use ekyuma_snapshot::is_write_locked;

use super::scripts::{LISTEN_ACT_MS, SETTLE_ACT_MS};
use super::{ActError, Outcome, Session};

impl<R: Resolve> Session<R> {
    /// Type `text` over all that the box holds. A secret is never typed here: what is written in
    /// an editable box is part of the page, where its scripts and the next snapshot read it.
    pub(super) fn fill_editable(&mut self, id: NodeId, text: &str) -> Result<Outcome, ActError> {
        self.require_unlocked(id)?;
        if self.runtime.is_none() {
            if let Some(page) = self.page.as_mut() {
                page.document
                    .set_text_content(id, text)
                    .map_err(|_| ActError::NotApplicable("the page is too large to write in"))?;
            }
            return Ok(self.outcome(false));
        }
        if self.focus_field(id)? {
            return Err(ActError::PageMoved);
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
        // The page heard the focus and the selection, and may have put the box out of reach.
        self.require_reach(id, false)?;
        self.require_unlocked(id)?;
        let (typed, report) = self
            .with_runtime(|rt, net| {
                let (typed, mut r) = rt.type_editable(id, text, net);
                r.merge(rt.settle(SETTLE_ACT_MS, net));
                r.merge(rt.listen(LISTEN_ACT_MS, net));
                (typed, r)
            })
            .expect("checked");
        let navigated = self.after_scripts(report)?;
        match typed {
            Typed::Done => Ok(self.outcome(navigated || self.epoch != epoch)),
            Typed::Gone => Err(ActError::NotApplicable(
                "the page replaced the box when it was used; take a snapshot and fill it again",
            )),
            Typed::FocusMoved => Err(ActError::NotApplicable(
                "the page moved the cursor out of the box; take a snapshot to see where it went",
            )),
            Typed::Broke => Err(ActError::NotApplicable(
                "the page broke while the box was being written in; see the log",
            )),
        }
    }

    fn require_unlocked(&self, id: NodeId) -> Result<(), ActError> {
        let doc = &self.page.as_ref().ok_or(ActError::NoPage)?.document;
        if is_write_locked(doc, id) {
            return Err(ActError::Disabled);
        }
        Ok(())
    }
}
