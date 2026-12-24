use crate::app::{AppEvent, AppState};
use crate::services::{
    build_custom_game_entry, discover_steam_games, launch_external_game, refresh_game_statuses,
    scan_folder_for_games, validate_game_exe, validate_launch_args,
};
use crate::ui::components::{
    danger_button, empty_state_card, error_banner, loading_state_card, primary_button,
    secondary_button, status_pill,
};
use crate::ui::theme::{card_frame, HgPalette};
use egui::{Color32, RichText, Ui, Vec2};
use hg_platform_core::{GameEntryStatus, GameSource};

fn spawn_steam_scan(state: &mut AppState, root: Option<std::path::PathBuf>) {
    state.steam_scanning = true;
    state.steam_scan_error = None;
    let tx = state.tx.clone();
    state.runtime.spawn(async move {
        let res = tokio::task::spawn_blocking(move || discover_steam_games(root.as_deref())).await;
        match res {
            Ok(Ok(found)) => {
                let _ = tx.send(AppEvent::SteamScanDone { found, error: None });
            }
            Ok(Err(e)) => {
                let _ = tx.send(AppEvent::SteamScanDone {
                    found: Vec::new(),
                    error: Some(e.to_string()),
                });
            }
            Err(e) => {
                let _ = tx.send(AppEvent::SteamScanDone {
                    found: Vec::new(),
                    error: Some(format!("Steam scan task panicked: {e}")),
                });
            }
        }
    });
}

pub fn render_windows_games(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    ui.horizontal_wrapped(|ui| {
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

        if secondary_button(ui, "Scan Steam", Vec2::new(112.0, 32.0), pal).clicked()
            && !state.steam_scanning
        {
            spawn_steam_scan(state, None);
        }

        if secondary_button(ui, "Scan Steam Folder...", Vec2::new(158.0, 32.0), pal).clicked()
            && !state.steam_scanning
        {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                spawn_steam_scan(state, Some(dir));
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
    if state.steam_scanning {
        loading_state_card(
            ui,
            "Discovering Steam libraries (VDF/ACF) read-only...",
            pal,
        );
        ui.add_space(6.0);
    }

    if let Some(err) = state.games_error.clone() {
        if error_banner(ui, &err, Some("Dismiss"), pal) {
            state.games_error = None;
        }
        ui.add_space(6.0);
    }
    if let Some(err) = state.steam_scan_error.clone() {
        if error_banner(ui, &err, Some("Dismiss"), pal) {
            state.steam_scan_error = None;
        }
        ui.add_space(6.0);
    }

    // Discovered Steam Games review panel (no silent auto-registration)
    if !state.steam_discovered_games.is_empty() {
        let existing_exes: std::collections::HashSet<String> = state
            .games
            .iter()
            .map(|g| g.exe_path.to_ascii_lowercase())
            .collect();
        let discovered = state.steam_discovered_games.clone();
        let new_count = discovered
            .iter()
            .filter(|g| !existing_exes.contains(&g.exe_path.to_ascii_lowercase()))
            .count();

        card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "Discovered Steam Games ({} found, {} new)",
                        discovered.len(),
                        new_count
                    ))
                    .size(14.5)
                    .strong()
                    .color(pal.text),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, "Dismiss", Vec2::new(80.0, 26.0), pal).clicked() {
                        state.steam_discovered_games.clear();
                    }
                    if new_count > 0
                        && primary_button(
                            ui,
                            &format!("Register All New ({new_count})"),
                            Vec2::new(158.0, 26.0),
                            pal,
                        )
                        .clicked()
                    {
                        let mut added = 0usize;
                        for cand in &discovered {
                            if !existing_exes.contains(&cand.exe_path.to_ascii_lowercase())
                                && state.db.upsert_game(cand).is_ok()
                            {
                                added += 1;
                            }
                        }
                        if let Ok(list) = state.db.list_games() {
                            state.games = list;
                        }
                        state.notify(format!("Registered {added} Steam game(s)."), false);
                    }
                });
            });
            ui.add_space(4.0);
            for cand in discovered {
                let is_dup = existing_exes.contains(&cand.exe_path.to_ascii_lowercase());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&cand.title).strong().color(pal.text));
                    if is_dup {
                        status_pill(ui, "REGISTERED", pal.muted, pal);
                    } else {
                        status_pill(ui, "NEW", pal.success, pal);
                    }
                    ui.label(RichText::new(&cand.exe_path).small().color(pal.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !is_dup
                            && secondary_button(ui, "Register", Vec2::new(82.0, 24.0), pal)
                                .clicked()
                        {
                            match state.db.upsert_game(&cand) {
                                Ok(()) => {
                                    if let Ok(list) = state.db.list_games() {
                                        state.games = list;
                                    }
                                    state.notify(format!("Registered '{}'.", cand.title), false);
                                }
                                Err(e) => state.notify(format!("Register failed: {e}"), true),
                            }
                        }
                    });
                });
            }
        });
        ui.add_space(8.0);
    }

    // Inline Game Profile Editor (Create / Rename / Edit args, working dir, notes)
    if let Some(mut draft) = state.editing_game_profile.clone() {
        card_frame(pal).show(ui, |ui| {
            ui.label(
                RichText::new("Edit Game Launch Profile")
                    .size(14.5)
                    .strong()
                    .color(pal.accent_secondary),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Name:").small().color(pal.muted));
                ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(200.0));
                ui.label(RichText::new("Launch Args:").small().color(pal.muted));
                ui.add(egui::TextEdit::singleline(&mut draft.launch_args).desired_width(240.0));
            });
            ui.horizontal(|ui| {
                let mut wd = draft.working_dir.clone().unwrap_or_default();
                let mut notes = draft.notes.clone().unwrap_or_default();
                ui.label(RichText::new("Working Dir:").small().color(pal.muted));
                ui.add(egui::TextEdit::singleline(&mut wd).desired_width(220.0));
                ui.label(RichText::new("Notes:").small().color(pal.muted));
                ui.add(egui::TextEdit::singleline(&mut notes).desired_width(200.0));
                draft.working_dir = (!wd.trim().is_empty()).then_some(wd.trim().to_owned());
                draft.notes = (!notes.trim().is_empty()).then_some(notes.trim().to_owned());
            });
            ui.add_space(4.0);
            let mut close = false;
            ui.horizontal(|ui| {
                if primary_button(ui, "Save Changes", Vec2::new(118.0, 28.0), pal).clicked() {
                    let name = draft.name.trim().to_owned();
                    if name.is_empty() {
                        state.notify("Profile name cannot be empty.", true);
                    } else if let Err(e) = validate_launch_args(&draft.launch_args) {
                        state.notify(format!("Invalid launch args: {e}"), true);
                    } else {
                        draft.name = name;
                        draft.updated_at = hg_logging::unix_millis_now();
                        match state.db.upsert_game_profile(&draft) {
                            Ok(()) => {
                                state.refresh_game_profiles();
                                state.notify(format!("Saved profile '{}'.", draft.name), false);
                                close = true;
                            }
                            Err(e) => state.notify(format!("Profile save failed: {e}"), true),
                        }
                    }
                }
                if secondary_button(ui, "Cancel", Vec2::new(82.0, 28.0), pal).clicked() {
                    close = true;
                }
            });
            state.editing_game_profile = if close { None } else { Some(draft) };
        });
        ui.add_space(8.0);
    }

    if state.games.is_empty() {
        empty_state_card(
            ui,
            "No External Games Registered",
            "Add a Windows executable manually, run a folder scan, or click Scan Steam.",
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
                            if !game.launch_args.trim().is_empty() {
                                ui.label(
                                    RichText::new(format!("Args: {}", game.launch_args))
                                        .small()
                                        .color(pal.muted),
                                );
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_button(ui, "Remove", Vec2::new(78.0, 28.0), pal).clicked() {
                                if let Err(e) = state.db.delete_game(&game.id) {
                                    state.notify(format!("Remove failed: {e}"), true);
                                } else if let Ok(list) = state.db.list_games() {
                                    state.games = list;
                                    state.refresh_game_profiles();
                                }
                            }
                            if primary_button(ui, "Launch", Vec2::new(84.0, 28.0), pal).clicked() {
                                if let Err(e) = validate_launch_args(&game.launch_args) {
                                    state.notify(format!("Invalid launch args: {e}"), true);
                                } else {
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
                            }
                            if game.status == GameEntryStatus::Missing
                                && secondary_button(ui, "Relink...", Vec2::new(82.0, 28.0), pal)
                                    .clicked()
                            {
                                if let Some(new_exe) = rfd::FileDialog::new()
                                    .add_filter("Windows Executable", &["exe"])
                                    .pick_file()
                                {
                                    if let Some(exe_str) = new_exe.to_str() {
                                        match validate_game_exe(exe_str) {
                                            Ok(GameEntryStatus::Ready) => {
                                                let dir_str = new_exe
                                                    .parent()
                                                    .map(|p| p.to_string_lossy().into_owned())
                                                    .unwrap_or_default();
                                                if let Err(e) = state
                                                    .db
                                                    .relink_game_exe(&game.id, exe_str, &dir_str)
                                                {
                                                    state.notify(
                                                        format!("Relink failed: {e}"),
                                                        true,
                                                    );
                                                } else if let Ok(list) = state.db.list_games() {
                                                    state.games = list;
                                                    state.notify(
                                                        format!("Relinked '{}'.", game.title),
                                                        false,
                                                    );
                                                }
                                            }
                                            Ok(GameEntryStatus::Missing) => {
                                                state.notify(
                                                    "Selected executable was not found on disk.",
                                                    true,
                                                );
                                            }
                                            Err(e) => {
                                                state.notify(
                                                    format!("Invalid executable: {e}"),
                                                    true,
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                            if secondary_button(ui, "New Profile", Vec2::new(92.0, 28.0), pal)
                                .clicked()
                            {
                                let now = hg_logging::unix_millis_now();
                                let count = state
                                    .game_profiles_cache
                                    .get(&game.id)
                                    .map(|v| v.len())
                                    .unwrap_or(0);
                                state.editing_game_profile =
                                    Some(hg_platform_core::GameProfileDto {
                                        id: uuid::Uuid::new_v4().to_string(),
                                        game_id: game.id.clone(),
                                        name: format!("{} Profile {}", game.title, count + 1),
                                        launch_args: game.launch_args.clone(),
                                        working_dir: game.working_dir.clone(),
                                        notes: None,
                                        created_at: now,
                                        updated_at: now,
                                    });
                            }
                        });
                    });

                    // Cached profiles list (zero per-frame SQLite queries; no `.take(6)` cap!)
                    if let Some(profiles) = state.game_profiles_cache.get(&game.id).cloned() {
                        if !profiles.is_empty() {
                            ui.add_space(6.0);
                            egui::CollapsingHeader::new(format!(
                                "Saved Launch Profiles ({})",
                                profiles.len()
                            ))
                            .id_salt(format!("gp_list_{}", game.id))
                            .default_open(profiles.len() <= 4)
                            .show(ui, |ui| {
                                for prof in profiles {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(&prof.name)
                                                .small()
                                                .strong()
                                                .color(pal.text),
                                        );
                                        if !prof.launch_args.is_empty() {
                                            ui.label(
                                                RichText::new(format!("[{}]", prof.launch_args))
                                                    .small()
                                                    .color(pal.muted),
                                            );
                                        }
                                        if secondary_button(ui, "Apply", Vec2::new(60.0, 22.0), pal)
                                            .clicked()
                                        {
                                            if let Err(e) = validate_launch_args(&prof.launch_args)
                                            {
                                                state.notify(
                                                    format!("Invalid profile launch args: {e}"),
                                                    true,
                                                );
                                            } else if let Err(e) = state.db.apply_game_profile(
                                                &game.id,
                                                &prof.launch_args,
                                                prof.working_dir.as_deref(),
                                            ) {
                                                state.notify(
                                                    format!("Failed to apply profile: {e}"),
                                                    true,
                                                );
                                            } else if let Ok(list) = state.db.list_games() {
                                                state.games = list;
                                                state.notify(
                                                    format!(
                                                        "Applied '{}' to '{}'.",
                                                        prof.name, game.title
                                                    ),
                                                    false,
                                                );
                                            }
                                        }
                                        if secondary_button(ui, "Edit", Vec2::new(50.0, 22.0), pal)
                                            .clicked()
                                        {
                                            state.editing_game_profile = Some(prof.clone());
                                        }
                                        if secondary_button(ui, "Clone", Vec2::new(56.0, 22.0), pal)
                                            .clicked()
                                        {
                                            let now = hg_logging::unix_millis_now();
                                            let mut cloned = prof.clone();
                                            cloned.id = uuid::Uuid::new_v4().to_string();
                                            cloned.name = format!("{} (Copy)", prof.name);
                                            cloned.created_at = now;
                                            cloned.updated_at = now;
                                            match state.db.upsert_game_profile(&cloned) {
                                                Ok(()) => {
                                                    state.refresh_game_profiles();
                                                    state.notify(
                                                        format!("Cloned '{}'.", prof.name),
                                                        false,
                                                    );
                                                }
                                                Err(e) => {
                                                    state.notify(format!("Clone failed: {e}"), true)
                                                }
                                            }
                                        }
                                        if danger_button(ui, "×", Vec2::new(24.0, 22.0), pal)
                                            .clicked()
                                        {
                                            if let Err(e) = state.db.delete_game_profile(&prof.id) {
                                                state.notify(
                                                    format!("Profile delete failed: {e}"),
                                                    true,
                                                );
                                            } else {
                                                state.refresh_game_profiles();
                                                state.notify(
                                                    format!("Deleted profile '{}'.", prof.name),
                                                    false,
                                                );
                                            }
                                        }
                                    });
                                }
                            });
                        }
                    }
                });
                ui.add_space(6.0);
            }
        });
}
