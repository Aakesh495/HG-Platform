use crate::app::AppState;
use crate::ui::components::{
    danger_button, empty_state_card, primary_button, secondary_button, status_pill,
};
use crate::ui::dashboard::trigger_install;
use crate::ui::theme::{card_frame, page_header, pill_badge, HgPalette};
use chrono::{DateTime, Local};
use egui::{RichText, Ui, Vec2};
use std::sync::atomic::Ordering;

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes > 0 {
        format!("{bytes} B")
    } else {
        "—".to_string()
    }
}

fn format_speed(bps: f64) -> String {
    if bps >= 1024.0 * 1024.0 {
        format!("{:.2} MB/s", bps / (1024.0 * 1024.0))
    } else if bps >= 1024.0 {
        format!("{:.1} KB/s", bps / 1024.0)
    } else if bps > 0.0 {
        format!("{:.0} B/s", bps)
    } else {
        "Active".to_string()
    }
}

pub fn render_downloads(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    ui.horizontal(|ui| {
        page_header(
            ui,
            "Download Manager",
            "Monitor active installations, transfer speeds, completed packages, and failed task retries",
            pal,
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !state.download_history.is_empty()
                && secondary_button(ui, "Clear History", Vec2::new(112.0, 32.0), pal).clicked()
            {
                state.download_history.clear();
            }
        });
    });

    // Active Transfer Card
    if let Some(prog) = state.download_progress.clone() {
        card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&prog.label)
                                .size(16.0)
                                .strong()
                                .color(pal.text),
                        );
                        status_pill(ui, &prog.status.to_uppercase(), pal.accent_secondary, pal);
                    });
                    ui.label(
                        RichText::new(format!(
                            "{}  •  Step {}/{}  •  Speed: {}  •  Size: {} / {}",
                            prog.stage,
                            prog.completed_files,
                            prog.total_files,
                            format_speed(prog.speed_bytes_per_sec),
                            format_bytes(prog.downloaded_bytes),
                            format_bytes(prog.total_bytes)
                        ))
                        .small()
                        .color(pal.muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(cancel) = &state.download_cancel {
                        if danger_button(ui, "Cancel", Vec2::new(84.0, 30.0), pal).clicked() {
                            cancel.store(true, Ordering::Relaxed);
                            state.notify("Cancellation requested...", true);
                        }
                    }
                });
            });
            ui.add_space(8.0);
            ui.add(
                egui::ProgressBar::new((prog.percent / 100.0).clamp(0.0, 1.0))
                    .fill(pal.accent)
                    .desired_height(10.0)
                    .text(format!("{:.0}%", prog.percent)),
            );
        });
        ui.add_space(12.0);
    } else {
        card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                status_pill(ui, "IDLE", pal.success, pal);
                ui.label(
                    RichText::new("No active downloads running. Start an installation or install a mod from the Marketplace.")
                        .small()
                        .color(pal.muted),
                );
            });
        });
        ui.add_space(12.0);
    }

    ui.label(
        RichText::new(format!(
            "Transfer History ({})",
            state.download_history.len()
        ))
        .size(15.0)
        .strong()
        .color(pal.text),
    );
    ui.add_space(6.0);

    if state.download_history.is_empty() {
        empty_state_card(
            ui,
            "No Download History Yet",
            "Completed and failed downloads from versions, mods, and packs will appear here with retry support.",
            None,
            pal,
        );
        return;
    }

    let items = state.download_history.clone();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for item in items {
                card_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&item.label)
                                        .size(14.5)
                                        .strong()
                                        .color(pal.text),
                                );
                                pill_badge(ui, &item.kind, pal.card_elevated, pal.muted);
                                let st_col = match item.status.as_str() {
                                    "completed" => pal.success,
                                    "cancelled" => pal.warning,
                                    _ => pal.danger,
                                };
                                status_pill(ui, &item.status.to_uppercase(), st_col, pal);
                            });
                            let ts_str = DateTime::from_timestamp_millis(item.timestamp)
                                .map(|dt| {
                                    let local: DateTime<Local> = dt.into();
                                    local.format("%H:%M:%S").to_string()
                                })
                                .unwrap_or_default();
                            ui.label(
                                RichText::new(format!(
                                    "{}  •  Size: {}  •  {}",
                                    item.details,
                                    format_bytes(item.size_bytes),
                                    ts_str
                                ))
                                .small()
                                .color(pal.muted),
                            );
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if item.status != "completed" {
                                if let Some(inst_id) = &item.retry_installation_id {
                                    if let Some(inst) = state
                                        .installations
                                        .iter()
                                        .find(|i| &i.id == inst_id)
                                        .cloned()
                                    {
                                        if primary_button(ui, "Retry", Vec2::new(76.0, 28.0), pal)
                                            .clicked()
                                        {
                                            trigger_install(state, inst);
                                        }
                                    }
                                }
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
        });
}
