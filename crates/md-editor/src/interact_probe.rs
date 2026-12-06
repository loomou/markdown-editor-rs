use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui::{
    App, AsyncWindowContext, Keystroke, Modifiers, MouseMoveEvent, Pixels, PlatformInput, Point,
    ScrollDelta, ScrollEvent, TouchPhase, WeakEntity, Window, px,
};

use md_core::doc::Doc;
use md_core::document::{editor_options, load_markdown};

use crate::Shell;
use crate::keymap::host_operating_system;

mod copy;
mod navigation;
mod navigation_density;
mod paste;
mod status_lines;
pub(crate) mod timeline;

const ENV: &str = "MARKDOWN_EDITOR_RS_INTERACT_ONCE";
const REPS_ENV: &str = "MARKDOWN_EDITOR_RS_INTERACT_REPS";
const DEFAULT_REPS: usize = 25;
const WARMUP_REPS: usize = 3;
const SETTLE: Duration = Duration::from_millis(60);
const START_DELAY: Duration = Duration::from_millis(1200);
const STARTUP_WAIT_CAP: Duration = Duration::from_secs(60);
const STARTUP_POLL: Duration = Duration::from_millis(20);
const FLUSH: Duration = Duration::from_millis(400);
const WAIT_CAP: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_micros(500);
const COST_CAP: usize = 8192;

static EPOCH: AtomicU64 = AtomicU64::new(0);
static FRAME_ID: AtomicU64 = AtomicU64::new(0);
static FRAME_STARTS: AtomicU64 = AtomicU64::new(0);
static FRAME_ORIGIN: Mutex<Option<(u64, Instant)>> = Mutex::new(None);
static RENDER_END: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static PREPAINT_START: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static PREPAINT_END: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static PAINT_START: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static PAINT_END: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static PAINT_DUR: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static STATUS_DUR: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static PRE_BUILD: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static ENGINE_DUR: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static ASSEMBLE_DUR: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static GEOMETRY_DUR: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static CHANGES_DUR: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static BLOCK_EDIT_DUR: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static STABILISE_DUR: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static CARET_DUR: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static CLIPBOARD_WRITES: AtomicU64 = AtomicU64::new(0);
static CLIPBOARD_BYTES: AtomicU64 = AtomicU64::new(0);
static PASTE_READ: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static PASTE_HOST: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static PASTE_APPLY: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static PASTE_NOTE: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static CLIP_WRITE: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static COPY_BODY: Mutex<Vec<Cost>> = Mutex::new(Vec::new());
static COST_OVERFLOW: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
struct Cost {
    epoch: u64,
    frame: u64,
    ms: f64,
}

#[derive(Clone, Debug, PartialEq)]
struct Stamp {
    bytes: usize,
    revision: u64,
    visual: timeline::VisualState,
    pending_visual: bool,
    rebuilds: u64,
    clipboard_writes: u64,
    clipboard_bytes: usize,
}

struct Sample {
    scope: timeline::Scope,
    before: timeline::VisualState,
    target: timeline::VisualState,
    dispatch_target: timeline::VisualState,
    pending_after_dispatch: bool,
    observation_callbacks: usize,
    response: timeline::Response,
    op: usize,
    dispatch_ms: f64,
    pickup_ms: f64,
    period_ms: f64,
    pre_draw_ms: f64,
    post_draw_ms: f64,
    epoch: u64,
    moved: bool,
    rebuilds: u64,
    rev_before: u64,
    rev_after: u64,
    clip_writes: u64,
    clip_bytes: usize,
    keys: Vec<KeySample>,
    sync_renders: u64,
    navigation: Option<serde_json::Value>,
}

struct KeySample {
    key: &'static str,
    sequence: usize,
    start_ms: f64,
    end_ms: f64,
    dispatch_ms: f64,
    sync_renders: u64,
}

struct Marks {
    render: f64,
    to_prepaint: f64,
    prepaint: f64,
    gap: f64,
    paint: f64,
    draw: f64,
}

#[derive(Clone, Copy)]
enum Op {
    Idle,
    InsertChar,
    Newline,
    Backspace,
    Undo,
    Redo,
    ScrollNotch,
    ScrollBurst,
    PageDown,
    ShiftDown,
    ShiftPageDown,
    SelectAll,
    CopySmall,
    PasteSmall,
    CopyLarge,
    PasteLarge,
    IdleReset,
    PasteNoReset,
    SearchFirst,
    SearchNext,
    SearchPrevious,
    OutlineFirst,
    OutlineRepeat,
}

const OPS: [Op; 23] = [
    Op::Idle,
    Op::InsertChar,
    Op::Newline,
    Op::Backspace,
    Op::Undo,
    Op::Redo,
    Op::ScrollNotch,
    Op::ScrollBurst,
    Op::PageDown,
    Op::ShiftDown,
    Op::ShiftPageDown,
    Op::SelectAll,
    Op::CopySmall,
    Op::PasteSmall,
    Op::CopyLarge,
    Op::PasteLarge,
    Op::IdleReset,
    Op::PasteNoReset,
    Op::SearchFirst,
    Op::SearchNext,
    Op::SearchPrevious,
    Op::OutlineFirst,
    Op::OutlineRepeat,
];

impl Op {
    fn name(self) -> &'static str {
        match self {
            Op::Idle => "idle",
            Op::InsertChar => "insert_char",
            Op::Newline => "newline",
            Op::Backspace => "backspace",
            Op::Undo => "undo",
            Op::Redo => "redo",
            Op::ScrollNotch => "scroll_notch",
            Op::ScrollBurst => "scroll_burst",
            Op::PageDown => "page_down",
            Op::ShiftDown => "shift_down",
            Op::ShiftPageDown => "shift_page_down",
            Op::SelectAll => "select_all",
            Op::CopySmall => "copy_small",
            Op::PasteSmall => "paste_small",
            Op::CopyLarge => "copy_large",
            Op::PasteLarge => "paste_large",
            Op::IdleReset => "idle_reset",
            Op::PasteNoReset => "paste_noreset",
            Op::SearchFirst => "search_first",
            Op::SearchNext => "search_next",
            Op::SearchPrevious => "search_previous",
            Op::OutlineFirst => "outline_first",
            Op::OutlineRepeat => "outline_repeat",
        }
    }

    fn keys(self) -> &'static [&'static str] {
        match self {
            Op::InsertChar => &["x"],
            Op::Newline => &["enter"],
            Op::Backspace => &["backspace"],
            Op::Undo => &["ctrl-z"],
            Op::Redo => &["ctrl-y"],
            Op::PageDown => &["pagedown"],
            Op::ShiftDown => &["shift-down"],
            Op::ShiftPageDown => &["shift-pagedown"],
            Op::SelectAll => &["ctrl-a"],
            Op::CopySmall => &["ctrl-shift-right", "ctrl-c"],
            Op::PasteSmall | Op::PasteLarge | Op::PasteNoReset => &["ctrl-v"],
            Op::CopyLarge => &["ctrl-c"],
            _ => &[],
        }
    }

    fn setup(self) -> &'static [&'static str] {
        match self {
            Op::CopyLarge => &["shift-pagedown"],
            _ => &[],
        }
    }

    fn resets(self) -> bool {
        matches!(
            self,
            Op::CopySmall
                | Op::PasteSmall
                | Op::CopyLarge
                | Op::PasteLarge
                | Op::IdleReset
                | Op::SearchFirst
                | Op::OutlineFirst
        )
    }

    fn navigation(self) -> bool {
        matches!(
            self,
            Op::SearchFirst
                | Op::SearchNext
                | Op::SearchPrevious
                | Op::OutlineFirst
                | Op::OutlineRepeat
        )
    }

    fn notches(self) -> usize {
        match self {
            Op::ScrollBurst => 8,
            Op::ScrollNotch => 1,
            _ => 0,
        }
    }
}

fn push(slot: &Mutex<Vec<Cost>>, ms: f64) {
    let epoch = EPOCH.load(Ordering::Relaxed);
    if epoch == 0 {
        return;
    }
    let Ok(mut costs) = slot.lock() else {
        return;
    };
    if costs.len() >= COST_CAP {
        COST_OVERFLOW.store(true, Ordering::Relaxed);
        return;
    }
    costs.push(Cost {
        epoch,
        frame: FRAME_ID.load(Ordering::Relaxed),
        ms,
    });
}

fn delta_from_origin(at: Instant) -> Option<f64> {
    let epoch = EPOCH.load(Ordering::Relaxed);
    if epoch == 0 {
        return None;
    }
    let guard = FRAME_ORIGIN.lock().ok()?;
    let (seen, origin) = (*guard)?;
    if seen != epoch {
        return None;
    }
    Some(at.saturating_duration_since(origin).as_secs_f64() * 1000.0)
}

fn mark_now(slot: &Mutex<Vec<Cost>>) {
    if let Some(ms) = delta_from_origin(Instant::now()) {
        push(slot, ms);
    }
}

pub fn mark_frame_start(window: &Window, outline_current: Option<u32>) {
    let at = Instant::now();
    let Some(frame) = timeline::root_start(window, at, outline_current) else {
        return;
    };
    FRAME_STARTS.fetch_add(1, Ordering::Relaxed);
    set_frame_origin(frame.0, at);
}

fn set_frame_origin(frame: u64, at: Instant) {
    FRAME_ID.store(frame, Ordering::Relaxed);
    let epoch = EPOCH.load(Ordering::Relaxed);
    if epoch == 0 {
        return;
    }
    if let Ok(mut slot) = FRAME_ORIGIN.lock() {
        *slot = Some((epoch, at));
    }
}

fn clear_frame_origin() {
    FRAME_ID.store(0, Ordering::Relaxed);
    *FRAME_ORIGIN.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn mark_render_end() {
    mark_now(&RENDER_END);
}

pub fn mark_prepaint_start(start: Instant) {
    if let Some(ms) = delta_from_origin(start) {
        push(&PREPAINT_START, ms);
    }
}

pub fn mark_prepaint_end() {
    mark_now(&PREPAINT_END);
}

pub fn mark_paint_start() {
    mark_now(&PAINT_START);
}

pub(crate) fn record_paint(paint_ms: f64, at: Instant) {
    if let Some(ms) = delta_from_origin(at) {
        push(&PAINT_END, ms);
    }
    push(&PAINT_DUR, paint_ms);
    clear_frame_origin();
}

pub fn record_status(status_ms: f64) {
    push(&STATUS_DUR, status_ms);
}

pub fn record_build(
    frame_start: Instant,
    build_start: Instant,
    engine: Duration,
    assemble: Duration,
    geometry: Duration,
) {
    if let (Some(from), Some(to)) = (
        delta_from_origin(frame_start),
        delta_from_origin(build_start),
    ) {
        push(&PRE_BUILD, (to - from).max(0.0));
    }
    let to_ms = |d: Duration| d.as_secs_f64() * 1000.0;
    push(&ENGINE_DUR, to_ms(engine));
    push(&ASSEMBLE_DUR, to_ms(assemble));
    push(&GEOMETRY_DUR, to_ms(geometry));
}

pub fn record_phases(
    changes: Duration,
    block_edit: Duration,
    stabilise: Duration,
    caret: Duration,
) {
    let to_ms = |d: Duration| d.as_secs_f64() * 1000.0;
    push(&CHANGES_DUR, to_ms(changes));
    push(&BLOCK_EDIT_DUR, to_ms(block_edit));
    push(&STABILISE_DUR, to_ms(stabilise));
    push(&CARET_DUR, to_ms(caret));
}

pub fn note_clipboard_write(bytes: usize) {
    CLIPBOARD_WRITES.fetch_add(1, Ordering::Relaxed);
    CLIPBOARD_BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
}

pub fn record_paste_phases(read: Duration, apply: Duration, note: Duration) {
    let to_ms = |d: Duration| d.as_secs_f64() * 1000.0;
    push(&PASTE_READ, to_ms(read));
    push(&PASTE_APPLY, to_ms(apply));
    push(&PASTE_NOTE, to_ms(note));
}

pub fn record_paste_host(elapsed: Duration) {
    push(&PASTE_HOST, elapsed.as_secs_f64() * 1000.0);
}

pub fn record_clip_write(write: Duration) {
    push(&CLIP_WRITE, write.as_secs_f64() * 1000.0);
}

pub fn record_copy_body(elapsed: Duration) {
    push(&COPY_BODY, elapsed.as_secs_f64() * 1000.0);
}

pub fn spawn(window: &mut Window, shell: WeakEntity<Shell>, cx: &mut App) {
    if std::env::var_os(ENV).is_none() {
        return;
    }
    let expected_path = shell.upgrade().and_then(|shell| {
        let view = shell.read(cx).editor().read(cx);
        view.startup_path
            .clone()
            .or_else(|| view.state.doc.source_path.clone())
    });
    let wcx = window.to_async(cx);
    let samples = Rc::new(RefCell::new(Vec::new()));
    let op_loop_ms = Rc::new(RefCell::new(Vec::new()));
    wcx.spawn(async move |wcx| {
        if std::env::var_os("MARKDOWN_EDITOR_RS_STATUS_ONCE").is_some() {
            status_lines::run(wcx, shell, expected_path).await;
            return;
        }
        if std::env::var_os("MARKDOWN_EDITOR_RS_COPY_ONCE").is_some() {
            copy::run(wcx, shell, expected_path).await;
            return;
        }
        if std::env::var_os("MARKDOWN_EDITOR_RS_NAV_DENSITY_ONCE").is_some() {
            navigation_density::run(wcx, shell, expected_path).await;
            return;
        }
        if std::env::var_os("MARKDOWN_EDITOR_RS_PASTE_ONCE").is_some() {
            paste::run(wcx, shell, expected_path).await;
            return;
        }
        run(wcx, shell, samples, op_loop_ms, expected_path).await;
    })
    .detach();
}

fn emit(line: &str) {
    tracing::info!(target: "md_editor::interact", "{line}");
}

fn stamp(shell: &WeakEntity<Shell>, cx: &App) -> Option<Stamp> {
    let shell = shell.upgrade()?;
    let editor = shell.read(cx).editor().clone();
    let view = editor.read(cx);
    Some(Stamp {
        bytes: view.state.doc.document.source.len(),
        revision: view.state.doc.document.revision(),
        visual: timeline::VisualState::read(view),
        pending_visual: view.probe_pending_visual(),
        rebuilds: view
            .state
            .incremental
            .as_ref()
            .map(|engine| engine.doc_rebuilds())
            .unwrap_or(0),
        clipboard_writes: CLIPBOARD_WRITES.load(Ordering::Relaxed),
        clipboard_bytes: CLIPBOARD_BYTES.load(Ordering::Relaxed) as usize,
    })
}

fn wheel(position: Point<Pixels>) -> ScrollEvent {
    ScrollEvent {
        position,
        delta: ScrollDelta::Lines(Point { x: 0.0, y: -3.0 }),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        source: gpui::ScrollSource::Pointer,
    }
}

fn reps_from_env() -> usize {
    std::env::var(REPS_ENV)
        .ok()
        .and_then(|raw| raw.parse().ok())
        .filter(|reps| *reps > 0)
        .unwrap_or(DEFAULT_REPS)
}

#[derive(Debug, PartialEq)]
enum StartupState {
    Loading,
    Ready,
    Failed,
}

fn startup_state(pending: bool, expected: Option<&Path>, loaded: Option<&Path>) -> StartupState {
    if pending {
        StartupState::Loading
    } else if expected != loaded {
        StartupState::Failed
    } else {
        StartupState::Ready
    }
}

async fn wait_for_startup(
    wcx: &mut AsyncWindowContext,
    shell: &WeakEntity<Shell>,
    expected: Option<&Path>,
) -> Result<(), &'static str> {
    let deadline = Instant::now() + STARTUP_WAIT_CAP;
    loop {
        let state = wcx
            .update(|_, cx| {
                let shell = shell.upgrade()?;
                let editor = shell.read(cx).editor();
                let view = editor.read(cx);
                Some(startup_state(
                    view.startup_path.is_some(),
                    expected,
                    view.state.doc.source_path.as_deref(),
                ))
            })
            .ok()
            .flatten()
            .ok_or("startup_window_closed")?;
        match state {
            StartupState::Ready => return Ok(()),
            StartupState::Failed => return Err("startup_document_not_loaded"),
            StartupState::Loading => {}
        }
        if Instant::now() >= deadline {
            return Err("startup_timeout");
        }
        wcx.background_executor().timer(STARTUP_POLL).await;
    }
}

async fn invalid_run(wcx: &mut AsyncWindowContext, reason: &str) -> ! {
    emit(&format!("interact invalid reason={reason}"));
    wcx.background_executor().timer(FLUSH).await;
    std::process::exit(2);
}

async fn await_frames(state: &Rc<Cell<u8>>, wcx: &mut AsyncWindowContext) {
    let deadline = Instant::now() + WAIT_CAP;
    while state.get() < 2 {
        if Instant::now() >= deadline {
            return;
        }
        wcx.background_executor().timer(POLL).await;
    }
}

async fn next_frame(wcx: &mut AsyncWindowContext) -> bool {
    next_frame_until(wcx, Instant::now() + WAIT_CAP).await
}

async fn next_frame_until(wcx: &mut AsyncWindowContext, deadline: Instant) -> bool {
    let seen = Rc::new(Cell::new(false));
    let flag = Rc::clone(&seen);
    wcx.on_next_frame(move |_, _| {
        timeline::frame_boundary();
        flag.set(true);
    });
    while !seen.get() {
        if Instant::now() >= deadline {
            return false;
        }
        wcx.background_executor().timer(POLL).await;
    }
    true
}

fn dispatch_keys(wcx: &mut AsyncWindowContext, keys: &[&str]) {
    let _ = wcx.update(|window, cx| {
        for source in keys {
            if let Ok(keystroke) = Keystroke::parse_with_os(source, host_operating_system()) {
                window.dispatch_keystroke(keystroke, cx);
            }
        }
    });
}

fn reset_document(
    wcx: &mut AsyncWindowContext,
    shell: &WeakEntity<Shell>,
    source: &str,
    path: &Option<PathBuf>,
) {
    let _ = wcx.update(|_, cx| {
        let Some(shell) = shell.upgrade() else {
            return;
        };
        let editor = shell.read(cx).editor().clone();
        let doc = Doc::with_path(load_markdown(source, editor_options()), path.clone());
        editor.update(cx, |view, cx| {
            view.replace_document(doc, cx);
            cx.notify();
        });
    });
}

async fn run(
    wcx: &mut AsyncWindowContext,
    shell: WeakEntity<Shell>,
    samples: Rc<RefCell<Vec<Sample>>>,
    op_loop_ms: Rc<RefCell<Vec<(usize, f64)>>>,
    expected_path: Option<PathBuf>,
) {
    wcx.background_executor().timer(START_DELAY).await;
    if let Err(reason) = wait_for_startup(wcx, &shell, expected_path.as_deref()).await {
        invalid_run(wcx, reason).await;
    }
    // Two callbacks leave a complete frame between them after installation.
    if !next_frame(wcx).await || !next_frame(wcx).await {
        invalid_run(wcx, "startup_frame_timeout").await;
    }
    let reps = reps_from_env();
    let navigation_suite = std::env::var_os("MARKDOWN_EDITOR_RS_INTERACT_NAVIGATION").is_some();
    let ops: Vec<_> = OPS
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, op)| op.navigation() == navigation_suite)
        .collect();
    let navigation_targets = if navigation_suite {
        wcx.update(|_, cx| navigation::targets(&shell, cx))
            .ok()
            .flatten()
    } else {
        None
    };
    if navigation_suite && navigation_targets.is_none() {
        invalid_run(wcx, "navigation_fixture_requires_three_marked_headings").await;
    }
    let doc = wcx.update(|_, cx| stamp(&shell, cx)).ok().flatten();
    emit(&format!(
        "interact start reps={reps} ops={} doc={doc:?} schema=3 measurement_revision=3 present=true",
        ops.len(),
    ));

    let origin = wcx
        .update(|_, cx| {
            let shell = shell.upgrade()?;
            let editor = shell.read(cx).editor().clone();
            let view = editor.read(cx);
            Some((
                view.state.doc.document.source.clone(),
                view.state.doc.source_path.clone(),
            ))
        })
        .ok()
        .flatten();
    let Some((source, source_path)) = origin else {
        invalid_run(wcx, "source_window_closed").await;
    };

    let Ok(centre) = wcx.update(|window, _| {
        let bounds = window.bounds();
        Point {
            x: px(f32::from(bounds.size.width) * 0.5),
            y: px(f32::from(bounds.size.height) * 0.5),
        }
    }) else {
        return;
    };

    let _ = wcx.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: centre,
                pressed_button: None,
                modifiers: Modifiers::none(),
            }),
            cx,
        );
    });
    wcx.background_executor().timer(SETTLE).await;

    let window_id = wcx
        .update(|window, cx| {
            timeline::initialize(cx);
            window.window_handle().window_id().as_u64()
        })
        .expect("startup window available");
    let mut preparation = Vec::new();
    let mut next_epoch = 0;
    for (op_index, op) in ops {
        let op_started = Instant::now();
        let _ = wcx.update(|_, cx| cx.activate(true));
        for rep in 0..(reps + WARMUP_REPS) {
            let warm = rep < WARMUP_REPS;
            next_epoch += 1;
            let epoch = next_epoch;
            // Epoch zero disables cost recording outside dispatch/observation.
            // Preparation has separate frame timelines and never inherits a sample.
            if op.resets() {
                timeline::begin("reset", epoch, window_id);
                reset_document(wcx, &shell, source.as_ref(), &source_path);
                if !next_frame(wcx).await {
                    invalid_run(wcx, "reset_frame_timeout").await;
                }
                preparation.push((op_index, timeline::finish(Instant::now())));
                clear_frame_origin();
            }
            if !op.setup().is_empty() {
                timeline::begin("setup", epoch, window_id);
                for (index, &step) in op.setup().iter().enumerate() {
                    dispatch_keys(wcx, &[step]);
                    timeline::input_completed(index + 1);
                    if !next_frame(wcx).await {
                        invalid_run(wcx, "setup_frame_timeout").await;
                    }
                }
                preparation.push((op_index, timeline::finish(Instant::now())));
                clear_frame_origin();
            }
            if let Some(targets) = &navigation_targets {
                timeline::begin("setup", epoch, window_id);
                let _ = wcx
                    .update(|window, cx| navigation::prepare(&shell, op, rep, targets, window, cx));
                timeline::input_completed(1);
                if !next_frame(wcx).await {
                    invalid_run(wcx, "navigation_setup_timeout").await;
                }
                preparation.push((op_index, timeline::finish(Instant::now())));
                clear_frame_origin();
            }
            timeline::begin("settle", epoch, window_id);
            wcx.background_executor().timer(SETTLE).await;
            let settle_deadline = Instant::now() + WAIT_CAP;
            loop {
                let pending = wcx
                    .update(|_, cx| stamp(&shell, cx))
                    .ok()
                    .flatten()
                    .is_none_or(|stamp| stamp.pending_visual);
                if !pending {
                    break;
                }
                if !next_frame_until(wcx, settle_deadline).await {
                    invalid_run(wcx, "preparation_pending_visual_timeout").await;
                }
            }
            preparation.push((op_index, timeline::finish(Instant::now())));
            clear_frame_origin();

            let dispatched = wcx.update(|window, cx| {
                let before = stamp(&shell, cx)?;
                let mut keys = Vec::with_capacity(op.keys().len().max(op.notches()));
                let renders_before = FRAME_STARTS.load(Ordering::Relaxed);
                EPOCH.store(epoch, Ordering::Relaxed);
                let t0 = timeline::begin(if warm { "warmup" } else { "sample" }, epoch, window_id);
                match op {
                    op if op.navigation() => {
                        let key_start = Instant::now();
                        navigation::dispatch(
                            &shell,
                            op,
                            rep,
                            navigation_targets.as_ref()?,
                            window,
                            cx,
                        );
                        let end = Instant::now();
                        timeline::input_completed(1);
                        keys.push(KeySample {
                            key: op.name(),
                            sequence: 1,
                            start_ms: (key_start - t0).as_secs_f64() * 1000.0,
                            end_ms: (end - t0).as_secs_f64() * 1000.0,
                            dispatch_ms: (end - key_start).as_secs_f64() * 1000.0,
                            sync_renders: FRAME_STARTS.load(Ordering::Relaxed) - renders_before,
                        });
                    }
                    Op::ScrollNotch | Op::ScrollBurst => {
                        for index in 0..op.notches() {
                            let key_start = Instant::now();
                            let key_renders = FRAME_STARTS.load(Ordering::Relaxed);
                            window.dispatch_event(PlatformInput::Scroll(wheel(centre)), cx);
                            let end = Instant::now();
                            timeline::input_completed(index + 1);
                            keys.push(KeySample {
                                key: "wheel",
                                sequence: index + 1,
                                start_ms: (key_start - t0).as_secs_f64() * 1000.0,
                                end_ms: (end - t0).as_secs_f64() * 1000.0,
                                dispatch_ms: (end - key_start).as_secs_f64() * 1000.0,
                                sync_renders: FRAME_STARTS.load(Ordering::Relaxed) - key_renders,
                            });
                        }
                    }
                    _ => {
                        for (index, source) in op.keys().iter().enumerate() {
                            let key_renders = FRAME_STARTS.load(Ordering::Relaxed);
                            let key_start = Instant::now();
                            let keystroke =
                                Keystroke::parse_with_os(source, host_operating_system())
                                    .expect("valid benchmark keystroke");
                            window.dispatch_keystroke(keystroke, cx);
                            let end = Instant::now();
                            timeline::input_completed(index + 1);
                            keys.push(KeySample {
                                key: source,
                                sequence: index + 1,
                                start_ms: (key_start - t0).as_secs_f64() * 1000.0,
                                end_ms: (end - t0).as_secs_f64() * 1000.0,
                                dispatch_ms: (end - key_start).as_secs_f64() * 1000.0,
                                sync_renders: FRAME_STARTS.load(Ordering::Relaxed) - key_renders,
                            });
                        }
                    }
                }
                let t_dispatch = Instant::now();
                let target = stamp(&shell, cx)?;
                let sync_renders = FRAME_STARTS.load(Ordering::Relaxed) - renders_before;
                Some((t0, t_dispatch, before, target, keys, sync_renders))
            });
            let Ok(Some((t0, t_dispatch, before, target, keys, sync_renders))) = dispatched else {
                invalid_run(wcx, "dispatch_window_closed").await;
            };

            let state = Rc::new(Cell::new(0u8));
            let times = Rc::new(Cell::new(None));
            let frame_times = Rc::clone(&times);
            let response = Rc::clone(&state);
            wcx.on_next_frame(move |window, _| {
                timeline::frame_boundary();
                let t1 = Instant::now();
                let next = Rc::clone(&response);
                window.on_next_frame(move |_, _| {
                    timeline::frame_boundary();
                    frame_times.set(Some((t1, Instant::now())));
                    next.set(2);
                });
                response.set(1);
            });
            await_frames(&state, wcx).await;
            if state.get() != 2 {
                invalid_run(wcx, "sample_frame_timeout").await;
            }
            // Deferred navigation can update the cursor only during prepaint.
            // Wait for that work and a frame containing its resulting state,
            // including any later caret-follow scroll. Never freeze the target
            // at dispatch return or equate callback 2 with paint completion.
            let mut observation_callbacks = 2;
            let deadline = t0 + WAIT_CAP;
            let after = loop {
                let Some(after) = wcx.update(|_, cx| stamp(&shell, cx)).ok().flatten() else {
                    invalid_run(wcx, "sample_window_closed").await;
                };
                let response =
                    timeline::observe_response(&before.visual, &after.visual, op.notches() > 0);
                let navigation_ready = navigation_targets.as_ref().is_none_or(|targets| {
                    wcx.update(|_, cx| {
                        navigation::evidence(&shell, op, rep, targets, cx)["valid"] == true
                    })
                    .unwrap_or(false)
                });
                let complete = !after.pending_visual
                    && navigation_ready
                    && (response.status == "no_visual_change"
                        || (response.status == "matched" && response.present_end_ms.is_some()));
                if complete || Instant::now() >= deadline || response.status == "invalid_timeline" {
                    break after;
                }
                if !next_frame_until(wcx, deadline).await {
                    break after;
                }
                observation_callbacks += 1;
            };
            let mut scope = timeline::finish(Instant::now());
            if after.pending_visual {
                scope.invalid = Some("pending_visual_timeout");
            }
            let navigation = navigation_targets.as_ref().map(|targets| {
                wcx.update(|_, cx| navigation::evidence(&shell, op, rep, targets, cx))
                    .unwrap_or(serde_json::Value::Null)
            });
            if navigation.as_ref().is_some_and(|e| e["valid"] != true) {
                scope.invalid = Some("navigation_target_not_visible_or_incorrect");
            }
            EPOCH.store(0, Ordering::Relaxed);
            clear_frame_origin();
            let (t1, t2) = times.get().expect("two observed callbacks");
            let response = scope.response(&before.visual, &after.visual, op.notches() > 0);
            let frame_start = response
                .frame
                .or_else(|| scope.first_painted_frame())
                .and_then(|id| scope.frame_start_ms(id));
            let pickup_ms = (t1 - t0).as_secs_f64() * 1000.0;
            let callback2_ms = (t2 - t0).as_secs_f64() * 1000.0;
            samples.borrow_mut().push(Sample {
                op: op_index,
                epoch,
                scope,
                before: before.visual.clone(),
                target: after.visual.clone(),
                dispatch_target: target.visual,
                pending_after_dispatch: target.pending_visual,
                observation_callbacks,
                response,
                dispatch_ms: (t_dispatch - t0).as_secs_f64() * 1000.0,
                pickup_ms,
                period_ms: (t2 - t1).as_secs_f64() * 1000.0,
                // Signed offsets retain synchronous frames before callback 1.
                pre_draw_ms: frame_start.map(|ms| ms - pickup_ms).unwrap_or(f64::NAN),
                post_draw_ms: frame_start.map(|ms| callback2_ms - ms).unwrap_or(f64::NAN),
                moved: before != after,
                rebuilds: after.rebuilds.saturating_sub(before.rebuilds),
                rev_before: before.revision,
                rev_after: after.revision,
                clip_writes: after
                    .clipboard_writes
                    .saturating_sub(before.clipboard_writes),
                clip_bytes: after.clipboard_bytes.saturating_sub(before.clipboard_bytes),
                keys,
                sync_renders,
                navigation,
            });
        }
        op_loop_ms
            .borrow_mut()
            .push((op_index, op_started.elapsed().as_secs_f64() * 1000.0));
    }

    wcx.background_executor().timer(SETTLE).await;
    if COST_OVERFLOW.load(Ordering::Relaxed) {
        invalid_run(wcx, "cost_capacity_exceeded").await;
    }
    {
        let render = RENDER_END.lock().unwrap_or_else(|e| e.into_inner());
        let prepaint_start = PREPAINT_START.lock().unwrap_or_else(|e| e.into_inner());
        let prepaint_end = PREPAINT_END.lock().unwrap_or_else(|e| e.into_inner());
        let paint_start = PAINT_START.lock().unwrap_or_else(|e| e.into_inner());
        let paint_end = PAINT_END.lock().unwrap_or_else(|e| e.into_inner());
        let paint_dur = PAINT_DUR.lock().unwrap_or_else(|e| e.into_inner());
        let status = STATUS_DUR.lock().unwrap_or_else(|e| e.into_inner());
        let pre_build = PRE_BUILD.lock().unwrap_or_else(|e| e.into_inner());
        let engine = ENGINE_DUR.lock().unwrap_or_else(|e| e.into_inner());
        let assemble = ASSEMBLE_DUR.lock().unwrap_or_else(|e| e.into_inner());
        let geometry = GEOMETRY_DUR.lock().unwrap_or_else(|e| e.into_inner());
        let changes = CHANGES_DUR.lock().unwrap_or_else(|e| e.into_inner());
        let block_edit = BLOCK_EDIT_DUR.lock().unwrap_or_else(|e| e.into_inner());
        let stabilise = STABILISE_DUR.lock().unwrap_or_else(|e| e.into_inner());
        let caret = CARET_DUR.lock().unwrap_or_else(|e| e.into_inner());
        let paste_read = PASTE_READ.lock().unwrap_or_else(|e| e.into_inner());
        let paste_apply = PASTE_APPLY.lock().unwrap_or_else(|e| e.into_inner());
        let paste_note = PASTE_NOTE.lock().unwrap_or_else(|e| e.into_inner());
        let clip_write = CLIP_WRITE.lock().unwrap_or_else(|e| e.into_inner());
        let copy_body = COPY_BODY.lock().unwrap_or_else(|e| e.into_inner());
        report(
            &samples.borrow(),
            &op_loop_ms.borrow(),
            &render,
            &prepaint_start,
            &prepaint_end,
            &paint_start,
            &paint_end,
            &paint_dur,
            &status,
            &pre_build,
            &engine,
            &assemble,
            &geometry,
            &changes,
            &block_edit,
            &stabilise,
            &caret,
            &paste_read,
            &paste_apply,
            &paste_note,
            &clip_write,
            &copy_body,
        );
    }
    for (op, scope) in &preparation {
        emit(&format!(
            "interact scope {}",
            serde_json::json!({
                "schema":3, "op":OPS[*op].name(), "timeline":scope.json(),
            })
        ));
    }
    let invalid = preparation
        .iter()
        .find_map(|(_, scope)| scope.invalid)
        .or_else(|| {
            samples.borrow().iter().find_map(|sample| {
                sample
                    .scope
                    .invalid
                    .or_else(|| match sample.response.status {
                        "matched" if sample.response.present_end_ms.is_none() => {
                            Some("missing_target_present")
                        }
                        "missing_target_frame" => Some("missing_target_frame"),
                        _ => None,
                    })
            })
        });
    if let Some(reason) = invalid {
        invalid_run(wcx, reason).await;
    }
    emit("interact complete schema=3");
    wcx.background_executor().timer(FLUSH).await;
    std::process::exit(0);
}

fn percentile(values: &mut [f64], p: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let index = (((values.len() - 1) as f64) * p).round() as usize;
    values[index]
}

fn push_stats(out: &mut String, name: &str, values: &mut [f64]) {
    out.push_str(&format!(
        " {name}_p50={:.3} {name}_p95={:.3} {name}_p99={:.3} {name}_max={:.3}",
        percentile(values, 0.5),
        percentile(values, 0.95),
        percentile(values, 0.99),
        percentile(values, 1.0)
    ));
}

fn nth_at(costs: &[Cost], epoch: u64, ordinal: usize) -> Option<f64> {
    costs
        .iter()
        .filter(|cost| cost.epoch == epoch)
        .nth(ordinal)
        .map(|cost| cost.ms)
}

fn at_frame(costs: &[Cost], epoch: u64, frame: u64) -> Option<f64> {
    let mut found = costs
        .iter()
        .filter(|cost| cost.epoch == epoch && cost.frame == frame);
    let first = found.next()?.ms;
    if found.next().is_some() {
        return None;
    }
    Some(first)
}

fn sum_at_frame(costs: &[Cost], epoch: u64, frame: u64) -> Option<f64> {
    let mut matching = costs
        .iter()
        .filter(|c| c.epoch == epoch && c.frame == frame);
    let first = matching.next()?.ms;
    Some(matching.fold(first, |sum, cost| sum + cost.ms))
}

fn marks_for(epoch: u64, frame: u64, spans: &Spans<'_>) -> Option<Marks> {
    let render = at_frame(spans.render, epoch, frame)?;
    let prepaint_start = at_frame(spans.prepaint_start, epoch, frame)?;
    let prepaint_end = at_frame(spans.prepaint_end, epoch, frame)?;
    let paint_start = at_frame(spans.paint_start, epoch, frame)?;
    let paint_end = at_frame(spans.paint_end, epoch, frame)?;
    let paint = at_frame(spans.paint_dur, epoch, frame)?;
    if prepaint_start < render
        || prepaint_end < prepaint_start
        || paint_start < prepaint_end
        || paint_end < paint_start
    {
        return None;
    }
    Some(Marks {
        render,
        to_prepaint: prepaint_start - render,
        prepaint: prepaint_end - prepaint_start,
        gap: paint_start - prepaint_end,
        paint,
        draw: paint_end,
    })
}

struct Spans<'a> {
    render: &'a [Cost],
    prepaint_start: &'a [Cost],
    prepaint_end: &'a [Cost],
    paint_start: &'a [Cost],
    paint_end: &'a [Cost],
    paint_dur: &'a [Cost],
    status: &'a [Cost],
    pre_build: &'a [Cost],
    engine: &'a [Cost],
    assemble: &'a [Cost],
    geometry: &'a [Cost],
    changes: &'a [Cost],
    block_edit: &'a [Cost],
    stabilise: &'a [Cost],
    caret: &'a [Cost],
    paste_read: &'a [Cost],
    paste_apply: &'a [Cost],
    paste_note: &'a [Cost],
    clip_write: &'a [Cost],
    copy_body: &'a [Cost],
}

fn sample_record(sample: &Sample, spans: &Spans<'_>) -> serde_json::Value {
    // Parallel frame IDs preserve cost-array compatibility without combining frames.
    let mut costs = serde_json::Map::new();
    let mut cost_frames = serde_json::Map::new();
    for (name, values) in [
        ("render", spans.render),
        ("prepaint_start", spans.prepaint_start),
        ("prepaint_end", spans.prepaint_end),
        ("paint_start", spans.paint_start),
        ("paint_end", spans.paint_end),
        ("paint", spans.paint_dur),
        ("status", spans.status),
        ("pre_build", spans.pre_build),
        ("engine", spans.engine),
        ("assemble", spans.assemble),
        ("geometry", spans.geometry),
        ("changes", spans.changes),
        ("block_edit", spans.block_edit),
        ("stabilise", spans.stabilise),
        ("caret", spans.caret),
        ("clip_read", spans.paste_read),
        ("clip_apply", spans.paste_apply),
        ("clip_note", spans.paste_note),
        ("clip_write", spans.clip_write),
        ("copy_body", spans.copy_body),
    ] {
        cost_frames.insert(
            name.into(),
            serde_json::json!(
                values
                    .iter()
                    .filter(|cost| cost.epoch == sample.epoch)
                    .map(|cost| if cost.frame == 0 {
                        None
                    } else {
                        Some(cost.frame)
                    })
                    .collect::<Vec<_>>()
            ),
        );
        costs.insert(
            name.into(),
            serde_json::json!(
                values
                    .iter()
                    .filter(|cost| cost.epoch == sample.epoch)
                    .map(|cost| cost.ms)
                    .collect::<Vec<_>>()
            ),
        );
    }
    serde_json::json!({
        "schema": 3,
        "measurement_revision": 3,
        "phase": sample.scope.phase,
        "instrumentation": "cpu_and_present",
        "before": sample.before.json(),
        "target": sample.target.json(),
        "dispatch_state": sample.dispatch_target.json(),
        "pending_after_dispatch": sample.pending_after_dispatch,
        "observation_callbacks": sample.observation_callbacks,
        "response": sample.response.json(),
        "timeline": sample.scope.json(),
        "op": OPS[sample.op].name(),
        "epoch": sample.epoch,
        "dispatch_ms": sample.dispatch_ms,
        "pickup_ms": sample.pickup_ms,
        "period_ms": sample.period_ms,
        "pre_draw_ms": sample.pre_draw_ms,
        "post_draw_ms": sample.post_draw_ms,
        "moved": sample.moved,
        "rebuilt": sample.rebuilds,
        "revision_before": sample.rev_before,
        "revision_after": sample.rev_after,
        "clip_writes": sample.clip_writes,
        "clip_bytes": sample.clip_bytes,
        "sync_renders": sample.sync_renders,
        "navigation": sample.navigation,
        "keys": sample.keys.iter().map(|key| serde_json::json!({
            "key": key.key, "sequence":key.sequence, "start_ms":key.start_ms, "end_ms":key.end_ms, "dispatch_ms": key.dispatch_ms, "sync_renders": key.sync_renders,
        })).collect::<Vec<_>>(),
        "costs_ms": costs,
        "cost_frame_ids": cost_frames,
    })
}

#[allow(clippy::too_many_arguments)]
fn report(
    samples: &[Sample],
    op_loop_ms: &[(usize, f64)],
    render: &[Cost],
    prepaint_start: &[Cost],
    prepaint_end: &[Cost],
    paint_start: &[Cost],
    paint_end: &[Cost],
    paint_dur: &[Cost],
    status: &[Cost],
    pre_build: &[Cost],
    engine: &[Cost],
    assemble: &[Cost],
    geometry: &[Cost],
    changes: &[Cost],
    block_edit: &[Cost],
    stabilise: &[Cost],
    caret: &[Cost],
    paste_read: &[Cost],
    paste_apply: &[Cost],
    paste_note: &[Cost],
    clip_write: &[Cost],
    copy_body: &[Cost],
) {
    let spans = Spans {
        render,
        prepaint_start,
        prepaint_end,
        paint_start,
        paint_end,
        paint_dur,
        status,
        pre_build,
        engine,
        assemble,
        geometry,
        changes,
        block_edit,
        stabilise,
        caret,
        paste_read,
        paste_apply,
        paste_note,
        clip_write,
        copy_body,
    };

    for (op_index, op) in OPS.iter().copied().enumerate() {
        if !samples.iter().any(|sample| sample.op == op_index) {
            continue;
        }
        let mut cpu_response = Vec::new();
        let mut present_start = Vec::new();
        let mut present_end = Vec::new();
        let mut no_visual_change = 0;
        let mut missing_target = 0;
        let mut dispatch: Vec<f64> = Vec::new();
        let mut pickup: Vec<f64> = Vec::new();
        let mut period: Vec<f64> = Vec::new();
        let mut render_ms: Vec<f64> = Vec::new();
        let mut to_prepaint_ms: Vec<f64> = Vec::new();
        let mut prepaint_ms: Vec<f64> = Vec::new();
        let mut gap_ms: Vec<f64> = Vec::new();
        let mut paint_ms: Vec<f64> = Vec::new();
        let mut draw_ms: Vec<f64> = Vec::new();
        let mut pre_draw_ms: Vec<f64> = Vec::new();
        let mut after_paint_ms: Vec<f64> = Vec::new();
        let mut status_ms: Vec<f64> = Vec::new();
        let mut pre_build_ms: Vec<f64> = Vec::new();
        let mut engine_ms: Vec<f64> = Vec::new();
        let mut assemble_ms: Vec<f64> = Vec::new();
        let mut geometry_ms: Vec<f64> = Vec::new();
        let mut changes_ms: Vec<f64> = Vec::new();
        let mut block_edit_ms: Vec<f64> = Vec::new();
        let mut stabilise_ms: Vec<f64> = Vec::new();
        let mut caret_ms: Vec<f64> = Vec::new();
        let mut paste_read_ms: Vec<f64> = Vec::new();
        let mut paste_apply_ms: Vec<f64> = Vec::new();
        let mut paste_note_ms: Vec<f64> = Vec::new();
        let mut clip_write_ms: Vec<f64> = Vec::new();
        let mut copy_body_ms = Vec::new();
        let mut select_key_ms = Vec::new();
        let mut copy_key_ms = Vec::new();
        let mut sync_renders = 0u64;
        let mut double_render_samples = 0usize;
        let mut moved = 0usize;
        let mut rebuilt = 0usize;
        let mut marks = 0usize;
        let mut rev_start = None;
        let mut rev_end = None;
        let mut clip_writes = 0u64;
        let mut clip_bytes = 0usize;
        for sample in samples
            .iter()
            .filter(|sample| sample.op == op_index && sample.scope.phase == "sample")
        {
            cpu_response.extend(sample.response.cpu_ms);
            present_start.extend(sample.response.present_start_ms);
            present_end.extend(sample.response.present_end_ms);
            no_visual_change += usize::from(sample.response.status == "no_visual_change");
            missing_target += usize::from(!matches!(
                sample.response.status,
                "matched" | "no_visual_change"
            ));
            sync_renders += sample.sync_renders;
            double_render_samples += usize::from(sample.sync_renders > 1);
            for key in &sample.keys {
                match key.key {
                    "ctrl-shift-right" => select_key_ms.push(key.dispatch_ms),
                    "ctrl-c" => copy_key_ms.push(key.dispatch_ms),
                    _ => {}
                }
            }
            dispatch.push(sample.dispatch_ms);
            pickup.push(sample.pickup_ms);
            period.push(sample.period_ms);
            clip_writes += sample.clip_writes;
            clip_bytes = clip_bytes.max(sample.clip_bytes);
            if rev_start.is_none() {
                rev_start = Some(sample.rev_before);
            }
            rev_end = Some(sample.rev_after);
            if sample.moved {
                moved += 1;
            }
            if sample.rebuilds > 0 {
                rebuilt += 1;
            }
            let frame_id = sample
                .response
                .frame
                .or_else(|| sample.scope.first_painted_frame());
            if let Some(mark) = frame_id.and_then(|id| marks_for(sample.epoch, id, &spans)) {
                marks += 1;
                render_ms.push(mark.render);
                to_prepaint_ms.push(mark.to_prepaint);
                prepaint_ms.push(mark.prepaint);
                gap_ms.push(mark.gap);
                paint_ms.push(mark.paint);
                draw_ms.push(mark.draw);
                if sample.post_draw_ms.is_finite() {
                    after_paint_ms.push(sample.post_draw_ms - mark.draw);
                }
            }
            if sample.pre_draw_ms.is_finite() {
                pre_draw_ms.push(sample.pre_draw_ms);
            }
            if let Some(ms) = frame_id.and_then(|id| at_frame(spans.status, sample.epoch, id)) {
                status_ms.push(ms);
            }
            if let Some(ms) = frame_id.and_then(|id| {
                spans
                    .pre_build
                    .iter()
                    .find(|c| c.epoch == sample.epoch && c.frame == id)
                    .map(|c| c.ms)
            }) {
                pre_build_ms.push(ms);
            }
            if let Some(ms) = frame_id.and_then(|id| sum_at_frame(spans.engine, sample.epoch, id)) {
                engine_ms.push(ms);
            }
            if let Some(ms) = frame_id.and_then(|id| sum_at_frame(spans.assemble, sample.epoch, id))
            {
                assemble_ms.push(ms);
            }
            if let Some(ms) = frame_id.and_then(|id| sum_at_frame(spans.geometry, sample.epoch, id))
            {
                geometry_ms.push(ms);
            }
            if let Some(ms) = frame_id.and_then(|id| sum_at_frame(spans.changes, sample.epoch, id))
            {
                changes_ms.push(ms);
            }
            if let Some(ms) =
                frame_id.and_then(|id| sum_at_frame(spans.block_edit, sample.epoch, id))
            {
                block_edit_ms.push(ms);
            }
            if let Some(ms) =
                frame_id.and_then(|id| sum_at_frame(spans.stabilise, sample.epoch, id))
            {
                stabilise_ms.push(ms);
            }
            if let Some(ms) = frame_id.and_then(|id| sum_at_frame(spans.caret, sample.epoch, id)) {
                caret_ms.push(ms);
            }
            if let Some(ms) = nth_at(spans.paste_read, sample.epoch, 0) {
                paste_read_ms.push(ms);
            }
            if let Some(ms) = nth_at(spans.paste_apply, sample.epoch, 0) {
                paste_apply_ms.push(ms);
            }
            if let Some(ms) = nth_at(spans.paste_note, sample.epoch, 0) {
                paste_note_ms.push(ms);
            }
            if let Some(ms) = nth_at(spans.clip_write, sample.epoch, 0) {
                clip_write_ms.push(ms);
            }
            if let Some(ms) = nth_at(spans.copy_body, sample.epoch, 0) {
                copy_body_ms.push(ms);
            }
        }

        let reps = pickup.len();
        let loop_ms = op_loop_ms
            .iter()
            .find(|(index, _)| *index == op_index)
            .map(|(_, ms)| *ms)
            .unwrap_or(f64::NAN);
        let mut line = format!(
            "interact op={} reps={reps} moved={moved}/{reps} rebuilt={rebuilt}/{reps} loop_ms={loop_ms:.0} rev={}->{} clip={clip_writes}w/{clip_bytes}b",
            op.name(),
            rev_start.unwrap_or(0),
            rev_end.unwrap_or(0),
        );
        line.push_str(&format!(" schema=3 cpu_samples={} present_samples={} no_visual_change={no_visual_change} missing_target={missing_target}", cpu_response.len(), present_end.len()));
        push_stats(&mut line, "input_to_editor_cpu_paint", &mut cpu_response);
        push_stats(&mut line, "input_to_present_start", &mut present_start);
        push_stats(&mut line, "input_to_present_end", &mut present_end);
        push_stats(&mut line, "dispatch", &mut dispatch);
        push_stats(&mut line, "pickup", &mut pickup);
        push_stats(&mut line, "period", &mut period);
        push_stats(&mut line, "pre_draw", &mut pre_draw_ms);
        push_stats(&mut line, "render", &mut render_ms);
        push_stats(&mut line, "to_prepaint", &mut to_prepaint_ms);
        push_stats(&mut line, "prepaint", &mut prepaint_ms);
        push_stats(&mut line, "gap", &mut gap_ms);
        push_stats(&mut line, "paint", &mut paint_ms);
        push_stats(&mut line, "draw", &mut draw_ms);
        push_stats(&mut line, "after_paint", &mut after_paint_ms);
        push_stats(&mut line, "status", &mut status_ms);
        push_stats(&mut line, "pre_build", &mut pre_build_ms);
        push_stats(&mut line, "engine", &mut engine_ms);
        push_stats(&mut line, "assemble", &mut assemble_ms);
        push_stats(&mut line, "geometry", &mut geometry_ms);
        push_stats(&mut line, "changes", &mut changes_ms);
        push_stats(&mut line, "block_edit", &mut block_edit_ms);
        push_stats(&mut line, "stabilise", &mut stabilise_ms);
        push_stats(&mut line, "caret", &mut caret_ms);
        push_stats(&mut line, "clip_read", &mut paste_read_ms);
        push_stats(&mut line, "clip_apply", &mut paste_apply_ms);
        push_stats(&mut line, "clip_note", &mut paste_note_ms);
        push_stats(&mut line, "clip_write", &mut clip_write_ms);
        push_stats(&mut line, "select_key", &mut select_key_ms);
        push_stats(&mut line, "copy_key", &mut copy_key_ms);
        push_stats(&mut line, "copy_body", &mut copy_body_ms);
        emit(&format!(
            "{line} frames={reps} marks={marks} status={} sync_renders={sync_renders} multi_render_samples={double_render_samples}",
            status_ms.len()
        ));
        for sample in samples.iter().filter(|sample| sample.op == op_index) {
            emit(&format!(
                "interact {} {}",
                if sample.scope.phase == "sample" {
                    "sample"
                } else {
                    "warmup"
                },
                sample_record(sample, &spans)
            ));
        }
    }
}

#[cfg(test)]
mod tests;
