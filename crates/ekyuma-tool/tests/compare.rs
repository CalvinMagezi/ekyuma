//! The same cases Chromium ran (`scripts/compare-chromium.cjs`), run in Ekyuma and held against
//! what Chromium did. No browser is needed here: its answers are the `.chromium.txt` files.
//!
//! Where Ekyuma answers differently on purpose or not yet, `<case>.ekyuma.txt` holds what it says
//! instead. The difference between the two files is the list of known differences, and it can
//! only be changed on purpose: `EKYUMA_COMPARE_BLESS=1 cargo test -p ekyuma-tool --test compare`
//! writes it anew. See `conformance/compare/README.md`.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

struct Worker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    log_at: u64,
}

impl Worker {
    fn start(base: &str) -> Worker {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ekyuma"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the worker");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut w = Worker {
            child,
            stdin,
            stdout,
            log_at: 0,
        };
        w.read();
        let r = w.call(json!({"op": "init",
            "policy": {"scope": "listed", "allow_private": [base], "scripts": true}}));
        assert_eq!(r["ok"], true, "{r}");
        w
    }

    fn read(&mut self) -> Value {
        let mut l = String::new();
        self.stdout.read_line(&mut l).unwrap();
        serde_json::from_str(&l).unwrap_or_else(|_| panic!("the worker said: {l:?}"))
    }

    fn call(&mut self, v: Value) -> Value {
        writeln!(self.stdin, "{v}").unwrap();
        self.stdin.flush().unwrap();
        self.read()
    }

    /// The console lines and uncaught errors since this was last asked.
    fn said(&mut self) -> Vec<String> {
        let r = self.call(json!({"op": "log", "since": self.log_at}));
        self.log_at = r["result"]["next"].as_u64().unwrap();
        let events = r["result"]["events"].as_array().unwrap();
        events
            .iter()
            .filter(|e| e["kind"] == "console")
            .filter_map(|e| {
                let text = e["text"].as_str().unwrap_or("");
                match e["level"].as_str()? {
                    "log" => Some(format!("log {text}")),
                    "error" => Some("uncaught error".to_owned()),
                    _ => None,
                }
            })
            .flat_map(|l| l.split('\n').map(str::to_owned).collect::<Vec<_>>())
            .collect()
    }

    fn snapshot(&mut self, find: Option<&str>) -> String {
        let r = self.call(json!({"op": "snapshot", "max_chars": 100_000, "find": find}));
        r["result"]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{r}"))
            .to_owned()
    }

    fn step(&mut self, step: &Value) -> String {
        if let Some(words) = step["see"].as_str() {
            let text = self.snapshot(None);
            // The first two lines are about the page, not on it.
            let seen = text
                .lines()
                .skip(2)
                .any(|l| l.contains(words) && !marked_hidden(l));
            return format!("see \"{words}\": {}", if seen { "yes" } else { "no" });
        }
        let verb = ["click", "fill", "select", "check", "press"]
            .into_iter()
            .find(|v| !step[v].is_null())
            .unwrap_or_else(|| panic!("a step with nothing to do: {step}"));
        let role = step[verb][0].as_str().unwrap();
        let name = step[verb][1].as_str().unwrap();
        let said = format!("{verb} {role} \"{name}\"");
        let snapshot = self.snapshot(None);
        let start = format!("{role} \"{name}\"");
        let found: Vec<(&str, bool)> = snapshot
            .lines()
            .filter(|l| l.trim_start().trim_start_matches("- ").starts_with(&start))
            .filter_map(|l| Some((reference(l)?, marked_hidden(l))))
            .collect();
        let shown: Vec<&str> = found.iter().filter(|f| !f.1).map(|f| f.0).collect();
        // One marked hidden is not there for a test to find. It is pressed all the same, so that
        // a refusal that stops working shows here.
        let (reference, hidden) = match (shown.as_slice(), found.as_slice()) {
            ([one], _) => (*one, false),
            ([], [(one, true)]) => (*one, true),
            ([], _) => return format!("{said}: absent"),
            _ => return format!("{said}: ambiguous"),
        };
        let mut action = json!({"type": verb, "reference": reference});
        match verb {
            "fill" => action["text"] = step["text"].clone(),
            "select" => action["option"] = step["option"].clone(),
            "check" => action["checked"] = step["checked"].clone(),
            "press" => action["key"] = step["key"].clone(),
            _ => {}
        }
        let r = self.call(json!({"op": "act", "action": action}));
        // Time for the page's own short timers, as the Chromium run gives it.
        self.call(json!({"op": "wait", "ms": 200}));
        match (r["ok"] == true, hidden) {
            (true, _) => format!("{said}: done"),
            (false, true) => format!("{said}: absent"),
            (false, false) => format!("{said}: refused"),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn reference(line: &str) -> Option<&str> {
    let start = line.rfind(" [e")? + 2;
    let end = line[start..].find(']')? + start;
    Some(&line[start..end])
}

/// Whether the line's marks, which follow its name, say the control is out of view.
fn marked_hidden(line: &str) -> bool {
    let marks = line.rsplit_once('"').map_or(line, |(_, after)| after);
    marks.split_whitespace().any(|m| m == "hidden")
}

fn run(base: &str, name: &str, steps: &[Value]) -> String {
    let mut w = Worker::start(base);
    let r = w.call(json!({"op": "open", "url": format!("{base}/{name}.html")}));
    assert_eq!(r["ok"], true, "{name}: {r}");
    w.call(json!({"op": "wait", "ms": 200}));
    let mut lines = w.said();
    for step in steps {
        lines.push(format!("> {}", w.step(step)));
        lines.extend(w.said());
    }
    lines.join("\n") + "\n"
}

fn first_difference(want: &str, got: &str) -> String {
    let (want, got): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
    let at = (0..want.len().max(got.len()))
        .find(|i| want.get(*i) != got.get(*i))
        .unwrap_or(0);
    format!(
        "line {}: expected {:?}, got {:?}",
        at + 1,
        want.get(at),
        got.get(at)
    )
}

#[test]
fn ekyuma_does_what_chromium_did_or_what_is_written_down() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/compare");
    let bless = std::env::var_os("EKYUMA_COMPARE_BLESS").is_some();
    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".html").map(str::to_owned))
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no cases");
    let pages = names
        .iter()
        .map(|n| {
            let body = fs::read_to_string(dir.join(format!("{n}.html"))).unwrap();
            (format!("/{n}.html"), body)
        })
        .collect();
    let base = format!("http://127.0.0.1:{}", ekyuma_fixtures::serve_pages(pages));

    let mut wrong = Vec::new();
    for name in &names {
        let read = |end: &str| fs::read_to_string(dir.join(format!("{name}.{end}"))).ok();
        let steps = read("steps.json").unwrap_or_else(|| panic!("{name} has no steps file"));
        let steps: Vec<Value> = serde_json::from_str(&steps).unwrap();
        let chromium = read("chromium.txt")
            .unwrap_or_else(|| panic!("{name}: run scripts/compare-chromium.cjs"));
        let known = read("ekyuma.txt");
        let got = run(&base, name, &steps);
        let own = dir.join(format!("{name}.ekyuma.txt"));
        if bless {
            if got == chromium {
                let _ = fs::remove_file(own);
            } else {
                fs::write(own, got).unwrap();
            }
            continue;
        }
        if known.as_deref() == Some(chromium.as_str()) {
            wrong.push(format!(
                "{name}: its .ekyuma.txt no longer differs, delete it"
            ));
        }
        let want = known.as_ref().unwrap_or(&chromium);
        if got != *want {
            wrong.push(format!("{name}: {}", first_difference(want, &got)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
