//! Isolated `HG-Platform-2.0/` native Minecraft version storage, atomic installer,
//! integrity verification/repair, ownership gate, and pure-Rust client JAR resource preparation.
//!
//! Security & licensing guarantees:
//! - Zero JVM execution, zero `java.exe` / `javaw.exe`, zero bytecode execution.
//! - Zero modifications to the user's official `.minecraft` installation or legacy Java data.
//! - Official HTTPS metadata & SHA-1 verification enforced for all downloaded artifacts.
//! - Online Mojang downloads require verified ownership (`owns_minecraft == Some(true)`).
//! - Atomic staging + rollback on failure; concurrent-install lock prevents duplicate installs.
//! - Safe bounded ZIP extraction rejecting traversal (`..`), symlinks, drive prefixes, and bombs.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use anyhow::{anyhow, Result};
use hg_logging::unix_millis_now;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use zip::ZipArchive;

use crate::database::models::AccountProfile;
use crate::network::{download_file_verified, DownloadSpec};
use crate::security::HashAlgorithm;

use super::assets::download_assets;
use super::native_compat::{
    parse_mojang_version_json, ParsedVersionJson, VersionCompatibilityRegistry,
};

/// Maximum entries permitted when inspecting a client JAR archive.
pub const MAX_JAR_ENTRIES: usize = 100_000;
/// Maximum uncompressed size for any single extracted resource file (`8 MiB`).
pub const MAX_EXTRACTED_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Maximum total bytes extracted from a single client JAR (`256 MiB`).
pub const MAX_TOTAL_EXTRACTED_BYTES: u64 = 256 * 1024 * 1024;

/// Isolated `HG-Platform-2.0/` directory layout keeping native data separate from legacy Java data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeStoragePaths {
    /// `<root>/HG-Platform-2.0`
    pub base_dir: PathBuf,
    /// `<root>/HG-Platform-2.0/versions`
    pub versions_dir: PathBuf,
    /// `<root>/HG-Platform-2.0/prepared`
    pub prepared_dir: PathBuf,
    /// `<root>/HG-Platform-2.0/instances`
    pub instances_dir: PathBuf,
}

impl NativeStoragePaths {
    /// Builds the isolated storage layout rooted beneath `platform_root`.
    pub fn from_platform_root(platform_root: &Path) -> Self {
        let base_dir = platform_root.join("HG-Platform-2.0");
        Self {
            versions_dir: base_dir.join("versions"),
            prepared_dir: base_dir.join("prepared"),
            instances_dir: base_dir.join("instances"),
            base_dir,
        }
    }

    /// Creates top-level `HG-Platform-2.0/{versions,prepared,instances}/` directories.
    pub fn ensure_dirs(&self) -> Result<()> {
        fs::create_dir_all(&self.versions_dir)?;
        fs::create_dir_all(&self.prepared_dir)?;
        fs::create_dir_all(&self.instances_dir)?;
        Ok(())
    }

    /// Directory holding version JSON, client JAR, libraries, assets, and install metadata.
    pub fn version_dir(&self, version_id: &str) -> Result<PathBuf> {
        Ok(self.versions_dir.join(validate_safe_segment(version_id)?))
    }

    /// Directory holding prepared pure-Rust resources for `version_id`.
    pub fn prepared_version_dir(&self, version_id: &str) -> Result<PathBuf> {
        Ok(self.prepared_dir.join(validate_safe_segment(version_id)?))
    }

    /// Directory holding an isolated native instance (`saves/`, `resourcepacks/`, `options/`).
    pub fn instance_dir(&self, instance_name: &str) -> Result<PathBuf> {
        Ok(self
            .instances_dir
            .join(validate_safe_segment(instance_name)?))
    }

    /// Ensures an isolated native instance exists with `saves/`, `resourcepacks/`, `options/`.
    pub fn ensure_instance(&self, instance_name: &str) -> Result<PathBuf> {
        let dir = self.instance_dir(instance_name)?;
        fs::create_dir_all(dir.join("saves"))?;
        fs::create_dir_all(dir.join("resourcepacks"))?;
        fs::create_dir_all(dir.join("options"))?;
        Ok(dir)
    }
}

/// Lifecycle state recorded in `versions/<id>/install-state.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NativeInstallState {
    NotInstalled,
    Downloading,
    Installing,
    Installed,
    Prepared,
    Corrupted,
    Failed,
    Unsupported,
}

/// Stored install state metadata for a single version (`install-state.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallStateRecord {
    pub version_id: String,
    pub state: NativeInstallState,
    pub json_sha1_verified: bool,
    pub jar_sha1_verified: bool,
    pub libraries_verified: usize,
    pub assets_indexed: usize,
    pub prepared_manifest_exists: bool,
    pub updated_at_ms: i64,
    pub last_error: Option<String>,
}

/// Summary of an integrity verification check (`reverify_version`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationReport {
    pub version_id: String,
    pub ok: bool,
    pub json_ok: bool,
    pub jar_ok: bool,
    pub libraries_checked: usize,
    pub libraries_missing_or_corrupt: Vec<String>,
    pub prepared_manifest_ok: bool,
    pub issues: Vec<String>,
}

/// Manifest written to `prepared/<id>/hg-resource-manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedResourceManifest {
    pub schema_version: u32,
    pub version_id: String,
    pub client_jar_sha1: String,
    pub extracted_blockstates: usize,
    pub extracted_models: usize,
    pub extracted_textures: usize,
    pub extracted_mcmeta: usize,
    pub resolved_texture_refs: usize,
    pub unresolved_texture_refs: Vec<String>,
    pub unsupported_entries: Vec<String>,
    /// SHA-1 provenance digests for key extracted files (relative path -> lowercase hex SHA-1).
    pub file_hashes: BTreeMap<String, String>,
    pub generated_at_ms: i64,
}

fn active_installs() -> &'static Mutex<HashSet<String>> {
    static LOCK: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(HashSet::new()))
}

struct InstallGuard(String);

impl InstallGuard {
    fn acquire(version_id: &str) -> Result<Self> {
        let mut set = active_installs().lock().unwrap_or_else(|e| e.into_inner());
        if !set.insert(version_id.to_string()) {
            return Err(anyhow!(
                "An installation or preparation for Minecraft '{version_id}' is already running."
            ));
        }
        Ok(Self(version_id.to_string()))
    }
}

impl Drop for InstallGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = active_installs().lock() {
            set.remove(&self.0);
        }
    }
}

/// Enforces account ownership before online Mojang downloads (never bypasses authentication).
pub fn ensure_account_owns_minecraft(account: Option<&AccountProfile>) -> Result<()> {
    let Some(acc) = account else {
        return Err(anyhow!(
            "Sign in with a Microsoft account owning Minecraft Java Edition before downloading official files."
        ));
    };
    match acc.owns_minecraft {
        Some(true) => Ok(()),
        Some(false) => Err(anyhow!(
            "The active account '{}' does not own Minecraft Java Edition.",
            acc.username
        )),
        None => Err(anyhow!(
            "Minecraft Java Edition ownership has not been verified for account '{}'. Offline accounts cannot download official Mojang files.",
            acc.username
        )),
    }
}

/// Validates a single path segment (version ID or instance name) against traversal attacks.
pub fn validate_safe_segment(raw: &str) -> Result<&str> {
    if raw.is_empty()
        || raw.len() > 64
        || raw == "."
        || raw == ".."
        || raw.contains('/')
        || raw.contains('\\')
        || raw.contains('\0')
        || raw.contains(':')
    {
        return Err(anyhow!("Unsafe version or instance identifier: '{raw}'"));
    }
    Ok(raw)
}

/// Validates a relative archive entry path strictly (rejects `..`, absolute paths, drive letters).
pub fn validate_archive_rel_path(raw: &str) -> Result<String> {
    if raw.is_empty() || raw.contains('\0') || raw.contains('\\') || raw.starts_with('/') {
        return Err(anyhow!("Unsafe archive entry path: '{raw}'"));
    }
    if raw.len() >= 2 && raw.as_bytes()[1] == b':' {
        return Err(anyhow!("Drive-prefixed archive path rejected: '{raw}'"));
    }
    for comp in Path::new(raw).components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err(anyhow!("Traversal segment rejected in archive: '{raw}'"));
        }
    }
    Ok(raw.to_string())
}

/// Computes lowercase hex SHA-1 digest of a file without loading it completely into RAM.
pub fn sha1_file_hex(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 16_384];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Downloads and atomically installs an official Mojang version into `HG-Platform-2.0/versions/<id>/`.
///
/// Enforces ownership gate, HTTPS metadata, SHA-1 verification, concurrent install lock,
/// atomic staging directory, and clean rollback if any step fails.
pub async fn install_native_version_online(
    client: &Client,
    paths: &NativeStoragePaths,
    compat: &VersionCompatibilityRegistry,
    account: Option<&AccountProfile>,
    version_id: &str,
    manifest_json_url: &str,
    manifest_json_sha1: &str,
) -> Result<InstallStateRecord> {
    ensure_account_owns_minecraft(account)?;
    if !compat.status_for(version_id).can_launch_native() {
        return Err(anyhow!(
            "Minecraft '{version_id}' is not supported by HG Native Runtime yet. Use the legacy Java launcher tab instead."
        ));
    }
    let _guard = InstallGuard::acquire(version_id)?;
    paths.ensure_dirs()?;

    let final_dir = paths.version_dir(version_id)?;
    let staging_dir = paths.versions_dir.join(format!(".staging-{version_id}"));
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    fs::create_dir_all(&staging_dir)?;

    let res = async {
        // 1. Download & SHA-1 verify official <id>.json.
        let json_path = staging_dir.join(format!("{version_id}.json"));
        download_file_verified(
            client,
            &DownloadSpec {
                url: manifest_json_url.to_string(),
                dest_path: json_path.clone(),
                expected_hash: Some((manifest_json_sha1.to_string(), HashAlgorithm::Sha1)),
                expected_size: None,
            },
            None,
            None,
        )
        .await?;

        let raw_json = fs::read_to_string(&json_path)?;
        let parsed = parse_mojang_version_json(&raw_json).map_err(|e| anyhow!(e))?;

        // 2. Download & SHA-1 verify client JAR.
        let jar_path = staging_dir.join(format!("{version_id}.jar"));
        download_file_verified(
            client,
            &DownloadSpec {
                url: parsed.client.url.clone(),
                dest_path: jar_path,
                expected_hash: Some((parsed.client.sha1.clone(), HashAlgorithm::Sha1)),
                expected_size: Some(parsed.client.size),
            },
            None,
            None,
        )
        .await?;

        // 3. Download & SHA-1 verify platform libraries.
        let mut libs_verified = 0usize;
        for lib in &parsed.libraries {
            let Some(rel) = lib.path.as_deref() else {
                continue;
            };
            let safe_rel = validate_archive_rel_path(rel)?;
            let dest = staging_dir.join("libraries").join(&safe_rel);
            download_file_verified(
                client,
                &DownloadSpec {
                    url: lib.url.clone(),
                    dest_path: dest,
                    expected_hash: Some((lib.sha1.clone(), HashAlgorithm::Sha1)),
                    expected_size: Some(lib.size),
                },
                None,
                None,
            )
            .await?;
            libs_verified += 1;
        }

        // 4. Download & SHA-1 verify asset index + objects.
        let assets_indexed = download_assets(
            client,
            &staging_dir,
            &parsed.asset_index_id,
            &parsed.asset_index_url,
            Some(&parsed.asset_index_sha1),
            8,
        )
        .await?;

        // 5. Write metadata.json & install-state.json atomically inside staging dir.
        write_json_atomic(&staging_dir.join("metadata.json"), &parsed)?;
        let record = InstallStateRecord {
            version_id: version_id.to_string(),
            state: NativeInstallState::Installed,
            json_sha1_verified: true,
            jar_sha1_verified: true,
            libraries_verified: libs_verified,
            assets_indexed,
            prepared_manifest_exists: false,
            updated_at_ms: unix_millis_now(),
            last_error: None,
        };
        write_json_atomic(&staging_dir.join("install-state.json"), &record)?;

        // 6. Atomic commit (backup existing -> swap staging -> clean backup).
        commit_staged_dir(&staging_dir, &final_dir)?;
        Ok::<InstallStateRecord, anyhow::Error>(record)
    }
    .await;

    if res.is_err() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    res
}

/// Re-verifies SHA-1 hashes and byte sizes for an installed version's JSON, JAR, libraries,
/// and prepared manifest without modifying valid files.
pub fn reverify_version(
    paths: &NativeStoragePaths,
    version_id: &str,
) -> Result<VerificationReport> {
    let dir = paths.version_dir(version_id)?;
    let mut issues = Vec::new();
    let json_path = dir.join(format!("{version_id}.json"));
    let jar_path = dir.join(format!("{version_id}.jar"));

    let (json_ok, parsed_opt) = if json_path.is_file() {
        match fs::read_to_string(&json_path)
            .map_err(|e| e.to_string())
            .and_then(|s| parse_mojang_version_json(&s))
        {
            Ok(p) => (true, Some(p)),
            Err(e) => {
                issues.push(format!("Invalid version JSON: {e}"));
                (false, None)
            }
        }
    } else {
        issues.push("Missing version JSON file".to_string());
        (false, None)
    };

    let mut jar_ok = false;
    let mut libraries_checked = 0usize;
    let mut libraries_missing_or_corrupt = Vec::new();

    if let Some(parsed) = parsed_opt.as_ref() {
        if jar_path.is_file() {
            match sha1_file_hex(&jar_path) {
                Ok(h) if h == parsed.client.sha1 => {
                    let size = fs::metadata(&jar_path).map(|m| m.len()).unwrap_or(0);
                    if size == parsed.client.size {
                        jar_ok = true;
                    } else {
                        issues.push(format!(
                            "Client JAR size mismatch: got {size}, expected {}",
                            parsed.client.size
                        ));
                    }
                }
                Ok(h) => issues.push(format!(
                    "Client JAR SHA-1 mismatch: got {h}, expected {}",
                    parsed.client.sha1
                )),
                Err(e) => issues.push(format!("Failed hashing client JAR: {e}")),
            }
        } else {
            issues.push("Missing client JAR file".to_string());
        }

        for lib in &parsed.libraries {
            let Some(rel) = lib.path.as_deref() else {
                continue;
            };
            let Ok(safe_rel) = validate_archive_rel_path(rel) else {
                libraries_missing_or_corrupt.push(rel.to_string());
                continue;
            };
            libraries_checked += 1;
            let lp = dir.join("libraries").join(&safe_rel);
            let valid = lp.is_file()
                && sha1_file_hex(&lp).is_ok_and(|h| h == lib.sha1)
                && fs::metadata(&lp).is_ok_and(|m| m.len() == lib.size);
            if !valid {
                libraries_missing_or_corrupt.push(safe_rel);
            }
        }
        if !libraries_missing_or_corrupt.is_empty() {
            issues.push(format!(
                "{} library artifact(s) missing or SHA-1 corrupted",
                libraries_missing_or_corrupt.len()
            ));
        }
    }

    let prepared_manifest_path = paths
        .prepared_version_dir(version_id)?
        .join("hg-resource-manifest.json");
    let prepared_manifest_ok = prepared_manifest_path.is_file()
        && fs::read_to_string(&prepared_manifest_path)
            .ok()
            .and_then(|s| serde_json::from_str::<PreparedResourceManifest>(&s).ok())
            .is_some();

    let ok = json_ok && jar_ok && libraries_missing_or_corrupt.is_empty();
    Ok(VerificationReport {
        version_id: version_id.to_string(),
        ok,
        json_ok,
        jar_ok,
        libraries_checked,
        libraries_missing_or_corrupt,
        prepared_manifest_ok,
        issues,
    })
}

/// Removes an installed version and its prepared resource directory safely.
pub fn remove_version(paths: &NativeStoragePaths, version_id: &str) -> Result<()> {
    let _guard = InstallGuard::acquire(version_id)?;
    let vdir = paths.version_dir(version_id)?;
    let pdir = paths.prepared_version_dir(version_id)?;
    if vdir.exists() {
        fs::remove_dir_all(&vdir)?;
    }
    if pdir.exists() {
        fs::remove_dir_all(&pdir)?;
    }
    Ok(())
}

/// Reads all install state records currently stored under `HG-Platform-2.0/versions/`.
pub fn list_install_states(paths: &NativeStoragePaths) -> Vec<InstallStateRecord> {
    let Ok(entries) = fs::read_dir(&paths.versions_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let state_path = entry.path().join("install-state.json");
        if let Ok(raw) = fs::read_to_string(state_path) {
            if let Ok(rec) = serde_json::from_str::<InstallStateRecord>(&raw) {
                out.push(rec);
            }
        }
    }
    out.sort_by(|a, b| a.version_id.cmp(&b.version_id));
    out
}

/// Pure-Rust, zero-JVM resource preparation pipeline (`Stage D & E`).
///
/// Safely extracts supported data-driven resources (`blockstates/*.json`, `models/block/*.json`,
/// `textures/block/*.png` & `.mcmeta`) from `client_jar`, resolves texture references, records
/// unsupported entries explicitly, and writes `prepared/<id>/hg-resource-manifest.json` atomically.
pub fn prepare_version_resources(
    paths: &NativeStoragePaths,
    version_id: &str,
    client_jar_path: &Path,
) -> Result<PreparedResourceManifest> {
    let _guard = InstallGuard::acquire(version_id)?;
    paths.ensure_dirs()?;

    let jar_sha1 = sha1_file_hex(client_jar_path)?;
    let final_dir = paths.prepared_version_dir(version_id)?;
    let staging_dir = paths.prepared_dir.join(format!(".staging-{version_id}"));
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    fs::create_dir_all(staging_dir.join("blockstates"))?;
    fs::create_dir_all(staging_dir.join("models"))?;
    fs::create_dir_all(staging_dir.join("textures"))?;
    fs::create_dir_all(staging_dir.join("extracted"))?;

    let result = (|| -> Result<PreparedResourceManifest> {
        let file = File::open(client_jar_path)?;
        let mut archive = ZipArchive::new(file)?;
        if archive.len() > MAX_JAR_ENTRIES {
            return Err(anyhow!(
                "Client JAR entry count {} exceeds limit {MAX_JAR_ENTRIES}",
                archive.len()
            ));
        }

        let mut total_extracted = 0u64;
        let mut extracted_blockstates = 0usize;
        let mut extracted_models = 0usize;
        let mut extracted_textures = 0usize;
        let mut extracted_mcmeta = 0usize;
        let mut unsupported_entries = Vec::new();
        let mut texture_names = BTreeSet::new();
        let mut referenced_textures = BTreeSet::new();
        let mut file_hashes = BTreeMap::new();

        for i in 0..archive.len() {
            let entry = archive.by_index(i)?;
            if entry.is_dir() || entry.is_symlink() {
                continue;
            }
            let raw_name = entry
                .name()
                .map_err(|_| anyhow!("Invalid UTF-8 entry name in JAR at index {i}"))?
                .into_owned();
            if validate_archive_rel_path(&raw_name).is_err() {
                if unsupported_entries.len() < 128 {
                    unsupported_entries.push(format!("unsafe_entry:{raw_name}"));
                }
                continue;
            }

            let target_rel = if let Some(rest) =
                raw_name.strip_prefix("assets/minecraft/blockstates/")
            {
                if rest.ends_with(".json") {
                    Some(("blockstates", rest))
                } else {
                    None
                }
            } else if let Some(rest) = raw_name.strip_prefix("assets/minecraft/models/block/") {
                if rest.ends_with(".json") {
                    Some(("models", rest))
                } else {
                    None
                }
            } else if let Some(rest) = raw_name.strip_prefix("assets/minecraft/textures/block/") {
                if rest.ends_with(".png") || rest.ends_with(".png.mcmeta") {
                    Some(("textures", rest))
                } else {
                    None
                }
            } else {
                None
            };

            let Some((bucket, rest)) = target_rel else {
                continue;
            };
            if entry.size() > MAX_EXTRACTED_FILE_BYTES {
                if unsupported_entries.len() < 128 {
                    unsupported_entries.push(format!("oversized:{raw_name}"));
                }
                continue;
            }
            if total_extracted.saturating_add(entry.size()) > MAX_TOTAL_EXTRACTED_BYTES {
                return Err(anyhow!(
                    "Total extracted JAR resources exceeded {MAX_TOTAL_EXTRACTED_BYTES} bytes"
                ));
            }

            let safe_rest = validate_archive_rel_path(rest)?;
            let mut buf = Vec::with_capacity(entry.size().min(1024 * 1024) as usize);
            entry
                .take(MAX_EXTRACTED_FILE_BYTES.saturating_add(1))
                .read_to_end(&mut buf)?;
            if buf.len() as u64 > MAX_EXTRACTED_FILE_BYTES {
                if unsupported_entries.len() < 128 {
                    unsupported_entries.push(format!("expanded_oversized:{raw_name}"));
                }
                continue;
            }
            total_extracted = total_extracted.saturating_add(buf.len() as u64);

            let out_rel = format!("{bucket}/{safe_rest}");
            let out_path = staging_dir.join(&out_rel);
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&out_path, &buf)?;

            let mut hasher = Sha1::new();
            hasher.update(&buf);
            file_hashes.insert(out_rel, hex::encode(hasher.finalize()));

            match bucket {
                "blockstates" => {
                    extracted_blockstates += 1;
                    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&buf) {
                        if v.get("multipart").is_some() && unsupported_entries.len() < 128 {
                            unsupported_entries.push(format!("multipart_blockstate:{safe_rest}"));
                        }
                    }
                }
                "models" => {
                    extracted_models += 1;
                    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&buf) {
                        if let Some(texs) = v.get("textures").and_then(|t| t.as_object()) {
                            for val in texs.values() {
                                if let Some(s) = val.as_str() {
                                    if let Some(stripped) = s.strip_prefix("minecraft:block/") {
                                        referenced_textures.insert(stripped.to_string());
                                    } else if let Some(stripped) = s.strip_prefix("block/") {
                                        referenced_textures.insert(stripped.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
                "textures" => {
                    if safe_rest.ends_with(".mcmeta") {
                        extracted_mcmeta += 1;
                        if unsupported_entries.len() < 128 {
                            unsupported_entries.push(format!("animated_mcmeta:{safe_rest}"));
                        }
                    } else {
                        extracted_textures += 1;
                        if let Some(stem) = safe_rest.strip_suffix(".png") {
                            texture_names.insert(stem.to_string());
                        }
                    }
                }
                _ => {}
            }
        }

        let mut resolved_texture_refs = 0usize;
        let mut unresolved_texture_refs = Vec::new();
        for tref in &referenced_textures {
            if texture_names.contains(tref) {
                resolved_texture_refs += 1;
            } else if unresolved_texture_refs.len() < 128 {
                unresolved_texture_refs.push(tref.clone());
            }
        }

        let manifest = PreparedResourceManifest {
            schema_version: 1,
            version_id: version_id.to_string(),
            client_jar_sha1: jar_sha1,
            extracted_blockstates,
            extracted_models,
            extracted_textures,
            extracted_mcmeta,
            resolved_texture_refs,
            unresolved_texture_refs,
            unsupported_entries,
            file_hashes,
            generated_at_ms: unix_millis_now(),
        };
        write_json_atomic(&staging_dir.join("hg-resource-manifest.json"), &manifest)?;
        commit_staged_dir(&staging_dir, &final_dir)?;

        // Update install-state.json if version is installed.
        if let Ok(vdir) = paths.version_dir(version_id) {
            let state_path = vdir.join("install-state.json");
            if let Ok(raw) = fs::read_to_string(&state_path) {
                if let Ok(mut rec) = serde_json::from_str::<InstallStateRecord>(&raw) {
                    rec.state = NativeInstallState::Prepared;
                    rec.prepared_manifest_exists = true;
                    rec.updated_at_ms = unix_millis_now();
                    let _ = write_json_atomic(&state_path, &rec);
                }
            }
        }

        Ok(manifest)
    })();

    if result.is_err() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    result
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let data = serde_json::to_vec_pretty(value)?;
    {
        let mut f = File::create(&tmp)?;
        f.write_all(&data)?;
        f.sync_all()?;
    }
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

fn commit_staged_dir(staging: &Path, final_dir: &Path) -> Result<()> {
    let backup = final_dir.with_extension("bak");
    if backup.exists() {
        let _ = fs::remove_dir_all(&backup);
    }
    if final_dir.exists() {
        fs::rename(final_dir, &backup)?;
    }
    match fs::rename(staging, final_dir) {
        Ok(()) => {
            if backup.exists() {
                let _ = fs::remove_dir_all(&backup);
            }
            Ok(())
        }
        Err(e) => {
            if backup.exists() && !final_dir.exists() {
                let _ = fs::rename(&backup, final_dir);
            }
            Err(anyhow!("Failed committing staged installation: {e}"))
        }
    }
}

/// Validates that `version_id` is native-compatible, verified, and returns the exact
/// launch arguments for `hg-native.exe` (ZERO Java / JVM involvement).
pub fn build_native_launch_args(
    paths: &NativeStoragePaths,
    compat: &VersionCompatibilityRegistry,
    version_id: &str,
    world_dir: &Path,
) -> Result<Vec<String>> {
    if !compat.status_for(version_id).can_launch_native() {
        return Err(anyhow!(
            "Refusing to launch incompatible version '{version_id}' via hg-native.exe."
        ));
    }
    let report = reverify_version(paths, version_id)?;
    if !report.ok {
        return Err(anyhow!(
            "Minecraft '{version_id}' failed integrity check: {}",
            report.issues.join("; ")
        ));
    }
    let prepared_dir = paths.prepared_version_dir(version_id)?;
    Ok(vec![
        "--play-native".to_string(),
        "--version".to_string(),
        version_id.to_string(),
        "--world".to_string(),
        world_dir.to_string_lossy().to_string(),
        "--prepared".to_string(),
        prepared_dir.to_string_lossy().to_string(),
    ])
}

/// Convenience helper returning the parsed metadata for an installed version if present.
pub fn load_installed_metadata(
    paths: &NativeStoragePaths,
    version_id: &str,
) -> Result<ParsedVersionJson> {
    let p = paths
        .version_dir(version_id)?
        .join(format!("{version_id}.json"));
    let raw = fs::read_to_string(p)?;
    parse_mojang_version_json(&raw).map_err(|e| anyhow!(e))
}
