//! Nothing but the policy door's connector may open a socket or resolve a name. This test reads the
//! source of every crate in the workspace and fails if code outside the allowed files names a
//! networking API or depends on a networking crate.
//!
//! The allowed files are the connector and its tests. A new line here is read by a reviewer.

use std::fs;
use std::path::{Path, PathBuf};

const ALLOWED_FILES: &[&str] = &[
    "crates/ekyuma-connect/src/connector.rs",
    "crates/ekyuma-connect/src/ws.rs",
    "crates/ekyuma-connect/src/system_resolver.rs",
    // A scripted local server to test the connector against.
    "crates/ekyuma-connect/tests/connector.rs",
    "crates/ekyuma-connect/tests/websocket.rs",
    "crates/ekyuma-connect/tests/tls.rs",
    "crates/ekyuma-dom/tests/load.rs",
    "crates/ekyuma-act/tests/flows.rs",
    "crates/ekyuma-act/tests/common/mod.rs",
    "crates/ekyuma-fixtures/src/lib.rs",
    "crates/ekyuma-tool/tests/protocol.rs",
    // A local server with pages that end a lane.
    "crates/ekyuma-tool/tests/lanes.rs",
    "crates/ekyuma-tool/tests/replay.rs",
    // A local app for the worker to measure.
    "crates/ekyuma-tool/tests/speed.rs",
    // A scripted local app to record a run against.
    "crates/ekyuma-tool/tests/tape.rs",
    // A pair of sockets joining the engine to a copy of itself. It has no name and no address, so
    // nothing else can reach it, and these files make no other kind.
    "crates/ekyuma-fork/src/lib.rs",
    "crates/ekyuma-tool/src/branches.rs",
];

const API_TOKENS: &[&str] = &[
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "UnixStream",
    "UnixListener",
    "ToSocketAddrs",
    "to_socket_addrs",
    "lookup_host",
    "getaddrinfo",
    "tokio::net",
    "async_std::net",
];

const CRATE_TOKENS: &[&str] = &[
    "reqwest",
    "hyper",
    "ureq",
    "isahc",
    "surf",
    "attohttpc",
    "curl",
    "tokio",
    "async-std",
    "smol",
    "socket2",
    "mio",
    "rustls",
    "native-tls",
    "openssl",
    "h2",
    "quinn",
    "tungstenite",
    "trust-dns",
    "hickory",
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn files_under(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            files_under(&p, ext, out);
        } else if p.extension().is_some_and(|e| e == ext) {
            out.push(p);
        }
    }
}

fn rel(p: &Path) -> String {
    let root = workspace_root().canonicalize().unwrap();
    p.canonicalize()
        .unwrap()
        .strip_prefix(root)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

#[test]
fn no_crate_opens_a_socket_outside_the_allowed_files() {
    let mut sources = Vec::new();
    files_under(&workspace_root().join("crates"), "rs", &mut sources);
    assert!(
        !sources.is_empty(),
        "found no sources: the test is looking in the wrong place"
    );

    let mut found = Vec::new();
    for f in sources {
        let name = rel(&f);
        // This file lists the words it forbids.
        if name.ends_with("tests/no_sockets.rs") || ALLOWED_FILES.contains(&name.as_str()) {
            continue;
        }
        let text = fs::read_to_string(&f).unwrap();
        for t in API_TOKENS {
            if text.contains(t) {
                found.push(format!("{name}: {t}"));
            }
        }
    }
    assert!(found.is_empty(), "networking outside the door: {found:#?}");
}

#[test]
fn no_crate_depends_on_a_networking_crate() {
    let mut manifests = Vec::new();
    files_under(&workspace_root().join("crates"), "toml", &mut manifests);
    assert!(!manifests.is_empty());

    let mut found = Vec::new();
    for f in manifests {
        let name = rel(&f);
        if !name.ends_with("Cargo.toml") {
            continue;
        }
        if name == "crates/ekyuma-connect/Cargo.toml" {
            continue;
        }
        let text = fs::read_to_string(&f).unwrap();
        let mut in_deps = false;
        for line in text.lines() {
            let l = line.trim();
            if l.starts_with('[') {
                in_deps = l.contains("dependencies");
                continue;
            }
            if !in_deps {
                continue;
            }
            let dep = l.split(['=', ' ']).next().unwrap_or("");
            if CRATE_TOKENS.contains(&dep) {
                found.push(format!("{name}: {dep}"));
            }
        }
    }
    assert!(
        found.is_empty(),
        "a networking crate outside the connector: {found:#?}"
    );
}
