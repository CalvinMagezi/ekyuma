//! What a session does when its process is copied to make a branch. The copy itself (`ekyuma-fork`)
//! takes everything in memory with it. What is left to do here is what memory does not settle: the
//! run's allowance is shared out rather than doubled, and connections that are open belong to one
//! side only.

use ekyuma_net::{Resolve, Share};

use super::{DownloadShare, Session};

/// What a branch may still use: its part of the network budget and of the room for kept files.
#[derive(Debug, Clone, Copy)]
pub struct Allowance {
    pub net: Share,
    pub files: DownloadShare,
}

impl<R: Resolve> Session<R> {
    /// What one of `parts` equal parts of the unused allowance comes to.
    pub fn allowance_share(&self, parts: u32) -> Allowance {
        Allowance {
            net: self.door.budget().unused().one_of(parts),
            files: self.downloads.share(parts),
        }
    }

    /// What this session has not spent of its allowance.
    pub fn budget_unused(&self) -> Share {
        self.door.budget().unused()
    }

    /// Take a branch's share out of this session's allowance.
    pub fn give_to_branch(&mut self, share: Allowance) {
        self.door.budget_mut().take(share.net);
        self.downloads.lend(share.files);
    }

    /// A branch ended: put back what it did not spend of the network budget, and all the room for
    /// files it was lent, since its files went with it.
    pub fn take_back_from_branch(&mut self, unspent: Share, files: DownloadShare) {
        self.door.budget_mut().give_back(unspent);
        self.downloads.take_back(files);
    }

    /// Write down that the lane was branched.
    pub fn note_fork(&mut self, branches: &[String]) {
        self.log_action("fork", &branches.join(" "));
    }

    /// Make this session the branch called `name`, allowed `share`. Only the copied process calls
    /// this: called on the original it would cut the original's own connections.
    pub fn become_branch(&mut self, name: &str, share: Allowance) {
        self.branch = true;
        self.door.budget_mut().keep_only(share.net);
        self.downloads.keep_only(share.files);
        // Both processes hold these sockets, and two writers would break the connection for both.
        // Dropping one closes this process's handle and sends nothing, so the original keeps it.
        // The page here is told its connection was lost the next time it is listened to.
        for socket in self.sockets.values_mut() {
            *socket = None;
        }
        self.log_action("branch", name);
    }
}
