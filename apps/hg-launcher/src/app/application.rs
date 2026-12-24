use crate::app::{AppState, ConfirmAction, NavTab};
use crate::database::models::AccountType;
use crate::mod_manager::uninstall_mod_file;
use crate::skin_manager::{extract_face_thumbnail, load_skin_rgba, DEFAULT_SKIN_ID};
use crate::ui::components::{
    danger_button, paint_hg_hex_logo, paint_icon, secondary_button, IconKind,
};
use crate::ui::theme::{apply_hg_theme, palette_for_with_accent, pill_badge};
use crate::ui::{
    accounts::render_accounts,
    dashboard::render_dashboard,
    downloads::render_downloads,
    modrinth_store::{render_modrinth_store, render_resource_packs_page, render_shader_packs_page},
    mods::render_compatibility_manager,
    performance::render_performance,
    profiles::render_profiles,
    runtimes::render_runtimes,
    settings::render_settings,
    skins::render_skins,
    versions::render_versions,
};
use eframe::egui;
use egui::{Color32, Pos2, Rect, RichText, Rounding, Stroke, Vec2};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct UiTour {
    out_dir: PathBuf,
    step: usize,
    phase: u8, // 0=settle, 1=requested, 2=done
    step_entered: Instant,
}

impl UiTour {
    fn from_env() -> Option<Self> {
        let dir = std::env::var("HG_UI_TOUR_DIR").ok()?;
        if dir.trim().is_empty() {
            return None;
        }
        let path = PathBuf::from(dir);
        let _ = std::fs::create_dir_all(&path);
        Some(Self {
            out_dir: path,
            step: 0,
            phase: 0,
            step_entered: Instant::now(),
        })
    }
}

pub struct HgLauncherApp {
    pub state: AppState,
    last_theme: Option<(crate::database::models::ThemePreset, String)>,
    ui_tour: Option<UiTour>,
}

impl HgLauncherApp {
    pub fn new(state: AppState) -> Self {
        let mut tour = UiTour::from_env();
        let mut state = state;
        if tour.is_some() {
            state.splash_until = Instant::now();
            state.settings.reduced_motion = true;
            state.settings.sidebar_collapsed = false;
            state.sidebar_width_anim = 236.0;
        }
        if let Some(t) = &mut tour {
            t.step_entered = Instant::now();
        }
        Self {
            state,
            last_theme: None,
            ui_tour: tour,
        }
    }

    fn tab_icon(tab: NavTab) -> IconKind {
        match tab {
            NavTab::Home => IconKind::Dashboard,
            NavTab::Installations => IconKind::Library,
            NavTab::Versions => IconKind::Versions,
            NavTab::Skins => IconKind::Skins,
            NavTab::ModrinthStore => IconKind::Marketplace,
            NavTab::ResourcePacks => IconKind::ResourcePacks,
            NavTab::ShaderPacks => IconKind::ShaderPacks,
            NavTab::Performance => IconKind::Performance,
            NavTab::Compatibility => IconKind::Compatibility,
            NavTab::Runtimes => IconKind::Performance,
            NavTab::Downloads => IconKind::Downloads,
            NavTab::Settings => IconKind::Settings,
            NavTab::Accounts => IconKind::User,
        }
    }

    fn ensure_avatar_texture(&mut self, ctx: &egui::Context) {
        let Some(active) = self.state.active_skin().cloned() else {
            return;
        };
        let needs_load = match &self.state.avatar_tex_cache {
            Some((id, _)) => id != &active.id,
            None => true,
        };
        if needs_load {
            if let Some(rgba) = load_skin_rgba(Path::new(&active.file_path)) {
                let face = extract_face_thumbnail(&rgba);
                let tex = ctx.load_texture(
                    format!("avatar_{}", active.id),
                    face,
                    egui::TextureOptions::NEAREST,
                );
                self.state.avatar_tex_cache = Some((active.id, tex));
            }
        }
    }
}

impl eframe::App for HgLauncherApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.state.window_visible_ms.is_none() {
            self.state.window_visible_ms =
                Some(self.state.process_started_at.elapsed().as_secs_f64() * 1000.0);
        }
        self.state.process_events();

        let theme_key = (
            self.state.settings.theme_preset,
            self.state.settings.theme_accent.clone(),
        );
        if self.last_theme.as_ref() != Some(&theme_key) {
            apply_hg_theme(
                ctx,
                self.state.settings.theme_preset,
                &self.state.settings.theme_accent,
            );
            self.last_theme = Some(theme_key);
        }
        let pal = palette_for_with_accent(
            self.state.settings.theme_preset,
            &self.state.settings.theme_accent,
        );

        self.ensure_avatar_texture(ctx);

        if let Some((_, _, at)) = &self.state.toast {
            if at.elapsed() > Duration::from_secs(5) {
                self.state.toast = None;
            }
        }

        // Smooth sidebar width interpolation (disabled when reduced_motion is active)
        let target_w = if self.state.settings.sidebar_collapsed {
            68.0
        } else {
            236.0
        };
        if self.state.settings.reduced_motion {
            self.state.sidebar_width_anim = target_w;
        } else {
            let diff = target_w - self.state.sidebar_width_anim;
            if diff.abs() > 0.6 {
                self.state.sidebar_width_anim += diff * 0.28;
                ctx.request_repaint();
            } else {
                self.state.sidebar_width_anim = target_w;
            }
        }
        let collapsed = self.state.sidebar_width_anim < 120.0;

        // Keyboard shortcuts: Ctrl+1..9 quick navigation
        ctx.input(|i| {
            if i.modifiers.ctrl {
                if i.key_pressed(egui::Key::Num1) {
                    self.state.active_tab = NavTab::Home;
                } else if i.key_pressed(egui::Key::Num2) {
                    self.state.active_tab = NavTab::Installations;
                } else if i.key_pressed(egui::Key::Num3) {
                    self.state.active_tab = NavTab::Versions;
                } else if i.key_pressed(egui::Key::Num4) {
                    self.state.active_tab = NavTab::Skins;
                } else if i.key_pressed(egui::Key::Num5) {
                    self.state.active_tab = NavTab::ModrinthStore;
                } else if i.key_pressed(egui::Key::Num6) {
                    self.state.active_tab = NavTab::Performance;
                } else if i.key_pressed(egui::Key::Num7) {
                    self.state.active_tab = NavTab::Downloads;
                } else if i.key_pressed(egui::Key::Num8) {
                    self.state.active_tab = NavTab::Settings;
                } else if i.key_pressed(egui::Key::Num9) {
                    self.state.active_tab = NavTab::Runtimes;
                }
            }
            if i.key_pressed(egui::Key::Escape) {
                self.state.confirm_action = None;
                self.state.show_notifications = false;
                self.state.show_account_menu = false;
            }
        });

        // Left Sidebar
        egui::SidePanel::left("hg_sidebar")
            .resizable(false)
            .exact_width(self.state.sidebar_width_anim)
            .frame(
                egui::Frame::none()
                    .fill(pal.sidebar)
                    .inner_margin(egui::Margin::symmetric(10.0, 12.0))
                    .stroke(Stroke::new(1.0_f32, pal.border)),
            )
            .show(ctx, |ui| {
                // Brand Header
                ui.horizontal(|ui| {
                    let logo_size = if collapsed { 36.0 } else { 38.0 };
                    let (logo_rect, logo_resp) =
                        ui.allocate_exact_size(Vec2::splat(logo_size), egui::Sense::click());
                    paint_hg_hex_logo(ui.painter(), logo_rect, &pal);
                    if logo_resp.clicked() {
                        self.state.active_tab = NavTab::Home;
                    }
                    if collapsed {
                        logo_resp.on_hover_text("HG-Launcher Rust Edition v1.1.0");
                    } else {
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("HG-LAUNCHER")
                                    .size(14.5)
                                    .strong()
                                    .color(pal.text),
                            );
                            ui.label(
                                RichText::new("Rust Edition • v1.1.0")
                                    .size(10.5)
                                    .color(pal.accent_secondary),
                            );
                        });
                    }
                });

                ui.add_space(10.0);
                // Collapse/Expand button
                let collapse_resp = ui.add(
                    egui::Button::new(
                        RichText::new(if collapsed {
                            "»"
                        } else {
                            "«  Collapse Sidebar"
                        })
                        .size(11.5)
                        .color(pal.muted),
                    )
                    .fill(pal.panel)
                    .stroke(Stroke::new(1.0_f32, pal.border_subtle))
                    .rounding(Rounding::same(7.0))
                    .min_size(Vec2::new(if collapsed { 46.0 } else { 214.0 }, 26.0)),
                );
                if collapse_resp.clicked() {
                    self.state.settings.sidebar_collapsed = !self.state.settings.sidebar_collapsed;
                    let _ = self.state.save_current_settings();
                }
                if collapsed {
                    collapse_resp.on_hover_text("Expand Sidebar");
                }

                ui.add_space(8.0);
                ui.painter().line_segment(
                    [
                        Pos2::new(ui.max_rect().left() + 2.0, ui.cursor().top()),
                        Pos2::new(ui.max_rect().right() - 2.0, ui.cursor().top()),
                    ],
                    Stroke::new(1.0_f32, pal.border_subtle),
                );
                ui.add_space(6.0);

                let groups: [(&str, &[NavTab]); 4] = [
                    (
                        "MAIN",
                        &[NavTab::Home, NavTab::Installations, NavTab::Versions],
                    ),
                    (
                        "CUSTOMIZATION",
                        &[
                            NavTab::Skins,
                            NavTab::ModrinthStore,
                            NavTab::ResourcePacks,
                            NavTab::ShaderPacks,
                        ],
                    ),
                    ("PERFORMANCE", &[NavTab::Performance, NavTab::Compatibility]),
                    (
                        "SYSTEM",
                        &[NavTab::Runtimes, NavTab::Downloads, NavTab::Settings],
                    ),
                ];

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (group_title, tabs) in groups {
                            ui.add_space(6.0);
                            if !collapsed {
                                ui.label(
                                    RichText::new(group_title)
                                        .size(10.0)
                                        .strong()
                                        .color(pal.muted),
                                );
                                ui.add_space(2.0);
                            }

                            for tab in tabs {
                                let active = self.state.active_tab == *tab;
                                let row_w = if collapsed { 46.0 } else { 214.0 };
                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(row_w, 34.0),
                                    egui::Sense::click(),
                                );

                                let hovered = resp.hovered();
                                let bg = if active {
                                    pal.accent_dim
                                } else if hovered {
                                    Color32::from_rgba_unmultiplied(
                                        pal.accent.r(),
                                        pal.accent.g(),
                                        pal.accent.b(),
                                        34,
                                    )
                                } else {
                                    Color32::TRANSPARENT
                                };
                                let border_stroke = if active {
                                    Stroke::new(1.0_f32, pal.accent)
                                } else if hovered {
                                    Stroke::new(1.0_f32, pal.border)
                                } else {
                                    Stroke::NONE
                                };

                                ui.painter()
                                    .rect(rect, Rounding::same(8.0), bg, border_stroke);

                                // Left active indicator bar
                                if active {
                                    let bar = Rect::from_min_max(
                                        Pos2::new(rect.left() + 1.0, rect.top() + 6.0),
                                        Pos2::new(rect.left() + 4.0, rect.bottom() - 6.0),
                                    );
                                    ui.painter().rect_filled(bar, 2.0, pal.accent_secondary);
                                }

                                let icon_color = if active {
                                    Color32::WHITE
                                } else if hovered {
                                    pal.accent_secondary
                                } else {
                                    pal.muted
                                };

                                let icon_center = if collapsed {
                                    rect.center()
                                } else {
                                    Pos2::new(rect.left() + 20.0, rect.center().y)
                                };
                                paint_icon(
                                    ui.painter(),
                                    icon_center,
                                    16.0,
                                    Self::tab_icon(*tab),
                                    icon_color,
                                );

                                if !collapsed {
                                    ui.painter().text(
                                        Pos2::new(rect.left() + 38.0, rect.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        tab.label(),
                                        egui::FontId::proportional(13.0),
                                        if active {
                                            Color32::WHITE
                                        } else if hovered {
                                            pal.text
                                        } else {
                                            pal.muted
                                        },
                                    );

                                    // Optional download badge on Downloads tab
                                    if *tab == NavTab::Downloads
                                        && self.state.download_progress.is_some()
                                    {
                                        ui.painter().circle_filled(
                                            Pos2::new(rect.right() - 14.0, rect.center().y),
                                            4.0,
                                            pal.accent_secondary,
                                        );
                                    }
                                }

                                if resp.clicked() {
                                    self.state.active_tab = *tab;
                                    self.state.show_account_menu = false;
                                    self.state.show_notifications = false;
                                }
                                if collapsed {
                                    resp.on_hover_text(tab.label());
                                }
                            }
                        }
                    });
            });

        // Compact Top Bar
        egui::TopBottomPanel::top("hg_topbar")
            .exact_height(50.0)
            .frame(
                egui::Frame::none()
                    .fill(pal.panel)
                    .inner_margin(egui::Margin::symmetric(18.0, 8.0))
                    .stroke(Stroke::new(1.0_f32, pal.border)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    // Breadcrumb / Page Title
                    ui.label(RichText::new("HG-Launcher").size(12.5).color(pal.muted));
                    ui.label(RichText::new("/").size(12.5).color(pal.border));
                    ui.label(
                        RichText::new(self.state.active_tab.label())
                            .size(14.5)
                            .strong()
                            .color(pal.text),
                    );

                    // Active Download Status Pill
                    if let Some(prog) = self.state.download_progress.clone() {
                        ui.add_space(12.0);
                        let (pill_rect, pill_resp) =
                            ui.allocate_exact_size(Vec2::new(220.0, 28.0), egui::Sense::click());
                        ui.painter().rect(
                            pill_rect,
                            8.0,
                            pal.card,
                            Stroke::new(1.0_f32, pal.accent),
                        );
                        let fill_w = (pill_rect.width() * (prog.percent / 100.0)).max(6.0);
                        let fill_rect = Rect::from_min_size(
                            pill_rect.min,
                            Vec2::new(fill_w, pill_rect.height()),
                        );
                        ui.painter().rect_filled(
                            fill_rect,
                            8.0,
                            Color32::from_rgba_unmultiplied(
                                pal.accent.r(),
                                pal.accent.g(),
                                pal.accent.b(),
                                65,
                            ),
                        );
                        ui.painter().text(
                            pill_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            format!("{} ({:.0}%)", prog.stage, prog.percent),
                            egui::FontId::proportional(11.0),
                            pal.text,
                        );
                        if pill_resp.clicked() {
                            self.state.active_tab = NavTab::Downloads;
                        }
                    }

                    // Global Live Launch Status Pill
                    let is_booting = self.state.launch_in_progress
                        || (self.state.game_running && !self.state.game_window_ready);
                    if is_booting {
                        ui.add_space(12.0);
                        let elapsed_secs = self
                            .state
                            .game_launch_started_at
                            .map(|t| t.elapsed().as_secs_f32())
                            .unwrap_or(0.0);
                        let stage_raw = if self.state.launch_stage.is_empty() {
                            "Starting Minecraft..."
                        } else {
                            self.state.launch_stage.as_str()
                        };
                        let stage_short = if stage_raw.chars().count() > 26 {
                            let s: String = stage_raw.chars().take(25).collect();
                            format!("{s}…")
                        } else {
                            stage_raw.to_string()
                        };
                        let (pill_rect, pill_resp) =
                            ui.allocate_exact_size(Vec2::new(268.0, 28.0), egui::Sense::click());
                        ui.painter().rect(
                            pill_rect,
                            8.0,
                            pal.card,
                            Stroke::new(1.0_f32, pal.accent_secondary),
                        );
                        let pct = self.state.launch_progress.clamp(0.06, 1.0);
                        let fill_w = (pill_rect.width() * pct).max(8.0);
                        let fill_rect = Rect::from_min_size(
                            pill_rect.min,
                            Vec2::new(fill_w, pill_rect.height()),
                        );
                        ui.painter().rect_filled(
                            fill_rect,
                            8.0,
                            Color32::from_rgba_unmultiplied(
                                pal.accent_secondary.r(),
                                pal.accent_secondary.g(),
                                pal.accent_secondary.b(),
                                55,
                            ),
                        );
                        let spin_rect = Rect::from_center_size(
                            Pos2::new(pill_rect.left() + 14.0, pill_rect.center().y),
                            Vec2::splat(13.0),
                        );
                        ui.put(
                            spin_rect,
                            egui::Spinner::new().size(12.0).color(pal.accent_secondary),
                        );
                        ui.painter().text(
                            Pos2::new(pill_rect.left() + 26.0, pill_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            format!("{stage_short}  {elapsed_secs:.1}s"),
                            egui::FontId::proportional(11.0),
                            pal.text,
                        );
                        if pill_resp
                            .on_hover_text("Click to view live launch telemetry & logs")
                            .clicked()
                        {
                            self.state.active_tab = NavTab::Performance;
                        }
                    }

                    // Right-aligned Notifications + Player Account Menu
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Player Avatar + Username + Account Menu trigger
                        let acc_opt = self.state.active_account().cloned();
                        let username = acc_opt
                            .as_ref()
                            .map(|a| a.username.as_str())
                            .unwrap_or("Sign In");
                        let acc_tag = match acc_opt.as_ref().map(|a| a.account_type) {
                            Some(AccountType::Microsoft) => "MSA",
                            Some(AccountType::Offline) => "OFFLINE",
                            None => "NO PROFILE",
                        };

                        let (acc_rect, acc_resp) =
                            ui.allocate_exact_size(Vec2::new(186.0, 34.0), egui::Sense::click());
                        ui.painter().rect(
                            acc_rect,
                            8.0,
                            if self.state.show_account_menu || acc_resp.hovered() {
                                pal.card_elevated
                            } else {
                                pal.card
                            },
                            Stroke::new(
                                1.0_f32,
                                if self.state.show_account_menu {
                                    pal.accent
                                } else {
                                    pal.border
                                },
                            ),
                        );

                        // Face avatar inside pill
                        let av_rect = Rect::from_min_size(
                            Pos2::new(acc_rect.left() + 6.0, acc_rect.top() + 5.0),
                            Vec2::splat(24.0),
                        );
                        if let Some((_, tex)) = &self.state.avatar_tex_cache {
                            ui.painter().image(
                                tex.id(),
                                av_rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        } else {
                            ui.painter().rect_filled(av_rect, 4.0, pal.accent_dim);
                        }
                        ui.painter().text(
                            Pos2::new(acc_rect.left() + 38.0, acc_rect.center().y - 5.0),
                            egui::Align2::LEFT_CENTER,
                            username,
                            egui::FontId::proportional(12.5),
                            pal.text,
                        );
                        ui.painter().text(
                            Pos2::new(acc_rect.left() + 38.0, acc_rect.center().y + 7.0),
                            egui::Align2::LEFT_CENTER,
                            acc_tag,
                            egui::FontId::proportional(9.5),
                            pal.accent_secondary,
                        );
                        // Draw crisp vector down-chevron inside account pill
                        let chev_c = Pos2::new(acc_rect.right() - 13.0, acc_rect.center().y);
                        let chev_s = Stroke::new(1.5_f32, pal.muted);
                        ui.painter().line_segment(
                            [
                                Pos2::new(chev_c.x - 4.0, chev_c.y - 2.0),
                                Pos2::new(chev_c.x, chev_c.y + 2.5),
                            ],
                            chev_s,
                        );
                        ui.painter().line_segment(
                            [
                                Pos2::new(chev_c.x, chev_c.y + 2.5),
                                Pos2::new(chev_c.x + 4.0, chev_c.y - 2.0),
                            ],
                            chev_s,
                        );
                        if acc_resp.clicked() {
                            self.state.show_account_menu = !self.state.show_account_menu;
                            self.state.show_notifications = false;
                        }

                        // Notification Bell
                        let unread = self
                            .state
                            .notifications
                            .iter()
                            .filter(|n| !n.is_read)
                            .count();
                        let (bell_rect, bell_resp) =
                            ui.allocate_exact_size(Vec2::splat(34.0), egui::Sense::click());
                        ui.painter().rect(
                            bell_rect,
                            8.0,
                            if self.state.show_notifications || bell_resp.hovered() {
                                pal.card_elevated
                            } else {
                                pal.card
                            },
                            Stroke::new(
                                1.0_f32,
                                if self.state.show_notifications {
                                    pal.accent
                                } else {
                                    pal.border
                                },
                            ),
                        );
                        paint_icon(
                            ui.painter(),
                            bell_rect.center(),
                            15.0,
                            IconKind::Bell,
                            if unread > 0 {
                                pal.accent_secondary
                            } else {
                                pal.muted
                            },
                        );
                        if unread > 0 {
                            ui.painter().circle_filled(
                                Pos2::new(bell_rect.right() - 7.0, bell_rect.top() + 7.0),
                                4.5,
                                pal.accent,
                            );
                        }
                        if bell_resp.clicked() {
                            self.state.show_notifications = !self.state.show_notifications;
                            self.state.show_account_menu = false;
                        }
                        bell_resp.on_hover_text(format!("Notifications ({unread} unread)"));

                        // Quick Profile Selector
                        let inst_label = self
                            .state
                            .selected_installation()
                            .map(|i| format!("{} • {}", i.name, i.base_version))
                            .unwrap_or_else(|| "No Profile".to_string());
                        let insts = self.state.installations.clone();
                        let mut changed_id = None;
                        egui::ComboBox::from_id_salt("topbar_profile_select")
                            .width(195.0)
                            .selected_text(inst_label)
                            .show_ui(ui, |ui| {
                                for inst in &insts {
                                    let lbl = format!(
                                        "{} ({} {})",
                                        inst.name,
                                        inst.base_version,
                                        inst.loader_type.label()
                                    );
                                    if ui
                                        .selectable_label(
                                            self.state.selected_inst_id == inst.id,
                                            lbl,
                                        )
                                        .clicked()
                                    {
                                        changed_id = Some(inst.id.clone());
                                    }
                                }
                            });
                        if let Some(id) = changed_id {
                            self.state.selected_inst_id = id;
                            self.state.mod_dep_scan = None;
                            self.state.mod_update_result = None;
                            self.state.mod_update_error = None;
                            self.state.pending_mod_profile_switch = None;
                            self.state.renaming_mod_profile = None;
                            self.state.refresh_mod_profiles();
                            self.state.refresh_backup_entries();
                            self.state.refresh_selected_installation_context_async();
                        }
                    });
                });
            });

        // Main Central Panel
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(pal.bg)
                    .inner_margin(egui::Margin::same(20.0)),
            )
            .show(ctx, |ui| match self.state.active_tab {
                NavTab::Home => render_dashboard(ui, &mut self.state, &pal),
                NavTab::Installations => render_profiles(ui, &mut self.state, &pal),
                NavTab::Versions => render_versions(ui, &mut self.state, &pal),
                NavTab::Skins => render_skins(ui, &mut self.state, &pal),
                NavTab::ModrinthStore => render_modrinth_store(ui, &mut self.state, &pal),
                NavTab::ResourcePacks => render_resource_packs_page(ui, &mut self.state, &pal),
                NavTab::ShaderPacks => render_shader_packs_page(ui, &mut self.state, &pal),
                NavTab::Performance => render_performance(ui, &mut self.state, &pal),
                NavTab::Compatibility => render_compatibility_manager(ui, &mut self.state, &pal),
                NavTab::Runtimes => render_runtimes(ui, &mut self.state, &pal),
                NavTab::Downloads => render_downloads(ui, &mut self.state, &pal),
                NavTab::Settings => render_settings(ui, &mut self.state, &pal),
                NavTab::Accounts => render_accounts(ui, &mut self.state, &pal),
            });

        // Account / Profile Popover Menu
        if self.state.show_account_menu {
            egui::Area::new(egui::Id::new("hg_account_popover"))
                .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-18.0, 56.0))
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(pal.card)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .rounding(Rounding::same(12.0))
                        .inner_margin(14.0)
                        .show(ui, |ui| {
                            ui.set_width(250.0);
                            ui.label(
                                RichText::new("PLAYER PROFILES")
                                    .size(10.5)
                                    .strong()
                                    .color(pal.muted),
                            );
                            ui.add_space(6.0);
                            let accs = self.state.accounts.clone();
                            if accs.is_empty() {
                                ui.label(
                                    RichText::new("No player profiles yet.")
                                        .small()
                                        .color(pal.muted),
                                );
                            }
                            for acc in accs {
                                ui.horizontal(|ui| {
                                    let active = acc.is_active;
                                    if ui
                                        .selectable_label(
                                            active,
                                            format!(
                                                "{} ({})",
                                                acc.username,
                                                if acc.account_type == AccountType::Microsoft {
                                                    "Microsoft"
                                                } else {
                                                    "Offline"
                                                }
                                            ),
                                        )
                                        .clicked()
                                    {
                                        let _ = self.state.db.switch_account(&acc.id);
                                        self.state.refresh_all_db();
                                        self.state.show_account_menu = false;
                                    }
                                });
                            }
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if secondary_button(
                                    ui,
                                    "Manage Accounts",
                                    Vec2::new(124.0, 30.0),
                                    &pal,
                                )
                                .clicked()
                                {
                                    self.state.active_tab = NavTab::Accounts;
                                    self.state.show_account_menu = false;
                                }
                                if secondary_button(ui, "Skin Studio", Vec2::new(104.0, 30.0), &pal)
                                    .clicked()
                                {
                                    self.state.active_tab = NavTab::Skins;
                                    self.state.show_account_menu = false;
                                }
                            });
                        });
                });
        }

        // Notifications Popover
        if self.state.show_notifications {
            egui::Area::new(egui::Id::new("hg_notif_popover"))
                .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-210.0, 56.0))
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(pal.card)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .rounding(Rounding::same(12.0))
                        .inner_margin(14.0)
                        .show(ui, |ui| {
                            ui.set_width(320.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Notifications").strong().color(pal.text));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("Close").clicked() {
                                            self.state.show_notifications = false;
                                        }
                                        if ui.small_button("Mark all read").clicked() {
                                            let _ = self.state.db.mark_all_notifications_read();
                                            self.state.refresh_all_db();
                                        }
                                    },
                                );
                            });
                            ui.add_space(6.0);
                            egui::ScrollArea::vertical()
                                .max_height(260.0)
                                .show(ui, |ui| {
                                    if self.state.notifications.is_empty() {
                                        ui.label(
                                            RichText::new("All caught up — no notifications yet.")
                                                .small()
                                                .color(pal.muted),
                                        );
                                    } else {
                                        for n in self.state.notifications.iter().take(12) {
                                            egui::Frame::none()
                                                .fill(pal.panel)
                                                .rounding(8.0)
                                                .inner_margin(8.0)
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            RichText::new(&n.title)
                                                                .size(12.5)
                                                                .strong()
                                                                .color(if n.is_read {
                                                                    pal.muted
                                                                } else {
                                                                    pal.accent_secondary
                                                                }),
                                                        );
                                                        if !n.is_read {
                                                            pill_badge(
                                                                ui,
                                                                "NEW",
                                                                pal.accent_dim,
                                                                Color32::WHITE,
                                                            );
                                                        }
                                                    });
                                                    ui.label(
                                                        RichText::new(&n.message)
                                                            .small()
                                                            .color(pal.muted),
                                                    );
                                                });
                                            ui.add_space(4.0);
                                        }
                                    }
                                });
                        });
                });
        }

        // Confirmation Modal for destructive actions
        if let Some(action) = self.state.confirm_action.clone() {
            egui::Window::new("Confirm Action")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .frame(
                    egui::Frame::none()
                        .fill(pal.card)
                        .stroke(Stroke::new(1.5_f32, pal.border))
                        .rounding(12.0)
                        .inner_margin(20.0),
                )
                .show(ctx, |ui| {
                    ui.set_width(380.0);
                    let (title, body) = match &action {
                        ConfirmAction::DeleteInstallation { name, .. } => (
                            "Delete Installation Profile?",
                            format!("Remove profile '{name}' from HG-Launcher? Game files on disk are not wiped unless manually deleted."),
                        ),
                        ConfirmAction::DeleteAccount { username, .. } => (
                            "Remove Account?",
                            format!("Remove account '{username}' from saved profiles?"),
                        ),
                        ConfirmAction::DeleteSkin { name, .. } => (
                            "Delete Skin?",
                            format!("Permanently delete skin '{name}' from your local library?"),
                        ),
                        ConfirmAction::DeleteServer { name, .. } => (
                            "Remove Server?",
                            format!("Remove '{name}' from your multiplayer server list?"),
                        ),
                        ConfirmAction::UninstallContent { name, .. } => (
                            "Uninstall Content?",
                            format!("Delete '{name}' from this installation?"),
                        ),
                        ConfirmAction::DeleteBackup { name, .. } => (
                            "Delete Backup Snapshot?",
                            format!("Delete backup '{name}' from the backup index and disk? This cannot be undone."),
                        ),
                    };
                    ui.label(RichText::new(title).size(16.0).strong().color(pal.text));
                    ui.add_space(6.0);
                    ui.label(RichText::new(body).size(12.5).color(pal.muted));
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if secondary_button(ui, "Cancel", Vec2::new(110.0, 32.0), &pal).clicked() {
                            self.state.confirm_action = None;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_button(ui, "Confirm Delete", Vec2::new(135.0, 32.0), &pal)
                                .clicked()
                            {
                                match &action {
                                    ConfirmAction::DeleteInstallation { id, name } => {
                                        let _ = self.state.db.delete_installation(id);
                                        self.state.notify(format!("Deleted profile '{name}'"), false);
                                    }
                                    ConfirmAction::DeleteAccount { id, username } => {
                                        let _ = self.state.db.delete_account(id);
                                        self.state.notify(format!("Removed account '{username}'"), false);
                                    }
                                    ConfirmAction::DeleteSkin { id, name } => {
                                        if id != DEFAULT_SKIN_ID {
                                            let _ = self.state.db.purge_skin(id);
                                            self.state.notify(format!("Deleted skin '{name}'"), false);
                                        }
                                    }
                                    ConfirmAction::DeleteServer { id, name } => {
                                        let _ = self.state.db.delete_server(id);
                                        self.state.notify(format!("Removed server '{name}'"), false);
                                    }
                                    ConfirmAction::UninstallContent { path, name } => {
                                        let _ = uninstall_mod_file(Path::new(path));
                                        self.state.notify(format!("Uninstalled '{name}'"), false);
                                    }
                                    ConfirmAction::DeleteBackup {
                                        id,
                                        name,
                                        backup_path,
                                    } => {
                                        let p = Path::new(backup_path);
                                        let allowed_root = self.state.data_dir.join("backups");
                                        if let Err(e) = crate::security::remove_backup_file_if_confined(
                                            p,
                                            &allowed_root,
                                        ) {
                                            self.state.notify(
                                                format!("Blocked unsafe backup file deletion: {e}"),
                                                true,
                                            );
                                        } else if let Err(e) = self.state.db.delete_backup_entry(id)
                                        {
                                            self.state.notify(
                                                format!("Failed to delete backup record: {e}"),
                                                true,
                                            );
                                        } else {
                                            self.state.refresh_backup_entries();
                                            self.state
                                                .notify(format!("Deleted backup '{name}'"), false);
                                        }
                                    }
                                }
                                self.state.confirm_action = None;
                                self.state.refresh_all_db();
                            }
                        });
                    });
                });
        }

        // Toast Overlay
        if let Some((msg, is_err, _)) = &self.state.toast {
            egui::Area::new(egui::Id::new("hg_toast"))
                .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-20.0, -20.0))
                .order(egui::Order::Tooltip)
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(if *is_err {
                            Color32::from_rgb(76, 22, 28)
                        } else {
                            pal.card_elevated
                        })
                        .stroke(Stroke::new(
                            1.2_f32,
                            if *is_err { pal.danger } else { pal.accent },
                        ))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (icon_r, _) =
                                    ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                                paint_icon(
                                    ui.painter(),
                                    icon_r.center(),
                                    14.0,
                                    if *is_err {
                                        IconKind::Warning
                                    } else {
                                        IconKind::Check
                                    },
                                    if *is_err { pal.danger } else { pal.success },
                                );
                                ui.label(RichText::new(msg).color(pal.text).strong());
                            });
                        });
                });
        }

        // Brief Startup Splash Screen (only if explicitly active)
        if Instant::now() < self.state.splash_until {
            egui::Area::new(egui::Id::new("hg_splash"))
                .fixed_pos(Pos2::ZERO)
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    let screen = ctx.screen_rect();
                    ui.painter().rect_filled(screen, 0.0, pal.bg);
                    let logo_rect = Rect::from_center_size(
                        screen.center() - Vec2::new(0.0, 28.0),
                        Vec2::splat(88.0),
                    );
                    paint_hg_hex_logo(ui.painter(), logo_rect, &pal);
                    ui.painter().text(
                        screen.center() + Vec2::new(0.0, 34.0),
                        egui::Align2::CENTER_CENTER,
                        "HG-LAUNCHER  •  RUST EDITION",
                        egui::FontId::proportional(16.0),
                        pal.text,
                    );
                    ui.painter().text(
                        screen.center() + Vec2::new(0.0, 56.0),
                        egui::Align2::CENTER_CENTER,
                        "Initializing engine & hardware telemetry...",
                        egui::FontId::proportional(12.0),
                        pal.muted,
                    );
                });
            ctx.request_repaint();
        } else {
            let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
            if !minimized {
                let is_booting = self.state.launch_in_progress
                    || (self.state.game_running && !self.state.game_window_ready);
                let active_bg = self.state.download_progress.is_some()
                    || self.state.game_running
                    || self.state.toast.is_some()
                    || self.state.mod_loading
                    || self.state.skins_loading
                    || self.state.manifest_loading
                    || !self.state.startup_context_ready;
                ctx.request_repaint_after(if is_booting {
                    Duration::from_millis(100)
                } else if active_bg {
                    Duration::from_millis(200)
                } else {
                    Duration::from_secs(2)
                });
            }
        }

        // Automated UI verification tour (only when HG_UI_TOUR_DIR env var is set)
        if let Some(tour) = &mut self.ui_tour {
            // Save any screenshot event delivered this frame
            let shots: Vec<std::sync::Arc<egui::ColorImage>> = ctx.input(|i| {
                i.raw
                    .events
                    .iter()
                    .filter_map(|e| {
                        if let egui::Event::Screenshot { image, .. } = e {
                            Some(image.clone())
                        } else {
                            None
                        }
                    })
                    .collect()
            });
            if !shots.is_empty() && tour.phase == 1 {
                let names = [
                    "01-dashboard.png",
                    "02-game-library.png",
                    "03-versions.png",
                    "04-skin-studio.png",
                    "05-mod-marketplace.png",
                    "06-resource-packs.png",
                    "07-shader-packs.png",
                    "08-performance-center.png",
                    "09-compatibility.png",
                    "10-downloads.png",
                    "11-settings.png",
                    "12-about.png",
                    "13-collapsed-sidebar.png",
                ];
                if let Some(fname) = names.get(tour.step) {
                    let img = &shots[0];
                    let w = img.width() as u32;
                    let h = img.height() as u32;
                    let mut raw = Vec::with_capacity((w * h * 4) as usize);
                    for p in &img.pixels {
                        raw.extend_from_slice(&[p.r(), p.g(), p.b(), p.a()]);
                    }
                    if let Some(rgba) = image::RgbaImage::from_raw(w, h, raw) {
                        let _ = rgba.save(tour.out_dir.join(fname));
                    }
                }
                tour.step += 1;
                tour.phase = 0;
                tour.step_entered = Instant::now();
                match tour.step {
                    1 => self.state.active_tab = NavTab::Installations,
                    2 => self.state.active_tab = NavTab::Versions,
                    3 => self.state.active_tab = NavTab::Skins,
                    4 => self.state.active_tab = NavTab::ModrinthStore,
                    5 => self.state.active_tab = NavTab::ResourcePacks,
                    6 => self.state.active_tab = NavTab::ShaderPacks,
                    7 => self.state.active_tab = NavTab::Performance,
                    8 => self.state.active_tab = NavTab::Compatibility,
                    9 => self.state.active_tab = NavTab::Downloads,
                    10 => {
                        self.state.active_tab = NavTab::Settings;
                        self.state.settings_category = 1;
                    }
                    11 => {
                        self.state.active_tab = NavTab::Settings;
                        self.state.settings_category = 10;
                    }
                    12 => {
                        self.state.active_tab = NavTab::Home;
                        self.state.settings.sidebar_collapsed = true;
                        self.state.sidebar_width_anim = 68.0;
                    }
                    _ => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        return;
                    }
                }
            } else if tour.phase == 0 {
                // Allow async fetches (Mojang manifest / Modrinth) up to 2.2s on network screens, 0.35s on others
                let wait_ms = match tour.step {
                    2 => {
                        if !self.state.manifest.is_empty() {
                            400
                        } else {
                            2200
                        }
                    }
                    4 => {
                        if !self.state.mod_loading && self.state.mod_has_searched {
                            900
                        } else {
                            6000
                        }
                    }
                    5 => {
                        if !self.state.rp_hits.is_empty() && !self.state.rp_loading {
                            450
                        } else {
                            2200
                        }
                    }
                    6 => {
                        if !self.state.sh_hits.is_empty() && !self.state.sh_loading {
                            450
                        } else {
                            2200
                        }
                    }
                    _ => 350,
                };
                if tour.step_entered.elapsed() >= Duration::from_millis(wait_ms) {
                    tour.phase = 1;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
                }
            }
            ctx.request_repaint();
        }
    }
}
