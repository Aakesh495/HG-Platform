//! Safe `.hgmod` archive validation, path confinement, and zip-bomb defenses.
//!
//! Enforces:
//! - Strict relative path validation (no traversal, leading slash, drive letters, NUL, ADS `:`).
//! - Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`).
//! - Trailing dots and spaces rejected on path segments.
//! - Symlink and Windows reparse-point rejection (`FILE_ATTRIBUTE_REPARSE_POINT = 0x0400`).
//! - Duplicate & case-insensitive archive entry collision detection.
//! - Checked arithmetic for compressed, per-entry, and total uncompressed limits.
//! - Compression-ratio zip-bomb rejection for entries larger than `64 KiB`.
//! - SHA-256 content digest computation and verification.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::config::ModEngineConfig;
use crate::error::{ModError, ModResult};

/// Minimum uncompressed entry size before enforcing compression-ratio limits (`64 KiB`).
pub const COMPRESSION_RATIO_THRESHOLD_BYTES: u64 = 64 * 1024;
/// Standard filename of the manifest inside every `.hgmod` package or directory.
pub const MANIFEST_FILENAME: &str = "hgmod.json";

/// Windows reserved DOS device names (case-insensitive, with or without extension).
const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Validates and normalizes an untrusted package-relative logical path.
///
/// Always returns forward-slash separated segments with no empty, `.`, or `..` segments.
pub fn validate_relative_package_path(raw: &str) -> ModResult<String> {
    if raw.is_empty() || raw.len() > 260 {
        return Err(ModError::UnsafePath(
            "package path must be 1..=260 bytes".to_owned(),
        ));
    }
    if raw.contains('\0') {
        return Err(ModError::UnsafePath(
            "package path must not contain NUL bytes".to_owned(),
        ));
    }
    let normalized_sep = raw.replace('\\', "/");
    if normalized_sep.starts_with('/') || normalized_sep.contains(':') {
        return Err(ModError::UnsafePath(format!(
            "absolute path, drive prefix, or alternate data stream rejected: '{raw}'"
        )));
    }
    let mut parts = Vec::new();
    for seg in normalized_sep.split('/') {
        if seg.is_empty() {
            continue;
        }
        if seg == "." || seg == ".." {
            return Err(ModError::UnsafePath(format!(
                "path traversal or dot segment rejected: '{raw}'"
            )));
        }
        if seg.ends_with('.') || seg.ends_with(' ') {
            return Err(ModError::UnsafePath(format!(
                "trailing dot or space rejected on Windows-safe path: '{raw}'"
            )));
        }
        if seg.chars().any(char::is_control) {
            return Err(ModError::UnsafePath(format!(
                "control character rejected in path: '{raw}'"
            )));
        }
        let stem = seg.split('.').next().unwrap_or(seg).to_ascii_uppercase();
        if WINDOWS_RESERVED_NAMES.contains(&stem.as_str()) {
            return Err(ModError::UnsafePath(format!(
                "Windows reserved device name rejected: '{seg}'"
            )));
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err(ModError::UnsafePath(format!(
            "package path resolved to empty: '{raw}'"
        )));
    }
    Ok(parts.join("/"))
}

/// Checks whether a filesystem path is a symlink or (on Windows) a reparse point.
pub fn is_symlink_or_reparse_point(path: &Path) -> ModResult<bool> {
    let meta = fs::symlink_metadata(path).map_err(|source| ModError::Io {
        context: "symlink_metadata",
        path: path.to_path_buf(),
        source,
    })?;
    if meta.file_type().is_symlink() {
        return Ok(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Confines a validated relative path strictly beneath `canonical_root`, rejecting symlinks,
/// reparse points, and canonical escapes on every existing ancestor.
pub fn resolve_confined_path(
    canonical_root: &Path,
    logical_rel: &str,
    must_exist: bool,
) -> ModResult<PathBuf> {
    let norm = validate_relative_package_path(logical_rel)?;
    let mut current = canonical_root.to_path_buf();
    let segments: Vec<&str> = norm.split('/').collect();
    for (idx, seg) in segments.iter().enumerate() {
        current.push(seg);
        let is_last = idx + 1 == segments.len();
        if current.exists() || fs::symlink_metadata(&current).is_ok() {
            if is_symlink_or_reparse_point(&current)? {
                return Err(ModError::UnsafePath(format!(
                    "symlink or reparse point forbidden in confined path: '{norm}'"
                )));
            }
            let canon = fs::canonicalize(&current).map_err(|source| ModError::Io {
                context: "canonicalize",
                path: current.clone(),
                source,
            })?;
            if !canon.starts_with(canonical_root) {
                return Err(ModError::UnsafePath(format!(
                    "resolved path escapes confined root: '{norm}'"
                )));
            }
        } else if must_exist && is_last {
            return Err(ModError::UnsafePath(format!(
                "confined path does not exist: '{norm}'"
            )));
        }
    }
    Ok(current)
}

/// Computes lowercase hex SHA-256 digest of a byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Verifies `bytes` against an expected lowercase/case-insensitive SHA-256 hex digest.
pub fn verify_sha256(file: &str, bytes: &[u8], expected_hex: &str) -> ModResult<()> {
    let actual = sha256_hex(bytes);
    if !actual.eq_ignore_ascii_case(expected_hex) {
        return Err(ModError::IntegrityMismatch {
            file: file.to_owned(),
            expected: expected_hex.to_ascii_lowercase(),
            actual,
        });
    }
    Ok(())
}

/// Summary of a validated archive before or after extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedArchiveSummary {
    /// Total file entries inspected.
    pub file_count: usize,
    /// Total uncompressed bytes actually read and verified.
    pub total_uncompressed_bytes: u64,
    /// SHA-256 digest of the entire `.hgmod` archive file.
    pub archive_sha256: String,
    /// Per-file SHA-256 digests keyed by normalized relative path.
    pub file_digests: BTreeMap<String, String>,
}

/// Safely reads and validates all files in a `.hgmod` ZIP archive into memory (bounded by
/// `cfg` limits) **without** writing to disk.
///
/// Rejects symlinks, traversal, Windows reserved names, duplicate or case-colliding entries,
/// decompression bombs, oversized archives/entries, and checked-arithmetic overflows.
pub fn read_and_validate_archive(
    archive_path: &Path,
    cfg: &ModEngineConfig,
) -> ModResult<(VerifiedArchiveSummary, BTreeMap<String, Vec<u8>>)> {
    if is_symlink_or_reparse_point(archive_path)? {
        return Err(ModError::ArchiveSecurity(
            "package archive itself must not be a symlink or reparse point".to_owned(),
        ));
    }
    let meta = fs::metadata(archive_path).map_err(|source| ModError::Io {
        context: "stat archive",
        path: archive_path.to_path_buf(),
        source,
    })?;
    if !meta.is_file() {
        return Err(ModError::ArchiveSecurity(
            "package path must be a regular file".to_owned(),
        ));
    }
    if meta.len() > cfg.max_package_bytes {
        return Err(ModError::ArchiveSecurity(format!(
            "archive compressed size {} exceeds limit {}",
            meta.len(),
            cfg.max_package_bytes
        )));
    }

    let mut archive_bytes = Vec::with_capacity((meta.len() as usize).min(1024 * 1024));
    File::open(archive_path)
        .map_err(|source| ModError::Io {
            context: "open archive",
            path: archive_path.to_path_buf(),
            source,
        })?
        .take(cfg.max_package_bytes.saturating_add(1))
        .read_to_end(&mut archive_bytes)
        .map_err(|source| ModError::Io {
            context: "read archive",
            path: archive_path.to_path_buf(),
            source,
        })?;
    if archive_bytes.len() as u64 > cfg.max_package_bytes {
        return Err(ModError::ArchiveSecurity(
            "archive grew past max_package_bytes while reading".to_owned(),
        ));
    }
    let archive_sha256 = sha256_hex(&archive_bytes);

    let cursor = std::io::Cursor::new(archive_bytes);
    let mut zip = ZipArchive::new(cursor)
        .map_err(|e| ModError::ArchiveSecurity(format!("malformed ZIP archive: {e}")))?;

    if zip.len() > cfg.max_archive_entries {
        return Err(ModError::ArchiveSecurity(format!(
            "archive entry count {} exceeds limit {}",
            zip.len(),
            cfg.max_archive_entries
        )));
    }

    let mut seen_lower = BTreeSet::new();
    let mut file_digests = BTreeMap::new();
    let mut contents = BTreeMap::new();
    let mut total_bytes: u64 = 0;

    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| ModError::ArchiveSecurity(format!("corrupt archive entry {i}: {e}")))?;

        if entry.is_symlink() {
            return Err(ModError::ArchiveSecurity(format!(
                "symlink entry forbidden at index {i}"
            )));
        }

        // Cross-check both `enclosed_name` and our strict Windows-safe validator.
        if entry.enclosed_name().is_none() {
            return Err(ModError::UnsafePath(format!(
                "zip-slip path rejected at entry {i}"
            )));
        }
        let raw_name = entry
            .name()
            .map(|n| n.into_owned())
            .map_err(|e| ModError::ArchiveSecurity(format!("invalid entry name at {i}: {e}")))?;

        if entry.is_dir() {
            // Skip pure root directory entries, validate non-empty directory paths.
            let trimmed = raw_name.trim_matches(['/', '\\']);
            if !trimmed.is_empty() {
                let norm_dir = validate_relative_package_path(trimmed)?;
                let key = format!("dir:{}", norm_dir.to_ascii_lowercase());
                if !seen_lower.insert(key) {
                    return Err(ModError::ArchiveSecurity(format!(
                        "duplicate or case-colliding directory entry '{norm_dir}'"
                    )));
                }
            }
            continue;
        }

        let norm = validate_relative_package_path(&raw_name)?;
        let lower_key = norm.to_ascii_lowercase();
        if !seen_lower.insert(lower_key) {
            return Err(ModError::ArchiveSecurity(format!(
                "duplicate or case-colliding file entry '{norm}'"
            )));
        }

        // Don't trust declared size alone, but fast-fail obvious bombs early.
        let declared_size = entry.size();
        if declared_size > cfg.max_entry_bytes {
            return Err(ModError::ArchiveSecurity(format!(
                "entry '{norm}' declared size {declared_size} exceeds limit {}",
                cfg.max_entry_bytes
            )));
        }

        let remaining = cfg
            .max_uncompressed_bytes
            .checked_sub(total_bytes)
            .ok_or_else(|| ModError::ArchiveSecurity("archive total size overflow".to_owned()))?;
        let read_cap = remaining.min(cfg.max_entry_bytes);
        let compressed_size = entry.compressed_size();

        let mut data = Vec::with_capacity((declared_size as usize).min(256 * 1024));
        (&mut entry)
            .take(read_cap.saturating_add(1))
            .read_to_end(&mut data)
            .map_err(|e| {
                ModError::ArchiveSecurity(format!("failed decompressing entry '{norm}': {e}"))
            })?;

        let actual_size = data.len() as u64;
        if actual_size > cfg.max_entry_bytes {
            return Err(ModError::ArchiveSecurity(format!(
                "entry '{norm}' uncompressed size exceeds limit {}",
                cfg.max_entry_bytes
            )));
        }
        total_bytes = total_bytes
            .checked_add(actual_size)
            .filter(|&sum| sum <= cfg.max_uncompressed_bytes)
            .ok_or_else(|| {
                ModError::ArchiveSecurity(format!(
                    "archive uncompressed total exceeds limit {}",
                    cfg.max_uncompressed_bytes
                ))
            })?;

        // Zip-bomb compression ratio check for entries > 64 KiB.
        if actual_size > COMPRESSION_RATIO_THRESHOLD_BYTES {
            let denom = compressed_size.max(1);
            let ratio = actual_size / denom;
            if ratio > cfg.max_compression_ratio {
                return Err(ModError::ArchiveSecurity(format!(
                    "entry '{norm}' compression ratio {ratio}:1 exceeds limit {}:1",
                    cfg.max_compression_ratio
                )));
            }
        }

        file_digests.insert(norm.clone(), sha256_hex(&data));
        contents.insert(norm, data);
    }

    let summary = VerifiedArchiveSummary {
        file_count: contents.len(),
        total_uncompressed_bytes: total_bytes,
        archive_sha256,
        file_digests,
    };
    Ok((summary, contents))
}

/// Writes verified files atomically beneath a staging directory, then swaps into `target_dir`.
///
/// If anything fails before swap completion, cleans up staging and preserves any prior
/// `target_dir` intact.
pub fn write_files_atomically(
    target_dir: &Path,
    files: &BTreeMap<String, Vec<u8>>,
) -> ModResult<()> {
    let parent = target_dir.parent().ok_or_else(|| {
        ModError::UnsafePath("target install directory has no parent directory".to_owned())
    })?;
    fs::create_dir_all(parent).map_err(|source| ModError::Io {
        context: "create mods parent",
        path: parent.to_path_buf(),
        source,
    })?;
    if is_symlink_or_reparse_point(parent)? {
        return Err(ModError::UnsafePath(
            "mods parent directory must not be a symlink or reparse point".to_owned(),
        ));
    }
    let canon_parent = fs::canonicalize(parent).map_err(|source| ModError::Io {
        context: "canonicalize mods parent",
        path: parent.to_path_buf(),
        source,
    })?;
    let name = target_dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| ModError::UnsafePath("invalid target directory name".to_owned()))?;
    let _ = validate_relative_package_path(name)?;

    let staging = canon_parent.join(format!(".{name}.hgmod-staging"));
    let backup = canon_parent.join(format!(".{name}.hgmod-backup"));

    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    fs::create_dir_all(&staging).map_err(|source| ModError::Io {
        context: "create staging dir",
        path: staging.clone(),
        source,
    })?;
    let canon_staging = fs::canonicalize(&staging).map_err(|source| ModError::Io {
        context: "canonicalize staging dir",
        path: staging.clone(),
        source,
    })?;

    let write_res: ModResult<()> = (|| {
        for (rel, bytes) in files {
            let dest = resolve_confined_path(&canon_staging, rel, false)?;
            if let Some(dir) = dest.parent() {
                fs::create_dir_all(dir).map_err(|source| ModError::Io {
                    context: "create asset parent",
                    path: dir.to_path_buf(),
                    source,
                })?;
            }
            fs::write(&dest, bytes).map_err(|source| ModError::Io {
                context: "write staged file",
                path: dest,
                source,
            })?;
        }
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_dir_all(&canon_staging);
        return Err(err);
    }

    let final_target = canon_parent.join(name);
    let had_existing = final_target.exists();
    if had_existing {
        if is_symlink_or_reparse_point(&final_target)? {
            let _ = fs::remove_dir_all(&canon_staging);
            return Err(ModError::UnsafePath(
                "existing mod target is a symlink or reparse point".to_owned(),
            ));
        }
        if backup.exists() {
            let _ = fs::remove_dir_all(&backup);
        }
        fs::rename(&final_target, &backup).map_err(|source| {
            let _ = fs::remove_dir_all(&canon_staging);
            ModError::Io {
                context: "backup existing mod dir",
                path: final_target.clone(),
                source,
            }
        })?;
    }

    if let Err(source) = fs::rename(&canon_staging, &final_target) {
        if had_existing {
            let _ = fs::rename(&backup, &final_target);
        }
        let _ = fs::remove_dir_all(&canon_staging);
        return Err(ModError::Io {
            context: "swap staged mod dir",
            path: final_target,
            source,
        });
    }

    if had_existing {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(())
}
