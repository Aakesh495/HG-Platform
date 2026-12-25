//! Deterministic tests for the Native Minecraft Version Manager, compatibility registry,
//! ownership gate, isolated storage, safe JAR resource preparation, integrity verification,
//! rollback/removal, and Zero-JVM native launch argument builder.

use std::fs::{self, File};
use std::io::Write;

use hg_launcher::database::models::{AccountProfile, AccountType};
use hg_launcher::minecraft::{
    build_native_launch_args, ensure_account_owns_minecraft, parse_mojang_version_json,
    prepare_version_resources, remove_version, reverify_version, sha1_file_hex,
    validate_archive_rel_path, validate_safe_segment, InstallStateRecord, NativeCompatStatus,
    NativeInstallState, NativeStoragePaths, VersionCompatibilityRegistry,
};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

fn sample_version_json(
    client_sha1: &str,
    client_size: u64,
    lib_sha1: &str,
    lib_size: u64,
) -> String {
    serde_json::json!({
        "id": "26.3",
        "type": "release",
        "downloads": {
            "client": {
                "url": "https://piston-data.mojang.com/v1/objects/example/client.jar",
                "sha1": client_sha1,
                "size": client_size
            }
        },
        "assetIndex": {
            "id": "26",
            "url": "https://piston-meta.mojang.com/v1/packages/example/26.json",
            "sha1": "0123456789abcdef0123456789abcdef01234567",
            "size": 12345
        },
        "libraries": [
            {
                "name": "com.example:win-lib:1.0",
                "rules": [{ "action": "allow", "os": { "name": "windows" } }],
                "downloads": {
                    "artifact": {
                        "path": "com/example/win-lib/1.0/win-lib-1.0.jar",
                        "url": "https://libraries.minecraft.net/com/example/win-lib/1.0/win-lib-1.0.jar",
                        "sha1": lib_sha1,
                        "size": lib_size
                    }
                }
            },
            {
                "name": "com.example:linux-only:1.0",
                "rules": [{ "action": "allow", "os": { "name": "linux" } }],
                "downloads": {
                    "artifact": {
                        "path": "com/example/linux-only/1.0/linux-only-1.0.jar",
                        "url": "https://libraries.minecraft.net/com/example/linux-only/1.0/linux-only-1.0.jar",
                        "sha1": lib_sha1,
                        "size": lib_size
                    }
                }
            }
        ]
    })
    .to_string()
}

fn make_account(owns: Option<bool>) -> AccountProfile {
    AccountProfile {
        id: "acc-1".into(),
        account_type: AccountType::Microsoft,
        username: "Tester".into(),
        uuid: "00000000-0000-0000-0000-000000000001".into(),
        is_active: true,
        has_valid_token: owns == Some(true),
        token_expires_at: None,
        owns_minecraft: owns,
        skin_url: None,
        preferred_java_path: None,
        preferred_memory_mb: None,
        preferred_width: None,
        preferred_height: None,
        encrypted_token_blob: None,
        created_at: 0,
        last_used_at: 0,
    }
}

fn build_synthetic_client_jar(path: &std::path::Path) {
    let file = File::create(path).unwrap();
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default();

    zip.start_file("assets/minecraft/blockstates/stone.json", opts)
        .unwrap();
    zip.write_all(br#"{"variants":{"":{"model":"minecraft:block/stone"}}}"#)
        .unwrap();

    zip.start_file("assets/minecraft/blockstates/fence.json", opts)
        .unwrap();
    zip.write_all(br#"{"multipart":[]}"#).unwrap();

    zip.start_file("assets/minecraft/models/block/stone.json", opts)
        .unwrap();
    zip.write_all(
        br#"{"textures":{"all":"minecraft:block/stone","missing":"minecraft:block/nope"}}"#,
    )
    .unwrap();

    zip.start_file("assets/minecraft/textures/block/stone.png", opts)
        .unwrap();
    zip.write_all(b"fake-png-bytes").unwrap();

    zip.start_file(
        "assets/minecraft/textures/block/water_still.png.mcmeta",
        opts,
    )
    .unwrap();
    zip.write_all(br#"{"animation":{}}"#).unwrap();

    // Malicious traversal entry must be rejected and reported, never extracted!
    zip.start_file("../escape.txt", opts).unwrap();
    zip.write_all(b"blocked").unwrap();

    zip.finish().unwrap();
}

#[test]
fn compat_registry_allows_26_3_and_blocks_incompatible_versions() {
    let reg = VersionCompatibilityRegistry::default();
    assert_eq!(reg.status_for("26.3"), NativeCompatStatus::Supported);
    assert!(reg.status_for("26.3").can_launch_native());
    assert_eq!(reg.lookup("26.3").unwrap().data_version, Some(5023));
    assert_eq!(reg.lookup("26.3").unwrap().protocol_version, Some(777));

    assert_eq!(reg.status_for("1.20.4"), NativeCompatStatus::Unsupported);
    assert!(!reg.status_for("1.20.4").can_launch_native());
    assert!(!reg.status_for("unknown").can_launch_native());
}

#[test]
fn version_json_parser_filters_platform_libs_and_rejects_http_or_bad_sha1() {
    let sha = "abcdef0123456789abcdef0123456789abcdef01";
    let parsed = parse_mojang_version_json(&sample_version_json(sha, 42, sha, 10)).unwrap();
    assert_eq!(parsed.id, "26.3");
    assert_eq!(parsed.libraries.len(), 1); // linux-only filtered out!

    let bad_http = sample_version_json(sha, 42, sha, 10).replace("https://", "http://");
    assert!(parse_mojang_version_json(&bad_http).is_err());

    let bad_sha = sample_version_json("not-a-sha1", 42, sha, 10);
    assert!(parse_mojang_version_json(&bad_sha).is_err());
}

#[test]
fn ownership_gate_and_path_traversal_guards_fail_closed() {
    assert!(ensure_account_owns_minecraft(None).is_err());
    assert!(ensure_account_owns_minecraft(Some(&make_account(None))).is_err());
    assert!(ensure_account_owns_minecraft(Some(&make_account(Some(false)))).is_err());
    assert!(ensure_account_owns_minecraft(Some(&make_account(Some(true)))).is_ok());

    for bad in ["../26.3", "a/b", "a\\b", "C:foo", "..", "", "."] {
        assert!(validate_safe_segment(bad).is_err());
    }
    assert!(validate_safe_segment("26.3").is_ok());
    assert!(validate_archive_rel_path("../evil.jar").is_err());
    assert!(validate_archive_rel_path("C:\\evil.jar").is_err());
}

#[test]
fn prepare_reverify_launch_args_and_remove_lifecycle_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let paths = NativeStoragePaths::from_platform_root(tmp.path());
    paths.ensure_dirs().unwrap();
    let vdir = paths.version_dir("26.3").unwrap();
    fs::create_dir_all(&vdir).unwrap();

    let jar_path = vdir.join("26.3.jar");
    build_synthetic_client_jar(&jar_path);
    let jar_sha1 = sha1_file_hex(&jar_path).unwrap();
    let jar_size = fs::metadata(&jar_path).unwrap().len();

    let lib_dir = vdir.join("libraries/com/example/win-lib/1.0");
    fs::create_dir_all(&lib_dir).unwrap();
    let lib_path = lib_dir.join("win-lib-1.0.jar");
    fs::write(&lib_path, b"lib-bytes").unwrap();
    let lib_sha1 = sha1_file_hex(&lib_path).unwrap();
    let lib_size = fs::metadata(&lib_path).unwrap().len();

    fs::write(
        vdir.join("26.3.json"),
        sample_version_json(&jar_sha1, jar_size, &lib_sha1, lib_size),
    )
    .unwrap();
    let rec = InstallStateRecord {
        version_id: "26.3".into(),
        state: NativeInstallState::Installed,
        json_sha1_verified: true,
        jar_sha1_verified: true,
        libraries_verified: 1,
        assets_indexed: 0,
        prepared_manifest_exists: false,
        updated_at_ms: 0,
        last_error: None,
    };
    fs::write(
        vdir.join("install-state.json"),
        serde_json::to_vec(&rec).unwrap(),
    )
    .unwrap();

    // 1. Prepare resources cleanly (zero JVM!).
    let manifest = prepare_version_resources(&paths, "26.3", &jar_path).unwrap();
    assert_eq!(manifest.extracted_blockstates, 2);
    assert_eq!(manifest.extracted_models, 1);
    assert_eq!(manifest.extracted_textures, 1);
    assert_eq!(manifest.extracted_mcmeta, 1);
    assert_eq!(manifest.resolved_texture_refs, 1);
    assert_eq!(manifest.unresolved_texture_refs, vec!["nope"]);
    assert!(manifest
        .unsupported_entries
        .iter()
        .any(|e| e.contains("unsafe_entry:../escape.txt")));
    assert!(manifest
        .unsupported_entries
        .iter()
        .any(|e| e.contains("multipart_blockstate:fence.json")));
    assert!(manifest
        .unsupported_entries
        .iter()
        .any(|e| e.contains("animated_mcmeta:water_still.png.mcmeta")));
    assert!(!paths
        .prepared_version_dir("26.3")
        .unwrap()
        .join("../escape.txt")
        .exists());

    // 2. Reverify passes cleanly.
    let rep = reverify_version(&paths, "26.3").unwrap();
    assert!(rep.ok);
    assert!(rep.json_ok && rep.jar_ok && rep.prepared_manifest_ok);

    // 3. Launch args succeed for 26.3, fail for unsupported version.
    let compat = VersionCompatibilityRegistry::default();
    let world_dir = paths
        .ensure_instance("Default")
        .unwrap()
        .join("saves/MyWorld");
    let args = build_native_launch_args(&paths, &compat, "26.3", &world_dir).unwrap();
    assert_eq!(args[0], "--play-native");
    assert_eq!(args[2], "26.3");
    assert!(build_native_launch_args(&paths, &compat, "1.20.4", &world_dir).is_err());

    // 4. Corruption detection catches tampered client JAR.
    fs::write(&jar_path, b"corrupted").unwrap();
    let bad = reverify_version(&paths, "26.3").unwrap();
    assert!(!bad.ok && !bad.jar_ok);
    assert!(build_native_launch_args(&paths, &compat, "26.3", &world_dir).is_err());

    // 5. Remove cleans both version and prepared dirs cleanly.
    remove_version(&paths, "26.3").unwrap();
    assert!(!vdir.exists());
    assert!(!paths.prepared_version_dir("26.3").unwrap().exists());
}
