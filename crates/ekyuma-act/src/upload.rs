//! Files a lane may upload. The host hands over the bytes and says which origins each may go to;
//! the agent only ever names one. Nothing here reads the machine's disk, so there is no path for a
//! page or an agent to ask for.

use std::fmt;

use ekyuma_net::{Origin, Refusal};

/// What one file, and all of a lane's files together, may weigh.
pub const MAX_UPLOAD_BYTES: usize = 10 * 1024 * 1024;

pub struct Upload {
    label: String,
    file_name: String,
    content_type: String,
    origins: Vec<Origin>,
    data: Vec<u8>,
}

#[derive(Debug)]
pub enum UploadError {
    Origin(Refusal),
    /// A file with no origin could be sent anywhere.
    NoOrigins,
    TooLarge,
    /// The content type is not `type/subtype`.
    ContentType,
    /// Two files under one label.
    Duplicate,
}

impl fmt::Display for UploadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UploadError::Origin(r) => write!(f, "bad origin for a file: {r}"),
            UploadError::NoOrigins => f.write_str("a file needs at least one origin"),
            UploadError::TooLarge => f.write_str("the files are over 10 MiB together"),
            UploadError::ContentType => f.write_str("a file's type is not type/subtype"),
            UploadError::Duplicate => f.write_str("two files have the same name"),
        }
    }
}

impl std::error::Error for UploadError {}

impl Upload {
    /// `label` is what the agent calls it, `file_name` what the site is told.
    pub fn new(
        label: &str,
        file_name: &str,
        content_type: &str,
        origins: &[&str],
        data: Vec<u8>,
    ) -> Result<Self, UploadError> {
        if origins.is_empty() {
            return Err(UploadError::NoOrigins);
        }
        let origins = origins
            .iter()
            .map(|o| Origin::parse(o).map_err(UploadError::Origin))
            .collect::<Result<_, _>>()?;
        if data.len() > MAX_UPLOAD_BYTES {
            return Err(UploadError::TooLarge);
        }
        // It goes into a header of the request, so nothing that could end the line.
        let plain = content_type
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/+-._".contains(&b));
        if !plain || content_type.split('/').filter(|p| !p.is_empty()).count() != 2 {
            return Err(UploadError::ContentType);
        }
        Ok(Self {
            label: label.to_owned(),
            file_name: file_name.to_owned(),
            content_type: content_type.to_owned(),
            origins,
            data,
        })
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub(crate) fn file_name(&self) -> &str {
        &self.file_name
    }

    pub(crate) fn content_type(&self) -> &str {
        &self.content_type
    }

    pub(crate) fn origins(&self) -> &[Origin] {
        &self.origins
    }

    pub(crate) fn allows(&self, origin: &Origin) -> bool {
        self.origins.contains(origin)
    }

    pub(crate) fn data(&self) -> &[u8] {
        &self.data
    }

    pub(crate) fn len(&self) -> usize {
        self.data.len()
    }
}

/// The contents are the user's: only the size is printed.
impl fmt::Debug for Upload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Upload")
            .field("label", &self.label)
            .field("origins", &self.origins.len())
            .field("bytes", &self.data.len())
            .finish()
    }
}
