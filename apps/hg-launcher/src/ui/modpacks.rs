use crate::app::{AppEvent, AppState};
use crate::mod_manager::import_mrpack;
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
        ui.label("Import a Modrinth `.mrpack` modpack into the currently selected installation.");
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
            if ui.button("Import .mrpack File...").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Modrinth Modpack", &["mrpack", "zip"])
                    .pick_file()
                {
                    let c = state.http.clone();
                    let tx = state.tx.clone();
                    state.notify("Importing .mrpack modpack...", false);
                    state.runtime.spawn(async move {
                        match import_mrpack(&c, &path, &inst).await {
                            Ok(n) => {
                                let _ = tx.send(AppEvent::Toast(
                                    format!("Imported {n} modpack files!"),
                                    false,
                                ));
                                let _ = tx.send(AppEvent::RefreshAll);
                            }
                            Err(e) => {
                                let _ =
                                    tx.send(AppEvent::Toast(format!("Modpack error: {e}"), true));
                            }
                        }
                    });
                }
            }
        } else {
            ui.label(RichText::new("Select or create an installation first.").color(pal.warning));
        }
    });
}
