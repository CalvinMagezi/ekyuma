//! The recording on disk, one answer to a line. The host names the file when it starts the worker
//! (`--record` or `--replay`). No request names or returns it, so what an agent can ask for is
//! unchanged by it.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::IpAddr;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ekyuma_connect::{Exchange, Failure, SystemResolver, Tape};
use ekyuma_core::{Secret, scrub_all};
use ekyuma_net::{Resolve, ResolveFailure};
use serde::{Deserialize, Serialize};

/// The most a recording may hold to be played.
const MAX_FILE: u64 = 256 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Line {
    method: String,
    url: String,
    status: u16,
    headers: Vec<(String, String)>,
    /// The body when it is text, and its bytes when it is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bytes: Option<Vec<u8>>,
    #[serde(default)]
    wire: u64,
    #[serde(default)]
    unpacked: u64,
    /// What the run was told when no answer came, and whether the request had left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed: Option<(String, bool)>,
}

impl From<Exchange> for Line {
    fn from(e: Exchange) -> Self {
        let (text, bytes) = match String::from_utf8(e.body) {
            Ok(text) => (Some(text), None),
            Err(other) => (None, Some(other.into_bytes())),
        };
        Self {
            method: e.method,
            url: e.url,
            status: e.status,
            headers: e.headers,
            text,
            bytes,
            wire: e.wire,
            unpacked: e.unpacked,
            failed: e.failed.map(|f| (f.why, f.sent)),
        }
    }
}

impl From<Line> for Exchange {
    fn from(l: Line) -> Self {
        Self {
            method: l.method,
            url: l.url,
            status: l.status,
            headers: l.headers,
            body: l
                .text
                .map(String::into_bytes)
                .or(l.bytes)
                .unwrap_or_default(),
            wire: l.wire,
            unpacked: l.unpacked,
            failed: l.failed.map(|(why, sent)| Failure { why, sent }),
        }
    }
}

/// A run's recording, being made or being played.
pub struct TapeFile {
    tape: Arc<Mutex<Tape>>,
    out: Option<File>,
}

impl TapeFile {
    /// Record into a new file that only its owner can read. An existing file is left alone.
    pub fn record(path: &Path) -> Result<Self, String> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let out = options
            .open(path)
            .map_err(|e| format!("cannot make the recording: {e}"))?;
        Ok(Self {
            tape: Arc::new(Mutex::new(Tape::record())),
            out: Some(out),
        })
    }

    pub fn replay(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("cannot open the recording: {e}"))?;
        let mut reader = BufReader::new(file.take(MAX_FILE + 1));
        let mut exchanges = Vec::new();
        let mut line = Vec::new();
        let mut read = 0;
        loop {
            line.clear();
            let n = reader
                .read_until(b'\n', &mut line)
                .map_err(|e| format!("cannot read the recording: {e}"))?;
            read += n as u64;
            if read > MAX_FILE {
                return Err("the recording is too large".to_owned());
            }
            // A last line with no end was being written when the worker was stopped.
            if line.pop() != Some(b'\n') {
                break;
            }
            // The text of a line is page content, so a bad one is not quoted back.
            let line: Line = serde_json::from_slice(&line)
                .map_err(|_| "a line of the recording cannot be read".to_owned())?;
            exchanges.push(line.into());
        }
        Ok(Self {
            tape: Arc::new(Mutex::new(Tape::play(exchanges))),
            out: None,
        })
    }

    pub(crate) fn tape(&self) -> Arc<Mutex<Tape>> {
        self.tape.clone()
    }

    pub(crate) fn resolver(&self) -> Names {
        if self.lock().playing() {
            Names::Recorded
        } else {
            Names::System(SystemResolver)
        }
    }

    fn lock(&self) -> MutexGuard<'_, Tape> {
        self.tape.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Give the tape the run's secrets, to take out of what it keeps.
    pub(crate) fn keep_out(&self, secrets: Vec<Secret>) {
        self.lock().set_scrub(move |bytes| {
            let secrets: Vec<&Secret> = secrets.iter().collect();
            scrub_all(&secrets, bytes)
        });
    }

    /// Leave the file to the process this one was copied from. Playing goes on as before.
    pub(crate) fn stop_writing(&mut self) {
        self.out = None;
    }

    /// Write what has been recorded since the last time. A file that cannot be written is given
    /// up, and the run goes on as it would have.
    pub(crate) fn write(&mut self) {
        let new = self.lock().drain();
        let Some(out) = &mut self.out else {
            return;
        };
        let written = new.into_iter().try_for_each(|exchange| {
            let mut line = serde_json::to_vec(&Line::from(exchange))?;
            line.push(b'\n');
            out.write_all(&line)
        });
        if written.and_then(|()| out.flush()).is_err() {
            self.out = None;
            eprintln!("ekyuma: the recording could not be written, and is no longer kept");
        }
    }
}

/// How a lane finds a name's address.
pub(crate) enum Names {
    System(SystemResolver),
    /// A played run looks nothing up: every name is one public address, which is never dialled.
    Recorded,
}

impl Resolve for Names {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, ResolveFailure> {
        match self {
            Names::System(system) => system.resolve(host, port),
            Names::Recorded => Ok(vec![IpAddr::from([1, 1, 1, 1])]),
        }
    }
}
