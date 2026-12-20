use crate::app::{AppEvent, AppState, ConfirmAction, DownloadHistoryItem};
use crate::mod_manager::{
    fetch_project_details, import_mrpack, install_modrinth_project, search_curseforge,
    search_modrinth_with_category, toggle_mod_file, ModrinthHit,
};
use crate::network::{download_file_verified, DownloadSpec};
use crate::security::{is_trusted_content_url, resolve_safe_child_path, HashAlgorithm};
use crate::ui::components::{
    danger_button, empty_state_card, primary_button, secondary_button, skeleton_card, status_pill,
};
use crate::ui::theme::{card_frame, page_header, pill_badge, HgPalette};
use chrono::Utc;
use egui::{Color32, RichText, Ui, Vec2};
use std::path::Path;
use std::time::{Duration, Instant};
use uuid::Uuid;

const PAGE_LIMIT: usize = 20;

fn format_downloads(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn flush_icon_textures(ui: &Ui, state: &mut AppState) {
    let pending: Vec<(String, egui::ColorImage)> = state.mod_icon_images.drain().collect();
    for (url, img) in pending {
        let tex = ui
            .ctx()
            .load_texture(&url, img, egui::TextureOptions::LINEAR);
        state.mod_icon_cache.insert(url, tex);
    }
}

fn lazy_fetch_icon(state: &mut AppState, icon_url: Option<&str>) {
    let Some(url) = icon_url else {
        return;
    };
    if !state.mod_icon_cache.contains_key(url) && state.mod_icon_requested.insert(url.to_string()) {
        let c = state.http.clone();
        let u = url.to_string();
        let tx = state.tx.clone();
        state.runtime.spawn(async move {
            if let Ok(resp) = c.get(&u).send().await {
                if resp.status().is_success() {
                    if let Ok(bytes) = resp.bytes().await {
                        let _ = tx.send(AppEvent::ModIconLoaded(u, bytes.to_vec()));
                    }
                }
            }
        });
    }
}

fn is_hit_installed(state: &AppState, hit: &ModrinthHit) -> bool {
    let list = match hit.project_type.as_str() {
        "resourcepack" => &state.installed_resourcepacks,
        "shader" => &state.installed_shaders,
        _ => &state.installed_mods,
    };
    let slug_l = hit.slug.to_ascii_lowercase();
    let title_l = hit.title.to_ascii_lowercase();
    list.iter().any(|item| {
        let fname = item.file_name.to_ascii_lowercase();
        let iname = item.name.to_ascii_lowercase();
        item.mod_id
            .as_deref()
            .map(|id| id.eq_ignore_ascii_case(&hit.slug))
            .unwrap_or(false)
            || fname.contains(&slug_l)
            || iname == title_l
    })
}

pub fn trigger_modrinth_search(state: &mut AppState) {
    let types = ["mod", "resourcepack", "shader", "modpack"];
    let sorts = ["relevance", "downloads", "follows", "newest", "updated"];
    let inst_opt = state.selected_installation().cloned();

    let ptype = types[state.mod_search_type].to_string();
    let sort = if state.mod_search_query.trim().is_empty() && state.mod_sort_by == 0 {
        "downloads"
    } else {
        sorts[state.mod_sort_by]
    }
    .to_string();

    let mc_ver = if !state.mod_mc_filter.trim().is_empty() {
        Some(state.mod_mc_filter.trim().to_string())
    } else if state.mod_loader_filter == 0 {
        inst_opt.as_ref().map(|i| i.base_version.clone())
    } else {
        None
    };

    let loader = match state.mod_loader_filter {
        0 => inst_opt
            .as_ref()
            .map(|i| i.loader_type.as_str().to_string()),
        1 => None,
        2 => Some("fabric".to_string()),
        3 => Some("forge".to_string()),
        4 => Some("neoforge".to_string()),
        5 => Some("quilt".to_string()),
        _ => None,
    };

    let cat = if state.mod_category_filter.is_empty() || state.mod_category_filter == "all" {
        None
    } else {
        Some(state.mod_category_filter.clone())
    };

    let query = state.mod_search_query.clone();
    let offset = state.mod_offset;
    let c = state.http.clone();
    let tx = state.tx.clone();
    state.mod_loading = true;
    state.mod_error = None;
    state.mod_has_searched = true;
    state.mod_search_dirty = false;

    if state.mod_provider == 0 {
        state.runtime.spawn(async move {
            match search_modrinth_with_category(
                &c,
                &query,
                &ptype,
                mc_ver.as_deref(),
                loader.as_deref(),
                cat.as_deref(),
                Some(&sort),
                offset,
                PAGE_LIMIT,
            )
            .await
            {
                Ok(resp) => {
                    let _ = tx.send(AppEvent::ModrinthResults {
                        project_type: ptype,
                        hits: resp.hits,
                        total_hits: resp.total_hits,
                    });
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::ModrinthSearchError {
                        project_type: ptype,
                        error: e.to_string(),
                    });
                }
            }
        });
    } else {
        let api_key = state.settings.curse_forge_api_key.clone();
        state.runtime.spawn(async move {
            match search_curseforge(
                &c,
                &api_key,
                &query,
                mc_ver.as_deref(),
                loader.as_deref(),
                PAGE_LIMIT,
            )
            .await
            {
                Ok(hits) => {
                    let _ = tx.send(AppEvent::CurseForgeResults(hits));
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::ModrinthSearchError {
                        project_type: "mod".to_string(),
                        error: e.to_string(),
                    });
                }
            }
        });
    }
}

fn trigger_pack_search(state: &mut AppState, project_type: &'static str, query: String) {
    let mc_ver = state
        .selected_installation()
        .map(|i| i.base_version.clone());
    let c = state.http.clone();
    let tx = state.tx.clone();
    if project_type == "resourcepack" {
        state.rp_loading = true;
        state.rp_error = None;
        state.rp_has_searched = true;
    } else {
        state.sh_loading = true;
        state.sh_error = None;
        state.sh_has_searched = true;
    }
    state.runtime.spawn(async move {
        match search_modrinth_with_category(
            &c,
            &query,
            project_type,
            mc_ver.as_deref(),
            None,
            None,
            Some(if query.trim().is_empty() {
                "downloads"
            } else {
                "relevance"
            }),
            0,
            20,
        )
        .await
        {
            Ok(resp) => {
                let _ = tx.send(AppEvent::ModrinthResults {
                    project_type: project_type.to_string(),
                    hits: resp.hits,
                    total_hits: resp.total_hits,
                });
            }
            Err(e) => {
                let _ = tx.send(AppEvent::ModrinthSearchError {
                    project_type: project_type.to_string(),
                    error: e.to_string(),
                });
            }
        }
    });
}

fn render_modrinth_hit_card(ui: &mut Ui, state: &mut AppState, hit: &ModrinthHit, pal: &HgPalette) {
    lazy_fetch_icon(state, hit.icon_url.as_deref());
    let inst_opt = state.selected_installation().cloned();
    let installed = is_hit_installed(state, hit);
    let install_key = format!("mod:{}", hit.project_id);
    let is_installing = state.installing_keys.contains(&install_key);

    card_frame(pal).show(ui, |ui| {
        ui.horizontal(|ui| {
            // Mod Icon (48x48)
            if let Some(tex) = hit
                .icon_url
                .as_ref()
                .and_then(|u| state.mod_icon_cache.get(u))
            {
                ui.add(
                    egui::Image::new(tex)
                        .fit_to_exact_size(Vec2::splat(48.0))
                        .rounding(8.0),
                );
            } else {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 8.0, pal.card_elevated);
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    hit.title.chars().next().unwrap_or('M').to_string(),
                    egui::FontId::proportional(20.0),
                    pal.accent_secondary,
                );
            }

            ui.vertical(|ui| {
                ui.set_max_width((ui.available_width() - 230.0).max(200.0));
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&hit.title)
                            .size(15.5)
                            .strong()
                            .color(pal.text),
                    );
                    ui.label(
                        RichText::new(format!("by {}", hit.author))
                            .small()
                            .color(pal.muted),
                    );
                    if installed {
                        status_pill(ui, "INSTALLED", pal.success, pal);
                    }
                });
                ui.label(RichText::new(&hit.description).small().color(pal.muted));
                ui.horizontal_wrapped(|ui| {
                    pill_badge(
                        ui,
                        &format!("{} downloads", format_downloads(hit.downloads)),
                        pal.card_elevated,
                        pal.text,
                    );
                    for l in hit.loaders.iter().take(4) {
                        pill_badge(ui, &l.to_uppercase(), pal.accent_dim, Color32::WHITE);
                    }
                });
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(inst) = &inst_opt {
                    let btn_label = if is_installing {
                        "Installing..."
                    } else if installed {
                        "Reinstall"
                    } else {
                        "Install"
                    };
                    let btn =
                        egui::Button::new(RichText::new(btn_label).strong().color(Color32::WHITE))
                            .fill(if is_installing {
                                pal.card_elevated
                            } else {
                                pal.accent
                            })
                            .min_size(Vec2::new(90.0, 30.0));
                    if ui.add_enabled(!is_installing, btn).clicked() {
                        state.installing_keys.insert(install_key.clone());
                        let c = state.http.clone();
                        let inst_cl = inst.clone();
                        let pid = hit.project_id.clone();
                        let pt = hit.project_type.clone();
                        let title = hit.title.clone();
                        let tx = state.tx.clone();
                        state.notify(format!("Installing {}...", title), false);
                        state.runtime.spawn(async move {
                            match install_modrinth_project(&c, &inst_cl, &pid, &pt).await {
                                Ok(files) => {
                                    let _ =
                                        tx.send(AppEvent::DownloadRecorded(DownloadHistoryItem {
                                            id: Uuid::new_v4().to_string(),
                                            label: format!("{title} ({pt})"),
                                            kind: "Modrinth".to_string(),
                                            status: "completed".to_string(),
                                            size_bytes: 0,
                                            details: format!(
                                                "Installed {} file(s): {}",
                                                files.len(),
                                                files.join(", ")
                                            ),
                                            timestamp: Utc::now().timestamp_millis(),
                                            retry_installation_id: None,
                                        }));
                                    let _ = tx.send(AppEvent::ModInstallFinished {
                                        key: install_key,
                                        ok: true,
                                        message: format!(
                                            "Installed {title} ({} file(s))",
                                            files.len()
                                        ),
                                    });
                                }
                                Err(e) => {
                                    let _ =
                                        tx.send(AppEvent::DownloadRecorded(DownloadHistoryItem {
                                            id: Uuid::new_v4().to_string(),
                                            label: format!("{title} ({pt})"),
                                            kind: "Modrinth".to_string(),
                                            status: "failed".to_string(),
                                            size_bytes: 0,
                                            details: e.to_string(),
                                            timestamp: Utc::now().timestamp_millis(),
                                            retry_installation_id: None,
                                        }));
                                    let _ = tx.send(AppEvent::ModInstallFinished {
                                        key: install_key,
                                        ok: false,
                                        message: format!("Install failed for {title}: {e}"),
                                    });
                                }
                            }
                        });
                    }
                }
                if secondary_button(ui, "Details", Vec2::new(72.0, 30.0), pal).clicked() {
                    let c = state.http.clone();
                    let pid = hit.project_id.clone();
                    let mc_v = inst_opt.as_ref().map(|i| i.base_version.clone());
                    let ld = inst_opt
                        .as_ref()
                        .map(|i| i.loader_type.as_str().to_string());
                    let tx = state.tx.clone();
                    state.runtime.spawn(async move {
                        match fetch_project_details(&c, &pid, mc_v.as_deref(), ld.as_deref()).await
                        {
                            Ok(d) => {
                                let _ = tx.send(AppEvent::ModrinthDetailsLoaded(d));
                            }
                            Err(e) => {
                                let _ =
                                    tx.send(AppEvent::Toast(format!("Details error: {e}"), true));
                            }
                        }
                    });
                }
                if ui.small_button("Web").clicked() {
                    let _ = open::that(format!(
                        "https://modrinth.com/{}/{}",
                        hit.project_type, hit.slug
                    ));
                }
            });
        });
    });
    ui.add_space(6.0);
}

pub fn render_modrinth_store(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    flush_icon_textures(ui, state);

    ui.horizontal(|ui| {
        page_header(
            ui,
            "Mod Marketplace",
            "Browse Modrinth & CurseForge with dependency resolution, SHA verification, and .mrpack support",
            pal,
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(inst) = state.selected_installation().cloned() {
                if secondary_button(ui, "Import .mrpack...", Vec2::new(136.0, 34.0), pal).clicked() {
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
                                    let _ = tx.send(AppEvent::Toast(format!("Modpack error: {e}"), true));
                                }
                            }
                        });
                    }
                }
            }
        });
    });

    // Auto-load popular mods on first open
    if !state.mod_has_searched && !state.mod_loading && state.mod_provider == 0 {
        trigger_modrinth_search(state);
    }

    // 300ms Debounced search trigger
    if state.mod_search_dirty {
        if let Some(at) = state.mod_debounce_at {
            if Instant::now() >= at {
                state.mod_offset = 0;
                trigger_modrinth_search(state);
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(60));
            }
        }
    }

    let inst_opt = state.selected_installation().cloned();

    // Search & Filter Bar
    card_frame(pal).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let providers = ["Modrinth", "CurseForge"];
            egui::ComboBox::from_id_salt("store_provider")
                .selected_text(providers[state.mod_provider])
                .show_ui(ui, |ui| {
                    for (i, p) in providers.iter().enumerate() {
                        if ui
                            .selectable_value(&mut state.mod_provider, i, *p)
                            .changed()
                        {
                            state.mod_offset = 0;
                        }
                    }
                });

            let types = ["Mods", "Resource Packs", "Shaders", "Modpacks"];
            egui::ComboBox::from_id_salt("store_type")
                .selected_text(types[state.mod_search_type])
                .show_ui(ui, |ui| {
                    for (i, t) in types.iter().enumerate() {
                        if ui
                            .selectable_value(&mut state.mod_search_type, i, *t)
                            .changed()
                        {
                            state.mod_offset = 0;
                            trigger_modrinth_search(state);
                        }
                    }
                });

            let loaders = [
                "Auto (Profile)",
                "All Loaders",
                "Fabric",
                "Forge",
                "NeoForge",
                "Quilt",
            ];
            egui::ComboBox::from_id_salt("store_loader")
                .selected_text(loaders[state.mod_loader_filter])
                .show_ui(ui, |ui| {
                    for (i, l) in loaders.iter().enumerate() {
                        if ui
                            .selectable_value(&mut state.mod_loader_filter, i, *l)
                            .changed()
                        {
                            state.mod_offset = 0;
                            trigger_modrinth_search(state);
                        }
                    }
                });

            let cats = [
                ("all", "All Categories"),
                ("optimization", "Optimization"),
                ("utility", "Utility"),
                ("technology", "Technology"),
                ("magic", "Magic"),
                ("worldgen", "World Gen"),
                ("decoration", "Decoration"),
                ("library", "Library"),
            ];
            let cur_cat_lbl = cats
                .iter()
                .find(|(k, _)| *k == state.mod_category_filter.as_str())
                .map(|(_, l)| *l)
                .unwrap_or("All Categories");
            egui::ComboBox::from_id_salt("store_category")
                .selected_text(cur_cat_lbl)
                .show_ui(ui, |ui| {
                    for (k, lbl) in cats {
                        if ui
                            .selectable_value(&mut state.mod_category_filter, k.to_string(), lbl)
                            .changed()
                        {
                            state.mod_offset = 0;
                            trigger_modrinth_search(state);
                        }
                    }
                });

            let sorts = ["Relevance", "Downloads", "Follows", "Newest", "Updated"];
            egui::ComboBox::from_id_salt("store_sort")
                .selected_text(sorts[state.mod_sort_by])
                .show_ui(ui, |ui| {
                    for (i, s) in sorts.iter().enumerate() {
                        if ui.selectable_value(&mut state.mod_sort_by, i, *s).changed() {
                            state.mod_offset = 0;
                            trigger_modrinth_search(state);
                        }
                    }
                });

            ui.label(RichText::new("MC:").small().color(pal.muted));
            let mc_resp = ui.add(
                egui::TextEdit::singleline(&mut state.mod_mc_filter)
                    .hint_text(
                        inst_opt
                            .as_ref()
                            .map(|i| i.base_version.as_str())
                            .unwrap_or("1.21.1"),
                    )
                    .desired_width(68.0),
            );
            if mc_resp.changed() {
                state.mod_search_dirty = true;
                state.mod_debounce_at = Some(Instant::now() + Duration::from_millis(350));
            }
        });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.mod_search_query)
                    .hint_text("Search mods by name or description (e.g. Sodium, Lithium, Iris)...")
                    .desired_width((ui.available_width() - 120.0).max(200.0)),
            );
            if resp.changed() {
                state.mod_search_dirty = true;
                state.mod_debounce_at = Some(Instant::now() + Duration::from_millis(300));
            }
            let enter_pressed = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if primary_button(ui, "Search", Vec2::new(98.0, 30.0), pal).clicked() || enter_pressed {
                state.mod_offset = 0;
                trigger_modrinth_search(state);
            }
        });
    });

    ui.add_space(10.0);

    // Details panel
    if let Some(details) = state.selected_mod_details.clone() {
        card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&details.title)
                        .size(18.0)
                        .strong()
                        .color(pal.accent_secondary),
                );
                pill_badge(
                    ui,
                    &format!("{} downloads", format_downloads(details.downloads)),
                    pal.card_elevated,
                    pal.text,
                );
                pill_badge(ui, &details.license_id, pal.panel, pal.muted);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, "Close", Vec2::new(72.0, 28.0), pal).clicked() {
                        state.selected_mod_details = None;
                    }
                    if secondary_button(ui, "Open on Modrinth", Vec2::new(136.0, 28.0), pal)
                        .clicked()
                    {
                        let _ = open::that(&details.project_url);
                    }
                });
            });
            if !details.authors.is_empty() {
                ui.label(
                    RichText::new(format!("Authors: {}", details.authors.join(", ")))
                        .small()
                        .color(pal.muted),
                );
            }
            ui.label(&details.description);
            ui.horizontal_wrapped(|ui| {
                for l in &details.loaders {
                    pill_badge(ui, &l.to_uppercase(), pal.accent_dim, Color32::WHITE);
                }
            });
            if let Some(v) = details.versions.first() {
                ui.label(
                    RichText::new(format!(
                        "Latest compatible release: {} ({})",
                        v.version_number, v.version_type
                    ))
                    .small()
                    .color(pal.success),
                );
            }
        });
        ui.add_space(8.0);
    }

    if state.mod_loading {
        for _ in 0..4 {
            skeleton_card(ui, 72.0, pal, state.settings.reduced_motion);
            ui.add_space(6.0);
        }
        return;
    }

    if let Some(err) = state.mod_error.clone() {
        card_frame(pal).show(ui, |ui| {
            ui.label(RichText::new(format!("Marketplace Error: {err}")).color(pal.danger));
            if primary_button(ui, "Retry", Vec2::new(90.0, 30.0), pal).clicked() {
                trigger_modrinth_search(state);
            }
        });
        ui.add_space(8.0);
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.mod_provider == 0 {
                if state.modrinth_hits.is_empty()
                    && state.mod_has_searched
                    && state.mod_error.is_none()
                {
                    if empty_state_card(
                        ui,
                        "No Matching Results",
                        "No Modrinth projects matched your active search, loader, or MC version filter.",
                        Some("Reset Filters"),
                        pal,
                    ) {
                        state.mod_search_query.clear();
                        state.mod_loader_filter = 1;
                        state.mod_mc_filter.clear();
                        state.mod_category_filter = "all".to_string();
                        state.mod_offset = 0;
                        trigger_modrinth_search(state);
                    }
                    return;
                }

                if !state.modrinth_hits.is_empty() {
                    let page = state.mod_offset / PAGE_LIMIT + 1;
                    let total_pages = (state.mod_total_hits.max(1) + PAGE_LIMIT - 1) / PAGE_LIMIT;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Page {page} of {total_pages} ({} total matches)",
                                state.mod_total_hits
                            ))
                            .small()
                            .color(pal.muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let has_next = state.mod_offset + PAGE_LIMIT < state.mod_total_hits;
                            if ui
                                .add_enabled(has_next, egui::Button::new("Next »"))
                                .clicked()
                            {
                                state.mod_offset += PAGE_LIMIT;
                                trigger_modrinth_search(state);
                            }
                            let has_prev = state.mod_offset > 0;
                            if ui
                                .add_enabled(has_prev, egui::Button::new("« Prev"))
                                .clicked()
                            {
                                state.mod_offset = state.mod_offset.saturating_sub(PAGE_LIMIT);
                                trigger_modrinth_search(state);
                            }
                        });
                    });
                    ui.add_space(6.0);
                }

                let hits = state.modrinth_hits.clone();
                for hit in &hits {
                    render_modrinth_hit_card(ui, state, hit, pal);
                }
            } else {
                let hits = state.curseforge_hits.clone();
                if hits.is_empty() && state.mod_error.is_none() {
                    empty_state_card(
                        ui,
                        "CurseForge Search",
                        "Enter a query and click Search (requires a CurseForge API key in Settings -> Network).",
                        None,
                        pal,
                    );
                }
                for hit in hits {
                    card_frame(pal).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(&hit.name)
                                        .size(16.0)
                                        .strong()
                                        .color(pal.accent_secondary),
                                );
                                ui.label(RichText::new(&hit.summary).small().color(pal.muted));
                                pill_badge(
                                    ui,
                                    &format!("{} downloads", format_downloads(hit.download_count)),
                                    pal.card_elevated,
                                    pal.text,
                                );
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if let (Some(inst), Some(url), Some(fname)) =
                                    (&inst_opt, &hit.latest_file_url, &hit.latest_file_name)
                                {
                                    if primary_button(ui, "Install", Vec2::new(88.0, 30.0), pal)
                                        .clicked()
                                    {
                                        let c = state.http.clone();
                                        let url_cl = url.clone();
                                        let fname_cl = fname.clone();
                                        let sha1 = hit.latest_file_sha1.clone();
                                        let mods_dir = Path::new(&inst.game_dir).join("mods");
                                        let tx = state.tx.clone();
                                        state.runtime.spawn(async move {
                                            if !is_trusted_content_url(&url_cl) {
                                                let _ = tx.send(AppEvent::Toast(
                                                    "Untrusted CurseForge URL".into(),
                                                    true,
                                                ));
                                                return;
                                            }
                                            let Ok(dest) =
                                                resolve_safe_child_path(&mods_dir, &fname_cl)
                                            else {
                                                return;
                                            };
                                            let spec = DownloadSpec {
                                                url: url_cl,
                                                dest_path: dest,
                                                expected_hash: sha1.map(|h| (h, HashAlgorithm::Sha1)),
                                                expected_size: None,
                                            };
                                            match download_file_verified(&c, &spec, None, None).await {
                                                Ok(()) => {
                                                    let _ = tx.send(AppEvent::Toast(
                                                        format!("Installed {fname_cl}"),
                                                        false,
                                                    ));
                                                    let _ = tx.send(AppEvent::RefreshAll);
                                                }
                                                Err(e) => {
                                                    let _ = tx.send(AppEvent::Toast(
                                                        format!("CF Install failed: {e}"),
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
            }
        });
}

pub fn render_resource_packs_page(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    flush_icon_textures(ui, state);
    page_header(
        ui,
        "Resource Packs",
        "Manage installed resource packs for your active profile and browse Modrinth",
        pal,
    );
    if !state.rp_has_searched && !state.rp_loading {
        let q = state.rp_search_query.clone();
        trigger_pack_search(state, "resourcepack", q);
    }

    render_pack_page_body(ui, state, "resourcepack", pal);
}

pub fn render_shader_packs_page(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    flush_icon_textures(ui, state);
    page_header(
        ui,
        "Shader Packs",
        "Manage installed Iris / OptiFine shader packs and browse Modrinth",
        pal,
    );
    if !state.sh_has_searched && !state.sh_loading {
        let q = state.sh_search_query.clone();
        trigger_pack_search(state, "shader", q);
    }

    render_pack_page_body(ui, state, "shader", pal);
}

fn render_pack_page_body(
    ui: &mut Ui,
    state: &mut AppState,
    project_type: &'static str,
    pal: &HgPalette,
) {
    let installed = if project_type == "resourcepack" {
        state.installed_resourcepacks.clone()
    } else {
        state.installed_shaders.clone()
    };

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            card_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Installed ({})", installed.len()))
                            .size(15.0)
                            .strong()
                            .color(pal.text),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(inst) = state.selected_installation() {
                            if secondary_button(ui, "Open Folder", Vec2::new(104.0, 28.0), pal)
                                .clicked()
                            {
                                let sub = if project_type == "resourcepack" {
                                    "resourcepacks"
                                } else {
                                    "shaderpacks"
                                };
                                let dir = Path::new(&inst.game_dir).join(sub);
                                let _ = std::fs::create_dir_all(&dir);
                                let _ = open::that(&dir);
                            }
                        }
                    });
                });
                ui.add_space(6.0);
                if installed.is_empty() {
                    ui.label(
                        RichText::new(
                            "None installed in the active profile yet. Browse Modrinth below.",
                        )
                        .small()
                        .color(pal.muted),
                    );
                } else {
                    for item in &installed {
                        ui.horizontal(|ui| {
                            status_pill(
                                ui,
                                if item.enabled { "ENABLED" } else { "DISABLED" },
                                if item.enabled { pal.success } else { pal.muted },
                                pal,
                            );
                            ui.label(RichText::new(&item.file_name).color(pal.text));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if danger_button(ui, "Remove", Vec2::new(72.0, 26.0), pal)
                                        .clicked()
                                    {
                                        state.confirm_action =
                                            Some(ConfirmAction::UninstallContent {
                                                path: item.file_path.clone(),
                                                name: item.file_name.clone(),
                                            });
                                    }
                                    if secondary_button(
                                        ui,
                                        if item.enabled { "Disable" } else { "Enable" },
                                        Vec2::new(72.0, 26.0),
                                        pal,
                                    )
                                    .clicked()
                                    {
                                        let _ = toggle_mod_file(Path::new(&item.file_path));
                                        state.refresh_selected_installation_context();
                                    }
                                },
                            );
                        });
                        ui.add_space(4.0);
                    }
                }
            });

            ui.add_space(10.0);

            card_frame(pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let query_ref = if project_type == "resourcepack" {
                        &mut state.rp_search_query
                    } else {
                        &mut state.sh_search_query
                    };
                    let resp = ui.add(
                        egui::TextEdit::singleline(query_ref)
                            .hint_text(if project_type == "resourcepack" {
                                "Search Modrinth resource packs..."
                            } else {
                                "Search Modrinth shaders (e.g. Complementary, BSL, Sildur)..."
                            })
                            .desired_width((ui.available_width() - 120.0).max(200.0)),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if primary_button(ui, "Search", Vec2::new(96.0, 30.0), pal).clicked() || enter {
                        let q = if project_type == "resourcepack" {
                            state.rp_search_query.clone()
                        } else {
                            state.sh_search_query.clone()
                        };
                        trigger_pack_search(state, project_type, q);
                    }
                });
            });

            ui.add_space(8.0);

            let loading = if project_type == "resourcepack" {
                state.rp_loading
            } else {
                state.sh_loading
            };
            if loading {
                for _ in 0..3 {
                    skeleton_card(ui, 72.0, pal, state.settings.reduced_motion);
                    ui.add_space(6.0);
                }
                return;
            }

            let hits = if project_type == "resourcepack" {
                state.rp_hits.clone()
            } else {
                state.sh_hits.clone()
            };
            if hits.is_empty() {
                empty_state_card(
                    ui,
                    "No Packs Found",
                    "Try a different search keyword or check your internet connection.",
                    None,
                    pal,
                );
            } else {
                for hit in &hits {
                    render_modrinth_hit_card(ui, state, hit, pal);
                }
            }
        });
}
