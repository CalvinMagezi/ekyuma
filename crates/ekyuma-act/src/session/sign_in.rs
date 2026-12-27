//! Signing in on a page: find the form, type the profile's `user` and `pass`, send it and say how
//! the site answered. The caller names a profile and hears one word and an address. It never sees a
//! value, and a password goes only into a password box.
//!
//! Visibility is what a snapshot uses, from attributes alone: a form a stylesheet hides still counts.

use ekyuma_connect::FetchError;
use ekyuma_dom::{Document, LoadError, NodeId};
use ekyuma_net::{LinkDown, Origin, display_url};
use ekyuma_snapshot::{is_placed, is_shown};

use super::{ActError, Resolve, Session, origin_string};
use crate::form;

/// Times one lane may send a login without getting in. A site locks an account after a few.
const MAX_TRIES: u8 = 3;
/// How long a page with scripts gets to draw its form, and to answer once the form is sent.
const FORM_WAIT_MS: u64 = 10_000;
/// A page that still asks for the password this long after it was sent has said no.
const SETTLED_MS: u64 = 6_000;
const STEP_MS: u32 = 250;
/// Most looks at a page that never goes quiet, for a clock that does not move.
const MAX_LOOKS: u32 = 200;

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

/// Boxes a name can be typed into.
fn typable(doc: &Document) -> Vec<NodeId> {
    shown(doc, "input")
        .into_iter()
        .filter(|n| {
            matches!(
                lower(doc, *n, "type").as_str(),
                "" | "text" | "email" | "tel"
            ) && !lower(doc, *n, "name").contains("search")
                && !lower(doc, *n, "id").contains("search")
        })
        .collect()
}

fn says_account(doc: &Document, n: NodeId) -> bool {
    let complete = lower(doc, n, "autocomplete");
    let named = [lower(doc, n, "name"), lower(doc, n, "id")];
    complete.contains("username")
        || complete.contains("email")
        || lower(doc, n, "type") == "email"
        || named.iter().any(|a| {
            ["email", "user", "login", "identifier", "account"]
                .iter()
                .any(|w| a.contains(w))
        })
}

fn within(doc: &Document, id: NodeId, above: NodeId) -> bool {
    let mut at = doc.parent(id);
    while let Some(n) = at {
        if n == above {
            return true;
        }
        at = doc.parent(n);
    }
    false
}

/// The box for the account name. Beside a password it is looked for only where the password is: in
/// its form, or without one in the nearest part of the page around it that has a box. Alone (the
/// account first) it is one that says so, in a form that signs in before any other.
fn user_box(doc: &Document, password: Option<NodeId>) -> Option<NodeId> {
    let all = typable(doc);
    let Some(password) = password else {
        let signs_in = |n: NodeId| {
            form::owner(doc, n).is_some_and(|f| {
                form::controls(doc, f)
                    .into_iter()
                    .any(|c| goes_on(&words(doc, c)))
            })
        };
        return all
            .iter()
            .copied()
            .find(|n| lower(doc, *n, "autocomplete").contains("username"))
            .or_else(|| {
                all.iter()
                    .copied()
                    .find(|n| says_account(doc, *n) && signs_in(*n))
            })
            .or_else(|| all.iter().copied().find(|n| says_account(doc, *n)));
    };
    let near: Vec<NodeId> = match form::owner(doc, password) {
        Some(f) => all
            .into_iter()
            .filter(|n| form::owner(doc, *n) == Some(f))
            .collect(),
        None => {
            let mut at = doc.parent(password);
            loop {
                let Some(above) = at else { break Vec::new() };
                let inside: Vec<NodeId> = all
                    .iter()
                    .copied()
                    .filter(|n| within(doc, *n, above))
                    .collect();
                if !inside.is_empty() {
                    break inside;
                }
                at = doc.parent(above);
            }
        }
    };
    near.iter()
        .copied()
        .find(|n| says_account(doc, *n))
        .or_else(|| (near.len() == 1).then(|| near[0]))
}

/// A box for a one-time code is asked for.
fn code_box(doc: &Document) -> bool {
    !code_boxes(doc).is_empty()
}

fn names_of(doc: &Document, boxes: &[NodeId]) -> Vec<String> {
    boxes
        .iter()
        .map(|&n| {
            let of = |a| lower(doc, n, a);
            format!("{} {} {}", of("name"), of("id"), of("autocomplete"))
        })
        .collect()
}

/// The boxes for a one-time code. A box merely called `code` (a coupon) is one only if it takes
/// digits.
fn code_boxes(doc: &Document) -> Vec<NodeId> {
    let mut boxes = shown(doc, "input");
    boxes.retain(|&n| {
        let named = [lower(doc, n, "name"), lower(doc, n, "id")];
        let numeric = lower(doc, n, "inputmode") == "numeric";
        lower(doc, n, "autocomplete") == "one-time-code"
            || named.iter().any(|a| {
                a.split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|w| matches!(w, "otp" | "totp" | "mfa" | "2fa" | "otpcode"))
                    || a.contains("verification")
                    || (numeric && a.contains("code"))
            })
    });
    boxes
}

fn robot_check(doc: &Document) -> bool {
    let frames = doc.elements_by_tag("iframe").into_iter();
    frames.filter(|n| is_placed(doc, *n)).any(|n| {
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

/// What a button that moves a sign-in along says.
fn goes_on(said: &str) -> bool {
    says_sign_in(said) || matches!(said, "continue" | "next")
}

/// A button that only shows or hides what was typed.
fn toggle(said: &str) -> bool {
    ["show", "hide", "reveal", "toggle"]
        .iter()
        .any(|w| said.starts_with(w))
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

fn link_error(d: LinkDown) -> ActError {
    ActError::Load(LoadError::Fetch(FetchError::Link(d)))
}

impl<R: Resolve> Session<R> {
    /// Sign in with a profile's `user` and `pass`. `profile` may be left out when there is only
    /// one; `url` is the sign-in page, when the lane is not already on it.
    pub fn sign_in(
        &mut self,
        profile: Option<&str>,
        url: Option<&str>,
    ) -> Result<SignIn, ActError> {
        if self.branch {
            return Err(ActError::InABranch);
        }
        let only = (self.profiles.len() == 1).then(|| self.profiles.keys().next().cloned());
        let name = profile
            .map(str::to_owned)
            .or_else(|| only.flatten())
            .ok_or(ActError::UnknownProfile)?;
        let p = self.profiles.get(&name).ok_or(ActError::UnknownProfile)?;
        if p.secret("user").is_none() || p.secret("pass").is_none() {
            return Err(ActError::UnknownSecret);
        }
        if self.tried.get(&name).copied().unwrap_or(0) >= MAX_TRIES {
            return Err(ActError::TooManyTries);
        }
        match url {
            Some(url) => {
                // An address that answers with a file leaves the old page up, which is not where
                // the caller asked to sign in.
                if !self.open(url)?.navigated {
                    return Err(ActError::NoForm);
                }
            }
            None if self.page.is_none() => {
                let first = p.origins().first().map(origin_string);
                let first = first.ok_or(ActError::SecretOrigin)?;
                self.open(&format!("{first}/"))?;
            }
            None => {}
        }

        let outcome = self.fill_and_send(&name)?;
        self.log_action("sign_in", &format!("{name} {}", outcome.word()));
        let url = self
            .page()
            .map(|p| self.scrub(&display_url(&p.url)))
            .unwrap_or_default();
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
        let started = self.clock.page_ms();
        for _ in 0..MAX_LOOKS {
            if done(self.document()?) {
                return Ok(true);
            }
            let step = self.wait(STEP_MS)?;
            let quiet = !step.changed && step.waited_ms < 50;
            if quiet || self.clock.page_ms().saturating_sub(started) > FORM_WAIT_MS {
                break;
            }
        }
        Ok(done(self.document()?))
    }

    /// Get to a password box or an account box, following the page's own "Sign in" link once.
    fn find_form(&mut self) -> Result<(), ActError> {
        let has_form = |d: &Document| !passwords(d).is_empty() || user_box(d, None).is_some();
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

    /// Send the form `field` is in: with the button that says so, else its first submit button,
    /// else as Enter would.
    fn send(&mut self, field: NodeId) -> Result<(), ActError> {
        let doc = self.document()?;
        let usable = |b: &NodeId| {
            is_shown(doc, *b) && doc.attr(*b, "disabled").is_none() && !another_way(&words(doc, *b))
        };
        let pressable = |c: &NodeId| {
            doc.tag(*c) == Some("button")
                || (doc.tag(*c) == Some("input")
                    && matches!(
                        lower(doc, *c, "type").as_str(),
                        "submit" | "button" | "image"
                    ))
        };
        match form::owner(doc, field) {
            Some(f) => {
                let buttons: Vec<NodeId> = form::controls(doc, f)
                    .into_iter()
                    .filter(pressable)
                    .collect();
                let find = |want: &dyn Fn(NodeId) -> bool| {
                    let mut usable = buttons.iter().copied().filter(|b| usable(b));
                    usable.find(|b| want(*b))
                };
                let submits = |b: NodeId| form::is_submit_control(doc, b);
                // A button that submits and says so comes first. Then a plain one that says so
                // after the box just filled (one before it is often a tab), then any submit button.
                let filled = form::controls(doc, f).into_iter().position(|c| c == field);
                let after = |b: NodeId| {
                    let at = form::controls(doc, f).into_iter().position(|c| c == b);
                    at > filled
                };
                let button = find(&|b| submits(b) && says_sign_in(&words(doc, b)))
                    .or_else(|| find(&|b| submits(b) && goes_on(&words(doc, b))))
                    .or_else(|| find(&|b| after(b) && says_sign_in(&words(doc, b))))
                    .or_else(|| find(&|b| after(b) && goes_on(&words(doc, b))))
                    .or_else(|| find(&|b| submits(b) && !toggle(&words(doc, b))))
                    .or_else(|| find(&|b| says_sign_in(&words(doc, b))))
                    .or_else(|| find(&|b| goes_on(&words(doc, b))));
                // Enter sends a form with no button of its own. One whose buttons we cannot tell
                // apart is the page's to send, so it is not posted behind its back.
                let blocked = buttons.iter().any(|b| {
                    let said = words(doc, *b);
                    !another_way(&said) && !toggle(&said)
                });
                match button {
                    Some(b) => self.click(b)?,
                    None if !blocked => self.request_submit(f, None)?,
                    None => return Err(ActError::NoForm),
                };
            }
            // No form: a page that sends it itself has a button that says what it does.
            None => {
                let button = shown(doc, "button")
                    .into_iter()
                    .filter(|b| usable(b))
                    .find(|b| goes_on(&words(doc, *b)))
                    .ok_or(ActError::NoForm)?;
                self.click(button)?;
            }
        }
        Ok(())
    }

    /// Type a secret into a box, unless the page fixed what it holds. A page that moves while it
    /// is typed into ends the attempt: its boxes are no longer the ones that were found.
    fn enter(&mut self, field: NodeId, profile: &str, label: &str) -> Result<(), ActError> {
        let doc = self.document()?;
        if doc.attr(field, "readonly").is_some() || doc.attr(field, "disabled").is_some() {
            return Ok(());
        }
        let epoch = self.epoch;
        self.type_secret(field, profile, label, label)?;
        if self.epoch != epoch {
            return Err(ActError::PageMoved);
        }
        Ok(())
    }

    fn password_box(&self) -> Result<Option<NodeId>, ActError> {
        Ok(passwords(self.document()?).first().copied())
    }

    fn fill_and_send(&mut self, name: &str) -> Result<SignInOutcome, ActError> {
        self.allowed_here(name)?;
        self.find_form()?;
        self.allowed_here(name)?;
        let user = user_box(self.document()?, self.password_box()?);
        if let Some(user) = user {
            self.enter(user, name, "user")?;
        }
        if self.password_box()?.is_none() {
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
        let password = self.password_box()?.ok_or(ActError::NoPasswordBox)?;
        // Counted before it is typed, as typing alone can make a page send it. Only an attempt on
        // which no request carried the password is given back.
        let before = self.tried.get(name).copied().unwrap_or(0);
        self.tried.insert(name.to_owned(), before + 1);
        let mark = self.passwords_sent.len();
        self.lost = None;
        let outcome = self.type_and_send(name, password, mark);
        let sent = &self.passwords_sent[mark..];
        let nothing_sent = sent.is_empty();
        let said_no = sent.iter().any(|s| s.is_some_and(|s| s >= 400));
        let unanswered = sent.iter().any(Option::is_none);
        // A connection that failed says nothing about the login, unless the site answered the
        // password with an error anyway. "Signed in" is read off the page, so with no answer to
        // the password it is not taken either.
        let unknown = !said_no
            && match outcome {
                Ok(SignInOutcome::Refused) => true,
                Ok(SignInOutcome::SignedIn) => nothing_sent || unanswered,
                _ => false,
            };
        let lost = self.lost.filter(|_| unknown);
        let asks_more = matches!(
            outcome,
            Ok(SignInOutcome::NeedsCode | SignInOutcome::RobotCheck)
        );
        if lost.is_some() || (nothing_sent && !asks_more) {
            self.revoke_passwords();
        }
        // Only an answered password clears the count.
        if lost.is_none() && !unanswered && matches!(outcome, Ok(SignInOutcome::SignedIn)) {
            self.tried.remove(name);
        }
        if nothing_sent {
            self.tried.insert(name.to_owned(), before);
            if let Some(d) = lost {
                return Err(link_error(d));
            }
            // A code or a robot check can be asked for before anything is sent.
            if matches!(
                outcome,
                Ok(SignInOutcome::SignedIn | SignInOutcome::Refused)
            ) {
                return Err(ActError::NotSent);
            }
        }
        match lost {
            Some(d) => Err(link_error(d)),
            None => outcome,
        }
    }

    fn type_and_send(
        &mut self,
        name: &str,
        password: NodeId,
        mark: usize,
    ) -> Result<SignInOutcome, ActError> {
        self.enter(password, name, "pass")?;
        // Typing can redraw the box.
        let password = self.password_box()?.unwrap_or(password);
        let epoch = self.epoch;
        let coded = names_of(self.document()?, &code_boxes(self.document()?));
        self.send(password)?;
        self.answer(password, epoch, &coded, mark)
    }

    /// `password` is the box that was filled, on the document numbered `epoch`, and `coded` the
    /// names of the code boxes shown beside it. `mark` is how many requests had carried a password before this
    /// attempt.
    fn answer(
        &mut self,
        password: NodeId,
        epoch: u32,
        coded: &[String],
        mark: usize,
    ) -> Result<SignInOutcome, ActError> {
        let sent = self.clock.page_ms();
        let mut looks = 0;
        loop {
            let doc = self.document()?;
            // The box that was filled still asks, whatever its `type` says now.
            let asks = !passwords(doc).is_empty()
                || (self.epoch == epoch && shown(doc, "input").contains(&password));
            // A code box that stood beside the password box says nothing until the password box
            // has gone. A new one says at once that a code is wanted.
            let code = code_boxes(doc);
            let new = if coded.is_empty() {
                !code.is_empty()
            } else {
                // By what they are called: a page that redraws its form has new boxes, not
                // another code box.
                self.epoch == epoch && names_of(doc, &code).iter().any(|n| !coded.contains(n))
            };
            if new || (!asks && !code.is_empty()) {
                return Ok(SignInOutcome::NeedsCode);
            }
            if robot_check(doc) {
                return Ok(SignInOutcome::RobotCheck);
            }
            // Only a new document's status speaks of the login: the old one's is the form's.
            let page_status = match &self.page {
                Some(p) if self.epoch != epoch => p.status,
                _ => 0,
            };
            let failed = page_status >= 400
                || self.passwords_sent[mark..]
                    .iter()
                    .any(|s| s.is_some_and(|s| s >= 400));
            if !asks && failed {
                return Ok(SignInOutcome::Refused);
            }
            let step = self.wait(STEP_MS)?;
            looks += 1;
            let quiet = !step.changed && step.waited_ms < 50;
            let late = self.clock.page_ms().saturating_sub(sent) > SETTLED_MS || looks >= MAX_LOOKS;
            if quiet || late {
                let doc = self.document()?;
                let asks = !passwords(doc).is_empty()
                    || (self.epoch == epoch && shown(doc, "input").contains(&password));
                // A page that offers to sign in, or to try again, did not let us in.
                let offers = ["a", "button"].iter().any(|tag| {
                    shown(doc, tag).into_iter().any(|n| {
                        let said = words(doc, n);
                        says_sign_in(&said) || said.starts_with("try again")
                    })
                });
                return Ok(if asks || offers {
                    SignInOutcome::Refused
                } else {
                    SignInOutcome::SignedIn
                });
            }
        }
    }
}
