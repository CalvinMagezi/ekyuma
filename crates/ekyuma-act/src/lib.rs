//! Typed actions on a page.
//!
//! A [`Session`] is one lane's browser: a policy door, a cookie jar that belongs to it alone, a
//! history, the current page, and the profiles whose secrets it may type. The agent names things by
//! the references in a snapshot and never supplies a secret, only the name of one in a profile. A
//! secret is typed only on an origin the profile lists, checked when it is filled and again when the
//! form is sent, and the text that comes back is scrubbed of it before an agent can read it.

mod cookie_date;
mod cookies;
mod form;
mod profile;
mod session;
mod upload;

pub use cookies::CookieJar;
pub use ekyuma_dom::LoadError;
#[cfg(feature = "screenshot")]
pub use ekyuma_render::{Look, Options as ShotOptions, Shot, compare, pdf::Pdf};
pub use ekyuma_script::known_time_zone;
pub use ekyuma_snapshot::{Finding, RefError, SnapNode, Snapshot};
pub use profile::{Profile, ProfileError};
pub use session::{
    Account, ActError, Action, Allowance, DEFAULT_DOWNLOAD_BYTES, Dialog, DownloadInfo,
    DownloadLimits, DownloadShare, Downloaded, FileKind, Item, Line, MAX_DOWNLOAD_BYTES,
    MAX_WIDTHS, Outcome, Picture, Session, SignIn, SignInOutcome, Usage, Visit, WaitOutcome,
    Window,
};
pub use upload::{MAX_UPLOAD_BYTES, Upload, UploadError};
