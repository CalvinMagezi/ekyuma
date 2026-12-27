//! What a session does when its process is copied to make a branch. The copy itself (`ekyuma-fork`)
//! takes everything in memory with it. What is left to do here is what memory does not settle: the
//! run's allowance is shared out rather than doubled, and connections that are open belong to one
//! side only.

use ekyuma_net::{Resolve, Share};

use super::Session;

impl<R: Resolve> Session<R> {
    /// What one of `parts` equal parts of the unused allowance comes to.
    pub fn budget_share(&self, parts: u32) -> Share {
        self.door.budget().unused().one_of(parts)
    }

    /// What this session has not spent of its allowance.
    pub fn budget_unused(&self) -> Share {
        self.door.budget().unused()
    }

    /// Take a branch's share out of this session's allowance.
    pub fn give_to_branch(&mut self, share: Share) {
        self.door.budget_mut().take(share);
    }

    /// Put back what a branch did not spend.
    pub fn take_back_from_branch(&mut self, share: Share) {
        self.door.budget_mut().give_back(share);
    }

    /// Write down that the lane was branched.
    pub fn note_fork(&mut self, branches: &[String]) {
        self.log_action("fork", &branches.join(" "));
    }

    /// Make this session the branch called `name`, allowed `share`. Only the copied process calls
    /// this: called on the original it would cut the original's own connections.
    pub fn become_branch(&mut self, name: &str, share: Share) {
        self.branch = true;
        self.door.budget_mut().keep_only(share);
        // Both processes hold these sockets, and two writers would break the connection for both.
        // Dropping one closes this process's handle and sends nothing, so the original keeps it.
        // The page here is told its connection was lost the next time it is listened to.
        for socket in self.sockets.values_mut() {
            *socket = None;
        }
        self.log_action("branch", name);
    }
}
