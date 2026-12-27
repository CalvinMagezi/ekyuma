//! The virtual clock: the page's timers, and the answers a slow connection has not delivered yet.
//!
//! The host fetches at once and says how long its connection would have taken. The answer is held
//! here until the clock gets there, so a timeout the page or its worker set for less than that
//! fires first, as it would in a browser. Nothing waits in real time.

use crate::net::{FetchResponse, Net};
use crate::{Report, STATE, ScriptRuntime};

/// The most virtual time one `settle` spends waiting for answers. What is still on its way after
/// that arrives as the page is waited on.
const MAX_ANSWER_WAIT_MS: u32 = 60_000;
/// The longest the clock moves in one step while waiting, so long waits do not run timers in bulk.
const MAX_STEP_MS: u32 = 500;

/// An answer on its way.
pub(crate) struct Held {
    /// The page's clock when it arrives.
    at: i64,
    pub(crate) id: u32,
    result: Result<FetchResponse, String>,
}

fn now() -> i64 {
    STATE.with(|s| s.borrow().as_ref().expect("state").now_ms)
}

fn held<T>(f: impl FnOnce(&mut Vec<Held>) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut().as_mut().expect("state").held))
}

/// The earliest answer due by `end`, and of two at once the one asked for first.
fn arrived_by(end: i64) -> Option<Held> {
    held(|all| {
        let at = all
            .iter()
            .enumerate()
            .filter(|(_, h)| h.at <= end)
            .min_by_key(|(_, h)| (h.at, h.id))
            .map(|(i, _)| i)?;
        Some(all.remove(at))
    })
}

/// When the earliest held answer is due.
fn first_answer() -> Option<i64> {
    held(|all| all.iter().map(|h| h.at).min())
}

impl ScriptRuntime {
    /// Give the page its answer now, or after `took_ms` of its own time.
    pub(crate) fn answer(&mut self, id: u32, result: Result<FetchResponse, String>, took_ms: u32) {
        if took_ms == 0 {
            self.deliver(id, result);
        } else {
            let at = now().saturating_add(i64::from(took_ms));
            held(|all| all.push(Held { at, id, result }));
        }
    }

    /// The connection is gone: what had not arrived never will.
    pub(crate) fn lose_answers(&mut self) -> bool {
        let at = now();
        held(|all| {
            for answer in all.iter_mut() {
                answer.at = at;
                answer.result = Err("the run is offline".to_owned());
            }
            !all.is_empty()
        })
    }

    /// How long until the next held answer arrives, if any is on its way.
    pub(crate) fn next_answer(&self) -> Option<u32> {
        let at = first_answer()?;
        Some(u32::try_from(at.saturating_sub(now()).max(0)).unwrap_or(u32::MAX))
    }

    /// Move the virtual clock forward, running the timers that come due and delivering the answers
    /// that arrive, in the order of their times.
    pub fn advance(&mut self, ms: u32, net: &mut dyn Net) -> Report {
        let end = now().saturating_add(i64::from(ms));
        let mut all = Report::default();
        while let Some(due) = first_answer()
            && due <= end
        {
            // A timer due at the same moment goes first: a timeout that ties has run out.
            all.merge(self.run_timers(due.saturating_sub(now()), net));
            let Some(answer) = arrived_by(due) else {
                continue;
            };
            self.deliver(answer.id, answer.result);
            self.pump(net);
            let mut r = self.take_report();
            r.messages += 1;
            all.merge(r);
        }
        all.merge(self.run_timers(end.saturating_sub(now()), net));
        all
    }

    fn run_timers(&mut self, ms: i64, net: &mut dyn Net) -> Report {
        let ms = u32::try_from(ms.max(0)).unwrap_or(u32::MAX);
        STATE.with(|s| s.borrow_mut().as_mut().expect("state").now_ms += i64::from(ms));
        let fired = self
            .eval(&format!("__ek.advance({ms})"))
            .and_then(|v| v.as_number())
            .unwrap_or(0.0);
        self.pump(net);
        let mut r = self.take_report();
        r.timers_fired += fired as usize;
        r
    }

    /// How long until the next timer or answer is due, if any is waiting.
    pub(crate) fn next_due(&mut self) -> Option<u32> {
        let timer = self
            .eval("__ek.nextDue()")
            .and_then(|v| v.as_number())
            .filter(|due| *due >= 0.0)
            .map(|due| due as u32);
        match (timer, self.next_answer()) {
            (Some(t), Some(a)) => Some(t.min(a)),
            (t, a) => t.or(a),
        }
    }

    /// Whether timers or answers are waiting.
    pub fn timers_pending(&mut self) -> bool {
        first_answer().is_some() || self.clock_work_pending()
    }

    fn clock_work_pending(&mut self) -> bool {
        let timers = self
            .eval("__ek.pending()")
            .and_then(|v| v.as_number())
            .is_some_and(|n| n > 0.0);
        // Database work left over from a long run is waiting too.
        timers
            || (self.tasks_run < crate::MAX_TASKS
                && STATE.with(|s| s.borrow().as_ref().is_some_and(|b| b.tasks_due)))
    }

    /// Wait for the answers on their way, then run timers until none are due within `budget_ms` of
    /// virtual time, in steps, so a page that settles after a few timeouts is settled when the
    /// agent looks. Time spent waiting for the connection is not taken from the budget.
    pub fn settle(&mut self, budget_ms: u32, net: &mut dyn Net) -> Report {
        let mut all = Report::default();
        let (mut spent, mut waited) = (0, 0);
        loop {
            match self.next_answer() {
                Some(due) if waited < MAX_ANSWER_WAIT_MS => {
                    let step = due.clamp(1, MAX_STEP_MS);
                    all.merge(self.advance(step, net));
                    waited += step;
                }
                _ if spent < budget_ms && self.timers_pending() => {
                    let step = 50.min(budget_ms - spent);
                    all.merge(self.advance(step, net));
                    spent += step;
                }
                _ => return all,
            }
        }
    }
}
