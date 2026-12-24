use crate::app::{AppEvent, AppState};
use crate::core::calculate_recommended_heap_mb;
use crate::database::models::ThemePreset;
use crate::minecraft::install_adoptium_temurin;
use crate::ui::accounts::render_accounts;
use crate::ui::components::{paint_hg_hex_logo, primary_button, secondary_button, status_pill};
use crate::ui::theme::{card_frame, page_header, pill_badge, HgPalette};
use egui::{Color32, RichText, Ui, Vec2};

const SETTINGS_CATEGORIES: [&str; 11] = [
    "General",
    "Appearance",
    "Minecraft",
    "Java",
    "Memory",
    "Performance",
    "Downloads",
    "Network",
    "Advanced",
    "Accounts",
    "About",
];

pub fn render_settings(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    ui.horizontal(|ui| {
        page_header(
            ui,
            "Settings",
            "Configure appearance, Java runtimes, memory allocation, downloads, network, and accounts",
            pal,
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if primary_button(ui, "Save All Settings", Vec2::new(146.0, 34.0), pal).clicked() {
                match state.save_current_settings() {
                    Ok(()) => state.notify("Settings saved & encrypted securely!", false),
                    Err(e) => state.notify(format!("Save failed: {e}"), true),
                }
            }
        });
    });

    // Horizontal / Left-Rail Category Selector
    ui.horizontal_wrapped(|ui| {
        for (idx, cat) in SETTINGS_CATEGORIES.iter().enumerate() {
            let active = state.settings_category == idx;
            let btn = egui::Button::new(RichText::new(*cat).size(12.5).strong().color(if active {
                Color32::WHITE
            } else {
                pal.muted
            }))
            .fill(if active { pal.accent_dim } else { pal.panel })
            .stroke(egui::Stroke::new(
                1.0_f32,
                if active { pal.accent } else { pal.border },
            ))
            .min_size(Vec2::new(92.0, 30.0));
            if ui.add(btn).clicked() {
                state.settings_category = idx;
            }
        }
    });
    ui.add_space(10.0);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| match state.settings_category {
            0 => render_cat_general(ui, state, pal),
            1 => render_cat_appearance(ui, state, pal),
            2 => render_cat_minecraft(ui, state, pal),
            3 => render_cat_java(ui, state, pal),
            4 => render_cat_memory(ui, state, pal),
            5 => render_cat_performance(ui, state, pal),
            6 => render_cat_downloads(ui, state, pal),
            7 => render_cat_network(ui, state, pal),
            8 => render_cat_advanced(ui, state, pal),
            9 => render_accounts(ui, state, pal),
            _ => render_cat_about(ui, state, pal),
        });
}

fn render_cat_general(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    card_frame(pal).show(ui, |ui| {
        ui.label(
            RichText::new("General & Startup Behavior")
                .size(16.0)
                .strong()
                .color(pal.text),
        );
        ui.add_space(8.0);
        ui.checkbox(
            &mut state.settings.minimize_on_launch,
            "Minimize launcher when Minecraft starts",
        );
        ui.checkbox(
            &mut state.settings.auto_check_updates,
            "Automatically check for launcher updates (when HTTPS feed & keys are configured)",
        );
        ui.checkbox(
            &mut state.settings.launch_on_startup,
            "Launch HG-Launcher on Windows startup",
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("On Window Close:").color(pal.text));
            for (val, lbl) in [
                ("exit", "Exit Launcher"),
                ("tray", "Minimize to Background"),
            ] {
                ui.selectable_value(&mut state.settings.close_behavior, val.to_string(), lbl);
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Data Directory:").color(pal.muted));
            ui.label(
                RichText::new(&state.settings.launcher_data_dir)
                    .small()
                    .color(pal.text),
            );
            if secondary_button(ui, "Open Folder", Vec2::new(104.0, 28.0), pal).clicked() {
                let _ = open::that(&state.data_dir);
            }
        });
    });

    ui.add_space(8.0);
    card_frame(pal).show(ui, |ui| {
        ui.label(
            RichText::new("Signed Launcher Updates (Fail-Closed)")
                .size(16.0)
                .strong()
                .color(pal.text),
        );
        ui.add_space(6.0);
        let last_checked = state
            .settings
            .last_update_check_at
            .map(hg_logging::format_unix_millis_utc)
            .unwrap_or_else(|| "Never".to_owned());
        ui.label(
            RichText::new(format!("Last checked: {last_checked}"))
                .small()
                .color(pal.muted),
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Manifest URL (HTTPS):").small().color(pal.muted));
            ui.add(
                egui::TextEdit::singleline(&mut state.update_feed_url)
                    .hint_text("https://... (empty until official feed is provisioned)")
                    .desired_width(320.0),
            );
            let btn_lbl = if state.update_checking {
                "Checking..."
            } else {
                "Check for Updates"
            };
            if primary_button(ui, btn_lbl, Vec2::new(146.0, 28.0), pal).clicked()
                && !state.update_checking
            {
                let url = state.update_feed_url.trim().to_owned();
                if url.is_empty() {
                    let _ = state.tx.send(AppEvent::UpdateCheckFinished {
                        checked_at_ms: None,
                        state: hg_platform_core::UpdateCheckState::Error {
                            reason: "No HTTPS manifest URL configured; production signing keys are not embedded in this build.".to_owned(),
                        },
                    });
                } else {
                    state.update_checking = true;
                    state.update_check_state = Some(hg_platform_core::UpdateCheckState::Checking);
                    let client = state.http.clone();
                    let tx = state.tx.clone();
                    state.runtime.spawn(async move {
                        let now_ms = hg_logging::unix_millis_now();
                        let now_secs = (now_ms / 1000).max(0) as u64;
                        let ring = hg_security::TrustedKeyRing::new();
                        let policy = hg_security::VerificationPolicy::at(now_secs);
                        let outcome = hg_network::fetch_and_verify_release_manifest(
                            &client, &url, &ring, &policy,
                        )
                        .await;
                        let next_state = match outcome {
                            Ok(manifest) => {
                                let current = env!("CARGO_PKG_VERSION");
                                if manifest.version == current {
                                    hg_platform_core::UpdateCheckState::UpToDate {
                                        checked_version: manifest.version,
                                    }
                                } else {
                                    hg_platform_core::UpdateCheckState::UpdateAvailable {
                                        version: manifest.version,
                                        channel: manifest.channel,
                                        release_notes_url: manifest.release_notes_url,
                                    }
                                }
                            }
                            Err(e) => hg_platform_core::UpdateCheckState::Error {
                                reason: e.to_string(),
                            },
                        };
                        let _ = tx.send(AppEvent::UpdateCheckFinished {
                            checked_at_ms: Some(now_ms),
                            state: next_state,
                        });
                    });
                }
            }
        });
        if let Some(st) = &state.update_check_state {
            ui.add_space(4.0);
            match st {
                hg_platform_core::UpdateCheckState::Idle => {}
                hg_platform_core::UpdateCheckState::Checking => {
                    ui.label(
                        RichText::new("Fetching and verifying signed release manifest...")
                            .small()
                            .color(pal.muted),
                    );
                }
                hg_platform_core::UpdateCheckState::UpToDate { checked_version } => {
                    status_pill(ui, "UP TO DATE", pal.success, pal);
                    ui.label(
                        RichText::new(format!("Verified manifest v{checked_version} matches current build."))
                            .small()
                            .color(pal.text),
                    );
                }
                hg_platform_core::UpdateCheckState::UpdateAvailable {
                    version,
                    channel,
                    release_notes_url,
                } => {
                    status_pill(ui, "UPDATE AVAILABLE", pal.info, pal);
                    ui.label(
                        RichText::new(format!(
                            "Verified v{version} ({channel}) — review before installing (never auto-executes)."
                        ))
                        .small()
                        .color(pal.text),
                    );
                    if let Some(notes_url) = release_notes_url {
                        if notes_url.starts_with("https://")
                            && secondary_button(ui, "Release Notes", Vec2::new(112.0, 24.0), pal)
                                .clicked()
                        {
                            let _ = open::that(notes_url);
                        }
                    }
                }
                hg_platform_core::UpdateCheckState::Error { reason } => {
                    ui.horizontal_wrapped(|ui| {
                        status_pill(ui, "FAIL-CLOSED", pal.warning, pal);
                        ui.label(RichText::new(reason).small().color(pal.muted));
                    });
                }
            }
        }
    });
}

fn render_cat_appearance(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    card_frame(pal).show(ui, |ui| {
        ui.label(
            RichText::new("Theme & Accent Configuration")
                .size(16.0)
                .strong()
                .color(pal.text),
        );
        ui.add_space(8.0);
        ui.label(RichText::new("Theme Preset:").small().color(pal.muted));
        ui.horizontal_wrapped(|ui| {
            for (preset, label) in [
                (ThemePreset::ElectricNavy, "Electric Navy (Official)"),
                (ThemePreset::EmeraldObsidian, "Emerald Obsidian"),
                (ThemePreset::CyanHorizon, "Cyan Horizon"),
                (ThemePreset::AmethystNight, "Amethyst Night"),
                (ThemePreset::CrimsonForge, "Crimson Forge"),
            ] {
                if ui
                    .selectable_label(state.settings.theme_preset == preset, label)
                    .clicked()
                {
                    state.settings.theme_preset = preset;
                    let _ = state.save_current_settings();
                }
            }
        });

        ui.add_space(8.0);
        ui.label(
            RichText::new("Accent Colour (Electric Navy theme):")
                .small()
                .color(pal.muted),
        );
        ui.horizontal_wrapped(|ui| {
            for (hex, name) in [
                ("#2685FF", "Electric Blue"),
                ("#53A5FF", "Sky Blue"),
                ("#35D399", "Emerald"),
                ("#A855F7", "Amethyst"),
                ("#FBBF24", "Amber"),
            ] {
                if ui
                    .selectable_label(state.settings.theme_accent.eq_ignore_ascii_case(hex), name)
                    .clicked()
                {
                    state.settings.theme_accent = hex.to_string();
                    let _ = state.save_current_settings();
                }
            }
            ui.add(
                egui::TextEdit::singleline(&mut state.settings.theme_accent)
                    .desired_width(90.0)
                    .hint_text("#2685FF"),
            );
        });

        ui.add_space(8.0);
        ui.checkbox(
            &mut state.settings.sidebar_collapsed,
            "Compact collapsed sidebar",
        );
        ui.checkbox(
            &mut state.settings.reduced_motion,
            "Reduced motion (disable UI transitions)",
        );
    });
}

fn render_cat_minecraft(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    card_frame(pal).show(ui, |ui| {
        ui.label(
            RichText::new("Minecraft Preferences")
                .size(16.0)
                .strong()
                .color(pal.text),
        );
        ui.add_space(8.0);
        ui.checkbox(
            &mut state.settings.show_snapshots,
            "Show snapshot and experimental versions in Versions",
        );
        ui.add_space(6.0);
        if let Some(mut inst) = state.selected_installation().cloned() {
            ui.label(
                RichText::new(format!("Active Profile Settings — {}", inst.name))
                    .strong()
                    .color(pal.accent_secondary),
            );
            ui.horizontal(|ui| {
                ui.label("Window Width:");
                ui.add(egui::DragValue::new(&mut inst.resolution_width).range(640..=3840));
                ui.label("Height:");
                ui.add(egui::DragValue::new(&mut inst.resolution_height).range(480..=2160));
                if primary_button(ui, "Apply Resolution", Vec2::new(130.0, 28.0), pal).clicked() {
                    let _ = state.db.upsert_installation(&inst);
                    state.refresh_all_db();
                    state.notify("Updated profile game resolution.", false);
                }
            });
        }
    });
}

fn render_cat_java(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    card_frame(pal).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Java Runtimes")
                    .size(16.0)
                    .strong()
                    .color(pal.text),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if primary_button(ui, "Install Temurin Java 21", Vec2::new(172.0, 30.0), pal)
                    .clicked()
                {
                    let c = state.http.clone();
                    let dd = state.data_dir.clone();
                    let tx = state.tx.clone();
                    state.notify("Downloading Adoptium Temurin Java 21...", false);
                    state.runtime.spawn(async move {
                        match install_adoptium_temurin(&c, &dd, 21).await {
                            Ok(rt) => {
                                let _ = tx.send(AppEvent::Toast(
                                    format!("Installed Java {} ({})", rt.version, rt.vendor),
                                    false,
                                ));
                                let _ = tx.send(AppEvent::RefreshAll);
                            }
                            Err(e) => {
                                let _ = tx.send(AppEvent::Toast(
                                    format!("Java install failed: {e}"),
                                    true,
                                ));
                            }
                        }
                    });
                }
                if secondary_button(ui, "Rescan Java", Vec2::new(104.0, 30.0), pal).clicked() {
                    state.rescan_java_async();
                    state.notify("Scanning system Java runtimes...", false);
                }
            });
        });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Default Java Path (optional):");
            ui.add(
                egui::TextEdit::singleline(&mut state.settings.default_java_path)
                    .hint_text("Auto-select per Minecraft version")
                    .desired_width(340.0),
            );
        });
        ui.add_space(8.0);
        for rt in &state.java_runtimes {
            ui.horizontal(|ui| {
                pill_badge(
                    ui,
                    &format!("JAVA {}", rt.major_version),
                    pal.accent_dim,
                    Color32::WHITE,
                );
                ui.label(
                    RichText::new(format!("{} ({}) — {}", rt.vendor, rt.architecture, rt.path))
                        .small()
                        .color(pal.muted),
                );
            });
            ui.add_space(2.0);
        }
    });
}

fn render_cat_memory(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    let rec_mb = calculate_recommended_heap_mb(
        state.hardware.total_ram_mb,
        state.hardware.available_ram_mb,
        true,
    );
    card_frame(pal).show(ui, |ui| {
        ui.label(
            RichText::new("Memory & Heap Allocation")
                .size(16.0)
                .strong()
                .color(pal.text),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "System RAM: {} MB total ({} MB available)  •  Recommended modded heap: {} MB",
                state.hardware.total_ram_mb, state.hardware.available_ram_mb, rec_mb
            ))
            .small()
            .color(pal.muted),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label("Default Memory (MB):");
            ui.add(egui::Slider::new(
                &mut state.settings.default_memory_mb,
                1024..=16384,
            ));
            if secondary_button(ui, "Use Recommended", Vec2::new(136.0, 28.0), pal).clicked() {
                state.settings.default_memory_mb = rec_mb;
            }
        });
    });
}

fn render_cat_performance(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    card_frame(pal).show(ui, |ui| {
        ui.label(
            RichText::new("Launcher & Process Performance")
                .size(16.0)
                .strong()
                .color(pal.text),
        );
        ui.add_space(8.0);
        ui.checkbox(
            &mut state.settings.eco_mode_on_game_run,
            "Enable launcher Eco Mode while Minecraft is running",
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Game Process Priority:");
            for p in ["Normal", "AboveNormal", "High"] {
                ui.selectable_value(
                    &mut state.settings.windows_opt.process_priority,
                    p.to_string(),
                    p,
                );
            }
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new(&state.settings.windows_opt.game_mode_guidance)
                .small()
                .color(pal.muted),
        );
    });
}

fn render_cat_downloads(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    card_frame(pal).show(ui, |ui| {
        ui.label(RichText::new("Download Engine").size(16.0).strong().color(pal.text));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label("Concurrent Download Threads:");
            ui.add(egui::Slider::new(&mut state.settings.concurrent_downloads, 1..=16));
        });
        ui.label(
            RichText::new("Higher values speed up Mojang asset & library downloads; lower values reduce bandwidth contention.")
                .small()
                .color(pal.muted),
        );
    });
}

fn render_cat_network(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    card_frame(pal).show(ui, |ui| {
        ui.label(
            RichText::new("Network, API Keys & Authentication (DPAPI Encrypted)")
                .size(16.0)
                .strong()
                .color(pal.text),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label("Request Timeout (sec):");
            ui.add(egui::Slider::new(
                &mut state.settings.network_timeout_secs,
                15..=180,
            ));
        });
        ui.horizontal(|ui| {
            ui.label("HTTP Proxy URL (optional):");
            ui.add(
                egui::TextEdit::singleline(&mut state.settings.proxy_url)
                    .hint_text("http://127.0.0.1:8080")
                    .desired_width(260.0),
            );
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Microsoft Client ID:");
            ui.add(
                egui::TextEdit::singleline(&mut state.settings.ms_client_id).desired_width(280.0),
            );
        });
        ui.horizontal(|ui| {
            ui.label("CurseForge API Key:");
            ui.add(
                egui::TextEdit::singleline(&mut state.settings.curse_forge_api_key)
                    .password(true)
                    .desired_width(280.0),
            );
        });
    });
}

fn render_cat_advanced(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    card_frame(pal).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Launcher Diagnostics & Logs (Redacted)")
                    .size(16.0)
                    .strong()
                    .color(pal.text),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if secondary_button(ui, "Clear Logs", Vec2::new(96.0, 28.0), pal).clicked() {
                    state.logs.clear();
                }
                if secondary_button(ui, "Open Data Dir", Vec2::new(112.0, 28.0), pal).clicked() {
                    let _ = open::that(&state.data_dir);
                }
            });
        });
        ui.add_space(8.0);
        for entry in state.logs.list().iter().rev().take(20) {
            ui.horizontal(|ui| {
                status_pill(
                    ui,
                    &entry.level,
                    if entry.level == "ERROR" {
                        pal.danger
                    } else {
                        pal.accent_secondary
                    },
                    pal,
                );
                ui.label(RichText::new(&entry.message).small().color(pal.muted));
            });
        }
    });
}

fn render_cat_about(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    card_frame(pal).show(ui, |ui| {
        ui.horizontal(|ui| {
            let (logo_rect, _) = ui.allocate_exact_size(Vec2::splat(76.0), egui::Sense::hover());
            paint_hg_hex_logo(ui.painter(), logo_rect, pal);
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("HG Platform — Desktop Launcher").size(20.0).strong().color(pal.text));
                ui.label(RichText::new(format!("Version {} • Crafted by HATTODI", env!("CARGO_PKG_VERSION"))).size(13.0).color(pal.accent_secondary));
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Native Rust Windows gaming platform & launcher powered by eframe/egui, Tokio, SQLite WAL, Windows DPAPI, and an isolated native runtime.")
                        .small()
                        .color(pal.muted),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Shortcuts: Ctrl+1..9 switch views • Esc closes popups/confirm dialogs. Note: OS screen-reader (accesskit) support is temporarily deferred on eframe 0.29 pending upstream upgrade.")
                        .small()
                        .color(pal.muted),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    status_pill(ui, "ED25519 + SHA-256", pal.success, pal);
                    let last = state
                        .settings
                        .last_update_check_at
                        .map(hg_logging::format_unix_millis_utc)
                        .unwrap_or_else(|| "Never".to_owned());
                    ui.label(
                        RichText::new(format!(
                            "Updates: fail-closed verifier connected in General Settings (last check: {last}; no auto-execution; production keys deferred)."
                        ))
                        .small()
                        .color(pal.muted),
                    );
                });
            });
        });
    });
}
