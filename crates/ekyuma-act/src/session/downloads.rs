//! Files a run was handed. An answer that is not a page (a PDF, a CSV export) is kept here, in
//! memory, until the host takes it. The engine writes nothing to disk, so where a file lands is
//! the host's choice and a page has no say in it. Off unless the host asked for downloads.

use ekyuma_connect::Request;
use ekyuma_core::{Event, Secret, scrub_all};
use ekyuma_dom::{Reply, load_reply};
use ekyuma_net::{Resolve, display_url};
use percent_encoding::percent_decode_str;
use url::Url;

use super::{ActError, Outcome, Session};
use crate::cookies::{Asking, Lane};
use crate::profile::Profile;

/// What a run may hold, all its files together.
pub const DEFAULT_DOWNLOAD_BYTES: u64 = 10 * 1024 * 1024;
/// Blanking secrets in a file can take over ten times its size in memory, so this stays small.
pub const MAX_DOWNLOAD_BYTES: u64 = 16 * 1024 * 1024;
pub const DEFAULT_DOWNLOAD_FILES: usize = 10;
pub const MAX_DOWNLOAD_FILES: usize = 100;

const MAX_NAME_BYTES: usize = 120;
const MAX_TYPE_BYTES: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadLimits {
    max_bytes: u64,
    max_files: usize,
}

impl DownloadLimits {
    /// The host's numbers, held to the engine's ceilings. `None` takes the default.
    pub fn new(max_bytes: Option<u64>, max_files: Option<usize>) -> Self {
        Self {
            max_bytes: max_bytes
                .unwrap_or(DEFAULT_DOWNLOAD_BYTES)
                .min(MAX_DOWNLOAD_BYTES),
            max_files: max_files
                .unwrap_or(DEFAULT_DOWNLOAD_FILES)
                .min(MAX_DOWNLOAD_FILES),
        }
    }
}

/// What a caller is told about a kept file. The name and type came from the site: they are
/// cleaned, but still untrusted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadInfo {
    /// Counts from 1 within the run.
    pub number: usize,
    /// A bare file name: no folders, no leading dot, never empty.
    pub name: String,
    pub content_type: String,
    pub bytes: u64,
}

/// A kept file, as it leaves the engine.
pub struct Downloaded {
    pub info: DownloadInfo,
    pub data: Vec<u8>,
    /// A secret was in the file and has been blanked, so these are not the site's exact bytes.
    pub altered: bool,
}

/// Part of the allowance for kept files, as lent to a branch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DownloadShare {
    bytes: u64,
    files: usize,
}

struct Kept {
    name: String,
    content_type: String,
    data: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Downloads {
    limits: Option<DownloadLimits>,
    kept: Vec<Kept>,
    bytes: u64,
    /// How many the caller has been told about.
    told: usize,
}

impl Downloads {
    pub(super) fn on(&self) -> bool {
        self.limits.is_some()
    }

    /// Whether an answer with this status that is not a page becomes a file. An error answer stays
    /// an error.
    pub(super) fn takes(&self, status: u16) -> bool {
        self.on() && (200..300).contains(&status)
    }

    /// How many files are kept.
    pub(super) fn count(&self) -> usize {
        self.kept.len()
    }

    /// What one of `parts` equal parts of the unused allowance comes to.
    pub(super) fn share(&self, parts: u32) -> DownloadShare {
        let Some(limits) = self.limits else {
            return DownloadShare::default();
        };
        let parts = parts.max(1);
        DownloadShare {
            bytes: limits.max_bytes.saturating_sub(self.bytes) / u64::from(parts),
            files: limits.max_files.saturating_sub(self.kept.len()) / parts as usize,
        }
    }

    /// Take a branch's share out of the allowance, so the run as a whole holds no more.
    pub(super) fn lend(&mut self, share: DownloadShare) {
        if let Some(limits) = &mut self.limits {
            limits.max_bytes = limits.max_bytes.saturating_sub(share.bytes);
            limits.max_files = limits.max_files.saturating_sub(share.files);
        }
    }

    /// A branch ended, and the files it held went with it: its whole share is free again.
    pub(super) fn take_back(&mut self, share: DownloadShare) {
        if let Some(limits) = &mut self.limits {
            limits.max_bytes = limits.max_bytes.saturating_add(share.bytes);
            limits.max_files = limits.max_files.saturating_add(share.files);
        }
    }

    /// In a branch: room for what was copied from the trunk and `share` more.
    pub(super) fn keep_only(&mut self, share: DownloadShare) {
        if let Some(limits) = &mut self.limits {
            limits.max_bytes = self.bytes.saturating_add(share.bytes);
            limits.max_files = self.kept.len().saturating_add(share.files);
        }
    }
}

impl<R: Resolve> Session<R> {
    /// Keep answers that are not pages, within `limits`, for the host to take.
    pub fn allow_downloads(&mut self, limits: DownloadLimits) {
        self.downloads.limits = Some(limits);
    }

    /// The files kept since this was last asked.
    pub fn new_downloads(&mut self) -> Vec<DownloadInfo> {
        let from = self.downloads.told;
        self.downloads.told = self.downloads.kept.len();
        (from..self.downloads.kept.len())
            .map(|i| self.info(i))
            .collect()
    }

    /// A kept file by its number, with every known secret in it blanked. A file that packs its
    /// text (most PDFs, every zip) cannot be searched, as a picture cannot.
    pub fn download(&mut self, number: usize) -> Result<Downloaded, ActError> {
        let i = number
            .checked_sub(1)
            .filter(|i| *i < self.downloads.kept.len())
            .ok_or(ActError::NoDownload)?;
        let secrets: Vec<&Secret> = self.profiles.values().flat_map(Profile::secrets).collect();
        let original = &self.downloads.kept[i].data;
        let data = scrub_all(&secrets, original);
        let altered = data != *original;
        let mut info = self.info(i);
        info.bytes = data.len() as u64;
        Ok(Downloaded {
            info,
            data,
            altered,
        })
    }

    fn info(&self, i: usize) -> DownloadInfo {
        let kept = &self.downloads.kept[i];
        DownloadInfo {
            number: i + 1,
            // Cleaned again, since blanking a secret changes the text.
            name: file_name(&self.scrub(&kept.name)),
            content_type: self.scrub(&kept.content_type),
            bytes: kept.data.len() as u64,
        }
    }

    /// Keep `reply` as a file. `suggested` is the name a link gave with its `download` attribute.
    pub(super) fn keep_download(
        &mut self,
        reply: Reply,
        suggested: Option<&str>,
    ) -> Result<(), ActError> {
        let limits = self.downloads.limits.ok_or(ActError::NoDownload)?;
        if self.downloads.kept.len() >= limits.max_files {
            return Err(ActError::TooManyDownloads);
        }
        let size = reply.body.len() as u64;
        if size > limits.max_bytes.saturating_sub(self.downloads.bytes) {
            return Err(ActError::DownloadTooLarge);
        }
        // The server's name first, then the link's, as browsers choose.
        let name = reply
            .header("content-disposition")
            .and_then(disposition_name)
            .or_else(|| {
                suggested
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned)
            })
            .or_else(|| url_name(&reply.url))
            .unwrap_or_default();
        // Blanked before cleaning: filtering or cutting a secret would hide it from the scrub.
        let name = self.scrub(&name);
        let content_type = media_type(
            reply
                .header("content-type")
                .map(|h| self.scrub(h))
                .as_deref(),
        );
        self.downloads.bytes += size;
        self.downloads.kept.push(Kept {
            name: file_name(&name),
            content_type,
            data: reply.body,
        });
        self.log.push(Event::Action {
            verb: "download".into(),
            target: format!("#{} {size} bytes", self.downloads.kept.len()),
        });
        Ok(())
    }

    /// Follow a link that says `download`: the answer is kept, whatever it is.
    pub(super) fn save_link(&mut self, url: Url, suggested: &str) -> Result<Outcome, ActError> {
        let req = self.with_referer(Request::get(), &url);
        let from = self.page_origin();
        self.log_action("save", &display_url(&url));
        let reply = load_reply(
            &self.connector,
            &mut self.door,
            url.as_str(),
            req,
            &*self.clock,
            &mut self.log,
            Some(&mut Lane::new(
                &mut self.jar.borrow_mut(),
                Asking::page_load(from),
            )),
        )
        .map_err(ActError::Load)?;
        if !(200..300).contains(&reply.status) {
            return Err(ActError::DownloadFailed(reply.status));
        }
        self.keep_download(reply, Some(suggested))?;
        Ok(self.outcome(false))
    }
}

/// The type without its parameters, lowercase, and only the characters a media type has.
fn media_type(header: Option<&str>) -> String {
    let essence: String = header
        .and_then(|h| h.split(';').next())
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "/+-._".contains(*c))
        .take(MAX_TYPE_BYTES)
        .collect::<String>()
        .to_ascii_lowercase();
    if essence.is_empty() {
        "application/octet-stream".to_owned()
    } else {
        essence
    }
}

/// The name a `Content-Disposition` header gives: `filename*` (encoded UTF-8) before `filename`.
fn disposition_name(header: &str) -> Option<String> {
    let mut plain = None;
    let mut rest = header.split_once(';').map(|(_, r)| r)?;
    while let Some((key, after)) = rest.split_once('=') {
        let key = key.trim().to_ascii_lowercase();
        let after = after.trim_start();
        let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
            // A semicolon inside the quotes is part of the name.
            let mut value = String::new();
            let mut chars = quoted.char_indices();
            let mut end = quoted.len();
            while let Some((at, c)) = chars.next() {
                match c {
                    '\\' => value.extend(chars.next().map(|(_, c)| c)),
                    '"' => {
                        end = at + 1;
                        break;
                    }
                    c => value.push(c),
                }
            }
            (value, &quoted[end..])
        } else {
            let end = after.find(';').unwrap_or(after.len());
            (after[..end].trim().to_owned(), &after[end..])
        };
        match key.as_str() {
            "filename*" => {
                if let Some((charset, tail)) = value.split_once('\'')
                    && charset.eq_ignore_ascii_case("utf-8")
                    && let Some((_, encoded)) = tail.split_once('\'')
                {
                    return Some(percent_decode_str(encoded).decode_utf8_lossy().into_owned());
                }
            }
            "filename" => plain = Some(value),
            _ => {}
        }
        rest = next.split_once(';').map(|(_, r)| r).unwrap_or("");
    }
    plain
}

/// The last part of the address, unless it is masked there as a token.
fn url_name(url: &Url) -> Option<String> {
    let shown = Url::parse(&display_url(url)).ok()?;
    let last = shown.path_segments()?.rfind(|s| !s.is_empty())?;
    (last != ":token").then(|| percent_decode_str(last).decode_utf8_lossy().into_owned())
}

/// Characters that draw as nothing or turn the reading order round, so `gpj.exe` can pose as
/// `exe.jpg`.
fn hidden_mark(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// A bare, printable file name a host can use as it is.
fn file_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let kept: String = base
        .chars()
        .filter(|c| !c.is_control() && !hidden_mark(*c) && !"<>:\"|?*".contains(*c))
        .collect();
    let trimmed = kept.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() {
        return "download".to_owned();
    }
    if trimmed.len() <= MAX_NAME_BYTES {
        return trimmed.to_owned();
    }
    // Keep the ending, which says what kind of file it is.
    let ending = trimmed
        .rfind('.')
        .map(|at| &trimmed[at..])
        .filter(|e| e.len() <= 12)
        .unwrap_or("");
    let mut cut = MAX_NAME_BYTES - ending.len();
    while !trimmed.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{ending}", &trimmed[..cut])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_a_site_is_a_bare_file_name() {
        for (given, kept) in [
            ("statement.pdf", "statement.pdf"),
            ("../../.ssh/authorized_keys", "authorized_keys"),
            ("..\\..\\boot.ini", "boot.ini"),
            (".bashrc", "bashrc"),
            ("..", "download"),
            ("", "download"),
            ("a\u{0}b\n.csv", "ab.csv"),
            ("invoice\u{202e}fdp.exe", "invoicefdp.exe"),
            ("C:report.txt", "Creport.txt"),
        ] {
            assert_eq!(file_name(given), kept, "{given:?}");
        }
        let long = file_name(&format!("{}.pdf", "é".repeat(200)));
        assert!(long.len() <= MAX_NAME_BYTES && long.ends_with(".pdf"));
    }

    #[test]
    fn the_disposition_header_names_the_file() {
        for (header, name) in [
            ("attachment; filename=a.csv", Some("a.csv")),
            (r#"attachment; filename="a; b.csv""#, Some("a; b.csv")),
            (
                r#"attachment; filename="a \"b\".csv""#,
                Some(r#"a "b".csv"#),
            ),
            (
                "attachment; filename=plain.txt; filename*=UTF-8''%E2%82%AC.txt",
                Some("€.txt"),
            ),
            ("attachment; size=3", None),
            ("attachment", None),
            ("attachment; filename=\"unclosed", Some("unclosed")),
            ("attachment; =; ;;", None),
        ] {
            assert_eq!(disposition_name(header).as_deref(), name, "{header}");
        }
    }

    #[test]
    fn branches_share_the_room_for_files() {
        let mut trunk = Downloads {
            limits: Some(DownloadLimits::new(Some(900), Some(9))),
            ..Downloads::default()
        };
        let share = trunk.share(3);
        assert_eq!((share.bytes, share.files), (300, 3));
        trunk.lend(share);
        trunk.lend(share);
        let left = trunk.share(1);
        assert_eq!((left.bytes, left.files), (300, 3));
        trunk.take_back(share);
        trunk.take_back(share);
        let left = trunk.share(1);
        assert_eq!((left.bytes, left.files), (900, 9));
    }

    #[test]
    fn the_host_cannot_ask_past_the_ceilings() {
        let l = DownloadLimits::new(Some(u64::MAX), Some(usize::MAX));
        assert_eq!(l.max_bytes, MAX_DOWNLOAD_BYTES);
        assert_eq!(l.max_files, MAX_DOWNLOAD_FILES);
    }
}
