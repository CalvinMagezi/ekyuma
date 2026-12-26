use crate::refusal::Refusal;

/// What is left of a run's allowance. The clock is the caller's: `now_ms` is whatever the run
/// says it is, so a replay spends the same budget at the same points.
#[derive(Debug, Clone)]
pub struct Budget {
    max_requests: u32,
    max_bytes: u64,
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
        self.max_bytes.saturating_sub(self.unpacked)
    }

    /// Count what compressed bodies unpacked to.
    pub fn add_unpacked(&mut self, n: u64) -> Result<(), Refusal> {
        self.unpacked = self.unpacked.saturating_add(n);
        if self.unpacked > self.max_bytes {
            return Err(Refusal::ByteBudget);
        }
        Ok(())
    }

    /// Milliseconds left on the caller's clock, at least 1 while any is left, 0 when spent.
    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        self.deadline_ms.saturating_sub(now_ms)
    }

    pub fn requests(&self) -> u32 {
        self.requests
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}
