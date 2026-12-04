//! The app icon and the in-app logo.
//!
//! `assets/icon-1024.png` is rendered from `assets/icon-macos.svg`
//! (`rsvg-convert -w 1024 -h 1024 assets/icon-macos.svg -o assets/icon-1024.png`).
//! `assets/icon-512.png`, the Linux menu icon, is the same at half size.
//! `assets/mark-mask.png` (from `tablemux-icon-transparent.svg`) and
//! `assets/wordmark-mask.png` (from `tablemux-wordmark-dark.png`) are white shapes on
//! transparency, so they can be tinted to suit the light or dark theme.

use eframe::egui::{self, Color32, Rect, Sense, TextureHandle, Vec2};

pub const PNG: &[u8] = include_bytes!("../assets/icon-1024.png");
const MARK_MASK: &[u8] = include_bytes!("../assets/mark-mask.png");
const WORDMARK_MASK: &[u8] = include_bytes!("../assets/wordmark-mask.png");

/// Decodes an 8-bit RGBA PNG.
fn decode(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut reader = png::Decoder::new(bytes).read_info().ok()?;
    let mut rgba = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut rgba).ok()?;
    rgba.truncate(info.buffer_size());
    (info.color_type == png::ColorType::Rgba && info.bit_depth == png::BitDepth::Eight).then_some((rgba, info.width, info.height))
}

/// The icon decoded for the window and Dock.
pub fn data() -> Option<egui::IconData> {
    decode(PNG).map(|(rgba, width, height)| egui::IconData { rgba, width, height })
}

/// A mask's texture, uploaded once per context.
fn texture(ctx: &egui::Context, name: &'static str, bytes: &[u8]) -> Option<TextureHandle> {
    let id = egui::Id::new(("logo", name));
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return Some(t);
    }
    let (rgba, w, h) = decode(bytes)?;
    let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
    let options = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
    let t = ctx.load_texture(name, image, options);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    Some(t)
}

fn paint(ui: &mut egui::Ui, name: &'static str, bytes: &[u8], height: f32, tint: Color32) {
    let Some(t) = texture(ui.ctx(), name, bytes) else { return };
    let [w, h] = t.size();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(height * w as f32 / h as f32, height), Sense::hover());
    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    ui.painter().image(t.id(), rect, uv, tint);
}

/// The logo symbol on its own.
pub fn mark(ui: &mut egui::Ui, height: f32, tint: Color32) {
    paint(ui, "mark", MARK_MASK, height, tint);
}

/// The logo symbol with the TableMux name beside it.
pub fn wordmark(ui: &mut egui::Ui, height: f32, tint: Color32) {
    paint(ui, "wordmark", WORDMARK_MASK, height, tint);
}
