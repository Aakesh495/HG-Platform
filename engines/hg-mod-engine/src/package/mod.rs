//! Mod package representation, discovery, validation, installation, and removal.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::archive::{
    is_symlink_or_reparse_point, read_and_validate_archive, resolve_confined_path, sha256_hex,
    validate_relative_package_path, verify_sha256, write_files_atomically, MANIFEST_FILENAME,
};
use crate::config::ModEngineConfig;
use crate::error::{ModError, ModResult};
use crate::identity::{ModId, ModIdentity};
use crate::manifest::{ModManifest, ModRuntimeKind};

/// Validated, self-contained in-memory mod package ready for resolution and loading.
#[derive(Debug, Clone)]
pub struct ModPackage {
    /// Strictly validated manifest.
    pub manifest: ModManifest,
    /// Verified file contents keyed by normalized package-relative path.
    pub files: BTreeMap<String, Vec<u8>>,
    /// Deterministic SHA-256 digest of the package (archive digest or canonical file-tree digest).
    pub package_digest: String,
    /// Optional origin path (kept internal, never exported in redacted diagnostics).
    source_path: Option<PathBuf>,
}

impl ModPackage {
    /// Loads and strictly validates a `.hgmod` ZIP archive without extracting to disk first.
    pub fn from_archive(path: &Path, cfg: &ModEngineConfig) -> ModResult<Self> {
        let (summary, files) = read_and_validate_archive(path, cfg)?;
        let manifest_bytes = files.get(MANIFEST_FILENAME).ok_or_else(|| {
            ModError::InvalidManifest(format!("package missing required '{MANIFEST_FILENAME}'"))
        })?;
        let manifest = ModManifest::from_json_bytes(manifest_bytes)?;
        manifest.check_host_compatibility(&cfg.engine_version, &cfg.mod_api_version)?;
        verify_package_contents(&manifest, &files, cfg)?;
        Ok(Self {
            manifest,
            files,
            package_digest: summary.archive_sha256,
            source_path: Some(path.to_path_buf()),
        })
    }

    /// Loads and strictly validates an unpacked mod directory (useful for local development).
    pub fn from_directory(dir: &Path, cfg: &ModEngineConfig) -> ModResult<Self> {
        if is_symlink_or_reparse_point(dir)? {
            return Err(ModError::UnsafePath(
                "mod directory must not be a symlink or reparse point".to_owned(),
            ));
        }
        let canon_root = fs::canonicalize(dir).map_err(|source| ModError::Io {
            context: "canonicalize mod directory",
            path: dir.to_path_buf(),
            source,
        })?;
        let manifest_path = resolve_confined_path(&canon_root, MANIFEST_FILENAME, true)?;
        let manifest_bytes = read_file_bounded(&manifest_path, cfg.max_entry_bytes)?;
        let manifest = ModManifest::from_json_bytes(&manifest_bytes)?;
        manifest.check_host_compatibility(&cfg.engine_version, &cfg.mod_api_version)?;

        let mut files = BTreeMap::new();
        let mut total_bytes = manifest_bytes.len() as u64;
        files.insert(MANIFEST_FILENAME.to_owned(), manifest_bytes);

        let mut required_paths = BTreeSet::new();
        if let Some(ref wasm_rel) = manifest.entry_points.wasm_module {
            required_paths.insert(validate_relative_package_path(wasm_rel)?);
        }
        for asset in &manifest.assets {
            required_paths.insert(validate_relative_package_path(&asset.path)?);
        }
        for key in manifest.integrity.keys() {
            required_paths.insert(validate_relative_package_path(key)?);
        }

        if required_paths.len() + 1 > cfg.max_archive_entries {
            return Err(ModError::ArchiveSecurity(
                "declared directory file count exceeds max_archive_entries".to_owned(),
            ));
        }

        for rel in required_paths {
            let full = resolve_confined_path(&canon_root, &rel, true)?;
            let remaining = cfg
                .max_uncompressed_bytes
                .checked_sub(total_bytes)
                .ok_or_else(|| ModError::ArchiveSecurity("directory size overflow".to_owned()))?;
            let cap = remaining.min(cfg.max_entry_bytes);
            let data = read_file_bounded(&full, cap)?;
            total_bytes = total_bytes
                .checked_add(data.len() as u64)
                .filter(|&sum| sum <= cfg.max_uncompressed_bytes)
                .ok_or_else(|| {
                    ModError::ArchiveSecurity(
                        "directory contents exceed max_uncompressed_bytes".to_owned(),
                    )
                })?;
            files.insert(rel, data);
        }

        verify_package_contents(&manifest, &files, cfg)?;
        let digest = compute_canonical_tree_digest(&files);
        Ok(Self {
            manifest,
            files,
            package_digest: digest,
            source_path: Some(canon_root),
        })
    }

    /// Constructs a validated package directly from manifest + file bytes (for tests & builders).
    pub fn from_parts(
        manifest: ModManifest,
        mut files: BTreeMap<String, Vec<u8>>,
        cfg: &ModEngineConfig,
    ) -> ModResult<Self> {
        manifest.validate()?;
        manifest.check_host_compatibility(&cfg.engine_version, &cfg.mod_api_version)?;
        if !files.contains_key(MANIFEST_FILENAME) {
            let raw = serde_json::to_vec(&manifest)
                .map_err(|e| ModError::InvalidManifest(e.to_string()))?;
            files.insert(MANIFEST_FILENAME.to_owned(), raw);
        }
        verify_package_contents(&manifest, &files, cfg)?;
        let digest = compute_canonical_tree_digest(&files);
        Ok(Self {
            manifest,
            files,
            package_digest: digest,
            source_path: None,
        })
    }

    /// Canonical [`ModIdentity`] (`id@version`).
    pub fn identity(&self) -> ModIdentity {
        self.manifest.identity()
    }

    /// Returns the raw WASM entry-point module bytes, if this is a WASM mod.
    pub fn wasm_bytes(&self) -> Option<&[u8]> {
        let rel = self.manifest.entry_points.wasm_module.as_deref()?;
        let norm = validate_relative_package_path(rel).ok()?;
        self.files.get(&norm).map(Vec::as_slice)
    }

    /// Optional internal origin path (not for external diagnostics).
    pub fn source_path(&self) -> Option<&Path> {
        self.source_path.as_deref()
    }
}

/// Computes a deterministic SHA-256 over sorted `(path, file_sha256)` pairs.
pub fn compute_canonical_tree_digest(files: &BTreeMap<String, Vec<u8>>) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for (path, data) in files {
        hasher.update(path.as_bytes());
        hasher.update([0u8]);
        hasher.update(sha256_hex(data).as_bytes());
        hasher.update(*b"\n");
    }
    hex::encode(hasher.finalize())
}

fn read_file_bounded(path: &Path, max_bytes: u64) -> ModResult<Vec<u8>> {
    let file = File::open(path).map_err(|source| ModError::Io {
        context: "open package file",
        path: path.to_path_buf(),
        source,
    })?;
    let meta = file.metadata().map_err(|source| ModError::Io {
        context: "stat package file",
        path: path.to_path_buf(),
        source,
    })?;
    if !meta.is_file() {
        return Err(ModError::UnsafePath(
            "package entry must be a regular file".to_owned(),
        ));
    }
    if meta.len() > max_bytes {
        return Err(ModError::ArchiveSecurity(format!(
            "file size {} exceeds limit {max_bytes}",
            meta.len()
        )));
    }
    let mut buf = Vec::with_capacity((meta.len() as usize).min(256 * 1024));
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|source| ModError::Io {
            context: "read package file",
            path: path.to_path_buf(),
            source,
        })?;
    if buf.len() as u64 > max_bytes {
        return Err(ModError::ArchiveSecurity(format!(
            "file grew past limit {max_bytes} while reading"
        )));
    }
    Ok(buf)
}

fn verify_package_contents(
    manifest: &ModManifest,
    files: &BTreeMap<String, Vec<u8>>,
    cfg: &ModEngineConfig,
) -> ModResult<()> {
    // Check declared assets exist.
    for asset in &manifest.assets {
        let norm = validate_relative_package_path(&asset.path)?;
        if !files.contains_key(&norm) {
            return Err(ModError::InvalidManifest(format!(
                "declared asset missing from package: '{norm}'"
            )));
        }
    }
    // Check WASM entry point exists and respects module size cap.
    if manifest.runtime == ModRuntimeKind::Wasm {
        let rel = manifest
            .entry_points
            .wasm_module
            .as_deref()
            .ok_or_else(|| {
                ModError::InvalidManifest("missing wasmModule for wasm runtime".to_owned())
            })?;
        let norm = validate_relative_package_path(rel)?;
        let bytes = files.get(&norm).ok_or_else(|| {
            ModError::InvalidManifest(format!("declared WASM module missing: '{norm}'"))
        })?;
        if bytes.len() > cfg.max_wasm_module_bytes {
            return Err(ModError::ArchiveSecurity(format!(
                "WASM module size {} exceeds limit {}",
                bytes.len(),
                cfg.max_wasm_module_bytes
            )));
        }
    }
    // Verify every declared SHA-256 integrity entry.
    for (rel, expected_hash) in &manifest.integrity {
        let norm = validate_relative_package_path(rel)?;
        let bytes = files.get(&norm).ok_or_else(|| {
            ModError::InvalidManifest(format!("integrity entry missing from package: '{norm}'"))
        })?;
        verify_sha256(&norm, bytes, expected_hash)?;
    }
    Ok(())
}

/// Discovers and strictly validates `.hgmod` archives and unpacked mod directories under `root`.
///
/// Rejects duplicate mod IDs and enforces `cfg.max_mods`.
pub fn discover_packages(root: &Path, cfg: &ModEngineConfig) -> ModResult<Vec<ModPackage>> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    if is_symlink_or_reparse_point(root)? {
        return Err(ModError::UnsafePath(
            "mods root must not be a symlink or reparse point".to_owned(),
        ));
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(root)
        .map_err(|source| ModError::Io {
            context: "read mods root",
            path: root.to_path_buf(),
            source,
        })?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    // Deterministic discovery order.
    entries.sort();

    let mut discovered = Vec::new();
    let mut seen_ids = BTreeSet::new();

    for path in entries {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || name == "storage" || name == "config" {
            continue;
        }
        let pkg = if path.is_file() && name.to_ascii_lowercase().ends_with(".hgmod") {
            ModPackage::from_archive(&path, cfg)?
        } else if path.is_dir() && path.join(MANIFEST_FILENAME).is_file() {
            ModPackage::from_directory(&path, cfg)?
        } else {
            continue;
        };
        if discovered.len() >= cfg.max_mods {
            return Err(ModError::CapacityExceeded {
                kind: "mods",
                limit: cfg.max_mods,
            });
        }
        if !seen_ids.insert(pkg.manifest.id.clone()) {
            return Err(ModError::DuplicateMod(pkg.manifest.id));
        }
        discovered.push(pkg);
    }
    Ok(discovered)
}

/// Validates and atomically installs a `.hgmod` archive into `<install_root>/<mod_id>`.
pub fn install_archive(
    archive_path: &Path,
    install_root: &Path,
    cfg: &ModEngineConfig,
) -> ModResult<ModPackage> {
    let pkg = ModPackage::from_archive(archive_path, cfg)?;
    let target = install_root.join(pkg.manifest.id.as_str());
    write_files_atomically(&target, &pkg.files)?;
    Ok(pkg)
}

/// Safely removes an installed mod directory beneath `install_root` after confinement checks.
pub fn uninstall_mod(install_root: &Path, mod_id: &ModId) -> ModResult<bool> {
    if !install_root.exists() {
        return Ok(false);
    }
    if is_symlink_or_reparse_point(install_root)? {
        return Err(ModError::UnsafePath(
            "install_root must not be a symlink or reparse point".to_owned(),
        ));
    }
    let canon_root = fs::canonicalize(install_root).map_err(|source| ModError::Io {
        context: "canonicalize install_root",
        path: install_root.to_path_buf(),
        source,
    })?;
    let target = resolve_confined_path(&canon_root, mod_id.as_str(), false)?;
    if !target.exists() {
        return Ok(false);
    }
    fs::remove_dir_all(&target).map_err(|source| ModError::Io {
        context: "uninstall mod",
        path: target,
        source,
    })?;
    Ok(true)
}
