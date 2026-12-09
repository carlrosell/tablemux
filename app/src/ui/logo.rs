//! The TableMux logo, tinted to suit the light or dark theme.
//!
//! `assets/wordmark-mask.png` (from `tablemux-wordmark-dark.png`) and
//! `assets/mark-mask.png` are white shapes on transparency: their alpha is the shape,
//! and the color comes from the theme.

use gpui_kit::{img, px, Hsla, ImageSource, Img, RenderImage, Rgba, Styled};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

const WORDMARK_MASK: &[u8] = include_bytes!("../../assets/wordmark-mask.png");
const MARK_MASK: &[u8] = include_bytes!("../../assets/mark-mask.png");

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Logo {
    /// The symbol with the TableMux name beside it.
    Wordmark,
    /// The symbol on its own.
    #[allow(dead_code)]
    Mark,
}

/// A tinted logo and its width / height.
type Tinted = Option<(Arc<RenderImage>, f32)>;

thread_local! {
    static CACHE: RefCell<HashMap<(Logo, u32), Tinted>> = RefCell::new(HashMap::new());
}

/// The mask decoded and colored `tint`, with its width / height.
fn tinted(logo: Logo, tint: Hsla) -> Option<(Arc<RenderImage>, f32)> {
    let c: Rgba = tint.into();
    let key = ((c.r * 255.0) as u32) << 16 | ((c.g * 255.0) as u32) << 8 | (c.b * 255.0) as u32;
    CACHE.with(|cache| {
        cache
            .borrow_mut()
            .entry((logo, key))
            .or_insert_with(|| {
                let bytes = match logo {
                    Logo::Wordmark => WORDMARK_MASK,
                    Logo::Mark => MARK_MASK,
                };
                let mut rgba = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?.into_rgba8();
                let (w, h) = rgba.dimensions();
                let (r, g, b) = ((c.r * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.b * 255.0).round() as u8);
                // GPUI wants BGRA with straight alpha; the mask's alpha is the shape
                for p in rgba.pixels_mut() {
                    let a = (p[3] as f32 * c.a).round() as u8;
                    *p = image::Rgba([b, g, r, a]);
                }
                let frame = image::Frame::new(rgba);
                Some((Arc::new(RenderImage::new(vec![frame])), w as f32 / h.max(1) as f32))
            })
            .clone()
    })
}

/// The logo `height` points tall, in `tint`.
pub fn logo(logo: Logo, height: f32, tint: Hsla) -> Img {
    match tinted(logo, tint) {
        Some((image, aspect)) => img(ImageSource::Render(image)).h(px(height)).w(px(height * aspect)).flex_none(),
        None => img("").size(px(height)),
    }
}
