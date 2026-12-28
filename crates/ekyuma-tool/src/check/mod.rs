//! `ekyuma check`: run check files against a web app and say, for each, that it passed or why not.
//! The format is in `docs/TESTING_A_WEB_APP.md`.

mod journal;
mod page;
mod person;
mod private;
mod report;
mod run;
mod save;
mod spec;

pub(crate) use journal::{Entry, Journal};
pub(crate) use save::{Ask, Setup, save};

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::tape::TapeFile;

const USAGE: &str = "usage: ekyuma check [--json] [--screenshots DIR] [--record FILE | --replay FILE] \
                     [--run-id NAME] [--max-cpu-secs N] [--max-memory-mb N] CHECK.json...";

/// The most a check file may be.
const MAX_FILE: u64 = 1 << 20;

#[derive(Default)]
struct Args {
    json: bool,
    screenshots: Option<PathBuf>,
    tape: Option<(bool, PathBuf)>,
    cpu: Option<u64>,
    mem: Option<u64>,
    run_id: Option<String>,
    files: Vec<PathBuf>,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut out = Args::default();
    while let Some(a) = args.next() {
        let mut path = || {
            args.next()
                .map(PathBuf::from)
                .ok_or_else(|| format!("{a} needs a path"))
        };
        match a.as_str() {
            "--json" => out.json = true,
            "--run-id" => {
                let id = args.next().filter(|v| !v.is_empty());
                out.run_id = Some(id.ok_or_else(|| format!("{a} needs a name"))?);
            }
            "--screenshots" => out.screenshots = Some(path()?),
            "--max-cpu-secs" | "--max-memory-mb" => {
                let number = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or_else(|| format!("{a} needs a number"))?;
                if a == "--max-cpu-secs" {
                    out.cpu = Some(number);
                } else {
                    out.mem = Some(number);
                }
            }
            "--record" | "--replay" => {
                if out.tape.replace((a == "--record", path()?)).is_some() {
                    return Err("one of --record or --replay, once".to_owned());
                }
            }
            _ if a.starts_with("--") => return Err(format!("unknown argument {a}")),
            _ => out.files.push(PathBuf::from(a)),
        }
    }
    if out.files.is_empty() {
        return Err(USAGE.to_owned());
    }
    if out.tape.is_some() && out.files.len() > 1 {
        return Err(
            "a recording holds one run: give one check with --record or --replay".to_owned(),
        );
    }
    Ok(out)
}

/// A name for this run that no earlier one had, for `{run}`, so that what a run adds to an app is
/// never mistaken for what an earlier run left there.
fn new_run_id() -> String {
    let since = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    let mut left = since.as_micros() as u64 ^ (u64::from(std::process::id()) << 40);
    let mut id = Vec::new();
    for _ in 0..8 {
        id.push(char::from_digit((left % 36) as u32, 36).unwrap_or('0'));
        left /= 36;
    }
    id.into_iter().collect()
}

fn read(path: &Path, run_id: &str) -> Result<spec::Check, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = String::new();
    file.take(MAX_FILE + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_FILE {
        return Err("a check file is at most 1 MB".to_owned());
    }
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    spec::Check::parse(&text, name.as_deref().unwrap_or("check"), run_id)
}

/// Exit code 0: every check passed. 1: one did not. 2: a check could not be run.
pub fn run(args: impl Iterator<Item = String>) -> u8 {
    let args = match parse(args) {
        Ok(args) => args,
        Err(m) => {
            eprintln!("ekyuma: {m}");
            return 2;
        }
    };
    if let Err(m) = crate::worker::apply_limits(args.cpu, args.mem) {
        eprintln!("ekyuma: {m}");
        return 2;
    }
    // Every file is read before any runs, so a typing mistake does not wait behind the others.
    let mut checks = Vec::new();
    for (i, path) in args.files.iter().enumerate() {
        // Each file's run has a name of its own, so that one does not pass on what another left.
        let run_id = args
            .run_id
            .clone()
            .unwrap_or_else(|| format!("{}{i}", new_run_id()));
        match read(path, &run_id) {
            Ok(check) if check.uses_run && args.tape.is_some() && args.run_id.is_none() => {
                eprintln!(
                    "ekyuma: {}: it uses {{run}}, so give --run-id NAME, the same when recording \
                     and replaying",
                    path.display()
                );
                return 2;
            }
            Ok(check) => checks.push((path, check)),
            Err(m) => {
                eprintln!("ekyuma: {}: {m}", path.display());
                return 2;
            }
        }
    }
    // The same deep stack as the worker's: a page's nested scripts would end the process without it.
    crate::worker::guarded(args.mem, || execute(&args, &checks))
}

fn execute(args: &Args, checks: &[(&PathBuf, spec::Check)]) -> u8 {
    let var = |name: &str| std::env::var(name).ok();
    let mut reports = Vec::new();
    let mut code = 0;
    let mut out = std::io::stdout().lock();
    for (i, (path, check)) in checks.iter().enumerate() {
        let mut tape = match &args.tape {
            Some((true, p)) => TapeFile::record(p).map(Some),
            Some((false, p)) => TapeFile::replay(p).map(Some),
            None => Ok(None),
        };
        // Two files of one name in different folders still get a picture each.
        let picture = args.screenshots.as_ref().map(|dir| {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            dir.join(format!("{}-{stem}.png", i + 1))
        });
        let result = match &mut tape {
            Ok(tape) => {
                let how = run::Run {
                    tape: tape.as_mut(),
                    screenshot: picture.as_deref(),
                    memory_mb: args.mem,
                };
                run::run(check, how, &var)
            }
            Err(m) => Err(m.clone()),
        };
        // A run that never started leaves no empty recording in the way of the next.
        if result.is_err()
            && tape.is_ok_and(|t| t.is_some())
            && let Some((true, p)) = &args.tape
        {
            let _ = std::fs::remove_file(p);
        }
        match result {
            Ok(mut report) => {
                report.file = path.display().to_string();
                if !report.ok {
                    code = code.max(1);
                }
                if !args.json && writeln!(out, "{}", report.text()).is_err() {
                    return 2;
                }
                reports.push(report);
            }
            Err(m) => {
                eprintln!("ekyuma: {}: {m}", path.display());
                code = 2;
            }
        }
    }
    let passed = reports.iter().filter(|r| r.ok).count();
    let done = if args.json {
        let all = serde_json::json!({ "ok": code == 0, "checks": reports });
        writeln!(out, "{all}")
    } else {
        writeln!(out, "{passed} of {} checks passed", checks.len())
    };
    if done.is_err() {
        return 2;
    }
    code
}
