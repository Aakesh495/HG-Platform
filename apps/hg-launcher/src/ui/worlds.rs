use crate::app::{AppEvent, AppState};
use crate::minecraft::{backup_world_zip, restore_world_zip};
use crate::ui::components::{empty_state_card, primary_button, secondary_button, status_pill};
use crate::ui::theme::{card_frame, HgPalette};
use egui::{RichText, Ui, Vec2};
use std::path::Path;

pub fn render_worlds(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("Saved Worlds ({})", state.worlds.len()))
                .size(16.0)
                .strong()
                .color(pal.text),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if secondary_button(ui, "Refresh Worlds", Vec2::new(124.0, 30.0), pal).clicked() {
                state.refresh_selected_installation_context();
            }
        });
    });
    ui.add_space(8.0);

    if state.worlds.is_empty() {
        empty_state_card(
            ui,
            "No Saved Worlds Found",
            "Worlds appear here once you create or play a singleplayer world in the active profile.",
            None,
            pal,
        );
        return;
    }

    let worlds = state.worlds.clone();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for w in worlds {
                card_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&w.level_name)
                                        .size(15.5)
                                        .strong()
                                        .color(pal.text),
                                );
                                let badge_lbl = if w.is_corrupted {
                                    "CORRUPTED".to_string()
                                } else {
                                    w.game_type.to_uppercase()
                                };
                                status_pill(
                                    ui,
                                    &badge_lbl,
                                    if w.is_corrupted {
                                        pal.danger
                                    } else {
                                        pal.accent_secondary
                                    },
                                    pal,
                                );
                            });
                            ui.label(
                                RichText::new(format!(
                                    "Folder: {}  •  Size: {:.2} MB",
                                    w.folder_name,
                                    w.size_bytes as f64 / (1024.0 * 1024.0),
                                ))
                                .small()
                                .color(if w.is_corrupted {
                                    pal.danger
                                } else {
                                    pal.muted
                                }),
                            );
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if secondary_button(ui, "Open Folder", Vec2::new(104.0, 30.0), pal)
                                .clicked()
                            {
                                let _ = open::that(&w.path);
                            }
                            if primary_button(ui, "Backup ZIP", Vec2::new(104.0, 30.0), pal)
                                .clicked()
                            {
                                if let Some(dest) = rfd::FileDialog::new()
                                    .set_file_name(format!("{}-backup.zip", w.folder_name))
                                    .add_filter("ZIP Archive", &["zip"])
                                    .save_file()
                                {
                                    match backup_world_zip(Path::new(&w.path), &dest) {
                                        Ok(sz) => state.notify(
                                            format!(
                                                "Backed up {} ({:.1} KB)",
                                                w.level_name,
                                                sz as f64 / 1024.0
                                            ),
                                            false,
                                        ),
                                        Err(e) => state.notify(format!("Backup failed: {e}"), true),
                                    }
                                }
                            }
                            if secondary_button(ui, "Restore ZIP...", Vec2::new(112.0, 30.0), pal)
                                .clicked()
                            {
                                if let Some(src_zip) = rfd::FileDialog::new()
                                    .add_filter("ZIP Archive", &["zip"])
                                    .pick_file()
                                {
                                    let target_dir = std::path::PathBuf::from(&w.path);
                                    let name = w.level_name.clone();
                                    let tx = state.tx.clone();
                                    state.notify(
                                        format!("Restoring world '{}' safely...", name),
                                        false,
                                    );
                                    state.runtime.spawn(async move {
                                        match tokio::task::spawn_blocking(move || {
                                            restore_world_zip(&src_zip, &target_dir)
                                        })
                                        .await
                                        {
                                            Ok(Ok(n)) => {
                                                let _ = tx.send(AppEvent::Toast(
                                                    format!(
                                                        "Restored world '{}' ({n} files).",
                                                        name
                                                    ),
                                                    false,
                                                ));
                                                let _ = tx.send(AppEvent::RefreshAll);
                                            }
                                            Ok(Err(e)) => {
                                                let _ = tx.send(AppEvent::Toast(
                                                    format!(
                                                        "Restore failed (original kept intact): {e}"
                                                    ),
                                                    true,
                                                ));
                                            }
                                            Err(e) => {
                                                let _ = tx.send(AppEvent::Toast(
                                                    format!("Restore task panicked: {e}"),
                                                    true,
                                                ));
                                            }
                                        }
                                    });
                                }
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
        });
}
