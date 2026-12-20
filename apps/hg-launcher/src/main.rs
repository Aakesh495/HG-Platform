#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use hg_launcher::app::application::HgLauncherApp;
use hg_launcher::app::AppState;
use hg_launcher::utils::init_tracing;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../../assets/icon.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let log_dir = std::env::var("HG_LAUNCHER_DATA_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::config_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("HG-Launcher")
            })
            .join("logs");
        let _ = std::fs::create_dir_all(&log_dir);
        let crash_path = log_dir.join("launcher-crash.log");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&crash_path)
        {
            let ts = chrono::Utc::now().to_rfc3339();
            let _ = writeln!(f, "[{ts}] PANIC: {info}");
        }
        default_hook(info);
    }));
}

fn main() -> eframe::Result<()> {
    let started_at = Instant::now();
    install_panic_hook();
    init_tracing();

    let state = match AppState::initialize_with_start(started_at) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Failed to initialize HG-Launcher: {e}");
            let _ = rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("HG-Launcher Startup Error")
                .set_description(&format!(
                    "HG-Launcher could not initialize its local database:\n\n{e}\n\nYour existing profiles and Minecraft instances have not been deleted."
                ))
                .show();
            return Ok(());
        }
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("HG-Launcher — Rust Edition")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([980.0, 640.0]);

    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "HG-Launcher",
        options,
        Box::new(|cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            Ok(Box::new(HgLauncherApp::new(state)))
        }),
    )
}
