use crate::database::models::SkinEntry;
use crate::database::LauncherDatabase;
use crate::security::{compute_file_hash, sanitize_file_name, HashAlgorithm};
use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chrono::Utc;
use image::{DynamicImage, GenericImageView, ImageFormat, Rgba, RgbaImage};
use reqwest::Client;
use serde::Deserialize;
use std::fs;
use std::io::Cursor;
use std::path::Path;
use uuid::Uuid;

pub const DEFAULT_SKIN_ID: &str = "default-steve";
pub const DEFAULT_SKIN_BYTES: &[u8] = include_bytes!("../../../../assets/default-skin.png");
pub const HATTODI_SKIN_PAGE_URL: &str =
    "https://www.minecraftskins.com/skin/22048191/hattodi-latest";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacySkinMetaFile {
    selected_skin_id: Option<String>,
    #[serde(default)]
    skins: Vec<LegacySkinMetaItem>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacySkinMetaItem {
    id: String,
    name: String,
    model: Option<String>,
    format: Option<String>,
    file_name: String,
    source_url: Option<String>,
    legacy_converted: Option<bool>,
}

pub fn ensure_default_skin(db: &LauncherDatabase, data_dir: &Path) -> Result<()> {
    let skins_root = data_dir.join("skins");
    let skins_dir = skins_root.join("imported");
    fs::create_dir_all(&skins_dir)?;
    let default_path = skins_dir.join("default-steve.png");
    if !default_path.is_file() {
        fs::write(&default_path, DEFAULT_SKIN_BYTES)?;
    }
    let sha256 = compute_file_hash(&default_path, HashAlgorithm::Sha256)?;
    let now = Utc::now().timestamp_millis();
    let existing = db.list_skins(true)?;

    if !existing.iter().any(|s| s.id == DEFAULT_SKIN_ID) {
        let entry = SkinEntry {
            id: DEFAULT_SKIN_ID.to_string(),
            name: "Default".to_string(),
            model: "classic".to_string(),
            format: "64x64".to_string(),
            file_path: default_path.to_string_lossy().to_string(),
            sha256,
            source: "builtin".to_string(),
            source_url: None,
            legacy_converted: false,
            category: "General".to_string(),
            creator: Some("Mojang".to_string()),
            remote_id: None,
            remote_provider: None,
            file_size: DEFAULT_SKIN_BYTES.len() as u64,
            is_favorite: false,
            last_used_at: Some(now),
            deleted_at: None,
            thumb_path: None,
            is_active: db.get_active_skin_id().is_none(),
            created_at: now,
            updated_at: now,
        };
        db.upsert_skin(&entry)?;
        if db.get_active_skin_id().is_none() {
            db.set_active_skin_id(DEFAULT_SKIN_ID)?;
        }
    }

    // Migrate legacy Electron `skins/imported/metadata.json` and stray PNGs in `skins/` or `skins/imported/`
    let mut known_paths: std::collections::HashSet<String> = existing
        .iter()
        .map(|s| s.file_path.to_ascii_lowercase())
        .collect();
    known_paths.insert(default_path.to_string_lossy().to_ascii_lowercase());

    let meta_path = skins_dir.join("metadata.json");
    if meta_path.is_file() {
        if let Ok(raw) = fs::read_to_string(&meta_path) {
            if let Ok(meta) = serde_json::from_str::<LegacySkinMetaFile>(&raw) {
                for item in meta.skins {
                    let candidate = if skins_dir.join(&item.file_name).is_file() {
                        skins_dir.join(&item.file_name)
                    } else if skins_root.join(&item.file_name).is_file() {
                        skins_root.join(&item.file_name)
                    } else {
                        continue;
                    };
                    let key = candidate.to_string_lossy().to_ascii_lowercase();
                    if !known_paths.insert(key) {
                        continue;
                    }
                    let file_size = fs::metadata(&candidate).map(|m| m.len()).unwrap_or(0);
                    let sha =
                        compute_file_hash(&candidate, HashAlgorithm::Sha256).unwrap_or_default();
                    let entry = SkinEntry {
                        id: item.id.clone(),
                        name: item.name,
                        model: item.model.unwrap_or_else(|| "classic".to_string()),
                        format: item.format.unwrap_or_else(|| "64x64".to_string()),
                        file_path: candidate.to_string_lossy().to_string(),
                        sha256: sha,
                        source: "imported".to_string(),
                        source_url: item.source_url,
                        legacy_converted: item.legacy_converted.unwrap_or(false),
                        category: "General".to_string(),
                        creator: None,
                        remote_id: None,
                        remote_provider: None,
                        file_size,
                        is_favorite: false,
                        last_used_at: Some(now),
                        deleted_at: None,
                        thumb_path: None,
                        is_active: meta.selected_skin_id.as_deref() == Some(item.id.as_str()),
                        created_at: now,
                        updated_at: now,
                    };
                    let _ = db.upsert_skin(&entry);
                }
                if let Some(sel) = meta.selected_skin_id {
                    if db.get_active_skin_id().as_deref() == Some(DEFAULT_SKIN_ID)
                        || db.get_active_skin_id().is_none()
                    {
                        let _ = db.set_active_skin_id(&sel);
                    }
                }
            }
        }
    }

    // Also pick up any unindexed .png files in `skins/` or `skins/imported/`
    for dir in [&skins_root, &skins_dir] {
        if let Ok(entries) = fs::read_dir(dir) {
            for e in entries.filter_map(Result::ok) {
                let p = e.path();
                if !p.is_file() {
                    continue;
                }
                if p.extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("png"))
                    != Some(true)
                {
                    continue;
                }
                let key = p.to_string_lossy().to_ascii_lowercase();
                if !known_paths.insert(key) {
                    continue;
                }
                if let Ok(raw) = fs::read(&p) {
                    if let Ok((_norm, model, fmt, legacy)) = normalize_skin_png(&raw) {
                        let name = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Imported Skin")
                            .to_string();
                        let sha = compute_file_hash(&p, HashAlgorithm::Sha256).unwrap_or_default();
                        let entry = SkinEntry {
                            id: Uuid::new_v4().to_string(),
                            name,
                            model,
                            format: fmt,
                            file_path: p.to_string_lossy().to_string(),
                            sha256: sha,
                            source: "imported".to_string(),
                            source_url: None,
                            legacy_converted: legacy,
                            category: "General".to_string(),
                            creator: None,
                            remote_id: None,
                            remote_provider: None,
                            file_size: raw.len() as u64,
                            is_favorite: false,
                            last_used_at: None,
                            deleted_at: None,
                            thumb_path: None,
                            is_active: false,
                            created_at: now,
                            updated_at: now,
                        };
                        let _ = db.upsert_skin(&entry);
                    }
                }
            }
        }
    }

    Ok(())
}

/// Validates PNG bytes, converts 64x32 legacy skins to 64x64, and auto-detects classic vs slim.
pub fn normalize_skin_png(raw_bytes: &[u8]) -> Result<(Vec<u8>, String, String, bool)> {
    if raw_bytes.len() > 1024 * 1024 {
        return Err(anyhow!("Skin PNG exceeds 1 MB limit"));
    }
    let img = image::load_from_memory_with_format(raw_bytes, ImageFormat::Png)
        .map_err(|e| anyhow!("Invalid PNG skin file: {e}"))?;
    let (w, h) = img.dimensions();
    let (rgba, legacy_converted) = match (w, h) {
        (64, 64) => (img.to_rgba8(), false),
        (64, 32) => (convert_64x32_to_64x64(&img.to_rgba8()), true),
        _ => {
            return Err(anyhow!(
                "Unsupported skin dimensions {}x{} (must be 64x64 or 64x32)",
                w,
                h
            ))
        }
    };

    let model = detect_skin_model(&rgba);
    let mut out_bytes = Vec::new();
    DynamicImage::ImageRgba8(rgba).write_to(&mut Cursor::new(&mut out_bytes), ImageFormat::Png)?;
    Ok((out_bytes, model, "64x64".to_string(), legacy_converted))
}

fn detect_skin_model(img: &RgbaImage) -> String {
    let mut transparent = 0usize;
    let mut total = 0usize;
    for y in 20..32 {
        for x in 54..56 {
            total += 1;
            if img.get_pixel(x, y)[3] == 0 {
                transparent += 1;
            }
        }
    }
    if transparent == total {
        "slim".to_string()
    } else {
        "classic".to_string()
    }
}

fn convert_64x32_to_64x64(src: &RgbaImage) -> RgbaImage {
    let mut dst = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
    for y in 0..32 {
        for x in 0..64 {
            dst.put_pixel(x, y, *src.get_pixel(x, y));
        }
    }
    copy_rect(src, &mut dst, 0, 16, 16, 48, 16, 16);
    copy_rect(src, &mut dst, 40, 16, 32, 48, 16, 16);
    dst
}

#[allow(clippy::too_many_arguments)]
fn copy_rect(
    src: &RgbaImage,
    dst: &mut RgbaImage,
    sx: u32,
    sy: u32,
    dx: u32,
    dy: u32,
    w: u32,
    h: u32,
) {
    for y in 0..h {
        for x in 0..w {
            if sx + x < src.width()
                && sy + y < src.height()
                && dx + x < dst.width()
                && dy + y < dst.height()
            {
                dst.put_pixel(dx + x, dy + y, *src.get_pixel(sx + x, sy + y));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn import_skin_from_bytes(
    db: &LauncherDatabase,
    data_dir: &Path,
    raw_bytes: &[u8],
    name: &str,
    model_override: Option<&str>,
    category: &str,
    source: &str,
    source_url: Option<String>,
) -> Result<SkinEntry> {
    let (normalized, detected_model, format, legacy_converted) = normalize_skin_png(raw_bytes)?;
    let id = Uuid::new_v4().to_string();
    let safe = sanitize_file_name(name)?;
    let skins_dir = data_dir.join("skins").join("imported");
    fs::create_dir_all(&skins_dir)?;
    let file_path = skins_dir.join(format!("{id}-{safe}.png"));
    fs::write(&file_path, &normalized)?;

    let sha256 = compute_file_hash(&file_path, HashAlgorithm::Sha256)?;
    let now = Utc::now().timestamp_millis();
    let entry = SkinEntry {
        id,
        name: name.trim().to_string(),
        model: model_override.unwrap_or(&detected_model).to_string(),
        format,
        file_path: file_path.to_string_lossy().to_string(),
        sha256,
        source: source.to_string(),
        source_url,
        legacy_converted,
        category: category.to_string(),
        creator: None,
        remote_id: None,
        remote_provider: None,
        file_size: normalized.len() as u64,
        is_favorite: false,
        last_used_at: None,
        deleted_at: None,
        thumb_path: None,
        is_active: false,
        created_at: now,
        updated_at: now,
    };
    db.upsert_skin(&entry)?;
    Ok(entry)
}

pub fn export_skin_png(skin_file_path: &Path, dest_path: &Path) -> Result<()> {
    if !skin_file_path.is_file() {
        return Err(anyhow!("Skin file not found: {}", skin_file_path.display()));
    }
    fs::copy(skin_file_path, dest_path)?;
    Ok(())
}

pub async fn import_skin_from_url_or_username(
    client: &Client,
    db: &LauncherDatabase,
    data_dir: &Path,
    input: &str,
    is_username: bool,
) -> Result<SkinEntry> {
    if is_username {
        let profile_url = format!(
            "https://api.mojang.com/users/profiles/minecraft/{}",
            input.trim()
        );
        let p: serde_json::Value = client.get(&profile_url).send().await?.json().await?;
        let uuid = p["id"]
            .as_str()
            .ok_or_else(|| anyhow!("Mojang user '{}' not found", input.trim()))?;
        let sess_url = format!("https://sessionserver.mojang.com/session/minecraft/profile/{uuid}");
        let sess: serde_json::Value = client.get(&sess_url).send().await?.json().await?;
        let val_b64 = sess["properties"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["name"] == "textures"))
            .and_then(|x| x["value"].as_str())
            .ok_or_else(|| anyhow!("No skin texture property on Mojang profile"))?;
        let decoded = B64.decode(val_b64)?;
        let tex_json: serde_json::Value = serde_json::from_slice(&decoded)?;
        let tex_url = tex_json["textures"]["SKIN"]["url"]
            .as_str()
            .ok_or_else(|| anyhow!("No skin URL in Mojang texture payload"))?;
        let png_bytes = client.get(tex_url).send().await?.bytes().await?;
        import_skin_from_bytes(
            db,
            data_dir,
            &png_bytes,
            input.trim(),
            None,
            "General",
            "downloaded",
            Some(tex_url.to_string()),
        )
    } else {
        let parsed = url::Url::parse(input.trim())?;
        if parsed.scheme() != "https" {
            return Err(anyhow!("Only HTTPS skin URLs are allowed"));
        }
        if let Some(host) = parsed.host_str() {
            if host.eq_ignore_ascii_case("minecraftskins.com")
                || host.eq_ignore_ascii_case("www.minecraftskins.com")
            {
                return Err(anyhow!(
                    "MinecraftSkins.com blocks automated scraping (Cloudflare). Click 'Open in Browser', download the PNG, and use 'Import Local PNG'."
                ));
            }
        }
        let png_bytes = client.get(parsed.as_str()).send().await?.bytes().await?;
        let name = parsed
            .path_segments()
            .and_then(|mut s| s.next_back())
            .unwrap_or("Imported Skin")
            .trim_end_matches(".png");
        import_skin_from_bytes(
            db,
            data_dir,
            &png_bytes,
            name,
            None,
            "General",
            "downloaded",
            Some(input.trim().to_string()),
        )
    }
}
