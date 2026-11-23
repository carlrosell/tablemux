//! Colours, sizes and fonts (light theme).

use crate::sql::SqlColors;
use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

pub struct Theme {
    pub text: Color32,
    pub muted: Color32,
    pub null_text: Color32,
    pub accent: Color32,
    pub window_bg: Color32,
    pub sidebar_bg: Color32,
    pub toolbar_bg: Color32,
    pub header_bg: Color32,
    pub grid_line: Color32,
    pub grid_line_soft: Color32,
    pub stripe: Color32,
    pub selection: Color32,
    pub modified: Color32,
    pub added: Color32,
    pub deleted: Color32,
    pub error: Color32,
    pub success: Color32,
    pub data_font: f32,
    pub sql_font: f32,
    pub sidebar_font: f32,
    pub row_height: f32,
    pub striped: bool,
    pub sql: SqlColors,
}

pub const DATA_FONT_SIZE: f32 = 11.0;
pub const SQL_FONT_SIZE: f32 = 11.0;
pub const SIDEBAR_FONT_SIZE: f32 = 13.0;
pub const DATA_ROW_PADDING: f32 = 12.0;

impl Default for Theme {
    fn default() -> Self {
        Theme {
            text: Color32::from_rgb(0x24, 0x24, 0x26),
            muted: Color32::from_rgb(0x8A, 0x8A, 0x8E),
            null_text: Color32::from_rgb(0xB0, 0xB0, 0xB4),
            accent: Color32::from_rgb(0x1F, 0x6F, 0xEB),
            window_bg: Color32::WHITE,
            sidebar_bg: Color32::from_rgb(0xF1, 0xF1, 0xF3),
            toolbar_bg: Color32::from_rgb(0xE9, 0xE9, 0xEB),
            header_bg: Color32::from_rgb(0xF5, 0xF5, 0xF6),
            grid_line: Color32::from_rgb(0xDD, 0xDD, 0xE0),
            grid_line_soft: Color32::from_rgb(0xEC, 0xEC, 0xEE),
            stripe: Color32::from_rgb(0xF7, 0xF8, 0xFA),
            selection: Color32::from_rgb(0xCF, 0xE1, 0xFC),
            modified: Color32::from_rgb(0xFC, 0xEB, 0xA9),
            added: Color32::from_rgb(0xD5, 0xF1, 0xCF),
            deleted: Color32::from_rgb(0xF7, 0xCF, 0xCB),
            error: Color32::from_rgb(0xD0, 0x2B, 0x2B),
            success: Color32::from_rgb(0x2E, 0x9E, 0x45),
            data_font: DATA_FONT_SIZE + 1.0,
            sql_font: SQL_FONT_SIZE + 1.5,
            sidebar_font: SIDEBAR_FONT_SIZE,
            row_height: DATA_FONT_SIZE + DATA_ROW_PADDING,
            striped: true,
            sql: SqlColors {
                text: Color32::from_rgb(0x1E, 0x1E, 0x1E),
                keyword: Color32::from_rgb(0xAD, 0x1F, 0x8C),
                function: Color32::from_rgb(0x32, 0x6D, 0x74),
                string: Color32::from_rgb(0xC4, 0x1A, 0x16),
                number: Color32::from_rgb(0x1C, 0x00, 0xCF),
                comment: Color32::from_rgb(0x5D, 0x6C, 0x79),
                ident: Color32::from_rgb(0x0F, 0x68, 0xA0),
            },
        }
    }
}

/// Tag colour shown next to a connection's name.
pub fn tag_color(tag: crate::model::Tag) -> Color32 {
    use crate::model::Tag::*;
    match tag {
        None => Color32::from_rgb(0x9A, 0x9A, 0x9E),
        Local => Color32::from_rgb(0x6E, 0x72, 0x78),
        Development => Color32::from_rgb(0x2E, 0x9E, 0x45),
        Testing => Color32::from_rgb(0x1F, 0x6F, 0xEB),
        Staging => Color32::from_rgb(0xE0, 0x8A, 0x00),
        Production => Color32::from_rgb(0xD0, 0x2B, 0x2B),
    }
}

/// Status colours offered in the connection form.
pub const STATUS_COLORS: [[u8; 3]; 8] = [
    [0xF8, 0xF8, 0xF8],
    [0x68, 0x6B, 0x6F],
    [0xDA, 0xEB, 0xC2],
    [0xC9, 0xDD, 0xF6],
    [0xE5, 0xD4, 0xF3],
    [0xFB, 0xE3, 0xB4],
    [0xF6, 0xC9, 0xC4],
    [0xC8, 0xEE, 0xE8],
];

pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// Black or white text, whichever reads better on `bg`.
pub fn text_on(bg: Color32) -> Color32 {
    let l = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if l > 150.0 { Color32::from_rgb(0x24, 0x24, 0x26) } else { Color32::WHITE }
}

pub fn install(ctx: &egui::Context, theme: &Theme) {
    let mut fonts = FontDefinitions::default();
    // Use the system's own fonts when they're there; egui's built-in ones otherwise.
    let candidates_prop = ["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/Helvetica.ttc"];
    let candidates_mono = ["/System/Library/Fonts/SFNSMono.ttf", "/System/Library/Fonts/Menlo.ttc"];
    for (family, list, key) in [
        (FontFamily::Proportional, &candidates_prop, "system-ui"),
        (FontFamily::Monospace, &candidates_mono, "system-mono"),
    ] {
        if let Some(bytes) = list.iter().find_map(|p| std::fs::read(p).ok()) {
            fonts.font_data.insert(key.to_string(), Arc::new(FontData::from_owned(bytes)));
            fonts.families.entry(family).or_default().insert(0, key.to_string());
        }
    }
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::light();
    let v = &mut style.visuals;
    v.panel_fill = theme.window_bg;
    v.window_fill = theme.window_bg;
    v.extreme_bg_color = Color32::WHITE;
    v.faint_bg_color = theme.stripe;
    v.selection.bg_fill = theme.selection;
    v.selection.stroke = egui::Stroke::new(1.0_f32, theme.accent);
    v.hyperlink_color = theme.accent;
    v.widgets.noninteractive.fg_stroke.color = theme.text;
    v.widgets.inactive.fg_stroke.color = theme.text;
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0xFB, 0xFB, 0xFC);
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, Color32::from_rgb(0xD2, 0xD2, 0xD6));
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0xF0, 0xF0, 0xF2);
    v.window_corner_radius = egui::CornerRadius::same(10);
    v.window_shadow = egui::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(45) };
    v.popup_shadow = egui::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(35) };
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 4.0);
    style.spacing.interact_size.y = 24.0;
    use egui::{FontId, TextStyle};
    style.text_styles = [
        (TextStyle::Heading, FontId::proportional(18.0)),
        (TextStyle::Body, FontId::proportional(13.0)),
        (TextStyle::Button, FontId::proportional(13.0)),
        (TextStyle::Small, FontId::proportional(11.0)),
        (TextStyle::Monospace, FontId::monospace(theme.sql_font)),
    ]
    .into();
    ctx.set_style(style);
}
