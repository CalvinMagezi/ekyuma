//! `ekyuma`: the worker. Usage: `ekyuma [--max-cpu-secs N] [--max-memory-mb N]`, then JSON lines on stdin.

use std::io::{BufReader, stdin, stdout};
use std::process::ExitCode;

use ekyuma_tool::{Limits, serve};

fn parse_args() -> Result<(Option<u64>, Option<u64>), String> {
    let (mut cpu, mut mem) = (None, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let value = |args: &mut dyn Iterator<Item = String>| {
            args.next()
                .and_then(|v| v.parse::<u64>().ok())
                .ok_or_else(|| format!("{a} needs a number"))
        };
        match a.as_str() {
            "--max-cpu-secs" => cpu = Some(value(&mut args)?),
            "--max-memory-mb" => mem = Some(value(&mut args)?),
            "--version" => {
                println!("ekyuma {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    Ok((cpu, mem))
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

fn main() -> ExitCode {
    let (cpu, mem) = match parse_args() {
        Ok(v) => v,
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
