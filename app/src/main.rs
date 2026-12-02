mod app;
mod db;
mod grid;
mod icon;
mod model;
mod sql;
mod theme;

use eframe::egui;
use std::path::PathBuf;

/// Testing aid: TABLECRAFT_TEST_SIZE=900x600 opens the window at that size.
fn test_size() -> Option<[f32; 2]> {
    let v = std::env::var("TABLECRAFT_TEST_SIZE").ok()?;
    let (w, h) = v.split_once('x')?;
    Some([w.parse().ok()?, h.parse().ok()?])
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // Packaging aid: `--export-icon <file.png>` writes the 1024 px app icon and exits.
    if let Some(path) = args.iter().position(|a| a == "--export-icon").and_then(|i| args.get(i + 1)) {
        if let Err(e) = icon::write_png(std::path::Path::new(path), 1024) {
            eprintln!("could not write icon: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let shot = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Tablecraft")
        .with_inner_size(test_size().unwrap_or([1280.0, 800.0]))
        .with_min_inner_size([760.0, 480.0]);
    if shot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    #[cfg(target_os = "macos")]
    if shot.is_some() {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }
    options.run_and_return = true;
    eframe::run_native("Tablecraft", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, shot)))))
}
