use crate::app::{AppEvent, AppState, NavTab};
use crate::database::models::{GcType, Installation, JvmPresetId, LoaderType, PerformanceMode};
use crate::minecraft::{
    fetch_mojang_manifest, list_install_states, remove_version, reverify_version,
    NativeCompatStatus, NativeStoragePaths, VersionCompatibilityRegistry,
};
use crate::ui::components::{empty_state_card, primary_button, secondary_button, skeleton_card};
use crate::ui::dashboard::trigger_install;
use crate::ui::theme::{card_frame, page_header, pill_badge, HgPalette};
use egui::{Color32, RichText, Ui, Vec2};
use hg_logging::unix_millis_now;
use uuid::Uuid;

pub fn fetch_manifest_async(state: &mut AppState) {
    if state.manifest_loading {
        return;
    }
    state.manifest_loading = true;
    state.manifest_error = None;
    let c = state.http.clone();
    let tx = state.tx.clone();
    state.runtime.spawn(async move {
        match fetch_mojang_manifest(&c).await {
            Ok(list) => {
                let _ = tx.send(AppEvent::ManifestLoaded(list));
            }
            Err(e) => {
                let _ = tx.send(AppEvent::ManifestError(format!("Manifest error: {e}")));
            }
        }
    });
}

pub fn render_versions(ui: &mut Ui, state: &mut AppState, pal: &HgPalette) {
    page_header(
        ui,
        "Minecraft Versions",
        "Official Mojang Piston Meta v2 catalog — isolated HG Native 26.3 storage + legacy Java profiles",
        pal,
    );

    let compat_registry = VersionCompatibilityRegistry::default();
    let native_paths = NativeStoragePaths::from_platform_root(&state.data_dir);
    let installed_native = list_install_states(&native_paths);

    // Isolated HG-Platform-2.0 Native Storage Status Card
    card_frame(pal).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            pill_badge(ui, "HG NATIVE 2.0", pal.accent_dim, Color32::WHITE);
            ui.label(
                RichText::new(format!(
                    "Isolated storage: HG-Platform-2.0/  •  Installed native versions: {}  •  Supported: Minecraft 26.3 (DataVersion 5023)",
                    installed_native.len()
                ))
                .small()
                .color(pal.muted),
            );
        });
        for rec in installed_native {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "MC {}  •  State: {:?}  •  Libs verified: {}  •  Prepared: {}",
                        rec.version_id,
                        rec.state,
                        rec.libraries_verified,
                        if rec.prepared_manifest_exists { "Yes" } else { "No" }
                    ))
                    .small()
                    .color(pal.text),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, "Remove", Vec2::new(72.0, 24.0), pal).clicked() {
                        match remove_version(&native_paths, &rec.version_id) {
                            Ok(()) => state.notify(
                                format!("Removed isolated native version '{}'.", rec.version_id),
                                false,
                            ),
                            Err(e) => state.notify(format!("Remove error: {e}"), true),
                        }
                    }
                    if secondary_button(ui, "Reverify", Vec2::new(76.0, 24.0), pal).clicked() {
                        match reverify_version(&native_paths, &rec.version_id) {
                            Ok(rep) if rep.ok => state.notify(
                                format!("Verified MC {} integrity (JSON/JAR/libs OK).", rep.version_id),
                                false,
                            ),
                            Ok(rep) => state.notify(
                                format!("MC {} integrity issues: {}", rep.version_id, rep.issues.join("; ")),
                                true,
                            ),
                            Err(e) => state.notify(format!("Verify error: {e}"), true),
                        }
                    }
                });
            });
        }
    });
    ui.add_space(8.0);

    if state.manifest.is_empty() && !state.manifest_loading && state.manifest_error.is_none() {
        fetch_manifest_async(state);
    }

    card_frame(pal).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.versions_search)
                    .hint_text("Filter version (e.g. 1.21.1, 1.20.4, 1.19)...")
                    .desired_width(240.0),
            );

            ui.checkbox(&mut state.versions_show_all, "Include Snapshots & Old Beta");

            ui.separator();
            ui.label(RichText::new("Target Loader:").small().color(pal.muted));
            let loaders = ["Vanilla", "Fabric", "Quilt", "Forge", "NeoForge"];
            egui::ComboBox::from_id_salt("versions_loader_pick")
                .selected_text(loaders[state.new_inst_loader])
                .show_ui(ui, |ui| {
                    for (idx, l) in loaders.iter().enumerate() {
                        ui.selectable_value(&mut state.new_inst_loader, idx, *l);
                    }
                });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if secondary_button(ui, "Refresh Manifest", Vec2::new(136.0, 30.0), pal).clicked() {
                    fetch_manifest_async(state);
                }
            });
        });
    });

    ui.add_space(10.0);

    if state.manifest_loading {
        for _ in 0..4 {
            skeleton_card(ui, 64.0, pal, state.settings.reduced_motion);
            ui.add_space(6.0);
        }
        return;
    }

    if let Some(err) = state.manifest_error.clone() {
        card_frame(pal).show(ui, |ui| {
            ui.label(RichText::new(err).color(pal.danger));
            if primary_button(ui, "Retry Manifest", Vec2::new(130.0, 30.0), pal).clicked() {
                fetch_manifest_async(state);
            }
        });
        return;
    }

    let q = state.versions_search.trim().to_ascii_lowercase();
    let show_all = state.versions_show_all || state.settings.show_snapshots;
    let filtered: Vec<_> = state
        .manifest
        .iter()
        .filter(|v| {
            (show_all || v.version_type == "release")
                && (q.is_empty() || v.id.to_ascii_lowercase().contains(&q))
        })
        .take(60)
        .cloned()
        .collect();

    if filtered.is_empty() {
        empty_state_card(
            ui,
            "No Versions Found",
            "Try clearing your version filter or enabling Snapshots.",
            None,
            pal,
        );
        return;
    }

    let loader = match state.new_inst_loader {
        1 => LoaderType::Fabric,
        2 => LoaderType::Quilt,
        3 => LoaderType::Forge,
        4 => LoaderType::Neoforge,
        _ => LoaderType::Vanilla,
    };

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for v in filtered {
                card_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("Minecraft {}", v.id))
                                        .size(15.5)
                                        .strong()
                                        .color(pal.text),
                                );
                                pill_badge(
                                    ui,
                                    &v.version_type.to_uppercase(),
                                    if v.version_type == "release" {
                                        pal.accent_dim
                                    } else {
                                        pal.card_elevated
                                    },
                                    if v.version_type == "release" {
                                        Color32::WHITE
                                    } else {
                                        pal.warning
                                    },
                                );
                                let compat = compat_registry.status_for(&v.id);
                                pill_badge(
                                    ui,
                                    compat.badge_label(),
                                    if compat == NativeCompatStatus::Supported {
                                        pal.success
                                    } else {
                                        pal.panel
                                    },
                                    if compat == NativeCompatStatus::Supported {
                                        Color32::BLACK
                                    } else {
                                        pal.muted
                                    },
                                );
                            });
                            let date_short = v.release_time.get(..10).unwrap_or(&v.release_time);
                            ui.label(
                                RichText::new(format!(
                                    "Released: {date_short} • SHA-1: {}",
                                    &v.sha1[..8.min(v.sha1.len())]
                                ))
                                .small()
                                .color(pal.muted),
                            );
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_button(
                                ui,
                                &format!("Install ({})", loader.label()),
                                Vec2::new(142.0, 32.0),
                                pal,
                            )
                            .clicked()
                            {
                                let inst = create_installation_record(state, &v.id, loader);
                                match state.db.upsert_installation(&inst) {
                                    Ok(()) => {
                                        state.selected_inst_id = inst.id.clone();
                                        state.refresh_all_db();
                                        trigger_install(state, inst);
                                        state.active_tab = NavTab::Downloads;
                                    }
                                    Err(e) => state.notify(format!("Save error: {e}"), true),
                                }
                            }
                            if secondary_button(ui, "Create Profile", Vec2::new(118.0, 32.0), pal)
                                .clicked()
                            {
                                let inst = create_installation_record(state, &v.id, loader);
                                match state.db.upsert_installation(&inst) {
                                    Ok(()) => {
                                        state.selected_inst_id = inst.id.clone();
                                        state.refresh_all_db();
                                        state.notify(
                                            format!(
                                                "Created profile '{}' in Game Library.",
                                                inst.name
                                            ),
                                            false,
                                        );
                                        state.active_tab = NavTab::Installations;
                                    }
                                    Err(e) => state.notify(format!("Save error: {e}"), true),
                                }
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
        });
}

fn create_installation_record(state: &AppState, mc_ver: &str, loader: LoaderType) -> Installation {
    let id = Uuid::new_v4().to_string();
    let name = format!("{} {}", loader.label(), mc_ver);
    let safe_folder = name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
    let game_dir = state.data_dir.join("instances").join(safe_folder);
    Installation {
        id,
        name,
        version_id: mc_ver.to_string(),
        base_version: mc_ver.to_string(),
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
    }
}
