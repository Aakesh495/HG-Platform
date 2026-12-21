use crate::app::{AppState, ConfirmAction, NavTab};
use crate::database::models::{GcType, Installation, JvmPresetId, LoaderType, PerformanceMode};
use crate::ui::components::{
    danger_button, empty_state_card, primary_button, secondary_button, status_pill,
};
use crate::ui::dashboard::{trigger_install, trigger_launch};
use crate::ui::library::render_windows_games;
use crate::ui::multiplayer::render_multiplayer;
use crate::ui::theme::{card_frame, page_header, pill_badge, HgPalette};
use crate::ui::worlds::render_worlds;
use egui::{Color32, RichText, Ui, Vec2};
use hg_logging::{format_unix_millis_utc, unix_millis_now};
use uuid::Uuid;

fn fmt_last_played(ms: Option<i64>) -> String {
    let Some(ts) = ms else {
        return "Never played".to_string();
    };
    format_unix_millis_utc(ts)
}

pub fn render_profiles(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    ui.horizontal(|ui| {
        page_header(
            ui,
            "Game Library",
            "Manage Minecraft profiles, saved worlds, multiplayer servers, and Windows games",
            pal,
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if primary_button(ui, "+ Browse Versions", Vec2::new(146.0, 34.0), pal).clicked() {
                state.active_tab = NavTab::Versions;
            }
        });
    });

    // Sub-navigation pills: Profiles | Worlds | Multiplayer | Windows Games
    ui.horizontal(|ui| {
        for (idx, lbl) in [
            (0, format!("Profiles ({})", state.installations.len())),
            (1, format!("Worlds ({})", state.worlds.len())),
            (2, format!("Multiplayer ({})", state.servers.len())),
            (3, format!("Windows Games ({})", state.games.len())),
        ] {
            let active = state.library_subtab == idx;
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
            .min_size(Vec2::new(128.0, 30.0));
            if ui.add(btn).clicked() {
                state.library_subtab = idx;
            }
        }
    });
    ui.add_space(10.0);

    match state.library_subtab {
        1 => {
            render_worlds(ui, state, pal);
            return;
        }
        2 => {
            render_multiplayer(ui, state, pal);
            return;
        }
        3 => {
            render_windows_games(ui, state, pal);
            return;
        }
        _ => {}
    }

    let is_booting = state.launch_in_progress || (state.game_running && !state.game_window_ready);
    if is_booting {
        let elapsed_secs = state
            .game_launch_started_at
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(0.0);
        let stage = if state.launch_stage.is_empty() {
            "Starting Minecraft..."
        } else {
            state.launch_stage.as_str()
        };
        card_frame(pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(16.0).color(pal.accent_secondary));
                ui.label(RichText::new(stage).size(13.5).strong().color(pal.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{elapsed_secs:.1}s"))
                            .size(12.5)
                            .strong()
                            .color(pal.accent_secondary),
                    );
                });
            });
            ui.add_space(4.0);
            ui.add(
                egui::ProgressBar::new(state.launch_progress.clamp(0.05, 1.0))
                    .desired_height(6.0)
                    .fill(pal.accent_secondary),
            );
            if !state.launch_last_log_line.is_empty() {
                ui.add_space(3.0);
                ui.label(
                    RichText::new(&state.launch_last_log_line)
                        .small()
                        .color(pal.muted),
                );
            }
        });
        ui.add_space(10.0);
    }

    // Quick Create Profile Card + Search/Filter/Sort Bar
    card_frame(pal).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Quick Create:")
                    .strong()
                    .color(pal.accent_secondary),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.new_inst_name)
                    .hint_text("Profile name")
                    .desired_width(150.0),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.new_inst_version)
                    .hint_text("1.21.1")
                    .desired_width(82.0),
            );
            let loaders = ["Vanilla", "Fabric", "Quilt", "Forge", "NeoForge"];
            egui::ComboBox::from_id_salt("lib_create_loader")
                .selected_text(loaders[state.new_inst_loader])
                .width(100.0)
                .show_ui(ui, |ui| {
                    for (idx, l) in loaders.iter().enumerate() {
                        ui.selectable_value(&mut state.new_inst_loader, idx, *l);
                    }
                });
            if primary_button(ui, "Create Profile", Vec2::new(124.0, 30.0), pal).clicked() {
                let loader = match state.new_inst_loader {
                    1 => LoaderType::Fabric,
                    2 => LoaderType::Quilt,
                    3 => LoaderType::Forge,
                    4 => LoaderType::Neoforge,
                    _ => LoaderType::Vanilla,
                };
                let id = Uuid::new_v4().to_string();
                let name_clean = if state.new_inst_name.trim().is_empty() {
                    format!("{} {}", loader.label(), state.new_inst_version.trim())
                } else {
                    state.new_inst_name.trim().to_string()
                };
                let safe_folder =
                    name_clean.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
                let game_dir = state
                    .data_dir
                    .join("instances")
                    .join(if safe_folder.is_empty() {
                        id.clone()
                    } else {
                        safe_folder
                    });
                let inst = Installation {
                    id: id.clone(),
                    name: name_clean.clone(),
                    version_id: state.new_inst_version.trim().to_string(),
                    base_version: state.new_inst_version.trim().to_string(),
                    loader_type: loader,
                    loader_version: None,
                    game_dir: game_dir.to_string_lossy().to_string(),
                    java_path: None,
                    memory_mb: state.settings.default_memory_mb,
                    gc_type: GcType::G1GC,
                    jvm_preset: Some(JvmPresetId::HgG1gc),
                    jvm_args: String::new(),
                    resolution_width: 1280,
                    resolution_height: 720,
                    performance_mode: PerformanceMode::Balanced,
                    icon: "blue".to_string(),
                    last_played_at: None,
                    created_at: unix_millis_now(),
                    is_installed: false,
                    integrity_status: "unknown".to_string(),
                };
                match state.db.upsert_installation(&inst) {
                    Ok(()) => {
                        state.selected_inst_id = id;
                        state.push_persistent_notif(
                            "Profile Created",
                            &format!(
                                "Created {} ({} {})",
                                name_clean,
                                inst.base_version,
                                loader.label()
                            ),
                            "profile",
                        );
                        state.refresh_all_db();
                        state.notify("Profile created! Click Install to download files.", false);
                    }
                    Err(e) => state.notify(format!("Failed to save profile: {e}"), true),
                }
            }
        });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.library_search)
                    .hint_text("Search profiles by name or MC version...")
                    .desired_width(240.0),
            );
            let filter_loaders = [
                "All Loaders",
                "Vanilla",
                "Fabric",
                "Quilt",
                "Forge",
                "NeoForge",
            ];
            egui::ComboBox::from_id_salt("lib_filter_loader")
                .selected_text(filter_loaders[state.library_loader_filter])
                .show_ui(ui, |ui| {
                    for (i, l) in filter_loaders.iter().enumerate() {
                        ui.selectable_value(&mut state.library_loader_filter, i, *l);
                    }
                });

            let sorts = ["Sort: Recent", "Sort: Name (A-Z)", "Sort: Version"];
            egui::ComboBox::from_id_salt("lib_sort")
                .selected_text(sorts[state.library_sort])
                .show_ui(ui, |ui| {
                    for (i, s) in sorts.iter().enumerate() {
                        ui.selectable_value(&mut state.library_sort, i, *s);
                    }
                });
        });
    });

    ui.add_space(10.0);

    // Filter + sort profiles
    let q = state.library_search.trim().to_ascii_lowercase();
    let mut list: Vec<Installation> = state
        .installations
        .iter()
        .filter(|inst| {
            let loader_ok = match state.library_loader_filter {
                1 => inst.loader_type == LoaderType::Vanilla,
                2 => inst.loader_type == LoaderType::Fabric,
                3 => inst.loader_type == LoaderType::Quilt,
                4 => inst.loader_type == LoaderType::Forge,
                5 => inst.loader_type == LoaderType::Neoforge,
                _ => true,
            };
            let q_ok = q.is_empty()
                || inst.name.to_ascii_lowercase().contains(&q)
                || inst.base_version.to_ascii_lowercase().contains(&q)
                || inst.loader_type.label().to_ascii_lowercase().contains(&q);
            loader_ok && q_ok
        })
        .cloned()
        .collect();

    match state.library_sort {
        1 => list.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        }),
        2 => list.sort_by(|a, b| b.base_version.cmp(&a.base_version)),
        _ => list.sort_by(|a, b| {
            b.last_played_at
                .unwrap_or(b.created_at)
                .cmp(&a.last_played_at.unwrap_or(a.created_at))
        }),
    }

    if list.is_empty() {
        if empty_state_card(
            ui,
            "No Matching Profiles",
            "Create a new profile above or browse Mojang versions to get started.",
            Some("Browse Versions"),
            pal,
        ) {
            state.active_tab = NavTab::Versions;
        }
        return;
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for pair in list.chunks(2) {
                ui.columns(2, |cols| {
                    for (idx, inst) in pair.iter().enumerate() {
                        let is_selected = inst.id == state.selected_inst_id;
                        let is_installing =
                            state.installing_keys.contains(&format!("inst:{}", inst.id));

                        card_frame(pal).show(&mut cols[idx], |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(&inst.name).size(16.0).strong().color(
                                                if is_selected {
                                                    pal.accent_secondary
                                                } else {
                                                    pal.text
                                                },
                                            ),
                                        );
                                        pill_badge(
                                            ui,
                                            &inst.loader_type.label().to_uppercase(),
                                            pal.card_elevated,
                                            pal.accent_secondary,
                                        );
                                        pill_badge(ui, &inst.base_version, pal.panel, pal.text);
                                        if is_selected {
                                            pill_badge(
                                                ui,
                                                "ACTIVE",
                                                pal.accent_dim,
                                                Color32::WHITE,
                                            );
                                        }
                                    });

                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        status_pill(
                                            ui,
                                            if is_installing {
                                                "INSTALLING"
                                            } else if inst.is_installed {
                                                "INSTALLED"
                                            } else {
                                                "NOT INSTALLED"
                                            },
                                            if inst.is_installed {
                                                pal.success
                                            } else {
                                                pal.warning
                                            },
                                            pal,
                                        );
                                        ui.label(
                                            RichText::new(format!(
                                                "Last played: {}",
                                                fmt_last_played(inst.last_played_at)
                                            ))
                                            .small()
                                            .color(pal.muted),
                                        );
                                    });
                                    ui.label(
                                        RichText::new(format!(
                                            "{} MB RAM • {}",
                                            inst.memory_mb,
                                            inst.performance_mode.label()
                                        ))
                                        .small()
                                        .color(pal.muted),
                                    );
                                });
                            });

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if inst.is_installed {
                                    let play_btn = egui::Button::new(
                                        RichText::new(if is_booting {
                                            "Starting..."
                                        } else if state.game_running {
                                            "Running..."
                                        } else {
                                            "Play"
                                        })
                                        .strong()
                                        .color(Color32::WHITE),
                                    )
                                    .fill(pal.accent)
                                    .min_size(Vec2::new(88.0, 30.0));
                                    if ui
                                        .add_enabled(
                                            !state.game_running && !state.launch_in_progress,
                                            play_btn,
                                        )
                                        .clicked()
                                    {
                                        state.selected_inst_id = inst.id.clone();
                                        trigger_launch(state, inst.clone());
                                    }
                                } else {
                                    let inst_btn = egui::Button::new(
                                        RichText::new(if is_installing {
                                            "Installing..."
                                        } else {
                                            "Install"
                                        })
                                        .strong()
                                        .color(Color32::WHITE),
                                    )
                                    .fill(pal.accent)
                                    .min_size(Vec2::new(92.0, 30.0));
                                    if ui.add_enabled(!is_installing, inst_btn).clicked() {
                                        state.selected_inst_id = inst.id.clone();
                                        trigger_install(state, inst.clone());
                                    }
                                }

                                if !is_selected
                                    && secondary_button(ui, "Select", Vec2::new(72.0, 30.0), pal)
                                        .clicked()
                                {
                                    state.selected_inst_id = inst.id.clone();
                                    state.refresh_selected_installation_context_async();
                                }

                                ui.menu_button("More...", |ui| {
                                    if ui.button("Install / Repair").clicked() {
                                        trigger_install(state, inst.clone());
                                        ui.close_menu();
                                    }
                                    if ui.button("Open Game Folder").clicked() {
                                        let _ = open::that(&inst.game_dir);
                                        ui.close_menu();
                                    }
                                    if ui.button("Check Compatibility").clicked() {
                                        state.selected_inst_id = inst.id.clone();
                                        state.refresh_selected_installation_context();
                                        state.active_tab = NavTab::Compatibility;
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if danger_button(
                                        ui,
                                        "Delete Profile",
                                        Vec2::new(130.0, 28.0),
                                        pal,
                                    )
                                    .clicked()
                                    {
                                        state.confirm_action =
                                            Some(ConfirmAction::DeleteInstallation {
                                                id: inst.id.clone(),
                                                name: inst.name.clone(),
                                            });
                                        ui.close_menu();
                                    }
                                });
                            });
                        });
                    }
                });
                ui.add_space(8.0);
            }
        });
}
