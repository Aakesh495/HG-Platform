use crate::app::configuration::ConfigManager;
use crate::app::{AppEvent, AppState, ConfirmAction};
use crate::mod_manager::{
    apply_mod_profile_with_backup, capture_mod_profile_entries, check_mod_updates_by_hashes,
    import_local_mod_jar, scan_local_mod_dependencies, scan_local_mod_dependencies_for_profile,
    scan_mod_jar_security, toggle_mod_file, ModProfile,
};
use crate::ui::components::{
    danger_button, empty_state_card, error_banner, loading_state_card, primary_button,
    secondary_button, status_pill,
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
            (
                3,
                format!("Modpacks & Backups ({})", state.backup_entries_cache.len()),
            ),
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
        1 => crate::ui::doctor::render_doctor(ui, state, pal),
        2 => render_config_editor_section(ui, state, pal),
        3 => crate::ui::modpacks::render_modpacks(ui, state, pal),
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

    if let Some(inst) = state.selected_installation().cloned() {
        let mods_dir = Path::new(&inst.game_dir).join("mods");
        card_frame(pal).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if secondary_button(ui, "Import Local .jar...", Vec2::new(146.0, 28.0), pal)
                    .clicked()
                {
                    if let Some(jar_path) = rfd::FileDialog::new()
                        .add_filter("Mod JAR", &["jar"])
                        .pick_file()
                    {
                        match import_local_mod_jar(&jar_path, &mods_dir) {
                            Ok(dest) => {
                                state.refresh_selected_installation_context();
                                state.notify(
                                    format!(
                                        "Imported '{}'.",
                                        dest.file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("mod.jar")
                                    ),
                                    false,
                                );
                            }
                            Err(e) => state.notify(format!("Import rejected: {e}"), true),
                        }
                    }
                }
                if secondary_button(ui, "Save Mod Profile", Vec2::new(136.0, 28.0), pal).clicked() {
                    match capture_mod_profile_entries(&mods_dir) {
                        Ok(entries) => {
                            let now = hg_logging::unix_millis_now();
                            let existing_count = state.mod_profiles_cache.len();
                            let custom_name = state.new_mod_profile_name.trim().to_owned();
                            let name = if custom_name.is_empty() {
                                format!("Profile {}", existing_count + 1)
                            } else {
                                custom_name
                            };
                            let prof = ModProfile {
                                id: uuid::Uuid::new_v4().to_string(),
                                installation_id: inst.id.clone(),
                                name,
                                created_at: now,
                                updated_at: now,
                            };
                            match state.db.save_mod_profile_with_entries(&prof, &entries) {
                                Ok(()) => {
                                    state.new_mod_profile_name.clear();
                                    state.refresh_mod_profiles();
                                    state.notify(
                                        format!(
                                            "Saved '{}' ({} mod entries).",
                                            prof.name,
                                            entries.len()
                                        ),
                                        false,
                                    );
                                }
                                Err(e) => state.notify(format!("Profile save failed: {e}"), true),
                            }
                        }
                        Err(e) => state.notify(format!("Capture failed: {e}"), true),
                    }
                }
                if secondary_button(ui, "Check Instance", Vec2::new(124.0, 28.0), pal).clicked() {
                    let req = crate::minecraft::required_java_major_for_mc(&inst.base_version);
                    let majors: Vec<u32> = state
                        .java_runtimes
                        .iter()
                        .map(|r| r.major_version)
                        .collect();
                    let rep = crate::minecraft::verify_instance_integrity(
                        Path::new(&inst.game_dir),
                        req,
                        &majors,
                    );
                    if rep.healthy {
                        state.notify(
                            format!("Instance '{}' passed integrity check.", inst.name),
                            false,
                        );
                    } else {
                        state.notify(rep.issues.join("; "), true);
                    }
                }
                if secondary_button(ui, "Validate Deps", Vec2::new(118.0, 28.0), pal).clicked()
                    && !state.mod_dep_scanning
                {
                    state.mod_dep_scanning = true;
                    let dir = mods_dir.clone();
                    let inst_id = inst.id.clone();
                    let tx = state.tx.clone();
                    state.runtime.spawn(async move {
                        let res =
                            tokio::task::spawn_blocking(move || scan_local_mod_dependencies(&dir))
                                .await;
                        if let Ok(result) = res {
                            let _ = tx.send(AppEvent::ModDepsScanDone { inst_id, result });
                        }
                    });
                }
                if secondary_button(ui, "Check Updates", Vec2::new(118.0, 28.0), pal).clicked()
                    && !state.mod_update_checking
                {
                    state.mod_update_checking = true;
                    state.mod_update_error = None;
                    let client = state.http.clone();
                    let dir = mods_dir.clone();
                    let mc_ver = inst.base_version.clone();
                    let loader = inst.loader_type.as_str().to_owned();
                    let inst_id = inst.id.clone();
                    let tx = state.tx.clone();
                    state.runtime.spawn(async move {
                        match check_mod_updates_by_hashes(&client, &dir, &mc_ver, &loader).await {
                            Ok(result) => {
                                let _ = tx.send(AppEvent::ModUpdatesChecked {
                                    inst_id,
                                    result: Some(result),
                                    error: None,
                                });
                            }
                            Err(e) => {
                                let _ = tx.send(AppEvent::ModUpdatesChecked {
                                    inst_id,
                                    result: None,
                                    error: Some(e.to_string()),
                                });
                            }
                        }
                    });
                }
                let game_dir = Path::new(&inst.game_dir);
                let has_staging_leftover = crate::security::has_interrupted_staging(game_dir)
                    || crate::security::has_interrupted_staging(&mods_dir);
                if has_staging_leftover
                    && danger_button(ui, "Recover Staging", Vec2::new(132.0, 28.0), pal).clicked()
                {
                    let mut recovered = false;
                    let mut failed = None;
                    for dir in [game_dir, mods_dir.as_path()] {
                        match crate::security::recover_interrupted_staging(dir) {
                            Ok(acted) => recovered |= acted,
                            Err(e) => {
                                failed = Some(e);
                                break;
                            }
                        }
                    }
                    if let Some(e) = failed {
                        state.notify(format!("Recovery failed: {e}"), true);
                    } else if recovered {
                        state.refresh_selected_installation_context();
                        state.notify("Recovered interrupted restore staging files.", false);
                    } else {
                        state.notify("No interrupted staging state required recovery.", false);
                    }
                }
            });

            // Save / name / backup-option row for Mod Profiles
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Profile name:").small().color(pal.muted));
                ui.add(
                    egui::TextEdit::singleline(&mut state.new_mod_profile_name)
                        .hint_text("e.g. Performance")
                        .desired_width(150.0),
                );
                ui.checkbox(
                    &mut state.backup_before_profile_switch,
                    "Backup before switch",
                );
            });

            // Cached mod profiles list (zero per-frame SQLite reads; no `.take(6)` cap!)
            if !state.mod_profiles_cache.is_empty() {
                let profiles = state.mod_profiles_cache.clone();
                ui.add_space(4.0);
                egui::CollapsingHeader::new(format!("Saved Mod Profiles ({})", profiles.len()))
                    .id_salt(format!("mp_list_{}", inst.id))
                    .default_open(profiles.len() <= 4)
                    .show(ui, |ui| {
                        for prof in profiles {
                            ui.horizontal_wrapped(|ui| {
                                let is_renaming = state
                                    .renaming_mod_profile
                                    .as_ref()
                                    .is_some_and(|(id, _)| id == &prof.id);
                                if is_renaming {
                                    if let Some((_, mut draft_name)) =
                                        state.renaming_mod_profile.clone()
                                    {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut draft_name)
                                                .desired_width(140.0),
                                        );
                                        let mut done = false;
                                        if primary_button(ui, "Save", Vec2::new(56.0, 22.0), pal)
                                            .clicked()
                                        {
                                            match state.db.rename_mod_profile(&prof.id, &draft_name)
                                            {
                                                Ok(()) => {
                                                    state.refresh_mod_profiles();
                                                    state.notify(
                                                        format!(
                                                            "Renamed profile to '{}'.",
                                                            draft_name.trim()
                                                        ),
                                                        false,
                                                    );
                                                    done = true;
                                                }
                                                Err(e) => state
                                                    .notify(format!("Rename failed: {e}"), true),
                                            }
                                        }
                                        if secondary_button(
                                            ui,
                                            "Cancel",
                                            Vec2::new(62.0, 22.0),
                                            pal,
                                        )
                                        .clicked()
                                        {
                                            done = true;
                                        }
                                        state.renaming_mod_profile = if done {
                                            None
                                        } else {
                                            Some((prof.id.clone(), draft_name))
                                        };
                                    }
                                } else {
                                    ui.label(
                                        RichText::new(&prof.name).small().strong().color(pal.text),
                                    );
                                    if secondary_button(
                                        ui,
                                        if state.mod_profile_switching {
                                            "Busy..."
                                        } else {
                                            "Apply"
                                        },
                                        Vec2::new(62.0, 22.0),
                                        pal,
                                    )
                                    .clicked()
                                        && !state.mod_profile_switching
                                    {
                                        match state.db.get_mod_profile_entries(&prof.id) {
                                            Ok(entries) => {
                                                state.mod_profile_switching = true;
                                                let dir = mods_dir.clone();
                                                let inst_id = inst.id.clone();
                                                let profile_clone = prof.clone();
                                                let tx = state.tx.clone();
                                                state.runtime.spawn(async move {
                                                    let entries_for_scan = entries.clone();
                                                    let preview =
                                                        tokio::task::spawn_blocking(move || {
                                                            scan_local_mod_dependencies_for_profile(
                                                                &dir,
                                                                &entries_for_scan,
                                                            )
                                                        })
                                                        .await
                                                        .unwrap_or_default();
                                                    let _ =
                                                        tx.send(AppEvent::ModProfilePreviewDone {
                                                            inst_id,
                                                            profile: profile_clone,
                                                            entries,
                                                            preview,
                                                        });
                                                });
                                            }
                                            Err(e) => {
                                                state.notify(
                                                    format!("Failed to load profile entries: {e}"),
                                                    true,
                                                );
                                            }
                                        }
                                    }
                                    if secondary_button(ui, "Rename", Vec2::new(66.0, 22.0), pal)
                                        .clicked()
                                    {
                                        state.renaming_mod_profile =
                                            Some((prof.id.clone(), prof.name.clone()));
                                    }
                                    if secondary_button(ui, "Clone", Vec2::new(56.0, 22.0), pal)
                                        .clicked()
                                    {
                                        let now = hg_logging::unix_millis_now();
                                        let entries = state
                                            .db
                                            .get_mod_profile_entries(&prof.id)
                                            .unwrap_or_default();
                                        let cloned = ModProfile {
                                            id: uuid::Uuid::new_v4().to_string(),
                                            installation_id: inst.id.clone(),
                                            name: format!("{} (Copy)", prof.name),
                                            created_at: now,
                                            updated_at: now,
                                        };
                                        match state
                                            .db
                                            .save_mod_profile_with_entries(&cloned, &entries)
                                        {
                                            Ok(()) => {
                                                state.refresh_mod_profiles();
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
                                    if danger_button(ui, "×", Vec2::new(24.0, 22.0), pal).clicked()
                                    {
                                        if let Err(e) = state.db.delete_mod_profile(&prof.id) {
                                            state.notify(
                                                format!("Profile delete failed: {e}"),
                                                true,
                                            );
                                        } else {
                                            state.refresh_mod_profiles();
                                            state.notify(
                                                format!("Deleted mod profile '{}'.", prof.name),
                                                false,
                                            );
                                        }
                                    }
                                }
                            });
                        }
                    });
            }
        });
        ui.add_space(6.0);

        // Pre-switch dependency warning confirmation panel (no files modified yet!)
        if state.mod_profile_switching {
            loading_state_card(
                ui,
                "Running pre-switch dependency check & optional fail-safe backup...",
                pal,
            );
            ui.add_space(6.0);
        }
        if let Some((pending_prof, pending_entries, pending_preview)) =
            state.pending_mod_profile_switch.clone()
        {
            card_frame(pal).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    status_pill(ui, "CONFIRM SWITCH", pal.warning, pal);
                    ui.label(
                        RichText::new(format!(
                            "Pre-switch check for '{}' found {} missing, {} incompatible, {} duplicate(s), {} cycle(s). No mods have been modified yet.",
                            pending_prof.name,
                            pending_preview.report.missing_dependencies.len(),
                            pending_preview.report.incompatible_versions.len(),
                            pending_preview.report.duplicate_mod_ids.len(),
                            pending_preview.report.dependency_cycles.len(),
                        ))
                        .small()
                        .strong()
                        .color(pal.text),
                    );
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if danger_button(ui, "Apply Anyway", Vec2::new(118.0, 26.0), pal).clicked()
                        && !state.mod_profile_switching
                    {
                        state.mod_profile_switching = true;
                        let game_dir = std::path::PathBuf::from(&inst.game_dir);
                        let mdir = mods_dir.clone();
                        let bdir = state
                            .backup_before_profile_switch
                            .then(|| state.data_dir.join("backups").join(&inst.id));
                        let label = format!("pre-{}", pending_prof.name);
                        let inst_id = inst.id.clone();
                        let inst_name = inst.name.clone();
                        let prof_name = pending_prof.name.clone();
                        let tx = state.tx.clone();
                        state.runtime.spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                let backup_ref = bdir.as_deref().map(|p| (p, label.as_str()));
                                apply_mod_profile_with_backup(
                                    &game_dir,
                                    &mdir,
                                    backup_ref,
                                    &pending_entries,
                                )
                            })
                            .await;
                            match res {
                                Ok(Ok((changed, backup_path))) => {
                                    let backup_entry = backup_path.map(|bp| {
                                        let sz =
                                            std::fs::metadata(&bp).map(|m| m.len()).unwrap_or(0);
                                        crate::database::models::BackupEntry {
                                            id: uuid::Uuid::new_v4().to_string(),
                                            kind: "instance".to_owned(),
                                            target_id: inst_id.clone(),
                                            target_name: inst_name,
                                            backup_path: bp.to_string_lossy().into_owned(),
                                            size_bytes: sz,
                                            created_at: hg_logging::unix_millis_now(),
                                            notes: Some(format!("pre-switch to {prof_name}")),
                                        }
                                    });
                                    let _ = tx.send(AppEvent::ModProfileSwitchDone {
                                        inst_id,
                                        profile_name: prof_name,
                                        changed,
                                        backup_entry,
                                        error: None,
                                    });
                                }
                                Ok(Err(e)) => {
                                    let _ = tx.send(AppEvent::ModProfileSwitchDone {
                                        inst_id,
                                        profile_name: prof_name,
                                        changed: 0,
                                        backup_entry: None,
                                        error: Some(e.to_string()),
                                    });
                                }
                                Err(e) => {
                                    let _ = tx.send(AppEvent::ModProfileSwitchDone {
                                        inst_id,
                                        profile_name: prof_name,
                                        changed: 0,
                                        backup_entry: None,
                                        error: Some(format!("Profile switch panicked: {e}")),
                                    });
                                }
                            }
                        });
                    }
                    if secondary_button(ui, "Cancel", Vec2::new(82.0, 26.0), pal).clicked() {
                        state.pending_mod_profile_switch = None;
                        state.notify("Mod profile switch cancelled.", false);
                    }
                });
            });
            ui.add_space(6.0);
        }

        // Dependency scan feedback panel
        if state.mod_dep_scanning {
            loading_state_card(ui, "Scanning local mod JAR metadata offline...", pal);
            ui.add_space(6.0);
        } else if let Some(scan) = state.mod_dep_scan.clone() {
            let clean = scan.report.is_clean() && scan.unsupported_jars.is_empty();
            card_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    status_pill(
                        ui,
                        if clean { "DEPS CLEAN" } else { "DEPS ISSUES" },
                        if clean { pal.success } else { pal.warning },
                        pal,
                    );
                    ui.label(
                        RichText::new(format!(
                            "Offline Dependency Check ({} parsed mod(s), {} unsupported JAR(s))",
                            scan.nodes.len(),
                            scan.unsupported_jars.len()
                        ))
                        .small()
                        .strong()
                        .color(pal.text),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if secondary_button(ui, "Dismiss", Vec2::new(72.0, 22.0), pal).clicked() {
                            state.mod_dep_scan = None;
                        }
                    });
                });
                for d in &scan.report.duplicate_mod_ids {
                    ui.label(
                        RichText::new(format!("• Duplicate mod ID: {d}"))
                            .small()
                            .color(pal.danger),
                    );
                }
                for m in &scan.report.missing_dependencies {
                    ui.label(
                        RichText::new(format!("• Missing: {m}"))
                            .small()
                            .color(pal.danger),
                    );
                }
                for inc in &scan.report.incompatible_versions {
                    ui.label(
                        RichText::new(format!("• Incompatible: {inc}"))
                            .small()
                            .color(pal.warning),
                    );
                }
                for cyc in &scan.report.dependency_cycles {
                    ui.label(
                        RichText::new(format!("• Cycle: {cyc}"))
                            .small()
                            .color(pal.danger),
                    );
                }
                for u in &scan.unsupported_jars {
                    ui.label(
                        RichText::new(format!("• Unsupported metadata: {u}"))
                            .small()
                            .color(pal.muted),
                    );
                }
            });
            ui.add_space(6.0);
        }

        // Modrinth hash-based update check panel (never silently replaces installed mods)
        if state.mod_update_checking {
            loading_state_card(ui, "Checking Modrinth SHA-1 hashes for updates...", pal);
            ui.add_space(6.0);
        }
        if let Some(err) = state.mod_update_error.clone() {
            if error_banner(ui, &err, Some("Dismiss"), pal) {
                state.mod_update_error = None;
            }
            ui.add_space(6.0);
        }
        if let Some(upd) = state.mod_update_result.clone() {
            card_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    status_pill(
                        ui,
                        if upd.updates.is_empty() {
                            "UP TO DATE"
                        } else {
                            "UPDATES FOUND"
                        },
                        if upd.updates.is_empty() {
                            pal.success
                        } else {
                            pal.info
                        },
                        pal,
                    );
                    ui.label(
                        RichText::new(format!(
                            "Modrinth Update Check: {} available • {} up to date • {} unmatched (no files modified)",
                            upd.updates.len(),
                            upd.up_to_date_count,
                            upd.unmatched_files.len()
                        ))
                        .small()
                        .strong()
                        .color(pal.text),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if secondary_button(ui, "Dismiss", Vec2::new(72.0, 22.0), pal).clicked() {
                            state.mod_update_result = None;
                        }
                    });
                });
                for item in &upd.updates {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "• {} → {} ({})",
                                item.file_name, item.latest_version_number, item.latest_file_name
                            ))
                            .small()
                            .color(pal.text),
                        );
                        if !item.download_url.is_empty()
                            && secondary_button(ui, "Open Download", Vec2::new(108.0, 22.0), pal)
                                .clicked()
                        {
                            if crate::security::is_trusted_modrinth_url(&item.download_url) {
                                let _ = open::that(&item.download_url);
                            } else {
                                state.notify(
                                    format!(
                                        "Blocked untrusted download host: {}",
                                        item.download_url
                                    ),
                                    true,
                                );
                            }
                        }
                    });
                }
            });
            ui.add_space(6.0);
        }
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
