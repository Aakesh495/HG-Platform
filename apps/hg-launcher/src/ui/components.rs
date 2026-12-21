use crate::ui::theme::{card_frame, pill_badge, HgPalette};
use egui::{Color32, Painter, Pos2, Rect, Response, RichText, Rounding, Stroke, Ui, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Dashboard,
    Library,
    Versions,
    Skins,
    Marketplace,
    ResourcePacks,
    ShaderPacks,
    Performance,
    Compatibility,
    Downloads,
    Settings,
    Play,
    Bell,
    Search,
    Check,
    Warning,
    Error,
    Info,
    Collapse,
    Expand,
    User,
    Folder,
    Spark,
}

/// Renders the official hexagonal HG vector logo directly on an egui Painter.
/// Always razor-sharp at any size (sidebar, collapsed badge, splash screen, About panel).
pub fn paint_hg_hex_logo(painter: &Painter, rect: Rect, pal: &HgPalette) {
    let cx = rect.center().x;
    let cy = rect.center().y;
    let r = rect.width().min(rect.height()) * 0.46;

    let hex_pts = |rad: f32| -> Vec<Pos2> {
        (0..6)
            .map(|i| {
                let ang = (-90.0_f32 + i as f32 * 60.0).to_radians();
                Pos2::new(cx + rad * ang.cos(), cy + rad * ang.sin())
            })
            .collect()
    };

    // Outer hex navy fill + electric blue stroke
    let outer = hex_pts(r);
    let stroke_w = (r * 0.11).max(1.8);
    painter.add(egui::Shape::convex_polygon(
        outer.clone(),
        Color32::from_rgb(12, 22, 40),
        Stroke::new(stroke_w, pal.accent),
    ));

    // Inner subtle geometric bevel ring
    if r > 14.0 {
        let inner = hex_pts(r * 0.87);
        painter.add(egui::Shape::closed_line(
            inner,
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(83, 165, 255, 70)),
        ));
    }

    // Normalized coordinate mapper from 128x128 logo space
    let s = (r * 2.0) / 112.0;
    let pt = |x: f32, y: f32| -> Pos2 { Pos2::new(cx + (x - 64.0) * s, cy + (y - 64.0) * s) };

    // Top speed diamond/chevron
    painter.add(egui::Shape::convex_polygon(
        vec![
            pt(64.0, 21.0),
            pt(74.0, 27.0),
            pt(64.0, 32.0),
            pt(54.0, 27.0),
        ],
        pal.accent_secondary,
        Stroke::NONE,
    ));

    // Interconnected H (crisp #F1F5FC)
    let h_col = Color32::from_rgb(241, 245, 252);
    painter.add(egui::Shape::convex_polygon(
        vec![
            pt(34.0, 43.0),
            pt(38.0, 39.0),
            pt(46.0, 39.0),
            pt(46.0, 89.0),
            pt(34.0, 89.0),
        ],
        h_col,
        Stroke::NONE,
    ));
    painter.rect_filled(
        Rect::from_min_max(pt(45.0, 59.0), pt(57.0, 69.0)),
        0.0,
        h_col,
    );
    painter.rect_filled(
        Rect::from_min_max(pt(55.0, 39.0), pt(64.0, 89.0)),
        0.0,
        h_col,
    );

    // Interconnected G (electric blue)
    let g_col = pal.accent_secondary;
    let g_bot = pal.accent;
    // Top bar
    painter.add(egui::Shape::convex_polygon(
        vec![
            pt(64.0, 39.0),
            pt(90.0, 39.0),
            pt(94.0, 43.0),
            pt(94.0, 51.0),
            pt(64.0, 51.0),
        ],
        g_col,
        Stroke::NONE,
    ));
    // Spine
    painter.rect_filled(
        Rect::from_min_max(pt(64.0, 39.0), pt(74.0, 89.0)),
        0.0,
        g_col,
    );
    // Bottom bar
    painter.add(egui::Shape::convex_polygon(
        vec![
            pt(64.0, 77.0),
            pt(94.0, 77.0),
            pt(94.0, 85.0),
            pt(90.0, 89.0),
            pt(64.0, 89.0),
        ],
        g_bot,
        Stroke::NONE,
    ));
    // Right stem + inward crossbar
    painter.rect_filled(
        Rect::from_min_max(pt(83.0, 60.0), pt(94.0, 85.0)),
        0.0,
        g_bot,
    );
    painter.rect_filled(
        Rect::from_min_max(pt(76.0, 60.0), pt(94.0, 68.0)),
        0.0,
        g_col,
    );
}

/// Crisp custom vector icons so navigation and buttons never rely on missing font glyphs.
pub fn paint_icon(painter: &Painter, center: Pos2, size: f32, kind: IconKind, color: Color32) {
    let r = size * 0.42;
    let stroke = Stroke::new((size * 0.11).clamp(1.3, 2.2), color);
    match kind {
        IconKind::Dashboard => {
            let g = r * 0.16;
            let q = r * 0.84;
            let tl = Rect::from_min_max(
                Pos2::new(center.x - q, center.y - q),
                Pos2::new(center.x - g, center.y - g),
            );
            let tr = Rect::from_min_max(
                Pos2::new(center.x + g, center.y - q),
                Pos2::new(center.x + q, center.y - g),
            );
            let bl = Rect::from_min_max(
                Pos2::new(center.x - q, center.y + g),
                Pos2::new(center.x - g, center.y + q),
            );
            let br = Rect::from_min_max(
                Pos2::new(center.x + g, center.y + g),
                Pos2::new(center.x + q, center.y + q),
            );
            for b in [tl, tr, bl, br] {
                painter.rect_stroke(b, 2.0, stroke);
            }
        }
        IconKind::Library => {
            let rect = Rect::from_center_size(center, Vec2::splat(r * 1.75));
            painter.rect_stroke(rect, 2.5, stroke);
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.5, center.y - r * 0.35),
                    Pos2::new(center.x + r * 0.5, center.y - r * 0.35),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.5, center.y + r * 0.15),
                    Pos2::new(center.x + r * 0.5, center.y + r * 0.15),
                ],
                stroke,
            );
        }
        IconKind::Versions => {
            painter.circle_stroke(
                Pos2::new(center.x - r * 0.45, center.y - r * 0.45),
                r * 0.25,
                stroke,
            );
            painter.circle_stroke(
                Pos2::new(center.x - r * 0.45, center.y + r * 0.45),
                r * 0.25,
                stroke,
            );
            painter.circle_stroke(Pos2::new(center.x + r * 0.5, center.y), r * 0.25, stroke);
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.45, center.y - r * 0.2),
                    Pos2::new(center.x - r * 0.45, center.y + r * 0.2),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.2, center.y - r * 0.35),
                    Pos2::new(center.x + r * 0.28, center.y - r * 0.1),
                ],
                stroke,
            );
        }
        IconKind::Skins => {
            painter.circle_stroke(Pos2::new(center.x, center.y - r * 0.38), r * 0.36, stroke);
            let body = Rect::from_center_size(
                Pos2::new(center.x, center.y + r * 0.42),
                Vec2::new(r * 1.15, r * 0.72),
            );
            painter.rect_stroke(body, 3.0, stroke);
        }
        IconKind::Marketplace => {
            let pts = vec![
                Pos2::new(center.x, center.y - r * 0.9),
                Pos2::new(center.x + r * 0.85, center.y - r * 0.4),
                Pos2::new(center.x + r * 0.85, center.y + r * 0.45),
                Pos2::new(center.x, center.y + r * 0.9),
                Pos2::new(center.x - r * 0.85, center.y + r * 0.45),
                Pos2::new(center.x - r * 0.85, center.y - r * 0.4),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
            painter.line_segment(
                [
                    Pos2::new(center.x, center.y),
                    Pos2::new(center.x, center.y + r * 0.9),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x, center.y),
                    Pos2::new(center.x + r * 0.85, center.y - r * 0.4),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x, center.y),
                    Pos2::new(center.x - r * 0.85, center.y - r * 0.4),
                ],
                stroke,
            );
        }
        IconKind::ResourcePacks => {
            let rect = Rect::from_center_size(center, Vec2::new(r * 1.75, r * 1.4));
            painter.rect_stroke(rect, 2.0, stroke);
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.65, center.y + r * 0.35),
                    Pos2::new(center.x - r * 0.1, center.y - r * 0.15),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.1, center.y - r * 0.15),
                    Pos2::new(center.x + r * 0.25, center.y + r * 0.2),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + r * 0.25, center.y + r * 0.2),
                    Pos2::new(center.x + r * 0.65, center.y - r * 0.25),
                ],
                stroke,
            );
        }
        IconKind::ShaderPacks | IconKind::Spark => {
            painter.circle_stroke(center, r * 0.45, stroke);
            for i in 0..4 {
                let a = (i as f32 * 45.0).to_radians();
                let dx = a.cos();
                let dy = a.sin();
                painter.line_segment(
                    [
                        Pos2::new(center.x + dx * r * 0.68, center.y + dy * r * 0.68),
                        Pos2::new(center.x + dx * r * 0.95, center.y + dy * r * 0.95),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [
                        Pos2::new(center.x - dx * r * 0.68, center.y - dy * r * 0.68),
                        Pos2::new(center.x - dx * r * 0.95, center.y - dy * r * 0.95),
                    ],
                    stroke,
                );
            }
        }
        IconKind::Performance => {
            let pts = vec![
                Pos2::new(center.x - r * 0.9, center.y + r * 0.25),
                Pos2::new(center.x - r * 0.35, center.y - r * 0.4),
                Pos2::new(center.x + r * 0.1, center.y + r * 0.15),
                Pos2::new(center.x + r * 0.85, center.y - r * 0.65),
            ];
            painter.add(egui::Shape::line(pts, stroke));
        }
        IconKind::Compatibility => {
            let pts = vec![
                Pos2::new(center.x, center.y - r * 0.9),
                Pos2::new(center.x + r * 0.78, center.y - r * 0.55),
                Pos2::new(center.x + r * 0.68, center.y + r * 0.35),
                Pos2::new(center.x, center.y + r * 0.92),
                Pos2::new(center.x - r * 0.68, center.y + r * 0.35),
                Pos2::new(center.x - r * 0.78, center.y - r * 0.55),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.3, center.y),
                    Pos2::new(center.x - r * 0.05, center.y + r * 0.28),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.05, center.y + r * 0.28),
                    Pos2::new(center.x + r * 0.38, center.y - r * 0.25),
                ],
                stroke,
            );
        }
        IconKind::Downloads => {
            painter.line_segment(
                [
                    Pos2::new(center.x, center.y - r * 0.8),
                    Pos2::new(center.x, center.y + r * 0.35),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.45, center.y - r * 0.05),
                    Pos2::new(center.x, center.y + r * 0.4),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + r * 0.45, center.y - r * 0.05),
                    Pos2::new(center.x, center.y + r * 0.4),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.75, center.y + r * 0.78),
                    Pos2::new(center.x + r * 0.75, center.y + r * 0.78),
                ],
                stroke,
            );
        }
        IconKind::Settings => {
            painter.circle_stroke(center, r * 0.42, stroke);
            for i in 0..6 {
                let a = (i as f32 * 60.0).to_radians();
                painter.line_segment(
                    [
                        Pos2::new(center.x + a.cos() * r * 0.55, center.y + a.sin() * r * 0.55),
                        Pos2::new(center.x + a.cos() * r * 0.88, center.y + a.sin() * r * 0.88),
                    ],
                    stroke,
                );
            }
        }
        IconKind::Play => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(center.x - r * 0.5, center.y - r * 0.75),
                    Pos2::new(center.x + r * 0.75, center.y),
                    Pos2::new(center.x - r * 0.5, center.y + r * 0.75),
                ],
                color,
                Stroke::NONE,
            ));
        }
        IconKind::Bell => {
            painter.add(egui::Shape::closed_line(
                vec![
                    Pos2::new(center.x, center.y - r * 0.8),
                    Pos2::new(center.x + r * 0.55, center.y - r * 0.3),
                    Pos2::new(center.x + r * 0.75, center.y + r * 0.45),
                    Pos2::new(center.x - r * 0.75, center.y + r * 0.45),
                    Pos2::new(center.x - r * 0.55, center.y - r * 0.3),
                ],
                stroke,
            ));
            painter.circle_filled(Pos2::new(center.x, center.y + r * 0.75), r * 0.16, color);
        }
        IconKind::Search => {
            let c = Pos2::new(center.x - r * 0.18, center.y - r * 0.18);
            painter.circle_stroke(c, r * 0.55, stroke);
            painter.line_segment(
                [
                    Pos2::new(c.x + r * 0.38, c.y + r * 0.38),
                    Pos2::new(center.x + r * 0.82, center.y + r * 0.82),
                ],
                stroke,
            );
        }
        IconKind::Check => {
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.65, center.y + r * 0.05),
                    Pos2::new(center.x - r * 0.15, center.y + r * 0.55),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.15, center.y + r * 0.55),
                    Pos2::new(center.x + r * 0.7, center.y - r * 0.45),
                ],
                stroke,
            );
        }
        IconKind::Warning => {
            painter.add(egui::Shape::closed_line(
                vec![
                    Pos2::new(center.x, center.y - r * 0.85),
                    Pos2::new(center.x + r * 0.85, center.y + r * 0.75),
                    Pos2::new(center.x - r * 0.85, center.y + r * 0.75),
                ],
                stroke,
            ));
        }
        IconKind::Error | IconKind::Info | IconKind::User => {
            painter.circle_stroke(center, r * 0.8, stroke);
        }
        IconKind::Collapse => {
            painter.line_segment(
                [
                    Pos2::new(center.x + r * 0.3, center.y - r * 0.55),
                    Pos2::new(center.x - r * 0.35, center.y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.35, center.y),
                    Pos2::new(center.x + r * 0.3, center.y + r * 0.55),
                ],
                stroke,
            );
        }
        IconKind::Expand => {
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.3, center.y - r * 0.55),
                    Pos2::new(center.x + r * 0.35, center.y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + r * 0.35, center.y),
                    Pos2::new(center.x - r * 0.3, center.y + r * 0.55),
                ],
                stroke,
            );
        }
        IconKind::Folder => {
            let rect = Rect::from_center_size(
                Pos2::new(center.x, center.y + r * 0.1),
                Vec2::new(r * 1.75, r * 1.2),
            );
            painter.rect_stroke(rect, 2.0, stroke);
        }
    }
}

pub fn primary_button(ui: &mut Ui, label: &str, min_size: Vec2, pal: &HgPalette) -> Response {
    let btn = egui::Button::new(
        RichText::new(label)
            .size(13.5)
            .strong()
            .color(Color32::WHITE),
    )
    .fill(pal.accent)
    .stroke(Stroke::new(1.0_f32, pal.accent_secondary))
    .rounding(Rounding::same(8.0))
    .min_size(min_size);
    ui.add(btn)
}

pub fn secondary_button(ui: &mut Ui, label: &str, min_size: Vec2, pal: &HgPalette) -> Response {
    let btn = egui::Button::new(RichText::new(label).size(13.0).strong().color(pal.text))
        .fill(pal.card_elevated)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .rounding(Rounding::same(8.0))
        .min_size(min_size);
    ui.add(btn)
}

pub fn danger_button(ui: &mut Ui, label: &str, min_size: Vec2, pal: &HgPalette) -> Response {
    let btn = egui::Button::new(
        RichText::new(label)
            .size(13.0)
            .strong()
            .color(Color32::WHITE),
    )
    .fill(Color32::from_rgb(153, 38, 44))
    .stroke(Stroke::new(1.0_f32, pal.danger))
    .rounding(Rounding::same(8.0))
    .min_size(min_size);
    ui.add(btn)
}

pub fn stat_card(
    ui: &mut Ui,
    label: &str,
    value: &str,
    sub: &str,
    accent: Color32,
    pal: &HgPalette,
) {
    card_frame(pal).show(ui, |ui| {
        ui.set_min_height(78.0);
        ui.horizontal(|ui| {
            let (dot_rect, _) = ui.allocate_exact_size(Vec2::new(4.0, 14.0), egui::Sense::hover());
            ui.painter().rect_filled(dot_rect, 2.0, accent);
            ui.label(RichText::new(label).size(11.5).strong().color(pal.muted));
        });
        ui.add_space(4.0);
        ui.label(RichText::new(value).size(20.0).strong().color(pal.text));
        ui.label(RichText::new(sub).size(11.0).color(pal.muted));
    });
}

pub fn skeleton_card(ui: &mut Ui, height: f32, pal: &HgPalette, reduced_motion: bool) {
    let t = if reduced_motion {
        0.5
    } else {
        (ui.input(|i| i.time) * 2.4).sin() as f32 * 0.5 + 0.5
    };
    let pulse = Color32::from_rgba_unmultiplied(
        pal.card_elevated.r(),
        pal.card_elevated.g(),
        pal.card_elevated.b(),
        (130.0 + t * 90.0) as u8,
    );
    card_frame(pal).show(ui, |ui| {
        ui.set_min_height(height);
        ui.horizontal(|ui| {
            let (r1, _) = ui.allocate_exact_size(Vec2::splat(44.0), egui::Sense::hover());
            ui.painter().rect_filled(r1, 8.0, pulse);
            ui.vertical(|ui| {
                let (r2, _) = ui.allocate_exact_size(Vec2::new(180.0, 14.0), egui::Sense::hover());
                ui.painter().rect_filled(r2, 4.0, pulse);
                ui.add_space(6.0);
                let (r3, _) = ui.allocate_exact_size(Vec2::new(280.0, 10.0), egui::Sense::hover());
                ui.painter().rect_filled(r3, 4.0, pulse);
            });
        });
    });
    if !reduced_motion {
        ui.ctx().request_repaint();
    }
}

pub fn empty_state_card(
    ui: &mut Ui,
    title: &str,
    description: &str,
    action_label: Option<&str>,
    pal: &HgPalette,
) -> bool {
    let mut clicked = false;
    card_frame(pal).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(16.0);
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(36.0), egui::Sense::hover());
            ui.painter()
                .circle_filled(icon_rect.center(), 18.0, pal.card_elevated);
            paint_icon(
                ui.painter(),
                icon_rect.center(),
                20.0,
                IconKind::Info,
                pal.accent_secondary,
            );
            ui.add_space(8.0);
            ui.label(RichText::new(title).size(15.5).strong().color(pal.text));
            ui.label(RichText::new(description).size(12.5).color(pal.muted));
            if let Some(lbl) = action_label {
                ui.add_space(10.0);
                if primary_button(ui, lbl, Vec2::new(150.0, 34.0), pal).clicked() {
                    clicked = true;
                }
            }
            ui.add_space(14.0);
        });
    });
    clicked
}

pub fn status_pill(ui: &mut Ui, label: &str, color: Color32, pal: &HgPalette) {
    pill_badge(
        ui,
        label,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 32),
        color,
    );
    let _ = pal;
}

/// Renders a consistent `MEASURED`, `ESTIMATED`, or `UNSUPPORTED` badge.
pub fn metric_badge(ui: &mut Ui, kind: hg_platform_core::MetricKind, pal: &HgPalette) {
    let color = match kind {
        hg_platform_core::MetricKind::Measured => pal.success,
        hg_platform_core::MetricKind::Estimated => pal.warning,
        hg_platform_core::MetricKind::Unsupported => pal.muted,
    };
    status_pill(ui, kind.badge_label(), color, pal);
}

/// Renders a compact loading card with an animated spinner.
pub fn loading_state_card(ui: &mut Ui, label: &str, pal: &HgPalette) {
    card_frame(pal).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.add_space(6.0);
            ui.label(RichText::new(label).size(13.0).color(pal.muted));
        });
    });
}

/// Renders a dismiss-free error banner with an optional retry action button.
/// Returns `true` when the retry button is clicked.
pub fn error_banner(
    ui: &mut Ui,
    message: &str,
    retry_label: Option<&str>,
    pal: &HgPalette,
) -> bool {
    let mut retried = false;
    card_frame(pal).show(ui, |ui| {
        ui.horizontal(|ui| {
            status_pill(ui, "ERROR", pal.danger, pal);
            ui.add_space(6.0);
            ui.label(RichText::new(message).size(12.5).color(pal.text));
            if let Some(lbl) = retry_label {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, lbl, Vec2::new(96.0, 26.0), pal).clicked() {
                        retried = true;
                    }
                });
            }
        });
    });
    retried
}
