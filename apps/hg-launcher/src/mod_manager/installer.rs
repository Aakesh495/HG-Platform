use crate::database::models::{Installation, LoaderType};
use crate::mod_manager::dependencies::resolve_required_dependencies;
use crate::mod_manager::modrinth::{fetch_project_versions, ModrinthVersionFile};
use crate::network::{download_file_verified, DownloadSpec};
use crate::security::{
    is_trusted_content_url, resolve_safe_child_path, resolve_safe_relative_path, HashAlgorithm,
};
use anyhow::{anyhow, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Maximum archive entries accepted during `.mrpack` import or export.
pub const MAX_MRPACK_ENTRIES: usize = 10_000;
/// Maximum uncompressed bytes accepted for any single `.mrpack` entry (128 MiB).
pub const MAX_MRPACK_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
/// Maximum cumulative uncompressed bytes extracted during `.mrpack` import (512 MiB).
pub const MAX_MRPACK_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
/// Default maximum backup snapshots retained per directory.
pub const DEFAULT_MAX_BACKUP_SNAPSHOTS: usize = 5;
const BACKUP_FILE_PREFIX: &str = "hg-backup-";

pub async fn install_modrinth_project(
    client: &Client,
    inst: &Installation,
    project_id_or_slug: &str,
    project_type: &str,
) -> Result<Vec<String>> {
    let loader = inst.loader_type.as_str();
    let loader_opt = if project_type == "mod" && inst.loader_type.supports_mods() {
        Some(loader)
    } else {
        None
    };

    let versions = fetch_project_versions(
        client,
        project_id_or_slug,
        Some(&inst.base_version),
        loader_opt,
    )
    .await?;
    let target = versions
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("No compatible version found for {project_id_or_slug}"))?;

    let mut to_install = vec![target.clone()];
    if project_type == "mod" && inst.loader_type.supports_mods() {
        let deps =
            resolve_required_dependencies(client, &target, &inst.base_version, loader).await?;
        to_install.extend(deps);
    }

    let sub = match project_type {
        "resourcepack" => "resourcepacks",
        "shader" => "shaderpacks",
        _ => "mods",
    };
    let dest_dir = Path::new(&inst.game_dir).join(sub);
    fs::create_dir_all(&dest_dir)?;

    let mut installed_files = Vec::new();
    for ver in to_install {
        let Some(file) = select_primary_file(&ver.files) else {
            continue;
        };
        if !is_trusted_content_url(&file.url) {
            return Err(anyhow!("Untrusted download URL blocked: {}", file.url));
        }
        let dest_path = resolve_safe_child_path(&dest_dir, &file.filename)?;
        let expected_hash = file
            .sha512
            .as_ref()
            .map(|h| (h.clone(), HashAlgorithm::Sha512))
            .or_else(|| file.sha1.as_ref().map(|h| (h.clone(), HashAlgorithm::Sha1)));

        download_file_verified(
            client,
            &DownloadSpec {
                url: file.url.clone(),
                dest_path,
                expected_hash,
                expected_size: Some(file.size),
            },
            None,
            None,
        )
        .await?;
        installed_files.push(file.filename.clone());
    }

    Ok(installed_files)
}

fn select_primary_file(files: &[ModrinthVersionFile]) -> Option<&ModrinthVersionFile> {
    files.iter().find(|f| f.primary).or_else(|| files.first())
}

pub fn toggle_mod_file(file_path: &Path) -> Result<bool> {
    let path_str = file_path.to_string_lossy().to_string();
    if path_str.ends_with(".disabled") {
        let new_path = Path::new(path_str.trim_end_matches(".disabled"));
        fs::rename(file_path, new_path)?;
        Ok(true)
    } else {
        let new_path = format!("{path_str}.disabled");
        fs::rename(file_path, new_path)?;
        Ok(false)
    }
}

pub fn uninstall_mod_file(file_path: &Path) -> Result<()> {
    if file_path.is_file() {
        fs::remove_file(file_path)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModSecurityScanResult {
    pub safe: bool,
    pub warnings: Vec<String>,
}

/// Scans a mod JAR for embedded executables or suspicious Discord webhook URLs.
pub fn scan_mod_jar_security(jar_path: &Path) -> Result<ModSecurityScanResult> {
    let file = File::open(jar_path)?;
    let mut zip = ZipArchive::new(file)?;
    let mut warnings = Vec::new();

    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let entry_name = entry.name()?.into_owned();
        let name = entry_name.to_ascii_lowercase();
        if name.ends_with(".exe")
            || name.ends_with(".bat")
            || name.ends_with(".ps1")
            || name.ends_with(".vbs")
        {
            warnings.push(format!("Embedded script/executable found: {entry_name}"));
        }
        if name.ends_with(".class") || name.ends_with(".json") {
            let mut buf = Vec::new();
            if entry.size() < 2_000_000 && entry.read_to_end(&mut buf).is_ok() {
                let text = String::from_utf8_lossy(&buf);
                if text.contains("discord.com/api/webhooks")
                    || text.contains("discordapp.com/api/webhooks")
                {
                    warnings.push(format!("Discord webhook URL detected inside {entry_name}"));
                }
            }
        }
    }

    Ok(ModSecurityScanResult {
        safe: warnings.is_empty(),
        warnings,
    })
}

/// Imports a `.mrpack` modpack into the target installation directory.
pub async fn import_mrpack(
    client: &Client,
    mrpack_path: &Path,
    inst: &Installation,
) -> Result<usize> {
    let file = File::open(mrpack_path)?;
    let mut zip = ZipArchive::new(file)?;
    let index_json: serde_json::Value = {
        let mut idx = zip.by_name("modrinth.index.json")?;
        let mut s = String::new();
        idx.read_to_string(&mut s)?;
        serde_json::from_str(&s)?
    };

    let game_dir = Path::new(&inst.game_dir);
    let mut count = 0usize;

    if let Some(files) = index_json["files"].as_array() {
        for f in files {
            let Some(rel) = f["path"].as_str() else {
                continue;
            };
            let Some(dl) = f["downloads"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_str())
            else {
                continue;
            };
            if !is_trusted_content_url(dl) {
                continue;
            }
            let dest = resolve_safe_relative_path(game_dir, rel)?;
            let sha512 = f["hashes"]["sha512"].as_str().map(String::from);
            let sha1 = f["hashes"]["sha1"].as_str().map(String::from);
            let expected_hash = sha512
                .map(|h| (h, HashAlgorithm::Sha512))
                .or_else(|| sha1.map(|h| (h, HashAlgorithm::Sha1)));

            download_file_verified(
                client,
                &DownloadSpec {
                    url: dl.to_string(),
                    dest_path: dest,
                    expected_hash,
                    expected_size: f["fileSize"].as_u64(),
                },
                None,
                None,
            )
            .await?;
            count += 1;
        }
    }

    // Extract overrides/ with strict entry-count and decompression size limits (zip-bomb guard).
    if zip.len() > MAX_MRPACK_ENTRIES {
        return Err(anyhow!(
            "Modpack archive exceeds maximum entry count ({} > {MAX_MRPACK_ENTRIES})",
            zip.len()
        ));
    }
    let mut total_extracted = 0u64;
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let name = entry.name()?.into_owned();
        if let Some(rel) = name.strip_prefix("overrides/") {
            if rel.is_empty() {
                continue;
            }
            let dest = resolve_safe_relative_path(game_dir, rel)?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut bounded = entry.take(MAX_MRPACK_ENTRY_BYTES.saturating_add(1));
            let mut out = File::create(&dest)?;
            let written = std::io::copy(&mut bounded, &mut out)?;
            if written > MAX_MRPACK_ENTRY_BYTES {
                let _ = fs::remove_file(&dest);
                return Err(anyhow!(
                    "Override entry '{name}' exceeds max allowed size ({MAX_MRPACK_ENTRY_BYTES} bytes)"
                ));
            }
            total_extracted = total_extracted.saturating_add(written);
            if total_extracted > MAX_MRPACK_TOTAL_BYTES {
                let _ = fs::remove_file(&dest);
                return Err(anyhow!(
                    "Modpack overrides exceed total extraction limit ({MAX_MRPACK_TOTAL_BYTES} bytes)"
                ));
            }
            count += 1;
        }
    }

    Ok(count)
}

/// Exports an installation into a valid `.mrpack` archive atomically (`.tmp` -> rename).
///
/// Bundles `mods/`, `config/`, `resourcepacks/`, and `shaderpacks/` under `overrides/`,
/// skipping symlinks and enforcing strict entry/size caps. Never overwrites unrelated files
/// if archiving fails midway.
pub fn export_mrpack(inst: &Installation, output_path: &Path) -> Result<usize> {
    let game_dir = Path::new(&inst.game_dir);
    if !game_dir.is_dir() {
        return Err(anyhow!(
            "Installation directory does not exist: {}",
            game_dir.display()
        ));
    }
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let tmp_path = output_path.with_extension("mrpack.tmp");
    let result = (|| -> Result<usize> {
        let file = File::create(&tmp_path)?;
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        let mut deps = serde_json::Map::new();
        deps.insert("minecraft".to_owned(), json!(inst.base_version));
        if inst.loader_type != LoaderType::Vanilla {
            let key = match inst.loader_type {
                LoaderType::Fabric => "fabric-loader",
                LoaderType::Quilt => "quilt-loader",
                LoaderType::Forge => "forge",
                LoaderType::Neoforge => "neoforge",
                LoaderType::Vanilla => unreachable!(),
            };
            let ver = inst
                .loader_version
                .clone()
                .unwrap_or_else(|| "latest".to_owned());
            deps.insert(key.to_owned(), json!(ver));
        }

        let index = json!({
            "formatVersion": 1,
            "game": "minecraft",
            "versionId": format!("{}-hg-export", inst.base_version),
            "name": inst.name,
            "files": [],
            "dependencies": deps,
        });
        zip.start_file("modrinth.index.json", opts)?;
        zip.write_all(serde_json::to_string_pretty(&index)?.as_bytes())?;

        let mut exported = 0usize;
        let mut total_bytes = 0u64;
        for folder in ["mods", "config", "resourcepacks", "shaderpacks"] {
            let sub_dir = game_dir.join(folder);
            if !sub_dir.is_dir() {
                continue;
            }
            for item in WalkDir::new(&sub_dir).follow_links(false) {
                let item = item?;
                if !item.file_type().is_file() {
                    continue;
                }
                if exported >= MAX_MRPACK_ENTRIES {
                    return Err(anyhow!(
                        "Export exceeds maximum entry limit ({MAX_MRPACK_ENTRIES})"
                    ));
                }
                let meta = item.metadata()?;
                if meta.len() > MAX_MRPACK_ENTRY_BYTES {
                    return Err(anyhow!(
                        "File '{}' exceeds single-entry limit ({MAX_MRPACK_ENTRY_BYTES} bytes)",
                        item.path().display()
                    ));
                }
                total_bytes = total_bytes.saturating_add(meta.len());
                if total_bytes > MAX_MRPACK_TOTAL_BYTES {
                    return Err(anyhow!(
                        "Export exceeds total size limit ({MAX_MRPACK_TOTAL_BYTES} bytes)"
                    ));
                }
                let rel = item
                    .path()
                    .strip_prefix(game_dir)
                    .map_err(|e| anyhow!("Path strip failed: {e}"))?;
                let zip_name = format!("overrides/{}", rel.to_string_lossy().replace('\\', "/"));
                zip.start_file(zip_name, opts)?;
                let mut src = File::open(item.path())?;
                std::io::copy(&mut src, &mut zip)?;
                exported += 1;
            }
        }
        let inner = zip.finish()?;
        inner.sync_all()?;
        Ok(exported)
    })();

    match result {
        Ok(n) => {
            fs::rename(&tmp_path, output_path)?;
            Ok(n)
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp_path);
            Err(e)
        }
    }
}

/// Creates a bounded, atomically finalized ZIP backup snapshot of an installation's
/// `mods/`, `config/`, and `options.txt`, pruning only older `hg-backup-*.zip` files.
pub fn create_backup_snapshot(
    game_dir: &Path,
    backups_dir: &Path,
    label: &str,
    max_retained: usize,
) -> Result<PathBuf> {
    if !game_dir.is_dir() {
        return Err(anyhow!(
            "Cannot back up missing directory: {}",
            game_dir.display()
        ));
    }
    fs::create_dir_all(backups_dir)?;

    let safe_label: String = label
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    let safe_label = if safe_label.is_empty() {
        "snapshot".to_owned()
    } else {
        safe_label
    };
    let stamp = hg_logging::unix_millis_now();
    let final_path = backups_dir.join(format!("{BACKUP_FILE_PREFIX}{stamp}-{safe_label}.zip"));
    let tmp_path = final_path.with_extension("zip.tmp");

    let build_res = (|| -> Result<()> {
        let file = File::create(&tmp_path)?;
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let mut count = 0usize;
        let mut total_bytes = 0u64;

        let options_file = game_dir.join("options.txt");
        if options_file.is_file() {
            let mut f = File::open(&options_file)?;
            zip.start_file("options.txt", opts)?;
            total_bytes = total_bytes.saturating_add(std::io::copy(&mut f, &mut zip)?);
            count += 1;
        }

        for folder in ["mods", "config"] {
            let dir = game_dir.join(folder);
            if !dir.is_dir() {
                continue;
            }
            for item in WalkDir::new(&dir).follow_links(false) {
                let item = item?;
                if !item.file_type().is_file() {
                    continue;
                }
                if count >= MAX_MRPACK_ENTRIES {
                    return Err(anyhow!("Backup exceeds max entry limit"));
                }
                let meta = item.metadata()?;
                total_bytes = total_bytes.saturating_add(meta.len());
                if total_bytes > MAX_MRPACK_TOTAL_BYTES {
                    return Err(anyhow!("Backup exceeds max size limit"));
                }
                let rel = item
                    .path()
                    .strip_prefix(game_dir)
                    .map_err(|e| anyhow!("Path strip failed: {e}"))?;
                let zip_name = rel.to_string_lossy().replace('\\', "/");
                zip.start_file(zip_name, opts)?;
                let mut src = File::open(item.path())?;
                std::io::copy(&mut src, &mut zip)?;
                count += 1;
            }
        }
        let inner = zip.finish()?;
        inner.sync_all()?;
        Ok(())
    })();

    if let Err(e) = build_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    fs::rename(&tmp_path, &final_path)?;

    // Prune ONLY older `hg-backup-*.zip` files beyond `max_retained`.
    let keep = max_retained.max(1);
    let mut existing: Vec<(String, PathBuf)> = fs::read_dir(backups_dir)?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(BACKUP_FILE_PREFIX) && name.ends_with(".zip") {
                Some((name, e.path()))
            } else {
                None
            }
        })
        .collect();
    existing.sort_by(|a, b| a.0.cmp(&b.0));
    while existing.len() > keep {
        let (_, old_path) = existing.remove(0);
        let _ = fs::remove_file(old_path);
    }

    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::models::{GcType, PerformanceMode};

    fn test_installation(game_dir: &Path) -> Installation {
        Installation {
            id: "test-1".to_owned(),
            name: "Test Pack".to_owned(),
            version_id: "fabric-loader-0.16.0-1.21.1".to_owned(),
            base_version: "1.21.1".to_owned(),
            loader_type: LoaderType::Fabric,
            loader_version: Some("0.16.0".to_owned()),
            game_dir: game_dir.to_string_lossy().into_owned(),
            java_path: None,
            memory_mb: 4096,
            gc_type: GcType::G1GC,
            jvm_preset: None,
            jvm_args: String::new(),
            resolution_width: 1280,
            resolution_height: 720,
            performance_mode: PerformanceMode::Balanced,
            icon: String::new(),
            last_played_at: None,
            created_at: 0,
            is_installed: true,
            integrity_status: "verified".to_owned(),
        }
    }

    #[test]
    fn mrpack_export_and_import_roundtrip_preserves_overrides() {
        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();
        let out_dir = tempfile::tempdir().unwrap();

        fs::create_dir_all(src_dir.path().join("mods")).unwrap();
        fs::create_dir_all(src_dir.path().join("config")).unwrap();
        fs::write(src_dir.path().join("mods/example.jar"), b"JAR_DATA").unwrap();
        fs::write(src_dir.path().join("config/settings.toml"), b"fps=60").unwrap();

        let src_inst = test_installation(src_dir.path());
        let mrpack_path = out_dir.path().join("pack.mrpack");
        let exported = export_mrpack(&src_inst, &mrpack_path).unwrap();
        assert_eq!(exported, 2);
        assert!(mrpack_path.is_file());

        // Import back into isolated destination.
        let dst_inst = test_installation(dst_dir.path());
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let client = Client::new();
        let imported = rt
            .block_on(import_mrpack(&client, &mrpack_path, &dst_inst))
            .unwrap();
        assert_eq!(imported, 2);
        assert_eq!(
            fs::read(dst_dir.path().join("mods/example.jar")).unwrap(),
            b"JAR_DATA"
        );
        assert_eq!(
            fs::read(dst_dir.path().join("config/settings.toml")).unwrap(),
            b"fps=60"
        );
    }

    #[test]
    fn backup_snapshot_is_atomic_and_prunes_only_old_hg_backups() {
        let game = tempfile::tempdir().unwrap();
        let backups = tempfile::tempdir().unwrap();
        fs::create_dir_all(game.path().join("mods")).unwrap();
        fs::write(game.path().join("mods/a.jar"), b"123").unwrap();
        fs::write(game.path().join("options.txt"), b"fov:90").unwrap();
        // Unrelated file must never be pruned.
        let unrelated = backups.path().join("keep-me.txt");
        fs::write(&unrelated, b"user").unwrap();

        for i in 0..3 {
            let path =
                create_backup_snapshot(game.path(), backups.path(), &format!("r{i}"), 2).unwrap();
            assert!(path.is_file());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(unrelated.is_file());
        let remaining_backups = fs::read_dir(backups.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.starts_with(BACKUP_FILE_PREFIX) && n.ends_with(".zip")
            })
            .count();
        assert_eq!(remaining_backups, 2);
    }
}
