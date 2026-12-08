//! `ekyuma`: the worker. Usage: `ekyuma [--max-cpu-secs N] [--max-memory-mb N]`, then JSON lines on stdin.

fn main() -> std::process::ExitCode {
    ekyuma_tool::run_worker(std::env::args().skip(1))
}
