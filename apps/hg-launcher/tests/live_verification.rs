use hg_launcher::database::migrations::{backup_existing_database, rollback_database};
use hg_launcher::database::models::{
    GcType, Installation, JvmPresetId, LauncherSettings, LoaderType, PerformanceMode,
};
use hg_launcher::database::LauncherDatabase;
use hg_launcher::minecraft::{
    detect_java_runtimes, fetch_mojang_manifest, install_installation, launch_minecraft_process,
};
use hg_launcher::mod_manager::{
    fetch_project_details, install_modrinth_project, list_installed_content, scan_compatibility,
    search_curseforge, search_modrinth,
};
use hg_launcher::network::build_http_client;
use hg_launcher::security::SecretProtector;
use hg_launcher::services::create_offline_account;
use hg_launcher::skin_manager::{
    ensure_default_skin, import_skin_from_url_or_username, search_online_skins, SkinSearchSort,
};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[test]
#[ignore]
fn live_verify_db_migration_and_dpapi() {
    let appdata = std::env::var("APPDATA").expect("APPDATA not set");
    let live_db = PathBuf::from(&appdata)
        .join("HG-Launcher")
        .join("hg-launcher.db");
    assert!(
        live_db.is_file(),
        "Live DB not found at {}",
        live_db.display()
    );

    let tmp_dir = std::env::temp_dir().join("hg-live-db-verify");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    fs::copy(&live_db, tmp_dir.join("hg-launcher.db")).unwrap();

    let db = LauncherDatabase::open(&tmp_dir).unwrap();
    let defaults = LauncherSettings::default_with_data_dir(&tmp_dir.to_string_lossy(), 16384);
    let settings = db.get_settings(&defaults).unwrap();
    let accounts = db.list_accounts().unwrap();
    let installations = db.list_installations().unwrap();
    let skins = db.list_skins(false).unwrap();
    let benchmarks = db.list_benchmarks().unwrap();

    println!(
        "[DB MIGRATION] accounts={}, installations={}, skins={}, benchmarks={}, theme={:?}, cf_key_present={}",
        accounts.len(),
        installations.len(),
        skins.len(),
        benchmarks.len(),
        settings.theme_preset,
        !settings.curse_forge_api_key.is_empty()
    );

    // Test DPAPI on actual Windows user
    let prot = SecretProtector::new(Some(tmp_dir.clone()));
    let enc = prot.encrypt("real-windows-dpapi-secret").unwrap();
    assert!(enc.starts_with("rustdpapi:"));
    assert_eq!(prot.decrypt(&enc).unwrap(), "real-windows-dpapi-secret");

    // Test backup + rollback recovery
    let bak = backup_existing_database(&tmp_dir.join("hg-launcher.db"))
        .unwrap()
        .unwrap();
    fs::write(tmp_dir.join("hg-launcher.db"), b"corrupted-bytes").unwrap();
    rollback_database(&tmp_dir.join("hg-launcher.db"), &bak).unwrap();
    let db_after = LauncherDatabase::open(&tmp_dir).unwrap();
    assert_eq!(
        db_after.list_installations().unwrap().len(),
        installations.len()
    );

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
#[ignore]
fn live_verify_online_integrations() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let client = build_http_client().unwrap();
    let tmp_dir = std::env::temp_dir().join("hg-live-online-verify");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();

    let db = LauncherDatabase::open(&tmp_dir).unwrap();
    ensure_default_skin(&db, &tmp_dir).unwrap();

    rt.block_on(async {
        // 1. Mojang manifest
        let t0 = Instant::now();
        let manifest = fetch_mojang_manifest(&client).await.unwrap();
        println!(
            "[MOJANG] Fetched {} versions in {:.0} ms (latest={})",
            manifest.len(),
            t0.elapsed().as_secs_f64() * 1000.0,
            manifest.first().map(|v| v.id.as_str()).unwrap_or("")
        );
        assert!(manifest.len() > 50);

        // 2. Modrinth browse (empty query) + search ("sodium") + filters + project details + real download
        let browse = search_modrinth(&client, "", "mod", Some("1.21.1"), Some("fabric"), Some("downloads"), 0, 10)
            .await
            .unwrap();
        println!("[MODRINTH BROWSE] Returned {} popular mods (total={})", browse.hits.len(), browse.total_hits);
        assert!(!browse.hits.is_empty());

        let t1 = Instant::now();
        let resp = search_modrinth(&client, "sodium", "mod", Some("1.21.1"), Some("fabric"), Some("relevance"), 0, 5)
            .await
            .unwrap();
        println!(
            "[MODRINTH] Search 'sodium' returned {} hits in {:.0} ms (top={}, loaders={:?})",
            resp.hits.len(),
            t1.elapsed().as_secs_f64() * 1000.0,
            resp.hits[0].title,
            resp.hits[0].loaders
        );
        assert!(!resp.hits.is_empty());
        assert!(resp.hits.iter().any(|h| h.slug == "sodium"));

        // Test Forge, NeoForge, Quilt filters
        for loader in ["forge", "neoforge", "quilt"] {
            let lr = search_modrinth(&client, "", "mod", Some("1.21.1"), Some(loader), Some("downloads"), 0, 5)
                .await
                .unwrap();
            println!("[MODRINTH FILTER {loader}] {} hits (top={})", lr.hits.len(), lr.hits.first().map(|h| h.title.as_str()).unwrap_or(""));
            assert!(!lr.hits.is_empty(), "Expected results for loader={loader}");
        }

        let details = fetch_project_details(&client, "sodium", Some("1.21.1"), Some("fabric"))
            .await
            .unwrap();
        println!("[MODRINTH DETAILS] '{}' license={} versions={}", details.title, details.license_id, details.versions.len());
        assert!(!details.versions.is_empty());

        let inst = Installation {
            id: "mod-test".into(),
            name: "Fabric 1.21.1".into(),
            version_id: "1.21.1".into(),
            base_version: "1.21.1".into(),
            loader_type: LoaderType::Fabric,
            loader_version: None,
            game_dir: tmp_dir.join("inst").to_string_lossy().to_string(),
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
            created_at: 0,
            is_installed: true,
            integrity_status: "ok".into(),
        };
        let t2 = Instant::now();
        let files = install_modrinth_project(&client, &inst, "sodium", "mod")
            .await
            .unwrap();
        println!(
            "[MODRINTH DOWNLOAD] Installed {:?} in {:.0} ms",
            files,
            t2.elapsed().as_secs_f64() * 1000.0
        );
        assert!(!files.is_empty());

        let t_scan = Instant::now();
        let installed = list_installed_content(&inst, "mod");
        let compat = scan_compatibility(&inst);
        println!(
            "[MOD SCAN] Scanned {} mod(s) in {:.2} ms (issues={})",
            installed.len(),
            t_scan.elapsed().as_secs_f64() * 1000.0,
            compat.issues.len()
        );

        // 3. CurseForge key check (expects graceful error when no key configured)
        let cf_res = search_curseforge(&client, "", "sodium", Some("1.21.1"), Some("fabric"), 5).await;
        assert!(cf_res.is_err());
        println!("[CURSEFORGE] Empty key rejected cleanly: {}", cf_res.unwrap_err());

        // 4. Online skin search (Notch + trending MineSkin v2) & Mojang username import
        let skin_hits = search_online_skins(&client, "Notch", SkinSearchSort::Popular, 1).await.unwrap();
        let with_png = skin_hits.iter().filter(|s| s.png_bytes.is_some()).count();
        println!("[SKIN SEARCH] Found {} online skin(s) for 'Notch' ({with_png} with real PNG thumbnails)", skin_hits.len());
        assert!(with_png > 0, "Expected real skin PNG bytes for thumbnails");
        let imported = import_skin_from_url_or_username(&client, &db, &tmp_dir, "Notch", true)
            .await
            .unwrap();
        println!("[SKIN IMPORT] Imported '{}' ({}, {})", imported.name, imported.model, imported.format);
        assert!(Path::new(&imported.file_path).is_file());
    });

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
#[ignore]
fn live_verify_minecraft_launches() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let client = build_http_client().unwrap();
    let appdata = std::env::var("APPDATA").unwrap();
    let live_data_dir = PathBuf::from(&appdata).join("HG-Launcher");

    // Use a dedicated test directory for instances/DB, sharing runtimes/assets/libraries if present or downloading fresh
    let test_dir = std::env::temp_dir().join("hg-live-mc-launch");
    fs::create_dir_all(&test_dir).unwrap();

    // Link or copy runtimes so we use the actual installed Temurin Java
    let runtimes = detect_java_runtimes(&live_data_dir);
    println!("[JAVA] Detected {} runtime(s):", runtimes.len());
    for r in &runtimes {
        println!("  - Java {} ({}) at {}", r.version, r.vendor, r.path);
    }
    let java_path = runtimes
        .first()
        .expect("No Java runtime found on system")
        .path
        .clone();

    let db = LauncherDatabase::open(&test_dir).unwrap();
    let acc = create_offline_account(&db, "HattodiVerify").unwrap();

    // Test Vanilla, Fabric, Quilt, NeoForge on 1.21.1 and Forge on 1.20.4 (or 1.21.1)
    let cases = [
        ("Vanilla 1.21.1", "1.21.1", LoaderType::Vanilla),
        ("Fabric 1.21.1", "1.21.1", LoaderType::Fabric),
        ("Quilt 1.21.1", "1.21.1", LoaderType::Quilt),
        ("Forge 1.21.1", "1.21.1", LoaderType::Forge),
        ("NeoForge 1.21.1", "1.21.1", LoaderType::Neoforge),
    ];

    for (name, mc_ver, loader) in cases {
        println!("\n=== Testing {name} ===");
        let game_dir = test_dir.join("instances").join(name.replace(' ', "_"));
        let mut inst = Installation {
            id: name.replace(' ', "_"),
            name: name.to_string(),
            version_id: mc_ver.to_string(),
            base_version: mc_ver.to_string(),
            loader_type: loader,
            loader_version: None,
            game_dir: game_dir.to_string_lossy().to_string(),
            java_path: Some(java_path.clone()),
            memory_mb: 2048,
            gc_type: GcType::G1GC,
            jvm_preset: Some(JvmPresetId::HgG1gc),
            jvm_args: String::new(),
            resolution_width: 854,
            resolution_height: 480,
            performance_mode: PerformanceMode::Balanced,
            icon: "emerald".into(),
            last_played_at: None,
            created_at: 0,
            is_installed: false,
            integrity_status: "unknown".into(),
        };

        let t_inst = Instant::now();
        rt.block_on(install_installation(&client, &test_dir, &mut inst, 8, None))
            .unwrap_or_else(|e| panic!("Install failed for {name}: {e}"));
        println!(
            "[{name}] Installed version_id='{}' in {:.1}s",
            inst.version_id,
            t_inst.elapsed().as_secs_f64()
        );

        let t_launch = Instant::now();
        let mut child = launch_minecraft_process(&test_dir, &inst, &acc, "offline-token")
            .unwrap_or_else(|e| panic!("Launch failed for {name}: {e}"));

        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (tx_line, rx_line) = std::sync::mpsc::channel::<String>();
        let tx_err = tx_line.clone();
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                let _ = tx_line.send(line);
            }
        });
        std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                let _ = tx_err.send(format!("[STDERR] {line}"));
            }
        });

        let mut started_game = false;
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            while let Ok(line) = rx_line.try_recv() {
                if line.contains("Setting user:")
                    || line.contains("Backend library:")
                    || line.contains("LWJGL")
                    || line.contains("OpenAL initialized")
                    || line.contains("Loading Minecraft")
                    || line.contains("Forge")
                    || line.contains("NeoForge")
                {
                    println!("[{name} LOG] {line}");
                    if !line.starts_with("[STDERR]") || line.contains("LWJGL") {
                        started_game = true;
                    }
                } else if line.starts_with("[STDERR]") {
                    println!("[{name} ERR] {line}");
                }
            }
            if started_game {
                println!(
                    "[{name}] REAL GAME STARTUP CONFIRMED in {:.1}s!",
                    t_launch.elapsed().as_secs_f64()
                );
                break;
            }
            if let Some(status) = child.try_wait().unwrap() {
                println!("[{name}] Process exited early with status: {status}");
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }

        let _ = child.kill();
        let _ = child.wait();
        assert!(started_game, "{name} did not reach Minecraft startup log!");
    }

    let _ = fs::remove_dir_all(&test_dir);
}

#[test]
#[ignore]
fn live_verify_neoforge_launch() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let client = build_http_client().unwrap();
    let appdata = std::env::var("APPDATA").unwrap();
    let live_data_dir = PathBuf::from(&appdata).join("HG-Launcher");
    let test_dir = std::env::temp_dir().join("hg-live-mc-launch");
    fs::create_dir_all(&test_dir).unwrap();

    let runtimes = detect_java_runtimes(&live_data_dir);
    let java_path = runtimes.first().expect("No Java runtime").path.clone();
    let db = LauncherDatabase::open(&test_dir).unwrap();
    let acc = create_offline_account(&db, "HattodiVerify").unwrap();

    let name = "NeoForge 1.21.1";
    let game_dir = test_dir.join("instances").join("NeoForge_1.21.1");
    let mut inst = Installation {
        id: "neoforge_test".into(),
        name: name.into(),
        version_id: "1.21.1".into(),
        base_version: "1.21.1".into(),
        loader_type: LoaderType::Neoforge,
        loader_version: None,
        game_dir: game_dir.to_string_lossy().to_string(),
        java_path: Some(java_path),
        memory_mb: 2048,
        gc_type: GcType::G1GC,
        jvm_preset: Some(JvmPresetId::HgG1gc),
        jvm_args: String::new(),
        resolution_width: 854,
        resolution_height: 480,
        performance_mode: PerformanceMode::Balanced,
        icon: "emerald".into(),
        last_played_at: None,
        created_at: 0,
        is_installed: false,
        integrity_status: "unknown".into(),
    };

    let t_inst = Instant::now();
    rt.block_on(install_installation(&client, &test_dir, &mut inst, 8, None))
        .unwrap_or_else(|e| panic!("Install failed for {name}: {e}"));
    println!(
        "[{name}] Installed version_id='{}' in {:.1}s",
        inst.version_id,
        t_inst.elapsed().as_secs_f64()
    );

    let t_launch = Instant::now();
    let mut child = launch_minecraft_process(&test_dir, &inst, &acc, "offline-token")
        .unwrap_or_else(|e| panic!("Launch failed for {name}: {e}"));

    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let (tx_line, rx_line) = std::sync::mpsc::channel::<String>();
    let tx_err = tx_line.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = tx_line.send(line);
        }
    });
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let _ = tx_err.send(format!("[STDERR] {line}"));
        }
    });

    let mut started_game = false;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        while let Ok(line) = rx_line.try_recv() {
            if line.contains("Setting user:")
                || line.contains("Backend library:")
                || line.contains("LWJGL")
                || line.contains("OpenAL initialized")
                || line.contains("Loading Minecraft")
                || line.contains("ModLauncher")
                || line.contains("NeoForge")
            {
                println!("[{name} LOG] {line}");
                if !line.starts_with("[STDERR]") || line.contains("LWJGL") {
                    started_game = true;
                }
            } else if line.starts_with("[STDERR]") {
                println!("[{name} ERR] {line}");
            }
        }
        if started_game {
            println!(
                "[{name}] REAL GAME STARTUP CONFIRMED in {:.1}s!",
                t_launch.elapsed().as_secs_f64()
            );
            break;
        }
        if let Some(status) = child.try_wait().unwrap() {
            println!("[{name}] Process exited early with status: {status}");
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    let _ = child.kill();
    let _ = child.wait();
    assert!(started_game, "{name} did not reach Minecraft startup log!");
    let _ = fs::remove_dir_all(&test_dir);
}

#[test]
#[ignore]
fn live_verify_offline_skin_in_game() {
    use hg_launcher::skin_manager::{
        apply_offline_skin_to_instance, inspect_offline_skin_status, install_offline_skin_support,
        DEFAULT_SKIN_ID,
    };

    let rt = tokio::runtime::Runtime::new().unwrap();
    let client = build_http_client().unwrap();
    let appdata = std::env::var("APPDATA").unwrap();
    let live_data_dir = PathBuf::from(&appdata).join("HG-Launcher");
    let test_dir = std::env::temp_dir().join("hg-live-offline-skin");
    let _ = fs::remove_dir_all(&test_dir);
    fs::create_dir_all(&test_dir).unwrap();

    let runtimes = detect_java_runtimes(&live_data_dir);
    let java_path = runtimes.first().expect("No Java runtime").path.clone();

    let db = LauncherDatabase::open(&test_dir).unwrap();
    ensure_default_skin(&db, &test_dir).unwrap();
    let acc = create_offline_account(&db, "HattodiVerify").unwrap();
    let skin = db
        .list_skins(false)
        .unwrap()
        .into_iter()
        .find(|s| s.id == DEFAULT_SKIN_ID)
        .unwrap();

    let game_dir = test_dir.join("instances").join("Fabric_1.21.11_Skins");
    let mut inst = Installation {
        id: "fabric_12111_skins".into(),
        name: "Fabric 1.21.11 OfflineSkin Test".into(),
        version_id: "1.21.11".into(),
        base_version: "1.21.11".into(),
        loader_type: LoaderType::Fabric,
        loader_version: None,
        game_dir: game_dir.to_string_lossy().to_string(),
        java_path: Some(java_path),
        memory_mb: 2048,
        gc_type: GcType::G1GC,
        jvm_preset: Some(JvmPresetId::HgG1gc),
        jvm_args: String::new(),
        resolution_width: 854,
        resolution_height: 480,
        performance_mode: PerformanceMode::Balanced,
        icon: "emerald".into(),
        last_played_at: None,
        created_at: 0,
        is_installed: false,
        integrity_status: "unknown".into(),
    };

    // Verify incompatible loader guard (Forge must be rejected cleanly)
    let mut forge_inst = inst.clone();
    forge_inst.loader_type = LoaderType::Forge;
    assert!(rt
        .block_on(install_offline_skin_support(&client, &forge_inst))
        .is_err());

    // 1. Install Fabric 1.21.11
    rt.block_on(install_installation(&client, &test_dir, &mut inst, 8, None))
        .expect("Failed to install Fabric 1.21.11");

    // 2. Install OfflineSkins + Fabric API & apply offline skin
    let installed_jars = rt
        .block_on(install_offline_skin_support(&client, &inst))
        .expect("Failed to install OfflineSkins");
    println!("[OFFLINE SKIN] Installed JARs: {:?}", installed_jars);
    assert!(!installed_jars.is_empty());

    apply_offline_skin_to_instance(&inst, &acc, &skin).expect("Failed to apply offline skin");
    let status = inspect_offline_skin_status(Some(&inst), Some(&acc), Some(&skin));
    println!("[OFFLINE SKIN STATUS] {:?}", status);
    assert!(status.ready_to_launch, "Expected ready_to_launch=true");
    assert!(game_dir
        .join("config/offlineskins/HattodiVerify.png")
        .is_file());
    assert!(game_dir.join("config/offlineskins/config.json").is_file());

    // 3. Launch Minecraft twice to verify both initial load & restart persistence
    for run in 1..=2 {
        println!("\n=== Launching Fabric 1.21.11 (Run {run}) ===");
        let mut child = launch_minecraft_process(&test_dir, &inst, &acc, "offline-token")
            .expect("Failed to launch Minecraft");
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (tx_line, rx_line) = std::sync::mpsc::channel::<String>();
        let tx_err = tx_line.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = tx_line.send(line);
            }
        });
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = tx_err.send(format!("[STDERR] {line}"));
            }
        });

        let mut saw_fabric = false;
        let mut saw_offlineskins = false;
        let mut saw_user = false;
        let deadline = Instant::now() + Duration::from_secs(35);
        while Instant::now() < deadline {
            while let Ok(line) = rx_line.try_recv() {
                if line.contains("Loading Minecraft 1.21.11") {
                    println!("[RUN {run}] {line}");
                    saw_fabric = true;
                }
                if line.contains("offline-skins")
                    || line.contains("OfflineSkins")
                    || line.contains("Offline Skins")
                {
                    println!("[RUN {run}] {line}");
                    saw_offlineskins = true;
                }
                if line.contains("Setting user: HattodiVerify") {
                    println!("[RUN {run}] {line}");
                    saw_user = true;
                }
            }
            if saw_fabric && saw_offlineskins && saw_user {
                break;
            }
            if let Some(st) = child.try_wait().unwrap() {
                println!("[RUN {run}] Exited early: {st}");
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let _ = child.kill();
        let _ = child.wait();
        assert!(saw_fabric, "Run {run}: Fabric did not start");
        assert!(
            saw_offlineskins,
            "Run {run}: offline-skins mod was not loaded"
        );
        assert!(saw_user, "Run {run}: Setting user: HattodiVerify not seen");
    }

    let _ = fs::remove_dir_all(&test_dir);
}
