//! Named mod profiles (reversible enable/disable snapshots) and safe backup archive restoration.

use crate::mod_manager::installer::{MAX_MRPACK_ENTRIES, MAX_MRPACK_TOTAL_BYTES};
use crate::security::{extract_zip_to_staged_and_swap, SafeExtractOptions};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

/// Named set of mod enable/disable states belonging to one Minecraft installation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModProfile {
    pub id: String,
    pub installation_id: String,
    pub name: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Single mod entry stored inside a [`ModProfile`].
/// `file_name` is always the canonical **enabled** `.jar` leaf name (no `.disabled` suffix).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModProfileEntry {
    pub file_name: String,
    pub enabled: bool,
}

fn validate_jar_leaf_name(name: &str) -> Result<()> {
    if name.trim().is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.contains('\0')
        || !name.ends_with(".jar")
    {
        return Err(anyhow!("Invalid mod filename rejected: '{name}'"));
    }
    Ok(())
}

/// Captures the current enable/disable state of every `.jar` / `.jar.disabled` in `mods_dir`.
pub fn capture_mod_profile_entries(mods_dir: &Path) -> Result<Vec<ModProfileEntry>> {
    if !mods_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(mods_dir)?.filter_map(Result::ok) {
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let raw = entry.file_name().to_string_lossy().into_owned();
        if raw.ends_with(".jar") {
            out.push(ModProfileEntry {
                file_name: raw,
                enabled: true,
            });
        } else if let Some(base) = raw.strip_suffix(".disabled") {
            if base.ends_with(".jar") {
                out.push(ModProfileEntry {
                    file_name: base.to_owned(),
                    enabled: false,
                });
            }
        }
    }
    out.sort_by(|a, b| a.file_name.cmp(&b.file_name));
    Ok(out)
}

/// Applies a [`ModProfileEntry`] snapshot inside `mods_dir`, rolling back any renames if a step fails.
/// Returns the number of mod files whose enabled state changed.
pub fn apply_mod_profile_entries(mods_dir: &Path, entries: &[ModProfileEntry]) -> Result<usize> {
    if !mods_dir.is_dir() {
        return Err(anyhow!("Mods directory not found: {}", mods_dir.display()));
    }
    let mut performed: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
    for e in entries {
        validate_jar_leaf_name(&e.file_name)?;
        let enabled_path = mods_dir.join(&e.file_name);
        let disabled_path = mods_dir.join(format!("{}.disabled", e.file_name));
        let (src, dst) = if e.enabled {
            (disabled_path, enabled_path)
        } else {
            (enabled_path, disabled_path)
        };
        if src.is_file() && !dst.exists() {
            if let Err(err) = fs::rename(&src, &dst) {
                for (prev_src, prev_dst) in performed.into_iter().rev() {
                    let _ = fs::rename(&prev_dst, &prev_src);
                }
                return Err(err.into());
            }
            performed.push((src, dst));
        }
    }
    Ok(performed.len())
}

/// Restores a backup zip archive into `target_dir` using staged extraction and atomic swap.
/// Existing contents are preserved intact if validation or extraction fails.
pub fn restore_backup_archive(zip_path: &Path, target_dir: &Path) -> Result<usize> {
    if !zip_path.is_file() {
        return Err(anyhow!("Backup archive not found: {}", zip_path.display()));
    }
    extract_zip_to_staged_and_swap(
        zip_path,
        target_dir,
        SafeExtractOptions {
            max_total_bytes: MAX_MRPACK_TOTAL_BYTES,
            max_entry_count: MAX_MRPACK_ENTRIES,
            allow_overwrite: true,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::models::{BackupEntry, GcType, Installation, LoaderType, PerformanceMode};
    use crate::database::LauncherDatabase;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn captures_and_switches_mod_profiles_safely() {
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("mods");
        fs::create_dir_all(&mods).unwrap();
        fs::write(mods.join("sodium.jar"), b"s").unwrap();
        fs::write(mods.join("lithium.jar.disabled"), b"l").unwrap();
        fs::write(mods.join("notes.txt"), b"ignore").unwrap();

        let captured = capture_mod_profile_entries(&mods).unwrap();
        assert_eq!(captured.len(), 2);
        assert!(captured
            .iter()
            .any(|e| e.file_name == "sodium.jar" && e.enabled));
        assert!(captured
            .iter()
            .any(|e| e.file_name == "lithium.jar" && !e.enabled));

        let target = vec![
            ModProfileEntry {
                file_name: "sodium.jar".to_owned(),
                enabled: false,
            },
            ModProfileEntry {
                file_name: "lithium.jar".to_owned(),
                enabled: true,
            },
        ];
        assert_eq!(apply_mod_profile_entries(&mods, &target).unwrap(), 2);
        assert!(mods.join("sodium.jar.disabled").is_file());
        assert!(mods.join("lithium.jar").is_file());
        assert!(mods.join("notes.txt").is_file());

        // Traversal attempt rejected cleanly.
        assert!(apply_mod_profile_entries(
            &mods,
            &[ModProfileEntry {
                file_name: "../evil.jar".to_owned(),
                enabled: true
            }]
        )
        .is_err());
    }

    #[test]
    fn restore_backup_archive_swaps_valid_and_rejects_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("inst");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("options.txt"), b"old").unwrap();

        let bad_zip = dir.path().join("bad.zip");
        {
            let f = fs::File::create(&bad_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("../escape.txt", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"x").unwrap();
            zw.finish().unwrap();
        }
        assert!(restore_backup_archive(&bad_zip, &target).is_err());
        assert_eq!(fs::read(target.join("options.txt")).unwrap(), b"old");

        let good_zip = dir.path().join("good.zip");
        {
            let f = fs::File::create(&good_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("options.txt", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"restored").unwrap();
            zw.finish().unwrap();
        }
        assert_eq!(restore_backup_archive(&good_zip, &target).unwrap(), 1);
        assert_eq!(fs::read(target.join("options.txt")).unwrap(), b"restored");
    }

    #[test]
    fn sqlite_v5_mod_profiles_and_backup_index_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let db = LauncherDatabase::open(dir.path()).unwrap();
        let inst = Installation {
            id: "inst-1".to_owned(),
            name: "Main".to_owned(),
            version_id: "1.21.1".to_owned(),
            base_version: "1.21.1".to_owned(),
            loader_type: LoaderType::Fabric,
            loader_version: Some("0.16.0".to_owned()),
            game_dir: dir.path().to_string_lossy().into_owned(),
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
            created_at: 1,
            is_installed: true,
            integrity_status: "verified".to_owned(),
        };
        db.upsert_installation(&inst).unwrap();

        let prof = ModProfile {
            id: "mp-1".to_owned(),
            installation_id: "inst-1".to_owned(),
            name: "FPS Pack".to_owned(),
            created_at: 10,
            updated_at: 10,
        };
        let entries = vec![ModProfileEntry {
            file_name: "sodium.jar".to_owned(),
            enabled: true,
        }];
        db.save_mod_profile_with_entries(&prof, &entries).unwrap();
        assert_eq!(db.list_mod_profiles("inst-1").unwrap().len(), 1);
        assert_eq!(db.get_mod_profile_entries("mp-1").unwrap(), entries);

        db.insert_backup_entry(&BackupEntry {
            id: "b-1".to_owned(),
            kind: "instance".to_owned(),
            target_id: "inst-1".to_owned(),
            target_name: "Main".to_owned(),
            backup_path: "snap.zip".to_owned(),
            size_bytes: 123,
            created_at: 20,
            notes: Some("pre-switch".to_owned()),
        })
        .unwrap();
        assert_eq!(
            db.list_backup_entries_for_target("inst-1").unwrap().len(),
            1
        );
        db.delete_backup_entry("b-1").unwrap();
        assert!(db
            .list_backup_entries_for_target("inst-1")
            .unwrap()
            .is_empty());

        db.delete_mod_profile("mp-1").unwrap();
        assert!(db.list_mod_profiles("inst-1").unwrap().is_empty());
    }
}
