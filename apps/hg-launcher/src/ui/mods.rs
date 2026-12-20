use crate::app::configuration::ConfigManager;
use crate::app::{AppState, ConfirmAction};
use crate::mod_manager::{scan_mod_jar_security, toggle_mod_file};
use crate::services::{enable_safe_mode, restore_safe_mode};
use crate::ui::components::{
    danger_button, empty_state_card, primary_button, secondary_button, status_pill,
};
use crate::ui::theme::{card_frame, page_header, pill_badge, HgPalette};
use egui::{Color32, RichText, Ui, Vec2};
use std::path::Path;

pub fn render_compatibility_manager(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    ui.horizontal(|ui| {
        page_header(
            ui,
            "Compatibility Manager",
            "Inspect mod dependencies, loader compatibility, JAR security, Safe Mode, and crash logs",
            pal,
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if secondary_button(ui, "Rescan All", Vec2::new(108.0, 32.0), pal).clicked() {
                state.refresh_selected_installation_context();
                state.notify("Compatibility & log scan refreshed.", false);
            }
        });
    });

    ui.horizontal(|ui| {
        for (idx, lbl) in [
            (
                0,
                format!("Mods & Compatibility ({})", state.installed_mods.len()),
            ),
            (
                1,
                format!("Game Doctor & Safe Mode ({})", state.doctor_findings.len()),
            ),
            (2, format!("Config Editor ({})", state.config_files.len())),
        ] {
            let active = state.compat_subtab == idx;
            let btn = egui::Button::new(RichText::new(lbl).size(12.5).strong().color(if active {
                Color32::WHITE
            } else {
                pal.muted
            }))
            .fill(if active { pal.accent_dim } else { pal.panel })
            .stroke(egui::Stroke::new(
                1.0_f32,
                if active { pal.accent } else { pal.border },
            ))
            .min_size(Vec2::new(158.0, 30.0));
            if ui.add(btn).clicked() {
                state.compat_subtab = idx;
            }
        }
    });
    ui.add_space(10.0);

    match state.compat_subtab {
        1 => render_game_doctor_section(ui, state, pal),
        2 => render_config_editor_section(ui, state, pal),
        _ => render_mods(ui, state, pal),
    }
}

pub fn render_mods(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    if let Some(report) = &state.compat_report {
        card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "Compatibility Scan: {} mod(s) analyzed",
                        report.total_mods
                    ))
                    .size(15.0)
                    .strong()
                    .color(pal.text),
                );
                status_pill(
                    ui,
                    if report.issues.is_empty() {
                        "HEALTHY"
                    } else {
                        "ISSUES FOUND"
                    },
                    if report.issues.is_empty() {
                        pal.success
                    } else {
                        pal.warning
                    },
                    pal,
                );
            });
            for issue in &report.issues {
                ui.label(
                    RichText::new(format!("• {issue}"))
                        .small()
                        .color(pal.warning),
                );
            }
        });
        ui.add_space(8.0);
    }

    let mods = state.installed_mods.clone();
    if mods.is_empty() {
        empty_state_card(
            ui,
            "No Mods Installed",
            "Visit the Mod Marketplace to install Fabric, Quilt, Forge, or NeoForge mods.",
            None,
            pal,
        );
        return;
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for m in mods {
                card_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&m.name)
                                        .size(15.0)
                                        .strong()
                                        .color(if m.enabled { pal.text } else { pal.muted }),
                                );
                                status_pill(
                                    ui,
                                    if m.enabled { "ENABLED" } else { "DISABLED" },
                                    if m.enabled { pal.success } else { pal.muted },
                                    pal,
                                );
                                if let Some(ld) = &m.detected_loader {
                                    pill_badge(
                                        ui,
                                        &ld.to_uppercase(),
                                        pal.card_elevated,
                                        pal.accent_secondary,
                                    );
                                }
                            });
                            ui.label(
                                RichText::new(format!(
                                    "{} • v{} • {:.1} KB",
                                    m.file_name,
                                    m.version,
                                    m.size_bytes as f64 / 1024.0
                                ))
                                .small()
                                .color(pal.muted),
                            );
                            for w in &m.warnings {
                                ui.label(RichText::new(w).small().color(pal.warning));
                            }
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_button(ui, "Uninstall", Vec2::new(82.0, 28.0), pal).clicked()
                            {
                                state.confirm_action = Some(ConfirmAction::UninstallContent {
                                    path: m.file_path.clone(),
                                    name: m.name.clone(),
                                });
                            }
                            if secondary_button(
                                ui,
                                if m.enabled { "Disable" } else { "Enable" },
                                Vec2::new(72.0, 28.0),
                                pal,
                            )
                            .clicked()
                            {
                                let _ = toggle_mod_file(Path::new(&m.file_path));
                                state.refresh_selected_installation_context();
                            }
                            if secondary_button(ui, "Security Scan", Vec2::new(106.0, 28.0), pal)
                                .clicked()
                            {
                                match scan_mod_jar_security(Path::new(&m.file_path)) {
                                    Ok(res) => {
                                        if res.safe {
                                            state.notify(
                                                format!("{}: No security warnings", m.name),
                                                false,
                                            );
                                        } else {
                                            state.notify(res.warnings.join("; "), true);
                                        }
                                    }
                                    Err(e) => state.notify(format!("Scan error: {e}"), true),
                                }
                            }
                        });
                    });
                });
                ui.add_space(5.0);
            }
        });
}

fn render_game_doctor_section(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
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
                        RichText::new("Temporarily isolate all .jar mods to diagnose crashes without deleting them.")
                            .small()
                            .color(pal.muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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

fn render_config_editor_section(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    if state.config_files.is_empty() {
        empty_state_card(
            ui,
            "No Config Files Found",
            "Config files (options.txt, config/*.toml/json) appear after launching the profile once.",
            None,
            pal,
        );
        return;
    }

    card_frame(pal).show(ui, |ui| {
        let files = state.config_files.clone();
        let inst_dir = state
            .selected_installation()
            .map(|i| i.game_dir.clone())
            .unwrap_or_default();
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("cfg_file_pick")
                .width(280.0)
                .selected_text(if state.selected_config_path.is_empty() {
                    "Select config file..."
                } else {
                    &state.selected_config_path
                })
                .show_ui(ui, |ui| {
                    for f in &files {
                        if ui
                            .selectable_label(
                                state.selected_config_path == f.relative_path,
                                &f.relative_path,
                            )
                            .clicked()
                        {
                            state.selected_config_path = f.relative_path.clone();
                            state.selected_config_text =
                                ConfigManager::read_config(Path::new(&inst_dir), &f.relative_path)
                                    .unwrap_or_default();
                        }
                    }
                });
            if !state.selected_config_path.is_empty() {
                if primary_button(ui, "Save Config", Vec2::new(108.0, 30.0), pal).clicked() {
                    match ConfigManager::save_config(
                        Path::new(&inst_dir),
                        &state.selected_config_path,
                        &state.selected_config_text,
                    ) {
                        Ok(_) => state.notify("Config saved with backup!", false),
                        Err(e) => state.notify(format!("Save error: {e}"), true),
                    }
                }
                if secondary_button(ui, "Undo Backup", Vec2::new(108.0, 30.0), pal).clicked() {
                    if let Ok(true) = ConfigManager::undo_config(
                        Path::new(&inst_dir),
                        &state.selected_config_path,
                    ) {
                        state.selected_config_text = ConfigManager::read_config(
                            Path::new(&inst_dir),
                            &state.selected_config_path,
                        )
                        .unwrap_or_default();
                        state.notify("Restored config from backup.", false);
                    }
                }
            }
        });
        if !state.selected_config_path.is_empty() {
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut state.selected_config_text)
                            .code_editor()
                            .desired_rows(18)
                            .desired_width(f32::INFINITY),
                    );
                });
        }
    });
}
