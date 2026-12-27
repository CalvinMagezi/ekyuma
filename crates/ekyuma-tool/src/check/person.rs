//! One person's browser: a lane of its own, with its own cookies, storage and page, on a thread of
//! its own, since the script engine holds one page to a thread. Between its steps a browser stays
//! open and keeps running, as a tab on someone's desk does, so what one person did can reach
//! another and a request a page sends late still goes out.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, Scope, ScopedJoinHandle};
use std::time::Duration;

use crate::server::Live;

/// How long a browser listens for its next step between two turns of its page.
const BETWEEN_TURNS: Duration = Duration::from_millis(10);
/// How long one turn of an open page lasts, when it has something to do.
const TURN_MS: u32 = 50;

type Job<'env> = Box<dyn FnOnce(&mut Live) + Send + 'env>;

pub struct Person<'scope, 'env> {
    jobs: Option<mpsc::Sender<Job<'env>>>,
    thread: Option<ScopedJoinHandle<'scope, ()>>,
}

/// The engine gave up on this person's page.
#[derive(Debug)]
pub struct Stopped;

impl<'scope, 'env> Person<'scope, 'env> {
    /// `left_open` keeps the page running between steps. A check of one person does without, so
    /// that a recording of it plays back the same.
    pub fn start(
        scope: &'scope Scope<'scope, 'env>,
        stack: Option<usize>,
        left_open: bool,
        open: impl FnOnce() -> Result<Live, String> + Send + 'scope,
    ) -> Result<Self, String> {
        let (jobs, inbox) = mpsc::channel::<Job<'env>>();
        let (ready, up) = mpsc::sync_channel(1);
        let mut builder = thread::Builder::new();
        if let Some(bytes) = stack {
            builder = builder.stack_size(bytes);
        }
        let thread = builder
            .spawn_scoped(scope, move || {
                let mut live = match open() {
                    Ok(live) => live,
                    Err(e) => {
                        let _ = ready.send(Err(e));
                        return;
                    }
                };
                let _ = ready.send(Ok(()));
                loop {
                    let next = if left_open {
                        inbox.recv_timeout(BETWEEN_TURNS)
                    } else {
                        inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
                    };
                    match next {
                        Ok(job) => job(&mut live),
                        // What goes wrong in a turn is in the page's log, where a step finds it.
                        Err(RecvTimeoutError::Timeout) => drop(live.wait(TURN_MS)),
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .map_err(|e| format!("could not start a browser: {e}"))?;
        let person = Self {
            jobs: Some(jobs),
            thread: Some(thread),
        };
        match up.recv() {
            Ok(Ok(())) => Ok(person),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("the browser engine stopped as it started".to_owned()),
        }
    }

    /// Do something in this person's browser and wait for what it comes to.
    pub fn ask<T: Send + 'env>(
        &self,
        job: impl FnOnce(&mut Live) -> T + Send + 'env,
    ) -> Result<T, Stopped> {
        let (answer, answered) = mpsc::sync_channel(1);
        self.jobs
            .as_ref()
            .ok_or(Stopped)?
            .send(Box::new(move |live| {
                let _ = answer.send(job(live));
            }))
            .map_err(|_| Stopped)?;
        answered.recv().map_err(|_| Stopped)
    }
}

impl Drop for Person<'_, '_> {
    fn drop(&mut self) {
        // With nobody left to send it a step, the thread ends.
        self.jobs = None;
        // Joined here, so that an engine that gave up does not take the whole check with it.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
