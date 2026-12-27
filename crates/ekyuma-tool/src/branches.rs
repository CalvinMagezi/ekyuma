//! Branches of a lane. A branch is a copy of the whole engine process (`ekyuma-fork`), so it starts
//! with everything the trunk had: the page, what was typed into it, its scripts and timers, cookies
//! and storage. From then on neither can see what the other does.
//!
//! The host still talks to one process. A request with a `branch` field is passed down to that copy
//! over a private socket and its reply passed back, so nothing new is opened on disk or on the
//! network. Only the trunk branches, and it reads one request at a time, so a branch is idle
//! whenever the trunk is not waiting for it.

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use ekyuma_act::{Allowance, DownloadShare};
use ekyuma_fork::{Child, Side, SplitError};
use ekyuma_net::Share;
use serde_json::{Value, json};

use crate::server::{Live, err, ok};
use crate::tape::TapeFile;

/// Branches open at one time. Each may grow to the lane's memory limit.
pub(crate) const MAX_OPEN: usize = 8;
/// Branches made over a whole run. Each starts its CPU limit afresh.
pub(crate) const MAX_MADE: u32 = 32;
/// How often the wait for a branch looks at the clock. The system rounds a socket's timeout up, by
/// as much as an eighth of it, so one long timeout could outlast the lane's own.
const LOOK_EVERY: Duration = Duration::from_millis(100);

struct Branch {
    child: Child,
    replies: BufReader<UnixStream>,
    requests: UnixStream,
    /// The room for kept files it was lent.
    files: DownloadShare,
}

impl Branch {
    fn new(child: Child, requests: UnixStream, share: Allowance) -> io::Result<Self> {
        match requests.try_clone() {
            Ok(replies) => Ok(Self {
                child,
                replies: BufReader::new(replies),
                requests,
                files: share.files,
            }),
            Err(e) => {
                drop(requests);
                child.reap(true);
                Err(e)
            }
        }
    }

    fn ask(&mut self, line: &[u8], wait: Duration) -> io::Result<String> {
        self.requests.write_all(line)?;
        if line.last() != Some(&b'\n') {
            self.requests.write_all(b"\n")?;
        }
        let until = Instant::now() + wait;
        let mut reply = Vec::new();
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.replies
                .get_ref()
                .set_read_timeout(Some(left.min(LOOK_EVERY)))?;
            // What was read before a timeout stays in `reply`.
            match self.replies.read_until(b'\n', &mut reply) {
                Ok(_) => break,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => return Err(e),
            }
        }
        // A line with no end is a branch that stopped while writing it.
        if reply.pop() != Some(b'\n') {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        String::from_utf8(reply).map_err(|_| io::ErrorKind::InvalidData.into())
    }

    /// End the branch and wait for it. Closing the socket is what tells it to stop.
    fn end(self, kill: bool) {
        drop((self.requests, self.replies));
        self.child.reap(kill);
    }
}

#[derive(Default)]
pub(crate) struct Branches {
    /// This process's own name, when it is a branch.
    own: Option<String>,
    open: BTreeMap<String, Branch>,
    made: u32,
    /// In a branch, the length of the event log when it was made.
    log_from: Option<usize>,
}

/// Which process came back from [`Branches::fork`].
pub(crate) enum Forked {
    /// The trunk, with the reply for the host.
    Reply(String),
    /// A new branch, with its line to the trunk.
    Copy(ToTrunk),
}

/// Where a branch takes its requests from and answers them.
pub(crate) struct ToTrunk {
    pub(crate) requests: BufReader<UnixStream>,
    pub(crate) replies: UnixStream,
}

impl Branches {
    pub(crate) fn own(&self) -> Option<&str> {
        self.own.as_deref()
    }

    pub(crate) fn log_from(&self) -> Option<usize> {
        self.log_from
    }

    /// Make `count` branches of the lane as it is now. Returns once in the trunk, and once in each
    /// new branch.
    pub(crate) fn fork(
        &mut self,
        id: &Value,
        count: u32,
        session: &mut Live,
        tape: Option<&mut TapeFile>,
    ) -> Forked {
        let refuse = |code, message: &str| Forked::Reply(err(id, code, message));
        if self.own.is_some() {
            return refuse("in_a_branch", "only the trunk can be branched");
        }
        if count == 0 {
            return refuse("bad_request", "count is at least 1");
        }
        if count as usize > MAX_OPEN - self.open.len() || count > MAX_MADE - self.made {
            return refuse(
                "too_many_branches",
                "a run holds 8 branches at a time and makes 32 in all: close one, or ask for fewer",
            );
        }
        // Equal parts for the new branches and the trunk.
        let share = session.allowance_share(count + 1);
        let mut names = Vec::new();
        for _ in 0..count {
            self.made += 1;
            let name = format!("b{}", self.made);
            let made = match ekyuma_fork::split() {
                Ok(Side::Original(child, socket)) => {
                    Branch::new(child, socket, share).map_err(|e| SplitError::Os(e.kind()))
                }
                Ok(Side::Copy(socket)) => {
                    // Without a second handle on the socket the branch could not answer.
                    let Ok(replies) = socket.try_clone() else {
                        std::process::exit(1);
                    };
                    // This is now the new branch. The others are the trunk's: let go of their
                    // sockets without waiting for them.
                    self.open.clear();
                    self.own = Some(name.clone());
                    if let Some(tape) = tape {
                        tape.stop_writing();
                    }
                    self.log_from = Some(session.events().events().len());
                    session.become_branch(&name, share);
                    return Forked::Copy(ToTrunk {
                        requests: BufReader::new(socket),
                        replies,
                    });
                }
                Err(e) => Err(e),
            };
            match made {
                Ok(branch) => {
                    session.give_to_branch(share);
                    self.open.insert(name.clone(), branch);
                    names.push(name);
                }
                Err(e) => {
                    // All that were asked for, or none.
                    for name in names {
                        self.end(&name, false);
                        session.take_back_from_branch(share.net, share.files);
                    }
                    let code = match e {
                        SplitError::NotThisSystem | SplitError::Threads => "fork_unsupported",
                        SplitError::Os(_) => "fork_failed",
                    };
                    return refuse(code, &e.to_string());
                }
            }
        }
        session.note_fork(&names);
        Forked::Reply(ok(id, json!({ "branches": names })))
    }

    /// Pass a request line to the branch called `name` and give back its reply, ending the branch if
    /// there is none within `wait`. `closing` says the request ends the branch, whose unspent allowance then returns to the trunk.
    pub(crate) fn forward(
        &mut self,
        id: &Value,
        name: &str,
        line: &[u8],
        wait: Duration,
        closing: bool,
        session: Option<&mut Live>,
    ) -> String {
        let Some(branch) = self.open.get_mut(name) else {
            return err(id, "no_branch", "there is no branch by that name");
        };
        let files = branch.files;
        match branch.ask(line, wait) {
            Ok(reply) => {
                if closing {
                    if let Some(session) = session {
                        session.take_back_from_branch(returned_by(&reply), files);
                    }
                    self.end(name, false);
                }
                reply
            }
            Err(_) => {
                self.end(name, true);
                if let Some(session) = session {
                    session.take_back_from_branch(Share::default(), files);
                }
                err(
                    id,
                    "branch_gone",
                    "the branch stopped, by one of its limits or by a fault, and is gone. The trunk and the other branches are as they were",
                )
            }
        }
    }

    fn end(&mut self, name: &str, kill: bool) {
        if let Some(branch) = self.open.remove(name) {
            branch.end(kill);
        }
    }

    pub(crate) fn end_all(&mut self) {
        for (_, branch) in std::mem::take(&mut self.open) {
            branch.end(false);
        }
    }
}

/// What a branch says in reply to `close`: its unspent allowance.
pub(crate) fn unused(share: Share) -> Value {
    json!({ "returned": {
        "requests": share.requests,
        "bytes": share.bytes,
        "unpacked_bytes": share.unpacked,
    } })
}

fn returned_by(reply: &str) -> Share {
    let v: Value = serde_json::from_str(reply).unwrap_or_default();
    let n = |field: &str| v["result"]["returned"][field].as_u64().unwrap_or(0);
    Share {
        requests: u32::try_from(n("requests")).unwrap_or(0),
        bytes: n("bytes"),
        unpacked: n("unpacked_bytes"),
    }
}
