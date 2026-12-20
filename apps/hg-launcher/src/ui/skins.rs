use crate::app::{AppEvent, AppState, ConfirmAction};
use crate::skin_manager::{
    export_skin_png, extract_face_thumbnail, import_skin_from_bytes,
    import_skin_from_url_or_username, inspect_offline_skin_status, install_offline_skin_support,
    load_skin_rgba, load_skin_rgba_bytes, paint_3d_skin_cached, search_online_skins,
    SkinSearchSort, DEFAULT_SKIN_ID, HATTODI_SKIN_PAGE_URL,
};
use crate::ui::components::{
    danger_button, empty_state_card, primary_button, secondary_button, skeleton_card, status_pill,
};
use crate::ui::theme::{card_frame, page_header, pill_badge, HgPalette};
use egui::{Color32, RichText, Ui, Vec2};
use std::fs;
use std::path::Path;

pub fn render_skins(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    page_header(
        ui,
        "Skin Studio",
        "Interactive 3D skin viewer, Classic & Slim models, local PNG import, and Mojang/MineSkin search",
        pal,
    );

    ui.columns(2, |cols| {
        // Left Column: Large Interactive 3D Character Preview
        card_frame(pal).show(&mut cols[0], |ui| {
            let (preview_name, preview_model, cache_key, override_bytes, file_path_opt) =
                if let Some((name, model, bytes)) = &state.preview_override {
                    let sig: u64 = bytes.iter().fold(0xcbf29ce484222325u64, |acc, &b| {
                        (acc ^ b as u64).wrapping_mul(0x100000001b3)
                    });
                    (
                        format!("{name} (Preview)"),
                        model.clone(),
                        format!("ovr:{name}:{sig:x}"),
                        Some(bytes.clone()),
                        None,
                    )
                } else if let Some(skin) = state.active_skin() {
                    (
                        skin.name.clone(),
                        skin.model.clone(),
                        format!("skin:{}:{}", skin.id, skin.sha256),
                        None,
                        Some(skin.file_path.clone()),
                    )
                } else {
                    (
                        "None".to_string(),
                        "classic".to_string(),
                        String::new(),
                        None,
                        None,
                    )
                };

            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("3D Character Preview")
                        .size(16.0)
                        .strong()
                        .color(pal.text),
                );
                let effective_model = state
                    .skin_3d
                    .model_override
                    .as_deref()
                    .unwrap_or(&preview_model);
                pill_badge(
                    ui,
                    &effective_model.to_uppercase(),
                    pal.accent_dim,
                    Color32::WHITE,
                );
                if state.skin_3d.metrics.frames_rendered > 0 {
                    let badge_txt = if state.skin_3d.metrics.fps > 0.0 {
                        format!(
                            "{:.0} FPS • {:.2} ms",
                            state.skin_3d.metrics.fps, state.skin_3d.metrics.avg_frame_time_ms
                        )
                    } else {
                        format!("GPU Mesh • {:.2} ms", state.skin_3d.metrics.avg_frame_time_ms)
                    };
                    pill_badge(ui, &badge_txt, pal.card_elevated, pal.muted);
                }
                if state.preview_override.is_some()
                    && secondary_button(ui, "Back to Active", Vec2::new(112.0, 26.0), pal).clicked()
                {
                    state.preview_override = None;
                }
            });
            ui.label(RichText::new(&preview_name).small().color(pal.muted));
            ui.add_space(6.0);

            let avail_w = ui.available_width().max(260.0);
            let preview_h = (ui.available_height() - 155.0).clamp(280.0, 420.0);
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::new(avail_w, preview_h), egui::Sense::click_and_drag());
            ui.painter().rect(
                rect,
                12.0,
                pal.bg,
                egui::Stroke::new(1.0_f32, pal.border),
            );

            let is_dragging = resp.dragged();
            if is_dragging {
                state.skin_3d.auto_rotate = false;
                state.skin_3d.target_yaw += resp.drag_delta().x * 0.014;
                state.skin_3d.target_pitch =
                    (state.skin_3d.target_pitch + resp.drag_delta().y * 0.011).clamp(-1.25, 1.25);
                state.skin_3d.yaw = state.skin_3d.target_yaw;
                state.skin_3d.pitch = state.skin_3d.target_pitch;
            }
            if resp.double_clicked() {
                state.skin_3d.reset_view();
            }
            if resp.hovered() {
                let scroll_y = ui.input(|i| i.raw_scroll_delta.y);
                if scroll_y.abs() > 0.1 {
                    state.skin_3d.target_zoom =
                        (state.skin_3d.target_zoom + scroll_y * 0.0018).clamp(0.65, 1.85);
                }
            }

            let dt = ui.input(|i| i.stable_dt);
            let animating =
                state
                    .skin_3d
                    .step_animation(dt, is_dragging, state.settings.reduced_motion);
            if animating || is_dragging {
                ui.ctx().request_repaint();
            }

            let is_slim = state
                .skin_3d
                .model_override
                .as_deref()
                .unwrap_or(&preview_model)
                == "slim";

            let painted = if !cache_key.is_empty() {
                let inner_rect = rect.shrink(14.0);
                let painter = ui.painter().with_clip_rect(rect.shrink(2.0));
                paint_3d_skin_cached(
                    ui.ctx(),
                    &painter,
                    inner_rect,
                    &cache_key,
                    || {
                        if let Some(bytes) = override_bytes {
                            load_skin_rgba_bytes(&bytes)
                        } else if let Some(path) = file_path_opt {
                            load_skin_rgba(Path::new(&path))
                        } else {
                            None
                        }
                    },
                    is_slim,
                    &mut state.skin_3d,
                )
            } else {
                false
            };

            if !painted {
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Skin PNG could not be loaded",
                    egui::FontId::proportional(14.0),
                    pal.danger,
                );
            }

            ui.add_space(8.0);
            // Front / Back / Side view presets
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("View:").small().color(pal.muted));
                for (lbl, yaw, pitch) in [
                    ("Front", 0.0_f32, 0.08_f32),
                    ("Back", std::f32::consts::PI, 0.08_f32),
                    ("Left Side", -std::f32::consts::FRAC_PI_2, 0.08_f32),
                    ("Right Side", std::f32::consts::FRAC_PI_2, 0.08_f32),
                    ("3/4", 0.42_f32, 0.14_f32),
                ] {
                    if ui.small_button(lbl).clicked() {
                        state.skin_3d.snap_to(yaw, pitch);
                    }
                }
            });

            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut state.skin_3d.auto_rotate, "Auto Rotate");
                ui.checkbox(&mut state.skin_3d.walk_animation, "Walk");
                ui.checkbox(&mut state.skin_3d.show_outer_layer, "Outer Layer");
                if ui
                    .selectable_label(
                        state.skin_3d.model_override.as_deref() == Some("classic"),
                        "Classic (4px)",
                    )
                    .clicked()
                {
                    state.skin_3d.model_override = Some("classic".to_string());
                }
                if ui
                    .selectable_label(
                        state.skin_3d.model_override.as_deref() == Some("slim"),
                        "Slim (3px)",
                    )
                    .clicked()
                {
                    state.skin_3d.model_override = Some("slim".to_string());
                }
            });

            ui.horizontal(|ui| {
                ui.label(RichText::new("Zoom:").small().color(pal.muted));
                if ui
                    .add(egui::Slider::new(&mut state.skin_3d.target_zoom, 0.65..=1.85))
                    .changed()
                {
                    state.skin_3d.zoom = state.skin_3d.target_zoom;
                }
                if secondary_button(ui, "Reset View", Vec2::new(92.0, 28.0), pal).clicked() {
                    state.skin_3d.reset_view();
                }
            });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if secondary_button(ui, "Reset to Default Skin", Vec2::new(152.0, 30.0), pal)
                    .clicked()
                {
                    state.preview_override = None;
                    let target_default = if state.skins.iter().any(|s| s.id == state.default_skin_id) {
                        state.default_skin_id.clone()
                    } else {
                        DEFAULT_SKIN_ID.to_string()
                    };
                    let _ = state.db.set_active_skin_id(&target_default);
                    state.refresh_all_db();
                    state.sync_active_skin_to_instance();
                    state.notify("Reset to Default skin.", false);
                }
                if let Some(active) = state.active_skin().cloned() {
                    if primary_button(ui, "Download / Export PNG...", Vec2::new(178.0, 30.0), pal)
                        .clicked()
                    {
                        if let Some(dest) = rfd::FileDialog::new()
                            .set_file_name(&format!("{}.png", active.name))
                            .add_filter("PNG Skin", &["png"])
                            .save_file()
                        {
                            match export_skin_png(Path::new(&active.file_path), &dest) {
                                Ok(()) => state.notify("Exported skin PNG!", false),
                                Err(e) => state.notify(format!("Export failed: {e}"), true),
                            }
                        }
                    }
                }
            });
        });

        // Right Column: Offline Skin Status, Import, Hattodi Integration, Online Search & Library
        cols[1].vertical(|ui| {
            let col_w = ui.available_width();
            let card_inner_w = (col_w - 52.0).max(220.0);
            egui::ScrollArea::vertical()
                .id_salt("skin_studio_right_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let inner_w = (col_w - 18.0).max(240.0);
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    let offline_status = inspect_offline_skin_status(
                        state.selected_installation(),
                        state.active_account(),
                        state.active_skin(),
                    );
            card_frame(pal).show(ui, |ui| {
                ui.set_width(card_inner_w);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Offline In-Game Skin Support")
                            .size(15.0)
                            .strong()
                            .color(pal.accent_secondary),
                    );
                    pill_badge(
                        ui,
                        &format!("User: {}", offline_status.username),
                        pal.card_elevated,
                        pal.text,
                    );
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let steps = [
                        ("Skin Selected", offline_status.skin_selected),
                        ("Skin Saved", offline_status.skin_saved),
                        (
                            "Offline Skin Support Installed",
                            offline_status.offline_skin_support_installed,
                        ),
                        ("Skin Configured", offline_status.skin_configured),
                        ("Ready to Launch", offline_status.ready_to_launch),
                    ];
                    for (label, ok) in steps {
                        if ok {
                            status_pill(ui, &format!("OK: {label}"), pal.success, pal);
                        } else {
                            pill_badge(ui, label, pal.card_elevated, pal.muted);
                        }
                    }
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(&offline_status.status_message)
                        .small()
                        .color(if offline_status.ready_to_launch {
                            pal.success
                        } else if offline_status.error.is_some() {
                            pal.warning
                        } else {
                            pal.muted
                        }),
                );
                if let Some(err) = &state.offline_skin_error {
                    ui.label(RichText::new(err).small().color(pal.danger));
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if !offline_status.offline_skin_support_installed
                        && offline_status.loader_supported
                    {
                        if state.offline_skin_installing {
                            ui.spinner();
                            ui.label("Installing OfflineSkins + Fabric API...");
                        } else if let Some(inst) = state.selected_installation().cloned() {
                            if primary_button(
                                ui,
                                "Install Offline Skin Support",
                                Vec2::new(196.0, 30.0),
                                pal,
                            )
                            .clicked()
                            {
                                state.offline_skin_installing = true;
                                state.offline_skin_error = None;
                                let c = state.http.clone();
                                let tx = state.tx.clone();
                                state.runtime.spawn(async move {
                                    let res = install_offline_skin_support(&c, &inst)
                                        .await
                                        .map_err(|e| e.to_string());
                                    let _ = tx.send(AppEvent::OfflineSkinInstallDone(res));
                                });
                            }
                        }
                    }
                    if secondary_button(ui, "Apply to Instance", Vec2::new(132.0, 30.0), pal)
                        .clicked()
                    {
                        state.sync_active_skin_to_instance();
                        state.notify("Applied active skin to config/offlineskins/.", false);
                    }
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Multiplayer: Client-side offline skin overrides only change your local rendering. Other players cannot see custom skins unless the server or other clients run compatible skin-syncing software.",
                        )
                        .size(11.0)
                        .color(pal.muted),
                    )
                    .wrap(),
                );
            });
            ui.add_space(8.0);
            card_frame(pal).show(ui, |ui| {
                ui.set_width(card_inner_w);
                ui.label(
                    RichText::new("Import & Hattodi Skin")
                        .size(15.0)
                        .strong()
                        .color(pal.accent_secondary),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if primary_button(ui, "Upload Local PNG...", Vec2::new(150.0, 32.0), pal)
                        .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("PNG Skin", &["png"])
                            .pick_file()
                        {
                            if let Ok(bytes) = fs::read(&path) {
                                let name = path
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("Imported Skin");
                                match import_skin_from_bytes(
                                    &state.db,
                                    &state.data_dir,
                                    &bytes,
                                    name,
                                    None,
                                    "General",
                                    "imported",
                                    None,
                                ) {
                                    Ok(sk) => {
                                        state.preview_override = None;
                                        let _ = state.db.set_active_skin_id(&sk.id);
                                        state.refresh_all_db();
                                        state.sync_active_skin_to_instance();
                                        state.notify(format!("Imported skin '{}'", sk.name), false);
                                    }
                                    Err(e) => state.notify(format!("Import failed: {e}"), true),
                                }
                            }
                        }
                    }
                    if secondary_button(
                        ui,
                        "Hattodi on MinecraftSkins.com",
                        Vec2::new(210.0, 32.0),
                        pal,
                    )
                    .clicked()
                    {
                        let _ = open::that(HATTODI_SKIN_PAGE_URL);
                        state.notify(
                            "Opened Hattodi skin page in browser. Download the PNG and click 'Upload Local PNG...'.",
                            false,
                        );
                    }
                });

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let input_w = (card_inner_w - 210.0).clamp(150.0, 260.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut state.skin_import_url)
                            .hint_text("Mojang username or HTTPS .png URL...")
                            .desired_width(input_w),
                    );
                    if secondary_button(ui, "Import URL", Vec2::new(88.0, 30.0), pal).clicked() {
                        let val = state.skin_import_url.clone();
                        let c = state.http.clone();
                        let db = state.db.clone();
                        let dd = state.data_dir.clone();
                        let tx = state.tx.clone();
                        state.runtime.spawn(async move {
                            match import_skin_from_url_or_username(&c, &db, &dd, &val, false).await
                            {
                                Ok(sk) => {
                                    let _ = db.set_active_skin_id(&sk.id);
                                    let _ = tx.send(AppEvent::Toast(
                                        format!("Imported {}", sk.name),
                                        false,
                                    ));
                                    let _ = tx.send(AppEvent::RefreshAll);
                                }
                                Err(e) => {
                                    let _ = tx.send(AppEvent::Toast(format!("{e}"), true));
                                }
                            }
                        });
                    }
                    if secondary_button(ui, "Mojang User", Vec2::new(96.0, 30.0), pal).clicked() {
                        let val = state.skin_import_url.clone();
                        let c = state.http.clone();
                        let db = state.db.clone();
                        let dd = state.data_dir.clone();
                        let tx = state.tx.clone();
                        state.runtime.spawn(async move {
                            match import_skin_from_url_or_username(&c, &db, &dd, &val, true).await {
                                Ok(sk) => {
                                    let _ = db.set_active_skin_id(&sk.id);
                                    let _ = tx.send(AppEvent::Toast(
                                        format!("Imported {}", sk.name),
                                        false,
                                    ));
                                    let _ = tx.send(AppEvent::RefreshAll);
                                }
                                Err(e) => {
                                    let _ = tx.send(AppEvent::Toast(format!("{e}"), true));
                                }
                            }
                        });
                    }
                });

                ui.add_space(10.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("Online Skin Browser (Crafty.gg + MineSkin + Mojang)")
                            .strong()
                            .color(pal.accent_secondary),
                    )
                    .wrap(),
                );
                ui.horizontal_wrapped(|ui| {
                    for sort in [
                        SkinSearchSort::Popular,
                        SkinSearchSort::Trending,
                        SkinSearchSort::Latest,
                    ] {
                        if ui
                            .selectable_label(state.skin_search_sort == sort, sort.label())
                            .clicked()
                        {
                            state.skin_search_sort = sort;
                            state.skin_search_page = 1;
                            state.skins_loading = true;
                            state.skins_error = None;
                            let q = state.skin_search_query.clone();
                            let c = state.http.clone();
                            let tx = state.tx.clone();
                            state.runtime.spawn(async move {
                                match search_online_skins(&c, &q, sort, 1).await {
                                    Ok(res) => {
                                        let _ = tx.send(AppEvent::OnlineSkinResults(res));
                                    }
                                    Err(e) => {
                                        let _ = tx.send(AppEvent::OnlineSkinError(e.to_string()));
                                    }
                                }
                            });
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let search_w = (card_inner_w - 256.0).clamp(140.0, 230.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut state.skin_search_query)
                            .hint_text("Username, skin name, or keyword...")
                            .desired_width(search_w),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if primary_button(ui, "Search Skins", Vec2::new(100.0, 30.0), pal).clicked()
                        || enter
                    {
                        state.skin_search_page = 1;
                        state.skins_loading = true;
                        state.skins_error = None;
                        let q = state.skin_search_query.clone();
                        let sort = state.skin_search_sort;
                        let c = state.http.clone();
                        let tx = state.tx.clone();
                        state.runtime.spawn(async move {
                            match search_online_skins(&c, &q, sort, 1).await {
                                Ok(res) => {
                                    let _ = tx.send(AppEvent::OnlineSkinResults(res));
                                }
                                Err(e) => {
                                    let _ = tx.send(AppEvent::OnlineSkinError(e.to_string()));
                                }
                            }
                        });
                    }
                    if secondary_button(ui, "MinecraftSkins.com", Vec2::new(132.0, 30.0), pal).clicked()
                    {
                        let q = state.skin_search_query.trim();
                        let target = if q.is_empty() {
                            "https://www.minecraftskins.com/".to_string()
                        } else {
                            let enc: String = url::form_urlencoded::byte_serialize(q.as_bytes()).collect();
                            format!("https://www.minecraftskins.com/search/skin/{enc}/1/")
                        };
                        let _ = open::that(&target);
                        state.notify(
                            "Opened MinecraftSkins.com in browser (site ToS prohibits automated scraping). Download PNG & click 'Upload Local PNG...'.",
                            false,
                        );
                    }
                });
                if state.skins_loading {
                    ui.add_space(6.0);
                    skeleton_card(ui, 52.0, pal, state.settings.reduced_motion);
                }
                if let Some(err) = &state.skins_error {
                    ui.label(RichText::new(err).small().color(pal.danger));
                }
            });

            ui.add_space(8.0);

            if !state.online_skin_hits.is_empty() {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Online Results ({}) — Page {}",
                                    state.online_skin_hits.len(),
                                    state.skin_search_page
                                ))
                                .strong()
                                .color(pal.accent_secondary),
                            );
                            if state.skin_search_page > 1
                                && secondary_button(ui, "Prev", Vec2::new(56.0, 24.0), pal).clicked()
                            {
                                state.skin_search_page -= 1;
                                state.skins_loading = true;
                                state.skins_error = None;
                                let q = state.skin_search_query.clone();
                                let sort = state.skin_search_sort;
                                let pg = state.skin_search_page;
                                let c = state.http.clone();
                                let tx = state.tx.clone();
                                state.runtime.spawn(async move {
                                    match search_online_skins(&c, &q, sort, pg).await {
                                        Ok(res) => {
                                            let _ = tx.send(AppEvent::OnlineSkinResults(res));
                                        }
                                        Err(e) => {
                                            let _ = tx.send(AppEvent::OnlineSkinError(e.to_string()));
                                        }
                                    }
                                });
                            }
                            if secondary_button(ui, "Next", Vec2::new(56.0, 24.0), pal).clicked() {
                                state.skin_search_page += 1;
                                state.skins_loading = true;
                                state.skins_error = None;
                                let q = state.skin_search_query.clone();
                                let sort = state.skin_search_sort;
                                let pg = state.skin_search_page;
                                let c = state.http.clone();
                                let tx = state.tx.clone();
                                state.runtime.spawn(async move {
                                    match search_online_skins(&c, &q, sort, pg).await {
                                        Ok(res) => {
                                            let _ = tx.send(AppEvent::OnlineSkinResults(res));
                                        }
                                        Err(e) => {
                                            let _ = tx.send(AppEvent::OnlineSkinError(e.to_string()));
                                        }
                                    }
                                });
                            }
                        });
                        ui.add_space(4.0);

                        if let Some(sel) = state.selected_online_skin.clone() {
                            card_frame(pal).show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("Selected Skin Details: {}", sel.name))
                                        .strong()
                                        .color(pal.accent),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "Creator: {} • Model: {} • Source: {}",
                                        sel.creator.as_deref().unwrap_or("Unknown"),
                                        sel.model.to_uppercase(),
                                        sel.provider
                                    ))
                                    .small()
                                    .color(pal.muted),
                                );
                                ui.horizontal_wrapped(|ui| {
                                    if let Some(page_url) = &sel.source_page_url {
                                        if secondary_button(
                                            ui,
                                            "Original Skin Page",
                                            Vec2::new(132.0, 26.0),
                                            pal,
                                        )
                                        .clicked()
                                        {
                                            let _ = open::that(page_url);
                                        }
                                    }
                                    if let Some(bytes) = &sel.png_bytes {
                                        if secondary_button(
                                            ui,
                                            "Download to Library",
                                            Vec2::new(140.0, 26.0),
                                            pal,
                                        )
                                        .clicked()
                                        {
                                            match import_skin_from_bytes(
                                                &state.db,
                                                &state.data_dir,
                                                bytes,
                                                &sel.name,
                                                Some(&sel.model),
                                                "General",
                                                "downloaded",
                                                sel.source_page_url
                                                    .clone()
                                                    .or_else(|| Some(sel.texture_url.clone())),
                                            ) {
                                                Ok(sk) => {
                                                    state.refresh_all_db();
                                                    state.notify(
                                                        format!("Downloaded '{}' to library", sk.name),
                                                        false,
                                                    );
                                                }
                                                Err(e) => state.notify(format!("{e}"), true),
                                            }
                                        }
                                    }
                                });
                            });
                            ui.add_space(4.0);
                        }

                        for hit in state.online_skin_hits.clone() {
                            if !state.skin_thumb_cache.contains_key(&hit.id) {
                                if let Some(bytes) = &hit.png_bytes {
                                    if let Some(rgba) = load_skin_rgba_bytes(bytes) {
                                        let thumb = extract_face_thumbnail(&rgba);
                                        let tex = ui.ctx().load_texture(
                                            &hit.id,
                                            thumb,
                                            egui::TextureOptions::NEAREST,
                                        );
                                        state.skin_thumb_cache.insert(hit.id.clone(), tex);
                                    }
                                }
                            }

                            card_frame(pal).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    if let Some(tex) = state.skin_thumb_cache.get(&hit.id) {
                                        ui.add(
                                            egui::Image::new(tex)
                                                .fit_to_exact_size(Vec2::splat(40.0))
                                                .rounding(6.0),
                                        );
                                    }
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(&hit.name).strong().color(pal.text));
                                        ui.horizontal(|ui| {
                                            pill_badge(
                                                ui,
                                                &hit.provider.to_uppercase(),
                                                pal.card_elevated,
                                                pal.muted,
                                            );
                                            pill_badge(
                                                ui,
                                                &hit.model.to_uppercase(),
                                                pal.accent_dim,
                                                Color32::WHITE,
                                            );
                                        });
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if let Some(bytes) = &hit.png_bytes {
                                                if primary_button(
                                                    ui,
                                                    "Apply",
                                                    Vec2::new(66.0, 28.0),
                                                    pal,
                                                )
                                                .clicked()
                                                {
                                                    match import_skin_from_bytes(
                                                        &state.db,
                                                        &state.data_dir,
                                                        bytes,
                                                        &hit.name,
                                                        Some(&hit.model),
                                                        "General",
                                                        "downloaded",
                                                        Some(hit.texture_url.clone()),
                                                    ) {
                                                        Ok(sk) => {
                                                            state.preview_override = None;
                                                            let _ =
                                                                state.db.set_active_skin_id(&sk.id);
                                                            state.refresh_all_db();
                                                            state.sync_active_skin_to_instance();
                                                            state.notify(
                                                                format!("Applied {}", sk.name),
                                                                false,
                                                            );
                                                        }
                                                        Err(e) => {
                                                            state.notify(format!("{e}"), true);
                                                        }
                                                    }
                                                }
                                                if secondary_button(
                                                    ui,
                                                    "Details & 3D",
                                                    Vec2::new(92.0, 28.0),
                                                    pal,
                                                )
                                                .clicked()
                                                {
                                                    state.selected_online_skin = Some(hit.clone());
                                                    state.preview_override = Some((
                                                        hit.name.clone(),
                                                        hit.model.clone(),
                                                        bytes.clone(),
                                                    ));
                                                }
                                            }
                                        },
                                    );
                                });
                            });
                            ui.add_space(4.0);
                        }
                        ui.add_space(8.0);
                    }

                    ui.label(
                        RichText::new(format!("Local Skin Library ({})", state.skins.len()))
                            .strong()
                            .color(pal.accent_secondary),
                    );
                    ui.add_space(4.0);
                    if state.skins.is_empty() {
                        empty_state_card(
                            ui,
                            "No Skins in Library",
                            "Upload a PNG skin or search online skins above.",
                            None,
                            pal,
                        );
                    }
                    for sk in state.skins.clone() {
                        if !state.skin_thumb_cache.contains_key(&sk.id) {
                            if let Some(rgba) = load_skin_rgba(Path::new(&sk.file_path)) {
                                let thumb = extract_face_thumbnail(&rgba);
                                let tex = ui.ctx().load_texture(
                                    &sk.id,
                                    thumb,
                                    egui::TextureOptions::NEAREST,
                                );
                                state.skin_thumb_cache.insert(sk.id.clone(), tex);
                            }
                        }

                        card_frame(pal).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if let Some(tex) = state.skin_thumb_cache.get(&sk.id) {
                                    ui.add(
                                        egui::Image::new(tex)
                                            .fit_to_exact_size(Vec2::splat(38.0))
                                            .rounding(6.0),
                                    );
                                }
                                ui.vertical(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&sk.name)
                                                .strong()
                                                .color(if sk.is_active {
                                                    pal.accent_secondary
                                                } else {
                                                    pal.text
                                                }),
                                        )
                                        .truncate(),
                                    );
                                    ui.horizontal_wrapped(|ui| {
                                        pill_badge(
                                            ui,
                                            &sk.model.to_uppercase(),
                                            pal.card_elevated,
                                            pal.muted,
                                        );
                                        if sk.id == state.default_skin_id {
                                            pill_badge(ui, "DEFAULT", pal.accent_dim, Color32::WHITE);
                                        }
                                        if sk.is_active {
                                            status_pill(ui, "ACTIVE", pal.success, pal);
                                        }
                                    });
                                });
                            });
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if !sk.is_active
                                    && primary_button(
                                        ui,
                                        "Use Skin",
                                        Vec2::new(78.0, 26.0),
                                        pal,
                                    )
                                    .clicked()
                                {
                                    state.preview_override = None;
                                    let _ = state.db.set_active_skin_id(&sk.id);
                                    state.refresh_all_db();
                                    state.sync_active_skin_to_instance();
                                    state.notify(format!("Selected skin '{}'", sk.name), false);
                                }
                                if sk.id != state.default_skin_id
                                    && secondary_button(
                                        ui,
                                        "Set Default",
                                        Vec2::new(86.0, 26.0),
                                        pal,
                                    )
                                    .clicked()
                                {
                                    state.default_skin_id = sk.id.clone();
                                    let _ = state.db.set_default_skin_id(&sk.id);
                                    state.notify(
                                        format!("Set '{}' as permanent default skin", sk.name),
                                        false,
                                    );
                                }
                                if sk.id != DEFAULT_SKIN_ID
                                    && sk.id != state.default_skin_id
                                    && danger_button(ui, "Delete", Vec2::new(64.0, 26.0), pal)
                                        .clicked()
                                {
                                    state.confirm_action = Some(ConfirmAction::DeleteSkin {
                                        id: sk.id.clone(),
                                        name: sk.name.clone(),
                                    });
                                }
                            });
                        });
                        ui.add_space(4.0);
                    }
                });
        });
    });
}
