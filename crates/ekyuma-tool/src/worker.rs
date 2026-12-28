//! The worker's entry point, shared by the `ekyuma` binary and by a host that runs the worker as a
//! subcommand of its own binary (so there is nothing separate to install).

use crate::supervise::{Settings, is_lane, supervise};
use crate::{Limits, TapeFile, serve_taped};
use std::cell::Cell;
use std::io::{BufReader, Write, stderr, stdin, stdout};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::time::Duration;

/// A host that gives a request 60 seconds still hears why this one failed.
const MAX_REQUEST_SECS: u64 = 50;

/// What a lane may hold on macOS, which enforces no cap of its own, when the host names none.
const MAC_RESIDENT_MB: u64 = 2048;

enum Parsed {
    Run {
        cpu: Option<u64>,
        mem: Option<u64>,
        tape: Option<(bool, String)>,
        request: u64,
        resident: Option<u64>,
    },
    Version,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Parsed, String> {
    let (mut cpu, mut mem, mut tape) = (None, None, None);
    let mut request = MAX_REQUEST_SECS;
    let mut resident = cfg!(target_os = "macos").then_some(MAC_RESIDENT_MB);
    while let Some(a) = args.next() {
        if a == "--record" || a == "--replay" {
            let path = args.next().ok_or_else(|| format!("{a} needs a file"))?;
            if tape.replace((a == "--record", path)).is_some() {
                return Err("one of --record or --replay, once".to_owned());
            }
            continue;
        }
        let mut number = || {
            args.next()
                .and_then(|v| v.parse::<u64>().ok())
                .ok_or_else(|| format!("{a} needs a number"))
        };
        match a.as_str() {
            "--max-cpu-secs" => cpu = Some(number()?),
            "--max-memory-mb" => mem = Some(number()?),
            "--max-request-secs" => request = number()?,
            "--max-resident-mb" => resident = Some(number()?),
            "--version" => return Ok(Parsed::Version),
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    Ok(Parsed::Run {
        cpu,
        mem,
        tape,
        request,
        resident,
    })
}

/// Caps the process itself, so a lane that goes wrong stops instead of taking the machine with it.
/// A limit that cannot be set is an error, never silently skipped.
pub(crate) fn apply_limits(cpu: Option<u64>, mem_mb: Option<u64>) -> Result<(), String> {
    if let Some(secs) = cpu {
        rlimit::setrlimit(rlimit::Resource::CPU, secs, secs)
            .map_err(|e| format!("cpu limit: {e}"))?;
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Some(mb) = mem_mb {
        let bytes = mb.saturating_mul(1024 * 1024);
        rlimit::setrlimit(MEMORY, bytes, bytes).map_err(|e| format!("memory limit: {e}"))?;
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    if mem_mb.is_some() {
        return Err("--max-memory-mb is enforced on Linux and Android only; wrap the worker in the host's sandbox instead".into());
    }
    Ok(())
}

/// What `--max-memory-mb` caps: all the address space.
#[cfg(target_os = "linux")]
const MEMORY: rlimit::Resource = rlimit::Resource::AS;

/// What `--max-memory-mb` caps on Android: memory that can be written. Android's allocator reserves
/// gigabytes of address space it never touches, so a cap on all of it would refuse every allocation.
/// A kernel older than 4.7 takes this limit without counting large allocations against it.
#[cfg(target_os = "android")]
const MEMORY: rlimit::Resource = rlimit::Resource::DATA;

/// The stack the lane is served on, or `None` to stay on the caller's. The script engine reads,
/// compiles and walks code by recursion, so nesting costs stack: 144 functions inside one another
/// overflow the 8 MB a process starts with, and the process dies with no reply. Only the pages of a
/// stack that are used are ever backed by memory, but all of it counts against `--max-memory-mb`.
/// So a capped lane takes an eighth, and one capped too tightly to spare that keeps the stack it was
/// started with.
///
/// `taken_mb` is what the program already holds of the cap. A large host program (a debug build maps
/// more than 1 GB) leaves little, and a stack is then at most a quarter of what is left.
pub(crate) fn stack_bytes(mem_mb: Option<u64>, taken_mb: u64) -> Option<usize> {
    let most: u64 = if cfg!(target_pointer_width = "64") {
        256
    } else {
        32
    };
    let mb = match mem_mb {
        Some(cap) if cap < ROOMY_CAP_MB => return None,
        Some(cap) => {
            let room = cap.saturating_sub(taken_mb) / 4;
            if room < LEAST_STACK_MB {
                return None;
            }
            (cap / 8).min(room).min(most)
        }
        None => most,
    };
    Some((mb * 1024 * 1024) as usize)
}

const ROOMY_CAP_MB: u64 = 512;

/// Under this a second stack is not worth asking for.
const LEAST_STACK_MB: u64 = 16;

/// The address space this process holds, in MB, where the cap is on address space. Android's cap is
/// on writable memory, which a program's own code does not count against.
pub(crate) fn taken_mb() -> u64 {
    if !cfg!(target_os = "linux") {
        return 0;
    }
    let kb = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            let line = status.lines().find_map(|l| l.strip_prefix("VmSize:"))?;
            line.split_whitespace().next()?.parse::<u64>().ok()
        });
    kb.unwrap_or(0) / 1024
}

/// Runs `work` on a stack of `bytes`, on this same thread: the process must keep to one thread, or
/// it cannot be copied to branch a run. Where the system will not give the stack, or none is asked
/// for, it runs on the caller's. A panic answers 101, as it does on the main thread.
fn on_stack(bytes: Option<usize>, work: impl Fn() -> u8) -> u8 {
    let Some(bytes) = bytes else { return work() };
    let started = Cell::new(false);
    let grown = std::panic::catch_unwind(AssertUnwindSafe(|| {
        stacker::grow(bytes, || {
            started.set(true);
            work()
        })
    }));
    match grown {
        Ok(code) => code,
        Err(_) if !started.get() => work(),
        Err(_) => 101,
    }
}

/// Runs the worker over stdin and stdout. `args` are the arguments after the program name:
/// `[--max-cpu-secs N] [--max-memory-mb N] [--max-request-secs N] [--max-resident-mb N] [--record FILE | --replay FILE]`
/// or `--version`. The pages are read in a second process of this program, started with the same
/// arguments, so a host must call this whenever the program is started that way. Exit code 2 means bad arguments or a
/// limit that could not be set, 1 means the pipe broke, 0 means stdin ended cleanly. It returns the
/// code instead of exiting, so a host decides how to leave its own process.
pub fn run_worker(args: impl Iterator<Item = String>) -> u8 {
    // `check [options] FILE...` runs check files instead: see `docs/TESTING_A_WEB_APP.md`.
    let mut args = args.peekable();
    if args.next_if(|a| a == "check").is_some() {
        return crate::check::run(args);
    }

    let (cpu, mem, tape, request, resident) = match parse_args(args) {
        Ok(Parsed::Version) => {
            println!("ekyuma {}", env!("CARGO_PKG_VERSION"));
            return 0;
        }
        Ok(Parsed::Run {
            cpu,
            mem,
            tape,
            request,
            resident,
        }) => (cpu, mem, tape, request, resident),
        Err(m) => {
            eprintln!("ekyuma: {m}");
            return 2;
        }
    };
    if let Err(m) = apply_limits(cpu, mem) {
        eprintln!("ekyuma: {m}");
        return 2;
    }
    if !is_lane() {
        let settings = Settings {
            max_request: Duration::from_secs(request),
            restart: tape.is_none(),
            max_line: Limits::default().max_line,
            max_init_line: Limits::default().max_init_line,
            max_resident_mb: resident,
        };
        if let Some(code) = supervise(settings) {
            return code;
        }
        // A second process could not be had, so this one is the lane.
    }
    let limits = Limits {
        max_request: Duration::from_secs(request),
        ..Limits::default()
    };
    guarded(mem, || lane(tape.as_ref(), limits))
}

/// Runs a lane's work on a stack deep enough for nested page scripts, and keeps what a panic was
/// working on out of its message.
pub(crate) fn guarded(mem: Option<u64>, work: impl Fn() -> u8) -> u8 {
    // A panic's message can quote what it was working on, which may be a page's text.
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(|info| {
        let place = info.location().map(ToString::to_string).unwrap_or_default();
        // Not `eprintln!`: it panics when nobody reads, and a panic in here ends the process.
        let _ = writeln!(stderr(), "ekyuma: internal fault at {place}");
    }));
    let code = on_stack(stack_bytes(mem, taken_mb()), work);
    // The host that called this may have its own.
    std::panic::set_hook(before);
    code
}

fn lane(tape: Option<&(bool, String)>, limits: Limits) -> u8 {
    let tape = match tape {
        Some((true, path)) => TapeFile::record(Path::new(path)).map(Some),
        Some((false, path)) => TapeFile::replay(Path::new(path)).map(Some),
        None => Ok(None),
    };
    let tape = match tape {
        Ok(tape) => tape,
        Err(m) => {
            eprintln!("ekyuma: {m}");
            return 2;
        }
    };
    match serve_taped(
        BufReader::new(stdin().lock()),
        stdout().lock(),
        limits,
        tape,
    ) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stack_leaves_a_capped_lane_its_memory() {
        let mb = |cap| stack_bytes(cap, 100).map(|b| b / (1024 * 1024));
        let wide = cfg!(target_pointer_width = "64");
        assert_eq!(mb(Some(256)), None);
        assert_eq!(mb(Some(512)), Some(if wide { 64 } else { 32 }));
        assert_eq!(mb(Some(1536)), Some(if wide { 192 } else { 32 }));
        assert_eq!(mb(None), Some(if wide { 256 } else { 32 }));
    }

    #[test]
    fn a_large_program_takes_a_smaller_stack_and_not_one_that_is_refused() {
        let mb = |taken| stack_bytes(Some(1536), taken).map(|b| b / (1024 * 1024));
        let wide = cfg!(target_pointer_width = "64");
        // A debug build of a host maps about this much before it reads a page.
        assert_eq!(mb(1360), Some(if wide { 44 } else { 32 }));
        assert_eq!(mb(1500), None);
        assert_eq!(mb(4000), None);
    }
}
