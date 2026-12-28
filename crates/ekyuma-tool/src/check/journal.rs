//! What a worker's run did, kept so that it can be saved as a check. A reference means nothing on
//! the next run, so each thing acted on is written down, while its page is still up, as the ways a
//! person could name it: by role and name, by the row or part it is in, and only then by number.

use ekyuma_act::Action;

use super::page::{Node, View, without_count, words};
use super::private;
use super::spec::Target;
use crate::server::Live;

/// The most steps one run keeps.
const MAX_STEPS: usize = 500;

/// The containers whose words can tell one of several like things apart.
const CONTAINERS: &[&str] = &[
    "listitem",
    "row",
    "article",
    "group",
    "region",
    "form",
    "dialog",
    "alertdialog",
    "tabpanel",
    "list",
    "table",
    "navigation",
    "main",
    "banner",
    "complementary",
    "contentinfo",
];

/// The most words of one container that are tried.
const MAX_HELD: usize = 4;

/// The most of a long name that is written. A snapshot cuts a name before a login in it is
/// blanked, so what is written stops far short of that cut.
const MAX_NAME: usize = 80;

#[derive(Debug, Clone)]
pub(crate) enum Act {
    Click,
    Fill {
        text: String,
        password: bool,
        /// Words of it that the page already said before they were typed, so the app's own.
        own: Vec<String>,
    },
    FillSecret {
        profile: String,
        secret: String,
    },
    Select {
        option: String,
    },
    Set {
        checked: bool,
    },
    Press {
        key: String,
    },
    Submit,
    Attach,
}

#[derive(Debug, Clone)]
pub(crate) enum Entry {
    Open {
        url: String,
    },
    SignIn {
        login: String,
        url: Option<String>,
    },
    Network(String),
    Back,
    Act {
        act: Act,
        role: &'static str,
        /// The ways to name the thing, the sturdiest first. Each named it alone when it was done.
        at: Vec<Target>,
        /// Pop-ups that asked were answered yes.
        accept_dialogs: bool,
        /// It was done though Ekyuma read the control as one a person could not use.
        force: bool,
    },
    /// Something was done that could not be written down.
    Lost,
}

/// The steps of a run, in order. A step's number is its place here, counting from 1.
#[derive(Default)]
pub(crate) struct Journal {
    /// Each with the length of the event log when it began.
    pub entries: Vec<(usize, Entry)>,
    /// Steps past the most one run keeps were dropped.
    pub full: bool,
}

impl Journal {
    pub fn push(&mut self, began: usize, entry: Entry) {
        if self.entries.len() < MAX_STEPS {
            self.entries.push((began, entry));
        } else {
            self.full = true;
        }
    }

    /// What an action is about to do, read before it is done.
    pub fn before(s: &mut Live, action: &Action, accept_dialogs: bool, force: bool) -> Entry {
        let (reference, mut act) = match action {
            Action::Back => return Entry::Back,
            Action::Click { reference } => (reference, Act::Click),
            Action::Fill { reference, text } => {
                let password = s.is_password_box(reference);
                let text = text.clone();
                let own = Vec::new();
                (
                    reference,
                    Act::Fill {
                        text,
                        password,
                        own,
                    },
                )
            }
            Action::FillSecret {
                reference,
                profile,
                secret,
            } => {
                let (profile, secret) = (profile.clone(), secret.clone());
                (reference, Act::FillSecret { profile, secret })
            }
            Action::Select { reference, option } => {
                let option = option.clone();
                (reference, Act::Select { option })
            }
            Action::Check { reference, checked } => {
                let checked = *checked;
                (reference, Act::Set { checked })
            }
            Action::Press { reference, key } => {
                let key = key.clone();
                (reference, Act::Press { key })
            }
            Action::Submit { reference } => (reference, Act::Submit),
            Action::Attach { reference, .. } => (reference, Act::Attach),
        };
        let found = View::standing(s).and_then(|view| {
            let named = |n: &Node| n.reference.as_deref() == Some(reference.as_str());
            view.nodes.iter().position(named).map(|at| (view, at))
        });
        let Some((view, at)) = found else {
            return Entry::Lost;
        };
        if let Act::Fill { text, own, .. } = &mut act {
            *own = private::pieces(text)
                .into_iter()
                .filter(|word| view.nodes.iter().any(|n| private::says(n.name(), word)))
                .collect();
        }
        Entry::Act {
            act,
            role: view.nodes[at].role,
            at: ways(&view, at),
            accept_dialogs,
            force,
        }
    }
}

/// How one name may be asked for: whole, or whole with any count aside.
#[derive(Clone)]
enum Name {
    Whole(String),
    Counted(String),
}

fn names(node: &Node) -> Vec<Name> {
    let name = node.name();
    if name.is_empty() {
        return Vec::new();
    }
    let steady = without_count(name);
    let mut out = Vec::new();
    // The count is what changes, so the name without it is tried first.
    if steady != name && !steady.is_empty() {
        out.push(Name::Counted(steady));
    }
    out.push(Name::Whole(name.to_owned()));
    out
}

fn named(role: &str, name: Option<&Name>) -> Target {
    let mut out = Target {
        role: Some(role.to_owned()),
        ..Target::default()
    };
    match name {
        Some(Name::Whole(n)) => out.name = Some(n.clone()),
        Some(Name::Counted(n)) => out.name_counted = Some(n.clone()),
        None => {}
    }
    out
}

fn within(mut inner: Target, outer: Target) -> Target {
    inner.within = Some(Box::new(outer));
    inner
}

/// A target as it is written: a very long name is asked for by how it begins.
pub(super) fn shortened(target: &Target) -> Target {
    let mut out = target.clone();
    let long = |n: &Option<String>| n.as_ref().is_some_and(|n| n.chars().count() > MAX_NAME);
    for whole in [&mut out.name, &mut out.name_counted] {
        if long(whole) {
            let name = whole.take().unwrap_or_default();
            let cut: String = name.chars().take(MAX_NAME).collect();
            // Not half a word, which could be half of something nobody would know again.
            let cut = cut
                .rsplit_once(' ')
                .map_or(cut.as_str(), |(start, _)| start);
            out.name_has = Some(cut.to_owned());
        }
    }
    out.within = out.within.map(|w| Box::new(shortened(&w)));
    out
}

/// Every way of naming the node at `at` that names it and nothing else, the sturdiest first. A
/// thing is only ever asked for by its whole name: with a part of it, or with none, a run on a
/// changed page could find something else and pass.
fn ways(view: &View, at: usize) -> Vec<Target> {
    let node = &view.nodes[at];
    let mut own: Vec<Target> = names(node)
        .iter()
        .map(|n| named(node.role, Some(n)))
        .collect();
    if own.is_empty() {
        own.push(named(node.role, None));
    }
    let mut ancestors = Vec::new();
    let mut up = node.parent();
    while let Some(p) = up {
        ancestors.push(p);
        up = view.nodes[p].parent();
    }

    let mut tried = own.clone();
    for &p in &ancestors {
        let outer = &view.nodes[p];
        for name in names(outer) {
            for target in &own {
                tried.push(within(target.clone(), named(outer.role, Some(&name))));
            }
        }
    }
    for &p in &ancestors {
        let outer = &view.nodes[p];
        if !CONTAINERS.contains(&outer.role) {
            continue;
        }
        for held in held(view, p, at) {
            let container = Target {
                role: Some(outer.role.to_owned()),
                holding: Some(held),
                ..Target::default()
            };
            for target in &own {
                tried.push(within(target.clone(), container.clone()));
            }
        }
    }
    let alone = |t: &Target| view.find(&shortened(t)).as_slice() == [at];
    let mut out: Vec<Target> = tried.into_iter().filter(alone).collect();

    // Last, by number among its likes, and only while there are as many of them.
    for mut target in own {
        let likes = view.find(&shortened(&target));
        if let Some(place) = likes.iter().position(|&i| i == at) {
            target.nth = Some(place + 1);
            target.of = Some(likes.len());
            out.push(target);
        }
    }
    out
}

/// Words inside the container at `p` that are not the thing itself, the earliest first.
fn held(view: &View, p: usize, skip: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, node) in view.nodes.iter().enumerate().skip(p + 1) {
        let mut up = node.parent();
        while up.is_some_and(|u| u > p) {
            up = up.and_then(|u| view.nodes[u].parent());
        }
        if up != Some(p) || out.len() == MAX_HELD {
            break;
        }
        if i == skip || node.hidden {
            continue;
        }
        let text = words(node.name());
        let long = text.chars().count();
        if (3..=60).contains(&long) && !out.contains(&text) {
            out.push(text);
        }
    }
    out
}
