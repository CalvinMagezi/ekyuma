//! Measures how long a page runtime takes to start and settle, and how much memory it holds.
//! `cargo run --release -p ekyuma-script --example boot`

use ekyuma_dom::parse_html;
use ekyuma_script::{Config, FetchRequest, FetchResponse, Net, ScriptRuntime};
use std::time::Instant;
use url::Url;

struct NoNet;
impl Net for NoNet {
    fn fetch(&mut self, _: FetchRequest) -> Result<FetchResponse, String> {
        Err("none".into())
    }
}

fn rss_mb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| {
                l.split_whitespace()
                    .nth(1)
                    .and_then(|v| v.parse::<u64>().ok())
            })
        })
        .map_or(0, |kb| kb / 1024)
}

fn main() {
    let before = rss_mb();
    let t = Instant::now();
    let html = "<body><div id=a></div><script>for (let i=0;i<1000;i++){const d=document.createElement('div');d.textContent='row '+i;document.getElementById('a').appendChild(d);}</script></body>";
    let mut rt = ScriptRuntime::new(
        parse_html(html).unwrap(),
        Url::parse("https://example.com/").unwrap(),
        Config::default(),
    )
    .unwrap();
    let started = t.elapsed();
    let t = Instant::now();
    let r = rt.run_page_scripts(&mut NoNet);
    println!(
        "start {started:?}, run 1000-row script {:?}, errors {}, rss {} -> {} MB",
        t.elapsed(),
        r.errors.len(),
        before,
        rss_mb()
    );
}
