use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use ekyuma_core::Secret;
use ekyuma_net::{Origin, Refusal};

/// A named identity for a test target: the origins it may be used on, and the secrets it holds.
/// The host loads one from wherever it keeps them; the agent only ever names it.
pub struct Profile {
    name: String,
    origins: Vec<Origin>,
    secrets: HashMap<String, Arc<Secret>>,
}

#[derive(Debug)]
pub enum ProfileError {
    /// An origin in the list did not parse (it must be `scheme://host[:port]` and nothing more).
    Origin(Refusal),
    /// A profile with no origin could type its secrets anywhere.
    NoOrigins,
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProfileError::Origin(r) => write!(f, "bad origin in a profile: {r}"),
            ProfileError::NoOrigins => f.write_str("a profile needs at least one origin"),
        }
    }
}

impl std::error::Error for ProfileError {}

impl Profile {
    pub fn new(name: &str, origins: &[&str]) -> Result<Self, ProfileError> {
        if origins.is_empty() {
            return Err(ProfileError::NoOrigins);
        }
        let origins = origins
            .iter()
            .map(|o| Origin::parse(o).map_err(ProfileError::Origin))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            name: name.to_owned(),
            origins,
            secrets: HashMap::new(),
        })
    }

    pub fn with_secret(mut self, label: &str, secret: Secret) -> Self {
        self.secrets.insert(label.to_owned(), Arc::new(secret));
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The origins it lists. The first is where a sign-in starts when no address is given.
    pub(crate) fn origins(&self) -> &[Origin] {
        &self.origins
    }

    pub(crate) fn allows(&self, origin: &Origin) -> bool {
        self.origins.contains(origin)
    }

    pub(crate) fn secret(&self, label: &str) -> Option<&Secret> {
        self.secrets.get(label).map(Arc::as_ref)
    }

    /// A secret for the door to take out of answers once it has been sent. A user name is not one:
    /// pages are meant to say who is signed in.
    pub(crate) fn to_hide(&self, label: &str) -> Option<Arc<Secret>> {
        (label != "user")
            .then(|| self.secrets.get(label).cloned())
            .flatten()
    }

    pub(crate) fn secrets(&self) -> impl Iterator<Item = &Secret> {
        self.secrets.values().map(Arc::as_ref)
    }
}

impl fmt::Debug for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut labels: Vec<&String> = self.secrets.keys().collect();
        labels.sort();
        f.debug_struct("Profile")
            .field("name", &self.name)
            .field("origins", &self.origins.len())
            .field("secrets", &labels)
            .finish()
    }
}
