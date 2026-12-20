use hg_launcher::app::{AppEvent, AppState};
use hg_launcher::core::detect_hardware_specs_fast;
use hg_launcher::database::models::{
    GcType, Installation, JvmPresetId, LoaderType, PerformanceMode,
};
use hg_launcher::database::LauncherDatabase;
use hg_launcher::minecraft::{detect_java_runtimes, launch_minecraft_process_with_options};
use hg_launcher::skin_manager::{
    load_skin_rgba, paint_3d_skin_cached, prepare_skin_rgba, Skin3DPreviewState, DEFAULT_SKIN_BYTES,
};
use image::{Rgba, RgbaImage};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

#[test]
#[ignore]
fn verify_five_launches_and_world_playable() {
    let appdata = std::env::var("APPDATA").expect("APPDATA not set");
    let live_dir = PathBuf::from(&appdata).join("HG-Launcher");
    let hw = detect_hardware_specs_fast();
    let runtimes = detect_java_runtimes(&live_dir);
    assert!(!runtimes.is_empty(), "No Java runtimes detected");

    // Read DB via temp copy to avoid mutating live DB
    let tmp_db_dir = std::env::temp_dir().join("hg-launch-bench-db");
    let _ = std::fs::remove_dir_all(&tmp_db_dir);
    std::fs::create_dir_all(&tmp_db_dir).unwrap();
    std::fs::copy(
        live_dir.join("hg-launcher.db"),
        tmp_db_dir.join("hg-launcher.db"),
    )
    .unwrap();
    let db = LauncherDatabase::open(&tmp_db_dir).unwrap();
    let inst = db
        .list_installations()
        .unwrap()
        .into_iter()
        .find(|i| i.is_installed)
        .expect("No installed Minecraft profile found");
    let acc = db
        .list_accounts()
        .unwrap()
        .into_iter()
        .next()
        .expect("No account found");

    println!(
        "\n=== TEST C: 5 LAUNCHES ON '{}' (Java {}) ===",
        inst.name, runtimes[0].version
    );

    let mut prep_times = Vec::new();
    let mut win_times = Vec::new();
    let mut menu_times = Vec::new();

    for run in 1..=5 {
        let t0 = Instant::now();
        let mut child = launch_minecraft_process_with_options(
            &live_dir,
            &inst,
            &acc,
            "offline-token",
            &runtimes,
            hw.total_ram_mb,
            "Normal",
        )
        .unwrap_or_else(|e| panic!("Run {run} launch failed: {e}"));
        let prep_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let tx2 = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = tx2.send(format!("[ERR] {line}"));
            }
        });

        let mut win_ms = None;
        let mut menu_ms = None;
        let mut tail = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(45);
        while Instant::now() < deadline {
            while let Ok(line) = rx.try_recv() {
                if tail.len() >= 30 {
                    tail.remove(0);
                }
                tail.push(line.clone());
                if win_ms.is_none()
                    && (line.contains("LWJGL")
                        || line.contains("Backend library:")
                        || line.contains("Created window"))
                {
                    win_ms = Some(t0.elapsed().as_secs_f64() * 1000.0);
                }
                if menu_ms.is_none()
                    && (line.contains("Sound engine started")
                        || line.contains("OpenAL initialized"))
                {
                    menu_ms = Some(t0.elapsed().as_secs_f64() * 1000.0);
                }
            }
            if menu_ms.is_some() {
                // Keep alive 1.5s to ensure stability on main menu
                std::thread::sleep(Duration::from_millis(1500));
                if let Some(st) = child.try_wait().unwrap() {
                    panic!(
                        "Run {run} crashed after menu with {st}:\n{}",
                        tail.join("\n")
                    );
                }
                break;
            }
            if let Some(st) = child.try_wait().unwrap() {
                panic!(
                    "Run {run} exited prematurely with {st}:\n{}",
                    tail.join("\n")
                );
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let _ = child.kill();
        let _ = child.wait();

        let w = win_ms.unwrap_or_else(|| panic!("Run {run} did not initialize game window"));
        let m = menu_ms.unwrap_or_else(|| panic!("Run {run} did not reach main menu"));
        println!("Launch #{run}: prep={prep_ms:.1} ms | window={w:.0} ms | menu={m:.0} ms | OK");
        prep_times.push(prep_ms);
        win_times.push(w);
        menu_times.push(m);
    }

    let avg_prep = prep_times.iter().sum::<f64>() / prep_times.len() as f64;
    let avg_win = win_times.iter().sum::<f64>() / win_times.len() as f64;
    let avg_menu = menu_times.iter().sum::<f64>() / menu_times.len() as f64;
    println!(
        "5-Launch Averages: prep={avg_prep:.1} ms | window={avg_win:.0} ms | menu={avg_menu:.0} ms"
    );

    // Vanilla 26.3 launch + isolated copy of New World -> verify playable world
    println!("\n=== TEST C2: VANILLA 26.3 & WORLD PLAYABLE VERIFICATION ===");
    let world_test_dir = std::env::temp_dir().join("hg-world-verify");
    let _ = std::fs::remove_dir_all(&world_test_dir);
    let src_world = Path::new(&inst.game_dir).join("saves").join("New World");
    if src_world.is_dir() {
        copy_dir_recursive(&src_world, &world_test_dir.join("saves").join("New World")).unwrap();
    } else {
        std::fs::create_dir_all(&world_test_dir).unwrap();
    }

    let vanilla_inst = Installation {
        id: "vanilla-26-3-verify".into(),
        name: "Vanilla 26.3 Verify".into(),
        version_id: inst.base_version.clone(),
        base_version: inst.base_version.clone(),
        loader_type: LoaderType::Vanilla,
        loader_version: None,
        game_dir: world_test_dir.to_string_lossy().to_string(),
        java_path: inst.java_path.clone(),
        memory_mb: 2048,
        gc_type: GcType::G1GC,
        jvm_preset: Some(JvmPresetId::HgG1gc),
        jvm_args: "--quickPlaySingleplayer".to_string(),
        resolution_width: 854,
        resolution_height: 480,
        performance_mode: PerformanceMode::Balanced,
        icon: "emerald".into(),
        last_played_at: None,
        created_at: 0,
        is_installed: true,
        integrity_status: "ok".into(),
    };
    // Verify Vanilla launch_minecraft_process_with_options succeeds cleanly (using clean jvm_args)
    let mut vanilla_clean = vanilla_inst.clone();
    vanilla_clean.jvm_args = String::new();
    let t_van = Instant::now();
    let mut van_child = launch_minecraft_process_with_options(
        &live_dir,
        &vanilla_clean,
        &acc,
        "offline-token",
        &runtimes,
        hw.total_ram_mb,
        "Normal",
    )
    .expect("Vanilla 26.3 launch failed");
    let van_out = van_child.stdout.take().unwrap();
    let (vtx, vrx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in BufReader::new(van_out).lines().map_while(Result::ok) {
            let _ = vtx.send(line);
        }
    });
    let mut van_menu = false;
    let deadline = Instant::now() + Duration::from_secs(40);
    while Instant::now() < deadline {
        while let Ok(line) = vrx.try_recv() {
            if line.contains("Sound engine started") || line.contains("OpenAL initialized") {
                println!(
                    "Vanilla {} reached main menu in {:.0} ms!",
                    inst.base_version,
                    t_van.elapsed().as_secs_f64() * 1000.0
                );
                van_menu = true;
            }
        }
        if van_menu {
            break;
        }
        if let Some(st) = van_child.try_wait().unwrap() {
            panic!("Vanilla exited prematurely: {st}");
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let _ = van_child.kill();
    let _ = van_child.wait();
    assert!(
        van_menu,
        "Vanilla {} did not reach main menu",
        inst.base_version
    );

    // QuickPlay world verification on isolated Fabric copy
    let mod_world_dir = std::env::temp_dir().join("hg-mod-world-verify");
    let _ = std::fs::remove_dir_all(&mod_world_dir);
    std::fs::create_dir_all(&mod_world_dir).unwrap();
    if src_world.is_dir() {
        copy_dir_recursive(&src_world, &mod_world_dir.join("saves").join("New World")).unwrap();
    }
    let mods_src = Path::new(&inst.game_dir).join("mods");
    if mods_src.is_dir() {
        copy_dir_recursive(&mods_src, &mod_world_dir.join("mods")).unwrap();
    }
    let opts_src = Path::new(&inst.game_dir).join("options.txt");
    if opts_src.is_file() {
        let _ = std::fs::copy(&opts_src, mod_world_dir.join("options.txt"));
    }
    let mut world_inst = inst.clone();
    world_inst.game_dir = mod_world_dir.to_string_lossy().to_string();

    // Launch quickPlay check
    let t_qp = Instant::now();
    let ver_json_path = live_dir
        .join("minecraft")
        .join("versions")
        .join(&world_inst.version_id)
        .join(format!("{}.json", world_inst.version_id));
    assert!(ver_json_path.is_file());
    if src_world.is_dir() {
        let base_json: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(
                live_dir
                    .join("minecraft")
                    .join("versions")
                    .join(&world_inst.base_version)
                    .join(format!("{}.json", world_inst.base_version)),
            )
            .unwrap(),
        )
        .unwrap();
        let ver_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&ver_json_path).unwrap()).unwrap();
        let libs_dir = live_dir.join("minecraft").join("libraries");
        let mut cp = Vec::new();
        for doc in [&ver_json, &base_json] {
            if let Some(arr) = doc["libraries"].as_array() {
                for l in arr {
                    if !hg_launcher::minecraft::versions::evaluate_rules(l["rules"].as_array()) {
                        continue;
                    }
                    let rel = l["downloads"]["artifact"]["path"]
                        .as_str()
                        .map(String::from)
                        .or_else(|| {
                            l["name"]
                                .as_str()
                                .and_then(hg_launcher::minecraft::versions::maven_coords_to_path)
                        });
                    if let Some(r) = rel {
                        let p = libs_dir.join(r.replace('/', std::path::MAIN_SEPARATOR_STR));
                        if p.is_file() {
                            let s = p.to_string_lossy().to_string();
                            if !cp.contains(&s) {
                                cp.push(s);
                            }
                        }
                    }
                }
            }
        }
        cp.push(
            live_dir
                .join("minecraft")
                .join("versions")
                .join(&world_inst.base_version)
                .join(format!("{}.jar", world_inst.base_version))
                .to_string_lossy()
                .to_string(),
        );
        let natives_dir = live_dir
            .join("minecraft")
            .join("versions")
            .join(&world_inst.base_version)
            .join("natives");
        let natives_str = natives_dir.to_string_lossy().to_string();
        let mut qp_cmd = Command::new(&runtimes[0].path);
        qp_cmd
            .current_dir(&mod_world_dir)
            .args([
                "-Xmx3072M",
                "-Xms768M",
                "-XX:+UseG1GC",
                "-XX:+UnlockDiagnosticVMOptions",
                "-XX:-UseBASE64Intrinsics",
                "-DFabricMcEmu= net.minecraft.client.main.Main ",
                "-XX:StackShadowPages=32",
                "--enable-native-access=ALL-UNNAMED",
                "--add-exports",
                "java.base/jdk.internal.misc=ALL-UNNAMED",
                &format!("-Djava.library.path={natives_str}/java"),
                &format!("-Djna.tmpdir={natives_str}/jna"),
                &format!("-Dorg.lwjgl.system.SharedLibraryExtractPath={natives_str}/lwjgl"),
                &format!("-Dio.netty.native.workdir={natives_str}/netty"),
                "-cp",
                &cp.join(";"),
                ver_json["mainClass"].as_str().unwrap(),
                "--username",
                &acc.username,
                "--version",
                &world_inst.version_id,
                "--gameDir",
                &world_inst.game_dir,
                "--assetsDir",
                &live_dir.join("minecraft").join("assets").to_string_lossy(),
                "--assetIndex",
                base_json["assetIndex"]["id"].as_str().unwrap(),
                "--uuid",
                &acc.uuid,
                "--accessToken",
                "offline-token",
                "--userType",
                "legacy",
                "--versionType",
                "release",
                "--quickPlaySingleplayer",
                "New World",
            ])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());

        let mut qp_child = qp_cmd.spawn().expect("Failed to spawn quickPlay");
        let qp_out = qp_child.stdout.take().unwrap();
        let qp_err = qp_child.stderr.take().unwrap();
        let (qtx, qrx) = std::sync::mpsc::channel::<String>();
        let qtx2 = qtx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(qp_out).lines().map_while(Result::ok) {
                let _ = qtx.send(line);
            }
        });
        std::thread::spawn(move || {
            for line in BufReader::new(qp_err).lines().map_while(Result::ok) {
                let _ = qtx2.send(format!("[ERR] {line}"));
            }
        });
        let mut world_joined = false;
        let mut qp_tail = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            while let Ok(line) = qrx.try_recv() {
                if qp_tail.len() >= 40 {
                    qp_tail.remove(0);
                }
                qp_tail.push(line.clone());
                if line.contains("joined the game") || line.contains("logged in with entity id") {
                    println!(
                        "Play -> world playable confirmed in {:.0} ms | {line}",
                        t_qp.elapsed().as_secs_f64() * 1000.0
                    );
                    world_joined = true;
                }
            }
            if world_joined {
                std::thread::sleep(Duration::from_secs(2));
                if let Some(st) = qp_child.try_wait().unwrap() {
                    panic!(
                        "World session crashed right after joining: {st}\n{}",
                        qp_tail.join("\n")
                    );
                }
                break;
            }
            if let Some(st) = qp_child.try_wait().unwrap() {
                panic!("QuickPlay exited early: {st}\n{}", qp_tail.join("\n"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = qp_child.kill();
        let _ = qp_child.wait();
        assert!(
            world_joined,
            "World did not become playable within 60s. Tail:\n{}",
            qp_tail.join("\n")
        );
    }

    let _ = std::fs::remove_dir_all(&tmp_db_dir);
    let _ = std::fs::remove_dir_all(&world_test_dir);
    let _ = std::fs::remove_dir_all(&mod_world_dir);
}

#[test]
#[ignore]
fn verify_extended_stability() {
    use sysinfo::{Pid, ProcessesToUpdate, System};

    let tmp_dir = std::env::temp_dir().join("hg-stability-verify");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    let t0 = Instant::now();
    let mut state = AppState::initialize_with_start(t0).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && (!state.startup_context_ready || !state.java_scan_complete) {
        state.process_events();
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(state.startup_context_ready);

    let pid = Pid::from_u32(std::process::id());
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    let mem_start = sys.process(pid).map(|p| p.memory()).unwrap_or(0);

    // Repeatedly switch skins, models (classic/slim), transparent overlays, zoom, and rotate for 600 frames
    let ctx = egui::Context::default();
    let mut preview = Skin3DPreviewState::default();
    let default_rgba = prepare_skin_rgba(
        &image::load_from_memory(DEFAULT_SKIN_BYTES)
            .unwrap()
            .to_rgba8(),
    );
    let mut slim_rgba = RgbaImage::from_pixel(64, 64, Rgba([40, 120, 220, 255]));
    slim_rgba.put_pixel(40, 8, Rgba([255, 255, 0, 160]));
    let slim_rgba = prepare_skin_rgba(&slim_rgba);

    let live_hattodi = std::env::var("APPDATA")
        .ok()
        .map(|a| {
            PathBuf::from(a)
                .join("HG-Launcher")
                .join("skins")
                .join("imported")
        })
        .and_then(|d| {
            std::fs::read_dir(d).ok().and_then(|rd| {
                rd.filter_map(Result::ok)
                    .find(|e| e.file_name().to_string_lossy().contains("hattodi"))
                    .and_then(|e| load_skin_rgba(&e.path()))
            })
        });

    let render_t0 = Instant::now();
    for frame in 0..600 {
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let rect =
                    egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(380.0, 340.0));
                let use_slim = frame % 3 == 1;
                let (key, img_ref) = match frame % 3 {
                    0 => ("stab_default", &default_rgba),
                    1 => ("stab_slim_trans", &slim_rgba),
                    _ => (
                        "stab_hattodi",
                        live_hattodi.as_ref().unwrap_or(&default_rgba),
                    ),
                };
                preview.target_zoom = 0.7 + ((frame % 50) as f32) * 0.02;
                preview.step_animation(0.016, false, false);
                let ok = paint_3d_skin_cached(
                    ctx,
                    ui.painter(),
                    rect,
                    key,
                    || Some(img_ref.clone()),
                    use_slim,
                    &mut preview,
                );
                assert!(ok);
            });
        });
    }
    let render_ms = render_t0.elapsed().as_secs_f64() * 1000.0;

    // Simulate clean GameExited event and verify launcher state recovers cleanly
    let _ = state.tx.send(AppEvent::GameExited {
        code: Some(0),
        summary: None,
    });
    state.process_events();
    assert!(!state.game_running);

    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    let mem_end = sys.process(pid).map(|p| p.memory()).unwrap_or(0);
    let growth_mb = (mem_end as f64 - mem_start as f64) / (1024.0 * 1024.0);
    println!(
        "[STABILITY] 600 skin frames (switching skins/models/zoom/rotate) in {render_ms:.1} ms ({:.3} ms/frame) | mem_start={:.1} MB | mem_end={:.1} MB | delta={growth_mb:+.2} MB",
        render_ms / 600.0,
        mem_start as f64 / (1024.0 * 1024.0),
        mem_end as f64 / (1024.0 * 1024.0)
    );
    assert!(
        growth_mb < 32.0,
        "Unexpected memory growth during 600-frame stress test: {growth_mb:.2} MB"
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
