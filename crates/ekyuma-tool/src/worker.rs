//! The worker's entry point, shared by the `ekyuma` binary and by a host that runs the worker as a
//! subcommand of its own binary (so there is nothing separate to install).

use std::io::{BufReader, stdin, stdout};
use std::process::ExitCode;

use crate::{Limits, serve};

enum Parsed {
    Run { cpu: Option<u64>, mem: Option<u64> },
    Version,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Parsed, String> {
    let (mut cpu, mut mem) = (None, None);
    while let Some(a) = args.next() {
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
    Ok(Parsed::Run { cpu, mem })
}

/// Caps the process itself, so a lane that goes wrong stops instead of taking the machine with it.
/// A limit that cannot be set is an error, never silently skipped.
fn apply_limits(cpu: Option<u64>, mem_mb: Option<u64>) -> Result<(), String> {
    if let Some(secs) = cpu {
        rlimit::setrlimit(rlimit::Resource::CPU, secs, secs)
            .map_err(|e| format!("cpu limit: {e}"))?;
    }
    #[cfg(target_os = "linux")]
    if let Some(mb) = mem_mb {
        let bytes = mb.saturating_mul(1024 * 1024);
        rlimit::setrlimit(rlimit::Resource::AS, bytes, bytes)
            .map_err(|e| format!("memory limit: {e}"))?;
    }
    #[cfg(not(target_os = "linux"))]
    if mem_mb.is_some() {
        return Err("--max-memory-mb is enforced on Linux only; wrap the worker in the host's sandbox instead".into());
    }
    Ok(())
}

/// Runs the worker over stdin and stdout. `args` are the arguments after the program name:
/// `[--max-cpu-secs N] [--max-memory-mb N]` or `--version`. Exit code 2 means bad arguments or a
/// limit that could not be set, 1 means the pipe broke, 0 means stdin ended cleanly.
pub fn run_worker(args: impl Iterator<Item = String>) -> ExitCode {
    let (cpu, mem) = match parse_args(args) {
        Ok(Parsed::Version) => {
            println!("ekyuma {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(Parsed::Run { cpu, mem }) => (cpu, mem),
        Err(m) => {
            eprintln!("ekyuma: {m}");
            return ExitCode::from(2);
        }
    };
    if let Err(m) = apply_limits(cpu, mem) {
        eprintln!("ekyuma: {m}");
        return ExitCode::from(2);
    }
    match serve(
        BufReader::new(stdin().lock()),
        stdout().lock(),
        Limits::default(),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::from(1),
    }
}
