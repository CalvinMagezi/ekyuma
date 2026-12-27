//! What a run of a check says, for a person or an agent to read, or as JSON.

use std::fmt::Write;

use ekyuma_core::{Broken, Problems, Said};
use serde::Serialize;

use crate::server::Live;

#[derive(Debug, Serialize)]
pub struct StepReport {
    pub number: usize,
    pub step: String,
    pub ok: bool,
    /// What went wrong while this step ran, whether or not it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problems: Option<Problems>,
}

#[derive(Debug, Serialize)]
pub struct Failure {
    pub why: String,
    /// What on the page comes nearest to what was looked for.
    pub closest: Vec<String>,
    pub url: String,
    pub title: String,
    /// The page as it was, as a snapshot reads.
    pub page: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot_problem: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file: String,
    pub ok: bool,
    pub steps: Vec<StepReport>,
    /// Steps after the one that failed.
    pub not_run: usize,
    pub millis: u64,
    pub data_kb: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
}

impl Report {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            file: String::new(),
            ok: false,
            steps: Vec::new(),
            not_run: 0,
            millis: 0,
            data_kb: 0,
            failure: None,
        }
    }

    /// Blank every known secret in all that will be shown: a page repeats what it was sent.
    pub fn scrubbed(mut self, s: &Live) -> Self {
        let clean = |text: &mut String| *text = s.scrub(text);
        let said = |list: &mut Vec<Said>| list.iter_mut().for_each(|e| clean(&mut e.text));
        for step in &mut self.steps {
            clean(&mut step.step);
            if let Some(p) = &mut step.problems {
                said(&mut p.errors);
                said(&mut p.warnings);
                said(&mut p.unsupported);
                for Broken { url, error, .. } in &mut p.requests {
                    clean(url);
                    error.iter_mut().for_each(clean);
                }
            }
        }
        if let Some(f) = &mut self.failure {
            for text in [&mut f.why, &mut f.url, &mut f.title, &mut f.page] {
                clean(text);
            }
            f.closest.iter_mut().for_each(clean);
        }
        self
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        let word = if self.ok { "PASS" } else { "FAIL" };
        let _ = write!(out, "{word}  {}", self.name);
        if !self.file.is_empty() && self.file != self.name {
            let _ = write!(out, "  ({})", self.file);
        }
        let _ = writeln!(out, "  {} ms, {} KB", self.millis, self.data_kb);
        for step in &self.steps {
            // A check that passed needs only the steps something went wrong in.
            if self.ok && step.problems.is_none() {
                continue;
            }
            let mark = if step.ok { "ok" } else { "FAILED" };
            let _ = writeln!(out, "  {}. {}  {mark}", step.number, step.step);
            if let Some(p) = &step.problems {
                problem_lines(p, &mut out);
            }
        }
        let Some(f) = &self.failure else {
            let _ = writeln!(out, "  {} steps passed", self.steps.len());
            return out;
        };
        if self.not_run > 0 {
            let _ = writeln!(out, "  {} more steps were not run", self.not_run);
        }
        let _ = writeln!(out, "\nWhy: {}", f.why);
        if !f.closest.is_empty() {
            let _ = writeln!(out, "Closest on the page: {}", f.closest.join(", "));
        }
        if !f.page.is_empty() {
            let _ = writeln!(out, "The page as it was (its words are the page's own):");
            for line in f.page.lines() {
                let _ = writeln!(out, "  {line}");
            }
        }
        if let Some(path) = &f.screenshot {
            let _ = writeln!(out, "Picture: {path}");
        }
        if let Some(why) = &f.screenshot_problem {
            let _ = writeln!(out, "No picture: {why}");
        }
        out
    }
}

/// A page's text on lines of its own report, where a line break would look like the report's.
fn one_line(text: &str) -> String {
    text.replace('\n', " / ")
}

fn problem_lines(p: &Problems, out: &mut String) {
    let times = |n: u32| {
        if n > 1 {
            format!(" (x{n})")
        } else {
            String::new()
        }
    };
    for (label, list) in [
        ("error", &p.errors),
        ("warning", &p.warnings),
        ("not supported by this engine", &p.unsupported),
    ] {
        for said in list {
            let _ = writeln!(
                out,
                "       {label}: {}{}",
                one_line(&said.text),
                times(said.times)
            );
        }
    }
    for r in &p.requests {
        let method = r.method.as_deref().unwrap_or("request");
        let answer = match (r.status, &r.error) {
            (Some(status), _) => status.to_string(),
            (None, Some(error)) => error.clone(),
            (None, None) => String::new(),
        };
        let _ = writeln!(out, "       {method} {}: {answer}{}", r.url, times(r.times));
    }
    if p.left_out > 0 {
        let _ = writeln!(out, "       and {} more not listed", p.left_out);
    }
}
