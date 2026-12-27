//! One person's browser: a lane of its own, with its own cookies, storage and page.
//!
//! A check of one person runs it where it is. With several, each has a thread of its own, since the
//! script engine holds one page to a thread, and between its steps a browser stays open and keeps
//! running, as a tab on someone's desk does, so what one person did can reach another and a request
//! a page sends late still goes out.

use std::cell::RefCell;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, Scope, ScopedJoinHandle};
use std::time::Duration;

use crate::server::Live;

/// How long a browser listens for its next step between two turns of its page.
const BETWEEN_TURNS: Duration = Duration::from_millis(10);
/// How long one turn of an open page lasts, when it has something to do.
const TURN_MS: u32 = 50;
/// The least stack a browser's own thread has: what a program starts with. A thread is given less
/// when none is asked for, too little for a page that nests its scripts.
const LEAST_STACK: usize = 8 << 20;

type Job<'env> = Box<dyn FnOnce(&mut Live) + Send + 'env>;

pub enum Person<'scope, 'env> {
    /// The only one, on the caller's thread: its page moves only while a step runs, so that a
    /// recording of it plays back the same.
    Alone(Box<RefCell<Live>>),
    Among(Thread<'scope, 'env>),
}

pub struct Thread<'scope, 'env> {
    jobs: Option<mpsc::Sender<Job<'env>>>,
    thread: Option<ScopedJoinHandle<'scope, ()>>,
}

/// The engine gave up on this person's page.
#[derive(Debug)]
pub struct Stopped;

impl<'scope, 'env> Person<'scope, 'env> {
    /// A browser of its own thread, left open between steps.
    pub fn among(
        scope: &'scope Scope<'scope, 'env>,
        stack: Option<usize>,
        open: impl FnOnce() -> Result<Live, String> + Send + 'scope,
    ) -> Result<Self, String> {
        let (jobs, inbox) = mpsc::channel::<Job<'env>>();
        let (ready, up) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .stack_size(stack.unwrap_or(0).max(LEAST_STACK))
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
                    match inbox.recv_timeout(BETWEEN_TURNS) {
                        Ok(job) => job(&mut live),
                        // What goes wrong in a turn is in the page's log, where a step finds it.
                        Err(RecvTimeoutError::Timeout) => drop(live.wait(TURN_MS)),
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .map_err(|e| format!("could not start a browser: {e}"))?;
        let person = Self::Among(Thread {
            jobs: Some(jobs),
            thread: Some(thread),
        });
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
        let thread = match self {
            Self::Alone(live) => return Ok(job(&mut live.borrow_mut())),
            Self::Among(thread) => thread,
        };
        let (answer, answered) = mpsc::sync_channel(1);
        thread
            .jobs
            .as_ref()
            .ok_or(Stopped)?
            .send(Box::new(move |live| {
                let _ = answer.send(job(live));
            }))
            .map_err(|_| Stopped)?;
        answered.recv().map_err(|_| Stopped)
    }
}

impl Drop for Thread<'_, '_> {
    fn drop(&mut self) {
        // With nobody left to send it a step, the thread ends.
        self.jobs = None;
        // Joined here, so that an engine that gave up does not take the whole check with it.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
