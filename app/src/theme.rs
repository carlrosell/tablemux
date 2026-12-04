//! Design system: palettes (dark and light), type, drawn icons and the small widgets
//! every screen shares, so the whole app looks like one piece.

use crate::sql::SqlColors;
use eframe::egui::{
    self, epaint, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect,
    Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use std::sync::Arc;

pub struct Theme {
    pub dark: bool,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub null_text: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub window_bg: Color32,
    pub sidebar_bg: Color32,
    pub toolbar_bg: Color32,
    pub header_bg: Color32,
    pub elevated: Color32,
    pub input_bg: Color32,
    pub hover: Color32,
    pub grid_line: Color32,
    pub grid_line_soft: Color32,
    pub stripe: Color32,
    pub selection: Color32,
    pub modified: Color32,
    pub added: Color32,
    pub deleted: Color32,
    pub error: Color32,
    pub error_soft: Color32,
    pub success: Color32,
    pub warning: Color32,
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

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl Theme {
    pub fn dark() -> Theme {
        Theme {
            dark: true,
            text: hex(0xE8EAF0),
            muted: hex(0x9AA1AF),
            faint: hex(0x646B79),
            null_text: hex(0x515866),
            accent: hex(0x2F7CF6),
            accent_hover: hex(0x3B86F7),
            accent_soft: hex(0x152338),
            on_accent: Color32::WHITE,
            window_bg: hex(0x121419),
            sidebar_bg: hex(0x0D0E12),
            toolbar_bg: hex(0x0D0E12),
            header_bg: hex(0x171A20),
            elevated: hex(0x1B1E25),
            input_bg: hex(0x0F1115),
            hover: Color32::from_white_alpha(10),
            grid_line: hex(0x252932),
            grid_line_soft: hex(0x1C1F26),
            stripe: hex(0x14161C),
            selection: hex(0x182B44),
            modified: hex(0x3A3220),
            added: hex(0x1B3527),
            deleted: hex(0x3D1E23),
            error: hex(0xF2646B),
            error_soft: hex(0x2C1619),
            success: hex(0x4CC38A),
            warning: hex(0xF0B24A),
            data_font: DATA_FONT_SIZE + 1.5,
            sql_font: SQL_FONT_SIZE + 1.5,
            sidebar_font: SIDEBAR_FONT_SIZE,
            row_height: DATA_FONT_SIZE + DATA_ROW_PADDING + 4.0,
            striped: true,
            sql: SqlColors {
                text: hex(0xD7DBE4),
                keyword: hex(0xFF8A7A),
                function: hex(0x62C7DA),
                string: hex(0x9FD48A),
                number: hex(0xF5A971),
                comment: hex(0x5E6574),
                ident: hex(0x82B8FF),
            },
        }
    }

    pub fn light() -> Theme {
        Theme {
            dark: false,
            text: hex(0x15171C),
            muted: hex(0x5D6472),
            faint: hex(0x9AA0AC),
            null_text: hex(0xB5BAC4),
            accent: hex(0x1F6FEB),
            accent_hover: hex(0x1A64D8),
            accent_soft: hex(0xEAF2FE),
            on_accent: Color32::WHITE,
            window_bg: hex(0xFFFFFF),
            sidebar_bg: hex(0xF6F7F9),
            toolbar_bg: hex(0xF6F7F9),
            header_bg: hex(0xFAFAFB),
            elevated: hex(0xFFFFFF),
            input_bg: hex(0xFFFFFF),
            hover: Color32::from_black_alpha(9),
            grid_line: hex(0xE3E5EA),
            grid_line_soft: hex(0xEFF0F3),
            stripe: hex(0xFAFBFC),
            selection: hex(0xDDEBFD),
            modified: hex(0xFFF3D1),
            added: hex(0xE1F5E8),
            deleted: hex(0xFCE6E7),
            error: hex(0xD43B4B),
            error_soft: hex(0xFDF0F1),
            success: hex(0x1E9B62),
            warning: hex(0xC9850E),
            data_font: DATA_FONT_SIZE + 1.5,
            sql_font: SQL_FONT_SIZE + 1.5,
            sidebar_font: SIDEBAR_FONT_SIZE,
            row_height: DATA_FONT_SIZE + DATA_ROW_PADDING + 4.0,
            striped: true,
            sql: SqlColors {
                text: hex(0x1F2329),
                keyword: hex(0xC4321F),
                function: hex(0x0E7490),
                string: hex(0x2F7D32),
                number: hex(0xC2410C),
                comment: hex(0x8A919E),
                ident: hex(0x1D4ED8),
            },
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Theme::dark()
    }
}

/// Tag color shown next to a connection's name.
pub fn tag_color(tag: crate::model::Tag) -> Color32 {
    use crate::model::Tag::*;
    match tag {
        None => hex(0x8A909C),
        Local => hex(0x8A93A6),
        Development => hex(0x3DBE7E),
        Testing => hex(0x4D9DFF),
        Staging => hex(0xF0A73A),
        Production => hex(0xF2555F),
    }
}

/// Status colors offered in the connection form.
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
    if l > 150.0 { hex(0x15171C) } else { Color32::WHITE }
}

/// `c` at `alpha` (0..=255) over nothing, premultiplied.
pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn install(ctx: &egui::Context, theme: &Theme) {
    let mut fonts = FontDefinitions::default();
    // The system's own fonts when they're there; egui's built-in ones fill any gaps.
    for (family, key) in [(FontFamily::Proportional, "system-ui"), (FontFamily::Monospace, "system-mono")] {
        if let Some(bytes) = system_font(family == FontFamily::Monospace) {
            fonts.font_data.insert(key.to_string(), Arc::new(FontData::from_owned(bytes)));
            fonts.families.entry(family).or_default().insert(0, key.to_string());
        }
    }
    ctx.set_fonts(fonts);
    apply_style(ctx, theme);
}

/// The system's interface (or monospace) font file.
#[cfg(target_os = "macos")]
fn system_font(mono: bool) -> Option<Vec<u8>> {
    let list: &[&str] = if mono {
        &["/System/Library/Fonts/SFNSMono.ttf", "/System/Library/Fonts/Menlo.ttc"]
    } else {
        &["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/Helvetica.ttc"]
    };
    list.iter().find_map(|p| std::fs::read(p).ok())
}

/// The desktop's default sans-serif (or monospace) font, as fontconfig picks it.
#[cfg(not(target_os = "macos"))]
fn system_font(mono: bool) -> Option<Vec<u8>> {
    let out = std::process::Command::new("fc-match").args(["--format=%{file}", if mono { "monospace" } else { "sans-serif" }]).output().ok()?;
    let path = String::from_utf8(out.stdout).ok()?;
    // egui reads TrueType and OpenType files only
    let ok = [".ttf", ".otf", ".ttc"].iter().any(|e| path.to_ascii_lowercase().ends_with(e));
    if ok { std::fs::read(path.trim()).ok() } else { None }
}

/// A shortcut label written the Mac way ("⌘⇧↩"), in this system's words ("Ctrl+Shift+Enter").
pub fn keys(s: &str) -> String {
    if cfg!(target_os = "macos") {
        return s.to_string();
    }
    s.replace("⌘ ", "⌘").replace('⌘', "Ctrl+").replace('⇧', "Shift+").replace('↩', "Enter")
}

pub fn apply_style(ctx: &egui::Context, theme: &Theme) {
    let mut style = (*ctx.style()).clone();
    style.visuals = if theme.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let v = &mut style.visuals;
    let r6 = CornerRadius::same(6);
    v.panel_fill = theme.window_bg;
    v.window_fill = theme.elevated;
    v.window_stroke = Stroke::new(1.0_f32, theme.grid_line);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow = epaint::Shadow { offset: [0, 18], blur: 48, spread: 0, color: Color32::from_black_alpha(if theme.dark { 150 } else { 50 }) };
    v.popup_shadow = epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(if theme.dark { 120 } else { 36 }) };
    v.extreme_bg_color = theme.input_bg;
    v.faint_bg_color = theme.stripe;
    v.code_bg_color = theme.header_bg;
    v.hyperlink_color = theme.accent;
    v.selection.bg_fill = theme.selection;
    v.selection.stroke = Stroke::new(1.0_f32, theme.accent);
    v.text_cursor.stroke = Stroke::new(2.0_f32, theme.accent);
    v.striped = true;
    v.collapsing_header_frame = false;
    v.button_frame = true;
    v.indent_has_left_vline = false;

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = theme.window_bg;
    w.noninteractive.weak_bg_fill = theme.window_bg;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, theme.grid_line);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, theme.text);
    w.noninteractive.corner_radius = r6;

    w.inactive.bg_fill = theme.input_bg;
    w.inactive.weak_bg_fill = theme.elevated;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, theme.grid_line);
    w.inactive.fg_stroke = Stroke::new(1.0_f32, theme.text);
    w.inactive.corner_radius = r6;
    w.inactive.expansion = 0.0;

    let hover_fill = if theme.dark { hex(0x23262E) } else { hex(0xF1F2F5) };
    w.hovered.bg_fill = theme.input_bg;
    w.hovered.weak_bg_fill = hover_fill;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, if theme.dark { hex(0x363B46) } else { hex(0xCDD0D8) });
    w.hovered.fg_stroke = Stroke::new(1.0_f32, theme.text);
    w.hovered.corner_radius = r6;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = theme.input_bg;
    w.active.weak_bg_fill = if theme.dark { hex(0x2A2E37) } else { hex(0xE8EAEE) };
    w.active.bg_stroke = Stroke::new(1.0_f32, theme.accent);
    w.active.fg_stroke = Stroke::new(1.0_f32, theme.text);
    w.active.corner_radius = r6;
    w.active.expansion = 0.0;

    w.open.weak_bg_fill = hover_fill;
    w.open.bg_fill = theme.input_bg;
    w.open.bg_stroke = Stroke::new(1.0_f32, theme.accent);
    w.open.fg_stroke = Stroke::new(1.0_f32, theme.text);
    w.open.corner_radius = r6;

    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(11.0, 5.0);
    style.spacing.interact_size = egui::vec2(28.0, 28.0);
    style.spacing.menu_margin = egui::Margin::same(6);
    style.spacing.window_margin = egui::Margin::same(20);
    style.spacing.combo_height = 320.0;
    style.spacing.scroll = egui::style::ScrollStyle::floating();
    style.interaction.selectable_labels = false;
    use egui::TextStyle;
    style.text_styles = [
        (TextStyle::Heading, FontId::proportional(20.0)),
        (TextStyle::Body, FontId::proportional(13.0)),
        (TextStyle::Button, FontId::proportional(13.0)),
        (TextStyle::Small, FontId::proportional(11.0)),
        (TextStyle::Monospace, FontId::monospace(theme.sql_font)),
    ]
    .into();
    ctx.set_style(style);
}

// ===================================================================== icons

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Import,
    PanelLeft,
    PanelRight,
    PanelBottom,
    Table,
    View,
    Function,
    Sequence,
    Refresh,
    Plus,
    Minus,
    Database,
    Back,
    Search,
    Play,
    Stop,
    Filter,
    Export,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    Close,
    Code,
    Sun,
    Moon,
    Check,
    Key,
    Link,
    More,
    ArrowRight,
    /// A pulse line, for server activity.
    Activity,
}

/// Line icons drawn with the painter, so they never depend on a font having a symbol.
pub fn paint_icon(p: &egui::Painter, r: Rect, icon: Icon, color: Color32) {
    let st = Stroke::new(1.4_f32, color);
    let c = r.center();
    let s = r.width().min(r.height());
    let rr = CornerRadius::same(2);
    let line = |a: Pos2, b: Pos2| {
        p.line_segment([a, b], st);
    };
    let pt = |x: f32, y: f32| egui::pos2(c.x + x * s, c.y + y * s);
    match icon {
        Icon::PanelLeft | Icon::PanelRight | Icon::PanelBottom => {
            let b = Rect::from_center_size(c, egui::vec2(s * 1.05, s * 0.85));
            p.rect_stroke(b, CornerRadius::same(3), st, StrokeKind::Middle);
            match icon {
                Icon::PanelLeft => p.vline(b.left() + b.width() * 0.36, b.y_range(), st),
                Icon::PanelRight => p.vline(b.right() - b.width() * 0.36, b.y_range(), st),
                _ => p.hline(b.x_range(), b.bottom() - b.height() * 0.36, st),
            };
        }
        Icon::Table => {
            let b = Rect::from_center_size(c, egui::vec2(s, s * 0.84));
            p.rect_stroke(b, rr, st, StrokeKind::Middle);
            let h = b.height() / 3.0;
            p.hline(b.x_range(), b.top() + h, st);
            p.hline(b.x_range(), b.top() + 2.0 * h, Stroke::new(1.0_f32, color));
            p.vline(b.center().x, egui::Rangef::new(b.top() + h, b.bottom()), Stroke::new(1.0_f32, color));
        }
        Icon::View => {
            // an eye
            let w = s * 0.55;
            let pts: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let t = i as f32 / 24.0 * std::f32::consts::TAU;
                    egui::pos2(c.x + w * t.cos(), c.y + w * 0.55 * t.sin() * (1.0 - 0.25 * t.cos().abs()))
                })
                .collect();
            p.add(egui::Shape::closed_line(pts, st));
            p.circle_stroke(c, s * 0.16, st);
        }
        Icon::Function => {
            p.text(c, Align2::CENTER_CENTER, "ƒ", FontId::proportional(s * 1.15), color);
        }
        Icon::Sequence => {
            p.text(c, Align2::CENTER_CENTER, "#", FontId::monospace(s * 1.0), color);
        }
        Icon::Refresh => {
            // an open circle running clockwise from the upper right round to the top,
            // with a small arrowhead at the top pointing into the gap
            let rad = s * 0.34;
            let (a0, a1) = (-35.0_f32.to_radians(), 262.0_f32.to_radians());
            let n = 28;
            let pts: Vec<Pos2> = (0..=n)
                .map(|i| {
                    let a = a0 + (a1 - a0) * i as f32 / n as f32;
                    egui::pos2(c.x + rad * a.cos(), c.y + rad * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, st));
            let end = egui::pos2(c.x + rad * a1.cos(), c.y + rad * a1.sin());
            let t = egui::vec2(-a1.sin(), a1.cos()); // direction of travel
            let nrm = egui::vec2(a1.cos(), a1.sin());
            let h = s * 0.2;
            p.add(egui::Shape::convex_polygon(
                vec![end + t * h * 0.8, end - t * h * 0.35 + nrm * h * 0.7, end - t * h * 0.35 - nrm * h * 0.7],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Plus => {
            line(pt(-0.36, 0.0), pt(0.36, 0.0));
            line(pt(0.0, -0.36), pt(0.0, 0.36));
        }
        Icon::Minus => line(pt(-0.36, 0.0), pt(0.36, 0.0)),
        Icon::Database => {
            let w = s * 0.36;
            let top = c.y - s * 0.32;
            let bot = c.y + s * 0.32;
            let ell = |y: f32, full: bool| {
                let n = 18;
                let pts: Vec<Pos2> = (0..=n)
                    .map(|i| {
                        let t = if full { i as f32 / n as f32 * std::f32::consts::TAU } else { i as f32 / n as f32 * std::f32::consts::PI };
                        egui::pos2(c.x + w * t.cos(), y + s * 0.11 * t.sin())
                    })
                    .collect();
                if full {
                    p.add(egui::Shape::closed_line(pts, st));
                } else {
                    p.add(egui::Shape::line(pts, st));
                }
            };
            ell(top, true);
            ell(c.y, false);
            ell(bot, false);
            line(egui::pos2(c.x - w, top), egui::pos2(c.x - w, bot));
            line(egui::pos2(c.x + w, top), egui::pos2(c.x + w, bot));
        }
        Icon::Back | Icon::ChevronLeft => {
            line(pt(0.12, -0.3), pt(-0.15, 0.0));
            line(pt(-0.15, 0.0), pt(0.12, 0.3));
        }
        Icon::ChevronRight => {
            line(pt(-0.12, -0.3), pt(0.15, 0.0));
            line(pt(0.15, 0.0), pt(-0.12, 0.3));
        }
        Icon::Activity => {
            let pts = [pt(-0.42, 0.04), pt(-0.18, 0.04), pt(-0.06, -0.3), pt(0.1, 0.34), pt(0.22, 0.04), pt(0.42, 0.04)];
            p.add(egui::Shape::line(pts.to_vec(), st));
        }
        Icon::ArrowRight => {
            line(pt(-0.3, 0.0), pt(0.28, 0.0));
            line(pt(0.06, -0.22), pt(0.28, 0.0));
            line(pt(0.28, 0.0), pt(0.06, 0.22));
        }
        Icon::ChevronDown => {
            line(pt(-0.28, -0.12), pt(0.0, 0.15));
            line(pt(0.0, 0.15), pt(0.28, -0.12));
        }
        Icon::Search => {
            p.circle_stroke(pt(-0.08, -0.08), s * 0.27, st);
            line(pt(0.12, 0.12), pt(0.36, 0.36));
        }
        Icon::Play => {
            p.add(egui::Shape::convex_polygon(vec![pt(-0.25, -0.34), pt(0.36, 0.0), pt(-0.25, 0.34)], color, Stroke::NONE));
        }
        Icon::Stop => {
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(s * 0.56)), CornerRadius::same(2), color);
        }
        Icon::Filter => {
            line(pt(-0.38, -0.26), pt(0.38, -0.26));
            line(pt(-0.24, 0.0), pt(0.24, 0.0));
            line(pt(-0.1, 0.26), pt(0.1, 0.26));
        }
        Icon::Import => {
            line(pt(0.0, -0.36), pt(0.0, 0.14));
            line(pt(-0.18, -0.04), pt(0.0, 0.14));
            line(pt(0.18, -0.04), pt(0.0, 0.14));
            p.add(egui::Shape::line(vec![pt(-0.34, 0.0), pt(-0.34, 0.36), pt(0.34, 0.36), pt(0.34, 0.0)], st));
        }
        Icon::Export => {
            line(pt(0.0, -0.36), pt(0.0, 0.14));
            line(pt(-0.18, -0.18), pt(0.0, -0.36));
            line(pt(0.18, -0.18), pt(0.0, -0.36));
            p.add(egui::Shape::line(vec![pt(-0.34, 0.0), pt(-0.34, 0.36), pt(0.34, 0.36), pt(0.34, 0.0)], st));
        }
        Icon::Close => {
            line(pt(-0.26, -0.26), pt(0.26, 0.26));
            line(pt(0.26, -0.26), pt(-0.26, 0.26));
        }
        Icon::Code => {
            line(pt(-0.14, -0.3), pt(-0.4, 0.0));
            line(pt(-0.4, 0.0), pt(-0.14, 0.3));
            line(pt(0.14, -0.3), pt(0.4, 0.0));
            line(pt(0.4, 0.0), pt(0.14, 0.3));
        }
        Icon::Sun => {
            p.circle_stroke(c, s * 0.18, st);
            for i in 0..8 {
                let a = i as f32 / 8.0 * std::f32::consts::TAU;
                let d = egui::vec2(a.cos(), a.sin());
                line(c + d * s * 0.3, c + d * s * 0.42);
            }
        }
        Icon::Moon => {
            let rad = s * 0.36;
            let at = |a: f32| egui::pos2(c.x + rad * a.cos(), c.y + rad * a.sin());
            let pts: Vec<Pos2> = (0..=24).map(|i| at(1.0 + i as f32 / 24.0 * 4.28)).collect();
            p.add(egui::Shape::line(pts, st));
            p.add(epaint::QuadraticBezierShape::from_points_stroke(
                [at(5.28), c + egui::vec2(-rad * 0.05, 0.0), at(1.0)],
                false,
                Color32::TRANSPARENT,
                st,
            ));
        }
        Icon::Check => {
            line(pt(-0.3, 0.02), pt(-0.08, 0.24));
            line(pt(-0.08, 0.24), pt(0.32, -0.22));
        }
        Icon::Key => {
            p.circle_stroke(pt(-0.18, -0.12), s * 0.17, st);
            line(pt(-0.06, 0.0), pt(0.34, 0.36));
            line(pt(0.2, 0.22), pt(0.3, 0.12));
        }
        Icon::More => {
            for dx in [-0.3, 0.0, 0.3] {
                p.circle_filled(pt(dx, 0.0), s * 0.075, color);
            }
        }
        Icon::Link => {
            p.circle_stroke(pt(-0.15, 0.0), s * 0.2, st);
            p.circle_stroke(pt(0.15, 0.0), s * 0.2, st);
        }
    }
}

/// A square, borderless button with an icon (toolbar style).
pub fn icon_button(ui: &mut Ui, theme: &Theme, icon: Icon, tip: &str) -> Response {
    icon_button_sized(ui, theme, icon, tip, 30.0, false)
}

pub fn icon_button_sized(ui: &mut Ui, theme: &Theme, icon: Icon, tip: &str, size: f32, on: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), Sense::click());
    let enabled = ui.is_enabled();
    if on {
        ui.painter().rect_filled(rect, CornerRadius::same(7), theme.accent_soft);
    } else if resp.hovered() && enabled {
        ui.painter().rect_filled(rect, CornerRadius::same(7), theme.hover);
    }
    let color = if !enabled {
        theme.null_text
    } else if on {
        theme.accent
    } else if resp.hovered() {
        theme.text
    } else {
        theme.muted
    };
    paint_icon(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(size * 0.5)), icon, color);
    if tip.is_empty() { resp } else { resp.on_hover_text(keys(tip)) }
}

pub fn icon_toggle(ui: &mut Ui, theme: &Theme, on: &mut bool, icon: Icon, tip: &str) {
    if icon_button_sized(ui, theme, icon, tip, 30.0, *on).clicked() {
        *on = !*on;
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// A button with an optional leading icon and an optional faint keyboard hint.
pub fn button(ui: &mut Ui, theme: &Theme, kind: Kind, icon: Option<Icon>, text: &str, hint: Option<&str>) -> Response {
    let font = FontId::proportional(13.0);
    let enabled = ui.is_enabled();
    let (fg, bg, bg_hover, border) = match kind {
        Kind::Primary => (theme.on_accent, theme.accent, theme.accent_hover, Color32::TRANSPARENT),
        Kind::Danger => (Color32::WHITE, theme.error, theme.error.gamma_multiply(1.1), Color32::TRANSPARENT),
        Kind::Secondary => (theme.text, theme.elevated, if theme.dark { hex(0x24272F) } else { hex(0xF3F4F6) }, theme.grid_line),
        Kind::Ghost => (theme.muted, Color32::TRANSPARENT, theme.hover, Color32::TRANSPARENT),
    };
    let galley = ui.painter().layout_no_wrap(text.to_string(), font.clone(), fg);
    let hint_g = hint.map(|h| {
        ui.painter().layout_no_wrap(
            keys(h),
            FontId::proportional(11.5),
            if kind == Kind::Primary { alpha(Color32::WHITE, 170) } else { theme.faint },
        )
    });
    let icon_w = if icon.is_some() { 20.0 } else { 0.0 };
    let pad = if text.is_empty() { 7.0 } else { 12.0 };
    let w = pad * 2.0 + icon_w + galley.size().x + hint_g.as_ref().map(|g| g.size().x + 8.0).unwrap_or(0.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 28.0), Sense::click());
    let hovered = resp.hovered() && enabled;
    let fill = if hovered { bg_hover } else { bg };
    let p = ui.painter();
    // a disabled ui already paints at half strength, so the colors stay as they are
    p.rect_filled(rect, CornerRadius::same(7), fill);
    if border != Color32::TRANSPARENT {
        p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.0_f32, border), StrokeKind::Inside);
    }
    let filled = matches!(kind, Kind::Primary | Kind::Danger);
    let fg = if !enabled && !filled {
        theme.faint
    } else if kind == Kind::Ghost && hovered {
        theme.text
    } else {
        fg
    };
    let mut x = rect.left() + pad;
    if let Some(ic) = icon {
        paint_icon(p, Rect::from_center_size(egui::pos2(x + 7.0, rect.center().y), Vec2::splat(13.0)), ic, fg);
        x += icon_w;
    }
    p.galley(egui::pos2(x, rect.center().y - galley.size().y / 2.0), galley.clone(), fg);
    if let Some(g) = hint_g {
        p.galley(egui::pos2(x + galley.size().x + 8.0, rect.center().y - g.size().y / 2.0), g, fg);
    }
    resp
}

/// A segmented control; returns true when the choice changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, theme: &Theme, value: &mut T, options: &[(T, &str)]) -> bool {
    segmented_width(ui, theme, value, options, None)
}

/// A segmented control, optionally stretched to `width` with equal segments.
pub fn segmented_width<T: PartialEq + Copy>(ui: &mut Ui, theme: &Theme, value: &mut T, options: &[(T, &str)], width: Option<f32>) -> bool {
    let font = FontId::proportional(12.5);
    let inset = 3.0;
    let gap = 2.0;
    let natural: Vec<f32> = options
        .iter()
        .map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), font.clone(), theme.text).size().x + 26.0)
        .collect();
    let n = options.len().max(1) as f32;
    let widths: Vec<f32> = match width {
        Some(w) => vec![((w - inset * 2.0 - gap * (n - 1.0)) / n).max(40.0); options.len()],
        None => natural,
    };
    let total = widths.iter().sum::<f32>() + inset * 2.0 + gap * (n - 1.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(total, 30.0), Sense::hover());
    // the track: a quiet recessed strip
    // dark mode: a sunken strip darker than the sidebar, with a faint edge
    let track = if theme.dark { hex(0x060709) } else { Color32::from_black_alpha(10) };
    ui.painter().rect_filled(rect, CornerRadius::same(9), track);
    if theme.dark {
        ui.painter().rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0_f32, Color32::from_white_alpha(6)), StrokeKind::Inside);
    }
    let mut x = rect.left() + inset;
    let mut changed = false;
    for ((v, label), w) in options.iter().zip(widths) {
        let r = Rect::from_min_size(egui::pos2(x, rect.top() + inset), egui::vec2(w, rect.height() - inset * 2.0));
        let resp = ui.interact(r, ui.id().with(("seg", label)), Sense::click());
        let selected = *value == *v;
        if selected {
            // a raised pill: solid fill, faint edge and a soft shadow underneath
            let fill = if theme.dark { hex(0x2B2F38) } else { Color32::WHITE };
            ui.painter().rect_filled(r.translate(egui::vec2(0.0, 1.0)), CornerRadius::same(7), Color32::from_black_alpha(if theme.dark { 70 } else { 18 }));
            ui.painter().rect_filled(r, CornerRadius::same(7), fill);
            ui.painter().rect_stroke(
                r,
                CornerRadius::same(7),
                Stroke::new(1.0_f32, if theme.dark { Color32::from_white_alpha(14) } else { Color32::from_black_alpha(16) }),
                StrokeKind::Inside,
            );
        }
        let text_color = if selected {
            theme.text
        } else if resp.hovered() {
            theme.text.gamma_multiply(0.85)
        } else {
            theme.muted
        };
        ui.painter().text(r.center(), Align2::CENTER_CENTER, *label, font.clone(), text_color);
        if resp.hovered() && !selected {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() && !selected {
            *value = *v;
            changed = true;
        }
        x += w + gap;
    }
    changed
}

/// A small rounded label, e.g. a tag or a count.
pub fn chip(p: &egui::Painter, left_center: Pos2, text: &str, fg: Color32, bg: Color32, size: f32) -> Rect {
    let g = p.layout_no_wrap(text.to_string(), FontId::proportional(size), fg);
    let r = Rect::from_min_size(
        egui::pos2(left_center.x, left_center.y - (g.size().y + 4.0) / 2.0),
        egui::vec2(g.size().x + 12.0, g.size().y + 4.0),
    );
    p.rect_filled(r, CornerRadius::same(((r.height() / 2.0) as u8).max(1)), bg);
    p.galley(egui::pos2(r.left() + 6.0, r.top() + 2.0), g, fg);
    r
}

/// Uppercase, spaced-out label for sections.
pub fn section_label(text: &str, theme: &Theme) -> RichText {
    RichText::new(text.to_uppercase()).size(10.5).strong().color(theme.faint).extra_letter_spacing(0.8)
}

/// A text field with a search icon inside it.
pub fn search_field(ui: &mut Ui, theme: &Theme, text: &mut String, hint: &str, width: f32) -> Response {
    let resp = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(RichText::new(hint).color(theme.faint))
            .desired_width(width)
            .margin(egui::Margin { left: 28, right: 8, top: 6, bottom: 6 }),
    );
    // the response covers the text area inside the margin, so the icon sits in the left margin
    let r = Rect::from_center_size(egui::pos2(resp.rect.left() - 13.0, resp.rect.center().y), Vec2::splat(13.0));
    paint_icon(ui.painter(), r, Icon::Search, theme.faint);
    resp
}

/// One line of text that ends in "…" instead of running past `max_w`.
pub fn text_trunc(p: &egui::Painter, pos: Pos2, anchor: Align2, text: impl Into<String>, font: FontId, color: Color32, max_w: f32) -> Rect {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(1.0));
    let g = p.layout_job(job);
    let r = anchor.anchor_size(pos, g.size());
    p.galley(r.min, g, color);
    r
}

/// Make a layout job a single line that ends in "…" past `max_w`.
pub fn truncate(mut job: egui::text::LayoutJob, max_w: f32) -> egui::text::LayoutJob {
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(1.0));
    job
}

/// Error box with a red edge.
pub fn error_box(ui: &mut Ui, theme: &Theme, text: &str) {
    egui::Frame::new()
        .fill(theme.error_soft)
        .stroke(Stroke::new(1.0_f32, alpha(theme.error, 90)))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(theme.error).size(12.5));
        });
}
