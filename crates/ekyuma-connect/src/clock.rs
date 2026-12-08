use std::cell::Cell;
use std::time::Instant;

/// Milliseconds on the run's clock. The engine never reads the machine's clock itself.
pub trait Clock {
    fn now_ms(&self) -> u64;
}

/// Real time since it was made. For live runs; a replay supplies recorded times instead.
pub struct MonotonicClock(Instant);

impl MonotonicClock {
    pub fn new() -> Self {
        Self(Instant::now())
    }
}

impl Default for MonotonicClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for MonotonicClock {
    fn now_ms(&self) -> u64 {
        self.0.elapsed().as_millis() as u64
    }
}

/// A clock that only moves when told to. For tests and replay.
#[derive(Default)]
pub struct FixedClock(Cell<u64>);

impl FixedClock {
    pub fn at(ms: u64) -> Self {
        Self(Cell::new(ms))
    }

    pub fn set(&self, ms: u64) {
        self.0.set(ms);
    }
}

impl Clock for FixedClock {
    fn now_ms(&self) -> u64 {
        self.0.get()
    }
}
