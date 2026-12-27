//! The worker's entry point, shared by the `ekyuma` binary and by a host that runs the worker as a
//! subcommand of its own binary (so there is nothing separate to install).

use crate::{Limits, TapeFile, serve_taped};
use std::io::{BufReader, stdin, stdout};
use std::path::Path;

enum Parsed {
    Run {
        cpu: Option<u64>,
        mem: Option<u64>,
        tape: Option<(bool, String)>,
    },
    Version,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Parsed, String> {
    let (mut cpu, mut mem, mut tape) = (None, None, None);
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
            "--version" => return Ok(Parsed::Version),
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    Ok(Parsed::Run { cpu, mem, tape })
}

/// Caps the process itself, so a lane that goes wrong stops instead of taking the machine with it.
/// A limit that cannot be set is an error, never silently skipped.
fn apply_limits(cpu: Option<u64>, mem_mb: Option<u64>) -> Result<(), String> {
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

/// The stack the lane is served on. The script engine reads, compiles and walks code by recursion, so
/// nesting costs stack: 144 functions inside one another overflow the 8 MB a process starts with,
/// and the process dies with no reply. Only the pages of a stack that are used are ever backed by
/// memory, but all of it counts against `--max-memory-mb`, so a capped lane takes an eighth.
fn stack_bytes(mem_mb: Option<u64>) -> usize {
    let most: u64 = if cfg!(target_pointer_width = "64") {
        256
    } else {
        32
    };
    let mb = mem_mb.map_or(most, |cap| (cap / 8).clamp(SMALLEST_STACK_MB, most));
    (mb * 1024 * 1024) as usize
}

const SMALLEST_STACK_MB: u64 = 8;

/// Runs `work` on a thread with `bytes` of stack, or a smaller one if the system will not give that
/// much. `None` when no thread could be started, or the work panicked.
fn on_stack<T: Send>(mut bytes: usize, work: impl Fn() -> T + Send + Sync) -> Option<T> {
    let smallest = (SMALLEST_STACK_MB * 1024 * 1024) as usize;
    std::thread::scope(|scope| {
        loop {
            match std::thread::Builder::new()
                .stack_size(bytes)
                .spawn_scoped(scope, &work)
            {
                Ok(thread) => return thread.join().ok(),
                Err(_) if bytes > smallest => bytes = (bytes / 2).max(smallest),
                Err(_) => return None,
            }
        }
    })
}

/// Runs the worker over stdin and stdout. `args` are the arguments after the program name:
/// `[--max-cpu-secs N] [--max-memory-mb N] [--record FILE | --replay FILE]` or `--version`. Exit code 2 means bad arguments or a
/// limit that could not be set, 1 means the pipe broke, 0 means stdin ended cleanly. It returns the
/// code instead of exiting, so a host decides how to leave its own process.
pub fn run_worker(args: impl Iterator<Item = String>) -> u8 {
    let (cpu, mem, tape) = match parse_args(args) {
        Ok(Parsed::Version) => {
            println!("ekyuma {}", env!("CARGO_PKG_VERSION"));
            return 0;
        }
        Ok(Parsed::Run { cpu, mem, tape }) => (cpu, mem, tape),
        Err(m) => {
            eprintln!("ekyuma: {m}");
            return 2;
        }
    };
    if let Err(m) = apply_limits(cpu, mem) {
        eprintln!("ekyuma: {m}");
        return 2;
    }
    // A panic's message can quote what it was working on, which may be a page's text.
    std::panic::set_hook(Box::new(|info| {
        let place = info.location().map(ToString::to_string).unwrap_or_default();
        eprintln!("ekyuma: internal fault at {place}");
    }));
    on_stack(stack_bytes(mem), || lane(tape.as_ref())).unwrap_or(1)
}

fn lane(tape: Option<&(bool, String)>) -> u8 {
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
        Limits::default(),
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
        let mb = |cap| stack_bytes(cap) / (1024 * 1024);
        assert_eq!(mb(Some(16)), 8);
        assert_eq!(
            mb(Some(512)),
            if cfg!(target_pointer_width = "64") {
                64
            } else {
                32
            }
        );
        assert_eq!(
            mb(None),
            if cfg!(target_pointer_width = "64") {
                256
            } else {
                32
            }
        );
    }
}
