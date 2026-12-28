//! One check, step by step, and what to say when a step does not come out.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ekyuma_act::{ActError, Action, SignInOutcome};
use ekyuma_core::{Event, Problems};
use ekyuma_net::{Network, Origin, Policy, Refusal, display_url};
use url::Url;

use super::page::{Missing, View, shown};
use super::person::{Person, Stopped};
use super::report::{Elsewhere, Failure, Report, StepReport};
use super::spec::{Check, Planned, State, Step};
use crate::protocol::ProfileSpec;
use crate::server::{LaneError, Live, lane};
use crate::tape::TapeFile;
use crate::worker::{stack_bytes, taken_mb};

/// How long one look at a waiting page lasts.
const LOOK_MS: u32 = 250;
/// When a step that reloads first does, and how long it leaves each load after that.
const FIRST_RELOAD: Duration = Duration::from_millis(250);
const RELOAD_EVERY: Duration = Duration::from_secs(1);
/// How long a page reloaded to explain a failure is given.
const AFTER_RELOAD: Duration = Duration::from_secs(1);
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

/// How a run of a check is carried out.
pub struct Run<'a> {
    pub tape: Option<&'a mut TapeFile>,
    pub screenshot: Option<&'a Path>,
    /// The cap on the whole process's memory, which each browser's stack has to fit in.
    pub memory_mb: Option<u64>,
}

/// Run a check. `Err` is a fault in what the check asks for, not in the app.
pub fn run(
    check: &Check,
    how: Run,
    var: &(dyn Fn(&str) -> Option<String> + Sync),
) -> Result<Report, String> {
    let base = Url::parse(&check.base).map_err(|_| "base is not an address".to_owned())?;
    Origin::of(&base).map_err(|_| "base is not an http or https address".to_owned())?;
    let logins = check
        .logins()
        .into_iter()
        .map(|name| login(name, var))
        .collect::<Result<Vec<_>, _>>()?;
    let start = check.network.as_deref().map(network).transpose()?;
    if how.tape.is_some() && !check.people.is_empty() {
        return Err("--record and --replay are not for a check with people".to_owned());
    }
    let policy = policy(check, &base)?;
    // Every browser holds every login, so that what one person's page shows of another's secret
    // is blanked like its own.
    let browsers = check.people.len().max(1);
    // The cap and what is already held of it are shared out between the browsers.
    let share = browsers as u64;
    let stack = stack_bytes(how.memory_mb.map(|mb| mb / share), taken_mb() / share);
    let tape = how.tape.as_deref();
    let began = Instant::now();
    let open = |policy: Policy| {
        let mut s = lane(policy, check.scripts, start, &logins, tape).map_err(|e| match e {
            LaneError::Tls => "could not set up TLS".to_owned(),
            LaneError::Act(e) => e.to_string(),
            LaneError::Profile(m) => m,
        })?;
        if let Some(zone) = &check.time_zone {
            s.set_time_zone(zone);
        }
        Ok::<_, String>(s)
    };
    let report = std::thread::scope(|scope| {
        let mut people = Vec::new();
        if browsers == 1 {
            people.push(Person::Alone(Box::new(open(policy.clone())?.into())));
        } else {
            for _ in 0..browsers {
                let (policy, open) = (policy.clone(), &open);
                people.push(Person::among(scope, stack, move || open(policy))?);
            }
        }
        play(check, &base, &people, how.screenshot)
    });
    let mut report = report?;
    report.millis = began.elapsed().as_millis() as u64;
    if let Some(tape) = how.tape {
        tape.write();
    }
    Ok(report)
}

/// The steps in order, each in the browser of the person whose step it is.
fn play<'env>(
    check: &'env Check,
    base: &'env Url,
    people: &[Person<'_, 'env>],
    screenshot: Option<&Path>,
) -> Result<Report, String> {
    let stopped =
        |number: usize| move |_: Stopped| format!("the browser engine stopped at step {number}");
    let mut report = Report::new(&check.name);
    // How far each person's log has been read into the steps' problems.
    let mut read = vec![0; people.len()];
    for (i, planned) in check.steps.iter().enumerate() {
        let number = i + 1;
        let turns: Vec<usize> = match planned.who {
            Some(who) => vec![who],
            None => (0..people.len()).collect(),
        };
        let mut events = Vec::new();
        let mut failed = None;
        for who in turns {
            let from = read[who];
            let (result, new, to) = people[who]
                .ask(move |s| {
                    s.set_force(planned.force);
                    s.set_accept_dialogs(planned.accept_dialogs);
                    let result = take(
                        s,
                        base,
                        &planned.step,
                        Duration::from_millis(u64::from(planned.wait_ms)),
                        planned.reloading,
                    );
                    s.set_accept_dialogs(false);
                    s.set_force(false);
                    let all = s.events().events();
                    (result, all[from..].to_vec(), all.len())
                })
                .map_err(stopped(number))?;
            events.extend(new);
            read[who] = to;
            if let Err(missing) = result {
                failed = Some((who, missing));
                break;
            }
        }
        let problems = Problems::read(&events);
        report.steps.push(StepReport {
            number,
            who: planned.who.and_then(|who| check.people.get(who).cloned()),
            step: planned.step.describe(),
            ok: failed.is_none(),
            problems: (problems != Problems::default()).then_some(problems),
        });
        if let Some((who, missing)) = failed {
            report.failure = Some(
                explain(check, base, people, who, planned, missing, screenshot)
                    .map_err(stopped(number))?,
            );
            break;
        }
    }
    report.ok = report.failure.is_none();
    report.not_run = check.steps.len() - report.steps.len();
    for person in people {
        report.data_kb += person
            .ask(|s| s.usage().data_kb)
            .map_err(stopped(report.steps.len()))?;
    }
    // Any browser will do: each holds every login.
    people[0]
        .ask(move |s| report.scrubbed(s))
        .map_err(stopped(check.steps.len()))
}

/// What to say of the step that did not come out, in `who`'s browser.
fn explain<'env>(
    check: &'env Check,
    base: &'env Url,
    people: &[Person<'_, 'env>],
    who: usize,
    planned: &'env Planned,
    missing: Missing,
    screenshot: Option<&Path>,
) -> Result<Failure, Stopped> {
    let path = screenshot.map(Path::to_owned);
    let mut found = people[who].ask(move |s| failure(s, missing, path.as_deref()))?;
    if people.len() < 2 {
        return Ok(found);
    }
    found.who = check.people.get(who).cloned();
    for (other, person) in people.iter().enumerate() {
        if other == who {
            continue;
        }
        let name = check.people[other].clone();
        let path = screenshot.map(|path| beside(path, &name));
        found.others.push(person.ask(move |s| {
            let url = address(s, false).1;
            let title = s.tree().ok().and_then(|t| t.title).unwrap_or_default();
            Elsewhere {
                who: name,
                url,
                title: shown(s, &title),
                screenshot: path
                    .filter(|_| s.page().is_some())
                    .and_then(|p| picture(s, &p).ok().map(|()| p.display().to_string())),
            }
        })?);
    }
    // Whether what another person did was saved but never reached this page is the first thing
    // to know, and a reload says. Not asked of a step that passes on a page with nothing on it.
    // Nor of a field, which a reload puts back as it was whether or not anything was saved.
    let present = match &planned.step {
        Step::Expect(_, state) => {
            state.count != Some(0)
                && state.value.as_deref() != Some("")
                && state.checked != Some(false)
                && state.disabled.is_none()
        }
        Step::ExpectText(_) => true,
        _ => false,
    };
    if present && !planned.reloading {
        let there = people[who].ask(move |s| {
            load_again(s, false).is_ok()
                && take(s, base, &planned.step, AFTER_RELOAD, false).is_ok()
        })?;
        if there {
            found.note = Some(
                "it is there after a reload, so it was saved, but the page did not update by \
                 itself. If that is how the app should work, add \"reloading\": true to the step"
                    .to_owned(),
            );
        }
    }
    Ok(found)
}

/// `1-chat.png` for a person is `1-chat-ben.png`.
fn beside(path: &Path, name: &str) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{stem}-{name}.png"))
}

fn failure(s: &mut Live, missing: Missing, screenshot: Option<&Path>) -> Failure {
    let url = address(s, false).1;
    let title = s.tree().ok().and_then(|t| t.title).unwrap_or_default();
    let mut failure = Failure {
        who: None,
        why: missing.why,
        note: None,
        others: Vec::new(),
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
fn picture(s: &mut Live, path: &Path) -> Result<(), String> {
    let shot = s
        .screenshot(ekyuma_act::ShotOptions::default())
        .map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, shot.png).map_err(|e| e.to_string())
}

#[cfg(not(feature = "screenshot"))]
fn picture(_: &mut Live, _: &Path) -> Result<(), String> {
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
            take(s, &base, step, Duration::ZERO, false)
        }
        _ => Err(Missing::from("not an expectation".to_owned())),
    }
}

/// Why the browser could not do something. Its words can quote what a server sent.
fn refused(s: &Live, error: impl std::fmt::Display) -> Missing {
    Missing::from(s.scrub(&error.to_string()))
}

/// Load the page again, and say why what came is nothing to judge by. A step that expects
/// something to be `absent` would hold on any other page, such as the one that asks to sign in.
fn load_again(s: &mut Live, absent: bool) -> Result<(), String> {
    let address = |s: &Live| {
        s.page().map(|p| {
            let mut url = p.url.clone();
            url.set_fragment(None);
            url
        })
    };
    let was = address(s);
    let done = s.reload().map_err(|e| s.scrub(&e.to_string()))?;
    if let Some(status) = done.status.filter(|status| *status >= 400) {
        return Err(format!("it answered {status}"));
    }
    if absent && address(s) != was {
        return Err(format!("it was sent on to {}", done.url));
    }
    Ok(())
}

/// Look until the page gives what is asked, the time is up, or nothing more can happen to it.
/// With `reloading`, the page is loaded again from time to time, there is always more that can
/// happen, and only what a page loaded again shows is judged.
fn until<T>(
    s: &mut Live,
    wait: Duration,
    reloading: bool,
    absent: bool,
    mut look: impl FnMut(&Live, &View) -> Result<T, Missing>,
) -> Result<T, Missing> {
    let began = Instant::now();
    let mut reload_at = reloading.then_some(FIRST_RELOAD);
    let mut reloads = 0;
    let mut reload_failed = None;
    let mut fresh = false;
    loop {
        let view = view(s).map_err(Missing::from)?;
        let missing = match look(s, &view) {
            Ok(found) if !reloading || fresh => return Ok(found),
            Ok(_) => Missing::from("no reload gave a page to judge".to_owned()),
            Err(missing) => missing,
        };
        let left = wait.saturating_sub(began.elapsed());
        let due = reload_at.is_some_and(|at| began.elapsed() >= at);
        let gave_up = if left.is_zero() && (!reloading || reloads > 0) {
            let mut how = format!("waited {} ms", wait.as_millis());
            if reloading {
                how.push_str(&format!(", reloading {reloads} times"));
            }
            if let Some(e) = &reload_failed {
                how.push_str(&format!("; the last reload failed: {e}"));
            }
            how
        } else if due || left.is_zero() {
            // A reload that gets nowhere, on a connection that is down, is tried again.
            reload_failed = load_again(s, absent).err();
            fresh = reload_failed.is_none();
            reloads += 1;
            reload_at = Some(began.elapsed() + RELOAD_EVERY);
            continue;
        } else {
            let until_reload = reload_at.map_or(left, |at| at.saturating_sub(began.elapsed()));
            let look = left
                .min(until_reload)
                .as_millis()
                .clamp(1, u128::from(LOOK_MS)) as u32;
            let waited = s.wait(look).map_err(|e| refused(s, e))?;
            // A wait that changed nothing and came back early had nothing to wait for.
            if waited.changed || waited.waited_ms + 5 >= look {
                continue;
            }
            if reloading {
                let rest = look.saturating_sub(waited.waited_ms);
                std::thread::sleep(Duration::from_millis(u64::from(rest)));
                continue;
            }
            "the page had nothing left to do".to_owned()
        };
        let why = format!("{} ({gave_up})", missing.why);
        return Err(Missing { why, ..missing });
    }
}

fn take(
    s: &mut Live,
    base: &Url,
    step: &Step,
    wait: Duration,
    reloading: bool,
) -> Result<(), Missing> {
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
        until(s, wait, false, false, |_, view| {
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
        Step::Expect(t, state) => {
            // A count can come out right for want of a page.
            let absent = state.count.is_some();
            until(s, wait, reloading, absent, |_, view| expect(view, t, state))
        }
        Step::ExpectGone(t) => until(s, wait, reloading, true, |_, view| {
            match view.find(t).len() {
                0 => Ok(()),
                _ => Err(Missing::from(format!("{} is still there", t.describe()))),
            }
        }),
        Step::ExpectText(text) => until(s, wait, reloading, false, |_, view| {
            view.says(text)
                .then_some(())
                .ok_or_else(|| Missing::from(format!("the page does not say \"{text}\"")))
        }),
        Step::ExpectNoText(text) => until(s, wait, reloading, true, |_, view| {
            (!view.says(text))
                .then_some(())
                .ok_or_else(|| Missing::from(format!("the page still says \"{text}\"")))
        }),
        Step::ExpectUrl(part) => until(s, wait, false, false, |s, _| {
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
