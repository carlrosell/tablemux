//! Draws the app icon (blue rounded square with a database glyph) as a PNG, so the
//! packaged app has an icon without any image files in the source.

use std::path::Path;

fn smooth(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// Signed distance to a rounded rectangle centred at `c` with half size `h`.
fn rounded_rect(px: f32, py: f32, c: (f32, f32), h: f32, r: f32) -> f32 {
    let qx = (px - c.0).abs() - (h - r);
    let qy = (py - c.1).abs() - (h - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// Approximate distance to the outline of an axis-aligned ellipse.
fn ellipse_outline(px: f32, py: f32, cx: f32, cy: f32, a: f32, b: f32) -> f32 {
    let nx = (px - cx) / a;
    let ny = (py - cy) / b;
    let k = (nx * nx + ny * ny).sqrt();
    if k == 0.0 {
        return a.min(b);
    }
    // gradient-corrected distance (good for moderately flat ellipses)
    let gx = nx / a;
    let gy = ny / b;
    // f = k² - 1 has gradient 2·(gx, gy); distance ≈ |f| / |∇f|
    let g = (gx * gx + gy * gy).sqrt();
    ((k * k - 1.0) / (2.0 * g)).abs()
}

fn segment(px: f32, py: f32, x: f32, y0: f32, y1: f32) -> f32 {
    let y = py.clamp(y0, y1);
    ((px - x).powi(2) + (py - y).powi(2)).sqrt()
}

pub fn write_png(path: &Path, size: u32) -> Result<(), String> {
    let s = size as f32;
    let c = (s / 2.0, s / 2.0);
    // macOS icon grid: the body is about 80% of the canvas
    let half = s * 0.40;
    let radius = s * 0.18;
    let top = [0x34u8, 0x83, 0xF7];
    let bottom = [0x1F, 0x63, 0xD9];
    // database glyph
    let a = s * 0.20; // ellipse half width
    let b = s * 0.065; // ellipse half height
    let stroke = s * 0.028;
    let y0 = c.1 - s * 0.14;
    let y2 = c.1 + s * 0.14;
    let mut px = vec![0u8; (size * size * 4) as usize];
    for yi in 0..size {
        for xi in 0..size {
            let (x, y) = (xi as f32 + 0.5, yi as f32 + 0.5);
            let body = smooth(rounded_rect(x, y, c, half, radius));
            if body <= 0.0 {
                continue;
            }
            let t = ((y - (c.1 - half)) / (2.0 * half)).clamp(0.0, 1.0);
            let mut rgb = [0f32; 3];
            for i in 0..3 {
                rgb[i] = top[i] as f32 + (bottom[i] as f32 - top[i] as f32) * t;
            }
            // glyph distance: top ellipse, lower halves of middle and bottom, sides
            let mut d = ellipse_outline(x, y, c.0, y0, a, b);
            for cy in [c.1, y2] {
                if y >= cy {
                    d = d.min(ellipse_outline(x, y, c.0, cy, a, b));
                }
            }
            d = d.min(segment(x, y, c.0 - a, y0, y2)).min(segment(x, y, c.0 + a, y0, y2));
            let glyph = smooth(d - stroke);
            for v in &mut rgb {
                *v = *v + (255.0 - *v) * glyph;
            }
            let o = ((yi * size + xi) * 4) as usize;
            px[o] = rgb[0].round() as u8;
            px[o + 1] = rgb[1].round() as u8;
            px[o + 2] = rgb[2].round() as u8;
            px[o + 3] = (body * 255.0).round() as u8;
        }
    }
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), size, size);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    w.write_image_data(&px).map_err(|e| e.to_string())
}
