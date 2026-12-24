use crate::app::{AppEvent, AppState, ConfirmAction};
use crate::mod_manager::{
    create_backup_snapshot, export_mrpack, import_mrpack, installer::DEFAULT_MAX_BACKUP_SNAPSHOTS,
};
use crate::ui::components::{
    danger_button, empty_state_card, loading_state_card, primary_button, secondary_button,
    status_pill,
};
use crate::ui::theme::{card_frame, HgPalette};
use egui::{RichText, Ui, Vec2};
use hg_logging::format_unix_millis_utc;

pub fn render_modpacks(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    let Some(inst) = state.selected_installation().cloned() else {
        empty_state_card(
            ui,
            "No Installation Selected",
            "Select or create a Minecraft installation to import/export .mrpack modpacks and manage backups.",
            None,
            pal,
        );
        return;
    };

    if state.modpack_busy {
        loading_state_card(
            ui,
            "Running modpack or backup operation in the background...",
            pal,
        );
        ui.add_space(6.0);
    }

    card_frame(pal).show(ui, |ui| {
        ui.label(
            RichText::new("Modpack Studio (.mrpack) & Backup Snapshots")
                .size(16.0)
                .strong()
                .color(pal.text),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "Target Installation: {} ({} {})",
                inst.name,
                inst.base_version,
                inst.loader_type.label()
            ))
            .small()
            .color(pal.accent_secondary),
        );
        ui.add_space(8.0);
        ui.add_enabled_ui(!state.modpack_busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                if primary_button(ui, "Import .mrpack...", Vec2::new(146.0, 30.0), pal).clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Modrinth Modpack", &["mrpack", "zip"])
                        .pick_file()
                    {
                        state.modpack_busy = true;
                        let c = state.http.clone();
                        let tx = state.tx.clone();
                        let inst_clone = inst.clone();
                        state.notify("Importing .mrpack modpack...", false);
                        state.runtime.spawn(async move {
                            match import_mrpack(&c, &path, &inst_clone).await {
                                Ok(n) => {
                                    let _ = tx.send(AppEvent::ModpackOpDone {
                                        message: format!("Imported {n} modpack files."),
                                        is_error: false,
                                        refresh: true,
                                    });
                                }
                                Err(e) => {
                                    let _ = tx.send(AppEvent::ModpackOpDone {
                                        message: format!("Modpack error: {e}"),
                                        is_error: true,
                                        refresh: false,
                                    });
                                }
                            }
                        });
                    }
                }

                if secondary_button(ui, "Export .mrpack...", Vec2::new(146.0, 30.0), pal).clicked()
                {
                    let default_name = format!(
                        "{}.mrpack",
                        inst.name
                            .chars()
                            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                            .collect::<String>()
                    );
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Modrinth Modpack", &["mrpack"])
                        .set_file_name(&default_name)
                        .save_file()
                    {
                        state.modpack_busy = true;
                        let inst_clone = inst.clone();
                        let tx = state.tx.clone();
                        state.notify("Exporting .mrpack modpack...", false);
                        state.runtime.spawn(async move {
                            match tokio::task::spawn_blocking(move || {
                                export_mrpack(&inst_clone, &path)
                            })
                            .await
                            {
                                Ok(Ok(n)) => {
                                    let _ = tx.send(AppEvent::ModpackOpDone {
                                        message: format!("Exported {n} override files to .mrpack."),
                                        is_error: false,
                                        refresh: false,
                                    });
                                }
                                Ok(Err(e)) => {
                                    let _ = tx.send(AppEvent::ModpackOpDone {
                                        message: format!("Export failed: {e}"),
                                        is_error: true,
                                        refresh: false,
                                    });
                                }
                                Err(e) => {
                                    let _ = tx.send(AppEvent::ModpackOpDone {
                                        message: format!("Export task panicked: {e}"),
                                        is_error: true,
                                        refresh: false,
                                    });
                                }
                            }
                        });
                    }
                }

                if secondary_button(ui, "Create Backup Snapshot", Vec2::new(178.0, 30.0), pal)
                    .clicked()
                {
                    state.modpack_busy = true;
                    let game_dir = std::path::PathBuf::from(&inst.game_dir);
                    let backups_dir = state.data_dir.join("backups").join(&inst.id);
                    let label = inst.base_version.clone();
                    let db = state.db.clone();
                    let inst_id = inst.id.clone();
                    let inst_name = inst.name.clone();
                    let tx = state.tx.clone();
                    state.notify("Creating backup snapshot...", false);
                    state.runtime.spawn(async move {
                        match tokio::task::spawn_blocking(move || {
                            create_backup_snapshot(
                                &game_dir,
                                &backups_dir,
                                &label,
                                DEFAULT_MAX_BACKUP_SNAPSHOTS,
                            )
                        })
                        .await
                        {
                            Ok(Ok(path)) => {
                                let size_bytes =
                                    std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                                let _ =
                                    db.insert_backup_entry(&crate::database::models::BackupEntry {
                                        id: uuid::Uuid::new_v4().to_string(),
                                        kind: "instance".to_owned(),
                                        target_id: inst_id,
                                        target_name: inst_name,
                                        backup_path: path.to_string_lossy().into_owned(),
                                        size_bytes,
                                        created_at: hg_logging::unix_millis_now(),
                                        notes: Some("manual snapshot".to_owned()),
                                    });
                                let _ = tx.send(AppEvent::ModpackOpDone {
                                    message: format!(
                                        "Backup saved: {}",
                                        path.file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("snapshot.zip")
                                    ),
                                    is_error: false,
                                    refresh: true,
                                });
                            }
                            Ok(Err(e)) => {
                                let _ = tx.send(AppEvent::ModpackOpDone {
                                    message: format!("Backup failed: {e}"),
                                    is_error: true,
                                    refresh: false,
                                });
                            }
                            Err(e) => {
                                let _ = tx.send(AppEvent::ModpackOpDone {
                                    message: format!("Backup task panicked: {e}"),
                                    is_error: true,
                                    refresh: false,
                                });
                            }
                        }
                    });
                }

                if secondary_button(ui, "Restore Backup File...", Vec2::new(168.0, 30.0), pal)
                    .clicked()
                {
                    if let Some(zip_path) = rfd::FileDialog::new()
                        .add_filter("ZIP Backup", &["zip"])
                        .pick_file()
                    {
                        spawn_backup_restore(
                            state,
                            zip_path,
                            std::path::PathBuf::from(&inst.game_dir),
                        );
                    }
                }
            });
        });
    });

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!(
                "Backup Index ({})",
                state.backup_entries_cache.len()
            ))
            .size(15.5)
            .strong()
            .color(pal.text),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if secondary_button(ui, "Refresh Index", Vec2::new(112.0, 26.0), pal).clicked() {
                state.refresh_backup_entries();
            }
        });
    });
    ui.add_space(6.0);

    if state.backup_entries_cache.is_empty() {
        empty_state_card(
            ui,
            "No Indexed Backups",
            "Create a backup snapshot above to track, restore, and safely manage instance backups.",
            None,
            pal,
        );
        return;
    }

    let backups = state.backup_entries_cache.clone();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for b in backups {
                let exists = std::path::Path::new(&b.backup_path).is_file();
                let display_name = std::path::Path::new(&b.backup_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&b.target_name)
                    .to_owned();
                card_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&display_name)
                                        .size(14.0)
                                        .strong()
                                        .color(pal.text),
                                );
                                status_pill(
                                    ui,
                                    if exists {
                                        "VERIFIED FILE"
                                    } else {
                                        "MISSING FILE"
                                    },
                                    if exists { pal.success } else { pal.danger },
                                    pal,
                                );
                            });
                            ui.label(
                                RichText::new(format!(
                                    "{} • {:.2} MB • {}",
                                    format_unix_millis_utc(b.created_at),
                                    b.size_bytes as f64 / (1024.0 * 1024.0),
                                    b.notes.as_deref().unwrap_or("snapshot")
                                ))
                                .small()
                                .color(pal.muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_enabled_ui(!state.modpack_busy, |ui| {
                                if danger_button(ui, "Delete", Vec2::new(76.0, 28.0), pal).clicked()
                                {
                                    state.confirm_action = Some(ConfirmAction::DeleteBackup {
                                        id: b.id.clone(),
                                        name: display_name.clone(),
                                        backup_path: b.backup_path.clone(),
                                    });
                                }
                                if exists
                                    && secondary_button(ui, "Restore", Vec2::new(82.0, 28.0), pal)
                                        .clicked()
                                {
                                    spawn_backup_restore(
                                        state,
                                        std::path::PathBuf::from(&b.backup_path),
                                        std::path::PathBuf::from(&inst.game_dir),
                                    );
                                }
                            });
                        });
                    });
                });
                ui.add_space(5.0);
            }
        });
}

fn spawn_backup_restore(
    state: &mut AppState,
    zip_path: std::path::PathBuf,
    target_dir: std::path::PathBuf,
) {
    state.modpack_busy = true;
    let tx = state.tx.clone();
    state.notify("Restoring backup safely...", false);
    state.runtime.spawn(async move {
        match tokio::task::spawn_blocking(move || {
            crate::mod_manager::restore_backup_archive(&zip_path, &target_dir)
        })
        .await
        {
            Ok(Ok(n)) => {
                let _ = tx.send(AppEvent::ModpackOpDone {
                    message: format!("Restored {n} files safely."),
                    is_error: false,
                    refresh: true,
                });
            }
            Ok(Err(e)) => {
                let _ = tx.send(AppEvent::ModpackOpDone {
                    message: format!("Restore failed (original kept intact): {e}"),
                    is_error: true,
                    refresh: false,
                });
            }
            Err(e) => {
                let _ = tx.send(AppEvent::ModpackOpDone {
                    message: format!("Restore task panicked: {e}"),
                    is_error: true,
                    refresh: false,
                });
            }
        }
    });
}
