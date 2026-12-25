mod activity;
mod bench;
mod complete;
mod db;
mod history;
mod import;
mod model;
mod plan;
mod secrets;
mod sql;
mod tunnel;
mod ui;
mod update;
mod wake;

use std::path::PathBuf;

/// The UI toolkit, as the benchmark reports it.
pub const TOOLKIT: &str = "gpui (gpui-pre 0.3.16, GPUI Kit 0.13.0)";

fn main() {
    bench::start();
    tunnel::run_helper_modes();
    let args: Vec<String> = std::env::args().collect();
    let shot = args.iter().position(|a| a == "--screenshot").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    gpui_kit::application().with_assets(ui::icons::Assets).run(move |cx| ui::run(cx, shot));
}
