//! Design system: the dark and light palettes, type sizes, and how they reach GPUI Kit's
//! components, so the whole app looks like one piece.

use gpui_kit::component::theme::{Theme as KitTheme, ThemeMode};
use gpui_kit::{px, rgb as gpui_rgb, rgba, App, Hsla, Rgba, Window};

#[derive(Clone)]
pub struct Theme {
    pub dark: bool,
    pub text: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub null_text: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_soft: Hsla,
    pub on_accent: Hsla,
    pub window_bg: Hsla,
    pub sidebar_bg: Hsla,
    pub toolbar_bg: Hsla,
    pub header_bg: Hsla,
    pub elevated: Hsla,
    pub input_bg: Hsla,
    pub hover: Hsla,
    pub grid_line: Hsla,
    pub grid_line_soft: Hsla,
    pub stripe: Hsla,
    pub selection: Hsla,
    pub modified: Hsla,
    pub added: Hsla,
    pub deleted: Hsla,
    pub error: Hsla,
    pub error_soft: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub sql: SqlColors,
}

#[derive(Clone, Copy)]
pub struct SqlColors {
    pub text: Hsla,
    pub keyword: Hsla,
    pub function: Hsla,
    pub string: Hsla,
    pub number: Hsla,
    pub comment: Hsla,
    pub ident: Hsla,
}

impl SqlColors {
    pub fn of(&self, t: crate::sql::Token) -> Hsla {
        use crate::sql::Token::*;
        match t {
            Text => self.text,
            Keyword => self.keyword,
            Function => self.function,
            String => self.string,
            Number => self.number,
            Comment => self.comment,
            Ident => self.ident,
        }
    }
}

/// Type sizes, in points. GPUI sizes text by its em, egui by its line height, so the
/// same number draws about 11% larger here: the grid's sizes are egui's divided by 1.11
/// to keep as much in each column.
pub const UI_FONT: f32 = 13.0;
pub const DATA_FONT: f32 = 11.3;
pub const MONO_DATA_FONT: f32 = 10.8;
pub const SQL_FONT: f32 = 12.5;
pub const ROW_HEIGHT: f32 = 27.0;

pub fn hex(v: u32) -> Hsla {
    gpui_rgb(v).into()
}

fn hexa(v: u32, a: u8) -> Hsla {
    rgba((v << 8) | a as u32).into()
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
            on_accent: hex(0xFFFFFF),
            window_bg: hex(0x121419),
            sidebar_bg: hex(0x0D0E12),
            toolbar_bg: hex(0x0D0E12),
            header_bg: hex(0x171A20),
            elevated: hex(0x1B1E25),
            input_bg: hex(0x0F1115),
            hover: hexa(0xFFFFFF, 10),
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
            on_accent: hex(0xFFFFFF),
            window_bg: hex(0xFFFFFF),
            sidebar_bg: hex(0xF6F7F9),
            toolbar_bg: hex(0xF6F7F9),
            header_bg: hex(0xFAFAFB),
            elevated: hex(0xFFFFFF),
            input_bg: hex(0xFFFFFF),
            hover: hexa(0x000000, 9),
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

    pub fn tone(&self, t: crate::activity::Tone) -> Hsla {
        use crate::activity::Tone::*;
        match t {
            Error => self.error,
            Success => self.success,
            Warning => self.warning,
            Muted => self.muted,
            Faint => self.faint,
        }
    }

    /// Hands these colors to GPUI Kit, so its buttons, inputs, menus and dialogs match.
    pub fn install(&self, window: Option<&mut Window>, cx: &mut App) {
        KitTheme::change(if self.dark { ThemeMode::Dark } else { ThemeMode::Light }, window, cx);
        let t = KitTheme::global_mut(cx);
        t.font_family = system_font().into();
        t.mono_font_family = mono_font().into();
        t.font_size = px(UI_FONT);
        t.mono_font_size = px(SQL_FONT);
        t.radius = px(6.0);
        t.radius_lg = px(10.0);
        t.shadow = true;
        let c = &mut t.colors;
        c.background = self.window_bg;
        c.foreground = self.text;
        c.muted = self.header_bg;
        c.muted_foreground = self.muted;
        c.border = self.grid_line;
        c.input = self.grid_line;
        c.ring = self.accent;
        c.caret = self.accent;
        c.selection = self.accent.opacity(if self.dark { 0.35 } else { 0.25 });
        c.primary = self.accent;
        c.primary_hover = self.accent_hover;
        c.primary_active = self.accent_hover;
        c.primary_foreground = self.on_accent;
        c.button_primary = self.accent;
        c.button_primary_hover = self.accent_hover;
        c.button_primary_active = self.accent_hover;
        c.button_primary_foreground = self.on_accent;
        c.secondary = self.elevated;
        c.secondary_hover = self.hover_on(self.elevated);
        c.secondary_active = self.hover_on(self.elevated);
        c.secondary_foreground = self.text;
        c.button = self.elevated;
        c.button_hover = self.hover_on(self.elevated);
        c.button_active = self.hover_on(self.elevated);
        c.button_foreground = self.text;
        c.accent = self.hover;
        c.accent_foreground = self.text;
        c.popover = self.elevated;
        c.popover_foreground = self.text;
        c.danger = self.error;
        c.danger_hover = self.error;
        c.danger_active = self.error;
        c.danger_foreground = hex(0xFFFFFF);
        c.button_danger = self.error;
        c.button_danger_hover = self.error;
        c.button_danger_active = self.error;
        c.button_danger_foreground = hex(0xFFFFFF);
        c.success = self.success;
        c.warning = self.warning;
        c.link = self.accent;
        c.link_hover = self.accent_hover;
        c.link_active = self.accent_hover;
        c.list = self.window_bg;
        c.list_hover = self.hover;
        c.list_active = self.accent_soft;
        c.list_active_border = self.accent;
        c.list_even = self.stripe;
        c.list_head = self.header_bg;
        c.table = self.window_bg;
        c.table_head = self.header_bg;
        c.table_head_foreground = self.text;
        c.table_even = self.stripe;
        c.table_hover = self.hover;
        c.table_active = self.selection;
        c.table_active_border = self.accent;
        c.table_row_border = self.grid_line_soft;
        c.sidebar = self.sidebar_bg;
        c.sidebar_foreground = self.text;
        c.sidebar_border = self.grid_line;
        c.sidebar_accent = self.accent_soft;
        c.sidebar_accent_foreground = self.text;
        c.sidebar_primary = self.accent;
        c.sidebar_primary_foreground = self.on_accent;
        c.tab_bar = self.toolbar_bg;
        c.tab = self.toolbar_bg;
        c.tab_active = self.window_bg;
        c.tab_active_foreground = self.text;
        c.tab_foreground = self.muted;
        c.tab_bar_segmented = self.header_bg;
        c.title_bar = self.toolbar_bg;
        c.title_bar_border = self.grid_line;
        c.overlay = hexa(0x000000, if self.dark { 150 } else { 70 });
        c.scrollbar = Hsla::transparent_black();
        c.scrollbar_thumb = self.faint.opacity(0.5);
        c.scrollbar_thumb_hover = self.faint;
        c.window_border = self.grid_line;
        c.switch = self.grid_line;
        c.skeleton = self.header_bg;
        c.progress_bar = self.accent;
        c.drag_border = self.accent;
        c.drop_target = self.accent_soft;
        // some components (checkboxes, switches) paint from the tokens: keep them in step
        t.tokens = (&t.colors).into();
    }

    /// The hover tint laid over `base`.
    pub fn hover_on(&self, base: Hsla) -> Hsla {
        let h: Rgba = self.hover.into();
        let b: Rgba = base.into();
        let a = h.a;
        Rgba { r: b.r * (1.0 - a) + h.r * a, g: b.g * (1.0 - a) + h.g * a, b: b.b * (1.0 - a) + h.b * a, a: b.a }.into()
    }
}

/// Tag color shown next to a connection's name.
pub fn tag_color(tag: crate::model::Tag) -> Hsla {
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

pub fn rgb3(c: [u8; 3]) -> Hsla {
    hex(((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32)
}

/// Black or white text, whichever reads better on `bg`.
pub fn text_on(bg: [u8; 3]) -> Hsla {
    let l = 0.299 * bg[0] as f32 + 0.587 * bg[1] as f32 + 0.114 * bg[2] as f32;
    if l > 150.0 { hex(0x15171C) } else { hex(0xFFFFFF) }
}

/// The interface font: the system's own.
pub fn system_font() -> &'static str {
    if cfg!(target_os = "macos") { ".SystemUIFont" } else { linux_font(false) }
}

pub fn mono_font() -> &'static str {
    if cfg!(target_os = "macos") { "Menlo" } else { linux_font(true) }
}

/// The desktop's default sans-serif (or monospace) family, as fontconfig picks it. GPUI
/// needs a real family name there: "sans-serif" itself matches no font.
fn linux_font(mono: bool) -> &'static str {
    static FONTS: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        let family = |generic: &str, fallback: &str| {
            std::process::Command::new("fc-match")
                .args(["--format=%{family[0]}", generic])
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| fallback.to_string())
        };
        (family("sans-serif", "DejaVu Sans"), family("monospace", "DejaVu Sans Mono"))
    });
    if mono { &fonts.1 } else { &fonts.0 }
}

/// A shortcut label written the Mac way ("⌘⇧↩"), in this system's words ("Ctrl+Shift+Enter").
pub fn keys(s: &str) -> String {
    if cfg!(target_os = "macos") {
        return s.to_string();
    }
    s.replace("⌘ ", "⌘").replace('⌘', "Ctrl+").replace('⇧', "Shift+").replace('↩', "Enter")
}

impl gpui_kit::Global for Theme {}

/// The current palette.
pub fn get(cx: &App) -> &Theme {
    cx.global::<Theme>()
}
