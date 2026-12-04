mod activity;
mod app;
mod complete;
mod db;
mod grid;
mod history;
mod import;
mod icon;
mod model;
mod plan;
mod secrets;
mod sql;
mod theme;
mod tunnel;
mod update;

use eframe::egui;
use std::path::PathBuf;

/// Testing aid: TABLEMUX_TEST_SIZE=900x600 opens the window at that size.
fn test_size() -> Option<[f32; 2]> {
    let v = std::env::var("TABLEMUX_TEST_SIZE").ok()?;
    let (w, h) = v.split_once('x')?;
    Some([w.parse().ok()?, h.parse().ok()?])
}

fn main() -> eframe::Result<()> {
    tunnel::run_helper_modes();
    let args: Vec<String> = std::env::args().collect();
    let shot = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("TableMux")
        // matches tablemux.desktop, so Linux docks show the app's icon and name
        .with_app_id("tablemux")
        .with_inner_size(test_size().unwrap_or([1280.0, 800.0]))
        .with_min_inner_size([760.0, 480.0]);
    if let Some(icon) = icon::data() {
        viewport = viewport.with_icon(icon);
    }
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
    eframe::run_native("TableMux", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, shot)))))
}
