//! Copies the running process into two, joined by a private socket.
//!
//! Everything in memory is in both: the page, its scripts and timers, cookies, storage. The kernel
//! keeps the two apart from then on, so nothing one does can be seen by the other. What is not
//! memory is not copied: open files and connections are shared, and the caller settles those.
//!
//! This works only while the process has one thread, which is checked. Linux and Android only: on
//! macOS a copied process cannot safely use the system libraries (see `techdebt/branch-limits.md`).

#![cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]

use std::fmt;
use std::io;
use std::os::unix::net::UnixStream;

/// Which of the two processes this is, and its end of the socket between them.
#[derive(Debug)]
pub enum Side {
    /// The process that asked. It now has a child to reap.
    Original(Child, UnixStream),
    /// The copy. Its stdin and stdout read and write nothing, so only the socket reaches anyone.
    /// It must never return into the code that was running before the split: it ends itself.
    Copy(UnixStream),
}

#[derive(Debug)]
pub enum SplitError {
    /// This system cannot do it.
    NotThisSystem,
    /// Another thread is running, and a copy would have only this one.
    Threads,
    Os(io::ErrorKind),
}

impl fmt::Display for SplitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SplitError::NotThisSystem => f.write_str("this system cannot copy the engine process"),
            SplitError::Threads => f.write_str("the engine process has more than one thread"),
            SplitError::Os(kind) => write!(f, "the system refused: {kind}"),
        }
    }
}

impl std::error::Error for SplitError {}

/// A copy made by [`split`]. Every one must be passed to [`Child::reap`] once its socket is closed.
#[derive(Debug)]
pub struct Child {
    #[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(unused))]
    pid: i32,
}

impl Child {
    /// Wait for the copy to end. `kill` ends it first, for one that no longer answers.
    pub fn reap(self, kill: bool) {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            use nix::sys::{signal, wait};
            let pid = nix::unistd::Pid::from_raw(self.pid);
            if kill {
                let _ = signal::kill(pid, signal::Signal::SIGKILL);
            }
            while wait::waitpid(pid, None) == Err(nix::errno::Errno::EINTR) {}
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let _ = kill;
    }
}

/// Copy this process.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn split() -> Result<Side, SplitError> {
    let os = |e: io::Error| SplitError::Os(e.kind());
    let (original, copy) = UnixStream::pair().map_err(os)?;
    // Opened before the split, so the copy cannot fail to have it.
    let nothing = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/null")
        .map_err(os)?;
    if !one_thread() {
        return Err(SplitError::Threads);
    }
    let original_pid = nix::unistd::getpid();
    // SAFETY: `fork` is unsafe because the copy has only the calling thread, so a lock another
    // thread held would stay held in it for good. `one_thread` has just seen that there is no other
    // thread, and only this thread could start one.
    #[allow(unsafe_code)]
    let forked = unsafe { nix::unistd::fork() };
    match forked.map_err(|e| SplitError::Os(io::Error::from(e).kind()))? {
        nix::unistd::ForkResult::Parent { child } => {
            drop(copy);
            Ok(Side::Original(
                Child {
                    pid: child.as_raw(),
                },
                original,
            ))
        }
        nix::unistd::ForkResult::Child => {
            drop(original);
            // A host that kills the engine means the run to stop. A copy in the middle of a
            // request would not notice for a while, and could still send a form, so the system
            // is asked to end it with the original. The second look covers an original that was
            // gone before the asking.
            if !end_with_the_original() || nix::unistd::getppid() != original_pid {
                std::process::exit(1);
            }
            // A copy that could still write to the original's stdout would break its protocol, so
            // one that cannot be cut off ends here.
            if nix::unistd::dup2_stdin(&nothing).is_err()
                || nix::unistd::dup2_stdout(&nothing).is_err()
            {
                std::process::exit(1);
            }
            Ok(Side::Copy(copy))
        }
    }
}

/// Ask the kernel to kill this process when the one it was copied from ends.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn end_with_the_original() -> bool {
    use nix::libc;
    // SAFETY: this option of `prctl` takes a signal number and no pointer, so it reads and writes
    // no memory of ours.
    #[allow(unsafe_code)]
    let done = unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) };
    done == 0
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn split() -> Result<Side, SplitError> {
    Err(SplitError::NotThisSystem)
}

/// Whether this is the only thread. A thread that was just joined can still be listed for a moment,
/// so it looks again for a short while before saying no.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn one_thread() -> bool {
    for _ in 0..100 {
        let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
            return false;
        };
        if tasks.count() == 1 {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    false
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
mod tests {
    use super::*;

    // The test runner has threads of its own, which is the case a copy must be refused in.
    #[test]
    fn a_process_with_a_second_thread_is_not_copied() {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let other = std::thread::spawn(move || wait.recv());
        assert!(matches!(split(), Err(SplitError::Threads)));
        drop(go);
        let _ = other.join();
    }
}
