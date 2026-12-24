//! Safe, confined filesystem loading with traversal, symlink-escape, and size guards.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::{ResourceError, ResourceResult};
use crate::identity::normalize_logical_path;

/// Default hard ceiling for a single loaded resource file (`64 MiB`).
pub const DEFAULT_MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Confined root directory enforcing canonicalization, symlink-escape prevention,
/// and per-file size limits for untrusted resource files.
#[derive(Debug, Clone)]
pub struct ConfinedAssetRoot {
    canonical_root: PathBuf,
    max_file_bytes: u64,
}

impl ConfinedAssetRoot {
    /// Opens and canonicalizes an asset root directory.
    pub fn new(root: impl AsRef<Path>, max_file_bytes: u64) -> ResourceResult<Self> {
        if max_file_bytes == 0 {
            return Err(ResourceError::InvalidConfig(
                "max_file_bytes must be > 0".to_owned(),
            ));
        }
        let canon = fs::canonicalize(root.as_ref())
            .map_err(|e| ResourceError::Io(format!("failed to canonicalize root: {e}")))?;
        if !canon.is_dir() {
            return Err(ResourceError::InvalidConfig(
                "asset root must be an existing directory".to_owned(),
            ));
        }
        Ok(Self {
            canonical_root: canon,
            max_file_bytes,
        })
    }

    /// Configured maximum allowed file size in bytes.
    pub const fn max_file_bytes(&self) -> u64 {
        self.max_file_bytes
    }

    /// Resolves a normalized logical path safely beneath the confined root.
    /// Rejects traversal segments, symlinks escaping the root, and non-regular files.
    pub fn resolve_file(&self, logical_path: &str) -> ResourceResult<PathBuf> {
        let normalized = normalize_logical_path(logical_path)?;
        let candidate = self.canonical_root.join(&normalized);
        let sym_meta = fs::symlink_metadata(&candidate)
            .map_err(|_| ResourceError::Io("resource file not found or inaccessible".to_owned()))?;
        if sym_meta.file_type().is_symlink() {
            return Err(ResourceError::UnsafePath(
                "symbolic links are forbidden inside confined asset root".to_owned(),
            ));
        }
        let canon_target = fs::canonicalize(&candidate)
            .map_err(|_| ResourceError::Io("resource file cannot be resolved".to_owned()))?;
        if !canon_target.starts_with(&self.canonical_root) {
            return Err(ResourceError::UnsafePath(
                "resolved resource path escapes confined asset root".to_owned(),
            ));
        }
        if !canon_target.is_file() {
            return Err(ResourceError::UnsafePath(
                "resource target must be a regular file".to_owned(),
            ));
        }
        Ok(canon_target)
    }

    /// Reads a confined file into memory using a strict `max_file_bytes` ceiling.
    /// Uses `Read::take(limit + 1)` so oversized files are rejected even if they grow mid-read.
    pub fn read_bounded(&self, logical_path: &str) -> ResourceResult<Vec<u8>> {
        let path = self.resolve_file(logical_path)?;
        let file = File::open(&path)
            .map_err(|_| ResourceError::Io("failed to open resource file".to_owned()))?;
        let meta = file
            .metadata()
            .map_err(|_| ResourceError::Io("failed to stat resource file".to_owned()))?;
        if meta.len() > self.max_file_bytes {
            return Err(ResourceError::FileTooLarge {
                size_bytes: meta.len(),
                max_bytes: self.max_file_bytes,
            });
        }
        let mut buf = Vec::with_capacity((meta.len() as usize).min(1024 * 1024));
        let limit = self.max_file_bytes.saturating_add(1);
        file.take(limit)
            .read_to_end(&mut buf)
            .map_err(|_| ResourceError::Io("failed reading resource bytes".to_owned()))?;
        if buf.len() as u64 > self.max_file_bytes {
            return Err(ResourceError::FileTooLarge {
                size_bytes: buf.len() as u64,
                max_bytes: self.max_file_bytes,
            });
        }
        Ok(buf)
    }

    /// Opens a confined regular file handle for incremental streaming (e.g., long-form music
    /// playback in HG Audio Engine) without loading the entire asset into memory.
    ///
    /// Enforces the exact same path-normalization, symlink-rejection, and root-confinement checks
    /// as [`Self::read_bounded`].
    pub fn open_stream(&self, logical_path: &str) -> ResourceResult<(File, u64)> {
        let path = self.resolve_file(logical_path)?;
        let file = File::open(&path)
            .map_err(|_| ResourceError::Io("failed to open resource stream".to_owned()))?;
        let meta = file
            .metadata()
            .map_err(|_| ResourceError::Io("failed to stat resource stream".to_owned()))?;
        Ok((file, meta.len()))
    }
}
