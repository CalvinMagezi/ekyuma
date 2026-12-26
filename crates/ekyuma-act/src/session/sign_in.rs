//! Signing in on a page: find the form, type the profile's `user` and `pass`, send it and say how
//! the site answered. The caller names a profile and hears one word and an address. It never sees a
//! value, and a password goes only into a password box.
//!
//! Visibility is what a snapshot uses, from attributes alone: a form a stylesheet hides still counts.

use std::time::Instant;

use ekyuma_dom::{Document, NodeId};
use ekyuma_net::{Origin, display_url};
use ekyuma_snapshot::is_shown;

use super::{ActError, Resolve, Session, origin_string};
use crate::form;

/// Refusals one lane may collect with one login. A site locks an account after a few.
const MAX_REFUSED: u8 = 3;
/// How long a page with scripts gets to draw its form, and to answer once the form is sent.
const FORM_WAIT_MS: u128 = 10_000;
/// A page that still asks for the password this long after it was sent has said no.
const SETTLED_MS: u128 = 6_000;
const STEP_MS: u32 = 250;

/// How the site answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInOutcome {
    SignedIn,
    Refused,
    /// The site wants a one-time code.
    NeedsCode,
    /// The site wants proof that a person is there, which this engine does not try to give.
    RobotCheck,
}

impl SignInOutcome {
    pub fn word(self) -> &'static str {
        match self {
            SignInOutcome::SignedIn => "signed_in",
            SignInOutcome::Refused => "refused",
            SignInOutcome::NeedsCode => "needs_code",
            SignInOutcome::RobotCheck => "robot_check",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignIn {
    pub outcome: SignInOutcome,
    /// The profile's name.
    pub login: String,
    /// The page URL in display form.
    pub url: String,
}

fn lower(doc: &Document, id: NodeId, name: &str) -> String {
    doc.attr(id, name).unwrap_or("").to_ascii_lowercase()
}

fn shown(doc: &Document, tag: &str) -> Vec<NodeId> {
    doc.elements_by_tag(tag)
        .into_iter()
        .filter(|n| is_shown(doc, *n))
        .collect()
}

fn passwords(doc: &Document) -> Vec<NodeId> {
    shown(doc, "input")
        .into_iter()
        .filter(|n| lower(doc, *n, "type") == "password")
        .collect()
}

/// The box for the account name: one that says so, or the only text box beside a password.
fn user_box(doc: &Document) -> Option<NodeId> {
    let inputs: Vec<NodeId> = shown(doc, "input")
        .into_iter()
        .filter(|n| {
            matches!(
                lower(doc, *n, "type").as_str(),
                "" | "text" | "email" | "tel"
            )
        })
        .collect();
    let says = |n: NodeId| {
        let complete = lower(doc, n, "autocomplete");
        let named = [lower(doc, n, "name"), lower(doc, n, "id")];
        complete.contains("username")
            || complete.contains("email")
            || lower(doc, n, "type") == "email"
            || named
                .iter()
                .any(|a| a.contains("email") || a.contains("user") || a.contains("login"))
    };
    inputs
        .iter()
        .copied()
        .find(|n| says(*n))
        .or_else(|| (!passwords(doc).is_empty() && inputs.len() == 1).then(|| inputs[0]))
}

fn code_box(doc: &Document) -> bool {
    shown(doc, "input").into_iter().any(|n| {
        let (name, id) = (lower(doc, n, "name"), lower(doc, n, "id"));
        lower(doc, n, "autocomplete") == "one-time-code"
            || name.contains("otp")
            || name == "code"
            || id.contains("otp")
    })
}

fn robot_check(doc: &Document) -> bool {
    shown(doc, "iframe").into_iter().any(|n| {
        let src = lower(doc, n, "src");
        (src.contains("/recaptcha/") && src.contains("bframe"))
            || src.contains("hcaptcha.com")
            || src.contains("challenges.cloudflare.com")
    })
}

/// What a button or link says.
fn words(doc: &Document, id: NodeId) -> String {
    let mut said = doc.text_content(id);
    for name in ["value", "aria-label"] {
        if said.trim().is_empty() {
            said = doc.attr(id, name).unwrap_or("").to_owned();
        }
    }
    said.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn says_sign_in(said: &str) -> bool {
    matches!(
        said,
        "sign in" | "signin" | "log in" | "login" | "log on" | "logon"
    )
}

/// A button that signs in some other way, or does something else.
fn another_way(said: &str) -> bool {
    [
        "google",
        "apple",
        "github",
        "microsoft",
        "facebook",
        "linkedin",
        "sso",
        "forgot",
        "reset",
        "sign up",
        "signup",
        "register",
        "create",
        "magic",
        "passkey",
    ]
    .iter()
    .any(|w| said.contains(w))
}

impl<R: Resolve> Session<R> {
    /// Sign in with a profile's `user` and `pass`. `profile` may be left out when there is only
    /// one; `url` is the sign-in page, when the lane is not already on it.
    pub fn sign_in(
        &mut self,
        profile: Option<&str>,
        url: Option<&str>,
    ) -> Result<SignIn, ActError> {
        let only = (self.profiles.len() == 1).then(|| self.profiles.keys().next().cloned());
        let name = profile
            .map(str::to_owned)
            .or_else(|| only.flatten())
            .ok_or(ActError::UnknownProfile)?;
        let p = self.profiles.get(&name).ok_or(ActError::UnknownProfile)?;
        if p.secret("user").is_none() || p.secret("pass").is_none() {
            return Err(ActError::UnknownSecret);
        }
        if self.refused.get(&name).copied().unwrap_or(0) >= MAX_REFUSED {
            return Err(ActError::TooManyTries);
        }
        match url {
            Some(url) => {
                self.open(url)?;
            }
            None if self.page.is_none() => {
                let first = p.first_origin().map(origin_string);
                let first = first.ok_or(ActError::SecretOrigin)?;
                self.open(&format!("{first}/"))?;
            }
            None => {}
        }

        let outcome = self.fill_and_send(&name)?;
        match outcome {
            SignInOutcome::Refused => *self.refused.entry(name.clone()).or_insert(0) += 1,
            SignInOutcome::SignedIn => {
                self.refused.remove(&name);
            }
            _ => {}
        }
        self.log_action("sign_in", &format!("{name} {}", outcome.word()));
        let url = self.page().map(|p| display_url(&p.url)).unwrap_or_default();
        Ok(SignIn {
            outcome,
            login: name,
            url,
        })
    }

    fn document(&self) -> Result<&Document, ActError> {
        Ok(&self.page.as_ref().ok_or(ActError::NoPage)?.document)
    }

    fn allowed_here(&self, profile: &str) -> Result<(), ActError> {
        let origin = Origin::of(&self.page_url()?).map_err(|_| ActError::SecretOrigin)?;
        let p = self.profiles.get(profile).ok_or(ActError::UnknownProfile)?;
        if p.allows(&origin) {
            Ok(())
        } else {
            Err(ActError::SecretOrigin)
        }
    }

    /// Let a page with scripts run on until `done` or nothing more can happen.
    fn wait_until(&mut self, done: impl Fn(&Document) -> bool) -> Result<bool, ActError> {
        let started = Instant::now();
        loop {
            if done(self.document()?) {
                return Ok(true);
            }
            let step = self.wait(STEP_MS)?;
            let quiet = !step.changed && step.waited_ms < 50;
            if quiet || started.elapsed().as_millis() > FORM_WAIT_MS {
                return Ok(done(self.document()?));
            }
        }
    }

    /// Get to a password box or an account box, following the page's own "Sign in" link once.
    fn find_form(&mut self) -> Result<(), ActError> {
        let has_form = |d: &Document| !passwords(d).is_empty() || user_box(d).is_some();
        if passwords(self.document()?).is_empty() {
            let doc = self.document()?;
            let link = shown(doc, "a")
                .into_iter()
                .find(|a| doc.attr(*a, "href").is_some() && says_sign_in(&words(doc, *a)));
            if let Some(link) = link {
                self.click(link)?;
            } else if !has_form(doc) {
                let button = shown(doc, "button")
                    .into_iter()
                    .find(|b| says_sign_in(&words(doc, *b)));
                if let Some(button) = button {
                    self.click(button)?;
                }
            }
        }
        if !self.wait_until(has_form)? {
            return Err(ActError::NoForm);
        }
        if passwords(self.document()?).len() > 1 {
            return Err(ActError::NotASignIn);
        }
        Ok(())
    }

    /// Send the form `field` is in: its own button when there is one, else as Enter would.
    fn send(&mut self, field: NodeId) -> Result<(), ActError> {
        let doc = self.document()?;
        let usable = |b: &NodeId| {
            is_shown(doc, *b) && doc.attr(*b, "disabled").is_none() && !another_way(&words(doc, *b))
        };
        match form::owner(doc, field) {
            Some(f) => {
                let button = form::controls(doc, f)
                    .into_iter()
                    .filter(|c| form::is_submit_control(doc, *c))
                    .find(usable);
                match button {
                    Some(b) => self.click(b)?,
                    None => self.request_submit(f, None)?,
                };
            }
            // No form: a page that sends it itself has a button that says what it does.
            None => {
                let button = shown(doc, "button")
                    .into_iter()
                    .filter(|b| usable(b))
                    .find(|b| {
                        let said = words(doc, *b);
                        says_sign_in(&said) || matches!(said.as_str(), "continue" | "next")
                    })
                    .ok_or(ActError::NoForm)?;
                self.click(button)?;
            }
        }
        Ok(())
    }

    /// Type a secret into a box, unless the page fixed what it holds.
    fn enter(&mut self, field: NodeId, profile: &str, label: &str) -> Result<(), ActError> {
        let doc = self.document()?;
        if doc.attr(field, "readonly").is_some() || doc.attr(field, "disabled").is_some() {
            return Ok(());
        }
        self.type_secret(field, profile, label, label)?;
        Ok(())
    }

    fn fill_and_send(&mut self, name: &str) -> Result<SignInOutcome, ActError> {
        self.allowed_here(name)?;
        self.find_form()?;
        self.allowed_here(name)?;
        let user = user_box(self.document()?);
        if let Some(user) = user {
            self.enter(user, name, "user")?;
        }
        if passwords(self.document()?).is_empty() {
            // The account first, the password on the next page.
            let user = user.ok_or(ActError::NoForm)?;
            self.send(user)?;
            if !self.wait_until(|d| !passwords(d).is_empty())? {
                if code_box(self.document()?) {
                    return Ok(SignInOutcome::NeedsCode);
                }
                return Err(ActError::NoPasswordBox);
            }
        }
        self.allowed_here(name)?;
        let password = *passwords(self.document()?)
            .first()
            .ok_or(ActError::NoPasswordBox)?;
        self.enter(password, name, "pass")?;
        self.send(password)?;
        self.answer()
    }

    fn answer(&mut self) -> Result<SignInOutcome, ActError> {
        let sent = Instant::now();
        loop {
            let doc = self.document()?;
            if code_box(doc) {
                return Ok(SignInOutcome::NeedsCode);
            }
            if robot_check(doc) {
                return Ok(SignInOutcome::RobotCheck);
            }
            let asks = !passwords(doc).is_empty();
            let status = self.page.as_ref().map_or(0, |p| p.status);
            if !asks && matches!(status, 401 | 403) {
                return Ok(SignInOutcome::Refused);
            }
            let step = self.wait(STEP_MS)?;
            let quiet = !step.changed && step.waited_ms < 50;
            let late = sent.elapsed().as_millis() > SETTLED_MS;
            if quiet || late {
                return Ok(if passwords(self.document()?).is_empty() {
                    SignInOutcome::SignedIn
                } else {
                    SignInOutcome::Refused
                });
            }
        }
    }
}
