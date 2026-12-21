use crate::app::{AppEvent, AppState};
use crate::mod_manager::{
    create_backup_snapshot, export_mrpack, import_mrpack, installer::DEFAULT_MAX_BACKUP_SNAPSHOTS,
};
use crate::ui::theme::{card_frame, HgPalette};
use egui::{RichText, Ui};

pub fn render_modpacks(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    ui.heading(
        RichText::new("HG Modpack Studio (.mrpack)")
            .size(22.0)
            .strong(),
    );
    ui.add_space(6.0);

    card_frame(pal).show(ui, |ui| {
        ui.label("Import, export, or back up a Modrinth `.mrpack` modpack for the selected installation.");
        ui.add_space(8.0);
        if let Some(inst) = state.selected_installation().cloned() {
            ui.label(
                RichText::new(format!(
                    "Target Installation: {} ({})",
                    inst.name, inst.base_version
                ))
                .color(pal.accent),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Import .mrpack File...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Modrinth Modpack", &["mrpack", "zip"])
                        .pick_file()
                    {
                        let c = state.http.clone();
                        let tx = state.tx.clone();
                        let inst_clone = inst.clone();
                        state.notify("Importing .mrpack modpack...", false);
                        state.runtime.spawn(async move {
                            match import_mrpack(&c, &path, &inst_clone).await {
                                Ok(n) => {
                                    let _ = tx.send(AppEvent::Toast(
                                        format!("Imported {n} modpack files!"),
                                        false,
                                    ));
                                    let _ = tx.send(AppEvent::RefreshAll);
                                }
                                Err(e) => {
                                    let _ = tx.send(AppEvent::Toast(
                                        format!("Modpack error: {e}"),
                                        true,
                                    ));
                                }
                            }
                        });
                    }
                }

                if ui.button("Export .mrpack...").clicked() {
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
                                    let _ = tx.send(AppEvent::Toast(
                                        format!("Exported {n} override files to .mrpack!"),
                                        false,
                                    ));
                                }
                                Ok(Err(e)) => {
                                    let _ = tx.send(AppEvent::Toast(
                                        format!("Export failed: {e}"),
                                        true,
                                    ));
                                }
                                Err(e) => {
                                    let _ = tx.send(AppEvent::Toast(
                                        format!("Export task panicked: {e}"),
                                        true,
                                    ));
                                }
                            }
                        });
                    }
                }

                if ui.button("Create Backup Snapshot").clicked() {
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
                                let _ = db.insert_backup_entry(
                                    &crate::database::models::BackupEntry {
                                        id: uuid::Uuid::new_v4().to_string(),
                                        kind: "instance".to_owned(),
                                        target_id: inst_id,
                                        target_name: inst_name,
                                        backup_path: path.to_string_lossy().into_owned(),
                                        size_bytes,
                                        created_at: hg_logging::unix_millis_now(),
                                        notes: Some("manual snapshot".to_owned()),
                                    },
                                );
                                let _ = tx.send(AppEvent::Toast(
                                    format!(
                                        "Backup saved: {}",
                                        path.file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("snapshot.zip")
                                    ),
                                    false,
                                ));
                            }
                            Ok(Err(e)) => {
                                let _ = tx.send(AppEvent::Toast(
                                    format!("Backup failed: {e}"),
                                    true,
                                ));
                            }
                            Err(e) => {
                                let _ = tx.send(AppEvent::Toast(
                                    format!("Backup task panicked: {e}"),
                                    true,
                                ));
                            }
                        }
                    });
                }

                if ui.button("Restore Backup...").clicked() {
                    if let Some(zip_path) = rfd::FileDialog::new()
                        .add_filter("ZIP Backup", &["zip"])
                        .pick_file()
                    {
                        let target_dir = std::path::PathBuf::from(&inst.game_dir);
                        let tx = state.tx.clone();
                        state.notify("Restoring backup safely...", false);
                        state.runtime.spawn(async move {
                            match tokio::task::spawn_blocking(move || {
                                crate::mod_manager::restore_backup_archive(&zip_path, &target_dir)
                            })
                            .await
                            {
                                Ok(Ok(n)) => {
                                    let _ = tx.send(AppEvent::Toast(
                                        format!("Restored {n} files safely!"),
                                        false,
                                    ));
                                    let _ = tx.send(AppEvent::RefreshAll);
                                }
                                Ok(Err(e)) => {
                                    let _ = tx.send(AppEvent::Toast(
                                        format!("Restore failed (original kept intact): {e}"),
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
        } else {
            ui.label(RichText::new("Select or create an installation first.").color(pal.warning));
        }
    });
}
