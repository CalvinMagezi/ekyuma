//! One check, step by step, and what to say when a step does not come out.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ekyuma_act::{ActError, Action, SignInOutcome};
use ekyuma_core::{Event, Problems};
use ekyuma_net::{Network, Origin, Policy, Refusal, display_url};
use url::Url;

use super::page::{Missing, View, shown};
use super::report::{Failure, Report, StepReport};
use super::spec::{Check, State, Step};
use crate::protocol::ProfileSpec;
use crate::server::{LaneError, Live, lane};
use crate::tape::TapeFile;

/// How long one look at a waiting page lasts.
const LOOK_MS: u32 = 250;
const MAX_REQUESTS: u32 = 1_000;
const MAX_MILLIS: u64 = 300_000;

/// A login the person running the check has set up. The check file only names it, so a file cannot
/// send a password anywhere its owner did not say.
pub fn login(name: &str, var: &dyn Fn(&str) -> Option<String>) -> Result<ProfileSpec, String> {
    let [origins_key, user_key, pass_key] = login_variables(name);
    let get = |key: String| {
        var(&key)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("the login \"{name}\" needs the variable {key}"))
    };
    let origins = get(origins_key)?
        .split(',')
        .map(|o| o.trim().to_owned())
        .filter(|o| !o.is_empty())
        .collect();
    let secrets = BTreeMap::from([
        ("user".to_owned(), get(user_key)?),
        ("pass".to_owned(), get(pass_key)?),
    ]);
    Ok(ProfileSpec {
        name: name.to_owned(),
        origins,
        secrets,
    })
}

/// The variables a login is read from: its origins, its user and its password.
pub fn login_variables(name: &str) -> [String; 3] {
    let stem: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    ["ORIGINS", "USER", "PASS"].map(|part| format!("EKYUMA_LOGIN_{stem}_{part}"))
}

/// The check may go to its app and to what it lists. An app on this machine or its network is
/// allowed there, since that is what the check says it is about.
fn policy(check: &Check, base: &Url) -> Result<Policy, String> {
    let bad = |_| "an origin in the check is not scheme://host[:port]".to_owned();
    let origin = base.origin().ascii_serialization();
    let public = Policy::listed()
        .allow(&origin)
        .map_err(bad)?
        .check_url(base.as_str());
    let local = matches!(public, Err(Refusal::Name(_) | Refusal::Address { .. }));
    let mut policy = Policy::listed();
    // First: the first entry for an origin is the one that counts, and `base` may be named here.
    for o in &check.allow_private {
        policy = policy.allow_private(o).map_err(bad)?;
    }
    policy = if local {
        policy.allow_private(&origin)
    } else {
        policy.allow(&origin)
    }
    .map_err(bad)?;
    for o in &check.allow {
        policy = policy.allow(o).map_err(bad)?;
    }
    policy.max_requests = check.max_requests.unwrap_or(MAX_REQUESTS);
    policy.max_millis = MAX_MILLIS;
    Ok(policy)
}

fn network(name: &str) -> Result<Network, String> {
    Network::from_name(name).ok_or_else(|| "network is online, 3g, 2g, flaky or offline".to_owned())
}

/// Run a check. `Err` is a fault in what the check asks for, not in the app.
pub fn run(
    check: &Check,
    tape: Option<&mut TapeFile>,
    screenshot: Option<&std::path::Path>,
    var: &dyn Fn(&str) -> Option<String>,
) -> Result<Report, String> {
    let base = Url::parse(&check.base).map_err(|_| "base is not an address".to_owned())?;
    Origin::of(&base).map_err(|_| "base is not an http or https address".to_owned())?;
    let logins = check
        .logins()
        .into_iter()
        .map(|name| login(name, var))
        .collect::<Result<Vec<_>, _>>()?;
    let start = check.network.as_deref().map(network).transpose()?;
    let mut s = lane(
        policy(check, &base)?,
        check.scripts,
        start,
        &logins,
        tape.as_deref(),
    )
    .map_err(|e| match e {
        LaneError::Tls => "could not set up TLS".to_owned(),
        LaneError::Act(e) => e.to_string(),
        LaneError::Profile(m) => m,
    })?;
    if let Some(zone) = &check.time_zone {
        s.set_time_zone(zone);
    }

    let mut report = Report::new(&check.name);
    let began = Instant::now();
    for (i, (step, wait)) in check.steps.iter().enumerate() {
        let from = s.events().events().len();
        s.set_force(check.forced.contains(&i));
        s.set_accept_dialogs(check.accepting.contains(&i));
        let result = take(&mut s, &base, step, Duration::from_millis(u64::from(*wait)));
        s.set_accept_dialogs(false);
        s.set_force(false);
        let problems = Problems::read(&s.events().events()[from..]);
        let failed = result.is_err();
        report.steps.push(StepReport {
            number: i + 1,
            step: step.describe(),
            ok: !failed,
            problems: (problems != Problems::default()).then_some(problems),
        });
        if let Err(missing) = result {
            report.failure = Some(failure(&mut s, missing, screenshot));
            break;
        }
    }
    report.ok = report.failure.is_none();
    report.not_run = check.steps.len() - report.steps.len();
    report.millis = began.elapsed().as_millis() as u64;
    report.data_kb = s.usage().data_kb;
    if let Some(tape) = tape {
        tape.write();
    }
    Ok(report.scrubbed(&s))
}

fn failure(s: &mut Live, missing: Missing, screenshot: Option<&std::path::Path>) -> Failure {
    let url = address(s, false).1;
    let title = s.tree().ok().and_then(|t| t.title).unwrap_or_default();
    let mut failure = Failure {
        why: missing.why,
        closest: missing.closest,
        url,
        title: shown(s, &title),
        page: view(s).map(|v| v.lines()).unwrap_or_default(),
        screenshot: None,
        screenshot_problem: None,
    };
    if let Some(path) = screenshot
        && s.page().is_some()
    {
        match picture(s, path) {
            Ok(()) => failure.screenshot = Some(path.display().to_string()),
            Err(e) => failure.screenshot_problem = Some(e),
        }
    }
    failure
}

#[cfg(feature = "screenshot")]
fn picture(s: &mut Live, path: &std::path::Path) -> Result<(), String> {
    let shot = s
        .screenshot(ekyuma_act::ShotOptions::default())
        .map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, shot.png).map_err(|e| e.to_string())
}

#[cfg(not(feature = "screenshot"))]
fn picture(_: &mut Live, _: &std::path::Path) -> Result<(), String> {
    Err("this build cannot draw pictures".to_owned())
}

fn view(s: &mut Live) -> Result<View, String> {
    View::now(s)
}

/// The address, to match and to show. A hash router's screen is in the fragment, which is left
/// out unless it is what is asked about.
fn address(s: &Live, fragment: bool) -> (String, String) {
    let Some(page) = s.page() else {
        return Default::default();
    };
    let mut url = display_url(&page.url);
    if fragment && let Some(f) = page.url.fragment() {
        url.push('#');
        url.push_str(f);
    }
    (s.scrub_for_matching(&url), s.scrub(&url))
}

/// Whether the page, as it is at this moment, gives what a step expects of it. Nothing is done to
/// the page and nothing is waited for.
pub(super) fn holds(s: &mut Live, step: &Step) -> Result<(), Missing> {
    match step {
        Step::Expect(..)
        | Step::ExpectGone(_)
        | Step::ExpectText(_)
        | Step::ExpectNoText(_)
        | Step::ExpectUrl(_)
        | Step::ExpectNoProblems { .. }
        | Step::ExpectAccessible { .. } => {
            let base = s.page().map(|p| p.url.clone());
            let base = base.ok_or_else(|| Missing::from("no page is open".to_owned()))?;
            take(s, &base, step, Duration::ZERO)
        }
        _ => Err(Missing::from("not an expectation".to_owned())),
    }
}

/// Why the browser could not do something. Its words can quote what a server sent.
fn refused(s: &Live, error: impl std::fmt::Display) -> Missing {
    Missing::from(s.scrub(&error.to_string()))
}

/// Look until the page gives what is asked, the time is up, or nothing more can happen to it.
fn until<T>(
    s: &mut Live,
    wait: Duration,
    mut look: impl FnMut(&Live, &View) -> Result<T, Missing>,
) -> Result<T, Missing> {
    let began = Instant::now();
    loop {
        let view = view(s).map_err(Missing::from)?;
        let missing = match look(s, &view) {
            Ok(found) => return Ok(found),
            Err(missing) => missing,
        };
        let left = wait.saturating_sub(began.elapsed());
        let gave_up = if left.is_zero() {
            format!("waited {} ms", wait.as_millis())
        } else {
            let look = left.as_millis().min(u128::from(LOOK_MS)) as u32;
            let waited = s.wait(look).map_err(|e| refused(s, e))?;
            // A wait that changed nothing and came back early had nothing to wait for.
            if waited.changed || waited.waited_ms + 5 >= look {
                continue;
            }
            "the page had nothing left to do".to_owned()
        };
        let why = format!("{} ({gave_up})", missing.why);
        return Err(Missing { why, ..missing });
    }
}

fn take(s: &mut Live, base: &Url, step: &Step, wait: Duration) -> Result<(), Missing> {
    let act = |s: &mut Live, action: Action| {
        s.act(action).map(|_| ()).map_err(|e| match e {
            ActError::Blocked(why) => Missing::from(format!(
                "a person could not use this: {why}. This is Ekyuma's reading of the page; if it \
                 is wrong, add \"force\": true to the step"
            )),
            e => refused(s, e),
        })
    };
    let reference = |s: &mut Live, target: &super::spec::Target| {
        until(s, wait, |_, view| {
            let node = view.one(target)?;
            if node.disabled {
                return Err(Missing::from(format!("{} is disabled", node.describe())));
            }
            node.reference.clone().ok_or_else(|| {
                Missing::from(format!("{} is not something to act on", node.describe()))
            })
        })
    };
    match step {
        Step::Open { url, status } => {
            let url = base
                .join(url)
                .map_err(|_| Missing::from("that is not an address".to_owned()))?;
            let out = s.open(url.as_str()).map_err(|e| refused(s, e))?;
            let got = out.status.unwrap_or_default();
            match status {
                Some(want) if *want != got => Err(Missing::from(format!(
                    "the page answered {got}, not {want}"
                ))),
                None if got >= 400 => Err(Missing::from(format!("the page answered {got}"))),
                _ => Ok(()),
            }
        }
        Step::Click(t) => {
            let reference = reference(s, t)?;
            act(s, Action::Click { reference })
        }
        Step::Fill(t, text) => {
            let reference = reference(s, t)?;
            let text = text.clone();
            act(s, Action::Fill { reference, text })
        }
        Step::FillSecret(t, login, secret) => {
            let reference = reference(s, t)?;
            let (profile, secret) = (login.clone(), secret.clone());
            act(
                s,
                Action::FillSecret {
                    reference,
                    profile,
                    secret,
                },
            )
        }
        Step::Select(t, option) => {
            let reference = reference(s, t)?;
            let option = option.clone();
            act(s, Action::Select { reference, option })
        }
        Step::Set(t, checked) => {
            let reference = reference(s, t)?;
            let checked = *checked;
            act(s, Action::Check { reference, checked })
        }
        Step::Press(t, key) => {
            let reference = reference(s, t)?;
            let key = key.clone();
            act(s, Action::Press { reference, key })
        }
        Step::Submit(t) => {
            let reference = reference(s, t)?;
            act(s, Action::Submit { reference })
        }
        Step::Back => act(s, Action::Back),
        Step::SignIn(login, url) => {
            let url = url
                .as_deref()
                .map(|u| base.join(u))
                .transpose()
                .map_err(|_| Missing::from("that is not an address".to_owned()))?;
            let done = s
                .sign_in(Some(login), url.as_ref().map(Url::as_str))
                .map_err(|e| refused(s, e))?;
            match done.outcome {
                SignInOutcome::SignedIn => Ok(()),
                other => Err(Missing::from(format!(
                    "the sign-in came to {}",
                    other.word()
                ))),
            }
        }
        Step::Network(name) => {
            let network = network(name).map_err(Missing::from)?;
            s.set_network(network).map_err(|e| refused(s, e))
        }
        Step::Expect(t, state) => until(s, wait, |_, view| expect(view, t, state)),
        Step::ExpectGone(t) => until(s, wait, |_, view| match view.find(t).len() {
            0 => Ok(()),
            _ => Err(Missing::from(format!("{} is still there", t.describe()))),
        }),
        Step::ExpectText(text) => until(s, wait, |_, view| {
            view.says(text)
                .then_some(())
                .ok_or_else(|| Missing::from(format!("the page does not say \"{text}\"")))
        }),
        Step::ExpectNoText(text) => until(s, wait, |_, view| {
            (!view.says(text))
                .then_some(())
                .ok_or_else(|| Missing::from(format!("the page still says \"{text}\"")))
        }),
        Step::ExpectUrl(part) => until(s, wait, |s, _| {
            let (url, shown) = address(s, part.contains('#'));
            url.contains(part.as_str())
                .then_some(())
                .ok_or_else(|| Missing::from(format!("the address is {shown}")))
        }),
        Step::ExpectAccessible { ignore } => accessible(s, ignore),
        Step::ExpectNoProblems { ignore } => {
            // What is ignored goes before the lists are read, which keep only so many of each.
            let ignored = |text: &str| {
                let text = s.scrub(text);
                ignore.iter().any(|i| text.contains(i.as_str()))
            };
            let judged: Vec<Event> = s
                .events()
                .events()
                .iter()
                .filter(|event| match event {
                    Event::Console { text, .. } => !ignored(text),
                    Event::Response { url, .. }
                    | Event::Refused { url, .. }
                    | Event::Failed { url, .. } => !ignored(url),
                    _ => true,
                })
                .cloned()
                .collect();
            let found = Problems::read(&judged);
            if found.is_clean() {
                Ok(())
            } else {
                Err(Missing::from(format!(
                    "the run has had errors ({}) and broken requests ({}), listed below by step",
                    found.errors.len(),
                    found.requests.len()
                )))
            }
        }
    }
}

/// The most accessibility faults one failure names.
const MAX_FAULTS: usize = 10;

/// The page as it is now, judged once: put the step after one that waits for the page.
fn accessible(s: &mut Live, ignore: &[String]) -> Result<(), Missing> {
    let mut found = s.audit().map_err(|e| refused(s, e))?;
    found.retain(|f| {
        !ignore
            .iter()
            .any(|i| f.rule == i || f.element.contains(i.as_str()))
    });
    if found.is_empty() {
        return Ok(());
    }
    let mut closest: Vec<String> = found
        .iter()
        .take(MAX_FAULTS)
        .map(|f| format!("{}: {}: {}", f.rule, f.element, f.why))
        .collect();
    if found.len() > closest.len() {
        closest.push(format!("and {} more", found.len() - closest.len()));
    }
    Err(Missing {
        why: format!("the page has {} accessibility faults", found.len()),
        closest,
    })
}

fn expect(view: &View, target: &super::spec::Target, state: &State) -> Result<(), Missing> {
    let found = view.find(target);
    if let Some(count) = state.count {
        if found.len() != count {
            return Err(Missing::from(format!(
                "there are {} of {}, not {count}",
                found.len(),
                target.describe()
            )));
        }
        return Ok(());
    }
    if found.is_empty() {
        return Err(view.missing(target));
    }
    if state.value.is_none() && state.checked.is_none() && state.disabled.is_none() {
        return Ok(());
    }
    let node = view.one(target)?;
    if let Some(value) = &state.value
        && !node.holds(value)
    {
        return Err(Missing::from(format!(
            "{} holds \"{}\", not \"{value}\"",
            node.describe(),
            node.shown_value()
        )));
    }
    if let Some(checked) = state.checked
        && node.checked != Some(checked)
    {
        let is = if checked { "not ticked" } else { "ticked" };
        return Err(Missing::from(format!("{} is {is}", node.describe())));
    }
    if let Some(disabled) = state.disabled
        && node.disabled != disabled
    {
        let is = if disabled { "enabled" } else { "disabled" };
        return Err(Missing::from(format!("{} is {is}", node.describe())));
    }
    Ok(())
}
