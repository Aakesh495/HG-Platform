use hg_hardware::TelemetryHistory;
use hg_launcher::database::models::{
    BackupEntry, GcType, Installation, LauncherSettings, LoaderType, PerformanceMode,
};
use hg_launcher::database::LauncherDatabase;
use hg_launcher::minecraft::{backup_world_zip, restore_world_zip, verify_instance_integrity};
use hg_launcher::mod_manager::{
    apply_mod_profile_with_backup, capture_mod_profile_entries, check_mod_updates_with_base,
    create_backup_snapshot, export_mrpack, import_local_mod_jar, import_mrpack,
    restore_backup_archive, scan_local_mod_dependencies_for_profile, ModProfile, ModProfileEntry,
};
use hg_launcher::security::{
    has_interrupted_staging, recover_interrupted_staging, remove_backup_file_if_confined,
};
use hg_launcher::services::{build_custom_game_entry, discover_steam_games, validate_launch_args};
use hg_platform_core::{GameProfileDto, PerfSessionDto};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Instant;
use zip::write::SimpleFileOptions;

fn write_mini_jar(path: &std::path::Path, entry: &str, body: &[u8]) {
    let f = File::create(path).expect("create jar");
    let mut zw = zip::ZipWriter::new(f);
    zw.start_file(entry, SimpleFileOptions::default())
        .expect("start entry");
    zw.write_all(body).expect("write body");
    zw.finish().expect("finish jar");
}

#[test]
fn phase6_full_disposable_e2e_workflows_and_restart_persistence() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data_dir = tmp.path().join("data-dir");
    let steam_root = tmp.path().join("steam");
    let backups_root = data_dir.join("backups");
    fs::create_dir_all(&backups_root).expect("create backups");

    // 1. Steam discovery -> registration -> duplicate avoidance -> relink conflict -> game profile CRUD.
    let steamapps = steam_root.join("steamapps");
    let mock_game_dir = steamapps.join("common").join("SpaceFixture");
    fs::create_dir_all(&mock_game_dir).expect("create mock game");
    let mock_exe = mock_game_dir.join("SpaceFixture.exe");
    fs::write(&mock_exe, vec![0x4D, 0x5A, 0x90, 0x00]).expect("write mock exe");
    fs::write(mock_game_dir.join("unins000.exe"), vec![0u8; 4096]).expect("write helper");
    fs::write(
        steamapps.join("appmanifest_4242.acf"),
        "\"AppState\"\n{\n\t\"name\"\t\"Space Fixture\"\n\t\"installdir\"\t\"SpaceFixture\"\n}\n",
    )
    .expect("write acf");
    let escaped = steam_root.to_string_lossy().replace('\\', "\\\\");
    fs::write(
        steamapps.join("libraryfolders.vdf"),
        format!("\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\"{escaped}\"\n\t}}\n}}\n"),
    )
    .expect("write vdf");

    let t_steam = Instant::now();
    let discovered = discover_steam_games(Some(&steam_root)).expect("steam discover");
    let steam_ms = t_steam.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].title, "Space Fixture");

    let custom_exe = tmp.path().join("CustomTool.exe");
    fs::write(&custom_exe, b"MZ").expect("write custom exe");
    let custom_game = build_custom_game_entry(&custom_exe, Some("Custom Tool")).expect("custom");

    let db = LauncherDatabase::open(&data_dir).expect("open db v6");
    let mut settings = LauncherSettings::default_with_data_dir(&data_dir.to_string_lossy(), 16384);
    settings.last_update_check_at = Some(1_765_000_000_000);
    db.save_settings(&settings).expect("save settings");
    db.upsert_game(&discovered[0]).expect("register steam");
    db.upsert_game(&custom_game).expect("register custom");

    // Duplicate relink must fail cleanly with conflicting title.
    let conflict = db
        .relink_game_exe(
            &custom_game.id,
            &discovered[0].exe_path,
            &discovered[0].install_dir,
        )
        .unwrap_err();
    assert!(conflict.to_string().contains("Space Fixture"));

    // Game profile CRUD & launch arg validation.
    assert!(validate_launch_args("-safe\n-bad").is_err());
    let gp = GameProfileDto {
        id: "gp-e2e".to_owned(),
        game_id: discovered[0].id.clone(),
        name: "Windowed".to_owned(),
        launch_args: "-windowed".to_owned(),
        working_dir: Some(mock_game_dir.to_string_lossy().into_owned()),
        notes: Some("e2e".to_owned()),
        created_at: 100,
        updated_at: 100,
    };
    db.upsert_game_profile(&gp).expect("upsert gp");
    db.apply_game_profile(&discovered[0].id, "-windowed", gp.working_dir.as_deref())
        .expect("apply gp");

    // 2. Mod JAR import -> pre-switch dependency preview -> fail-safe backup -> profile switch.
    let inst_src = tmp.path().join("mc-src");
    let mods_src = inst_src.join("mods");
    fs::create_dir_all(&mods_src).expect("create mods dir");
    let staged_api = tmp.path().join("api.jar");
    let staged_app = tmp.path().join("app.jar");
    let bad_jar = tmp.path().join("corrupt.jar");
    write_mini_jar(
        &staged_api,
        "fabric.mod.json",
        br#"{"id":"e2e-api","version":"1.0.0","depends":{}}"#,
    );
    write_mini_jar(
        &staged_app,
        "fabric.mod.json",
        br#"{"id":"e2e-app","version":"1.0.0","depends":{"e2e-api":">=1.0.0"}}"#,
    );
    fs::write(&bad_jar, b"not-zip").expect("write bad jar");
    assert!(import_local_mod_jar(&bad_jar, &mods_src).is_err());
    import_local_mod_jar(&staged_api, &mods_src).expect("import api");
    import_local_mod_jar(&staged_app, &mods_src).expect("import app");

    let inst_entry = Installation {
        id: "inst-e2e".to_owned(),
        name: "E2E Fabric".to_owned(),
        version_id: "1.21.1".to_owned(),
        base_version: "1.21.1".to_owned(),
        loader_type: LoaderType::Fabric,
        loader_version: Some("0.16.0".to_owned()),
        game_dir: inst_src.to_string_lossy().into_owned(),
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
        created_at: 100,
        is_installed: true,
        integrity_status: "ok".to_owned(),
    };
    db.upsert_installation(&inst_entry).expect("upsert inst");

    let entries_all = capture_mod_profile_entries(&mods_src).expect("capture all");
    let mp = ModProfile {
        id: "mp-e2e".to_owned(),
        installation_id: inst_entry.id.clone(),
        name: "Base".to_owned(),
        created_at: 100,
        updated_at: 100,
    };
    db.save_mod_profile_with_entries(&mp, &entries_all)
        .expect("save mod profile");

    let broken_switch = vec![
        ModProfileEntry {
            file_name: "api.jar".to_owned(),
            enabled: false,
        },
        ModProfileEntry {
            file_name: "app.jar".to_owned(),
            enabled: true,
        },
    ];
    let preview = scan_local_mod_dependencies_for_profile(&mods_src, &broken_switch);
    assert_eq!(preview.report.missing_dependencies.len(), 1);
    assert!(mods_src.join("api.jar").is_file()); // untouched by preview

    let inst_backups = backups_root.join(&inst_entry.id);
    let t_bak = Instant::now();
    let (_, bak_path) = apply_mod_profile_with_backup(
        &inst_src,
        &mods_src,
        Some((&inst_backups, "pre-e2e")),
        &entries_all,
    )
    .expect("backup + switch");
    let bak_ms = t_bak.elapsed().as_secs_f64() * 1000.0;
    let bak_file = bak_path.expect("backup created");
    db.insert_backup_entry(&BackupEntry {
        id: "bak-e2e".to_owned(),
        kind: "instance".to_owned(),
        target_id: inst_entry.id.clone(),
        target_name: inst_entry.name.clone(),
        backup_path: bak_file.to_string_lossy().into_owned(),
        size_bytes: fs::metadata(&bak_file).unwrap().len(),
        created_at: 200,
        notes: Some("e2e".to_owned()),
    })
    .expect("insert backup entry");

    // 3. Modpack .mrpack export -> import -> backup restore -> confined deletion.
    let mrpack = tmp.path().join("pack.mrpack");
    let exported = export_mrpack(&inst_entry, &mrpack).expect("export mrpack");
    assert!(exported >= 1);
    let inst_dst = tmp.path().join("mc-dst");
    let mut dst_entry = inst_entry.clone();
    dst_entry.id = "inst-dst".to_owned();
    dst_entry.game_dir = inst_dst.to_string_lossy().into_owned();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("rt");
    let http = reqwest::Client::new();
    let imported = rt
        .block_on(import_mrpack(&http, &mrpack, &dst_entry))
        .expect("import mrpack");
    assert!(imported >= 1);

    let snap = create_backup_snapshot(&inst_src, &inst_backups, "restore-src", 4).expect("snap");
    assert!(restore_backup_archive(&snap, &inst_dst).expect("restore") >= 1);

    // Confinement blocks traversal deletion.
    let outside = tmp.path().join("do-not-delete.zip");
    fs::write(&outside, b"safe").expect("write outside");
    assert!(remove_backup_file_if_confined(
        &backups_root.join("..").join("..").join("do-not-delete.zip"),
        &backups_root
    )
    .is_err());
    assert!(outside.exists());

    // 4. World backup ZIP + interrupted staging recovery + instance integrity check.
    let world_dir = inst_src.join("saves").join("MyWorld");
    fs::create_dir_all(&world_dir).expect("world dir");
    fs::write(world_dir.join("level.dat"), b"ORIG-WORLD").expect("level.dat");
    let world_zip = tmp.path().join("world.zip");
    backup_world_zip(&world_dir, &world_zip).expect("world backup");
    restore_world_zip(&world_zip, &world_dir).expect("world restore");
    assert_eq!(
        fs::read(world_dir.join("level.dat")).unwrap(),
        b"ORIG-WORLD"
    );

    let lost_world = inst_src.join("saves").join("LostWorld");
    let lost_prev = inst_src.join("saves").join(".LostWorld.hg-prev");
    fs::create_dir_all(&lost_prev).expect("lost prev");
    fs::write(lost_prev.join("level.dat"), b"RECOVERED").expect("lost dat");
    assert!(has_interrupted_staging(&lost_world));
    assert!(recover_interrupted_staging(&lost_world).expect("recover"));
    assert_eq!(
        fs::read(lost_world.join("level.dat")).unwrap(),
        b"RECOVERED"
    );
    assert!(verify_instance_integrity(&inst_src, 21, &[21]).healthy);

    // 5. Perf session with real window timestamps.
    let mut hist = TelemetryHistory::new(8);
    hist.push_at(12.0, 4096, 16384, Some(10_000));
    hist.push_at(24.0, 6144, 16384, Some(12_500));
    let sum = hist.summarize();
    let (s_at, e_at) = hist.window_bounds_ms();
    assert_eq!((s_at, e_at), (Some(10_000), Some(12_500)));
    db.insert_perf_session(&PerfSessionDto {
        id: "ps-e2e".to_owned(),
        target_kind: "system".to_owned(),
        target_id: "host".to_owned(),
        target_name: "Test Host".to_owned(),
        started_at: s_at.unwrap(),
        ended_at: e_at.unwrap(),
        sample_count: sum.sample_count,
        avg_cpu_percent: sum.avg_cpu_percent,
        peak_cpu_percent: sum.peak_cpu_percent,
        avg_ram_used_mb: sum.avg_ram_used_mb,
        peak_ram_used_mb: sum.peak_ram_used_mb,
        notes: Some("phase6-e2e".to_owned()),
    })
    .expect("insert perf session");

    // 6. Mocked Modrinth update check ensures installed JAR bytes remain untouched.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
    let addr = listener.local_addr().expect("addr");
    let srv = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().expect("accept");
        let mut buf = [0u8; 2048];
        let _ = s.read(&mut buf);
        let body = "{}";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = s.write_all(resp.as_bytes());
    });
    let before_api = fs::read(mods_src.join("api.jar")).unwrap();
    let upd = rt
        .block_on(check_mod_updates_with_base(
            &http,
            &format!("http://{addr}/v2"),
            &mods_src,
            "1.21.1",
            "fabric",
        ))
        .expect("mock update check");
    srv.join().expect("join mock");
    assert_eq!(upd.unmatched_files.len(), 2);
    assert_eq!(fs::read(mods_src.join("api.jar")).unwrap(), before_api);

    // 7. Simulated launcher restart: drop DB and reopen same disposable data_dir.
    drop(db);
    let reopened = LauncherDatabase::open(&data_dir).expect("reopen db");
    assert_eq!(reopened.list_games().unwrap().len(), 2);
    assert_eq!(
        reopened
            .list_all_game_profiles()
            .unwrap()
            .get(&discovered[0].id)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(reopened.list_mod_profiles(&inst_entry.id).unwrap().len(), 1);
    assert_eq!(
        reopened
            .list_backup_entries_for_target(&inst_entry.id)
            .unwrap()
            .len(),
        1
    );
    let sessions = reopened.list_perf_sessions(10).unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].started_at, 10_000);
    assert_eq!(sessions[0].ended_at, 12_500);
    let loaded_settings = reopened.get_settings(&settings).unwrap();
    assert_eq!(
        loaded_settings.last_update_check_at,
        Some(1_765_000_000_000)
    );

    println!("phase6_e2e timings: steam_discover={steam_ms:.2}ms, backup_and_switch={bak_ms:.2}ms");
}
