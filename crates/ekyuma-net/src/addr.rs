//! What kind of address is this? Everything that is not [`AddrClass::Public`] is somewhere an
//! ordinary internet host cannot be, and a page must not be able to send the engine there by naming it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddrClass {
    Public,
    Loopback,
    Private,
    /// 169.254.0.0/16 and fe80::/10. Cloud metadata services live here.
    LinkLocal,
    /// 100.64.0.0/10, carrier-grade NAT.
    SharedNat,
    /// fc00::/7
    UniqueLocal,
    Multicast,
    Documentation,
    /// 0.0.0.0, 0.0.0.0/8 and ::
    Unspecified,
    Broadcast,
    /// 198.18.0.0/15, benchmarking.
    Benchmark,
    /// 240.0.0.0/4 and 192.0.0.0/24.
    Reserved,
}

impl AddrClass {
    pub fn is_public(self) -> bool {
        self == AddrClass::Public
    }

    /// Classes no allowlist entry can make reachable: the metadata range, and addresses that are
    /// not a single host at all.
    pub fn never_reachable(self) -> bool {
        matches!(
            self,
            AddrClass::LinkLocal
                | AddrClass::Unspecified
                | AddrClass::Multicast
                | AddrClass::Broadcast
        )
    }
}

pub fn classify(ip: IpAddr) -> AddrClass {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => classify_v6(v6),
    }
}

fn classify_v4(ip: Ipv4Addr) -> AddrClass {
    let [a, b, c, _] = ip.octets();
    if ip.is_broadcast() {
        AddrClass::Broadcast
    } else if a == 0 {
        AddrClass::Unspecified
    } else if a == 127 {
        AddrClass::Loopback
    } else if a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168) {
        AddrClass::Private
    } else if a == 169 && b == 254 {
        AddrClass::LinkLocal
    } else if a == 100 && (64..=127).contains(&b) {
        AddrClass::SharedNat
    } else if (224..=239).contains(&a) {
        AddrClass::Multicast
    } else if (a == 192 && b == 0 && c == 2)
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
    {
        AddrClass::Documentation
    } else if a == 198 && (b == 18 || b == 19) {
        AddrClass::Benchmark
    } else if a >= 240 || (a == 192 && b == 0 && c == 0) {
        AddrClass::Reserved
    } else {
        AddrClass::Public
    }
}

fn classify_v6(ip: Ipv6Addr) -> AddrClass {
    if ip.is_loopback() {
        return AddrClass::Loopback;
    }
    if ip.is_unspecified() {
        return AddrClass::Unspecified;
    }
    // An IPv4 address wearing an IPv6 coat is judged as the IPv4 address it carries.
    if let Some(v4) = ip.to_ipv4_mapped() {
        return classify_v4(v4);
    }
    let s = ip.segments();
    // `::a.b.c.d` (IPv4-compatible) is long retired: nothing public is written so.
    if s[..6] == [0; 6] {
        return AddrClass::Reserved;
    }
    // IPv4-translated (`::ffff:0:a.b.c.d`) leads where the IPv4 address does.
    if s[..4] == [0; 4] && s[4] == 0xffff && s[5] == 0 {
        return classify_v4(embedded(s[6], s[7]));
    }
    // A network's own NAT64 prefix leads to whatever that network chose.
    if s[0] == 0x0064 && s[1] == 0xff9b && s[2] == 1 {
        return AddrClass::Private;
    }
    // NAT64 64:ff9b::/96 carries the IPv4 address in the last 32 bits.
    if s[0] == 0x0064 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
        return classify_v4(embedded(s[6], s[7]));
    }
    // 6to4 2002::/16 carries it in bits 16 to 48.
    if s[0] == 0x2002 {
        return classify_v4(embedded(s[1], s[2]));
    }
    if (s[0] & 0xff00) == 0xff00 {
        AddrClass::Multicast
    } else if (s[0] & 0xffc0) == 0xfe80 {
        AddrClass::LinkLocal
    } else if (s[0] & 0xfe00) == 0xfc00 {
        AddrClass::UniqueLocal
    } else if (s[0] & 0xffc0) == 0xfec0 {
        // Site-local: retired, and still routed inside some networks.
        AddrClass::Private
    } else if s[0] == 0x2001 && s[1] == 0x0db8 {
        AddrClass::Documentation
    } else {
        AddrClass::Public
    }
}

fn embedded(hi: u16, lo: u16) -> Ipv4Addr {
    let [a, b] = hi.to_be_bytes();
    let [c, d] = lo.to_be_bytes();
    Ipv4Addr::new(a, b, c, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(s: &str) -> AddrClass {
        classify(s.parse().unwrap())
    }

    #[test]
    fn addresses_that_lead_inside_a_network_are_not_public() {
        assert_eq!(class("::ffff:0:10.0.0.1"), AddrClass::Private);
        assert_eq!(class("::ffff:0:169.254.169.254"), AddrClass::LinkLocal);
        assert_eq!(class("::7f00:1"), AddrClass::Reserved);
        assert_eq!(class("64:ff9b:1::a00:1"), AddrClass::Private);
        assert_eq!(class("fec0::1"), AddrClass::Private);
        assert_eq!(class("2606:4700::1111"), AddrClass::Public);
    }

    #[test]
    fn ipv4_ranges() {
        assert_eq!(class("8.8.8.8"), AddrClass::Public);
        assert_eq!(class("127.0.0.1"), AddrClass::Loopback);
        assert_eq!(class("127.9.9.9"), AddrClass::Loopback);
        assert_eq!(class("10.1.2.3"), AddrClass::Private);
        assert_eq!(class("172.16.0.1"), AddrClass::Private);
        assert_eq!(class("172.31.255.255"), AddrClass::Private);
        assert_eq!(class("172.32.0.1"), AddrClass::Public);
        assert_eq!(class("192.168.1.1"), AddrClass::Private);
        assert_eq!(class("169.254.169.254"), AddrClass::LinkLocal);
        assert_eq!(class("100.64.0.1"), AddrClass::SharedNat);
        assert_eq!(class("100.128.0.1"), AddrClass::Public);
        assert_eq!(class("224.0.0.1"), AddrClass::Multicast);
        assert_eq!(class("192.0.2.5"), AddrClass::Documentation);
        assert_eq!(class("198.18.0.1"), AddrClass::Benchmark);
        assert_eq!(class("240.0.0.1"), AddrClass::Reserved);
        assert_eq!(class("0.0.0.0"), AddrClass::Unspecified);
        assert_eq!(class("0.1.2.3"), AddrClass::Unspecified);
        assert_eq!(class("255.255.255.255"), AddrClass::Broadcast);
    }

    #[test]
    fn ipv6_ranges() {
        assert_eq!(class("2606:4700::1111"), AddrClass::Public);
        assert_eq!(class("::1"), AddrClass::Loopback);
        assert_eq!(class("::"), AddrClass::Unspecified);
        assert_eq!(class("fe80::1"), AddrClass::LinkLocal);
        assert_eq!(class("fd00::1"), AddrClass::UniqueLocal);
        assert_eq!(class("ff02::1"), AddrClass::Multicast);
        assert_eq!(class("2001:db8::1"), AddrClass::Documentation);
    }

    #[test]
    fn an_ipv4_address_in_an_ipv6_coat_is_judged_as_ipv4() {
        assert_eq!(class("::ffff:127.0.0.1"), AddrClass::Loopback);
        assert_eq!(class("::ffff:10.0.0.1"), AddrClass::Private);
        assert_eq!(class("::ffff:169.254.169.254"), AddrClass::LinkLocal);
        assert_eq!(class("::ffff:8.8.8.8"), AddrClass::Public);
        // NAT64 and 6to4 carry an IPv4 address too.
        assert_eq!(class("64:ff9b::7f00:1"), AddrClass::Loopback);
        assert_eq!(class("64:ff9b::808:808"), AddrClass::Public);
        assert_eq!(class("2002:7f00:1::"), AddrClass::Loopback);
        assert_eq!(class("2002:a9fe:a9fe::"), AddrClass::LinkLocal);
    }

    #[test]
    fn metadata_and_non_hosts_are_never_reachable() {
        assert!(AddrClass::LinkLocal.never_reachable());
        assert!(AddrClass::Multicast.never_reachable());
        assert!(!AddrClass::Loopback.never_reachable());
        assert!(!AddrClass::Private.never_reachable());
    }
}
