//! In-app updates from GitHub Releases.
//!
//! The check asks GitHub for the latest release. Installing downloads its zip with the
//! system curl, unpacks it with ditto next to the running app, and replaces the app only
//! if the new copy carries a valid signature from our Developer ID team with our bundle
//! identifier. Nothing else is sent anywhere.
//!
//! On Linux the check works the same, and the banner links to the download instead.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

const LATEST_URL: &str = "https://api.github.com/repos/carlrosell/tablemux/releases/latest";
const BUNDLE_ID: &str = "app.tablemux";
const TEAM_ID: &str = "8JSX675783";
/// Whether the app can install an update itself (only the signed Mac app can).
pub const CAN_INSTALL: bool = cfg!(target_os = "macos");
/// Automatic checks run at most this often.
const CHECK_EVERY_SECS: u64 = 24 * 60 * 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// The release page, for "What's new".
    pub page: String,
    pub zip_url: String,
    pub zip_size: u64,
}

pub enum State {
    Idle,
    Checking { manual: bool },
    UpToDate,
    Available(Release),
    Downloading { release: Release, done: Arc<AtomicU64> },
    Verifying(Release),
    /// Installed; the app relaunches from this path.
    Installed(PathBuf),
    Failed { message: String, release: Option<Release> },
}

enum Msg {
    Checked(Result<Option<Release>, String>),
    Verifying,
    Installed(Result<PathBuf, String>),
}

pub struct Updater {
    pub state: State,
    /// Check once a day at launch.
    pub auto: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

/// The running version (TABLEMUX_TEST_VERSION pretends to be another, for testing).
pub fn current_version() -> String {
    std::env::var("TABLEMUX_TEST_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_string())
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Updater {
    /// Starts the daily check when it's due.
    pub fn new(ctx: &eframe::egui::Context) -> Updater {
        let (tx, rx) = channel();
        let auto = crate::model::pref_bool("check_updates", true);
        let mut u = Updater { state: State::Idle, auto, tx, rx };
        // Testing aid: TABLEMUX_TEST_UPDATE=check|install checks at start; "manual" checks as
        // if "Check for updates" was clicked, so "up to date" shows too.
        let test = std::env::var("TABLEMUX_TEST_UPDATE").ok();
        let last = crate::model::pref_u64("last_update_check").unwrap_or(0);
        if test.is_some() || (auto && now().saturating_sub(last) >= CHECK_EVERY_SECS) {
            u.check(ctx, test.as_deref() == Some("manual"));
        }
        u
    }

    pub fn busy(&self) -> bool {
        matches!(self.state, State::Checking { .. } | State::Downloading { .. } | State::Verifying(_))
    }

    pub fn set_auto(&mut self, on: bool) {
        self.auto = on;
        crate::model::set_pref("check_updates", serde_json::json!(on));
    }

    pub fn check(&mut self, ctx: &eframe::egui::Context, manual: bool) {
        if self.busy() {
            return;
        }
        self.state = State::Checking { manual };
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = latest().map(|rel| rel.filter(|r| newer(&r.version, &current_version())));
            if r.is_ok() {
                crate::model::set_pref("last_update_check", serde_json::json!(now()));
            }
            let _ = tx.send(Msg::Checked(r));
            ctx.request_repaint();
        });
    }

    pub fn install(&mut self, ctx: &eframe::egui::Context) {
        let release = match &self.state {
            State::Available(r) | State::Failed { release: Some(r), .. } => r.clone(),
            _ => return,
        };
        let done = Arc::new(AtomicU64::new(0));
        self.state = State::Downloading { release: release.clone(), done: done.clone() };
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = install(&release, &done, &tx);
            let _ = tx.send(Msg::Installed(r));
            ctx.request_repaint();
        });
    }

    /// Takes in results from the background work; call every frame.
    pub fn poll(&mut self, ctx: &eframe::egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            let release = match &self.state {
                State::Available(r) | State::Downloading { release: r, .. } | State::Verifying(r) => Some(r.clone()),
                _ => None,
            };
            self.state = match m {
                Msg::Checked(Ok(Some(r))) => State::Available(r),
                Msg::Checked(Ok(None)) => match self.state {
                    State::Checking { manual: true } => State::UpToDate,
                    _ => State::Idle,
                },
                Msg::Checked(Err(e)) => match self.state {
                    // a failed automatic check stays quiet; the next launch tries again
                    State::Checking { manual: true } => State::Failed { message: e, release: None },
                    _ => State::Idle,
                },
                Msg::Verifying => match release {
                    Some(r) => State::Verifying(r),
                    None => continue,
                },
                Msg::Installed(Ok(path)) => State::Installed(path),
                Msg::Installed(Err(e)) => State::Failed { message: e, release },
            };
        }
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
        if std::env::var("TABLEMUX_TEST_UPDATE").as_deref() == Ok("install") && matches!(self.state, State::Available(_)) {
            self.install(ctx);
        }
    }

    /// After an install, opens the new copy and returns true: the running app should quit.
    pub fn relaunch(&mut self) -> bool {
        let State::Installed(path) = &self.state else { return false };
        match Command::new("/usr/bin/open").arg("-n").arg(path).spawn() {
            Ok(_) => {
                self.state = State::Idle;
                true
            }
            Err(e) => {
                self.state = State::Failed { message: format!("The update is installed. Quit TableMux and open it again to use it. ({e})"), release: None };
                false
            }
        }
    }
}

/// True when `a` is a later version than `b` ("0.10.0" > "0.9.2").
pub fn newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        v.trim().trim_start_matches('v').split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).collect()
    };
    parse(a) > parse(b)
}

fn api_url() -> String {
    std::env::var("TABLEMUX_UPDATE_URL").unwrap_or_else(|_| LATEST_URL.to_string())
}

/// Testing aid: with TABLEMUX_UPDATE_URL set, file:// URLs are allowed too.
fn protocols() -> &'static str {
    if std::env::var_os("TABLEMUX_UPDATE_URL").is_some() {
        "=https,file"
    } else {
        "=https"
    }
}

fn curl() -> Command {
    let mut c = Command::new(if cfg!(target_os = "macos") { "/usr/bin/curl" } else { "curl" });
    c.args(["--fail", "--silent", "--show-error", "--location", "--proto", protocols(), "--proto-redir", "=https"]);
    c.args(["--user-agent", &format!("TableMux/{}", env!("CARGO_PKG_VERSION"))]);
    c
}

/// The latest release with a download for this system, if there is one.
fn latest() -> Result<Option<Release>, String> {
    let out = curl()
        .args(["--max-time", "20", "--header", "Accept: application/vnd.github+json"])
        .arg(api_url())
        .output()
        .map_err(|e| format!("Couldn't run curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("Couldn't check for updates: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("Couldn't read the release list: {e}"))?;
    Ok(parse_release(&v))
}

fn parse_release(v: &serde_json::Value) -> Option<Release> {
    let version = v.get("tag_name")?.as_str()?.trim_start_matches('v').to_string();
    let suffix = asset_suffix()?;
    let asset = v.get("assets")?.as_array()?.iter().find(|a| a.get("name").and_then(|n| n.as_str()).is_some_and(|n| n.ends_with(suffix)))?;
    Some(Release {
        version,
        page: v.get("html_url").and_then(|u| u.as_str()).unwrap_or_default().to_string(),
        zip_url: asset.get("browser_download_url")?.as_str()?.to_string(),
        zip_size: asset.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
    })
}

/// How this system's download ends: "-macos-arm64.zip", "-linux-x86_64.tar.gz".
fn asset_suffix() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("-macos-arm64.zip")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("-linux-x86_64.tar.gz")
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        Some("-linux-arm64.tar.gz")
    } else {
        None
    }
}

/// The .app bundle this binary runs from, if it can be replaced.
fn current_bundle() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let app = exe
        .parent()
        .filter(|p| p.ends_with("Contents/MacOS"))
        .and_then(|p| p.parent()?.parent())
        .filter(|p| p.extension().is_some_and(|e| e == "app"))
        .ok_or("Updates only work in the installed app. Download the new version from GitHub instead.")?;
    if app.to_string_lossy().contains("/AppTranslocation/") {
        return Err("macOS runs TableMux from a temporary read-only copy. Move TableMux to Applications, open it from there and try again.".into());
    }
    let dir = app.parent().ok_or("TableMux isn't in a folder")?;
    let probe = dir.join(format!(".tablemux-write-test-{}", std::process::id()));
    std::fs::write(&probe, b"").map_err(|_| format!("TableMux can't replace itself in {}. Download the new version from GitHub instead.", dir.display()))?;
    let _ = std::fs::remove_file(probe);
    Ok(app.to_path_buf())
}

fn install(release: &Release, done: &AtomicU64, tx: &Sender<Msg>) -> Result<PathBuf, String> {
    let app = current_bundle()?;
    let dir = app.parent().unwrap_or(Path::new("/"));
    let zip = std::env::temp_dir().join(format!("TableMux-{}-update.zip", release.version));
    download(&release.zip_url, &zip, done)?;
    let _ = tx.send(Msg::Verifying);
    // Unpack next to the app, so the swap is two renames on one volume.
    // Leftovers from an attempt that was interrupted (the app quit midway) go first.
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(".TableMux-update-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    let staging = dir.join(format!(".TableMux-update-{}", std::process::id()));
    let result = unpack_and_swap(release, &zip, &staging, &app);
    let _ = std::fs::remove_dir_all(&staging);
    let _ = std::fs::remove_file(&zip);
    result.map(|()| app)
}

fn download(url: &str, to: &Path, done: &AtomicU64) -> Result<(), String> {
    let _ = std::fs::remove_file(to);
    let mut child = curl()
        .args(["--max-time", "900", "--output"])
        .arg(to)
        .arg(url)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't run curl: {e}"))?;
    loop {
        if let Ok(m) = std::fs::metadata(to) {
            done.store(m.len(), Ordering::Relaxed);
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("The download failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(())
}

fn unpack_and_swap(release: &Release, zip: &Path, staging: &Path, app: &Path) -> Result<(), String> {
    run(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(zip).arg(staging), "Couldn't unpack the update")?;
    let new = std::fs::read_dir(staging)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .ok_or("The download has no app in it.")?;
    verify(&new, &release.version)?;
    let old = staging.join("previous.app");
    std::fs::rename(app, &old).map_err(|e| format!("Couldn't move the current app aside: {e}"))?;
    if let Err(e) = std::fs::rename(&new, app) {
        let _ = std::fs::rename(&old, app);
        return Err(format!("Couldn't put the new app in place: {e}"));
    }
    Ok(())
}

/// The requirement every update must meet: Apple-issued signature, our team, our app.
pub fn requirement() -> String {
    format!("=anchor apple generic and identifier \"{BUNDLE_ID}\" and certificate leaf[subject.OU] = \"{TEAM_ID}\"")
}

fn verify(app: &Path, version: &str) -> Result<(), String> {
    let mut c = Command::new("/usr/bin/codesign");
    c.args(["--verify", "--deep", "--strict", "-R"]).arg(requirement()).arg(app);
    run(&mut c, "The download isn't signed by TableMux's developer, so it wasn't installed")?;
    let out = Command::new("/usr/libexec/PlistBuddy")
        .args(["-c", "Print :CFBundleShortVersionString"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .map_err(|e| e.to_string())?;
    let found = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if found != version {
        return Err(format!("The download is version {found}, not {version}, so it wasn't installed."));
    }
    Ok(())
}

fn run(c: &mut Command, what: &str) -> Result<(), String> {
    let out = c.output().map_err(|e| format!("{what}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    // Tools start their messages with the file's path ("/x/TableMux.app: ..."); the reason is enough.
    let err = String::from_utf8_lossy(&out.stderr);
    let first = err.lines().next().unwrap_or("").trim();
    let reason = first.split_once(": ").filter(|(p, _)| p.starts_with('/')).map(|(_, r)| r).unwrap_or(first);
    Err(format!("{what} ({reason})."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(newer("0.4.0", "0.3.0"));
        assert!(newer("v0.10.0", "0.9.2"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(!newer("0.3.0", "0.3.0"));
        assert!(!newer("0.2.9", "0.3.0"));
    }

    #[test]
    fn reads_github_release() {
        let v = serde_json::json!({
            "tag_name": "v0.4.0",
            "html_url": "https://github.com/carlrosell/tablemux/releases/tag/v0.4.0",
            "assets": [
                {"name": "notes.txt", "browser_download_url": "https://x/notes.txt", "size": 3},
                {"name": "TableMux-0.4.0-linux-x86_64.tar.gz", "browser_download_url": "https://x/linux-x86_64", "size": 4200000},
                {"name": "TableMux-0.4.0-macos-arm64.zip", "browser_download_url": "https://x/macos-arm64", "size": 4200000},
                {"name": "TableMux-0.4.0-linux-arm64.tar.gz", "browser_download_url": "https://x/linux-arm64", "size": 4200000}
            ]
        });
        let r = parse_release(&v).unwrap();
        let mine = asset_suffix().unwrap().trim_start_matches('-').split('.').next().unwrap().to_string();
        assert_eq!((r.version.as_str(), r.zip_url.as_str(), r.zip_size), ("0.4.0", format!("https://x/{mine}").as_str(), 4200000));
        assert!(parse_release(&serde_json::json!({"tag_name": "v0.4.0", "assets": []})).is_none());
    }
}
