use crate::app::AppState;
use crate::services::{enable_safe_mode, restore_safe_mode};
use crate::ui::components::{empty_state_card, primary_button, secondary_button, status_pill};
use crate::ui::theme::{card_frame, HgPalette};
use egui::{RichText, Ui, Vec2};
use std::path::Path;

/// Canonical Game Doctor & Safe Mode view used inside Compatibility Manager.
pub fn render_doctor(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    if let Some(inst) = state.selected_installation().cloned() {
        card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Safe Mode (Non-Destructive Mod Isolation)")
                            .size(15.0)
                            .strong()
                            .color(pal.text),
                    );
                    ui.label(
                        RichText::new(
                            "Temporarily isolate all .jar mods to diagnose crashes without deleting them.",
                        )
                        .small()
                        .color(pal.muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, "Analyze Logs", Vec2::new(112.0, 30.0), pal).clicked() {
                        state.refresh_selected_installation_context();
                        state.notify("Crash and log analysis refreshed.", false);
                    }
                    if secondary_button(ui, "Restore Mods", Vec2::new(118.0, 30.0), pal).clicked() {
                        match restore_safe_mode(Path::new(&inst.game_dir)) {
                            Ok(n) => {
                                state.refresh_selected_installation_context();
                                state.notify(format!("Restored {n} mod(s)"), false);
                            }
                            Err(e) => state.notify(format!("{e}"), true),
                        }
                    }
                    if primary_button(ui, "Enable Safe Mode", Vec2::new(138.0, 30.0), pal).clicked() {
                        match enable_safe_mode(Path::new(&inst.game_dir)) {
                            Ok(n) => {
                                state.refresh_selected_installation_context();
                                state.notify(format!("Isolated {n} mod(s) to .safemode"), false);
                            }
                            Err(e) => state.notify(format!("{e}"), true),
                        }
                    }
                });
            });
        });
        ui.add_space(8.0);
    }

    if state.doctor_findings.is_empty() {
        empty_state_card(
            ui,
            "No Crash Findings",
            "Run Analyze Logs after a launch failure to inspect detected issues and suggested fixes.",
            None,
            pal,
        );
        return;
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for f in &state.doctor_findings {
                card_frame(pal).show(ui, |ui| {
                    let color = match f.severity.as_str() {
                        "critical" => pal.danger,
                        "warning" => pal.warning,
                        _ => pal.success,
                    };
                    ui.horizontal(|ui| {
                        status_pill(ui, &f.severity.to_uppercase(), color, pal);
                        ui.label(RichText::new(&f.title).size(15.5).strong().color(pal.text));
                    });
                    ui.add_space(4.0);
                    ui.label(RichText::new(&f.evidence).small().color(pal.muted));
                    ui.label(
                        RichText::new(format!("Fix: {}", f.fix_suggestion))
                            .small()
                            .color(pal.text),
                    );
                });
                ui.add_space(6.0);
            }
        });
}
