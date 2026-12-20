use crate::app::AppState;
use crate::services::{enable_safe_mode, restore_safe_mode};
use crate::ui::theme::{card_frame, HgPalette};
use egui::{RichText, Ui};
use std::path::Path;

pub fn render_doctor(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    ui.horizontal(|ui| {
        ui.heading(
            RichText::new("HG Game Doctor & Safe Mode")
                .size(22.0)
                .strong(),
        );
        if ui.button("Analyze Logs").clicked() {
            state.refresh_selected_installation_context();
        }
    });
    ui.add_space(6.0);

    if let Some(inst) = state.selected_installation().cloned() {
        card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Safe Mode (Non-Destructive Mod Isolation)").strong());
                if ui.button("Enable Safe Mode").clicked() {
                    match enable_safe_mode(Path::new(&inst.game_dir)) {
                        Ok(n) => {
                            state.refresh_selected_installation_context();
                            state.notify(format!("Isolated {n} mod(s) to .safemode"), false);
                        }
                        Err(e) => state.notify(format!("{e}"), true),
                    }
                }
                if ui.button("Restore Mods from Safe Mode").clicked() {
                    match restore_safe_mode(Path::new(&inst.game_dir)) {
                        Ok(n) => {
                            state.refresh_selected_installation_context();
                            state.notify(format!("Restored {n} mod(s)"), false);
                        }
                        Err(e) => state.notify(format!("{e}"), true),
                    }
                }
            });
        });
        ui.add_space(8.0);
    }

    for f in &state.doctor_findings {
        card_frame(pal).show(ui, |ui| {
            let color = match f.severity.as_str() {
                "critical" => pal.danger,
                "warning" => pal.warning,
                _ => pal.accent,
            };
            ui.label(RichText::new(&f.title).size(16.0).strong().color(color));
            ui.label(RichText::new(&f.evidence).small().color(pal.muted));
            ui.label(RichText::new(format!("Fix: {}", f.fix_suggestion)).small());
        });
        ui.add_space(6.0);
    }
}
