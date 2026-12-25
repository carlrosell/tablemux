//! Testing aid: `TABLEMUX_BENCH=<file.json>` measures the app and quits.
//!
//! It records how long the first frame and a loaded table take, then scrolls the
//! table's rows for a fixed number of frames, then sits idle, and writes what it
//! saw as JSON. Only this file knows the steps, so the same measurement runs
//! against any UI toolkit: the UI calls [`frame`] once per frame and does what
//! it says.
//!
//! CPU time and memory come from the operating system for the whole process, so
//! they include every thread the toolkit runs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Frames rendered before scrolling starts, so caches and glyph atlases are warm.
const WARMUP: u32 = 30;
/// Frames scrolled; each moves the rows this many points.
const SCROLL_FRAMES: u32 = 600;
const SCROLL_STEP: f32 = 37.0;
/// How long the app sits idle at the end.
const IDLE: Duration = Duration::from_secs(5);
/// Rows per page while benchmarking (the table needs enough of them to scroll).
pub const ROWS: u32 = 5000;

static START: OnceLock<Instant> = OnceLock::new();
static STATE: Mutex<Option<State>> = Mutex::new(None);
static FINISHING: AtomicBool = AtomicBool::new(false);

struct State {
    out: String,
    first_frame_ms: Option<f64>,
    ready_ms: Option<f64>,
    ready_rss: f64,
    frames_after_ready: u32,
    scroll_start: Option<(Instant, f64)>,
    last_frame: Option<Instant>,
    intervals: Vec<f64>,
    scroll_px: f32,
}

/// What the UI does this frame.
pub enum Step {
    /// Not benchmarking, or nothing to do yet.
    None,
    /// Show the rows scrolled to this offset (in points) and draw another frame straight away.
    Scroll(f32),
    /// Draw another frame straight away without scrolling (warm-up).
    Again,
}

/// Call first thing in `main`, before the toolkit starts.
pub fn start() {
    let _ = START.set(Instant::now());
    if let Ok(out) = std::env::var("TABLEMUX_BENCH") {
        *STATE.lock().unwrap() = Some(State {
            out,
            first_frame_ms: None,
            ready_ms: None,
            ready_rss: 0.0,
            frames_after_ready: 0,
            scroll_start: None,
            last_frame: None,
            intervals: Vec::with_capacity(SCROLL_FRAMES as usize),
            scroll_px: 0.0,
        });
    }
}

pub fn active() -> bool {
    STATE.lock().unwrap().is_some()
}

/// True until the scrolling is done: a UI that draws its own frames (see
/// `TABLEMUX_BENCH_DRIVE`) keeps drawing while this holds, then stops for the idle part.
pub fn wants_frames() -> bool {
    active() && !FINISHING.load(Ordering::SeqCst)
}

fn since_start() -> f64 {
    START.get().map(|s| s.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0)
}

/// Call once per frame. `ready` is true once the table's rows are on screen.
pub fn frame(ready: bool) -> Step {
    let mut guard = STATE.lock().unwrap();
    let Some(s) = guard.as_mut() else { return Step::None };
    let now = Instant::now();
    if s.first_frame_ms.is_none() {
        s.first_frame_ms = Some(since_start());
    }
    if !ready {
        return Step::None;
    }
    if s.ready_ms.is_none() {
        s.ready_ms = Some(since_start());
        s.ready_rss = rss_mb();
    }
    s.frames_after_ready += 1;
    if s.frames_after_ready <= WARMUP {
        return Step::Again;
    }
    let n = s.frames_after_ready - WARMUP;
    if n == 1 {
        s.scroll_start = Some((now, cpu_ms()));
    } else if let Some(last) = s.last_frame {
        s.intervals.push(now.duration_since(last).as_secs_f64() * 1000.0);
    }
    s.last_frame = Some(now);
    if n <= SCROLL_FRAMES {
        s.scroll_px += SCROLL_STEP;
        return Step::Scroll(s.scroll_px);
    }
    if !FINISHING.swap(true, Ordering::SeqCst) {
        let (t0, cpu0) = s.scroll_start.unwrap();
        let wall = now.duration_since(t0).as_secs_f64() * 1000.0;
        let cpu = cpu_ms() - cpu0;
        let mut iv = std::mem::take(&mut s.intervals);
        iv.sort_by(|a, b| a.total_cmp(b));
        let pct = |p: f64| iv.get(((iv.len() as f64 - 1.0) * p).round() as usize).copied().unwrap_or(0.0);
        let scroll = serde_json::json!({
            "frames": SCROLL_FRAMES,
            "wall_ms": round(wall),
            "fps": round(SCROLL_FRAMES as f64 / (wall / 1000.0)),
            "cpu_ms_per_frame": round(cpu / SCROLL_FRAMES as f64),
            "frame_interval_ms": { "p50": round(pct(0.5)), "p95": round(pct(0.95)), "max": round(pct(1.0)) },
        });
        let base = serde_json::json!({
            "toolkit": TOOLKIT,
            "frames_driven_by": if std::env::var("TABLEMUX_BENCH_DRIVE").as_deref() == Ok("self") { "app loop (draw only, no present)" } else { "display" },
            "version": env!("CARGO_PKG_VERSION"),
            "first_frame_ms": round(s.first_frame_ms.unwrap_or(0.0)),
            "table_ready_ms": round(s.ready_ms.unwrap_or(0.0)),
            "rows": ROWS,
            "rss_mb_ready": round(s.ready_rss),
            "scroll": scroll,
            "rss_mb_after_scroll": round(rss_mb()),
        });
        let out = s.out.clone();
        // measure idle on its own thread: the UI must not be asked for frames meanwhile
        std::thread::spawn(move || {
            let (t, c) = (Instant::now(), cpu_ms());
            std::thread::sleep(IDLE);
            let idle = (cpu_ms() - c) / (t.elapsed().as_secs_f64() * 1000.0) * 100.0;
            let mut v = base;
            v["idle_cpu_percent"] = serde_json::json!(round(idle));
            v["rss_mb_idle"] = serde_json::json!(round(rss_mb()));
            v["peak_rss_mb"] = serde_json::json!(round(peak_rss_mb()));
            let text = serde_json::to_string_pretty(&v).unwrap();
            if let Err(e) = std::fs::write(&out, &text) {
                eprintln!("could not write {out}: {e}");
            }
            println!("{text}");
            std::process::exit(0);
        });
    }
    Step::None
}

use crate::TOOLKIT;

fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn rusage() -> libc::rusage {
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    u
}

/// User plus system CPU time of the whole process so far.
fn cpu_ms() -> f64 {
    let u = rusage();
    let t = |v: libc::timeval| v.tv_sec as f64 * 1000.0 + v.tv_usec as f64 / 1000.0;
    t(u.ru_utime) + t(u.ru_stime)
}

fn peak_rss_mb() -> f64 {
    let max = rusage().ru_maxrss as f64;
    // bytes on macOS, kilobytes on Linux
    if cfg!(target_os = "macos") { max / 1_048_576.0 } else { max / 1024.0 }
}

/// Resident memory right now.
#[cfg(target_os = "macos")]
fn rss_mb() -> f64 {
    #[allow(deprecated)]
    unsafe {
        let mut info: libc::mach_task_basic_info = std::mem::zeroed();
        let mut count = (std::mem::size_of::<libc::mach_task_basic_info>() / std::mem::size_of::<libc::natural_t>()) as libc::mach_msg_type_number_t;
        let r = libc::task_info(libc::mach_task_self(), libc::MACH_TASK_BASIC_INFO, &mut info as *mut _ as libc::task_info_t, &mut count);
        if r == 0 { info.resident_size as f64 / 1_048_576.0 } else { 0.0 }
    }
}

#[cfg(not(target_os = "macos"))]
fn rss_mb() -> f64 {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    let pages: f64 = statm.split_whitespace().nth(1).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    pages * 4096.0 / 1_048_576.0
}
