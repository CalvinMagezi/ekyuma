use std::collections::BTreeMap;

use ekyuma_act::Action;
use serde::Deserialize;

/// Bumped on any change a host could notice. While the major version is 0 that also raises the
/// minor version of the release.
pub const PROTOCOL: u32 = 1;

pub fn hello_line() -> String {
    serde_json::json!({
        "hello": "ekyuma",
        "protocol": PROTOCOL,
        "version": env!("CARGO_PKG_VERSION"),
    })
    .to_string()
}

#[derive(Debug, Deserialize)]
pub struct Request {
    #[serde(default)]
    pub id: serde_json::Value,
    /// The branch this request is for, as named by `fork`. Left out, it is for the trunk.
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(flatten)]
    pub op: Op,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// First request. Sets the policy and hands over the profiles (and so the secrets) this lane may use.
    Init {
        policy: PolicySpec,
        #[serde(default)]
        profiles: Vec<ProfileSpec>,
        /// The files this lane may upload.
        #[serde(default)]
        files: Vec<FileSpec>,
        /// The window the pages are shown in. 1280 by 800 when left out.
        window: Option<WindowSpec>,
    },
    Open {
        url: String,
    },
    Snapshot {
        #[serde(default)]
        max_chars: Option<usize>,
        /// Lines to pass over first, to read on from where the last reply was cut.
        #[serde(default)]
        from: usize,
        /// Only the lines holding this text, whatever their case, with what surrounds them.
        #[serde(default)]
        find: Option<String>,
    },
    /// What changed since the last snapshot of this page.
    Diff {
        #[serde(default)]
        max_chars: Option<usize>,
    },
    Act {
        action: ActionSpec,
        /// Answer yes to any `confirm` or `prompt` this action brings up. They are answered no
        /// otherwise, and the reply lists them.
        #[serde(default)]
        accept_dialogs: bool,
        /// Use the control even where a person could not: hidden by a stylesheet, inert, behind a
        /// modal dialog or letting the pointer pass. Such an action is otherwise refused as
        /// `blocked`.
        #[serde(default)]
        force: bool,
    },
    /// Wait up to `ms` (at most 30,000) of real time for the page to do something by itself: a
    /// message on a WebSocket, a timer, a navigation. Answers at once when nothing could happen.
    Wait {
        ms: u32,
    },
    /// The page as a PNG, in base64. Width and height are the window (default 1280 by 800);
    /// `full_page` draws to the end of the page.
    Screenshot {
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        height: Option<u32>,
        #[serde(default)]
        full_page: bool,
    },
    /// The whole page as a PDF of A4 sheets, in base64: a picture of it, with no text to select.
    /// Width is the window's (default 1280).
    Pdf {
        #[serde(default)]
        width: Option<u32>,
    },
    /// Show pages in a window of this size from now on, as `init`'s `window` does. An open page is
    /// told, and its scripts hear `resize`. Without `height`, the usual one for that width.
    Window {
        width: u32,
        #[serde(default)]
        height: Option<u32>,
    },
    /// Look at how the page sits at each of `widths` (390 and 1280 when left out, at most 3): what
    /// is wrong there now, and the look is kept to compare a later one with. `data` also returns
    /// the looks, to hand to `layout_diff` in a later run.
    Layout {
        #[serde(default)]
        widths: Option<Vec<u32>>,
        #[serde(default)]
        data: bool,
    },
    /// Look again, at the widths of the looks in `before` (or of the last `layout`), and say what
    /// broke, changed and was put right.
    LayoutDiff {
        #[serde(default)]
        before: Option<serde_json::Value>,
        #[serde(default)]
        data: bool,
    },
    /// A file the run kept, in base64. `file` is its number from a `downloads` list in a reply.
    Download {
        file: usize,
    },
    /// Sign in with a profile's `user` and `pass` in one step: find the form, fill it, send it and
    /// say how the site answered. `url` is the sign-in page, when the lane is not already on it.
    SignIn {
        #[serde(default)]
        profile: Option<String>,
        #[serde(default)]
        url: Option<String>,
    },
    /// Change the connection the run is tested over: `online`, `3g`, `2g`, `flaky`, `lossy` or
    /// `offline`.
    /// On a slow one the page's answers arrive on its own clock, so its timeouts can fire first.
    Network {
        network: String,
    },
    /// Make `count` (default 1) branches of the lane as it is now. Each starts with the page, what
    /// was typed into it, its scripts, cookies and storage, and nothing one then does reaches
    /// another. Answers with their names, to be sent as `branch` on later requests. What the trunk
    /// has not spent of its request and byte budgets is shared equally among the trunk and the new
    /// branches; `close` on a branch gives back what it did not use. Sites are not copied: whatever
    /// a branch sends, it sends for real.
    Fork {
        #[serde(default)]
        count: Option<u32>,
    },
    /// What the run has spent: data, requests, cache reuses and the heaviest addresses. What
    /// broke is `problems`.
    Usage,
    /// Why a page is slow or heavy. Loads `url`, or the open page again, as a first visit (nothing
    /// cached, no service worker, cookies and storage kept), and answers with what it asked for,
    /// what blocks the first paint, what to fix and how long it would take on a slow connection.
    /// `baseline` is the `baseline` of an earlier answer (or that whole answer), to say what
    /// changed. `pictures` (default true) also fetches the pictures and fonts a browser would.
    /// `width` is the window's (default 390, a phone).
    Speed {
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        pictures: Option<bool>,
        #[serde(default)]
        baseline: Option<serde_json::Value>,
    },
    /// The event log from entry `since` (default 0).
    Log {
        #[serde(default)]
        since: usize,
    },
    /// What on the page a screen reader or a keyboard could not make out or reach: controls with
    /// no name, images with no `alt`, broken labels, and so on.
    Audit {},
    /// The run so far as a check file that `ekyuma check` runs again, with nothing private in it.
    /// Nothing is done to the app. See `docs/TESTING_A_WEB_APP.md`.
    SaveCheck {
        name: String,
        /// Expectation steps, as a check file writes them: what the app should show at the end.
        #[serde(default)]
        expect: Vec<serde_json::Value>,
        /// Typed words, page words or addresses that may go into the file as they are.
        #[serde(default)]
        keep: Vec<String>,
        /// The first step of the run to save, counting from 1.
        #[serde(default)]
        since: usize,
        /// Steps to leave out, by number.
        #[serde(default)]
        skip: Vec<usize>,
    },
    /// What went wrong since log entry `since` (default 0): console errors and warnings, broken
    /// requests, and what the engine could not do for the page.
    Problems {
        #[serde(default)]
        since: usize,
    },
    /// End the branch named, or with no `branch`, the whole run. A branch answers with what it did
    /// since it was made (`events`, as `log` gives them) and the allowance it did not use
    /// (`returned`).
    // With braces so that an unknown field is refused: a misspelt `branch` must not end the run.
    Close {},
}

#[derive(Debug, Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct WindowSpec {
    pub width: u32,
    pub height: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicySpec {
    pub scope: ScopeSpec,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub allow_private: Vec<String>,
    pub max_requests: Option<u32>,
    pub max_bytes: Option<u64>,
    pub max_millis: Option<u64>,
    pub max_redirects: Option<u8>,
    /// The connection the run starts on (see the `network` op). Online when left out.
    pub network: Option<String>,
    /// The time zone page scripts run in, as an IANA name such as `Africa/Kampala`. UTC when left
    /// out: the machine's zone is never used.
    pub time_zone: Option<String>,
    /// Run page scripts. Off by default: a host that never sends this sees what it saw before scripts existed.
    #[serde(default)]
    pub scripts: bool,
    /// Keep files the run is handed (a PDF, a CSV export) for the `download` op. Off when left
    /// out: an answer that is not a page is then an error, as before.
    pub downloads: Option<DownloadSpec>,
}

#[derive(Debug, Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct DownloadSpec {
    /// All files together. 10 MiB when left out, never over 16 MiB.
    pub max_bytes: Option<u64>,
    /// 10 when left out, never over 100.
    pub max_files: Option<usize>,
}

#[derive(Debug, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum ScopeSpec {
    Listed,
    PublicWeb,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileSpec {
    pub name: String,
    pub origins: Vec<String>,
    #[serde(default)]
    pub secrets: BTreeMap<String, String>,
}

/// A file handed over by the host: the engine never reads one from disk.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileSpec {
    /// What an `attach` calls it.
    pub name: String,
    /// What a site is told; `name` when left out.
    pub file_name: Option<String>,
    #[serde(rename = "type")]
    pub content_type: Option<String>,
    pub origins: Vec<String>,
    /// The contents, in base64.
    pub data: String,
}

// The contents arrive in this message. They are never printed.
impl std::fmt::Debug for FileSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileSpec")
            .field("name", &self.name)
            .finish()
    }
}

// Secret values arrive in this message. It is never printed.
impl std::fmt::Debug for ProfileSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProfileSpec")
            .field("name", &self.name)
            .field("secrets", &self.secrets.keys().collect::<Vec<_>>())
            .finish()
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ActionSpec {
    Click {
        reference: String,
    },
    Fill {
        reference: String,
        text: String,
    },
    FillSecret {
        reference: String,
        profile: String,
        secret: String,
    },
    Select {
        reference: String,
        option: String,
    },
    Check {
        reference: String,
        checked: bool,
    },
    Attach {
        reference: String,
        files: Vec<String>,
    },
    Press {
        reference: String,
        key: String,
    },
    Submit {
        reference: String,
    },
    Back,
}

impl From<ActionSpec> for Action {
    fn from(a: ActionSpec) -> Self {
        match a {
            ActionSpec::Click { reference } => Action::Click { reference },
            ActionSpec::Fill { reference, text } => Action::Fill { reference, text },
            ActionSpec::FillSecret {
                reference,
                profile,
                secret,
            } => Action::FillSecret {
                reference,
                profile,
                secret,
            },
            ActionSpec::Select { reference, option } => Action::Select { reference, option },
            ActionSpec::Check { reference, checked } => Action::Check { reference, checked },
            ActionSpec::Attach { reference, files } => Action::Attach { reference, files },
            ActionSpec::Press { reference, key } => Action::Press { reference, key },
            ActionSpec::Submit { reference } => Action::Submit { reference },
            ActionSpec::Back => Action::Back,
        }
    }
}
