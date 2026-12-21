use crate::app::{AppEvent, AppState};
use crate::services::{
    build_custom_game_entry, launch_external_game, refresh_game_statuses, scan_folder_for_games,
};
use crate::ui::components::{
    danger_button, empty_state_card, error_banner, loading_state_card, primary_button,
    secondary_button, status_pill,
};
use crate::ui::theme::{card_frame, HgPalette};
use egui::{Color32, RichText, Ui, Vec2};
use hg_platform_core::{GameEntryStatus, GameSource};

pub fn render_windows_games(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    ui.horizontal(|ui| {
        if primary_button(ui, "+ Add Game...", Vec2::new(124.0, 32.0), pal).clicked() {
            if let Some(exe) = rfd::FileDialog::new()
                .add_filter("Windows Executable", &["exe"])
                .pick_file()
            {
                match build_custom_game_entry(&exe, None) {
                    Ok(entry) => {
                        if let Err(e) = state.db.upsert_game(&entry) {
                            state.notify(format!("Failed to save game: {e}"), true);
                        } else {
                            if let Ok(list) = state.db.list_games() {
                                state.games = list;
                            }
                            state.notify(format!("Added '{}'.", entry.title), false);
                        }
                    }
                    Err(e) => state.notify(format!("Invalid executable: {e}"), true),
                }
            }
        }

        if secondary_button(ui, "Scan Folder...", Vec2::new(124.0, 32.0), pal).clicked()
            && !state.games_scanning
        {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                state.games_scanning = true;
                state.games_error = None;
                let db = state.db.clone();
                let tx = state.tx.clone();
                state.runtime.spawn(async move {
                    let res =
                        tokio::task::spawn_blocking(move || scan_folder_for_games(&dir)).await;
                    match res {
                        Ok(Ok(found)) => {
                            let mut added = 0usize;
                            for game in found {
                                if db.upsert_game(&game).is_ok() {
                                    added += 1;
                                }
                            }
                            let _ = tx.send(AppEvent::GamesScanDone { added, error: None });
                        }
                        Ok(Err(e)) => {
                            let _ = tx.send(AppEvent::GamesScanDone {
                                added: 0,
                                error: Some(e.to_string()),
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(AppEvent::GamesScanDone {
                                added: 0,
                                error: Some(format!("Scan task panicked: {e}")),
                            });
                        }
                    }
                });
            }
        }

        if secondary_button(ui, "Refresh Status", Vec2::new(124.0, 32.0), pal).clicked() {
            let mut list = state.games.clone();
            refresh_game_statuses(&mut list);
            for g in &list {
                let _ = state.db.update_game_status(&g.id, g.status);
            }
            state.games = list;
            state.notify("Game executable statuses refreshed.", false);
        }
    });

    ui.add_space(8.0);

    if state.games_scanning {
        loading_state_card(ui, "Scanning selected folder read-only for games...", pal);
        ui.add_space(6.0);
    }

    if let Some(err) = state.games_error.clone() {
        if error_banner(ui, &err, Some("Dismiss"), pal) {
            state.games_error = None;
        }
        ui.add_space(6.0);
    }

    if state.games.is_empty() {
        empty_state_card(
            ui,
            "No External Games Registered",
            "Add a Windows executable manually or run an opt-in read-only folder scan.",
            None,
            pal,
        );
        return;
    }

    let snapshot = state.games.clone();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for game in snapshot {
                card_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&game.title)
                                        .size(15.0)
                                        .strong()
                                        .color(pal.text),
                                );
                                let source_lbl = match game.source {
                                    GameSource::Custom => "CUSTOM",
                                    GameSource::Steam => "STEAM",
                                    GameSource::LocalFolder => "LOCAL",
                                };
                                status_pill(ui, source_lbl, pal.info, pal);
                                let (st_lbl, st_col) = match game.status {
                                    GameEntryStatus::Ready => ("READY", pal.success),
                                    GameEntryStatus::Missing => ("MISSING", pal.danger),
                                };
                                status_pill(ui, st_lbl, st_col, pal);
                            });
                            ui.label(
                                RichText::new(&game.exe_path)
                                    .small()
                                    .color(Color32::from_rgb(148, 163, 184)),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_button(ui, "Remove", Vec2::new(78.0, 28.0), pal).clicked() {
                                if let Err(e) = state.db.delete_game(&game.id) {
                                    state.notify(format!("Remove failed: {e}"), true);
                                } else if let Ok(list) = state.db.list_games() {
                                    state.games = list;
                                }
                            }
                            if primary_button(ui, "Launch", Vec2::new(84.0, 28.0), pal).clicked() {
                                match launch_external_game(&game) {
                                    Ok(pid) => {
                                        let _ = state.db.record_game_launch(&game.id);
                                        if let Ok(list) = state.db.list_games() {
                                            state.games = list;
                                        }
                                        state.notify(
                                            format!("Launched '{}' (PID {pid}).", game.title),
                                            false,
                                        );
                                    }
                                    Err(e) => {
                                        state.notify(format!("Launch failed: {e}"), true);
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
