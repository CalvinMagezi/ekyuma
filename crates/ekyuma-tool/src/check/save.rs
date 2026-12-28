//! Turning a run into a check file: the steps it took, what it expects to see, and nothing that
//! belongs to anyone. Nothing is done to the app while a check is saved.

use std::collections::BTreeSet;

use ekyuma_core::Event;
use ekyuma_net::{looks_like_token, sensitive_name};
use serde_json::{Map, Value, json};
use url::Url;

use super::journal::{Act, Entry, Journal, shortened};
use super::private::{Screen, decoded, private_host_label};
use super::run;
use super::spec::{Check, Target};
use crate::server::Live;

/// The most other origins a check names.
const MAX_ORIGINS: usize = 30;

/// What the run was set up with that a later run needs too.
#[derive(Default)]
pub(crate) struct Setup {
    pub scripts: bool,
    pub allow_private: Vec<String>,
    pub max_requests: Option<u32>,
    pub network: Option<String>,
    pub time_zone: Option<String>,
}

/// What a caller asks to have saved.
pub(crate) struct Ask {
    pub name: String,
    /// Expectation steps, as a check file writes them, judged after the last step.
    pub expect: Vec<Value>,
    /// Words that may go into the file as they are.
    pub keep: Vec<String>,
    /// The first step to save, counting from 1.
    pub since: usize,
    /// Steps to leave out.
    pub skip: Vec<usize>,
}

const EXPECTS: &[&str] = &[
    "expect",
    "expect_gone",
    "expect_text",
    "expect_no_text",
    "expect_url",
    "expect_no_problems",
    "expect_accessible",
];

/// A saved check keeps `{run}` as written, for the run that reads it to name.
const UNNAMED_RUN: &str = "{run}";

fn parse(steps: &[Value], base: &str) -> Result<Check, String> {
    Check::parse(
        &json!({ "base": base, "steps": steps }).to_string(),
        "check",
        UNNAMED_RUN,
    )
}

/// The expectations as they were asked for, refused unless each is one.
fn expectations(ask: &Ask) -> Result<Check, String> {
    if ask.expect.is_empty() {
        return Err(
            "say what the check should see: give expect at least one expectation step, such as \
             {\"expect_text\": \"saved\"}"
                .to_owned(),
        );
    }
    for step in &ask.expect {
        if !EXPECTS.iter().any(|key| step.get(key).is_some()) {
            return Err(format!("expect takes only {}", EXPECTS.join(", ")));
        }
    }
    parse(&ask.expect, "http://example.com").map_err(|e| format!("expect {e}"))
}

/// Every string of a step, swapped and screened. A role is one of a fixed list.
fn screened(s: &Live, screen: &Screen, value: &Value) -> Result<Value, &'static str> {
    Ok(match value {
        Value::String(text) => Value::String(screen.clean(s, text)?),
        Value::Array(all) => Value::Array(
            all.iter()
                .map(|v| screened(s, screen, v))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let v = if k == "role" {
                        v.clone()
                    } else {
                        screened(s, screen, v)?
                    };
                    Ok::<_, &'static str>((k.clone(), v))
                })
                .collect::<Result<Map<_, _>, _>>()?,
        ),
        other => other.clone(),
    })
}

/// The first way of naming a thing whose words may all be written down. The whole of each name is
/// judged, before a long one is cut.
fn pick(s: &Live, screen: &Screen, at: &[Target]) -> Option<Value> {
    at.iter().find_map(|t| {
        let clean = screened(s, screen, &serde_json::to_value(t).ok()?).ok()?;
        let target: Target = serde_json::from_value(clean).ok()?;
        serde_json::to_value(shortened(&target)).ok()
    })
}

fn origin(url: &Url) -> String {
    url.origin().ascii_serialization()
}

/// An address as a step of the file writes it: from the path on when it is the app's own.
fn address(
    s: &Live,
    screen: &Screen,
    keep: &[String],
    base: &str,
    url: &str,
) -> Result<String, &'static str> {
    let url = Url::parse(url).map_err(|_| "something that is not an address")?;
    let own = origin(&url) == base;
    let mut tail = url.path().to_owned();
    if let Some(q) = url.query() {
        tail.push('?');
        tail.push_str(q);
    }
    if let Some(f) = url.fragment() {
        tail.push('#');
        tail.push_str(f);
    }
    let whole = if own {
        tail.clone()
    } else {
        format!("{}{tail}", origin(&url))
    };
    if keep.iter().any(|k| *k == whole || k == url.as_str()) {
        return Ok(whole);
    }

    let mut out = if own { String::new() } else { origin(&url) };
    for part in url.path().split('/').skip(1) {
        if looks_like_token(part) {
            return Err("what looks like a key or an id");
        }
        // Judged as it is written and as it reads; what was typed is swapped in either.
        let read = decoded(part);
        let clean = screen.clean(s, &read)?;
        out.push('/');
        out.push_str(&if clean == read {
            part.to_owned()
        } else {
            encoded(&clean)
        });
    }
    if url.query().is_some() {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        for (key, value) in url.query_pairs() {
            if sensitive_name(&key) || looks_like_token(&value) {
                return Err("a credential");
            }
            query.append_pair(&screen.clean(s, &key)?, &screen.clean(s, &value)?);
        }
        out.push('?');
        out.push_str(&query.finish());
    }
    // A fragment is kept only where it is the screen of an app that routes by it.
    if let Some(f) = url.fragment().filter(|f| f.starts_with('/')) {
        out.push('#');
        out.push_str(&screen.clean(s, f)?);
    }
    Ok(out)
}

fn encoded(part: &str) -> String {
    url::form_urlencoded::byte_serialize(part.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

/// The app's origin: where the run first went.
fn base(entries: &[(usize, &Entry)]) -> Result<String, String> {
    entries
        .iter()
        .find_map(|(_, e)| match e {
            Entry::Open { url } => Some(url),
            Entry::SignIn { url, .. } => url.as_ref(),
            _ => None,
        })
        .and_then(|url| Url::parse(url).ok())
        .map(|url| origin(&url))
        .ok_or_else(|| "nothing to save: no page was opened by address in this run".to_owned())
}

/// Whether an origin may be written: an app's own address can name an account before its domain.
fn nameable(s: &Live, screen: &Screen, keep: &[String], origin: &str) -> bool {
    if keep.iter().any(|k| k == origin) {
        return true;
    }
    match Url::parse(origin).ok().as_ref().and_then(Url::host) {
        Some(url::Host::Domain(host)) => {
            s.scrub(host) == host
                && host
                    .split('.')
                    .all(|label| !private_host_label(label) && screen.clean(s, label).is_ok())
        }
        Some(_) => true,
        None => false,
    }
}

/// The origins that answered during the steps saved. A step's events run to where the next began.
fn answered(s: &Live, journal: &Journal, saved: &[(usize, &Entry)]) -> BTreeSet<String> {
    let events = s.events().events();
    let mut out = BTreeSet::new();
    for (number, _) in saved {
        let from = journal.entries[number - 1].0.min(events.len());
        let to = journal
            .entries
            .get(*number)
            .map_or(events.len(), |next| next.0.min(events.len()));
        out.extend(events[from..to.max(from)].iter().filter_map(|e| match e {
            Event::Response { url, .. } => Url::parse(url).ok().map(|u| origin(&u)),
            _ => None,
        }));
    }
    out
}

/// The other origins the check must be let reach: what answered it, among what the run was
/// allowed.
fn others(setup: &Setup, answered: &BTreeSet<String>, base: &str) -> (Vec<String>, Vec<String>) {
    let same = |o: &String| Url::parse(o).ok().map(|u| origin(&u));
    let private: BTreeSet<String> = setup.allow_private.iter().filter_map(same).collect();
    let (private, public): (Vec<String>, Vec<String>) = answered
        .iter()
        .filter(|o| *o != base)
        .cloned()
        .partition(|o| private.contains(o));
    (public, private)
}

/// What the file holds and what the caller is told beside it.
pub(crate) fn save(
    s: &mut Live,
    journal: &Journal,
    setup: &Setup,
    ask: &Ask,
) -> Result<Value, String> {
    if journal.full {
        return Err("this run has more steps than can be kept: start a new one".to_owned());
    }
    let wanted = expectations(ask)?;
    let numbered: Vec<(usize, &Entry)> = journal
        .entries
        .iter()
        .enumerate()
        .map(|(i, (_, e))| (i + 1, e))
        .filter(|(n, _)| *n >= ask.since && !ask.skip.contains(n))
        .collect();
    let base = base(&numbered)?;

    let mut screen = Screen::new(&ask.keep);
    // Everything typed in the run is known before anything is written, in the steps left out too:
    // a later page may still show it.
    let typed: Vec<Option<String>> = journal
        .entries
        .iter()
        .map(|(_, entry)| match entry {
            Entry::Act {
                act:
                    Act::Fill {
                        text,
                        password,
                        own,
                    },
                ..
            } => {
                let secret = *password || s.scrub(text) != *text;
                Some(screen.typed(text, secret, own))
            }
            _ => None,
        })
        .collect();

    let mut steps: Vec<(usize, Value)> = Vec::new();
    let mut made_up = Vec::new();
    let mut blocked = Vec::new();
    for (n, entry) in &numbered {
        let step = match entry {
            Entry::Open { url } => address(s, &screen, &ask.keep, &base, url)
                .map(|url| json!({ "open": url }))
                .map_err(|why| format!("opening an address with {why}")),
            Entry::SignIn { login, url } => url
                .as_deref()
                .map(|u| address(s, &screen, &ask.keep, &base, u))
                .transpose()
                .map(|url| match url {
                    Some(url) => json!({ "sign_in": login, "url": url }),
                    None => json!({ "sign_in": login }),
                })
                .map_err(|why| format!("signing in at an address with {why}")),
            Entry::Network(name) => Ok(json!({ "network": name })),
            Entry::Back => Ok(json!({ "back": true })),
            Entry::Lost => Err("something done that could not be written down".to_owned()),
            Entry::Act {
                act,
                role,
                at,
                accept_dialogs,
                force,
            } => {
                let step = match pick(s, &screen, at) {
                    None => Err(format!(
                        "acting on a {role} that cannot be named without private words, or not \
                         surely enough"
                    )),
                    Some(target) => match act {
                        Act::Click => Ok(json!({ "click": target })),
                        Act::Fill { text, .. } => {
                            let said = typed[n - 1].clone().unwrap_or_default();
                            if said != *text {
                                made_up.push(json!({ "step": n, "in": target }));
                            }
                            Ok(json!({ "fill": target, "text": said }))
                        }
                        Act::FillSecret { profile, secret } => Ok(json!({
                            "fill_secret": target, "login": profile, "secret": secret
                        })),
                        Act::Select { option } => screen
                            .clean(s, option)
                            .map(|option| json!({ "select": target, "option": option }))
                            .map_err(|why| format!("choosing an option with {why}")),
                        Act::Set { checked } => Ok(json!({ "set": target, "checked": checked })),
                        Act::Press { key } => Ok(json!({ "press": target, "key": key })),
                        Act::Submit => Ok(json!({ "submit": target })),
                        Act::Attach => Err("uploading a file, which a check cannot do".to_owned()),
                    },
                };
                step.map(|mut step| {
                    if *accept_dialogs {
                        step["accept_dialogs"] = json!(true);
                    }
                    // A submit is not held back by how the control reads, and takes no `force`.
                    if *force && !matches!(act, Act::Submit) {
                        step["force"] = json!(true);
                    }
                    step
                })
            }
        };
        match step {
            Ok(step) => steps.push((*n, step)),
            Err(why) => blocked.push(format!("step {n}: {why}")),
        }
    }

    let mut expected = Vec::new();
    for (i, step) in ask.expect.iter().enumerate() {
        match screened(s, &screen, step) {
            Ok(step) => expected.push(step),
            Err(why) => blocked.push(format!("expect {}: carries {why}", i + 1)),
        }
    }
    if !blocked.is_empty() {
        return Err(format!(
            "not saved. {}. Leave a step out with skip, or, when the words are not private, list \
             them in keep",
            blocked.join("; ")
        ));
    }

    let mut check = Map::new();
    let name = screen
        .clean(s, &ask.name)
        .map_err(|why| format!("not saved: the name carries {why}"))?;
    check.insert("name".into(), json!(name));
    if !nameable(s, &screen, &ask.keep, &base) {
        return Err(format!(
            "not saved: the app's address carries something private. To write it, list {base} in \
             keep"
        ));
    }
    check.insert("base".into(), json!(base));
    let answered = answered(s, journal, &numbered);
    let (mut allow, mut allow_private) = others(setup, &answered, &base);
    for (key, list) in [("allow", &mut allow), ("allow_private", &mut allow_private)] {
        list.retain(|o| nameable(s, &screen, &ask.keep, o));
        list.truncate(MAX_ORIGINS);
        if !list.is_empty() {
            check.insert(key.into(), json!(list));
        }
    }
    if !setup.scripts {
        check.insert("scripts".into(), json!(false));
    }
    if let Some(max) = setup.max_requests {
        check.insert("max_requests".into(), json!(max));
    }
    if let Some(network) = &setup.network {
        check.insert("network".into(), json!(network));
    }
    // A run in a zone reads its own dates, so a later run needs the same one.
    if let Some(time_zone) = &setup.time_zone {
        check.insert("time_zone".into(), json!(time_zone));
    }
    let all: Vec<Value> = steps
        .iter()
        .map(|(_, step)| step.clone())
        .chain(expected)
        .collect();
    check.insert("steps".into(), json!(all));
    let check = Value::Object(check);
    // What is handed out is a file that reads.
    let read = Check::parse(&check.to_string(), "check", UNNAMED_RUN)
        .map_err(|e| format!("not saved: the check would not read: {e}"))?;

    let does: Vec<Value> = steps
        .iter()
        .zip(&read.steps)
        .map(|((n, _), planned)| json!({ "step": n, "does": planned.step.describe() }))
        .collect();
    let needs: Vec<String> = read
        .logins()
        .into_iter()
        .map(|name| run::login_variables(name).join(", "))
        .collect();
    let now: Vec<Value> = wanted
        .steps
        .iter()
        .zip(&read.steps[steps.len()..])
        .map(|(asked, written)| {
            let mut out = json!({ "expects": written.step.describe(), "holds": true });
            if let Err(missing) = run::holds(s, &asked.step) {
                out["holds"] = json!(false);
                out["why"] = json!(s.scrub(&missing.why));
            }
            out
        })
        .collect();
    Ok(json!({
        "check": check,
        "steps": does,
        "made_up": made_up,
        "needs": needs,
        "now": now,
    }))
}
