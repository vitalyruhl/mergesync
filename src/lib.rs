//! Local, read-only discovery for MergeSync.

mod selection;

use std::io;
use std::path::Path;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    InvalidPolicy,
    UnsafePath,
    SensitiveFile,
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "IO_ERROR",
            Self::InvalidPolicy => "INVALID_POLICY",
            Self::UnsafePath => "UNSAFE_PATH",
            Self::SensitiveFile => "SENSITIVE_FILE",
        }
    }
}

#[derive(Debug)]
pub struct FileStatus {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Selection {
    NeedsRoots,
    NeedsPolicy,
    Ready,
}

impl Selection {
    pub fn label(&self) -> &'static str {
        match self {
            Self::NeedsRoots => "NEEDS_ROOTS",
            Self::NeedsPolicy => "NEEDS_POLICY",
            Self::Ready => "READY",
        }
    }
}

#[derive(Debug)]
pub struct Status {
    pub selection: Selection,
    pub files: Vec<FileStatus>,
}

impl Status {
    /// Hash sorted UTF-8 paths, NUL delimiters and fixed-width hex digests.
    pub fn fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        for file in &self.files {
            hash.update(file.path.as_bytes());
            hash.update([0]);
            hash.update(file.sha256.as_bytes());
        }
        selection::hex_digest(hash)
    }

    pub fn remote(&self) -> &'static str {
        "UNCONFIGURED"
    }
}

/// Inspect only explicitly approved, project-relative directory trees.
/// The returned hashes describe current bytes without assuming a baseline.
pub fn status(project: &Path, roots: &[&str]) -> Result<Status, Error> {
    let project = selection::project_directory(project)?;
    let mut result = Status {
        selection: Selection::NeedsRoots,
        files: Vec::new(),
    };
    if roots.is_empty() {
        return Ok(result);
    }
    let approved = selection::approved_roots(&project, roots)?;
    let Some(policy) = selection::policy(&project)? else {
        result.selection = Selection::NeedsPolicy;
        return Ok(result);
    };
    result.files = selection::discover(&project, &approved, &policy)?;
    result.selection = Selection::Ready;
    Ok(result)
}
