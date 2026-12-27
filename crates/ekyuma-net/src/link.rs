//! The connection a run is tested over: how good it is, what was lost on it and what it cost.
//!
//! Nothing here waits or draws a number. Which requests are dropped follows from the order they were
//! made in, and the time a slow link would take is worked out from the bytes, so the same run gives
//! the same answers on any machine.

/// The connections a run can be tested over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Network {
    #[default]
    Online,
    /// 400 ms round trip, 400 kbit/s down, 200 up.
    ThreeG,
    /// 800 ms round trip, 100 kbit/s down, 50 up.
    TwoG,
    /// The speed of 3g, and every fourth request is lost before it is sent.
    Flaky,
    /// The speed of 3g, and every fourth answer is lost after the server has the request.
    Lossy,
    Offline,
}

/// Every fourth request on a flaky or lossy link is lost.
const FLAKY_EVERY: u64 = 4;

struct Speed {
    rtt_ms: u64,
    /// Bytes a second.
    down: u64,
    up: u64,
}

impl Network {
    pub const NAMES: [&'static str; 6] = ["online", "3g", "2g", "flaky", "lossy", "offline"];

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "online" => Some(Self::Online),
            "3g" => Some(Self::ThreeG),
            "2g" => Some(Self::TwoG),
            "flaky" => Some(Self::Flaky),
            "lossy" => Some(Self::Lossy),
            "offline" => Some(Self::Offline),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::ThreeG => "3g",
            Self::TwoG => "2g",
            Self::Flaky => "flaky",
            Self::Lossy => "lossy",
            Self::Offline => "offline",
        }
    }

    /// A slow connection's round trip in milliseconds and its bytes a second down, or `None` for
    /// one that is not slowed.
    pub fn figures(self) -> Option<(u64, u64)> {
        self.speed().map(|s| (s.rtt_ms, s.down))
    }

    // Chosen to be plainly bad, not measured from any carrier.
    fn speed(self) -> Option<Speed> {
        let (rtt_ms, down, up) = match self {
            Self::ThreeG | Self::Flaky | Self::Lossy => (400, 50_000, 25_000),
            Self::TwoG => (800, 12_500, 6_250),
            Self::Online | Self::Offline => return None,
        };
        Some(Speed { rtt_ms, down, up })
    }
}

/// Why a request never reached the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkDown {
    Offline,
    Dropped,
    /// The server had the request, and its answer never came.
    Lost,
}

impl LinkDown {
    /// A stable short code, safe to match on and to log.
    pub fn code(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Dropped => "dropped",
            Self::Lost => "answer_lost",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Link {
    network: Network,
    /// Whether the run ever named its connection, and so is told what it used.
    named: bool,
    /// Requests tried since the network was last set.
    tried: u64,
    /// Answers awaited on a lossy link since the network was last set.
    answers: u64,
    bytes: u64,
    sent: u64,
    /// What the slow links would have taken, in microseconds.
    waited_us: u64,
}

impl Link {
    pub fn network(&self) -> Network {
        self.network
    }

    /// Change the connection. A flaky one starts counting again, so the same steps after the same
    /// change lose the same requests.
    pub fn set(&mut self, network: Network) {
        self.named = true;
        self.network = network;
        self.tried = 0;
        self.answers = 0;
    }

    /// Whether the connection was ever set.
    pub fn named(&self) -> bool {
        self.named
    }

    /// A request is about to be made.
    pub fn begin(&mut self) -> Result<(), LinkDown> {
        if self.network == Network::Offline {
            return Err(LinkDown::Offline);
        }
        self.tried += 1;
        let lost = self.network == Network::Flaky && self.tried.is_multiple_of(FLAKY_EVERY);
        // One round trip to connect and one to ask and be answered.
        if let Some(s) = self.network.speed() {
            let trips = if lost { 1 } else { 2 };
            self.waited_us = self.waited_us.saturating_add(s.rtt_ms * 1_000 * trips);
        }
        if lost {
            return Err(LinkDown::Dropped);
        }
        Ok(())
    }

    /// Ask once for each request whose answer is awaited: whether this one is lost. A preflight is
    /// not asked about, or a link that lost every fourth answer could lose only preflights.
    pub fn loses_answer(&mut self) -> bool {
        if self.network != Network::Lossy {
            return false;
        }
        self.answers += 1;
        self.answers.is_multiple_of(FLAKY_EVERY)
    }

    pub fn sent(&mut self, n: u64) {
        self.sent = self.sent.saturating_add(n);
        self.carry(n, |s| s.up);
    }

    pub fn received(&mut self, n: u64) {
        self.carry(n, |s| s.down);
    }

    fn carry(&mut self, n: u64, rate: impl Fn(&Speed) -> u64) {
        self.bytes = self.bytes.saturating_add(n);
        if let Some(s) = self.network.speed() {
            let us = n.saturating_mul(1_000_000) / rate(&s);
            self.waited_us = self.waited_us.saturating_add(us);
        }
    }

    /// Everything sent so far. It grows only when something left, so a caller can tell a request
    /// that was never sent from one whose answer was lost.
    pub fn sent_bytes(&self) -> u64 {
        self.sent
    }

    /// Everything sent and received so far.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// An estimate of the time the slow links added, one request after another.
    pub fn waited_ms(&self) -> u64 {
        self.waited_us / 1_000
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(link: &mut Link, n: usize) -> Vec<bool> {
        (0..n).map(|_| link.begin().is_ok()).collect()
    }

    #[test]
    fn a_flaky_link_loses_the_same_requests_every_time() {
        let mut link = Link::default();
        link.set(Network::Flaky);
        let first = pattern(&mut link, 8);
        assert_eq!(first, [true, true, true, false, true, true, true, false]);
        link.begin().unwrap();
        link.set(Network::Flaky);
        assert_eq!(pattern(&mut link, 8), first);
    }

    #[test]
    fn a_lossy_link_sends_everything_and_loses_every_fourth_answer() {
        let mut link = Link::default();
        link.set(Network::Lossy);
        let lost: Vec<bool> = (0..8)
            .map(|_| {
                link.begin().unwrap();
                link.loses_answer()
            })
            .collect();
        assert_eq!(lost, [false, false, false, true, false, false, false, true]);
    }

    #[test]
    fn a_slow_link_is_counted_not_waited_for() {
        let mut link = Link::default();
        link.sent(100);
        link.received(900);
        assert_eq!((link.bytes(), link.waited_ms()), (1_000, 0));
        link.set(Network::TwoG);
        link.begin().unwrap();
        link.sent(625);
        link.received(12_500);
        // Two round trips, a tenth of a second up, a second down.
        assert_eq!(link.waited_ms(), 1_600 + 100 + 1_000);
        assert_eq!(link.bytes(), 14_125);
    }

    #[test]
    fn nothing_leaves_an_offline_link() {
        let mut link = Link::default();
        link.set(Network::Offline);
        assert_eq!(link.begin(), Err(LinkDown::Offline));
        for name in Network::NAMES {
            assert_eq!(Network::from_name(name).map(Network::name), Some(name));
        }
        assert_eq!(Network::from_name("5g"), None);
    }
}
