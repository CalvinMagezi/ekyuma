//! The process a host talks to reads no page. It hands each request to a second process, the lane,
//! and answers for it when a page ends it or holds it for too long. Then it starts a new lane, so
//! the host gets a reply it can act on where it used to get a closed pipe.
//!
//! A page can end a process in ways no code inside it can catch: the stack runs out, an allocation
//! fails, the processor time is used up. It can also never give the process back.

use std::io::{BufRead, BufReader, Read, Write, stderr};
use std::os::unix::process::{ExitStatusExt, parent_id};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Set on the lane, to the id of the process that started it.
const LANE: &str = "EKYUMA_LANE_OF";

/// How long a new lane has to say hello, and to take its `init` again.
const START_WAIT: Duration = Duration::from_secs(10);

/// How many times one run starts a new lane.
const MAX_RESTARTS: u32 = 3;

/// The longest `wait` a lane honours, and the time it gets to answer past that.
const MAX_WAIT_MS: u64 = 30_000;
const WAIT_MARGIN: Duration = Duration::from_secs(5);

/// How often a lane held to a resident size is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(500);

/// The most `sign_in` requests a run may have made for a new lane to take another. A lane counts its
/// tries at a login in memory, so without this a page that ends the lane would buy three more.
const MAX_SIGN_INS: u32 = 3;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Settings {
    /// The longest one request may take.
    pub max_request: Duration,
    /// Off for a run that records or plays a recording, which a second lane would not continue.
    pub restart: bool,
    pub max_line: usize,
    /// The same before the run is set up, as the lane has it.
    pub max_init_line: usize,
    /// The most memory a lane may hold while it answers, looked at from outside. For a system that
    /// will not enforce a cap itself.
    pub max_resident_mb: Option<u64>,
}

/// Whether this process is a lane. If so it is also made to end with the process that started it: a
/// lane busy with a page would not notice its closed pipe.
pub(crate) fn is_lane() -> bool {
    let Some(parent) = std::env::var(LANE).ok().and_then(|v| v.parse::<u32>().ok()) else {
        return false;
    };
    if parent != parent_id() {
        return false;
    }
    end_with(parent);
    give_way_first();
    true
}

/// When the whole machine runs short of memory, the system ends a process of its choosing. A lane
/// should be that one before the host or anything else running beside it: a lane can be started
/// again. Any process may raise its own score, and a lane's branches inherit it.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn give_way_first() {
    const SCORE: &str = "/proc/self/oom_score_adj";
    let read = std::fs::read_to_string(SCORE).ok();
    if let Some(now) = read.and_then(|s| s.trim().parse::<i32>().ok()) {
        let _ = std::fs::write(SCORE, (now + 500).min(1000).to_string());
    }
}

/// macOS has no such score to set.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn give_way_first() {}

/// The system is asked to do it, so that the lane stays one thread. The second look covers a parent
/// that was gone before the asking.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn end_with(parent: u32) {
    let signal = Some(rustix::process::Signal::KILL);
    let asked = rustix::process::set_parent_process_death_signal(signal);
    if asked.is_err() || parent_id() != parent {
        std::process::exit(1);
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn end_with(parent: u32) {
    std::thread::spawn(move || {
        while parent_id() == parent {
            std::thread::sleep(Duration::from_secs(1));
        }
        std::process::exit(1);
    });
}

/// The longest the lane has to answer one request. A `wait` is given its own time on top, and no
/// host is made to wait past the usual for it.
fn time_for(max_request: Duration, wait_ms: u64) -> Duration {
    max_request.max(Duration::from_millis(wait_ms) + WAIT_MARGIN)
}

/// The longest a lane waits for a branch to answer `line`. Under the lane's own time, so that a
/// branch which never answers is ended alone and does not cost the lane and every other branch.
pub(crate) fn time_for_branch(max_request: Duration, line: &[u8]) -> Duration {
    let time = time_for(max_request, read_request(line).wait_ms);
    // A tenth, and never under a second: ending the branch and answering takes time on a busy
    // machine, and the lane's timer is running all the while.
    time.saturating_sub((time / 10).max(Duration::from_secs(1)))
}

/// What a lane said on stderr as it died.
#[derive(Debug, Clone, Copy)]
enum Fault {
    Memory,
    Stack,
}

struct Lane {
    child: Child,
    stdin: Option<ChildStdin>,
    replies: Receiver<String>,
    said: Option<JoinHandle<Option<Fault>>>,
    hello: String,
}

enum Answer {
    Reply(String),
    Late,
    /// Over the resident size it may hold.
    Large,
    Gone,
}

/// The memory a process holds, in MB, when the system will say.
fn resident_mb(pid: u32) -> Option<u64> {
    let kb: u64 = if cfg!(any(target_os = "linux", target_os = "android")) {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
        line.split_whitespace().next()?.parse().ok()?
    } else {
        // macOS has no file to read this from, and asking it directly needs `unsafe`.
        let ps = Command::new("/bin/ps")
            .args(["-o", "rss=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        String::from_utf8_lossy(&ps.stdout).trim().parse().ok()?
    };
    Some(kb / 1024)
}

/// This program, with the arguments it was given.
fn command() -> Option<Command> {
    // The running file, even when a newer one has since taken its place on disk.
    let program = if cfg!(any(target_os = "linux", target_os = "android")) {
        "/proc/self/exe".into()
    } else {
        std::env::current_exe().ok()?
    };
    let mut command = Command::new(program);
    command
        .args(std::env::args_os().skip(1))
        .env(LANE, std::process::id().to_string());
    Some(command)
}

/// Passes on what the lane says on stderr, and notes why it died. Nothing a lane writes there came
/// from a page.
fn listen(from: impl Read + Send + 'static) -> JoinHandle<Option<Fault>> {
    thread::spawn(move || {
        let mut fault = None;
        for line in BufReader::new(from).split(b'\n').map_while(Result::ok) {
            let text = String::from_utf8_lossy(&line);
            if text.starts_with("memory allocation of") {
                fault = Some(Fault::Memory);
            } else if text.contains("overflowed its stack") {
                fault = Some(Fault::Stack);
            }
            let _ = writeln!(stderr(), "{text}");
        }
        fault
    })
}

impl Lane {
    /// A lane that has said hello, or the exit code of one that refused to start.
    fn start() -> Result<Lane, Option<u8>> {
        let mut child = command()
            .ok_or(None)?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| None)?;
        let (stdin, Some(stdout), Some(errors)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(None);
        };
        let (send, replies) = channel();
        thread::spawn(move || {
            let mut out = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match out.read_line(&mut line) {
                    Ok(n) if n > 0 && line.ends_with('\n') => {
                        if send.send(line).is_err() {
                            return;
                        }
                    }
                    _ => return,
                }
            }
        });
        let mut lane = Lane {
            child,
            stdin,
            replies,
            said: Some(listen(errors)),
            hello: String::new(),
        };
        match lane.replies.recv_timeout(START_WAIT) {
            Ok(line) if line.starts_with('{') && line.contains("\"hello\"") => {
                lane.hello = line;
                Ok(lane)
            }
            _ => {
                let status = lane.kill();
                // 2 is a lane saying its arguments or files are no good, which it has printed.
                Err(status
                    .0
                    .and_then(|s| s.code())
                    .filter(|c| *c == 2)
                    .map(|_| 2))
            }
        }
    }

    fn holds_over(&self, most_mb: Option<u64>) -> bool {
        most_mb
            .zip(resident_mb(self.child.id()))
            .is_some_and(|(most, mb)| mb > most)
    }

    fn ask(&mut self, line: &[u8], wait: Duration, most_mb: Option<u64>) -> Answer {
        // A lane that has gone shows as a closed reply pipe.
        if let Some(stdin) = &mut self.stdin {
            let _ = stdin.write_all(line).and_then(|()| stdin.flush());
        }
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let step = most_mb.map_or(left, |_| left.min(LOOK_EVERY));
            match self.replies.recv_timeout(step) {
                // Looked at with the answer too, or a page that takes a little with every quick
                // request would never be looked at.
                Ok(_) if self.holds_over(most_mb) => return Answer::Large,
                Ok(reply) => return Answer::Reply(reply),
                Err(RecvTimeoutError::Disconnected) => return Answer::Gone,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.holds_over(most_mb) {
                return Answer::Large;
            }
            if Instant::now() >= until {
                return Answer::Late;
            }
        }
    }

    /// Waits for a lane that is on its way out.
    fn end(&mut self) -> (Option<ExitStatus>, Option<Fault>) {
        drop(self.stdin.take());
        let status = self.child.wait().ok();
        let fault = self.said.take().and_then(|t| t.join().ok()).flatten();
        (status, fault)
    }

    fn kill(&mut self) -> (Option<ExitStatus>, Option<Fault>) {
        let _ = self.child.kill();
        self.end()
    }

    fn code(&mut self) -> u8 {
        let code = self.end().0.and_then(|s| s.code());
        code.and_then(|c| u8::try_from(c).ok()).unwrap_or(1)
    }
}

/// What a bad access to a page of memory ends a process with: SIGSEGV, or SIGBUS on a Mac.
const BAD_ACCESS: &[i32] = if cfg!(target_vendor = "apple") {
    &[10, 11]
} else {
    &[11]
};

fn why(status: Option<ExitStatus>, fault: Option<Fault>) -> &'static str {
    // SIGKILL is 9 and SIGXCPU 24 wherever this builds. A processor time cap ends with either.
    let signal = status.and_then(|s| s.signal());
    match (fault, signal) {
        (Some(Fault::Memory), _) => "it needed more memory than it could have",
        // A stack grown by hand ends in a bare bad access, with nothing said.
        (Some(Fault::Stack), _) => "it nested deeper than the engine can follow",
        (None, Some(s)) if BAD_ACCESS.contains(&s) => "it nested deeper than the engine can follow",
        (None, Some(9 | 24)) => "the system stopped it for using too much processor time or memory",
        _ => "the engine stopped on it",
    }
}

/// What a request says of itself. A line that says nothing is the lane's to refuse.
struct Asked {
    id: Value,
    op: String,
    /// The request names a branch, so what it closes or sets is that branch's and not the run's.
    branch: bool,
    wait_ms: u64,
}

impl Asked {
    fn of_the_run(&self, op: &str) -> bool {
        self.op == op && !self.branch
    }
}

fn read_request(line: &[u8]) -> Asked {
    let v: Value = serde_json::from_slice(line).unwrap_or(Value::Null);
    let op = v["op"].as_str().unwrap_or("").to_owned();
    let wait_ms = if op == "wait" {
        v["ms"].as_u64().unwrap_or(0).min(MAX_WAIT_MS)
    } else {
        0
    };
    Asked {
        id: v["id"].clone(),
        op,
        branch: !v["branch"].is_null(),
        wait_ms,
    }
}

fn succeeded(reply: &str) -> bool {
    serde_json::from_str::<Value>(reply).is_ok_and(|v| v["ok"] == true)
}

fn refusal(id: &Value, code: &str, message: &str) -> String {
    let error = json!({"code": code, "message": message});
    format!("{}\n", json!({"id": id, "ok": false, "error": error}))
}

/// What a new lane is told so that it stands where the old one started. Holds the run's secrets, as
/// the host sent them, and is never printed.
#[derive(Default)]
struct Setup {
    init: Option<Vec<u8>>,
    network: Option<Vec<u8>>,
}

impl Setup {
    fn start(&self) -> Option<Lane> {
        let mut lane = Lane::start().ok()?;
        for line in self.init.iter().chain(&self.network) {
            match lane.ask(line, START_WAIT, None) {
                Answer::Reply(r) if succeeded(&r) => {}
                _ => {
                    lane.kill();
                    return None;
                }
            }
        }
        Some(lane)
    }
}

/// Serves the host through lanes. `None` when this program could not be started a second time, and
/// nothing has been read or written: the caller serves the run itself.
pub(crate) fn supervise(settings: Settings) -> Option<u8> {
    let mut lane = match Lane::start() {
        Ok(lane) => lane,
        Err(code) => return code,
    };
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut tell = |line: &str| {
        output
            .write_all(line.as_bytes())
            .and_then(|()| output.flush())
            .is_ok()
    };
    if !tell(&lane.hello) {
        lane.kill();
        return Some(1);
    }
    let mut setup = Setup::default();
    let mut restarts = 0;
    let mut sign_ins = 0;
    let mut line = Vec::new();
    loop {
        line.clear();
        let max_line = if setup.init.is_some() {
            settings.max_line
        } else {
            settings.max_init_line
        };
        // One byte past the limit, which the lane refuses.
        let read = (&mut input)
            .take(max_line as u64 + 1)
            .read_until(b'\n', &mut line);
        match read {
            Ok(0) => return Some(lane.code()),
            Ok(_) => {}
            Err(_) => {
                lane.kill();
                return Some(1);
            }
        }
        let too_long = line.len() > max_line;
        let asked = read_request(&line);
        // Input that ended without a newline still ends the request.
        if !line.ends_with(b"\n") && !too_long {
            line.push(b'\n');
        }
        if too_long {
            // The lane must see the end of its input to know the line is over.
            if let Some(stdin) = &mut lane.stdin {
                let _ = stdin.write_all(&line);
            }
            drop(lane.stdin.take());
            line.clear();
        }
        if asked.op == "sign_in" {
            if restarts > 0 && sign_ins >= MAX_SIGN_INS {
                if !tell(&refusal(
                    &asked.id,
                    "too_many_tries",
                    "this run has tried to sign in too often to try again in a new lane",
                )) {
                    lane.kill();
                    return Some(1);
                }
                continue;
            }
            sign_ins += 1;
        }
        let wait = time_for(settings.max_request, asked.wait_ms);
        let (code, reason) = match lane.ask(&line, wait, settings.max_resident_mb) {
            Answer::Reply(reply) => {
                if succeeded(&reply) {
                    if asked.of_the_run("init") {
                        setup.init = Some(line.clone());
                    } else if asked.of_the_run("network") {
                        setup.network = Some(line.clone());
                    }
                }
                if !tell(&reply) {
                    lane.kill();
                    return Some(1);
                }
                if asked.of_the_run("close") && succeeded(&reply) || too_long {
                    return Some(lane.code());
                }
                continue;
            }
            Answer::Large => {
                lane.kill();
                ("page_crashed", why(None, Some(Fault::Memory)))
            }
            Answer::Late => {
                lane.kill();
                ("page_hung", "it did not finish in time")
            }
            Answer::Gone => {
                let (status, fault) = lane.end();
                ("page_crashed", why(status, fault))
            }
        };
        // Nothing is lost by closing a run whose lane has gone.
        if asked.of_the_run("close") {
            tell(&format!(
                "{}\n",
                json!({"id": asked.id, "ok": true, "result": {}})
            ));
            return Some(0);
        }
        let next = (settings.restart && restarts < MAX_RESTARTS)
            .then(|| setup.start())
            .flatten();
        let after = if next.is_some() {
            "The lane was started again: its page, sign-ins, stored data and log are gone. Open a page again. If the same page does this again, try it with scripts off, or without a picture."
        } else {
            "The run has ended: start a new one."
        };
        let message = format!("this page stopped the engine: {reason}. {after}");
        let sent = tell(&refusal(&asked.id, code, &message));
        match next {
            Some(next) if sent => {
                restarts += 1;
                lane = next;
            }
            _ => return Some(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_a_branch_does_not_close_the_run() {
        let branch = read_request(br#"{"id":1,"op":"close","branch":"b1"}"#);
        assert!(!branch.of_the_run("close"));
        assert!(read_request(br#"{"id":2,"op":"close"}"#).of_the_run("close"));
    }

    #[test]
    fn a_running_process_says_what_it_holds() {
        assert!(resident_mb(std::process::id()).is_some_and(|mb| mb > 0));
    }

    #[test]
    fn a_branch_is_given_up_on_well_before_the_lane_is() {
        for secs in [1, 5, 50, 600] {
            let max = Duration::from_secs(secs);
            let margin = time_for(max, 0) - time_for_branch(max, b"{}");
            assert!(margin >= Duration::from_secs(1), "{secs}");
        }
        // A `wait` in a branch still gets all it asked for.
        let asked = br#"{"op":"wait","ms":30000}"#;
        assert!(time_for_branch(Duration::from_secs(1), asked) > Duration::from_secs(30));
    }

    #[test]
    fn a_wait_gets_its_own_time_on_top() {
        assert_eq!(
            read_request(br#"{"op":"wait","ms":99000}"#).wait_ms,
            MAX_WAIT_MS
        );
        assert_eq!(read_request(br#"{"op":"open","ms":5}"#).wait_ms, 0);
        assert_eq!(read_request(b"not json").wait_ms, 0);
    }
}
