use std::cell::Cell;
use std::time::Instant;

/// Milliseconds on the run's clock. The engine never reads the machine's clock itself.
pub trait Clock {
    /// Since the run began, for its time budget and its timeouts.
    fn now_ms(&self) -> u64;

    /// The time pages and cookies are told. A recorded run and its replay must be told the same,
    /// so on a [`SteppedClock`] it moves only when the run says so.
    fn page_ms(&self) -> u64 {
        self.now_ms()
    }

    /// Whether page time moves only when the run says so.
    fn stepped(&self) -> bool {
        false
    }

    /// The run has got as far as `_page_ms`. A clock that is not stepped moves on its own.
    fn reach(&self, _page_ms: u64) {}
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

/// The clock of a recorded run and of its replay. Page time does not follow the machine: it moves
/// by what the run does, so two runs of the same steps read the same times. Budgets and timeouts
/// stay on real time, so a recording cannot outlast the limits of the run it was made in.
#[derive(Default)]
pub struct SteppedClock {
    real: MonotonicClock,
    page: Cell<u64>,
}

impl SteppedClock {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Clock for SteppedClock {
    fn now_ms(&self) -> u64 {
        self.real.now_ms()
    }

    fn page_ms(&self) -> u64 {
        self.page.get()
    }

    fn stepped(&self) -> bool {
        true
    }

    fn reach(&self, page_ms: u64) {
        self.page.set(self.page.get().max(page_ms));
    }
}

/// A clock that only moves when told to. For tests.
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
