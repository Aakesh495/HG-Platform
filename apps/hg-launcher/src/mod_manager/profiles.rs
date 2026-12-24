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

/// Applies a mod profile with fail-safe pre-switch backup semantics.
///
/// When `backups_dir` is `Some(dir)`, a verified snapshot is created **before** touching any mod
/// file. If backup creation fails, the switch is aborted immediately with an error and `mods_dir`
/// remains untouched.
pub fn apply_mod_profile_with_backup(
    game_dir: &Path,
    mods_dir: &Path,
    backups_dir: Option<(&Path, &str)>,
    entries: &[ModProfileEntry],
) -> Result<(usize, Option<std::path::PathBuf>)> {
    let backup_path = if let Some((bdir, label)) = backups_dir {
        let p = crate::mod_manager::installer::create_backup_snapshot(
            game_dir,
            bdir,
            label,
            crate::mod_manager::installer::DEFAULT_MAX_BACKUP_SNAPSHOTS,
        )
        .map_err(|e| anyhow!("Pre-switch backup failed (profile switch aborted): {e}"))?;
        Some(p)
    } else {
        None
    };
    let changed = apply_mod_profile_entries(mods_dir, entries)?;
    Ok((changed, backup_path))
}

/// Safely imports a local `.jar` mod file into `mods_dir`.
///
/// Validates extension, safe leaf filename, archive integrity (no zip-slip/symlinks/corruption),
/// size bounds, and refuses to overwrite an existing file silently.
pub fn import_local_mod_jar(src_jar: &Path, mods_dir: &Path) -> Result<std::path::PathBuf> {
    let file_name = src_jar
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("Invalid mod file path"))?;
    validate_jar_leaf_name(file_name)?;
    if !src_jar.is_file() {
        return Err(anyhow!("Source JAR file not found: {}", src_jar.display()));
    }
    crate::security::verify_zip_integrity(src_jar, MAX_MRPACK_ENTRIES, MAX_MRPACK_TOTAL_BYTES)?;

    fs::create_dir_all(mods_dir)?;
    let dest = mods_dir.join(file_name);
    if dest.exists() || mods_dir.join(format!("{file_name}.disabled")).exists() {
        return Err(anyhow!(
            "A mod named '{file_name}' already exists in this instance"
        ));
    }
    fs::copy(src_jar, &dest)?;
    Ok(dest)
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

        db.rename_mod_profile("mp-1", "Performance Copy").unwrap();
        assert_eq!(
            db.list_mod_profiles("inst-1").unwrap()[0].name,
            "Performance Copy"
        );
        let cloned = ModProfile {
            id: "mp-2".to_owned(),
            installation_id: "inst-1".to_owned(),
            name: "Performance Copy (Clone)".to_owned(),
            created_at: 2,
            updated_at: 2,
        };
        db.save_mod_profile_with_entries(&cloned, &db.get_mod_profile_entries("mp-1").unwrap())
            .unwrap();
        assert_eq!(db.list_mod_profiles("inst-1").unwrap().len(), 2);

        db.delete_mod_profile("mp-1").unwrap();
        db.delete_mod_profile("mp-2").unwrap();
        assert!(db.list_mod_profiles("inst-1").unwrap().is_empty());
    }

    #[test]
    fn import_local_mod_jar_validates_archive_and_prevents_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("mods");
        let good = dir.path().join("example.jar");
        {
            let f = fs::File::create(&good).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("fabric.mod.json", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(br#"{"id":"example"}"#).unwrap();
            zw.finish().unwrap();
        }
        let copied = import_local_mod_jar(&good, &mods).unwrap();
        assert!(copied.is_file());
        // Duplicate import rejected (no silent overwrite).
        assert!(import_local_mod_jar(&good, &mods).is_err());

        // Corrupt non-zip `.jar` rejected.
        let bad = dir.path().join("corrupt.jar");
        fs::write(&bad, b"not-a-jar").unwrap();
        assert!(import_local_mod_jar(&bad, &mods).is_err());
        assert!(!mods.join("corrupt.jar").exists());
    }

    #[test]
    fn apply_mod_profile_with_backup_aborts_on_backup_failure_and_previews_without_mutating() {
        let dir = tempfile::tempdir().unwrap();
        let game_dir = dir.path().join("game");
        let mods = game_dir.join("mods");
        fs::create_dir_all(&mods).unwrap();
        let write_jar = |name: &str, body: &[u8]| {
            let f = fs::File::create(mods.join(name)).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("fabric.mod.json", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(body).unwrap();
            zw.finish().unwrap();
        };
        write_jar("api.jar", br#"{"id":"api","version":"1.0.0","depends":{}}"#);
        write_jar(
            "app.jar",
            br#"{"id":"app","version":"1.0.0","depends":{"api":">=1.0.0"}}"#,
        );

        let entries = vec![
            ModProfileEntry {
                file_name: "api.jar".to_owned(),
                enabled: false,
            },
            ModProfileEntry {
                file_name: "app.jar".to_owned(),
                enabled: true,
            },
        ];

        // Preview flags missing `api` WITHOUT disabling `api.jar` on disk.
        let preview = crate::mod_manager::dependencies::scan_local_mod_dependencies_for_profile(
            &mods, &entries,
        );
        assert_eq!(preview.report.missing_dependencies.len(), 1);
        assert!(mods.join("api.jar").is_file());
        assert!(!mods.join("api.jar.disabled").exists());

        // Passing a missing game dir forces backup failure; switch MUST abort cleanly.
        let missing_game = dir.path().join("nonexistent-game");
        let bdir = dir.path().join("backups");
        let err = apply_mod_profile_with_backup(
            &missing_game,
            &mods,
            Some((&bdir, "pre-test")),
            &entries,
        );
        assert!(err.is_err());
        assert!(mods.join("api.jar").is_file());
        assert!(!mods.join("api.jar.disabled").exists());
    }
}
