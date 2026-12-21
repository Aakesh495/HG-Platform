use crate::app::{AppEvent, AppState};
use crate::core::{
    analyze_smart_optimizer, apply_options_preset, build_performance_presets, run_native_benchmark,
    set_windows_gpu_preference, undo_options_preset, CORE_PERF_CATALOG, EXTENDED_PERF_CATALOG,
};
use crate::mod_manager::install_modrinth_project;
use crate::ui::components::{
    metric_badge, primary_button, secondary_button, stat_card, status_pill,
};
use crate::ui::theme::{card_frame, page_header, pill_badge, HgPalette};
use egui::{Color32, Pos2, Rect, RichText, Stroke, Ui, Vec2};
use hg_platform_core::MetricKind;
use std::path::Path;

fn fmt_ms_opt(v: Option<f64>) -> String {
    match v {
        Some(ms) if ms >= 1000.0 => format!("{:.2} s", ms / 1000.0),
        Some(ms) => format!("{:.0} ms", ms),
        None => "Not measured yet".to_string(),
    }
}

pub fn render_performance(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    // Sample CPU/RAM/Heavy Processes off-thread at most once every 2.5s
    state.request_telemetry_sample(false);

    page_header(
        ui,
        "Performance Center",
        "Measured launcher & game telemetry, hardware diagnostics, reversible FPS presets, and JVM tuning",
        pal,
    );

    let is_booting = state.launch_in_progress || (state.game_running && !state.game_window_ready);

    let inst_opt = state.selected_installation().cloned();
    let java_ver = state
        .java_runtimes
        .first()
        .map(|r| format!("Java {}", r.major_version))
        .unwrap_or_else(|| {
            if state.java_scan_complete {
                "No Java".to_string()
            } else {
                "Scanning Java...".to_string()
            }
        });
    let latest_fps = state
        .benchmarks
        .first()
        .map(|b| format!("{:.1} Score", b.avg_fps))
        .unwrap_or_else(|| "Not Tested".to_string());

    // Top Real Hardware & Runtime Summary Row
    ui.columns(4, |cols| {
        stat_card(
            &mut cols[0],
            "CPU (MEASURED)",
            &format!(
                "{:.1}% • {}C/{}T",
                state.live_cpu_percent, state.hardware.cpu_cores, state.hardware.cpu_threads
            ),
            &state.hardware.cpu_model,
            pal.accent,
            pal,
        );
        stat_card(
            &mut cols[1],
            "GPU & RENDERER",
            &state.hardware.gpu_vendor,
            &format!(
                "{} ({})",
                state.hardware.gpu_name,
                if state.hardware.is_integrated_gpu {
                    "iGPU"
                } else {
                    "dGPU"
                }
            ),
            pal.accent_secondary,
            pal,
        );
        stat_card(
            &mut cols[2],
            "RAM & JAVA",
            &format!(
                "{} / {} MB",
                state.live_ram_used_mb,
                state.live_ram_total_mb.max(state.hardware.total_ram_mb)
            ),
            &format!(
                "Game alloc: {} MB • {}",
                inst_opt
                    .as_ref()
                    .map(|i| i.memory_mb)
                    .unwrap_or(state.settings.default_memory_mb),
                java_ver
            ),
            pal.info,
            pal,
        );
        stat_card(
            &mut cols[3],
            "GAME STATUS",
            &state.last_launch_status,
            &format!(
                "Profile: {} • {}",
                inst_opt
                    .as_ref()
                    .map(|i| i.performance_mode.label())
                    .unwrap_or("None"),
                latest_fps
            ),
            if state.game_running {
                pal.success
            } else if state.last_launch_failure.is_some() {
                pal.danger
            } else {
                pal.accent_secondary
            },
            pal,
        );
    });

    ui.add_space(10.0);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Live Measured Diagnostics Panel (Phase 7)
            card_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Live Measured Diagnostics")
                            .size(15.0)
                            .strong()
                            .color(pal.text),
                    );
                    pill_badge(ui, "MEASURED", pal.accent_dim, Color32::WHITE);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if secondary_button(ui, "Refresh Telemetry", Vec2::new(136.0, 26.0), pal)
                            .clicked()
                        {
                            state.request_telemetry_sample(true);
                        }
                    });
                });
                ui.add_space(6.0);
                ui.columns(3, |dcols| {
                    dcols[0].label(
                        RichText::new(format!(
                            "Launcher Init: {}\nWindow Visible: {}\nDashboard Ready: {}",
                            fmt_ms_opt(state.startup_init_ms),
                            fmt_ms_opt(state.window_visible_ms),
                            fmt_ms_opt(state.dashboard_ready_ms),
                        ))
                        .small()
                        .color(pal.text),
                    );
                    let skin_m = &state.skin_3d.metrics;
                    let skin_fps_str = if skin_m.frames_rendered > 0 {
                        format!(
                            "{:.1} FPS ({:.2} ms/frame, {} tris, {})",
                            skin_m.fps,
                            skin_m.avg_frame_time_ms,
                            skin_m.triangle_count,
                            if skin_m.is_hardware_textured {
                                "GPU Mesh"
                            } else {
                                "Software"
                            }
                        )
                    } else {
                        "Open Dashboard/Skin Studio to measure".to_string()
                    };
                    dcols[1].label(
                        RichText::new(format!(
                            "Skin Preview: {}\nGPU VRAM: {}\nStorage: {}",
                            skin_fps_str,
                            state
                                .hardware
                                .gpu_vram_mb
                                .map(|v| format!("{v} MB"))
                                .unwrap_or_else(|| "System Shared".to_string()),
                            state.hardware.storage_type,
                        ))
                        .small()
                        .color(pal.text),
                    );
                    dcols[2].label(
                        RichText::new(format!(
                            "MC Launch Prep: {}\nFirst Output: {}\nMC Window/GL: {}\nMC Sound/Menu: {}",
                            fmt_ms_opt(state.last_launch_prep_ms),
                            fmt_ms_opt(state.last_launch_first_output_ms),
                            fmt_ms_opt(state.last_launch_to_window_ms),
                            fmt_ms_opt(state.last_launch_to_menu_ms),
                        ))
                        .small()
                        .color(pal.text),
                    );
                });

                if let Some(err) = &state.last_launch_failure {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("Last Launch Failure: {err}"))
                            .small()
                            .color(pal.danger),
                    );
                }
            });

            ui.add_space(8.0);
            render_telemetry_history_card(ui, state, pal);
            ui.add_space(8.0);

            card_frame(pal).show(ui, |ui| {
                let crash_findings: Vec<_> = state
                    .doctor_findings
                    .iter()
                    .filter(|f| f.severity != "ok")
                    .collect();
                if !crash_findings.is_empty() || !state.game_recent_logs.is_empty() || is_booting {
                    ui.add_space(6.0);
                    egui::CollapsingHeader::new(format!(
                        "Recent Crash & Game Logs ({} finding(s), {} log line(s))",
                        crash_findings.len(),
                        state.game_recent_logs.len()
                    ))
                    .default_open(is_booting)
                    .open(if is_booting { Some(true) } else { None })
                    .show(ui, |ui| {
                        if is_booting {
                            let elapsed_secs = state
                                .game_launch_started_at
                                .map(|t| t.elapsed().as_secs_f32())
                                .unwrap_or(0.0);
                            ui.horizontal(|ui| {
                                ui.add(egui::Spinner::new().size(14.0).color(pal.accent_secondary));
                                ui.label(
                                    RichText::new(format!(
                                        "{} ({elapsed_secs:.1}s)",
                                        if state.launch_stage.is_empty() {
                                            "Starting Minecraft..."
                                        } else {
                                            &state.launch_stage
                                        }
                                    ))
                                    .small()
                                    .strong()
                                    .color(pal.accent_secondary),
                                );
                            });
                            ui.add(
                                egui::ProgressBar::new(state.launch_progress.clamp(0.04, 1.0))
                                    .desired_height(6.0)
                                    .fill(pal.accent_secondary),
                            );
                            ui.add_space(4.0);
                        }
                        for f in crash_findings {
                            ui.label(
                                RichText::new(format!(
                                    "[{}] {}: {} — {}",
                                    f.severity.to_uppercase(),
                                    f.title,
                                    f.evidence,
                                    f.fix_suggestion
                                ))
                                .small()
                                .color(pal.warning),
                            );
                        }
                        for line in state.game_recent_logs.iter().rev().take(20) {
                            ui.label(RichText::new(line).small().color(pal.muted));
                        }
                    });
                }
            });

            ui.add_space(10.0);
            // Windows GPU Preference & Hardware Actions
            card_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Hardware & DirectX Runtime Tuning")
                                .size(15.0)
                                .strong()
                                .color(pal.text),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Storage: {}  •  Memory: {}  •  Detected Java Runtimes: {}",
                                state.hardware.storage_type,
                                state.hardware.memory_channels,
                                state.java_runtimes.len()
                            ))
                            .small()
                            .color(pal.muted),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(rt) = state.java_runtimes.first() {
                            if primary_button(
                                ui,
                                "Set High-Perf GPU for Java",
                                Vec2::new(196.0, 32.0),
                                pal,
                            )
                            .clicked()
                            {
                                match set_windows_gpu_preference(&rt.path, true) {
                                    Ok(()) => state.notify(
                                        "Set DirectX High-Performance GPU preference for Java.",
                                        false,
                                    ),
                                    Err(e) => state.notify(format!("GPU pref failed: {e}"), true),
                                }
                            }
                        }
                    });
                });
            });

            ui.add_space(10.0);

            if let Some(mut inst) = inst_opt {
                // Smart Optimizer Diagnosis + Reversible Presets
                let diag = analyze_smart_optimizer(&inst, &state.hardware);
                ui.columns(2, |cols| {
                    card_frame(pal).show(&mut cols[0], |ui| {
                        ui.set_min_height(165.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Smart Optimizer Diagnosis")
                                    .size(15.0)
                                    .strong()
                                    .color(pal.text),
                            );
                            pill_badge(
                                ui,
                                &format!("Core Mods: {}/3", diag.core_installed_count),
                                if diag.core_installed_count >= 3 {
                                    pal.accent_dim
                                } else {
                                    pal.card_elevated
                                },
                                Color32::WHITE,
                            );
                        });
                        ui.label(
                            RichText::new(format!(
                                "Target: {} (MC {})",
                                inst.name, inst.base_version
                            ))
                            .small()
                            .color(pal.muted),
                        );
                        ui.add_space(6.0);
                        for b in &diag.bottlenecks {
                            ui.label(RichText::new(format!("! {b}")).small().color(pal.warning));
                        }
                        for r in &diag.recommendations {
                            ui.label(RichText::new(format!("• {r}")).small().color(pal.muted));
                        }
                    });

                    card_frame(pal).show(&mut cols[1], |ui| {
                        ui.set_min_height(165.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Reversible Performance Profiles")
                                    .size(15.0)
                                    .strong()
                                    .color(pal.text),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if secondary_button(ui, "Undo options.txt", Vec2::new(124.0, 26.0), pal)
                                    .clicked()
                                {
                                    match undo_options_preset(Path::new(&inst.game_dir)) {
                                        Ok(true) => state
                                            .notify("Restored options.txt from backup.", false),
                                        Ok(false) => {
                                            state.notify("No options.txt backup found.", true)
                                        }
                                        Err(e) => state.notify(format!("{e}"), true),
                                    }
                                }
                            });
                        });
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            for preset in build_performance_presets() {
                                let active = inst.performance_mode == preset.mode;
                                let btn = egui::Button::new(
                                    RichText::new(&preset.title)
                                        .size(12.5)
                                        .strong()
                                        .color(if active { Color32::WHITE } else { pal.text }),
                                )
                                .fill(if active { pal.accent } else { pal.panel })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if active { pal.accent_secondary } else { pal.border },
                                ))
                                .min_size(Vec2::new(148.0, 32.0));
                                if ui
                                    .add(btn)
                                    .on_hover_text(&preset.summary)
                                    .clicked()
                                {
                                    match apply_options_preset(
                                        Path::new(&inst.game_dir),
                                        preset.mode,
                                    ) {
                                        Ok(n) => {
                                            inst.performance_mode = preset.mode;
                                            let _ = state.db.upsert_installation(&inst);
                                            state.refresh_all_db();
                                            state.notify(
                                                format!(
                                                    "Applied '{}' ({n} options updated, backup saved).",
                                                    preset.title
                                                ),
                                                false,
                                            );
                                        }
                                        Err(e) => state.notify(format!("{e}"), true),
                                    }
                                }
                            }
                        });
                    });
                });

                ui.add_space(10.0);

                // Core 3 & Extended 7 Performance Mods
                card_frame(pal).show(ui, |ui| {
                    ui.label(
                        RichText::new("Core FPS Optimization Stack (3 Essential Mods)")
                            .size(15.0)
                            .strong()
                            .color(pal.text),
                    );
                    ui.add_space(6.0);
                    for entry in CORE_PERF_CATALOG {
                        render_perf_mod_row(ui, state, &inst, entry.slug, entry.title, entry.role, pal);
                    }

                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("Extended Optimization Bundle (7 Optional Mods)")
                            .size(15.0)
                            .strong()
                            .color(pal.text),
                    );
                    ui.add_space(6.0);
                    for entry in EXTENDED_PERF_CATALOG {
                        render_perf_mod_row(ui, state, &inst, entry.slug, entry.title, entry.role, pal);
                    }
                });

                ui.add_space(10.0);

                // Native Rust Benchmark & Graph
                card_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("System & Workload Benchmarks")
                                .size(15.0)
                                .strong()
                                .color(pal.text),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_button(
                                ui,
                                "Run Native Benchmark",
                                Vec2::new(166.0, 30.0),
                                pal,
                            )
                            .clicked()
                            {
                                match run_native_benchmark(&state.db, &inst, &state.hardware) {
                                    Ok(run) => {
                                        state.refresh_all_db();
                                        state.notify(
                                            format!("Benchmark recorded: {}", run.notes),
                                            false,
                                        );
                                    }
                                    Err(e) => state.notify(format!("Benchmark failed: {e}"), true),
                                }
                            }
                        });
                    });

                    if !state.benchmarks.is_empty() {
                        ui.add_space(8.0);
                        // Real Benchmark Score Bar Chart
                        let (chart_rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 90.0),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect(
                            chart_rect,
                            8.0,
                            pal.panel,
                            Stroke::new(1.0_f32, pal.border),
                        );
                        let runs: Vec<_> = state.benchmarks.iter().take(8).collect();
                        let max_fps = runs
                            .iter()
                            .map(|b| b.avg_fps)
                            .fold(60.0_f64, f64::max) as f32;
                        let count = runs.len().max(1) as f32;
                        let bar_slot = (chart_rect.width() - 24.0) / count;
                        for (idx, b) in runs.iter().rev().enumerate() {
                            let norm = (b.avg_fps as f32 / max_fps).clamp(0.08, 1.0);
                            let bx = chart_rect.left() + 14.0 + idx as f32 * bar_slot;
                            let bw = (bar_slot - 10.0).clamp(12.0, 48.0);
                            let bh = (chart_rect.height() - 26.0) * norm;
                            let bar = Rect::from_min_max(
                                Pos2::new(bx, chart_rect.bottom() - 18.0 - bh),
                                Pos2::new(bx + bw, chart_rect.bottom() - 18.0),
                            );
                            ui.painter().rect_filled(bar, 4.0, pal.accent);
                            ui.painter().text(
                                Pos2::new(bx + bw * 0.5, chart_rect.bottom() - 9.0),
                                egui::Align2::CENTER_CENTER,
                                format!("{:.0}", b.avg_fps),
                                egui::FontId::proportional(10.0),
                                pal.muted,
                            );
                        }
                        ui.add_space(6.0);
                    }

                    for b in state.benchmarks.iter().take(5) {
                        ui.label(
                            RichText::new(format!(
                                "• {}  |  Score {:.1} FPS (1% low {:.1})  |  {}",
                                b.label, b.avg_fps, b.one_percent_low_fps, b.notes
                            ))
                            .small()
                            .color(pal.muted),
                        );
                    }
                });

                ui.add_space(10.0);
            }

            // Heavy Background Processes (sampled asynchronously off UI thread)
            card_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Heavy Background Processes (>150 MB RAM)")
                            .size(15.0)
                            .strong()
                            .color(pal.text),
                    );
                    if state.heavy_processes_loading {
                        ui.spinner();
                    }
                });
                ui.add_space(4.0);
                if state.heavy_processes.is_empty() && state.last_telemetry_sample.is_none() {
                    ui.label(
                        RichText::new("Sampling active background processes...")
                            .small()
                            .color(pal.muted),
                    );
                } else if state.heavy_processes.is_empty() {
                    ui.label(
                        RichText::new("No heavy background processes detected.")
                            .small()
                            .color(pal.success),
                    );
                } else {
                    for p in state.heavy_processes.iter().take(8) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&p.name).small().strong().color(pal.text));
                            ui.label(
                                RichText::new(format!("PID {} • {} MB RAM", p.pid, p.memory_mb))
                                    .small()
                                    .color(pal.muted),
                            );
                        });
                    }
                }
            });
        });
}

fn render_perf_mod_row(
    ui: &mut Ui,
    state: &mut AppState,
    inst: &crate::database::models::Installation,
    slug: &str,
    title: &str,
    role: &str,
    pal: &HgPalette,
) {
    let installed = state.installed_mods.iter().any(|m| {
        m.file_name.to_ascii_lowercase().contains(slug) || m.name.eq_ignore_ascii_case(title)
    });
    let key = format!("perf:{slug}");
    let busy = state.installing_keys.contains(&key);

    ui.horizontal(|ui| {
        ui.label(RichText::new(title).strong().color(pal.text));
        if installed {
            status_pill(ui, "INSTALLED", pal.success, pal);
        }
        ui.label(RichText::new(role).small().color(pal.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if inst.loader_type.supports_mods() {
                let lbl = if busy {
                    "Installing..."
                } else if installed {
                    "Reinstall"
                } else {
                    "Install"
                };
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new(lbl).min_size(Vec2::new(78.0, 24.0)),
                    )
                    .clicked()
                {
                    state.installing_keys.insert(key.clone());
                    let c = state.http.clone();
                    let inst_cl = inst.clone();
                    let slug_s = slug.to_string();
                    let tx = state.tx.clone();
                    state.runtime.spawn(async move {
                        match install_modrinth_project(&c, &inst_cl, &slug_s, "mod").await {
                            Ok(_) => {
                                let _ = tx.send(AppEvent::ModInstallFinished {
                                    key,
                                    ok: true,
                                    message: format!("Installed {slug_s}"),
                                });
                            }
                            Err(e) => {
                                let _ = tx.send(AppEvent::ModInstallFinished {
                                    key,
                                    ok: false,
                                    message: format!("Failed {slug_s}: {e}"),
                                });
                            }
                        }
                    });
                }
            }
        });
    });
    ui.add_space(3.0);
}

fn render_telemetry_history_card(ui: &mut Ui, state: &AppState, pal: &HgPalette) {
    card_frame(pal).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "Live Telemetry History ({} / {} samples)",
                    state.telemetry_history.len(),
                    state.telemetry_history.capacity()
                ))
                .size(14.5)
                .strong()
                .color(pal.text),
            );
            metric_badge(ui, MetricKind::Measured, pal);
        });
        ui.add_space(6.0);

        let samples = state.telemetry_history.samples();
        ui.columns(2, |cols| {
            let cpu_vals: Vec<f32> = samples.iter().map(|s| s.cpu_percent).collect();
            let ram_vals: Vec<f32> = samples.iter().map(|s| s.ram_percent).collect();
            paint_sparkline(&mut cols[0], "CPU Usage %", &cpu_vals, pal.accent, pal);
            paint_sparkline(&mut cols[1], "RAM Usage %", &ram_vals, pal.info, pal);
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Sensor Availability:")
                    .small()
                    .strong()
                    .color(pal.muted),
            );
            ui.label(RichText::new("CPU/RAM").small().color(pal.text));
            metric_badge(ui, MetricKind::Measured, pal);
            ui.label(
                RichText::new("Live GPU % / Temps / 3rd-Party FPS")
                    .small()
                    .color(pal.muted),
            );
            metric_badge(ui, MetricKind::Unsupported, pal);
        });
    });
}

fn paint_sparkline(ui: &mut Ui, label: &str, values: &[f32], color: Color32, pal: &HgPalette) {
    let latest = values.last().copied().unwrap_or(0.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).small().color(pal.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{latest:.1}%"))
                    .small()
                    .strong()
                    .color(color),
            );
        });
    });
    let width = ui.available_width().max(120.0);
    let height = 56.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, pal.panel);
    painter.rect_stroke(rect, 6.0, Stroke::new(1.0_f32, pal.border));

    if values.len() < 2 {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Waiting for telemetry samples...",
            egui::FontId::proportional(11.0),
            pal.muted,
        );
        return;
    }

    let pad = 6.0;
    let inner_w = (rect.width() - pad * 2.0).max(1.0);
    let inner_h = (rect.height() - pad * 2.0).max(1.0);
    let step = inner_w / (values.len() - 1) as f32;
    let pts: Vec<Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let norm = (*v / 100.0).clamp(0.0, 1.0);
            Pos2::new(
                rect.left() + pad + i as f32 * step,
                rect.bottom() - pad - norm * inner_h,
            )
        })
        .collect();
    painter.add(egui::Shape::line(pts, Stroke::new(2.0_f32, color)));
}
