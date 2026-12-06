use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

static PROCESS: OnceLock<Instant> = OnceLock::new();
static GPUI: OnceLock<Instant> = OnceLock::new();
static SINK: OnceLock<fn(&str)> = OnceLock::new();
static COLD_ONCE: OnceLock<bool> = OnceLock::new();
static PRESENT_ONCE: OnceLock<bool> = OnceLock::new();
static STARTUP_PENDING: AtomicBool = AtomicBool::new(false);
static STARTUP_READY: AtomicBool = AtomicBool::new(false);
static FIRST_PREPAINT: AtomicBool = AtomicBool::new(false);

pub fn mark_process_start() {
    let _ = PROCESS.set(Instant::now());
}

pub fn mark_startup_document_pending() {
    STARTUP_PENDING.store(true, Ordering::Relaxed);
    STARTUP_READY.store(false, Ordering::Relaxed);
}

pub fn mark_startup_document_ready() {
    STARTUP_READY.store(true, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    if !trace_requested()
        || (STARTUP_PENDING.load(Ordering::Relaxed) && !STARTUP_READY.load(Ordering::Relaxed))
    {
        return false;
    }
    FIRST_PREPAINT
        .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
}

pub fn stop_after_prepaint() -> bool {
    *COLD_ONCE.get_or_init(|| std::env::var_os("MARKDOWN_EDITOR_RS_COLD_ONCE").is_some())
}

pub fn present_once_enabled() -> bool {
    *PRESENT_ONCE.get_or_init(|| std::env::var_os("MARKDOWN_EDITOR_RS_PRESENT_ONCE").is_some())
}

pub fn stop_after_document_present() -> bool {
    present_once_enabled()
}

pub fn process_ms(at: Instant) -> f64 {
    PROCESS
        .get()
        .map(|started| at.saturating_duration_since(*started).as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

pub fn log_present(stage: &str, observed_at: Instant, dwm_flush_at: Instant, flush_ok: bool) {
    let observed_ms = process_ms(observed_at);
    let flush_ms = process_ms(dwm_flush_at);
    let flush_wait_ms = dwm_flush_at
        .saturating_duration_since(observed_at)
        .as_secs_f64()
        * 1000.0;
    log(&format!(
        "cold {stage} after_frame_ms={observed_ms:.1} dwm_flush_ms={flush_ms:.1} dwm_wait_ms={flush_wait_ms:.1} dwm_ok={flush_ok}"
    ));
}

pub fn mark_gpui() {
    let _ = GPUI.set(Instant::now());
}

pub fn gpui_ms() -> f64 {
    GPUI.get()
        .map(|t| t.elapsed().as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

pub fn set_sink(sink: fn(&str)) {
    let _ = SINK.set(sink);
}

pub fn log(line: &str) {
    if trace_requested() {
        if let Some(sink) = SINK.get() {
            sink(line);
        } else {
            eprintln!("{line}");
        }
    }
}

fn trace_requested() -> bool {
    *COLD_ONCE.get_or_init(|| std::env::var_os("MARKDOWN_EDITOR_RS_COLD_ONCE").is_some())
        || present_once_enabled()
}
