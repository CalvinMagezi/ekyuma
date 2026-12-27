//! `ekyuma`: the worker. Usage: `ekyuma [--max-cpu-secs N] [--max-memory-mb N] [--max-request-secs N] [--max-resident-mb N]`, then JSON lines on stdin.

fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(ekyuma_tool::run_worker(std::env::args().skip(1)))
}
