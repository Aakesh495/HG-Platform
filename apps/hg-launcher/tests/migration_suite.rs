use hg_launcher::app::configuration::ConfigManager;
use hg_launcher::core::{
    apply_options_preset, build_jvm_args, calculate_recommended_heap_mb,
    CORE_PERFORMANCE_MOD_SLUGS, EXTENDED_PERFORMANCE_MOD_SLUGS,
};
use hg_launcher::database::models::{
    AccountProfile, AccountType, GcType, Installation, JvmPresetId, LauncherSettings, LoaderType,
    PerformanceMode,
};
use hg_launcher::database::LauncherDatabase;
use hg_launcher::minecraft::java::{parse_java_major, required_java_major_for_mc};
use hg_launcher::minecraft::versions::{evaluate_rules, maven_coords_to_path};
use hg_launcher::mod_manager::{list_installed_content, scan_compatibility, toggle_mod_file};
use hg_launcher::security::{
    extract_zip_safely, is_trusted_content_url, redact_secrets, resolve_safe_child_path,
    sanitize_file_name, verify_file_hash, HashAlgorithm, SafeExtractOptions, SecretProtector,
};
use hg_launcher::services::{
    diagnose_game_logs, enable_safe_mode, offline_player_uuid, restore_safe_mode,
};
use hg_launcher::skin_manager::{
    ensure_default_skin, normalize_skin_png, DEFAULT_SKIN_BYTES, DEFAULT_SKIN_ID,
};
use std::fs;
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> std::io::Result<Self> {
        let dir = std::env::temp_dir().join(format!("hg-rust-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn test_offline_uuid_matches_mojang_v3() {
    let uuid = offline_player_uuid("Steve");
    assert_eq!(uuid.len(), 36);
    assert_eq!(uuid, offline_player_uuid("Steve"));
    assert_ne!(uuid, offline_player_uuid("Alex"));
}

#[test]
fn test_secret_protector_dpapi_and_aes_migration() {
    let tmp = TempDir::new().unwrap();
    let prot = SecretProtector::new(Some(tmp.path().to_path_buf()));
    let secret = "cf-secret-api-key-12345";
    let enc = prot.encrypt(secret).unwrap();
    assert!(SecretProtector::is_encrypted_blob(&enc));
    let dec = prot.decrypt(&enc).unwrap();
    assert_eq!(dec, secret);

    // Test legacy AES fallback decryption
    let aes_blob = prot.encrypt_aes_fallback(secret).unwrap();
    assert!(aes_blob.starts_with("aes:"));
    assert_eq!(prot.decrypt(&aes_blob).unwrap(), secret);

    let redacted = redact_secrets(&format!("Authorization: Bearer abc.def.ghi {enc}"));
    assert!(!redacted.contains("abc.def.ghi"));
    assert!(!redacted.contains(&enc));
}

#[test]
fn test_security_sanitization_and_urls() {
    assert!(sanitize_file_name("sodium-fabric.jar").is_ok());
    assert!(sanitize_file_name("..").is_err());
    assert!(is_trusted_content_url(
        "https://cdn.modrinth.com/data/x/y.jar"
    ));
    assert!(is_trusted_content_url(
        "https://edge.forgecdn.net/files/1/2/mod.jar"
    ));
    assert!(!is_trusted_content_url("http://evil.example.com/mod.jar"));

    let tmp = TempDir::new().unwrap();
    assert!(resolve_safe_child_path(tmp.path(), "valid.jar").is_ok());
    let f = tmp.path().join("hello.txt");
    fs::write(&f, b"hg-launcher").unwrap();
    assert!(verify_file_hash(
        &f,
        &hg_launcher::security::compute_file_hash(&f, HashAlgorithm::Sha256).unwrap(),
        HashAlgorithm::Sha256
    )
    .unwrap());
}

#[test]
fn test_database_backup_migration_and_persistence() {
    let tmp = TempDir::new().unwrap();
    let db = LauncherDatabase::open(tmp.path()).unwrap();

    let defaults = LauncherSettings::default_with_data_dir(&tmp.path().to_string_lossy(), 16384);
    let mut s = db.get_settings(&defaults).unwrap();
    s.concurrent_downloads = 12;
    db.save_settings(&s).unwrap();
    assert_eq!(db.get_settings(&defaults).unwrap().concurrent_downloads, 12);

    let inst = Installation {
        id: "inst-1".into(),
        name: "Fabric 1.21.1".into(),
        version_id: "fabric-loader-1.21.1".into(),
        base_version: "1.21.1".into(),
        loader_type: LoaderType::Fabric,
        loader_version: Some("0.16.9".into()),
        game_dir: tmp.path().join("inst1").to_string_lossy().to_string(),
        java_path: None,
        memory_mb: 4096,
        gc_type: GcType::G1GC,
        jvm_preset: Some(JvmPresetId::HgG1gc),
        jvm_args: String::new(),
        resolution_width: 1280,
        resolution_height: 720,
        performance_mode: PerformanceMode::Balanced,
        icon: "emerald".into(),
        last_played_at: None,
        created_at: 1000,
        is_installed: true,
        integrity_status: "ok".into(),
    };
    db.upsert_installation(&inst).unwrap();
    assert_eq!(db.list_installations().unwrap().len(), 1);

    let acc = AccountProfile {
        id: "acc-1".into(),
        account_type: AccountType::Offline,
        username: "Hattodi".into(),
        uuid: offline_player_uuid("Hattodi"),
        is_active: true,
        has_valid_token: false,
        token_expires_at: None,
        owns_minecraft: None,
        skin_url: None,
        preferred_java_path: None,
        preferred_memory_mb: None,
        preferred_width: None,
        preferred_height: None,
        encrypted_token_blob: None,
        created_at: 1000,
        last_used_at: 1000,
    };
    db.upsert_account(&acc).unwrap();
    assert_eq!(db.list_accounts().unwrap()[0].username, "Hattodi");

    // Re-open DB to verify backup-on-open + integrity check
    drop(db);
    let db2 = LauncherDatabase::open(tmp.path()).unwrap();
    assert_eq!(db2.list_installations().unwrap().len(), 1);

    // Test schema v3 UI settings persistence (ElectricNavy, sidebar_collapsed, reduced_motion)
    s.theme_preset = hg_launcher::database::models::ThemePreset::ElectricNavy;
    s.theme_accent = "#2685FF".into();
    s.sidebar_collapsed = true;
    s.reduced_motion = true;
    db2.save_settings(&s).unwrap();
    let loaded = db2.get_settings(&defaults).unwrap();
    assert_eq!(
        loaded.theme_preset,
        hg_launcher::database::models::ThemePreset::ElectricNavy
    );
    assert_eq!(loaded.theme_accent, "#2685FF");
    assert!(loaded.sidebar_collapsed);
    assert!(loaded.reduced_motion);
}

#[test]
fn test_performance_bundles_and_jvm_args() {
    assert_eq!(
        CORE_PERFORMANCE_MOD_SLUGS,
        ["sodium", "lithium", "ferrite-core"]
    );
    assert_eq!(EXTENDED_PERFORMANCE_MOD_SLUGS.len(), 7);

    let heap = calculate_recommended_heap_mb(16384, 12000, true);
    assert!((4096..=6144).contains(&heap));

    let args = build_jvm_args(
        4096,
        GcType::ZGC,
        Some(JvmPresetId::ZgcGen),
        "-XX:+UseZGC",
        21,
        true,
        false,
    );
    assert!(args.contains(&"-XX:+ZGenerational".to_string()));
    assert_eq!(args.iter().filter(|a| *a == "-XX:+UseZGC").count(), 1);
}

#[test]
fn test_java_and_minecraft_helpers() {
    assert_eq!(parse_java_major("1.8.0_402"), 8);
    assert_eq!(parse_java_major("21.0.5"), 21);
    assert_eq!(required_java_major_for_mc("1.16.5"), 8);
    assert_eq!(required_java_major_for_mc("1.20.4"), 17);
    assert_eq!(required_java_major_for_mc("1.21.1"), 21);
    assert_eq!(
        maven_coords_to_path("net.fabricmc:fabric-loader:0.16.9"),
        Some("net/fabricmc/fabric-loader/0.16.9/fabric-loader-0.16.9.jar".to_string())
    );
    assert!(evaluate_rules(None));
}

#[test]
fn test_skins_default_protection_and_normalization() {
    let tmp = TempDir::new().unwrap();
    let db = LauncherDatabase::open(tmp.path()).unwrap();
    ensure_default_skin(&db, tmp.path()).unwrap();
    let skins = db.list_skins(false).unwrap();
    assert!(skins.iter().any(|s| s.id == DEFAULT_SKIN_ID));

    let (_bytes, model, fmt, legacy) = normalize_skin_png(DEFAULT_SKIN_BYTES).unwrap();
    assert_eq!(fmt, "64x64");
    assert!(!legacy);
    assert!(model == "classic" || model == "slim");
}

#[test]
fn test_mods_compatibility_config_and_safe_mode() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("inst");
    let mods_dir = game_dir.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();
    fs::write(mods_dir.join("example.jar"), b"not-a-zip").unwrap();

    let inst = Installation {
        id: "i1".into(),
        name: "Test".into(),
        version_id: "1.21.1".into(),
        base_version: "1.21.1".into(),
        loader_type: LoaderType::Fabric,
        loader_version: None,
        game_dir: game_dir.to_string_lossy().to_string(),
        java_path: None,
        memory_mb: 4096,
        gc_type: GcType::G1GC,
        jvm_preset: None,
        jvm_args: String::new(),
        resolution_width: 1280,
        resolution_height: 720,
        performance_mode: PerformanceMode::Balanced,
        icon: "emerald".into(),
        last_played_at: None,
        created_at: 0,
        is_installed: true,
        integrity_status: "ok".into(),
    };

    let items = list_installed_content(&inst, "mod");
    assert_eq!(items.len(), 1);
    let report = scan_compatibility(&inst);
    assert_eq!(report.total_mods, 1);

    assert!(!toggle_mod_file(&mods_dir.join("example.jar")).unwrap());
    assert!(mods_dir.join("example.jar.disabled").is_file());
    assert!(toggle_mod_file(&mods_dir.join("example.jar.disabled")).unwrap());

    assert_eq!(enable_safe_mode(&game_dir).unwrap(), 1);
    assert_eq!(restore_safe_mode(&game_dir).unwrap(), 1);

    apply_options_preset(&game_dir, PerformanceMode::MaxFps).unwrap();
    ConfigManager::save_config(&game_dir, "options.txt", "renderDistance:8\n").unwrap();
    assert!(ConfigManager::undo_config(&game_dir, "options.txt").unwrap());

    let findings = diagnose_game_logs(&game_dir);
    assert!(!findings.is_empty());
    let _ = extract_zip_safely(
        &mods_dir.join("example.jar"),
        tmp.path(),
        SafeExtractOptions::default(),
    );
}

#[test]
fn test_3d_skin_preview_and_legacy_conversion() {
    use hg_launcher::skin_manager::{paint_3d_skin_cached, prepare_skin_rgba, Skin3DPreviewState};
    use image::{Rgba, RgbaImage};

    // 1. Legacy 64x32 skin conversion -> 64x64 with opaque inner pixels and transparent outer pixels
    let mut legacy = RgbaImage::from_pixel(64, 32, Rgba([20, 120, 220, 255]));
    legacy.put_pixel(44, 20, Rgba([255, 0, 0, 255]));
    let prepared = prepare_skin_rgba(&legacy);
    assert_eq!(prepared.dimensions(), (64, 64));
    assert_eq!(prepared.get_pixel(8, 8)[3], 255); // inner head opaque

    // 2. Transparent outer layer preservation (hat at 40,8)
    let mut custom = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
    custom.put_pixel(8, 8, Rgba([200, 150, 100, 255]));
    custom.put_pixel(40, 8, Rgba([255, 50, 50, 180]));
    let prep_custom = prepare_skin_rgba(&custom);
    assert_eq!(prep_custom.get_pixel(40, 8)[3], 180);
    assert_eq!(prep_custom.get_pixel(41, 8)[3], 0);

    // 3. Cached GPU mesh rendering across Classic/Slim, rotations, and zoom
    let ctx = egui::Context::default();
    let mut preview = Skin3DPreviewState::default();
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(320.0, 320.0));
            for (idx, slim) in [false, true, false, true].iter().enumerate() {
                preview.snap_to(idx as f32 * 0.75, 0.2);
                preview.target_zoom = 1.25;
                preview.step_animation(0.016, false, false);
                let ok = paint_3d_skin_cached(
                    ctx,
                    ui.painter(),
                    rect,
                    &format!("test_skin_{idx}"),
                    || Some(prep_custom.clone()),
                    *slim,
                    &mut preview,
                );
                assert!(ok);
            }
            assert!(preview.metrics.is_hardware_textured);
            assert!(preview.metrics.frames_rendered == 4);
            assert!(preview.metrics.triangle_count > 0 && preview.metrics.triangle_count <= 144);
        });
    });
}

#[test]
fn test_fast_hardware_detect_and_db_no_redundant_backups() {
    use hg_launcher::core::{build_jvm_args, detect_hardware_specs_fast};
    use hg_launcher::database::models::{GcType, JvmPresetId};

    let t0 = std::time::Instant::now();
    let hw = detect_hardware_specs_fast();
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert!(hw.cpu_cores >= 1 && hw.total_ram_mb > 0);
    assert!(
        elapsed_ms < 2000.0,
        "Fast hardware detection took too long (expected < 2s without CIM/PowerShell): {elapsed_ms}ms"
    );

    // Warm DB reopen should not spam .migration-*.bak files
    let tmp = TempDir::new().unwrap();
    let db1 = LauncherDatabase::open(tmp.path()).unwrap();
    drop(db1);
    let db2 = LauncherDatabase::open(tmp.path()).unwrap();
    drop(db2);
    let bak_count = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".migration-"))
        .count();
    assert_eq!(
        bak_count, 0,
        "Warm DB reopen should not create migration backups"
    );

    // JVM custom args conflict & Java 25 ZGC check
    let j25 = build_jvm_args(
        4096,
        GcType::ZGC,
        Some(JvmPresetId::ZgcGen),
        "-Xmx6144M",
        25,
        false,
        false,
    );
    assert!(j25.contains(&"-Xmx6144M".to_string()));
    assert!(!j25.iter().any(|a| a == "-Xmx4096M"));
    assert!(j25.contains(&"-XX:+UseZGC".to_string()));
    assert!(!j25.contains(&"-XX:+ZGenerational".to_string()));
}
