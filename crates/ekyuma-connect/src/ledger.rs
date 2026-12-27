//! What each request of a run cost the connection. Each redirect hop is its own request.

/// The most requests remembered. Past it the link still counts their bytes.
const MAX_ENTRIES: usize = 5_000;

/// One request that left the machine. The address is in its log-safe form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spent {
    pub url: String,
    /// Bytes sent and received over the connection.
    pub bytes: u64,
}

#[derive(Debug, Default)]
pub(crate) struct Ledger(Vec<Spent>);

impl Ledger {
    pub(crate) fn note(&mut self, spent: Spent) {
        if self.0.len() < MAX_ENTRIES {
            self.0.push(spent);
        }
    }

    pub(crate) fn entries(&self) -> Vec<Spent> {
        self.0.clone()
    }
}
