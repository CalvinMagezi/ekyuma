use crate::refusal::Refusal;

/// A part of what a run has left, moved between the run and a branch of it, so that branching
/// never adds to what the run may spend. The deadline is not shared out: all end at the same time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Share {
    pub requests: u32,
    pub bytes: u64,
    pub unpacked: u64,
}

impl Share {
    /// One of `parts` equal parts, rounded down.
    pub fn one_of(self, parts: u32) -> Share {
        let parts = parts.max(1);
        Share {
            requests: self.requests / parts,
            bytes: self.bytes / u64::from(parts),
            unpacked: self.unpacked / u64::from(parts),
        }
    }
}

/// What is left of a run's allowance. The clock is the caller's: `now_ms` is whatever the run
/// says it is, so a replay spends the same budget at the same points.
#[derive(Debug, Clone)]
pub struct Budget {
    max_requests: u32,
    max_bytes: u64,
    /// The most compressed bodies may unpack to: the byte budget, less what branches have taken.
    max_unpacked: u64,
    deadline_ms: u64,
    requests: u32,
    bytes: u64,
    unpacked: u64,
}

impl Budget {
    pub fn new(max_requests: u32, max_bytes: u64, max_millis: u64, now_ms: u64) -> Self {
        Self {
            max_requests,
            max_bytes,
            max_unpacked: max_bytes,
            deadline_ms: now_ms.saturating_add(max_millis),
            requests: 0,
            bytes: 0,
            unpacked: 0,
        }
    }

    /// Spend one request. Redirect hops spend one each.
    pub fn begin_request(&mut self, now_ms: u64) -> Result<(), Refusal> {
        if now_ms >= self.deadline_ms {
            return Err(Refusal::TimeBudget);
        }
        if self.requests >= self.max_requests {
            return Err(Refusal::RequestBudget);
        }
        self.requests += 1;
        Ok(())
    }

    /// Count bytes as they arrive. The connector stops reading when this says no.
    pub fn add_bytes(&mut self, n: u64, now_ms: u64) -> Result<(), Refusal> {
        if now_ms >= self.deadline_ms {
            return Err(Refusal::TimeBudget);
        }
        self.bytes = self.bytes.saturating_add(n);
        if self.bytes > self.max_bytes {
            return Err(Refusal::ByteBudget);
        }
        Ok(())
    }

    /// How much more compressed bodies may unpack to. A run takes in no more page data than its
    /// byte budget, however it was sent, so a small reply cannot fill the machine.
    pub fn unpacked_room(&self) -> u64 {
        self.max_unpacked.saturating_sub(self.unpacked)
    }

    /// Count what compressed bodies unpacked to.
    pub fn add_unpacked(&mut self, n: u64) -> Result<(), Refusal> {
        self.unpacked = self.unpacked.saturating_add(n);
        if self.unpacked > self.max_unpacked {
            return Err(Refusal::ByteBudget);
        }
        Ok(())
    }

    /// Milliseconds left on the caller's clock, at least 1 while any is left, 0 when spent.
    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        self.deadline_ms.saturating_sub(now_ms)
    }

    /// What has not been spent.
    pub fn unused(&self) -> Share {
        Share {
            requests: self.max_requests.saturating_sub(self.requests),
            bytes: self.max_bytes.saturating_sub(self.bytes),
            unpacked: self.max_unpacked.saturating_sub(self.unpacked),
        }
    }

    /// Set a share aside for a branch of the run. It takes no more than is unused.
    pub fn take(&mut self, share: Share) {
        let unused = self.unused();
        self.max_requests -= share.requests.min(unused.requests);
        self.max_bytes -= share.bytes.min(unused.bytes);
        self.max_unpacked -= share.unpacked.min(unused.unpacked);
    }

    /// Add back what a branch was given and did not spend.
    pub fn give_back(&mut self, share: Share) {
        self.max_requests = self.max_requests.saturating_add(share.requests);
        self.max_bytes = self.max_bytes.saturating_add(share.bytes);
        self.max_unpacked = self.max_unpacked.saturating_add(share.unpacked);
    }

    /// In a branch, which starts as a copy of the whole run's budget: hold it to `share`.
    pub fn keep_only(&mut self, share: Share) {
        self.max_requests = self.requests.saturating_add(share.requests);
        self.max_bytes = self.bytes.saturating_add(share.bytes);
        self.max_unpacked = self.unpacked.saturating_add(share.unpacked);
    }

    pub fn requests(&self) -> u32 {
        self.requests
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_never_add_to_what_a_run_may_spend() {
        let mut run = Budget::new(10, 1000, 60_000, 0);
        run.begin_request(0).unwrap();
        let share = run.unused().one_of(3);
        assert_eq!((share.requests, share.bytes), (3, 333));
        let mut branch = run.clone();
        run.take(share);
        run.take(share);
        branch.keep_only(share);
        assert_eq!(branch.unused(), share);
        assert_eq!(run.unused().requests, 9 - 2 * 3);
        branch.begin_request(0).unwrap();
        run.give_back(branch.unused());
        assert_eq!(run.unused().requests, 9 - 3 - 1);
        assert_eq!(run.unused().bytes, 1000 - 333);
    }
}
