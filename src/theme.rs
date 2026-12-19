use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};

pub const BG: Color32 = Color32::from_rgb(0xF4, 0xF6, 0xF9);
pub const SURFACE: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
pub const HOVER: Color32 = Color32::from_rgb(0xF2, 0xF6, 0xFD);
pub const SUNKEN: Color32 = Color32::from_rgb(0xF8, 0xF9, 0xFB);
pub const BORDER: Color32 = Color32::from_rgb(0xE3, 0xE7, 0xEE);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0xC9, 0xD0, 0xDA);
pub const TEXT: Color32 = Color32::from_rgb(0x1B, 0x21, 0x2B);
pub const MUTED: Color32 = Color32::from_rgb(0x5D, 0x68, 0x75);
pub const FAINT: Color32 = Color32::from_rgb(0x62, 0x6D, 0x7B);

pub const PRIMARY: Color32 = Color32::from_rgb(0x2F, 0x6F, 0xED);
pub const PRIMARY_DEEP: Color32 = Color32::from_rgb(0x1F, 0x55, 0xC4);
pub const PRIMARY_SOFT: Color32 = Color32::from_rgb(0xE9, 0xF1, 0xFE);

pub const SUCCESS: Color32 = Color32::from_rgb(0x14, 0x7A, 0x3C);
pub const SUCCESS_SOFT: Color32 = Color32::from_rgb(0xE8, 0xF7, 0xEE);
pub const WARN: Color32 = Color32::from_rgb(0x92, 0x55, 0x05);
pub const WARN_SOFT: Color32 = Color32::from_rgb(0xFF, 0xF5, 0xE2);
pub const DANGER: Color32 = Color32::from_rgb(0xC2, 0x2B, 0x2B);
pub const DANGER_SOFT: Color32 = Color32::from_rgb(0xFD, 0xEC, 0xEC);

pub const DIFF_ADD_BG: Color32 = Color32::from_rgb(0xEA, 0xF7, 0xEE);
pub const DIFF_ADD_FG: Color32 = Color32::from_rgb(0x11, 0x6A, 0x35);
pub const DIFF_DEL_BG: Color32 = Color32::from_rgb(0xFD, 0xEE, 0xEE);
pub const DIFF_DEL_FG: Color32 = Color32::from_rgb(0xA3, 0x26, 0x26);
// 与 PRIMARY 同值但语义独立；用深色以保证在 PRIMARY_SOFT 上可读（复审 R-F3）
pub const DIFF_HUNK: Color32 = Color32::from_rgb(0x1F, 0x55, 0xC4);

pub fn setup_fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    defs.font_data.insert(
        "ui".into(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!("../assets/ui-cn.ttf"))),
    );
    defs.font_data.insert(
        "mono".into(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!("../assets/mono.ttf"))),
    );
    defs.families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "ui".into());
    let mono = defs.families.entry(FontFamily::Monospace).or_default();
    mono.insert(0, "mono".into());
    mono.insert(1, "ui".into());
    ctx.set_fonts(defs);
}

pub fn setup_style(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Light);
    let mut v = egui::Visuals::light();
    v.panel_fill = BG;
    v.window_fill = SURFACE;
    v.extreme_bg_color = Color32::from_rgb(0xF2, 0xF4, 0xF7);
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(14);
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = PRIMARY_SOFT;
    v.selection.stroke = Stroke::new(1.0, PRIMARY);
    v.hyperlink_color = PRIMARY;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(8);
    }
    v.widgets.inactive.weak_bg_fill = SURFACE;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.hovered.weak_bg_fill = HOVER;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    v.widgets.active.weak_bg_fill = PRIMARY_SOFT;
    v.widgets.active.bg_stroke = Stroke::new(1.0, PRIMARY);
    ctx.set_visuals(v);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 7.0);
        style.spacing.interact_size.y = 26.0;
        style.text_styles = [
            (TextStyle::Heading, FontId::new(19.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace)),
        ]
        .into();
    });
}
