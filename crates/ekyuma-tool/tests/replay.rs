//! Replays the recorded transcripts in `conformance/protocol/` against the real worker binary and
//! the fixture app. The host replays the same files against the engine it built, so a protocol
//! change fails here first.
//!
//! A transcript is lines: `# comment`, `> request`, `< expected reply`. Before use `{{BASE}}` becomes
//! the fixture app's address, and `{{ref:text}}` the reference on the line of the last snapshot that
//! contains `text`. In an expected reply the string `"<any>"` matches any value, and references
//! (`e1-a1b2c3`) and the address are compared in normalised form.
//!
//! To write or update a transcript, put the `>` lines in the file and run with `EKYUMA_RECORD=1`:
//! the `<` lines are filled in from what the worker really said. Read the diff before committing.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::Value;

pub struct Worker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Worker {
    pub fn start() -> Worker {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ekyuma"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start the worker");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Worker {
            child,
            stdin,
            stdout,
        }
    }

    pub fn read_line(&mut self) -> String {
        let mut l = String::new();
        self.stdout.read_line(&mut l).expect("read a line");
        l.trim_end().to_owned()
    }

    pub fn send(&mut self, line: &str) -> String {
        writeln!(self.stdin, "{line}").unwrap();
        self.stdin.flush().unwrap();
        self.read_line()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn transcripts() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/protocol");
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .collect();
    v.sort();
    v
}

/// `e12-a1b2c3` and `e12-a1b2c3x1` become `eN-REF`.
fn normalise(s: &str, base: &str) -> String {
    let s = s.replace(base, "{{BASE}}");
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        let boundary = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if boundary && b[i] == b'e' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && j < b.len() && b[j] == b'-' {
                let k = j + 1;
                let mut m = k;
                while m < b.len() && b[m].is_ascii_hexdigit() && m - k < 6 {
                    m += 1;
                }
                if m - k == 6 {
                    if b.get(m) == Some(&b'x') {
                        m += 1;
                        while m < b.len() && b[m].is_ascii_digit() {
                            m += 1;
                        }
                    }
                    out.push_str("eN-REF");
                    i = m;
                    continue;
                }
            }
        }
        out.push(b[i] as char);
        i += 1;
    }
    out
}

fn norm_value(v: &Value, base: &str) -> Value {
    match v {
        Value::String(s) => Value::String(normalise(s, base)),
        Value::Array(a) => Value::Array(a.iter().map(|x| norm_value(x, base)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), norm_value(x, base)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn matches(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::String(e), _) if e == "<any>" => true,
        (Value::Object(e), Value::Object(a)) => {
            e.len() == a.len()
                && e.iter()
                    .all(|(k, ev)| a.get(k).is_some_and(|av| matches(ev, av)))
        }
        (Value::Array(e), Value::Array(a)) => {
            e.len() == a.len() && e.iter().zip(a).all(|(x, y)| matches(x, y))
        }
        _ => expected == actual,
    }
}

fn find_ref(snapshot: &str, needle: &str) -> String {
    let line = snapshot
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle} in:\n{snapshot}"));
    let start = line
        .rfind(" [e")
        .unwrap_or_else(|| panic!("no reference on {line}"))
        + 2;
    line[start..line.len() - 1].to_owned()
}

fn resolve_refs(line: &str, last_snapshot: &str) -> String {
    let mut out = line.to_owned();
    while let Some(i) = out.find("{{ref:") {
        let end = out[i..].find("}}").expect("unclosed {{ref:") + i;
        let needle = out[i + 6..end].replace("\\\"", "\"");
        let r = find_ref(last_snapshot, &needle);
        out.replace_range(i..end + 2, &r);
    }
    out
}

struct Step {
    request: String,
    expected: Option<Value>,
}

fn parse(text: &str, base: &str, name: &str) -> (Vec<String>, Option<Value>, Vec<Step>) {
    let mut comments = Vec::new();
    let mut hello = None;
    let mut steps: Vec<Step> = Vec::new();
    for line in text.lines() {
        if let Some(c) = line.strip_prefix("# ") {
            comments.push(c.to_owned());
        } else if line.trim().is_empty() {
        } else if let Some(e) = line.strip_prefix("< ") {
            let v: Value = serde_json::from_str(&e.replace("{{BASE}}", base))
                .unwrap_or_else(|_| panic!("{name}: bad expected line {e}"));
            match steps.last_mut() {
                None => hello = Some(v),
                Some(last) => last.expected = Some(v),
            }
        } else if let Some(r) = line.strip_prefix("> ") {
            steps.push(Step {
                request: r.to_owned(),
                expected: None,
            });
        } else {
            panic!("{name}: a line must start with `> `, `< ` or `# `: {line}");
        }
    }
    (comments, hello, steps)
}

fn run(path: &Path, record: bool) -> Option<String> {
    let port = ekyuma_fixtures::start();
    let base = format!("http://127.0.0.1:{port}");
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let (comments, hello_expected, steps) = parse(&fs::read_to_string(path).unwrap(), &base, &name);
    let mut worker = Worker::start();
    let hello: Value = serde_json::from_str(&worker.read_line()).unwrap();
    assert_eq!(hello["hello"], "ekyuma", "{name}");
    assert_eq!(hello["protocol"], ekyuma_tool::PROTOCOL, "{name}");
    if let Some(e) = &hello_expected {
        assert!(
            matches(e, &hello),
            "{name}: hello {hello} does not match {e}"
        );
    }

    let mut last_snapshot = String::new();
    let mut out = format!(
        "< {}\n",
        serde_json::json!({"hello":"ekyuma","protocol":ekyuma_tool::PROTOCOL,"version":"<any>"})
    );
    for c in comments {
        out.push_str(&format!("# {c}\n"));
    }
    for (i, step) in steps.iter().enumerate() {
        let req = resolve_refs(&step.request.replace("{{BASE}}", &base), &last_snapshot);
        let line = worker.send(&req);
        let actual: Value = serde_json::from_str(&line)
            .unwrap_or_else(|_| panic!("{name} step {}: not JSON on stdout: {line}", i + 1));
        if let Some(t) = actual.pointer("/result/text").and_then(Value::as_str) {
            last_snapshot = t.to_owned();
        }
        out.push_str(&format!("> {}\n", step.request));
        if record {
            out.push_str(&format!("< {}\n", norm_value(&actual, &base)));
        } else {
            let expected = step
                .expected
                .as_ref()
                .unwrap_or_else(|| panic!("{name} step {}: no expected reply", i + 1));
            let (want, got) = (norm_value(expected, &base), norm_value(&actual, &base));
            assert!(
                matches(&want, &got),
                "{name} step {}\nrequest:  {req}\nexpected: {want}\nactual:   {got}",
                i + 1
            );
        }
    }
    record.then_some(out)
}

#[test]
fn every_transcript_replays() {
    let record = std::env::var("EKYUMA_RECORD").is_ok_and(|v| v == "1");
    let all = transcripts();
    assert!(!all.is_empty(), "no transcripts found");
    for p in all {
        if let Some(out) = run(&p, record) {
            fs::write(&p, out).unwrap();
        }
    }
}
