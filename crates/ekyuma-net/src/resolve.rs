use std::collections::BTreeMap;
use std::net::IpAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolveFailure;

/// Name resolution as an input. A real resolver lives in the connector slice; a run records its
/// answers and replays them through [`StaticResolver`].
pub trait Resolve {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, ResolveFailure>;
}

/// Fixed answers. Used by tests and by replay.
#[derive(Debug, Default, Clone)]
pub struct StaticResolver {
    answers: BTreeMap<String, Vec<IpAddr>>,
}

impl StaticResolver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, host: &str, ips: &[&str]) -> Self {
        let parsed = ips
            .iter()
            .map(|s| s.parse().expect("test address"))
            .collect();
        self.answers.insert(host.to_ascii_lowercase(), parsed);
        self
    }

    /// Change what a name answers, as a hostile DNS server would between two lookups.
    pub fn set(&mut self, host: &str, ips: &[&str]) {
        let parsed = ips
            .iter()
            .map(|s| s.parse().expect("test address"))
            .collect();
        self.answers.insert(host.to_ascii_lowercase(), parsed);
    }
}

impl Resolve for StaticResolver {
    fn resolve(&self, host: &str, _port: u16) -> Result<Vec<IpAddr>, ResolveFailure> {
        self.answers.get(host).cloned().ok_or(ResolveFailure)
    }
}
