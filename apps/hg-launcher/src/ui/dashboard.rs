use crate::app::{AppEvent, AppState, NavTab};
use crate::core::analyze_smart_optimizer;
use crate::database::models::AccountType;
use crate::minecraft::{install_installation, launch_minecraft_process_instrumented};
use crate::skin_manager::paint_3d_skin_cached;
use crate::ui::components::{
    paint_icon, primary_button, secondary_button, stat_card, status_pill, IconKind,
};
use crate::ui::theme::{card_frame, elevated_card_frame, pill_badge, HgPalette};
use crate::utils::append_log_file;
use chrono::{DateTime, Local, Utc};
use egui::{Color32, Pos2, Rect, RichText, Rounding, Stroke, Ui, Vec2};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

const HERO_BANNER_BYTES: &[u8] = include_bytes!("../../../../assets/hero-banner.png");

fn format_timestamp_rel(ms: Option<i64>) -> String {
    let Some(ts) = ms else {
        return "Never played".to_string();
    };
    let Some(dt) = DateTime::from_timestamp_millis(ts) else {
        return "Unknown".to_string();
    };
    let local: DateTime<Local> = dt.into();
    local.format("%Y-%m-%d %H:%M").to_string()
}

fn ensure_hero_banner(ctx: &egui::Context, state: &mut AppState) {
    if state.hero_banner_tex.is_some() {
        return;
    }
    if let Ok(img) = image::load_from_memory(HERO_BANNER_BYTES) {
        let rgba = img.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        let color_img = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
        let tex = ctx.load_texture("hg_hero_banner", color_img, egui::TextureOptions::LINEAR);
        state.hero_banner_tex = Some(tex);
    }
}

pub fn render_dashboard(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    ensure_hero_banner(ui.ctx(), state);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Optional first-launch onboarding banner
            if !state.settings.onboarding_dismissed
                && (state.accounts.is_empty() || state.installations.is_empty())
            {
                elevated_card_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("Welcome to HG-Launcher Rust Edition")
                                    .size(15.5)
                                    .strong()
                                    .color(pal.accent_secondary),
                            );
                            ui.label(
                                RichText::new(
                                    "Get started in two quick steps: 1) Add an account (Microsoft or Offline), 2) Create or select a Minecraft profile.",
                                )
                                .size(12.0)
                                .color(pal.muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Dismiss").clicked() {
                                state.settings.onboarding_dismissed = true;
                                let _ = state.save_current_settings();
                            }
                            if state.installations.is_empty()
                                && primary_button(ui, "Create Profile", Vec2::new(120.0, 30.0), pal)
                                    .clicked()
                            {
                                state.active_tab = NavTab::Versions;
                            }
                            if state.accounts.is_empty()
                                && secondary_button(ui, "Add Account", Vec2::new(112.0, 30.0), pal)
                                    .clicked()
                            {
                                state.active_tab = NavTab::Accounts;
                            }
                        });
                    });
                });
                ui.add_space(12.0);
            }

            // HERO BANNER SECTION
            let hero_height = 248.0;
            let avail_w = ui.available_width();
            let (hero_rect, _) =
                ui.allocate_exact_size(Vec2::new(avail_w, hero_height), egui::Sense::hover());

            // Paint rounded hero background artwork
            ui.painter().rect(
                hero_rect,
                Rounding::same(14.0),
                pal.card,
                Stroke::new(1.0_f32, pal.border),
            );
            if let Some(tex) = &state.hero_banner_tex {
                let inner_rect = hero_rect.shrink(1.0);
                ui.painter().image(
                    tex.id(),
                    inner_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
                // Crisp dark scrim on left for guaranteed WCAG contrast
                let scrim_rect = Rect::from_min_max(
                    inner_rect.min,
                    Pos2::new(inner_rect.left() + inner_rect.width() * 0.62, inner_rect.bottom()),
                );
                ui.painter().rect_filled(
                    scrim_rect,
                    Rounding::same(13.0),
                    Color32::from_rgba_unmultiplied(8, 13, 24, 155),
                );
            }

            // Hero overlay UI
            let content_rect = hero_rect.shrink2(Vec2::new(24.0, 20.0));
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(content_rect), |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width((content_rect.width() - 180.0).max(340.0));
                        ui.horizontal(|ui| {
                            pill_badge(
                                ui,
                                "MINECRAFT: JAVA EDITION",
                                pal.accent_dim,
                                Color32::WHITE,
                            );
                            if let Some(inst) = state.selected_installation() {
                                pill_badge(
                                    ui,
                                    &inst.loader_type.label().to_uppercase(),
                                    pal.card_elevated,
                                    pal.accent_secondary,
                                );
                                pill_badge(ui, &inst.base_version, pal.card, pal.text);
                            }
                        });

                        ui.add_space(10.0);

                        let inst_opt = state.selected_installation().cloned();
                        if let Some(inst) = inst_opt {
                            let is_installing =
                                state.installing_keys.contains(&format!("inst:{}", inst.id));

                            ui.label(
                                RichText::new(&inst.name)
                                    .size(28.0)
                                    .strong()
                                    .color(pal.text),
                            );

                            let is_booting = state.launch_in_progress
                                || (state.game_running && !state.game_window_ready);
                            let elapsed_secs = state
                                .game_launch_started_at
                                .map(|t| t.elapsed().as_secs_f32())
                                .unwrap_or(0.0);

                            ui.horizontal_wrapped(|ui| {
                                let (ready_text, ready_col) = if is_booting {
                                    ("STARTING MINECRAFT...", pal.accent_secondary)
                                } else if state.game_running {
                                    ("RUNNING", pal.success)
                                } else if is_installing {
                                    ("INSTALLING...", pal.accent_secondary)
                                } else if inst.is_installed {
                                    ("READY TO LAUNCH", pal.success)
                                } else {
                                    ("NOT INSTALLED", pal.warning)
                                };
                                status_pill(ui, ready_text, ready_col, pal);
                                ui.label(
                                    RichText::new(format!(
                                        "Last played: {}  •  {} MB RAM  •  {}",
                                        format_timestamp_rel(inst.last_played_at),
                                        inst.memory_mb,
                                        inst.performance_mode.label()
                                    ))
                                    .size(12.0)
                                    .color(pal.muted),
                                );
                            });

                            ui.add_space(16.0);

                            ui.horizontal(|ui| {
                                let play_label = if is_booting {
                                    format!("STARTING... ({elapsed_secs:.1}s)")
                                } else if state.game_running {
                                    "MINECRAFT RUNNING".to_string()
                                } else if is_installing {
                                    "INSTALLING...".to_string()
                                } else if !inst.is_installed {
                                    "INSTALL & PLAY".to_string()
                                } else {
                                    "PLAY NOW".to_string()
                                };
                                let play_btn = egui::Button::new(
                                    RichText::new(&play_label)
                                        .size(15.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(if state.game_running || state.launch_in_progress || is_installing {
                                    pal.card_elevated
                                } else {
                                    pal.accent
                                })
                                .stroke(Stroke::new(1.2_f32, pal.accent_secondary))
                                .rounding(Rounding::same(10.0))
                                .min_size(Vec2::new(196.0, 44.0));

                                if ui
                                    .add_enabled(!state.game_running && !state.launch_in_progress && !is_installing, play_btn)
                                    .clicked()
                                {
                                    if !inst.is_installed {
                                        trigger_install(state, inst.clone());
                                    } else {
                                        trigger_launch(state, inst.clone());
                                    }
                                }

                                if secondary_button(
                                    ui,
                                    "Switch Profile",
                                    Vec2::new(128.0, 44.0),
                                    pal,
                                )
                                .clicked()
                                {
                                    state.active_tab = NavTab::Installations;
                                }

                                if secondary_button(
                                    ui,
                                    "Performance",
                                    Vec2::new(118.0, 44.0),
                                    pal,
                                )
                                .clicked()
                                {
                                    state.active_tab = NavTab::Performance;
                                }
                            });

                            if is_booting {
                                ui.add_space(8.0);
                                let stage = if state.launch_stage.is_empty() {
                                    "Preparing launch...".to_string()
                                } else {
                                    state.launch_stage.clone()
                                };
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(
                                        RichText::new(format!("{stage} ({elapsed_secs:.1}s)"))
                                            .size(12.0)
                                            .strong()
                                            .color(pal.accent_secondary),
                                    );
                                });
                                ui.add(
                                    egui::ProgressBar::new(state.launch_progress.clamp(0.05, 1.0))
                                        .fill(pal.accent)
                                        .desired_height(6.0)
                                        .desired_width(452.0),
                                );
                                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                            }
                        } else {
                            ui.label(
                                RichText::new("No Profile Selected")
                                    .size(26.0)
                                    .strong()
                                    .color(pal.text),
                            );
                            ui.label(
                                RichText::new(
                                    "Create a Vanilla, Fabric, Quilt, Forge, or NeoForge profile to launch Minecraft.",
                                )
                                .size(13.0)
                                .color(pal.muted),
                            );
                            ui.add_space(16.0);
                            if primary_button(ui, "Create First Profile", Vec2::new(186.0, 42.0), pal)
                                .clicked()
                            {
                                state.active_tab = NavTab::Versions;
                            }
                        }
                    });

                    // Right side: Live 3D Skin Character Preview
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (skin_rect, skin_resp) =
                            ui.allocate_exact_size(Vec2::new(140.0, 204.0), egui::Sense::click());
                        ui.painter().rect(
                            skin_rect,
                            12.0,
                            Color32::from_rgba_unmultiplied(10, 18, 32, 165),
                            Stroke::new(1.0_f32, pal.border),
                        );
                        if let Some(skin) = state.active_skin().cloned() {
                            let dt = ui.input(|i| i.stable_dt);
                            if state.skin_3d.step_animation(dt, false, state.settings.reduced_motion) {
                                ui.ctx().request_repaint();
                            }
                            let cache_key = format!("skin:{}:{}", skin.id, skin.sha256);
                            let painter = ui.painter().with_clip_rect(skin_rect.shrink(2.0));
                            paint_3d_skin_cached(
                                ui.ctx(),
                                &painter,
                                skin_rect.shrink(12.0),
                                &cache_key,
                                || crate::skin_manager::load_skin_rgba(Path::new(&skin.file_path)),
                                skin.model == "slim",
                                &mut state.skin_3d,
                            );
                        }
                        if skin_resp.clicked() {
                            state.active_tab = NavTab::Skins;
                        }
                        skin_resp.on_hover_text("Click to open Skin Studio");
                    });
                });
            });

            ui.add_space(14.0);

            // DASHBOARD STATISTICS ROW (5 Real-Data Cards)
            let installed_count = state.installations.iter().filter(|i| i.is_installed).count();
            let total_profiles = state.installations.len();
            let mod_count = state.installed_mods.len();
            let pack_count =
                state.installed_resourcepacks.len() + state.installed_shaders.len();

            let active_inst = state.selected_installation().cloned();
            let active_name = active_inst
                .as_ref()
                .map(|i| i.name.clone())
                .unwrap_or_else(|| "None".to_string());
            let active_sub = active_inst
                .as_ref()
                .map(|i| format!("{} {}", i.base_version, i.loader_type.label()))
                .unwrap_or_else(|| "No profile".to_string());
            let ram_mb = active_inst
                .as_ref()
                .map(|i| i.memory_mb)
                .unwrap_or(state.settings.default_memory_mb);
            let perf_label = active_inst
                .as_ref()
                .map(|i| i.performance_mode.label())
                .unwrap_or("Balanced");
            let core_mods_count = active_inst
                .as_ref()
                .map(|i| analyze_smart_optimizer(i, &state.hardware).core_installed_count)
                .unwrap_or(0);

            ui.columns(5, |cols| {
                stat_card(
                    &mut cols[0],
                    "INSTALLED VERSIONS",
                    &format!("{installed_count} / {total_profiles}"),
                    "Ready / Total profiles",
                    pal.accent,
                    pal,
                );
                stat_card(
                    &mut cols[1],
                    "INSTALLED MODS",
                    &mod_count.to_string(),
                    &format!("{pack_count} pack(s) in active profile"),
                    pal.accent_secondary,
                    pal,
                );
                stat_card(
                    &mut cols[2],
                    "ACTIVE PROFILE",
                    &active_name,
                    &active_sub,
                    pal.success,
                    pal,
                );
                stat_card(
                    &mut cols[3],
                    "RAM ALLOCATION",
                    &format!("{ram_mb} MB"),
                    &format!("{} MB system total", state.hardware.total_ram_mb),
                    pal.info,
                    pal,
                );
                stat_card(
                    &mut cols[4],
                    "PERFORMANCE",
                    perf_label,
                    &format!("{core_mods_count}/3 core FPS mods"),
                    if core_mods_count >= 3 {
                        pal.success
                    } else {
                        pal.warning
                    },
                    pal,
                );
            });

            ui.add_space(14.0);

            // MIDDLE GRID: Recent Activity & Quick Actions
            ui.columns(2, |cols| {
                // Recent Activity (Actual application events & logs)
                card_frame(pal).show(&mut cols[0], |ui| {
                    ui.set_min_height(210.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Recent Activity").size(15.5).strong().color(pal.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{} event(s)", state.notifications.len()))
                                    .small()
                                    .color(pal.muted),
                            );
                        });
                    });
                    ui.add_space(6.0);

                    if state.notifications.is_empty() {
                        let recent_logs = state.logs.list();
                        if recent_logs.is_empty() {
                            ui.label(
                                RichText::new("No activity recorded yet. Launch Minecraft or install a mod to see history here.")
                                    .small()
                                    .color(pal.muted),
                            );
                        } else {
                            for entry in recent_logs.iter().rev().take(6) {
                                ui.horizontal(|ui| {
                                    pill_badge(
                                        ui,
                                        &entry.level,
                                        pal.card_elevated,
                                        if entry.level == "ERROR" {
                                            pal.danger
                                        } else {
                                            pal.accent_secondary
                                        },
                                    );
                                    ui.label(RichText::new(&entry.message).small().color(pal.text));
                                });
                                ui.add_space(3.0);
                            }
                        }
                    } else {
                        for n in state.notifications.iter().take(6) {
                            ui.horizontal(|ui| {
                                let badge_col = match n.notif_type.as_str() {
                                    "error" => pal.danger,
                                    "launch" | "install" => pal.success,
                                    _ => pal.accent_secondary,
                                };
                                pill_badge(
                                    ui,
                                    &n.notif_type.to_uppercase(),
                                    Color32::from_rgba_unmultiplied(
                                        badge_col.r(),
                                        badge_col.g(),
                                        badge_col.b(),
                                        32,
                                    ),
                                    badge_col,
                                );
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(&n.title)
                                            .size(12.5)
                                            .strong()
                                            .color(pal.text),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "{} • {}",
                                            n.message,
                                            format_timestamp_rel(Some(n.timestamp))
                                        ))
                                        .size(11.0)
                                        .color(pal.muted),
                                    );
                                });
                            });
                            ui.add_space(4.0);
                        }
                    }
                });

                // Quick Actions
                card_frame(pal).show(&mut cols[1], |ui| {
                    ui.set_min_height(210.0);
                    ui.label(RichText::new("Quick Actions").size(15.5).strong().color(pal.text));
                    ui.label(
                        RichText::new("Jump directly into core customization and optimization workflows")
                            .size(11.5)
                            .color(pal.muted),
                    );
                    ui.add_space(10.0);

                    let actions = [
                        ("Browse Mods", "Modrinth & CurseForge catalog", IconKind::Marketplace, NavTab::ModrinthStore),
                        ("Change Skin", "3D viewer & online skin search", IconKind::Skins, NavTab::Skins),
                        ("Optimize Game", "FPS presets, GPU & JVM tuning", IconKind::Performance, NavTab::Performance),
                        ("Open Settings", "Java, memory & theme options", IconKind::Settings, NavTab::Settings),
                    ];

                    for chunk in actions.chunks(2) {
                        ui.columns(2, |qcols| {
                            for (idx, (title, desc, icon, target_tab)) in chunk.iter().enumerate() {
                                let (rect, resp) = qcols[idx].allocate_exact_size(
                                    Vec2::new(qcols[idx].available_width(), 64.0),
                                    egui::Sense::click(),
                                );
                                qcols[idx].painter().rect(
                                    rect,
                                    10.0,
                                    if resp.hovered() {
                                        Color32::from_rgb(28, 46, 76)
                                    } else {
                                        pal.panel
                                    },
                                    Stroke::new(
                                        1.0_f32,
                                        if resp.hovered() {
                                            pal.accent
                                        } else {
                                            pal.border
                                        },
                                    ),
                                );
                                let ic_center = Pos2::new(rect.left() + 24.0, rect.center().y);
                                paint_icon(
                                    qcols[idx].painter(),
                                    ic_center,
                                    18.0,
                                    *icon,
                                    pal.accent_secondary,
                                );
                                qcols[idx].painter().text(
                                    Pos2::new(rect.left() + 44.0, rect.center().y - 9.0),
                                    egui::Align2::LEFT_CENTER,
                                    title,
                                    egui::FontId::proportional(13.5),
                                    pal.text,
                                );
                                qcols[idx].painter().text(
                                    Pos2::new(rect.left() + 44.0, rect.center().y + 9.0),
                                    egui::Align2::LEFT_CENTER,
                                    desc,
                                    egui::FontId::proportional(10.5),
                                    pal.muted,
                                );
                                if resp.clicked() {
                                    state.active_tab = *target_tab;
                                }
                            }
                        });
                        ui.add_space(6.0);
                    }
                });
            });

            ui.add_space(14.0);

            // BOTTOM SECTION: Real System Hardware Telemetry & Launcher Info
            ui.columns(2, |cols| {
                card_frame(pal).show(&mut cols[0], |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("System Hardware Telemetry")
                                .size(15.0)
                                .strong()
                                .color(pal.text),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            pill_badge(ui, &state.hardware.os_name, pal.card_elevated, pal.muted);
                        });
                    });
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!("CPU: {}", state.hardware.cpu_model))
                            .size(12.5)
                            .color(pal.text),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} physical cores / {} logical threads",
                            state.hardware.cpu_cores, state.hardware.cpu_threads
                        ))
                        .small()
                        .color(pal.muted),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "GPU: {} ({} • {})",
                            state.hardware.gpu_name,
                            state.hardware.gpu_vendor,
                            if state.hardware.is_integrated_gpu {
                                "Integrated"
                            } else {
                                "Dedicated"
                            }
                        ))
                        .size(12.5)
                        .color(pal.text),
                    );
                    ui.label(
                        RichText::new(format!(
                            "Memory: {} MB available / {} MB total  •  Storage: {}",
                            state.hardware.available_ram_mb,
                            state.hardware.total_ram_mb,
                            state.hardware.storage_type
                        ))
                        .small()
                        .color(pal.muted),
                    );
                });

                card_frame(pal).show(&mut cols[1], |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Launcher Engine & Environment")
                                .size(15.0)
                                .strong()
                                .color(pal.text),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            status_pill(ui, "100% NATIVE RUST", pal.accent_secondary, pal);
                        });
                    });
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!(
                            "Detected Java Runtimes: {}  •  Saved Servers: {}  •  Worlds: {}",
                            state.java_runtimes.len(),
                            state.servers.len(),
                            state.worlds.len()
                        ))
                        .size(12.5)
                        .color(pal.text),
                    );
                    let latest_bench = state
                        .benchmarks
                        .first()
                        .map(|b| format!("Last benchmark: {} ({:.1} score)", b.label, b.avg_fps))
                        .unwrap_or_else(|| "No native benchmarks recorded yet".to_string());
                    ui.label(RichText::new(latest_bench).small().color(pal.muted));
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let acc_label = state
                            .active_account()
                            .map(|a| {
                                format!(
                                    "Account: {} ({})",
                                    a.username,
                                    if a.account_type == AccountType::Microsoft {
                                        "Microsoft"
                                    } else {
                                        "Offline"
                                    }
                                )
                            })
                            .unwrap_or_else(|| "Account: Not signed in".to_string());
                        pill_badge(ui, &acc_label, pal.panel, pal.muted);
                        if ui.small_button("Open Data Folder").clicked() {
                            let _ = open::that(&state.data_dir);
                        }
                        if ui.small_button("Compatibility Scan").clicked() {
                            state.active_tab = NavTab::Compatibility;
                        }
                    });
                });
            });
        });
}

pub fn trigger_install(state: &mut AppState, mut inst: crate::database::models::Installation) {
    let key = format!("inst:{}", inst.id);
    if !state.installing_keys.insert(key.clone()) {
        state.notify(format!("{} is already installing.", inst.name), false);
        return;
    }

    let client = state.http.clone();
    let data_dir = state.data_dir.clone();
    let db = state.db.clone();
    let tx = state.tx.clone();
    let concurrency = state.settings.concurrent_downloads as usize;
    let cancel_flag = Arc::new(AtomicBool::new(false));
    state.download_cancel = Some(cancel_flag);

    let (ptx, mut prx) = tokio::sync::mpsc::unbounded_channel();
    let tx_prog = tx.clone();
    state.runtime.spawn(async move {
        while let Some(p) = prx.recv().await {
            let _ = tx_prog.send(AppEvent::DownloadProgress(p));
        }
    });

    state.notify(format!("Installing {}...", inst.name), false);
    state.runtime.spawn(async move {
        let inst_id = inst.id.clone();
        let inst_name = inst.name.clone();
        match install_installation(&client, &data_dir, &mut inst, concurrency, Some(ptx)).await {
            Ok(()) => {
                let _ = db.upsert_installation(&inst);
                let _ = tx.send(AppEvent::InstallFinished {
                    inst_id,
                    ok: true,
                    message: format!("{inst_name} installed and ready!"),
                });
            }
            Err(e) => {
                let _ = tx.send(AppEvent::InstallFinished {
                    inst_id,
                    ok: false,
                    message: format!("Install failed for {inst_name}: {e}"),
                });
            }
        }
    });
}

pub fn trigger_launch(state: &mut AppState, mut inst: crate::database::models::Installation) {
    let click_t0 = std::time::Instant::now();
    if state.game_running || state.launch_in_progress {
        state.notify("Minecraft is already running or starting.", true);
        return;
    }
    let Some(acc) = state.active_account().cloned() else {
        state.notify("Create or sign in to an account first.", true);
        state.active_tab = NavTab::Accounts;
        return;
    };

    state.launch_in_progress = true;
    state.game_window_ready = false;
    state.game_launch_started_at = Some(click_t0);
    state.last_launch_prep_ms = None;
    state.last_launch_first_output_ms = None;
    state.last_launch_to_window_ms = None;
    state.last_launch_to_menu_ms = None;
    state.last_launch_failure = None;
    state.launch_progress = 0.08;
    state.launch_stage = "Preparing launch...".to_string();
    state.launch_last_log_line.clear();
    state.last_launch_status = "Starting...".to_string();
    state.game_recent_logs.clear();
    state.notify(format!("Launching {}...", inst.name), false);

    let active_skin = state.active_skin().cloned();
    let data_dir = state.data_dir.clone();
    let db = state.db.clone();
    let cached_runtimes = state.java_runtimes.clone();
    let total_ram_mb = state.hardware.total_ram_mb;
    let process_priority = state.settings.windows_opt.process_priority.clone();
    let tx = state.tx.clone();
    let logs = state.logs.clone();

    let handler_entry_ms = click_t0.elapsed().as_secs_f64() * 1000.0;
    let entry_msg = format!(
        "[LAUNCH +{handler_entry_ms:.2} ms] Launch button click -> handler entry ({})",
        inst.name
    );
    logs.push("INFO", &entry_msg);
    append_log_file(&data_dir, "INFO", &entry_msg);

    std::thread::spawn(move || {
        let log_stage = |msg: &str| {
            let line = format!(
                "[LAUNCH +{:.2} ms] {msg}",
                click_t0.elapsed().as_secs_f64() * 1000.0
            );
            logs.push("INFO", &line);
            append_log_file(&data_dir, "INFO", &line);
        };

        log_stage(&format!(
            "Instance loaded: {} ({})",
            inst.name, inst.version_id
        ));

        // Authentication check (off UI thread)
        let t_auth = std::time::Instant::now();
        let protector = crate::security::SecretProtector::new(Some(data_dir.clone()));
        let mut access_token = "offline-token".to_string();
        if let Some(blob) = &acc.encrypted_token_blob {
            if let Ok(plain) = protector.decrypt(blob) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&plain) {
                    if let Some(tok) = v["mcAccessToken"].as_str() {
                        access_token = tok.to_string();
                    }
                }
            }
        }
        let auth_ms = t_auth.elapsed().as_secs_f64() * 1000.0;
        log_stage(&format!("Authentication check: {auth_ms:.2} ms"));

        // Offline skin sync (skipped byte-for-byte when unchanged)
        if acc.account_type == AccountType::Offline {
            if let Some(skin) = active_skin {
                let t_skin = std::time::Instant::now();
                if let Err(e) =
                    crate::skin_manager::apply_offline_skin_to_instance(&inst, &acc, &skin)
                {
                    let _ = tx.send(AppEvent::Toast(
                        format!("Offline skin config warning: {e}"),
                        true,
                    ));
                }
                log_stage(&format!(
                    "Offline skin sync: {:.2} ms",
                    t_skin.elapsed().as_secs_f64() * 1000.0
                ));
            }
        }

        let _ = tx.send(AppEvent::LaunchStage {
            stage: "Validating version, libraries & Java...".to_string(),
            progress: 0.16,
            log_line: None,
        });

        match launch_minecraft_process_instrumented(
            &data_dir,
            &inst,
            &acc,
            &access_token,
            &cached_runtimes,
            total_ram_mb,
            &process_priority,
        ) {
            Ok((mut child, timings)) => {
                log_stage(&format!(
                    "Version resolution: {:.2} ms (cache_hit={})",
                    timings.version_resolve_ms, timings.version_cache_hit
                ));
                log_stage(&format!(
                    "Library validation: {:.2} ms ({} checked, {} missing)",
                    timings.library_validate_ms,
                    timings.libraries_checked,
                    timings.libraries_missing
                ));
                log_stage(&format!(
                    "Native dir prep: {:.2} ms",
                    timings.native_prep_ms
                ));
                log_stage(&format!(
                    "Asset validation: {:.2} ms (index={}, exists={})",
                    timings.asset_validate_ms, timings.asset_index_id, timings.asset_index_exists
                ));
                log_stage(&format!(
                    "Java detection: {:.2} ms (Java {}, cache_hit={})",
                    timings.java_detect_ms, timings.java_version, timings.java_cache_hit
                ));
                log_stage(&format!(
                    "JVM arg generation: {:.2} ms ({} jvm, {} game)",
                    timings.jvm_args_ms, timings.jvm_args_count, timings.game_args_count
                ));
                log_stage(&format!(
                    "Java process spawn: {:.2} ms (pid={})",
                    timings.spawn_ms,
                    child.id()
                ));

                // Verify process didn't immediately fail right after spawn
                std::thread::sleep(std::time::Duration::from_millis(40));
                if let Ok(Some(early_status)) = child.try_wait() {
                    let msg = format!(
                        "Minecraft process exited immediately ({early_status}). Check Java version and mod compatibility."
                    );
                    logs.push("ERROR", &msg);
                    append_log_file(&data_dir, "ERROR", &msg);
                    let _ = tx.send(AppEvent::GameLaunchFailed(msg));
                    return;
                }

                let prep_ms = click_t0.elapsed().as_secs_f64() * 1000.0;
                let pid = child.id();
                inst.last_played_at = Some(Utc::now().timestamp_millis());
                let _ = db.upsert_installation(&inst);

                let _ = tx.send(AppEvent::GameStarted {
                    pid,
                    prep_ms,
                    inst_name: inst.name.clone(),
                    username: acc.username.clone(),
                });

                // Drain stdout & stderr continuously to prevent Windows pipe buffer deadlock
                let stdout = child.stdout.take();
                let stderr = child.stderr.take();
                let tx_out = tx.clone();
                let logs_out = logs.clone();
                let dd_out = data_dir.clone();
                let h_out = stdout.map(|out| {
                    std::thread::spawn(move || {
                        use std::io::{BufRead, BufReader};
                        let mut saw_first = false;
                        let mut saw_win = false;
                        let mut saw_menu = false;
                        for line in BufReader::new(out).lines().map_while(Result::ok) {
                            let elapsed_ms = click_t0.elapsed().as_secs_f64() * 1000.0;
                            if !saw_first {
                                saw_first = true;
                                let msg = format!(
                                    "[LAUNCH +{elapsed_ms:.2} ms] First process output: {line}"
                                );
                                logs_out.push("INFO", &msg);
                                append_log_file(&dd_out, "INFO", &msg);
                                let _ = tx_out.send(AppEvent::GameMilestone {
                                    kind: "first_output".to_string(),
                                    elapsed_ms,
                                });
                                let _ = tx_out.send(AppEvent::LaunchStage {
                                    stage: "Booting Minecraft & loader...".to_string(),
                                    progress: 0.35,
                                    log_line: Some(line.clone()),
                                });
                            }

                            if let Some((stage, prog)) = parse_launch_progress_line(&line) {
                                let _ = tx_out.send(AppEvent::LaunchStage {
                                    stage,
                                    progress: prog,
                                    log_line: Some(line.clone()),
                                });
                            }

                            if !saw_win
                                && (line.contains("LWJGL")
                                    || line.contains("Backend library:")
                                    || line.contains("Created window"))
                            {
                                saw_win = true;
                                let msg = format!(
                                    "[LAUNCH +{elapsed_ms:.2} ms] Minecraft window/GL init: {line}"
                                );
                                logs_out.push("INFO", &msg);
                                append_log_file(&dd_out, "INFO", &msg);
                                let _ = tx_out.send(AppEvent::GameMilestone {
                                    kind: "window".to_string(),
                                    elapsed_ms,
                                });
                            }
                            if !saw_menu
                                && (line.contains("Sound engine started")
                                    || line.contains("OpenAL initialized"))
                            {
                                saw_menu = true;
                                let msg = format!(
                                    "[LAUNCH +{elapsed_ms:.2} ms] Sound/menu ready: {line}"
                                );
                                logs_out.push("INFO", &msg);
                                append_log_file(&dd_out, "INFO", &msg);
                                let _ = tx_out.send(AppEvent::GameMilestone {
                                    kind: "menu".to_string(),
                                    elapsed_ms,
                                });
                            }
                            if line.contains("/ERROR]")
                                || line.contains("Exception")
                                || line.contains("FATAL")
                            {
                                logs_out.push("MC_ERR", &line);
                            }
                            let _ = tx_out.send(AppEvent::GameLogLine(line));
                        }
                    })
                });

                let tx_err = tx.clone();
                let logs_err = logs.clone();
                let h_err = stderr.map(|err| {
                    std::thread::spawn(move || {
                        use std::io::{BufRead, BufReader};
                        for line in BufReader::new(err).lines().map_while(Result::ok) {
                            logs_err.push("MC_STDERR", &line);
                            let _ = tx_err.send(AppEvent::GameLogLine(format!("[STDERR] {line}")));
                        }
                    })
                });

                let exit_code = child.wait().ok().and_then(|s| s.code());
                if let Some(h) = h_out {
                    let _ = h.join();
                }
                if let Some(h) = h_err {
                    let _ = h.join();
                }

                let summary = if exit_code.unwrap_or(0) != 0 {
                    let findings = crate::services::diagnose_game_logs(Path::new(&inst.game_dir));
                    findings
                        .into_iter()
                        .find(|f| f.severity == "critical" || f.severity == "warning")
                        .map(|f| format!("{}: {}", f.title, f.fix_suggestion))
                } else {
                    None
                };

                let _ = tx.send(AppEvent::GameExited {
                    code: exit_code,
                    summary,
                });
            }
            Err(e) => {
                let msg = e.to_string();
                logs.push("ERROR", &format!("Launch failed: {msg}"));
                append_log_file(&data_dir, "ERROR", &format!("Launch failed: {msg}"));
                let _ = tx.send(AppEvent::GameLaunchFailed(msg));
            }
        }
    });
}

fn parse_launch_progress_line(line: &str) -> Option<(String, f32)> {
    if line.contains("Loading Minecraft") {
        Some(("Loading Minecraft & mod loader...".to_string(), 0.36))
    } else if let Some(idx) = line.find("Loading ") {
        let rest = &line[idx + 8..];
        if let Some(end) = rest.find(" mods") {
            let count = rest[..end].trim();
            if count.chars().all(|c| c.is_ascii_digit()) && !count.is_empty() {
                return Some((format!("Loading {count} mods..."), 0.48));
            }
        }
        None
    } else if line.contains("SpongePowered MIXIN") {
        Some(("Initializing Mixin subsystem...".to_string(), 0.58))
    } else if line.contains("Setting user:") {
        Some(("Starting Minecraft client...".to_string(), 0.74))
    } else if line.contains("Backend library:") || line.contains("LWJGL") {
        Some(("Initializing OpenGL / LWJGL...".to_string(), 0.86))
    } else if line.contains("Created window") {
        Some((
            "Game window created — loading resources...".to_string(),
            0.92,
        ))
    } else if line.contains("Reloading ResourceManager") {
        Some(("Reloading textures & assets...".to_string(), 0.95))
    } else if line.contains("OpenAL initialized") || line.contains("Sound engine started") {
        Some(("Minecraft ready!".to_string(), 1.0))
    } else {
        None
    }
}
