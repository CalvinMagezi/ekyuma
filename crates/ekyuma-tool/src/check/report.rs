//! What a run of a check says, for a person or an agent to read, or as JSON.

use std::fmt::Write;

use ekyuma_core::{Broken, Problems, Said};
use serde::Serialize;

use crate::server::Live;

#[derive(Debug, Serialize)]
pub struct StepReport {
    pub number: usize,
    /// Whose step it was, in a check with people.
    #[serde(rename = "as", skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
    pub step: String,
    pub ok: bool,
    /// What went wrong while this step ran, whether or not it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problems: Option<Problems>,
}

/// Where someone else was when a step did not come out.
#[derive(Debug, Serialize)]
pub struct Elsewhere {
    #[serde(rename = "as")]
    pub who: String,
    pub url: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Failure {
    /// Whose step failed, in a check with people.
    #[serde(rename = "as", skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
    pub why: String,
    /// What the runner tried after the failure, and what that says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The other people's browsers, as they were.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<Elsewhere>,
    /// What on the page comes nearest to what was looked for.
    pub closest: Vec<String>,
    pub url: String,
    pub title: String,
    /// The page as it was, as a snapshot reads.
    pub page: Vec<String>,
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

    /// Blank every known secret in the addresses and messages of the log. The rest was blanked as it
    /// was read from the page. The check's own words are left alone: were they blanked, a file of
    /// guesses would come back with the right one marked.
    pub fn scrubbed(mut self, s: &Live) -> Self {
        let clean = |text: &mut String| *text = s.scrub(text);
        let said = |list: &mut Vec<Said>| list.iter_mut().for_each(|e| clean(&mut e.text));
        for step in &mut self.steps {
            if let Some(p) = &mut step.problems {
                said(&mut p.errors);
                said(&mut p.warnings);
                said(&mut p.unsupported);
                p.may_be_ekyuma.iter_mut().for_each(clean);
                for Broken { url, error, .. } in &mut p.requests {
                    clean(url);
                    error.iter_mut().for_each(clean);
                }
            }
        }
        self
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        let word = if self.ok { "PASS" } else { "FAIL" };
        let _ = write!(out, "{word}  {}", safe(&self.name));
        if !self.file.is_empty() && self.file != self.name {
            let _ = write!(out, "  ({})", safe(&self.file));
        }
        let _ = writeln!(out, "  {} ms, {} KB", self.millis, self.data_kb);
        for step in &self.steps {
            // A check that passed needs only the steps something went wrong in.
            if self.ok && step.problems.is_none() {
                continue;
            }
            let mark = if step.ok { "ok" } else { "FAILED" };
            let who = step
                .who
                .as_ref()
                .map(|w| format!("{w}: "))
                .unwrap_or_default();
            let _ = writeln!(out, "  {}. {who}{}  {mark}", step.number, safe(&step.step));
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
        let who = f.who.as_ref().map(|w| format!("{w}: ")).unwrap_or_default();
        let _ = writeln!(out, "\nWhy: {who}{}", safe(&f.why));
        if let Some(note) = &f.note {
            let _ = writeln!(out, "Note: {}", safe(note));
        }
        if !f.closest.is_empty() {
            // Names that come near, on one line; faults, which are long, one to a line.
            if f.closest.iter().any(|c| c.chars().count() > 60) {
                let _ = writeln!(out, "What was found:");
                for c in &f.closest {
                    let _ = writeln!(out, "  {}", safe(c));
                }
            } else {
                let _ = writeln!(out, "Closest on the page: {}", safe(&f.closest.join(", ")));
            }
        }
        if !f.url.is_empty() {
            let _ = writeln!(out, "Page: {} \"{}\"", safe(&f.url), safe(&f.title));
        }
        if !f.page.is_empty() {
            let _ = writeln!(out, "The page as it was (its words are the page's own):");
            for line in &f.page {
                let _ = writeln!(out, "  {}", safe(line));
            }
        }
        if let Some(path) = &f.screenshot {
            let _ = writeln!(out, "Picture: {}", safe(path));
        }
        if let Some(why) = &f.screenshot_problem {
            let _ = writeln!(out, "No picture: {}", safe(why));
        }
        for other in &f.others {
            let _ = write!(
                out,
                "{} was on: {} \"{}\"",
                other.who,
                safe(&other.url),
                safe(&other.title)
            );
            if let Some(path) = &other.screenshot {
                let _ = write!(out, "  picture: {}", safe(path));
            }
            let _ = writeln!(out);
        }
        out
    }
}

/// Text from a page or a file on one line of the report, where a line break, a terminal's escape
/// codes or a mark that turns text around could pass for the report's own words.
fn safe(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => out.push_str(" / "),
            c if c.is_control()
                || matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') =>
            {
                out.extend(c.escape_unicode());
            }
            c => out.push(c),
        }
    }
    out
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
                safe(&said.text),
                times(said.times)
            );
        }
    }
    // What the engine does not do is listed above already.
    for why in &p.may_be_ekyuma {
        if !p.unsupported.iter().any(|said| said.text == *why) {
            let _ = writeln!(out, "       may be Ekyuma's own limit: {}", safe(why));
        }
    }
    for r in &p.requests {
        let method = r.method.as_deref().unwrap_or("request");
        let answer = match (r.status, &r.error) {
            (Some(status), _) => status.to_string(),
            (None, Some(error)) => safe(error),
            (None, None) => String::new(),
        };
        let _ = writeln!(out, "       {method} {}: {answer}{}", r.url, times(r.times));
    }
    if p.left_out > 0 {
        let _ = writeln!(out, "       and {} more not listed", p.left_out);
    }
}
