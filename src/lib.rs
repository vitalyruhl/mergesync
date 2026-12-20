//! Discovery and versioned synchronization through trusted storage.

pub mod exchange;
mod rules;
mod selection;
pub mod sync;

use std::io;
use std::path::Path;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Setup {
        operation: &'static str,
        role: &'static str,
        cause: Box<Error>,
    },
    InvalidPolicy,
    UnsafePath,
    SensitiveFile,
    Reinitialized {
        token: String,
        revision: usize,
    },
    Sync(&'static str),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl Error {
    pub(crate) fn setup(self, operation: &'static str, role: &'static str) -> Self {
        Self::Setup {
            operation,
            role,
            cause: Box::new(self),
        }
    }

    pub fn diagnostic(&self) -> serde_json::Value {
        use serde_json::json;
        let mut data = json!({"error":self.code()});
        let cause = if let Self::Setup {
            operation,
            role,
            cause,
        } = self
        {
            data["operation"] = json!(operation);
            data["role"] = json!(role);
            cause.as_ref()
        } else {
            self
        };
        if let Self::Io(err) = cause {
            data["kind"] = json!(format!("{:?}", err.kind()));
            data["os_code"] = json!(err.raw_os_error());
        }
        data["next"] = json!(match self.code() {
            _ if data["role"] == "signing_key" =>
                "Stop publication. Check the private signing key, permissions and MERGESYNC_HOME. Recover the matching private state from a verified backup. Keep local edits and never reinitialize to replace a missing key.",
            "INVALID_LOCAL_AUDIT" =>
                "Preserve the private audit.json and inspect its format before further settings changes.",
            "AUDIT_WRITE_FAILED_AFTER_CHANGE" =>
                "Settings changed but local logging failed. Do not retry the change. Verify identity, signing and access status, then inspect the private audit.json and available space.",
            "PROFILE_METADATA_EXISTS" =>
                "Private profile metadata already exists. Recover the matching config.json before continuing.",
            "INVALID_IDENTITY" =>
                "Use a display name or a quoted '@git' or '@localuser' shortcut. Check the email and optional device and agent labels.",
            "GITHUB_IDENTITY_UNAVAILABLE" =>
                "Check the GitHub CLI account for github.com or choose an explicit name. No fallback identity was selected.",
            "LOCAL_IDENTITY_UNAVAILABLE" =>
                "Provide the display name and device explicitly. The current OS user or host was unavailable.",
            "PROTECTED_IDENTITY_UNSUPPORTED" =>
                "Display labels are available only on ordinary profiles.",
            "WRITE_DENIED" =>
                "Stop. A revision changes a read-only path. Preserve the edits and inspect access show on both clients. Do not retry with broader trust.",
            "ACCESS_REVIEW_REQUIRED" =>
                "Review access show and use a scoped access set preview. A general invitation or trust grant cannot convey these limits.",
            "ACCESS_CHANGED" =>
                "Recheck the current revision, key and paths, then obtain a fresh access preview.",
            "INVALID_ACCESS" =>
                "Use exact selected directory names, or file: followed by an existing selected file. Read access covers the complete archive.",
            "ALREADY_CONFIGURED" =>
                "Inspect config list and signing status. Preserve the existing identity. Never use init --force to resume a join.",
            "UNSAFE_PATH" =>
                "Check for missing roots, spelling, exclusions, file collisions, links, nested checkouts and overlapping directories. Preserve existing data.",
            "SELECTION_REQUIRED" =>
                "Obtain the exact .syncignore bytes independently. Only the standard *.tmp plus LF policy can be created automatically during join.",
            "STATE_NOT_EMPTY" =>
                "Inspect the existing private state before proceeding. Do not generate a second identity.",
            "INVALID_SIGNATURE" | "UNTRUSTED_SIGNER" =>
                "Stop. Verify the publisher and the checkpoint independently. Do not automatically change trust.",
            "IO_ERROR" if data["role"] == "archive" =>
                "Check archive access and wait for every manifest and bundle to finish copying. Inspect the local profile before retrying.",
            "INVITATION_CHANGED" | "SIGNING_CHECKPOINT_MISMATCH" | "SIGNING_ROLLBACK" =>
                "Stop. Confirm the full checkpoint with the publisher independently and wait for complete delivery.",
            "SCOPE_CHANGED" | "INVALID_POLICY" =>
                "Compare selected roots, nested policy and exact .syncignore bytes, including line endings.",
            "NOT_CONFIGURED" =>
                "Check the working directory and MERGESYNC_HOME before creating a new profile.",
            "RESTORE_REQUIRES_EMPTY_CLIENT" =>
                "Use a fresh, empty selection. Preserve existing files and client state.",
            "INVALID_INVITATION" =>
                "Use a current signed invitation and confirm its public details independently.",
            "IO_ERROR" if data["role"] == "profile" || data["role"] == "state" =>
                "Check permissions and MERGESYNC_HOME for the same persistent private directory in CLI and MCP. Inspect partial setup before retrying.",
            "IO_ERROR" =>
                "Check storage availability, directory permissions and sandbox access for this operation.",
            _ => "Review the reported error before retrying.",
        });
        data
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Setup { cause, .. } => cause.code(),
            Self::Io(_) => "IO_ERROR",
            Self::InvalidPolicy => "INVALID_POLICY",
            Self::UnsafePath => "UNSAFE_PATH",
            Self::SensitiveFile => "SENSITIVE_FILE",
            Self::Reinitialized { .. } => "REMOTE_REINITIALIZED",
            Self::Sync(code) => code,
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
    status_with_rules(project, roots, None)
}

/// Extend the bundled filters with an explicitly chosen local JSON file.
pub fn status_with_rules(
    project: &Path,
    roots: &[&str],
    extra: Option<&Path>,
) -> Result<Status, Error> {
    selected_status(project, roots, extra, false)
}

fn selected_status(
    project: &Path,
    roots: &[&str],
    extra: Option<&Path>,
    nested: bool,
) -> Result<Status, Error> {
    let project = selection::project_directory(project)?;
    let json = extra.map(selection::local_rules).transpose()?;
    let names = rules::NameRules::load(json.as_deref(), nested)?;
    let mut result = Status {
        selection: Selection::NeedsRoots,
        files: Vec::new(),
    };
    if roots.is_empty() {
        return Ok(result);
    }
    let approved = selection::approved_roots(&project, roots, &names)?;
    let Some(policy) = selection::policy(&project)? else {
        result.selection = Selection::NeedsPolicy;
        return Ok(result);
    };
    result.files = selection::discover(&project, &approved, &policy, &names)?;
    result.selection = Selection::Ready;
    Ok(result)
}
