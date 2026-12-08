//! The door against pages and servers that lie. Each test is one trick.

use ekyuma_net::{Door, Policy, Refusal, StaticResolver};

const T0: u64 = 1_000;

fn public_door(resolver: StaticResolver) -> Door<StaticResolver> {
    Door::new(Policy::public_web(), resolver, T0)
}

fn world() -> StaticResolver {
    StaticResolver::new()
        .with("example.com", &["93.184.216.34"])
        .with("www.example.com", &["93.184.216.34"])
        .with("evil.example.net", &["93.184.216.35", "127.0.0.1"])
        .with("meta.example.net", &["169.254.169.254"])
        .with("lan.example.net", &["192.168.1.10"])
        .with("v6.example.net", &["::ffff:10.0.0.1"])
}

fn code(r: Result<impl std::fmt::Debug, Refusal>) -> &'static str {
    r.expect_err("should be refused").code()
}

#[test]
fn a_public_page_is_pinned_to_its_address() {
    let mut door = public_door(world());
    let p = door.open("https://example.com/a?b=1", T0).unwrap();
    assert_eq!(p.addr().to_string(), "93.184.216.34:443");
    assert_eq!(p.url().host_str(), Some("example.com"));
}

#[test]
fn only_http_and_https() {
    let mut door = public_door(world());
    for u in [
        "file:///etc/passwd",
        "ftp://example.com/",
        "gopher://example.com/",
        "data:text/html,hi",
        "javascript:alert(1)",
        "ws://example.com/",
    ] {
        assert_eq!(code(door.open(u, T0)), "scheme", "{u}");
    }
}

#[test]
fn credentials_in_the_url_are_refused() {
    let mut door = public_door(world());
    assert_eq!(code(door.open("http://user@example.com/", T0)), "userinfo");
    assert_eq!(
        code(door.open("https://user:pw@example.com/", T0)),
        "userinfo"
    );
    // The classic: the part before the @ looks like the host.
    assert_eq!(
        code(door.open("http://example.com@127.0.0.1/", T0)),
        "userinfo"
    );
}

#[test]
fn odd_spellings_of_loopback_all_land_on_the_address_check() {
    let mut door = public_door(world());
    for u in [
        "http://127.0.0.1/",
        "http://2130706433/",
        "http://0x7f000001/",
        "http://0x7f.1/",
        "http://017700000001/",
        "http://127.1/",
        "http://[::1]/",
        "http://[::ffff:127.0.0.1]/",
        "http://[0:0:0:0:0:ffff:7f00:1]/",
    ] {
        assert_eq!(code(door.open(u, T0)), "address", "{u}");
    }
}

#[test]
fn zero_and_unspecified_are_refused() {
    let mut door = public_door(world());
    for u in ["http://0.0.0.0/", "http://0/", "http://[::]/"] {
        assert_eq!(code(door.open(u, T0)), "address", "{u}");
    }
}

#[test]
fn private_ranges_and_metadata_are_refused() {
    let mut door = public_door(world());
    for u in [
        "http://10.0.0.1/",
        "http://172.16.0.1/",
        "http://192.168.0.1/",
        "http://100.64.0.1/",
        "http://169.254.169.254/latest/meta-data/",
        "http://[fe80::1]/",
        "http://[fd00::1]/",
        "http://[64:ff9b::7f00:1]/",
        "http://[2002:7f00:1::]/",
    ] {
        assert_eq!(code(door.open(u, T0)), "address", "{u}");
    }
}

#[test]
fn ipv6_zone_ids_do_not_parse() {
    let mut door = public_door(world());
    assert_eq!(code(door.open("http://[fe80::1%25eth0]/", T0)), "bad_url");
    assert_eq!(code(door.open("http://[fe80::1%eth0]/", T0)), "bad_url");
}

#[test]
fn local_names_are_refused_without_a_lookup() {
    let mut door = public_door(world());
    for u in [
        "http://localhost/",
        "http://LOCALHOST./",
        "http://app.localhost/",
        "http://intranet/",
    ] {
        assert_eq!(code(door.open(u, T0)), "name", "{u}");
    }
}

#[test]
fn a_name_that_points_inside_is_refused() {
    let mut door = public_door(world());
    assert_eq!(code(door.open("https://meta.example.net/", T0)), "address");
    assert_eq!(code(door.open("https://lan.example.net/", T0)), "address");
    assert_eq!(code(door.open("https://v6.example.net/", T0)), "address");
}

#[test]
fn one_bad_answer_among_good_ones_refuses_the_name() {
    // The rebinding shape: the first answer is public, a later one is loopback.
    let mut door = public_door(world());
    assert_eq!(code(door.open("https://evil.example.net/", T0)), "address");
}

#[test]
fn a_changed_answer_cannot_change_the_pinned_address() {
    let mut door = public_door(world());
    let first = door.open("https://example.com/", T0).unwrap();
    // The attacker's DNS now answers with an internal address.
    door.resolver_mut().set("example.com", &["127.0.0.1"]);
    // The first approval keeps the address it was given.
    assert_eq!(first.addr().to_string(), "93.184.216.34:443");
    // A new request sees the new answer and is refused.
    assert_eq!(code(door.open("https://example.com/", T0)), "address");
}

#[test]
fn an_unknown_name_is_unresolvable() {
    let mut door = public_door(world());
    assert_eq!(
        code(door.open("https://nowhere.example.org/", T0)),
        "unresolvable"
    );
}

#[test]
fn unlisted_ports_are_refused_on_the_public_web() {
    let mut door = public_door(world());
    assert_eq!(code(door.open("https://example.com:8443/", T0)), "port");
    assert_eq!(code(door.open("http://example.com:22/", T0)), "port");
    assert!(door.open("https://example.com:443/", T0).is_ok());
    assert!(door.open("http://example.com:80/", T0).is_ok());
}

#[test]
fn listed_scope_allows_only_listed_origins() {
    let policy = Policy::listed().allow("https://app.example.com").unwrap();
    let resolver = StaticResolver::new()
        .with("app.example.com", &["93.184.216.34"])
        .with("other.example.com", &["93.184.216.34"]);
    let mut door = Door::new(policy, resolver, T0);
    assert!(door.open("https://app.example.com/x", T0).is_ok());
    assert_eq!(
        code(door.open("https://other.example.com/", T0)),
        "not_listed"
    );
    assert_eq!(code(door.open("http://app.example.com/", T0)), "not_listed");
    assert_eq!(
        code(door.open("https://app.example.com:8443/", T0)),
        "not_listed"
    );
}

#[test]
fn a_dev_server_needs_allow_private_and_nothing_makes_metadata_reachable() {
    let strict = Policy::listed().allow("http://127.0.0.1:3000").unwrap();
    let mut door = Door::new(strict, StaticResolver::new(), T0);
    assert_eq!(code(door.open("http://127.0.0.1:3000/", T0)), "address");

    let dev = Policy::listed()
        .allow_private("http://127.0.0.1:3000")
        .unwrap()
        .allow_private("http://localhost:3001")
        .unwrap()
        .allow_private("http://169.254.169.254")
        .unwrap();
    let resolver = StaticResolver::new().with("localhost", &["127.0.0.1"]);
    let mut door = Door::new(dev, resolver, T0);
    assert!(door.open("http://127.0.0.1:3000/", T0).is_ok());
    assert!(door.open("http://localhost:3001/", T0).is_ok());
    assert_eq!(code(door.open("http://169.254.169.254/", T0)), "address");
}

#[test]
fn a_listed_dev_name_that_resolves_to_metadata_is_still_refused() {
    let policy = Policy::listed()
        .allow_private("http://dev.example.com")
        .unwrap();
    let resolver = StaticResolver::new().with("dev.example.com", &["169.254.169.254"]);
    let mut door = Door::new(policy, resolver, T0);
    assert_eq!(code(door.open("http://dev.example.com/", T0)), "address");
}

#[test]
fn a_listed_public_name_that_is_rebound_inside_is_refused() {
    let policy = Policy::listed().allow("https://app.example.com").unwrap();
    let resolver = StaticResolver::new().with("app.example.com", &["10.0.0.5"]);
    let mut door = Door::new(policy, resolver, T0);
    assert_eq!(code(door.open("https://app.example.com/", T0)), "address");
}

#[test]
fn spellings_of_one_origin_match_one_list_entry() {
    let policy = Policy::listed().allow("https://App.Example.com.").unwrap();
    let resolver = StaticResolver::new().with("app.example.com", &["93.184.216.34"]);
    let mut door = Door::new(policy, resolver, T0);
    assert!(door.open("https://app.example.com:443/", T0).is_ok());
    assert!(door.open("https://APP.example.com/", T0).is_ok());
}

#[test]
fn an_allowlist_entry_is_a_place_not_a_url() {
    for bad in [
        "https://example.com/path",
        "https://example.com/?q=1",
        "https://example.com/#f",
        "https://user@example.com",
        "ftp://example.com",
        "example.com",
    ] {
        assert!(Policy::listed().allow(bad).is_err(), "{bad}");
    }
}

fn redirecting_world() -> StaticResolver {
    world().with("cdn.example.org", &["93.184.216.40"])
}

#[test]
fn a_redirect_to_loopback_is_refused() {
    let mut door = public_door(redirecting_world());
    let p = door.open("https://example.com/", T0).unwrap();
    for loc in [
        "http://127.0.0.1/admin",
        "https://localhost/",
        "//127.0.0.1/",
        "https://meta.example.net/",
        "https://evil.example.net/",
    ] {
        assert!(door.redirect(&p, loc, T0).is_err(), "{loc}");
    }
}

#[test]
fn a_redirect_to_a_public_page_is_followed_and_pinned() {
    let mut door = public_door(redirecting_world());
    let p = door.open("https://example.com/a", T0).unwrap();
    let q = door.redirect(&p, "https://cdn.example.org/b", T0).unwrap();
    assert_eq!(q.addr().to_string(), "93.184.216.40:443");
    let r = door.redirect(&q, "/c", T0).unwrap();
    assert_eq!(r.url().as_str(), "https://cdn.example.org/c");
}

#[test]
fn a_redirect_out_of_a_listed_set_is_refused() {
    let policy = Policy::listed().allow("https://app.example.com").unwrap();
    let resolver = StaticResolver::new()
        .with("app.example.com", &["93.184.216.34"])
        .with("cdn.example.org", &["93.184.216.40"]);
    let mut door = Door::new(policy, resolver, T0);
    let p = door.open("https://app.example.com/", T0).unwrap();
    assert_eq!(
        code(door.redirect(&p, "https://cdn.example.org/", T0)),
        "not_listed"
    );
}

#[test]
fn https_never_falls_back_to_http() {
    let mut door = public_door(redirecting_world());
    let p = door.open("https://example.com/", T0).unwrap();
    assert_eq!(
        code(door.redirect(&p, "http://example.com/", T0)),
        "downgrade"
    );
}

#[test]
fn redirect_loops_hit_the_limit() {
    let mut policy = Policy::public_web();
    policy.max_redirects = 3;
    let mut door = Door::new(policy, redirecting_world(), T0);
    let mut p = door.open("https://example.com/", T0).unwrap();
    for _ in 0..3 {
        p = door.redirect(&p, "/again", T0).unwrap();
    }
    assert_eq!(code(door.redirect(&p, "/again", T0)), "redirect_limit");
    // A new open starts a new chain.
    assert!(door.open("https://example.com/", T0).is_ok());
}

#[test]
fn a_location_with_credentials_or_a_bad_scheme_is_refused() {
    let mut door = public_door(redirecting_world());
    let p = door.open("https://example.com/", T0).unwrap();
    assert_eq!(
        code(door.redirect(&p, "https://u:p@cdn.example.org/", T0)),
        "userinfo"
    );
    assert_eq!(code(door.redirect(&p, "file:///etc/passwd", T0)), "scheme");
    assert_eq!(code(door.redirect(&p, "http://[", T0)), "bad_redirect");
}

#[test]
fn the_request_budget_counts_redirect_hops() {
    let mut policy = Policy::public_web();
    policy.max_requests = 2;
    let mut door = Door::new(policy, redirecting_world(), T0);
    let p = door.open("https://example.com/", T0).unwrap();
    let q = door.redirect(&p, "/b", T0).unwrap();
    assert_eq!(code(door.redirect(&q, "/c", T0)), "request_budget");
    assert_eq!(door.budget().requests(), 2);
}

#[test]
fn refused_requests_do_not_spend_budget() {
    let mut policy = Policy::public_web();
    policy.max_requests = 1;
    let mut door = Door::new(policy, redirecting_world(), T0);
    assert!(door.open("http://127.0.0.1/", T0).is_err());
    assert!(door.open("https://example.com/", T0).is_ok());
}

#[test]
fn the_byte_budget_stops_a_large_body() {
    let mut policy = Policy::public_web();
    policy.max_bytes = 1000;
    let mut door = Door::new(policy, redirecting_world(), T0);
    door.open("https://example.com/", T0).unwrap();
    door.add_bytes(600, T0 + 1).unwrap();
    assert_eq!(code(door.add_bytes(600, T0 + 2).map(|_| 0)), "byte_budget");
}

#[test]
fn the_time_budget_follows_the_callers_clock() {
    let mut policy = Policy::public_web();
    policy.max_millis = 500;
    let mut door = Door::new(policy, redirecting_world(), T0);
    assert!(door.open("https://example.com/", T0 + 499).is_ok());
    assert_eq!(
        code(door.open("https://example.com/", T0 + 500)),
        "time_budget"
    );
    assert_eq!(code(door.add_bytes(1, T0 + 900).map(|_| 0)), "time_budget");
}

#[test]
fn refusal_text_never_carries_the_query_or_the_path() {
    let mut door = public_door(world());
    let urls = [
        "https://127.0.0.1/p/CANARYPATH?token=CANARYQUERY",
        "https://meta.example.net/p/CANARYPATH?token=CANARYQUERY#CANARYFRAG",
        "https://user:CANARYPW@example.com/?token=CANARYQUERY",
        "ftp://example.com/CANARYPATH?token=CANARYQUERY",
        "https://localhost/CANARYPATH?token=CANARYQUERY",
        "https://example.com:9999/CANARYPATH?token=CANARYQUERY",
    ];
    for u in urls {
        let e = door.open(u, T0).expect_err("refused");
        let text = format!("{e} | {e:?}");
        assert!(!text.contains("CANARY"), "{u} leaked into: {text}");
    }
}
