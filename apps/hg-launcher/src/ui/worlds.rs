use crate::app::{AppEvent, AppState};
use crate::minecraft::{backup_world_zip, restore_world_zip};
use crate::ui::components::{
    danger_button, empty_state_card, loading_state_card, primary_button, secondary_button,
    status_pill,
};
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

    if state.world_op_busy {
        loading_state_card(
            ui,
            "Running world backup, restore, or staging recovery in the background...",
            pal,
        );
        ui.add_space(6.0);
    }

    // Detect orphaned `.{world}.hg-prev` or `.{world}.hg-stage` artifacts under `saves/`.
    if let Some(inst) = state.selected_installation().cloned() {
        let saves_dir = Path::new(&inst.game_dir).join("saves");
        let mut orphaned_targets: Vec<std::path::PathBuf> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&saves_dir) {
            let mut seen = std::collections::BTreeSet::new();
            for entry in rd.filter_map(Result::ok) {
                let name = entry.file_name().to_string_lossy().into_owned();
                if let Some(stem) = name.strip_prefix('.').and_then(|s| {
                    s.strip_suffix(".hg-prev")
                        .or_else(|| s.strip_suffix(".hg-stage"))
                }) {
                    if !stem.is_empty() && seen.insert(stem.to_owned()) {
                        orphaned_targets.push(saves_dir.join(stem));
                    }
                }
            }
        }
        if !orphaned_targets.is_empty() {
            card_frame(pal).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    status_pill(ui, "RECOVERY AVAILABLE", pal.warning, pal);
                    ui.label(
                        RichText::new(format!(
                            "Interrupted world restore staging detected for {} world(s). Recovery restores missing worlds from .hg-prev and cleans stale .hg-stage folders without overwriting existing worlds.",
                            orphaned_targets.len()
                        ))
                        .small()
                        .color(pal.text),
                    );
                    ui.add_enabled_ui(!state.world_op_busy, |ui| {
                        if danger_button(
                            ui,
                            "Recover All World Staging",
                            Vec2::new(190.0, 28.0),
                            pal,
                        )
                        .clicked()
                        {
                            state.world_op_busy = true;
                            let targets = orphaned_targets.clone();
                            let tx = state.tx.clone();
                            state.runtime.spawn(async move {
                                let res = tokio::task::spawn_blocking(move || {
                                    let mut count = 0usize;
                                    for t in targets {
                                        if crate::security::recover_interrupted_staging(&t)? {
                                            count += 1;
                                        }
                                    }
                                    anyhow::Ok(count)
                                })
                                .await;
                                match res {
                                    Ok(Ok(n)) => {
                                        let _ = tx.send(AppEvent::WorldOpDone {
                                            message: format!(
                                                "Recovered staging state for {n} world(s)."
                                            ),
                                            is_error: false,
                                            refresh: true,
                                        });
                                    }
                                    Ok(Err(e)) => {
                                        let _ = tx.send(AppEvent::WorldOpDone {
                                            message: format!("World recovery failed: {e}"),
                                            is_error: true,
                                            refresh: false,
                                        });
                                    }
                                    Err(e) => {
                                        let _ = tx.send(AppEvent::WorldOpDone {
                                            message: format!("World recovery panicked: {e}"),
                                            is_error: true,
                                            refresh: false,
                                        });
                                    }
                                }
                            });
                        }
                    });
                });
            });
            ui.add_space(6.0);
        }
    }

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
                            ui.add_enabled_ui(!state.world_op_busy, |ui| {
                                if crate::security::has_interrupted_staging(Path::new(&w.path))
                                    && danger_button(
                                        ui,
                                        "Recover Staging",
                                        Vec2::new(124.0, 30.0),
                                        pal,
                                    )
                                    .clicked()
                                {
                                    state.world_op_busy = true;
                                    let target_dir = std::path::PathBuf::from(&w.path);
                                    let name = w.level_name.clone();
                                    let tx = state.tx.clone();
                                    state.runtime.spawn(async move {
                                        match tokio::task::spawn_blocking(move || {
                                            crate::security::recover_interrupted_staging(
                                                &target_dir,
                                            )
                                        })
                                        .await
                                        {
                                            Ok(Ok(true)) => {
                                                let _ = tx.send(AppEvent::WorldOpDone {
                                                    message: format!(
                                                        "Recovered interrupted staging for '{name}' (existing world preserved)."
                                                    ),
                                                    is_error: false,
                                                    refresh: true,
                                                });
                                            }
                                            Ok(Ok(false)) => {
                                                let _ = tx.send(AppEvent::WorldOpDone {
                                                    message: format!(
                                                        "No staging recovery needed for '{name}'."
                                                    ),
                                                    is_error: false,
                                                    refresh: false,
                                                });
                                            }
                                            Ok(Err(e)) => {
                                                let _ = tx.send(AppEvent::WorldOpDone {
                                                    message: format!("Recovery failed: {e}"),
                                                    is_error: true,
                                                    refresh: false,
                                                });
                                            }
                                            Err(e) => {
                                                let _ = tx.send(AppEvent::WorldOpDone {
                                                    message: format!("Recovery task panicked: {e}"),
                                                    is_error: true,
                                                    refresh: false,
                                                });
                                            }
                                        }
                                    });
                                }
                                if primary_button(ui, "Backup ZIP", Vec2::new(104.0, 30.0), pal)
                                    .clicked()
                                {
                                    if let Some(dest) = rfd::FileDialog::new()
                                        .set_file_name(format!("{}-backup.zip", w.folder_name))
                                        .add_filter("ZIP Archive", &["zip"])
                                        .save_file()
                                    {
                                        state.world_op_busy = true;
                                        let src_dir = std::path::PathBuf::from(&w.path);
                                        let name = w.level_name.clone();
                                        let tx = state.tx.clone();
                                        state.notify(
                                            format!("Backing up world '{}'...", name),
                                            false,
                                        );
                                        state.runtime.spawn(async move {
                                            match tokio::task::spawn_blocking(move || {
                                                backup_world_zip(&src_dir, &dest)
                                            })
                                            .await
                                            {
                                                Ok(Ok(sz)) => {
                                                    let _ = tx.send(AppEvent::WorldOpDone {
                                                        message: format!(
                                                            "Backed up '{}' ({:.1} KB).",
                                                            name,
                                                            sz as f64 / 1024.0
                                                        ),
                                                        is_error: false,
                                                        refresh: false,
                                                    });
                                                }
                                                Ok(Err(e)) => {
                                                    let _ = tx.send(AppEvent::WorldOpDone {
                                                        message: format!("Backup failed: {e}"),
                                                        is_error: true,
                                                        refresh: false,
                                                    });
                                                }
                                                Err(e) => {
                                                    let _ = tx.send(AppEvent::WorldOpDone {
                                                        message: format!(
                                                            "Backup task panicked: {e}"
                                                        ),
                                                        is_error: true,
                                                        refresh: false,
                                                    });
                                                }
                                            }
                                        });
                                    }
                                }
                                if secondary_button(
                                    ui,
                                    "Restore ZIP...",
                                    Vec2::new(112.0, 30.0),
                                    pal,
                                )
                                .clicked()
                                {
                                    if let Some(src_zip) = rfd::FileDialog::new()
                                        .add_filter("ZIP Archive", &["zip"])
                                        .pick_file()
                                    {
                                        state.world_op_busy = true;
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
                                                    let _ = tx.send(AppEvent::WorldOpDone {
                                                        message: format!(
                                                            "Restored world '{}' ({n} files).",
                                                            name
                                                        ),
                                                        is_error: false,
                                                        refresh: true,
                                                    });
                                                }
                                                Ok(Err(e)) => {
                                                    let _ = tx.send(AppEvent::WorldOpDone {
                                                        message: format!(
                                                            "Restore failed (original kept intact): {e}"
                                                        ),
                                                        is_error: true,
                                                        refresh: false,
                                                    });
                                                }
                                                Err(e) => {
                                                    let _ = tx.send(AppEvent::WorldOpDone {
                                                        message: format!(
                                                            "Restore task panicked: {e}"
                                                        ),
                                                        is_error: true,
                                                        refresh: false,
                                                    });
                                                }
                                            }
                                        });
                                    }
                                }
                            });
                        });
                    });
                });
                ui.add_space(6.0);
            }
        });
}
