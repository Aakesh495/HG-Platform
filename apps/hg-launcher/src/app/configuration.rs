use crate::security::resolve_safe_relative_path;
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

const ALLOWED_EXTS: &[&str] = &[
    "toml",
    "json",
    "json5",
    "properties",
    "cfg",
    "txt",
    "yaml",
    "yml",
];
const MAX_CONFIG_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigFileEntry {
    pub relative_path: String,
    pub name: String,
    pub size_bytes: u64,
    pub modified_at: i64,
    pub has_backup: bool,
}

pub struct ConfigManager;

impl ConfigManager {
    fn backup_path(game_dir: &Path, relative_path: &str) -> PathBuf {
        let safe_name = relative_path.replace(['\\', '/'], "__");
        game_dir
            .join(".hg-config-backups")
            .join(format!("{safe_name}.bak"))
    }

    pub fn list_configs(game_dir: &Path) -> Result<Vec<ConfigFileEntry>> {
        let mut results = Vec::new();
        for top in ["options.txt", "optionsof.txt"] {
            let full = game_dir.join(top);
            if full.is_file() {
                let meta = fs::metadata(&full)?;
                let modified_at = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                results.push(ConfigFileEntry {
                    relative_path: top.to_string(),
                    name: top.to_string(),
                    size_bytes: meta.len(),
                    modified_at,
                    has_backup: Self::backup_path(game_dir, top).exists(),
                });
            }
        }

        let config_dir = game_dir.join("config");
        if config_dir.is_dir() {
            for entry in WalkDir::new(&config_dir).into_iter().filter_map(Result::ok) {
                if !entry.file_type().is_file() {
                    continue;
                }
                let ext = entry
                    .path()
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if !ALLOWED_EXTS.contains(&ext.as_str()) {
                    continue;
                }
                let rel = entry
                    .path()
                    .strip_prefix(game_dir)
                    .unwrap_or(entry.path())
                    .to_string_lossy()
                    .replace('\\', "/");
                let meta = entry.metadata()?;
                let modified_at = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                results.push(ConfigFileEntry {
                    name: entry.file_name().to_string_lossy().to_string(),
                    has_backup: Self::backup_path(game_dir, &rel).exists(),
                    relative_path: rel,
                    size_bytes: meta.len(),
                    modified_at,
                });
            }
        }

        results.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
        Ok(results)
    }

    pub fn read_config(game_dir: &Path, relative_path: &str) -> Result<String> {
        let full = resolve_safe_relative_path(game_dir, relative_path)?;
        if !full.is_file() {
            return Err(anyhow!("Config file not found: {relative_path}"));
        }
        let meta = fs::metadata(&full)?;
        if meta.len() > MAX_CONFIG_BYTES {
            return Err(anyhow!(
                "Config file exceeds 512 KB editor limit ({} KB)",
                meta.len() / 1024
            ));
        }
        Ok(fs::read_to_string(&full)?)
    }

    pub fn save_config(game_dir: &Path, relative_path: &str, content: &str) -> Result<bool> {
        let full = resolve_safe_relative_path(game_dir, relative_path)?;
        let mut backed_up = false;
        if full.exists() {
            let bak = Self::backup_path(game_dir, relative_path);
            if let Some(parent) = bak.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&full, &bak)?;
            backed_up = true;
        }
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = full.with_extension("tmp");
        fs::write(&tmp, content)?;
        fs::rename(&tmp, &full)?;
        Ok(backed_up)
    }

    pub fn undo_config(game_dir: &Path, relative_path: &str) -> Result<bool> {
        let full = resolve_safe_relative_path(game_dir, relative_path)?;
        let bak = Self::backup_path(game_dir, relative_path);
        if !bak.exists() {
            return Ok(false);
        }
        fs::copy(&bak, &full)?;
        Ok(true)
    }
}
