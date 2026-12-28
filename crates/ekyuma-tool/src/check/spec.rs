//! A check file: where the app is, and the steps a person would take in it, with what they should
//! see. Every mistake in a file is reported before anything runs.

use serde::{Deserialize, Serialize};

pub const DEFAULT_TIMEOUT_MS: u32 = 5_000;
const MAX_TIMEOUT_MS: u32 = 30_000;
/// Each person is a browser with its own memory.
const MAX_PEOPLE: usize = 8;
const MAX_PERSON_NAME: usize = 32;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCheck {
    name: Option<String>,
    base: String,
    #[serde(default)]
    allow: Vec<String>,
    #[serde(default)]
    allow_private: Vec<String>,
    network: Option<String>,
    time_zone: Option<String>,
    scripts: Option<bool>,
    timeout_ms: Option<u32>,
    max_requests: Option<u32>,
    people: Option<Vec<String>>,
    steps: Vec<serde_json::Value>,
}

/// The roles a snapshot gives, and the others of the ARIA list a page can name itself.
const ROLES: &[&str] = &[
    "alert",
    "alertdialog",
    "application",
    "article",
    "banner",
    "button",
    "cell",
    "checkbox",
    "columnheader",
    "combobox",
    "complementary",
    "contentinfo",
    "definition",
    "dialog",
    "directory",
    "document",
    "feed",
    "figure",
    "file",
    "form",
    "grid",
    "gridcell",
    "group",
    "heading",
    "img",
    "link",
    "list",
    "listbox",
    "listitem",
    "log",
    "main",
    "marquee",
    "math",
    "menu",
    "menubar",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "meter",
    "navigation",
    "none",
    "note",
    "option",
    "paragraph",
    "presentation",
    "progressbar",
    "radio",
    "radiogroup",
    "region",
    "row",
    "rowgroup",
    "rowheader",
    "scrollbar",
    "search",
    "searchbox",
    "separator",
    "slider",
    "spinbutton",
    "status",
    "switch",
    "tab",
    "table",
    "tablist",
    "tabpanel",
    "term",
    "text",
    "textbox",
    "timer",
    "toolbar",
    "tooltip",
    "tree",
    "treegrid",
    "treeitem",
];

/// Something on the page, named the way a snapshot names it.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// The whole name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// A part of the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_has: Option<String>,
    /// The whole name, a count in brackets aside: "Cart" is also "Cart (3)".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_counted: Option<String>,
    /// Words that it, or something inside it, says: the row or list item that says "milk".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holding: Option<String>,
    /// Which one, counting from 1, when several match.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nth: Option<usize>,
    /// How many must match for `nth` to count: with more or fewer, nothing is meant.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub of: Option<usize>,
    /// Look only inside this.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub within: Option<Box<Target>>,
}

impl Target {
    pub fn describe(&self) -> String {
        let mut out = self.role.clone().unwrap_or_else(|| "anything".to_owned());
        if let Some(name) = &self.name {
            out.push_str(&format!(" \"{name}\""));
        }
        if let Some(part) = &self.name_has {
            out.push_str(&format!(" with \"{part}\" in its name"));
        }
        if let Some(name) = &self.name_counted {
            out.push_str(&format!(" \"{name}\""));
        }
        if let Some(words) = &self.holding {
            out.push_str(&format!(" holding the words \"{words}\""));
        }
        if let Some(nth) = self.nth {
            match self.of {
                Some(of) => out.push_str(&format!(" (number {nth} of {of})")),
                None => out.push_str(&format!(" (number {nth})")),
            }
        }
        if let Some(within) = &self.within {
            out.push_str(&format!(" in {}", within.describe()));
        }
        out
    }

    fn check(&self) -> Result<(), String> {
        // A mistyped role matches nothing, which `expect_gone` would take for a pass.
        if let Some(role) = &self.role
            && !ROLES.contains(&role.as_str())
        {
            return Err(format!("there is no role \"{role}\""));
        }
        if self.role.is_none()
            && self.name.is_none()
            && self.name_has.is_none()
            && self.name_counted.is_none()
            && self.holding.is_none()
        {
            return Err("name what you mean with role, name, name_has or holding".to_owned());
        }
        if self.of.is_some() && self.nth.is_none() {
            return Err("of goes with nth".to_owned());
        }
        if self.nth == Some(0) {
            return Err("nth counts from 1".to_owned());
        }
        self.within.as_ref().map_or(Ok(()), |w| w.check())
    }
}

/// What `expect` wants of the thing it names, beyond its being there.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub value: Option<String>,
    pub checked: Option<bool>,
    pub disabled: Option<bool>,
    pub count: Option<usize>,
}

#[derive(Debug, Clone)]
pub enum Step {
    Open { url: String, status: Option<u16> },
    Click(Target),
    Fill(Target, String),
    FillSecret(Target, String, String),
    Select(Target, String),
    Set(Target, bool),
    Press(Target, String),
    Submit(Target),
    Back,
    SignIn(String, Option<String>),
    Network(String),
    Expect(Target, State),
    ExpectGone(Target),
    ExpectText(String),
    ExpectNoText(String),
    ExpectUrl(String),
    ExpectNoProblems { ignore: Vec<String> },
    ExpectAccessible { ignore: Vec<String> },
}

impl Step {
    pub fn describe(&self) -> String {
        match self {
            Step::Open { url, .. } => format!("open {url}"),
            Step::Click(t) => format!("click {}", t.describe()),
            Step::Fill(t, text) => format!("fill {} with \"{text}\"", t.describe()),
            Step::FillSecret(t, login, secret) => {
                format!("fill {} with the {secret} of {login}", t.describe())
            }
            Step::Select(t, option) => format!("choose \"{option}\" in {}", t.describe()),
            Step::Set(t, true) => format!("tick {}", t.describe()),
            Step::Set(t, false) => format!("untick {}", t.describe()),
            Step::Press(t, key) => format!("press {key} in {}", t.describe()),
            Step::Submit(t) => format!("submit {}", t.describe()),
            Step::Back => "go back".to_owned(),
            Step::SignIn(login, _) => format!("sign in as {login}"),
            Step::Network(name) => format!("change the connection to {name}"),
            Step::Expect(t, state) => {
                let mut out = format!("expect {}", t.describe());
                if let Some(v) = &state.value {
                    out.push_str(&format!(" holding \"{v}\""));
                }
                if let Some(c) = state.checked {
                    out.push_str(if c { " ticked" } else { " not ticked" });
                }
                if let Some(d) = state.disabled {
                    out.push_str(if d { " disabled" } else { " enabled" });
                }
                if let Some(n) = state.count {
                    out.push_str(&format!(", {n} of them"));
                }
                out
            }
            Step::ExpectGone(t) => format!("expect no {}", t.describe()),
            Step::ExpectText(text) => format!("expect the words \"{text}\""),
            Step::ExpectNoText(text) => format!("expect the words \"{text}\" to be gone"),
            Step::ExpectUrl(url) => format!("expect the address to have \"{url}\""),
            Step::ExpectNoProblems { .. } => "expect no errors or broken requests".to_owned(),
            Step::ExpectAccessible { .. } => "expect no accessibility faults".to_owned(),
        }
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawStep {
    open: Option<String>,
    click: Option<Target>,
    fill: Option<Target>,
    fill_secret: Option<Target>,
    select: Option<Target>,
    set: Option<Target>,
    press: Option<Target>,
    submit: Option<Target>,
    back: Option<bool>,
    sign_in: Option<String>,
    network: Option<String>,
    expect: Option<Target>,
    expect_gone: Option<Target>,
    expect_text: Option<String>,
    expect_no_text: Option<String>,
    expect_url: Option<String>,
    expect_no_problems: Option<bool>,
    expect_accessible: Option<bool>,
    // What goes with one of the above.
    accept_dialogs: Option<bool>,
    text: Option<String>,
    login: Option<String>,
    secret: Option<String>,
    option: Option<String>,
    checked: Option<bool>,
    key: Option<String>,
    url: Option<String>,
    value: Option<String>,
    disabled: Option<bool>,
    count: Option<usize>,
    status: Option<u16>,
    ignore: Option<Vec<String>>,
    timeout_ms: Option<u32>,
    #[serde(rename = "as")]
    who: Option<String>,
    reloading: Option<bool>,
    force: Option<bool>,
}

/// A step as the file plans it.
#[derive(Debug, Clone)]
pub struct Planned {
    pub step: Step,
    /// How long it may wait for what it names.
    pub wait_ms: u32,
    /// Whose step it is: a place in `people`, or 0 in a check with none. `None` is everyone's,
    /// for a step that only judges what there is.
    pub who: Option<usize>,
    /// Load the page again while waiting, as a person does on a site that does not update itself.
    pub reloading: bool,
    /// Answer yes to a pop-up that asks while this step runs.
    pub accept_dialogs: bool,
    /// Act on a control Ekyuma reads as one a person could not use.
    pub force: bool,
}

#[derive(Debug)]
pub struct Check {
    pub name: String,
    pub base: String,
    pub allow: Vec<String>,
    pub allow_private: Vec<String>,
    pub network: Option<String>,
    /// The IANA zone page scripts run in. UTC when left out.
    pub time_zone: Option<String>,
    pub scripts: bool,
    pub max_requests: Option<u32>,
    /// The names of the people the check plays, each with a browser of their own. Empty in a
    /// check of one.
    pub people: Vec<String>,
    pub steps: Vec<Planned>,
    /// Whether a step holds `{run}`, so that the run's own name is part of what it does.
    pub uses_run: bool,
}

impl Check {
    /// `file_name` stands in for a check with no name, and `run` for `{run}` in the steps.
    pub fn parse(text: &str, file_name: &str, run: &str) -> Result<Self, String> {
        let raw: RawCheck = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if raw.steps.is_empty() {
            return Err("a check needs at least one step".to_owned());
        }
        let timeout = raw.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS);
        let people = people(raw.people)?;
        let mut steps = Vec::new();
        let mut uses_run = false;
        for (i, mut value) in raw.steps.into_iter().enumerate() {
            uses_run |= name_run(&mut value, run);
            let step = serde_json::from_value::<RawStep>(value)
                .map_err(|e| e.to_string())
                .and_then(|s| planned(s, &people, timeout))
                .map_err(|e| format!("step {}: {e}", i + 1))?;
            steps.push(step);
        }
        if let Some(zone) = &raw.time_zone
            && !ekyuma_act::known_time_zone(zone)
        {
            return Err("time_zone is not a known IANA zone name".to_owned());
        }
        Ok(Self {
            name: raw.name.unwrap_or_else(|| file_name.to_owned()),
            base: raw.base,
            allow: raw.allow,
            allow_private: raw.allow_private,
            network: raw.network,
            time_zone: raw.time_zone,
            scripts: raw.scripts.unwrap_or(true),
            max_requests: raw.max_requests,
            people,
            steps,
            uses_run,
        })
    }

    /// The logins the steps name.
    pub fn logins(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .steps
            .iter()
            .filter_map(|p| match &p.step {
                Step::SignIn(login, _) | Step::FillSecret(_, login, _) => Some(login.as_str()),
                _ => None,
            })
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }
}

fn people(raw: Option<Vec<String>>) -> Result<Vec<String>, String> {
    let Some(people) = raw else {
        return Ok(Vec::new());
    };
    if people.is_empty() || people.len() > MAX_PEOPLE {
        return Err(format!("people lists 1 to {MAX_PEOPLE} names"));
    }
    for (i, name) in people.iter().enumerate() {
        // A name is part of a picture's file name.
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if name.is_empty() || name.len() > MAX_PERSON_NAME || !name.chars().all(plain) {
            return Err(format!(
                "a person's name is up to {MAX_PERSON_NAME} letters, digits, - and _"
            ));
        }
        if people[..i].iter().any(|n| n.eq_ignore_ascii_case(name)) {
            return Err(format!("\"{name}\" is in people twice"));
        }
    }
    Ok(people)
}

/// Put the run's name where a step says `{run}`, and say whether any did.
fn name_run(value: &mut serde_json::Value, run: &str) -> bool {
    use serde_json::Value;
    match value {
        Value::String(text) if text.contains("{run}") => {
            *text = text.replace("{run}", run);
            true
        }
        // Each is visited, not only as far as the first that had it.
        Value::Array(all) => all.iter_mut().fold(false, |any, v| name_run(v, run) | any),
        Value::Object(all) => all
            .values_mut()
            .fold(false, |any, v| name_run(v, run) | any),
        _ => false,
    }
}

fn planned(mut s: RawStep, people: &[String], timeout: u32) -> Result<Planned, String> {
    let wait_ms = s.timeout_ms.take().unwrap_or(timeout).min(MAX_TIMEOUT_MS);
    let who = s.who.take();
    let reloading = s.reloading.take().unwrap_or(false);
    let accept_dialogs = s.accept_dialogs.take() == Some(true);
    let force = s.force.take();
    let step = step(s)?;
    let acts = matches!(
        step,
        Step::Click(_)
            | Step::Press(..)
            | Step::Submit(_)
            | Step::Set(..)
            | Step::Fill(..)
            | Step::Select(..)
    );
    if accept_dialogs && !acts {
        return Err("accept_dialogs goes with a step that acts".to_owned());
    }
    // A submit is not held back by how the control reads, and takes no `force`.
    let forceable = matches!(
        step,
        Step::Click(_)
            | Step::Fill(..)
            | Step::FillSecret(..)
            | Step::Select(..)
            | Step::Set(..)
            | Step::Press(..)
    );
    if force.is_some() && !forceable {
        return Err("force does not go with this step".to_owned());
    }
    let judges = matches!(
        step,
        Step::ExpectNoProblems { .. } | Step::ExpectAccessible { .. }
    );
    let who = match who {
        Some(_) if people.is_empty() => {
            return Err("\"as\" needs \"people\" in the file".to_owned());
        }
        Some(name) => Some(people.iter().position(|p| *p == name).ok_or_else(|| {
            format!(
                "there is nobody called \"{name}\": people are {}",
                people.join(", ")
            )
        })?),
        None if people.is_empty() => Some(0),
        None if judges => None,
        None => return Err("say whose step it is with \"as\"".to_owned()),
    };
    let waits = matches!(
        step,
        Step::Expect(..) | Step::ExpectGone(_) | Step::ExpectText(_) | Step::ExpectNoText(_)
    );
    if reloading && !waits {
        return Err(
            "reloading goes with expect, expect_gone, expect_text or expect_no_text".to_owned(),
        );
    }
    Ok(Planned {
        step,
        wait_ms,
        who,
        reloading,
        accept_dialogs,
        force: force == Some(true),
    })
}

fn step(mut s: RawStep) -> Result<Step, String> {
    const ONE: &str = "give one of open, click, fill, fill_secret, select, set, press, submit, back, sign_in, network, expect, expect_gone, expect_text, expect_no_text, expect_url, expect_no_problems or expect_accessible";
    let mut found = Vec::new();
    let target = |t: Target| t.check().map(|()| t);
    let need = |v: Option<String>, what: &str| v.ok_or_else(|| format!("it needs {what}"));
    if let Some(url) = s.open.take() {
        found.push(Step::Open {
            url,
            status: s.status.take(),
        });
    }
    if let Some(t) = s.click.take() {
        found.push(Step::Click(target(t)?));
    }
    if let Some(t) = s.fill.take() {
        found.push(Step::Fill(target(t)?, need(s.text.take(), "text")?));
    }
    if let Some(t) = s.fill_secret.take() {
        found.push(Step::FillSecret(
            target(t)?,
            need(s.login.take(), "login")?,
            need(s.secret.take(), "secret")?,
        ));
    }
    if let Some(t) = s.select.take() {
        found.push(Step::Select(target(t)?, need(s.option.take(), "option")?));
    }
    if let Some(t) = s.set.take() {
        let checked = s.checked.take().ok_or("it needs checked")?;
        found.push(Step::Set(target(t)?, checked));
    }
    if let Some(t) = s.press.take() {
        found.push(Step::Press(target(t)?, need(s.key.take(), "key")?));
    }
    if let Some(t) = s.submit.take() {
        found.push(Step::Submit(target(t)?));
    }
    if s.back.take() == Some(true) {
        found.push(Step::Back);
    }
    if let Some(login) = s.sign_in.take() {
        found.push(Step::SignIn(login, s.url.take()));
    }
    if let Some(name) = s.network.take() {
        found.push(Step::Network(name));
    }
    if let Some(t) = s.expect.take() {
        let state = State {
            value: s.value.take(),
            checked: s.checked.take(),
            disabled: s.disabled.take(),
            count: s.count.take(),
        };
        if state.count.is_some()
            && (state.value.is_some() || state.checked.is_some() || state.disabled.is_some())
        {
            return Err("give count in a step of its own".to_owned());
        }
        found.push(Step::Expect(target(t)?, state));
    }
    if let Some(t) = s.expect_gone.take() {
        found.push(Step::ExpectGone(target(t)?));
    }
    if let Some(text) = s.expect_text.take() {
        found.push(Step::ExpectText(text));
    }
    if let Some(text) = s.expect_no_text.take() {
        found.push(Step::ExpectNoText(text));
    }
    if let Some(url) = s.expect_url.take() {
        found.push(Step::ExpectUrl(url));
    }
    if s.expect_no_problems.take() == Some(true) {
        found.push(Step::ExpectNoProblems {
            ignore: s.ignore.take().unwrap_or_default(),
        });
    }
    if s.expect_accessible.take() == Some(true) {
        found.push(Step::ExpectAccessible {
            ignore: s.ignore.take().unwrap_or_default(),
        });
    }
    // Anything still here goes with no step that was given, and would be silently ignored.
    let left = [
        ("text", s.text.is_some()),
        ("login", s.login.is_some()),
        ("secret", s.secret.is_some()),
        ("option", s.option.is_some()),
        ("checked", s.checked.is_some()),
        ("key", s.key.is_some()),
        ("url", s.url.is_some()),
        ("value", s.value.is_some()),
        ("disabled", s.disabled.is_some()),
        ("count", s.count.is_some()),
        ("status", s.status.is_some()),
        ("ignore", s.ignore.is_some()),
    ];
    if found.len() != 1 {
        return Err(ONE.to_owned());
    }
    if let Some((name, _)) = left.iter().find(|(_, there)| *there) {
        return Err(format!("{name} does not go with this step"));
    }
    Ok(found.remove(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(json: &str) -> Result<Check, String> {
        Check::parse(
            &format!(r#"{{"base":"http://localhost:3000","steps":[{json}]}}"#),
            "f",
            "r1",
        )
    }

    #[test]
    fn a_mistake_is_named_with_its_step() {
        for (bad, says) in [
            (r#"{"clik":{"name":"a"}}"#, "unknown field"),
            (r#"{"click":{}}"#, "role, name, name_has or holding"),
            (r#"{"click":{"name":"a"},"text":"x"}"#, "text does not go"),
            (r#"{"click":{"name":"a"},"open":"/"}"#, "give one of"),
            (r#"{"fill":{"name":"a"}}"#, "needs text"),
            (r#"{"click":{"name":"a","nth":0}}"#, "from 1"),
            (r#"{"expect_gone":{"role":"buton"}}"#, "no role"),
            (
                r#"{"expect":{"name":"a"},"count":1,"disabled":false}"#,
                "of its own",
            ),
        ] {
            let error = steps(bad).unwrap_err();
            assert!(error.starts_with("step 1: "), "{error}");
            assert!(error.contains(says), "{bad}: {error}");
        }
    }

    #[test]
    fn logins_are_the_ones_the_steps_name() {
        let check = steps(
            r#"{"sign_in":"b"},{"fill_secret":{"name":"p"},"login":"a","secret":"pass"},{"sign_in":"a"}"#,
        )
        .unwrap();
        assert_eq!(check.logins(), ["a", "b"]);
        assert_eq!(check.name, "f");
        assert!(check.scripts);
    }

    fn two(json: &str) -> Result<Check, String> {
        Check::parse(
            &format!(
                r#"{{"base":"http://localhost:3000","people":["ann","ben"],"steps":[{json}]}}"#
            ),
            "f",
            "r1",
        )
    }

    #[test]
    fn a_step_of_a_check_with_people_says_whose_it_is() {
        for (bad, says) in [
            (r#"{"open":"/"}"#, "whose step"),
            (r#"{"open":"/","as":"bob"}"#, "people are ann, ben"),
            (
                r#"{"open":"/","as":"ann","reloading":true}"#,
                "reloading goes with",
            ),
        ] {
            let error = two(bad).unwrap_err();
            assert!(error.contains(says), "{bad}: {error}");
        }
        let check = two(
            r#"{"fill":{"name":"a"},"text":"hi {run}","as":"ben"},{"expect_text":"hi {run}","as":"ann","reloading":true},{"expect_no_problems":true}"#,
        )
        .unwrap();
        assert!(check.uses_run);
        assert_eq!(
            check.steps.iter().map(|p| p.who).collect::<Vec<_>>(),
            [Some(1), Some(0), None]
        );
        assert!(check.steps[1].reloading);
        assert_eq!(check.steps[1].step.describe(), "expect the words \"hi r1\"");
        assert!(!steps(r#"{"open":"/"}"#).unwrap().uses_run);
        let error = steps(r#"{"open":"/","as":"ann"}"#).unwrap_err();
        assert!(error.contains("needs \"people\""), "{error}");
    }

    #[test]
    fn people_are_plain_names_each_once() {
        for bad in [r#"[]"#, r#"["a b"]"#, r#"["../a"]"#, r#"["ann","Ann"]"#] {
            let file = format!(
                r#"{{"base":"http://localhost:3000","people":{bad},"steps":[{{"expect_no_problems":true}}]}}"#
            );
            assert!(Check::parse(&file, "f", "r1").is_err(), "{bad}");
        }
    }
}
