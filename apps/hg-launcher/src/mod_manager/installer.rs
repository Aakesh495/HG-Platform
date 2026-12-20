use crate::database::models::Installation;
use crate::mod_manager::dependencies::resolve_required_dependencies;
use crate::mod_manager::modrinth::{fetch_project_versions, ModrinthVersionFile};
use crate::network::{download_file_verified, DownloadSpec};
use crate::security::{
    is_trusted_content_url, resolve_safe_child_path, resolve_safe_relative_path, HashAlgorithm,
};
use anyhow::{anyhow, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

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
        let name = entry.name().to_ascii_lowercase();
        if name.ends_with(".exe")
            || name.ends_with(".bat")
            || name.ends_with(".ps1")
            || name.ends_with(".vbs")
        {
            warnings.push(format!(
                "Embedded script/executable found: {}",
                entry.name()
            ));
        }
        if name.ends_with(".class") || name.ends_with(".json") {
            let mut buf = Vec::new();
            if entry.size() < 2_000_000 && entry.read_to_end(&mut buf).is_ok() {
                let text = String::from_utf8_lossy(&buf);
                if text.contains("discord.com/api/webhooks")
                    || text.contains("discordapp.com/api/webhooks")
                {
                    warnings.push(format!(
                        "Discord webhook URL detected inside {}",
                        entry.name()
                    ));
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

    // Extract overrides/
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let name = entry.name().to_string();
        if let Some(rel) = name.strip_prefix("overrides/") {
            if rel.is_empty() {
                continue;
            }
            let dest = resolve_safe_relative_path(game_dir, rel)?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&dest)?;
            std::io::copy(&mut entry, &mut out)?;
        }
    }

    Ok(count)
}
