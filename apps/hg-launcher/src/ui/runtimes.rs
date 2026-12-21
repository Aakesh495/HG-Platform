use crate::app::{AppEvent, AppState};
use crate::ui::components::{primary_button, secondary_button, status_pill};
use crate::ui::theme::{card_frame, page_header, pill_badge, HgPalette};
use egui::{Color32, RichText, Ui, Vec2};
use hg_runtime_api::{RuntimeKind, RuntimeState};

pub fn render_runtimes(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    ui.horizontal(|ui| {
        page_header(
            ui,
            "Runtimes",
            "Manage isolated Minecraft Java Runtime and HG Native Runtime processes",
            pal,
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let refresh_btn = secondary_button(ui, "Refresh Status", Vec2::new(132.0, 32.0), pal);
            if refresh_btn.clicked() && !state.runtime_busy {
                trigger_refresh_runtimes(state);
            }
        });
    });

    ui.add_space(6.0);

    // Platform Configuration Summary Card
    card_frame(pal).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            pill_badge(ui, "HG PLATFORM", pal.accent_dim, Color32::WHITE);
            pill_badge(
                ui,
                &format!("IPC PROTOCOL v{}", hg_ipc::PROTOCOL_VERSION),
                pal.card_elevated,
                pal.accent_secondary,
            );
            ui.label(
                RichText::new(format!(
                    "Transport: Local Windows Named Pipe  •  Timeout: {} ms  •  Log Cap: {} entries/runtime",
                    state.platform_config.ipc_timeout_ms,
                    state.platform_config.max_log_entries_per_runtime
                ))
                .small()
                .color(pal.muted),
            );
        });
    });

    ui.add_space(10.0);

    let snapshots = state.runtime_snapshots.clone();
    if snapshots.is_empty() {
        card_frame(pal).show(ui, |ui| {
            ui.label(
                RichText::new("Discovering registered runtimes...")
                    .size(13.0)
                    .color(pal.muted),
            );
        });
        return;
    }

    for snap in &snapshots {
        let is_selected = state.selected_runtime_id == snap.runtime_id;
        let state_color = match snap.state {
            RuntimeState::Running => pal.success,
            RuntimeState::Installed | RuntimeState::Stopped => pal.accent_secondary,
            RuntimeState::Starting | RuntimeState::Preparing | RuntimeState::Stopping => {
                pal.warning
            }
            RuntimeState::Failed => pal.danger,
            RuntimeState::NotInstalled => pal.muted,
        };

        card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&snap.runtime_name)
                                .size(17.0)
                                .strong()
                                .color(pal.text),
                        );
                        pill_badge(
                            ui,
                            match snap.kind {
                                RuntimeKind::Java => "JAVA RUNTIME",
                                RuntimeKind::Native => "NATIVE RUNTIME",
                            },
                            pal.card_elevated,
                            pal.accent_secondary,
                        );
                        status_pill(ui, snap.state.label(), state_color, pal);
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "ID: {}  •  Version: {}  •  Health: {}",
                            snap.runtime_id, snap.runtime_version, snap.health.status_message
                        ))
                        .small()
                        .color(if snap.health.healthy {
                            pal.muted
                        } else {
                            pal.danger
                        }),
                    );
                    if let Some(pid) = snap.health.pid {
                        let up = snap
                            .health
                            .uptime_ms
                            .map(|ms| format!("{:.1} s", ms as f64 / 1000.0))
                            .unwrap_or_else(|| "active".to_string());
                        ui.label(
                            RichText::new(format!("Active PID: {pid}  •  Uptime: {up}"))
                                .small()
                                .color(pal.success),
                        );
                    }
                    if let Some(path) = &snap.executable_path {
                        ui.label(
                            RichText::new(format!("Executable: {path}"))
                                .small()
                                .color(pal.muted),
                        );
                    }
                    if let Some(err) = &snap.last_error {
                        ui.label(
                            RichText::new(format!("Last Error: {err}"))
                                .small()
                                .color(pal.danger),
                        );
                    }

                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let caps = &snap.capabilities;
                        for (enabled, lbl) in [
                            (caps.out_of_process, "Out-of-Process"),
                            (caps.supports_ipc, "Versioned IPC"),
                            (caps.supports_hot_health, "Live Heartbeat"),
                            (caps.supports_graceful_stop, "Graceful Stop"),
                            (caps.supports_mods, "Mod Support"),
                        ] {
                            pill_badge(
                                ui,
                                lbl,
                                if enabled { pal.accent_dim } else { pal.panel },
                                if enabled { Color32::WHITE } else { pal.muted },
                            );
                        }
                    });
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, "View Logs", Vec2::new(96.0, 30.0), pal).clicked() {
                        state.selected_runtime_id = snap.runtime_id.clone();
                        trigger_load_runtime_logs(state, snap.runtime_id.clone());
                    }

                    if snap.kind == RuntimeKind::Native {
                        if snap.state == RuntimeState::Running {
                            if secondary_button(ui, "Stop", Vec2::new(84.0, 30.0), pal).clicked()
                                && !state.runtime_busy
                            {
                                trigger_stop_runtime(state, snap.runtime_id.clone());
                            }
                        } else if primary_button(ui, "Launch", Vec2::new(96.0, 30.0), pal).clicked()
                            && !state.runtime_busy
                            && snap.state != RuntimeState::NotInstalled
                        {
                            trigger_launch_runtime(state, snap.runtime_id.clone());
                        }
                    } else if primary_button(ui, "Open Dashboard", Vec2::new(124.0, 30.0), pal)
                        .clicked()
                    {
                        state.active_tab = crate::app::NavTab::Home;
                    }
                });
            });
            if is_selected {
                ui.add_space(2.0);
            }
        });
        ui.add_space(8.0);
    }

    // Live Native Engine Diagnostics Panel (Phase 3.3 — MIT-side JSON DTO over IPC v1)
    card_frame(pal).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Live Native Engine Diagnostics")
                    .size(14.5)
                    .strong()
                    .color(pal.text),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let diag_btn = secondary_button(ui, "Query Engine", Vec2::new(112.0, 26.0), pal);
                if diag_btn.clicked() && !state.native_diagnostics_loading {
                    trigger_refresh_native_diagnostics(state);
                }
            });
        });
        ui.add_space(6.0);

        if state.native_diagnostics_loading {
            ui.label(
                RichText::new("Querying hg-native engine diagnostics over IPC...")
                    .small()
                    .color(pal.muted),
            );
        } else if let Some(ref err) = state.native_diagnostics_error {
            ui.label(
                RichText::new(format!("Diagnostics unavailable: {err}"))
                    .small()
                    .color(pal.danger),
            );
        } else if let Some(ref diag) = state.native_diagnostics {
            let health_color = match diag.health.as_str() {
                "Healthy" => pal.success,
                "Degraded" => pal.warning,
                "Unhealthy" => pal.danger,
                _ => pal.muted,
            };
            ui.horizontal_wrapped(|ui| {
                pill_badge(
                    ui,
                    &format!("STATE: {}", diag.engine_state),
                    pal.card_elevated,
                    pal.accent_secondary,
                );
                status_pill(ui, &diag.health, health_color, pal);
                ui.label(
                    RichText::new(format!(
                        "Uptime: {:.1} s  •  Frames: {}  •  Ticks: {}  •  Dropped: {}  •  Slow: {}",
                        diag.uptime_ms as f64 / 1000.0,
                        diag.frame_stats.frame_index,
                        diag.frame_stats.tick_index,
                        diag.frame_stats.total_dropped_ticks,
                        diag.slow_event_count
                    ))
                    .small()
                    .color(pal.muted),
                );
            });
            ui.add_space(4.0);
            let used_mb = diag.memory.global_used_bytes as f64 / (1024.0 * 1024.0);
            let peak_mb = diag.memory.global_peak_bytes as f64 / (1024.0 * 1024.0);
            let cap_mb = diag.memory.global_hard_limit_bytes as f64 / (1024.0 * 1024.0);
            ui.label(
                RichText::new(format!(
                    "Workers: {}/{} active (queue {}/{}, done {}, panicked {}, rejected {})  •  Logical Memory: {:.2}/{:.1} MiB (peak {:.2} MiB, violations {})",
                    diag.worker_pool.active_workers,
                    diag.worker_pool.worker_count,
                    diag.worker_pool.queue_depth,
                    diag.worker_pool.queue_capacity,
                    diag.worker_pool.completed,
                    diag.worker_pool.panicked,
                    diag.worker_pool.rejected,
                    used_mb,
                    cap_mb,
                    peak_mb,
                    diag.memory.total_violations
                ))
                .small()
                .color(pal.text),
            );
            if !diag.subsystems.is_empty() {
                ui.add_space(4.0);
                for sub in &diag.subsystems {
                    ui.label(
                        RichText::new(format!(
                            "  • {}: fixed {:.3} ms  |  frame {:.3} ms",
                            sub.id, sub.last_fixed_update_ms, sub.last_frame_update_ms
                        ))
                        .small()
                        .color(pal.muted),
                    );
                }
            }
            if !diag.recent_errors.is_empty() {
                ui.add_space(4.0);
                for err in diag.recent_errors.iter().rev().take(5) {
                    ui.label(
                        RichText::new(format!("  [{}] {}", err.source, err.message))
                            .small()
                            .color(pal.danger),
                    );
                }
            }
        } else {
            ui.label(
                RichText::new("Launch HG Native Runtime and click 'Query Engine' to inspect live engine diagnostics.")
                    .small()
                    .color(pal.muted),
            );
        }
    });

    ui.add_space(8.0);

    // Bounded Runtime Logs Panel
    card_frame(pal).show(ui, |ui| {
        ui.horizontal(|ui| {
            let label = if state.selected_runtime_id.is_empty() {
                "Runtime Logs".to_string()
            } else {
                format!("Runtime Logs — {}", state.selected_runtime_id)
            };
            ui.label(RichText::new(label).size(14.5).strong().color(pal.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !state.selected_runtime_id.is_empty()
                    && secondary_button(ui, "Reload Logs", Vec2::new(108.0, 26.0), pal).clicked()
                {
                    trigger_load_runtime_logs(state, state.selected_runtime_id.clone());
                }
            });
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("hg_runtime_logs_scroll")
            .max_height(210.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if state.runtime_logs.is_empty() {
                    ui.label(
                        RichText::new("Select a runtime and click 'View Logs' to inspect its recent activity.")
                            .small()
                            .color(pal.muted),
                    );
                } else {
                    for entry in state.runtime_logs.iter().rev() {
                        let color = match entry.level.as_str() {
                            "ERROR" => pal.danger,
                            "WARN" => pal.warning,
                            _ => pal.muted,
                        };
                        ui.label(
                            RichText::new(format!("[{}] {}", entry.level, entry.message))
                                .small()
                                .color(color),
                        );
                    }
                }
            });
    });
}

pub fn trigger_refresh_runtimes(state: &mut AppState) {
    state.runtime_busy = true;
    let mgr = state.runtime_manager.clone();
    let tx = state.tx.clone();
    state.runtime.spawn(async move {
        let snaps = mgr.discover_all().await;
        let _ = tx.send(AppEvent::RuntimesUpdated(snaps));
        let _ = tx.send(AppEvent::RuntimeActionDone {
            message: "Runtime status refreshed.".to_string(),
            is_error: false,
        });
    });
    trigger_refresh_native_diagnostics(state);
}

pub fn trigger_refresh_native_diagnostics(state: &mut AppState) {
    state.native_diagnostics_loading = true;
    let adapter = state.native_runtime_adapter.clone();
    let tx = state.tx.clone();
    state.runtime.spawn(async move {
        match adapter.fetch_engine_diagnostics().await {
            Ok(snapshot) => {
                let _ = tx.send(AppEvent::NativeDiagnosticsUpdated {
                    snapshot,
                    error: None,
                });
            }
            Err(err) => {
                let _ = tx.send(AppEvent::NativeDiagnosticsUpdated {
                    snapshot: None,
                    error: Some(err),
                });
            }
        }
    });
}

pub fn trigger_launch_runtime(state: &mut AppState, runtime_id: String) {
    state.runtime_busy = true;
    state.selected_runtime_id = runtime_id.clone();
    let mgr = state.runtime_manager.clone();
    let data_dir = state.data_dir.to_string_lossy().to_string();
    let tx = state.tx.clone();
    state.runtime.spawn(async move {
        match mgr.launch(&runtime_id, &data_dir, None).await {
            Ok(pid) => {
                let snaps = mgr.snapshots().await;
                let logs = mgr.logs_for(&runtime_id).await;
                let _ = tx.send(AppEvent::RuntimesUpdated(snaps));
                let _ = tx.send(AppEvent::RuntimeLogsLoaded {
                    runtime_id: runtime_id.clone(),
                    entries: logs,
                });
                let _ = tx.send(AppEvent::RuntimeActionDone {
                    message: format!("Started {runtime_id} (PID {pid})."),
                    is_error: false,
                });
            }
            Err(e) => {
                let snaps = mgr.snapshots().await;
                let logs = mgr.logs_for(&runtime_id).await;
                let _ = tx.send(AppEvent::RuntimesUpdated(snaps));
                let _ = tx.send(AppEvent::RuntimeLogsLoaded {
                    runtime_id,
                    entries: logs,
                });
                let _ = tx.send(AppEvent::RuntimeActionDone {
                    message: format!("Failed to start runtime: {e}"),
                    is_error: true,
                });
            }
        }
    });
}

pub fn trigger_stop_runtime(state: &mut AppState, runtime_id: String) {
    state.runtime_busy = true;
    let mgr = state.runtime_manager.clone();
    let tx = state.tx.clone();
    state.runtime.spawn(async move {
        let res = mgr.stop(&runtime_id).await;
        let snaps = mgr.snapshots().await;
        let logs = mgr.logs_for(&runtime_id).await;
        let _ = tx.send(AppEvent::RuntimesUpdated(snaps));
        let _ = tx.send(AppEvent::RuntimeLogsLoaded {
            runtime_id: runtime_id.clone(),
            entries: logs,
        });
        match res {
            Ok(()) => {
                let _ = tx.send(AppEvent::RuntimeActionDone {
                    message: format!("Stopped {runtime_id} cleanly."),
                    is_error: false,
                });
            }
            Err(e) => {
                let _ = tx.send(AppEvent::RuntimeActionDone {
                    message: format!("Failed to stop runtime: {e}"),
                    is_error: true,
                });
            }
        }
    });
}

pub fn trigger_load_runtime_logs(state: &mut AppState, runtime_id: String) {
    let mgr = state.runtime_manager.clone();
    let tx = state.tx.clone();
    state.runtime.spawn(async move {
        let _ = mgr.health(&runtime_id).await;
        let snaps = mgr.snapshots().await;
        let entries = mgr.logs_for(&runtime_id).await;
        let _ = tx.send(AppEvent::RuntimesUpdated(snaps));
        let _ = tx.send(AppEvent::RuntimeLogsLoaded {
            runtime_id,
            entries,
        });
    });
}
