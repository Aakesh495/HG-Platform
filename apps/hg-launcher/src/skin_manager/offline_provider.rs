use crate::database::models::{AccountProfile, Installation, LoaderType, SkinEntry};
use crate::mod_manager::{
    fetch_project_versions, install_modrinth_project, list_installed_content,
};
use crate::network::{download_file_verified, DownloadSpec};
use crate::security::{
    is_trusted_content_url, resolve_safe_child_path, sanitize_file_name, HashAlgorithm,
};
use crate::skin_manager::normalize_skin_png;
use anyhow::{anyhow, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineSkinStatus {
    pub skin_selected: bool,
    pub skin_saved: bool,
    pub offline_skin_support_installed: bool,
    pub skin_configured: bool,
    pub ready_to_launch: bool,
    pub loader_supported: bool,
    pub username: String,
    pub status_message: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OfflineSkinsConfigJson {
    selected_skin_name: String,
    default_model: String,
}

fn has_mod(inst: &Installation, mod_id_match: &str, file_substr: &str) -> bool {
    let items = list_installed_content(inst, "mod");
    items.iter().any(|m| {
        m.enabled
            && (m.mod_id.as_deref() == Some(mod_id_match)
                || m.file_name.to_ascii_lowercase().contains(file_substr))
    })
}

pub fn inspect_offline_skin_status(
    inst: Option<&Installation>,
    account: Option<&AccountProfile>,
    skin: Option<&SkinEntry>,
) -> OfflineSkinStatus {
    let username = account
        .map(|a| a.username.clone())
        .unwrap_or_else(|| "Player".to_string());

    let skin_selected = skin.is_some();
    let skin_saved = skin
        .map(|s| Path::new(&s.file_path).is_file())
        .unwrap_or(false);

    let Some(inst) = inst else {
        return OfflineSkinStatus {
            skin_selected,
            skin_saved,
            offline_skin_support_installed: false,
            skin_configured: false,
            ready_to_launch: false,
            loader_supported: false,
            username,
            status_message: "Select or create an installation first.".to_string(),
            error: Some("No installation selected".to_string()),
        };
    };

    let loader_supported = inst.loader_type == LoaderType::Fabric;
    let has_offlineskins = has_mod(inst, "offline-skins", "offlineskins")
        || has_mod(inst, "offline-skins", "offline-skins");
    let has_fabric_api = has_mod(inst, "fabric-api", "fabric-api");
    let offline_skin_support_installed = loader_supported && has_offlineskins && has_fabric_api;

    let safe_user = sanitize_file_name(&username).unwrap_or_else(|_| "Player".to_string());
    let cfg_dir = Path::new(&inst.game_dir)
        .join("config")
        .join("offlineskins");
    let skin_png_path = cfg_dir.join(format!("{safe_user}.png"));
    let cfg_json_path = cfg_dir.join("config.json");

    let skin_configured = if skin_png_path.is_file() && cfg_json_path.is_file() {
        fs::read_to_string(&cfg_json_path)
            .ok()
            .and_then(|s| serde_json::from_str::<OfflineSkinsConfigJson>(&s).ok())
            .map(|c| c.selected_skin_name == safe_user)
            .unwrap_or(false)
    } else {
        false
    };

    let ready_to_launch =
        skin_selected && skin_saved && offline_skin_support_installed && skin_configured;

    let (status_message, error) = if !loader_supported {
        (
            format!(
                "OfflineSkins supports Fabric (1.21.6–1.21.11, 26.x). Current loader is {} {}.",
                inst.loader_type.label(),
                inst.base_version
            ),
            Some("Incompatible loader for OfflineSkins".to_string()),
        )
    } else if !has_offlineskins || !has_fabric_api {
        let missing = if !has_offlineskins && !has_fabric_api {
            "OfflineSkins + Fabric API"
        } else if !has_offlineskins {
            "OfflineSkins"
        } else {
            "Fabric API"
        };
        (
            format!("Missing {missing} in mods/. Click 'Install Offline Skin Support'."),
            None,
        )
    } else if !skin_configured {
        (
            "OfflineSkins installed. Apply skin to configure config/offlineskins/.".to_string(),
            None,
        )
    } else {
        (
            format!("Ready to launch! Skin configured for offline user '{safe_user}'."),
            None,
        )
    };

    OfflineSkinStatus {
        skin_selected,
        skin_saved,
        offline_skin_support_installed,
        skin_configured,
        ready_to_launch,
        loader_supported,
        username,
        status_message,
        error,
    }
}

/// Validates the skin PNG, writes `<game_dir>/config/offlineskins/<username>.png`,
/// and writes `<game_dir>/config/offlineskins/config.json` atomically.
/// Skips PNG re-encoding when the destination already matches byte-for-byte.
pub fn apply_offline_skin_to_instance(
    inst: &Installation,
    account: &AccountProfile,
    skin: &SkinEntry,
) -> Result<()> {
    let safe_user = sanitize_file_name(&account.username)?;
    let cfg_dir = Path::new(&inst.game_dir)
        .join("config")
        .join("offlineskins");
    fs::create_dir_all(&cfg_dir)?;

    let dest_png = cfg_dir.join(format!("{safe_user}.png"));
    let cfg_path = cfg_dir.join("config.json");

    let raw = fs::read(&skin.file_path)
        .map_err(|e| anyhow!("Cannot read skin file '{}': {e}", skin.file_path))?;

    // Fast path: if config.json and dest PNG already match the source skin bytes, skip PNG decode/re-encode
    if dest_png.is_file() && cfg_path.is_file() {
        let model_hint = if skin.model == "slim" {
            "alex"
        } else {
            "steve"
        };
        let cfg_ok = fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|s| serde_json::from_str::<OfflineSkinsConfigJson>(&s).ok())
            .map(|c| c.selected_skin_name == safe_user && c.default_model == model_hint)
            .unwrap_or(false);
        let png_ok = fs::read(&dest_png).ok().map(|b| b == raw).unwrap_or(false);
        if cfg_ok && png_ok {
            return Ok(());
        }
    }

    let (normalized_png, detected_model, _fmt, _legacy) = normalize_skin_png(&raw)?;

    let effective_model = if skin.model == "slim" || skin.model == "classic" {
        skin.model.as_str()
    } else {
        detected_model.as_str()
    };
    let default_model = if effective_model == "slim" {
        "alex"
    } else {
        "steve"
    };

    fs::write(&dest_png, &normalized_png)?;

    let cfg = OfflineSkinsConfigJson {
        selected_skin_name: safe_user,
        default_model: default_model.to_string(),
    };
    let tmp_path = cfg_dir.join("config.json.tmp");
    fs::write(&tmp_path, serde_json::to_string_pretty(&cfg)?)?;
    fs::rename(&tmp_path, &cfg_path)?;

    Ok(())
}

/// Installs OfflineSkins (and Fabric API if missing) into a compatible Fabric installation.
/// Never installs incompatible Fabric JARs onto Forge, NeoForge, Quilt, or Vanilla.
pub async fn install_offline_skin_support(
    client: &Client,
    inst: &Installation,
) -> Result<Vec<String>> {
    if inst.loader_type != LoaderType::Fabric {
        return Err(anyhow!(
            "OfflineSkins only supports Fabric (1.21.6–1.21.11, 26.x). '{}' uses {} {}.",
            inst.name,
            inst.loader_type.label(),
            inst.base_version
        ));
    }

    let versions = fetch_project_versions(
        client,
        "offlineskins",
        Some(&inst.base_version),
        Some("fabric"),
    )
    .await?;
    let target = versions.into_iter().next().ok_or_else(|| {
        anyhow!(
            "No compatible OfflineSkins build found on Modrinth for Fabric {}. Supported versions: 1.21.6–1.21.11, 26.1–26.3.",
            inst.base_version
        )
    })?;

    let mods_dir = Path::new(&inst.game_dir).join("mods");
    fs::create_dir_all(&mods_dir)?;
    let mut installed = Vec::new();

    // 1. Install OfflineSkins if not already present
    if !has_mod(inst, "offline-skins", "offlineskins")
        && !has_mod(inst, "offline-skins", "offline-skins")
    {
        let file = target
            .files
            .iter()
            .find(|f| f.primary)
            .or_else(|| target.files.first())
            .ok_or_else(|| {
                anyhow!(
                    "OfflineSkins version {} has no downloadable file",
                    target.id
                )
            })?;
        if !is_trusted_content_url(&file.url) {
            return Err(anyhow!("Untrusted Modrinth URL blocked: {}", file.url));
        }
        let dest_path = resolve_safe_child_path(&mods_dir, &file.filename)?;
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
        installed.push(file.filename.clone());
    }

    // 2. Install Fabric API if not already present (required by OfflineSkins's fabric.mod.json)
    if !has_mod(inst, "fabric-api", "fabric-api") {
        let fapi_files = install_modrinth_project(client, inst, "fabric-api", "mod").await?;
        installed.extend(fapi_files);
    }

    Ok(installed)
}
