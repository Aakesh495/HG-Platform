use crate::database::models::ThemePreset;
use egui::{Color32, Frame, Margin, RichText, Rounding, Stroke, Style, Ui, Visuals};

#[derive(Clone, Copy)]
pub struct HgPalette {
    pub bg: Color32,
    pub sidebar: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub card_elevated: Color32,
    pub border: Color32,
    pub border_subtle: Color32,
    pub accent: Color32,
    pub accent_secondary: Color32,
    pub accent_dim: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub success: Color32,
    pub danger: Color32,
    pub warning: Color32,
    pub info: Color32,
}

pub fn parse_hex_color(hex: &str) -> Option<Color32> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        Some(Color32::from_rgb(r, g, b))
    } else {
        None
    }
}

fn lighten_color(c: Color32, amt: f32) -> Color32 {
    let mix = |v: u8| -> u8 { (v as f32 + (255.0 - v as f32) * amt).clamp(0.0, 255.0) as u8 };
    Color32::from_rgb(mix(c.r()), mix(c.g()), mix(c.b()))
}

fn darken_color(c: Color32, factor: f32) -> Color32 {
    let scale = |v: u8| -> u8 { (v as f32 * factor).clamp(0.0, 255.0) as u8 };
    Color32::from_rgb(scale(c.r()), scale(c.g()), scale(c.b()))
}

pub fn palette_for(preset: ThemePreset) -> HgPalette {
    palette_for_with_accent(preset, "")
}

pub fn palette_for_with_accent(preset: ThemePreset, custom_accent_hex: &str) -> HgPalette {
    let (
        bg,
        sidebar,
        panel,
        card,
        card_elevated,
        border,
        mut accent,
        mut accent_secondary,
        mut accent_dim,
    ) = match preset {
        ThemePreset::ElectricNavy => (
            Color32::from_rgb(8, 13, 24),    // #080D18
            Color32::from_rgb(10, 18, 32),   // #0A1220
            Color32::from_rgb(13, 21, 37),   // #0D1525
            Color32::from_rgb(17, 29, 48),   // #111D30
            Color32::from_rgb(24, 39, 64),   // #182740
            Color32::from_rgb(36, 52, 77),   // #24344D
            Color32::from_rgb(38, 133, 255), // #2685FF
            Color32::from_rgb(83, 165, 255), // #53A5FF
            Color32::from_rgb(20, 56, 110),  // Deep electric tint
        ),
        ThemePreset::EmeraldObsidian => (
            Color32::from_rgb(8, 13, 24),
            Color32::from_rgb(10, 18, 32),
            Color32::from_rgb(13, 21, 37),
            Color32::from_rgb(17, 29, 48),
            Color32::from_rgb(24, 39, 64),
            Color32::from_rgb(36, 52, 77),
            Color32::from_rgb(53, 211, 153),
            Color32::from_rgb(110, 231, 183),
            Color32::from_rgb(15, 78, 59),
        ),
        ThemePreset::CyanHorizon => (
            Color32::from_rgb(8, 13, 24),
            Color32::from_rgb(10, 18, 32),
            Color32::from_rgb(13, 21, 37),
            Color32::from_rgb(17, 29, 48),
            Color32::from_rgb(24, 39, 64),
            Color32::from_rgb(36, 52, 77),
            Color32::from_rgb(34, 211, 238),
            Color32::from_rgb(103, 232, 249),
            Color32::from_rgb(21, 86, 108),
        ),
        ThemePreset::AmethystNight => (
            Color32::from_rgb(9, 10, 24),
            Color32::from_rgb(12, 14, 32),
            Color32::from_rgb(16, 19, 40),
            Color32::from_rgb(22, 26, 52),
            Color32::from_rgb(31, 36, 68),
            Color32::from_rgb(48, 52, 88),
            Color32::from_rgb(168, 85, 247),
            Color32::from_rgb(192, 132, 252),
            Color32::from_rgb(76, 32, 124),
        ),
        ThemePreset::CrimsonForge => (
            Color32::from_rgb(14, 10, 18),
            Color32::from_rgb(19, 13, 24),
            Color32::from_rgb(24, 17, 30),
            Color32::from_rgb(33, 22, 38),
            Color32::from_rgb(44, 30, 50),
            Color32::from_rgb(68, 42, 62),
            Color32::from_rgb(244, 63, 94),
            Color32::from_rgb(251, 113, 133),
            Color32::from_rgb(112, 24, 48),
        ),
    };

    if preset == ThemePreset::ElectricNavy {
        if let Some(custom) = parse_hex_color(custom_accent_hex) {
            if custom != accent {
                accent = custom;
                accent_secondary = lighten_color(custom, 0.32);
                accent_dim = darken_color(custom, 0.42);
            }
        }
    }

    HgPalette {
        bg,
        sidebar,
        panel,
        card,
        card_elevated,
        border,
        border_subtle: Color32::from_rgba_unmultiplied(border.r(), border.g(), border.b(), 140),
        accent,
        accent_secondary,
        accent_dim,
        text: Color32::from_rgb(241, 245, 252),   // #F1F5FC
        muted: Color32::from_rgb(145, 161, 184),  // #91A1B8
        success: Color32::from_rgb(53, 211, 153), // #35D399
        danger: Color32::from_rgb(248, 113, 113), // #F87171
        warning: Color32::from_rgb(251, 191, 36), // #FBBF24
        info: Color32::from_rgb(83, 165, 255),    // #53A5FF
    }
}

pub fn apply_hg_theme(ctx: &egui::Context, preset: ThemePreset, custom_accent_hex: &str) {
    let pal = palette_for_with_accent(preset, custom_accent_hex);
    let mut style: Style = (*ctx.style()).clone();
    let mut visuals = Visuals::dark();
    visuals.dark_mode = true;
    visuals.window_fill = pal.bg;
    visuals.panel_fill = pal.panel;
    visuals.extreme_bg_color = Color32::from_rgb(6, 10, 19);
    visuals.faint_bg_color = pal.card;
    visuals.code_bg_color = Color32::from_rgb(9, 15, 28);
    visuals.override_text_color = Some(pal.text);
    visuals.selection.bg_fill = pal.accent_dim;
    visuals.selection.stroke = Stroke::new(1.2_f32, pal.accent);

    visuals.widgets.noninteractive.bg_fill = pal.card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text);
    visuals.widgets.noninteractive.rounding = Rounding::same(8.0_f32);

    visuals.widgets.inactive.bg_fill = pal.card_elevated;
    visuals.widgets.inactive.weak_bg_fill = pal.card_elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text);
    visuals.widgets.inactive.rounding = Rounding::same(8.0_f32);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(30, 50, 82);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(30, 50, 82);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.2_f32, pal.accent_secondary);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.rounding = Rounding::same(8.0_f32);

    visuals.widgets.active.bg_fill = pal.accent_dim;
    visuals.widgets.active.weak_bg_fill = pal.accent_dim;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, pal.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.rounding = Rounding::same(8.0_f32);

    visuals.widgets.open.bg_fill = pal.card_elevated;
    visuals.widgets.open.bg_stroke = Stroke::new(1.2_f32, pal.accent);
    visuals.widgets.open.rounding = Rounding::same(8.0_f32);

    visuals.window_rounding = Rounding::same(12.0_f32);
    visuals.window_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.menu_rounding = Rounding::same(10.0_f32);
    visuals.popup_shadow = egui::Shadow {
        offset: egui::vec2(0.0, 8.0),
        blur: 18.0,
        spread: 0.0,
        color: Color32::from_rgba_unmultiplied(0, 0, 0, 130),
    };
    visuals.window_shadow = visuals.popup_shadow;

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(10.0_f32, 8.0_f32);
    style.spacing.button_padding = egui::vec2(14.0_f32, 7.0_f32);
    style.spacing.window_margin = Margin::same(16.0_f32);
    style.spacing.scroll.bar_width = 7.0;
    style.spacing.scroll.bar_inner_margin = 3.0;
    ctx.set_style(style);
}

pub fn card_frame(pal: &HgPalette) -> Frame {
    Frame::none()
        .fill(pal.card)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .rounding(Rounding::same(12.0_f32))
        .inner_margin(Margin::same(16.0_f32))
}

pub fn secondary_card_frame(pal: &HgPalette) -> Frame {
    Frame::none()
        .fill(pal.panel)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .rounding(Rounding::same(12.0_f32))
        .inner_margin(Margin::same(14.0_f32))
}

pub fn elevated_card_frame(pal: &HgPalette) -> Frame {
    Frame::none()
        .fill(pal.card_elevated)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .rounding(Rounding::same(10.0_f32))
        .inner_margin(Margin::same(12.0_f32))
}

pub fn pill_badge(ui: &mut Ui, label: &str, bg: Color32, fg: Color32) {
    Frame::none()
        .fill(bg)
        .rounding(Rounding::same(6.0_f32))
        .inner_margin(Margin::symmetric(8.0_f32, 3.0_f32))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(label).size(11.0).strong().color(fg)).extend());
        });
}

pub fn page_header(ui: &mut Ui, title: &str, subtitle: &str, pal: &HgPalette) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).size(22.0).strong().color(pal.text));
            if !subtitle.is_empty() {
                ui.label(RichText::new(subtitle).size(12.5).color(pal.muted));
            }
        });
    });
    ui.add_space(10.0);
}
