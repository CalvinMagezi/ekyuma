//! What each request of a run cost the connection, and which never got an answer for a reason the
//! connection or the server's machine had. Each redirect hop is its own request.

/// The most requests remembered. Past it the link still counts their bytes.
const MAX_ENTRIES: usize = 5_000;

/// One request that was sent, or tried. The address is in its log-safe form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spent {
    pub url: String,
    /// Bytes sent and received over the connection.
    pub bytes: u64,
    /// Whether anything left the machine.
    pub sent: bool,
    /// Why no status reached the caller: `connect`, `tls`, `io`, `protocol`, `dropped` or
    /// `answer_lost`. An offline link and a refusal are in the event log instead.
    pub failed: Option<&'static str>,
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
