use crate::database::models::{Installation, LoaderType};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledModItem {
    pub file_name: String,
    pub file_path: String,
    pub enabled: bool,
    pub size_bytes: u64,
    pub project_type: String, // "mod" | "resourcepack" | "shader"
    pub mod_id: Option<String>,
    pub name: String,
    pub version: String,
    pub detected_loader: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityReport {
    pub installation_id: String,
    pub issues: Vec<String>,
    pub duplicate_mod_ids: Vec<String>,
    pub loader_mismatches: Vec<String>,
    pub total_mods: usize,
}

pub fn list_installed_content(inst: &Installation, project_type: &str) -> Vec<InstalledModItem> {
    let sub = match project_type {
        "resourcepack" => "resourcepacks",
        "shader" => "shaderpacks",
        _ => "mods",
    };
    let dir = Path::new(&inst.game_dir).join(sub);
    if !dir.is_dir() {
        return Vec::new();
    }

    let mut items = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let file_name = entry.file_name().to_string_lossy().to_string();
            let lower = file_name.to_ascii_lowercase();
            let (enabled, valid) = if project_type == "mod" {
                if lower.ends_with(".jar") {
                    (true, true)
                } else if lower.ends_with(".jar.disabled") {
                    (false, true)
                } else {
                    (false, false)
                }
            } else if lower.ends_with(".zip") {
                (true, true)
            } else if lower.ends_with(".zip.disabled") {
                (false, true)
            } else {
                (false, false)
            };

            if !valid {
                continue;
            }
            let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let mut item = InstalledModItem {
                file_name: file_name.clone(),
                file_path: path.to_string_lossy().to_string(),
                enabled,
                size_bytes,
                project_type: project_type.to_string(),
                mod_id: None,
                name: file_name
                    .trim_end_matches(".disabled")
                    .trim_end_matches(".jar")
                    .trim_end_matches(".zip")
                    .to_string(),
                version: "unknown".to_string(),
                detected_loader: None,
                warnings: Vec::new(),
            };

            if project_type == "mod" {
                inspect_mod_jar(&path, &mut item, inst.loader_type);
            }
            items.push(item);
        }
    }
    items.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    items
}

fn inspect_mod_jar(path: &Path, item: &mut InstalledModItem, inst_loader: LoaderType) {
    let Ok(file) = File::open(path) else {
        return;
    };
    let Ok(mut zip) = ZipArchive::new(file) else {
        item.warnings
            .push("Corrupted or unreadable JAR archive".into());
        return;
    };

    if let Ok(mut f) = zip.by_name("fabric.mod.json") {
        let mut s = String::new();
        if f.read_to_string(&mut s).is_ok() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
                item.mod_id = v["id"].as_str().map(String::from);
                if let Some(n) = v["name"].as_str() {
                    item.name = n.to_string();
                }
                if let Some(ver) = v["version"].as_str() {
                    item.version = ver.to_string();
                }
                item.detected_loader = Some("fabric".to_string());
                if !matches!(inst_loader, LoaderType::Fabric | LoaderType::Quilt) {
                    item.warnings.push(format!(
                        "Fabric mod inside a {} installation",
                        inst_loader.label()
                    ));
                }
                return;
            }
        }
    }

    if let Ok(mut f) = zip.by_name("quilt.mod.json") {
        let mut s = String::new();
        if f.read_to_string(&mut s).is_ok() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
                item.mod_id = v["quilt_loader"]["id"].as_str().map(String::from);
                if let Some(ver) = v["quilt_loader"]["version"].as_str() {
                    item.version = ver.to_string();
                }
                item.detected_loader = Some("quilt".to_string());
                if inst_loader != LoaderType::Quilt {
                    item.warnings.push(format!(
                        "Quilt mod inside a {} installation",
                        inst_loader.label()
                    ));
                }
                return;
            }
        }
    }

    if zip.by_name("META-INF/neoforge.mods.toml").is_ok() {
        item.detected_loader = Some("neoforge".to_string());
        if inst_loader != LoaderType::Neoforge {
            item.warnings.push(format!(
                "NeoForge mod inside a {} installation",
                inst_loader.label()
            ));
        }
        return;
    }

    if zip.by_name("META-INF/mods.toml").is_ok() {
        item.detected_loader = Some("forge".to_string());
        if !matches!(inst_loader, LoaderType::Forge | LoaderType::Neoforge) {
            item.warnings.push(format!(
                "Forge mod inside a {} installation",
                inst_loader.label()
            ));
        }
    }
}

pub fn scan_compatibility(inst: &Installation) -> CompatibilityReport {
    let mods = list_installed_content(inst, "mod");
    scan_compatibility_from_mods(inst, &mods)
}

pub fn scan_compatibility_from_mods(
    inst: &Installation,
    mods: &[InstalledModItem],
) -> CompatibilityReport {
    let mut id_counts: HashMap<String, usize> = HashMap::new();
    let mut loader_mismatches = Vec::new();
    let mut issues = Vec::new();

    for m in mods {
        if !m.enabled {
            continue;
        }
        if let Some(id) = &m.mod_id {
            *id_counts.entry(id.clone()).or_insert(0) += 1;
        }
        for w in &m.warnings {
            loader_mismatches.push(format!("{}: {}", m.name, w));
            issues.push(format!("{}: {}", m.name, w));
        }
    }

    let duplicate_mod_ids: Vec<String> = id_counts
        .into_iter()
        .filter_map(|(k, c)| if c > 1 { Some(k) } else { None })
        .collect();
    for dup in &duplicate_mod_ids {
        issues.push(format!("Duplicate mod ID detected: {dup}"));
    }

    CompatibilityReport {
        installation_id: inst.id.clone(),
        issues,
        duplicate_mod_ids,
        loader_mismatches,
        total_mods: mods.len(),
    }
}
