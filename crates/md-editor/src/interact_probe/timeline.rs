//! Per-scope, per-frame observations. All timestamps use the same monotonic clock.
use std::cell::RefCell;
use std::time::Instant;

use gpui::{App, Window};
use serde_json::{Value, json};

use crate::view::EditorView;

const FRAME_CAP: usize = 64;
const SCHEDULE_CAP: usize = 512;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct VisualState {
    wells: Vec<(u32, f64, f64)>,
    document: u64,
    revision: u64,
    cursor: (u32, usize),
    selection: Option<((u32, usize), (u32, usize))>,
    scroll: f64,
    resolved_scroll: f64,
    density: f64,
}

impl VisualState {
    pub(crate) fn read(view: &EditorView) -> Self {
        let state = &view.state;
        Self {
            wells: view.probe_well_offsets(),
            document: state.doc.identity(),
            revision: state.doc.document.revision(),
            cursor: (state.cursor.block, state.cursor.offset),
            selection: state
                .selection
                .map(|(a, b)| ((a.block, a.offset), (b.block, b.offset))),
            scroll: state.scroll,
            resolved_scroll: state.resolved_top,
            density: state.theme.edge_scale,
        }
    }

    #[cfg(test)]
    pub(in crate::interact_probe) fn test_state() -> Self {
        Self {
            wells: Vec::new(),
            document: 1,
            revision: 1,
            cursor: (0, 0),
            selection: None,
            scroll: 0.0,
            resolved_scroll: 0.0,
            density: 1.0,
        }
    }

    fn content_eq(&self, other: &Self) -> bool {
        self.wells == other.wells
            && self.document == other.document
            && self.revision == other.revision
            && self.cursor == other.cursor
            && self.selection == other.selection
            && self.density == other.density
    }

    pub(super) fn json(&self) -> Value {
        json!({"well_scroll":self.wells,"document":self.document,"revision":self.revision,"cursor":self.cursor,
            "selection":self.selection,"requested_scroll":self.scroll,"resolved_scroll":self.resolved_scroll,"density":self.density})
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FrameToken(pub(super) u64);

#[derive(Debug)]
pub(super) struct Frame {
    id: FrameToken,
    outline_current: Option<u32>,
    start: Instant,
    origin: &'static str,
    input_step: usize,
    prepaint: Option<Instant>,
    state: Option<VisualState>,
    paint_end: Option<Instant>,
    needs_followup: Option<bool>,
    resolved_scroll: Option<f64>,
    presentation: Option<Presentation>,
}

#[derive(Clone, Copy, Debug)]
struct Presentation {
    signal_at: Option<Instant>,
    draw_start: Instant,
    draw_end: Instant,
    start: Instant,
    end: Instant,
}

#[derive(Debug)]
struct PlatformSignal {
    at: Option<Instant>,
    handled: Instant,
    source: &'static str,
}

#[derive(Debug)]
struct FrameSkip {
    at: Instant,
    reason: &'static str,
}

#[derive(Debug)]
pub(super) struct Scope {
    pub phase: &'static str,
    pub epoch: u64,
    start: Instant,
    window: u64,
    end: Option<Instant>,
    step: usize,
    pub frames: Vec<Frame>,
    signals: Vec<PlatformSignal>,
    skips: Vec<FrameSkip>,
    pub invalid: Option<&'static str>,
    required_outline: Option<u32>,
}

impl Scope {
    pub(super) fn new(phase: &'static str, epoch: u64, start: Instant, window: u64) -> Self {
        Self {
            phase,
            epoch,
            start,
            window,
            end: None,
            step: 0,
            frames: Vec::with_capacity(8),
            signals: Vec::new(),
            skips: Vec::new(),
            invalid: None,
            required_outline: None,
        }
    }

    fn frame(&mut self, id: FrameToken, at: Instant, origin: &'static str) -> Option<FrameToken> {
        if self.frames.len() >= FRAME_CAP {
            self.invalid = Some("frame_capacity_exceeded");
            return None;
        }
        self.frames.push(Frame {
            id,
            outline_current: None,
            start: at,
            origin,
            input_step: self.step,
            prepaint: None,
            state: None,
            paint_end: None,
            needs_followup: None,
            resolved_scroll: None,
            presentation: None,
        });
        Some(id)
    }

    fn painted(
        &mut self,
        token: FrameToken,
        at: Instant,
        resolved_scroll: f64,
        needs_followup: bool,
    ) {
        let Some(frame) = self.frames.iter_mut().find(|f| f.id == token) else {
            return;
        };
        if frame.paint_end.is_some()
            || frame.prepaint.is_none_or(|prepaint| at < prepaint)
            || at < frame.start
        {
            self.invalid = Some("invalid_frame_order");
            return;
        }
        frame.paint_end = Some(at);
        frame.needs_followup = Some(needs_followup);
        frame.resolved_scroll = Some(resolved_scroll);
    }

    fn present(&mut self, window: u64, p: Presentation) {
        if window != self.window {
            return;
        }
        if !(p.signal_at.is_none_or(|signal| signal <= p.draw_start)
            && p.draw_start <= p.draw_end
            && p.draw_end <= p.start
            && p.start <= p.end)
        {
            self.invalid = Some("invalid_present_order");
            return;
        }
        // Match by the actual Window::draw interval, never by the nearest callback.
        // A synchronous draw superseded before present deliberately stays unpresented.
        for frame in &mut self.frames {
            if frame.start >= p.draw_start && frame.paint_end.is_some_and(|end| end <= p.draw_end) {
                if frame.presentation.is_some() {
                    self.invalid = Some("duplicate_present");
                }
                frame.presentation = Some(p);
            }
        }
    }

    fn signal(&mut self, window: u64, signal: PlatformSignal) {
        // A drain may include a foreground turn that began before this scope.
        // Keep an earlier producer timestamp when handling belongs to this scope.
        if window != self.window || signal.handled < self.start {
            return;
        }
        if signal.at.is_some_and(|at| at > signal.handled)
            || self
                .signals
                .last()
                .is_some_and(|last| last.handled > signal.handled)
        {
            self.invalid = Some("invalid_platform_signal_order");
        } else if self.signals.len() >= SCHEDULE_CAP {
            self.invalid = Some("platform_signal_capacity_exceeded");
        } else {
            self.signals.push(signal);
        }
    }

    fn skip(&mut self, window: u64, at: Instant, reason: &'static str) {
        if window != self.window || at < self.start {
            return;
        }
        if self.skips.len() >= SCHEDULE_CAP {
            self.invalid = Some("frame_skip_capacity_exceeded");
        } else {
            self.skips.push(FrameSkip { at, reason });
        }
    }

    fn journal_entry(&mut self, entry: gpui::profiler::journal::ForegroundJournalEntry) {
        use gpui::profiler::journal::{
            ForegroundJournalEntry as Entry, FrameSkipReason, IntervalBoundary,
        };
        match entry {
            Entry::PlatformSignal(signal) => self.signal(
                signal.window_id.as_u64(),
                PlatformSignal {
                    at: signal.signal_at,
                    handled: signal.handled_at,
                    source: match signal.source {
                        gpui::FrameRequestSource::NativeCallback => "native_callback",
                        gpui::FrameRequestSource::LocalSchedule => "local_schedule",
                    },
                },
            ),
            Entry::Boundary(IntervalBoundary::Presented(p)) => self.present(
                p.frame.window_id.as_u64(),
                Presentation {
                    signal_at: p.frame.signal_at,
                    draw_start: p.frame.draw_start,
                    draw_end: p.frame.draw_end,
                    start: p.presentation.present_start,
                    end: p.presentation.present_end,
                },
            ),
            Entry::Boundary(IntervalBoundary::FrameSkipped(skip)) => self.skip(
                skip.window_id.as_u64(),
                skip.at,
                match skip.reason {
                    FrameSkipReason::NoRenderNeeded => "no_render_needed",
                    FrameSkipReason::InactiveFrameRateLimit => "inactive_frame_rate_limit",
                    FrameSkipReason::LowPowerFrameRateLimit => "low_power_frame_rate_limit",
                    FrameSkipReason::ThermalFrameRateLimit => "thermal_frame_rate_limit",
                },
            ),
            Entry::ReentrantFrameSkipped { window_id, at } => {
                self.skip(window_id.as_u64(), at, "reentrant_draw")
            }
            Entry::Discontinuity { lost } if lost > 0 => {
                self.invalid = Some("presentation_journal_loss")
            }
            _ => {}
        }
    }

    pub fn response(
        &self,
        before: &VisualState,
        target: &VisualState,
        scroll_op: bool,
    ) -> Response {
        if self.invalid.is_some() {
            return Response {
                status: "invalid_timeline",
                ..Response::default()
            };
        }
        if before == target {
            return Response {
                status: "no_visual_change",
                ..Response::default()
            };
        }
        let matches = |f: &&Frame| {
            f.paint_end.is_some()
                && self
                    .required_outline
                    .is_none_or(|block| f.outline_current == Some(block))
                && f.needs_followup == Some(false)
                && f.input_step > 0
                && f.state.as_ref().is_some_and(|state| {
                    state.content_eq(target)
                        && f.resolved_scroll == Some(target.resolved_scroll)
                        && (!scroll_op || f.input_step == self.step)
                })
        };
        let cpu = self
            .frames
            .iter()
            .filter(matches)
            .min_by_key(|f| f.paint_end);
        let presented = self
            .frames
            .iter()
            .filter(matches)
            .filter(|f| f.presentation.is_some())
            .min_by_key(|f| f.presentation.unwrap().end);
        Response {
            status: if cpu.is_some() {
                "matched"
            } else {
                "missing_target_frame"
            },
            frame: cpu.map(|f| f.id.0),
            cpu_ms: cpu.and_then(|f| f.paint_end).map(|at| ms(at, self.start)),
            presented_frame: presented.map(|f| f.id.0),
            present_start_ms: presented.map(|f| ms(f.presentation.unwrap().start, self.start)),
            present_end_ms: presented.map(|f| ms(f.presentation.unwrap().end, self.start)),
        }
    }

    pub fn frame_start_ms(&self, id: u64) -> Option<f64> {
        self.frames
            .iter()
            .find(|f| f.id.0 == id)
            .map(|f| ms(f.start, self.start))
    }

    pub fn first_painted_frame(&self) -> Option<u64> {
        self.frames
            .iter()
            .find(|f| f.paint_end.is_some())
            .map(|f| f.id.0)
    }

    pub fn json(&self) -> Value {
        json!({"phase":self.phase,"epoch":self.epoch,"window":self.window,
            "duration_ms":self.end.map(|at|ms(at,self.start)),"invalid":self.invalid,
            "scheduling":{
                "enabled":true,
                "signals":self.signals.iter().enumerate().map(|(index,s)|json!({
                    "signal_id":index+1,"signal_ms":s.at.map(|at|signed_ms(at,self.start)),
                    "handled_ms":ms(s.handled,self.start),"source":s.source,
                })).collect::<Vec<_>>(),
                "skips":self.skips.iter().map(|s|json!({
                    "at_ms":ms(s.at,self.start),"reason":s.reason,
                })).collect::<Vec<_>>(),
            },
            "frames":self.frames.iter().map(|f|json!({
                "frame_id":f.id.0,"origin":f.origin,"input_step":f.input_step,
                "outline_current":f.outline_current,
                "render_start_ms":ms(f.start,self.start),
                "prepaint_start_ms":f.prepaint.map(|at|ms(at,self.start)),
                "editor_cpu_paint_end_ms":f.paint_end.map(|at|ms(at,self.start)),
                "needs_followup":f.needs_followup,
                "state":f.state.as_ref().map(VisualState::json),"resolved_scroll":f.resolved_scroll,
                "window_frame_signal_ms":f.presentation.and_then(|p|p.signal_at).map(|at|signed_ms(at,self.start)),
                "window_draw_start_ms":f.presentation.map(|p|ms(p.draw_start,self.start)),
                "window_draw_end_ms":f.presentation.map(|p|ms(p.draw_end,self.start)),
                "present_start_ms":f.presentation.map(|p|ms(p.start,self.start)),
                "present_end_ms":f.presentation.map(|p|ms(p.end,self.start)),
            })).collect::<Vec<_>>()})
    }
}

#[derive(Debug, Default)]
pub(super) struct Response {
    pub status: &'static str,
    pub frame: Option<u64>,
    pub cpu_ms: Option<f64>,
    pub presented_frame: Option<u64>,
    pub present_start_ms: Option<f64>,
    pub present_end_ms: Option<f64>,
}

impl Response {
    pub fn json(&self) -> Value {
        json!({"status":self.status,"frame_id":self.frame,
            "input_to_editor_cpu_paint_ms":self.cpu_ms,"presented_frame_id":self.presented_frame,
            "input_to_present_start_ms":self.present_start_ms,"input_to_present_end_ms":self.present_end_ms,
            "present_status":if self.status=="no_visual_change" {"not_applicable"}
                else if self.present_end_ms.is_some() {"observed"} else {"not_observed"},
            "displayed_ms":Value::Null})
    }
}

fn ms(at: Instant, start: Instant) -> f64 {
    at.duration_since(start).as_secs_f64() * 1000.0
}

fn signed_ms(at: Instant, start: Instant) -> f64 {
    if at >= start {
        ms(at, start)
    } else {
        -ms(start, at)
    }
}

#[derive(Default)]
struct Recorder {
    active: Option<Scope>,
    next_frame: u64,
    pending_root: Option<FrameToken>,
    journal: Option<gpui::profiler::journal::ForegroundJournalCollector>,
}

thread_local! { static RECORDER: RefCell<Recorder> = RefCell::new(Recorder::default()); }

pub(super) fn initialize(cx: &App) {
    RECORDER.with(|r| {
        gpui::profiler::set_trace_enabled(true);
        r.borrow_mut().journal = Some(cx.foreground_journal().collector());
    });
}

pub(super) fn begin(phase: &'static str, epoch: u64, window: u64) -> Instant {
    RECORDER.with(|r| {
        let mut r = r.borrow_mut();
        assert!(r.active.is_none(), "measurement scopes must not overlap");
        if let Some(journal) = &mut r.journal {
            journal.collect_unseen();
        }
        r.pending_root = None;
        r.active = Some(Scope::new(phase, epoch, Instant::now(), window));
        let at = Instant::now();
        r.active.as_mut().unwrap().start = at;
        at
    })
}

// These boundaries run after a synchronous dispatch or before the next draw.
// A root whose editor was cached cannot be carried into a subsequent draw.
pub(super) fn frame_boundary() {
    RECORDER.with(|r| r.borrow_mut().pending_root = None);
    super::clear_frame_origin();
}

pub(super) fn input_completed(step: usize) {
    frame_boundary();
    RECORDER.with(|r| {
        if let Some(scope) = &mut r.borrow_mut().active {
            scope.step = step;
        }
    });
}

pub(super) fn require_outline(block: u32) {
    RECORDER.with(|r| {
        if let Some(scope) = &mut r.borrow_mut().active {
            scope.required_outline = Some(block);
        }
    });
}

pub(super) fn root_start(
    window: &Window,
    at: Instant,
    outline_current: Option<u32>,
) -> Option<FrameToken> {
    RECORDER.with(|r| {
        let mut r = r.borrow_mut();
        let window = window.window_handle().window_id().as_u64();
        if r.active.as_ref()?.window != window {
            return None;
        }
        r.next_frame += 1;
        let id = FrameToken(r.next_frame);
        r.pending_root = r.active.as_mut()?.frame(id, at, "shell_render");
        r.active.as_mut()?.frames.last_mut()?.outline_current = outline_current;
        r.pending_root
    })
}

pub(crate) fn editor_start(window: &Window, view: &EditorView) -> Option<FrameToken> {
    RECORDER.with(|r| {
        let mut r = r.borrow_mut();
        let window = window.window_handle().window_id().as_u64();
        if r.active.as_ref()?.window != window {
            return None;
        }
        let at = Instant::now();
        let pending = r.pending_root.take().is_some_and(|id| {
            r.active
                .as_ref()
                .and_then(|scope| scope.frames.last())
                .is_some_and(|f| f.id == id && f.prepaint.is_none())
        });
        if !pending {
            r.next_frame += 1;
            let id = FrameToken(r.next_frame);
            r.active.as_mut()?.frame(id, at, "editor_prepaint")?;
            super::set_frame_origin(id.0, at);
        }
        let scope = r.active.as_mut()?;
        let step = scope.step;
        let frame = scope.frames.last_mut()?;
        frame.prepaint = Some(at);
        frame.input_step = step;
        frame.state = Some(VisualState::read(view));
        Some(frame.id)
    })
}

pub(crate) fn paint_well_offsets(token: Option<FrameToken>, offsets: Vec<(u32, f64, f64)>) {
    RECORDER.with(|r| {
        if let Some(scope) = &mut r.borrow_mut().active
            && let Some(frame) = scope.frames.iter_mut().find(|f| Some(f.id) == token)
            && let Some(state) = &mut frame.state
        {
            state.wells = offsets;
        }
    });
}

// Keep the original prepaint timestamp/frame ID, but label the geometry that
// was actually built. A prepaint may resolve queued navigation and build again;
// reading live state after applying that input would mislabel an earlier build.
pub(crate) fn editor_built(
    view: &EditorView,
    cursor: md_core::doc::Cursor,
    selection: Option<(md_core::doc::Cursor, md_core::doc::Cursor)>,
) {
    RECORDER.with(|r| {
        let mut r = r.borrow_mut();
        if let Some(frame) = r.active.as_mut().and_then(|scope| scope.frames.last_mut())
            && frame.prepaint.is_some()
            && frame.paint_end.is_none()
        {
            let mut state = VisualState::read(view);
            state.cursor = (cursor.block, cursor.offset);
            state.selection = selection.map(|(a, b)| ((a.block, a.offset), (b.block, b.offset)));
            frame.state = Some(state);
        }
    });
}

pub(crate) fn painted(
    token: Option<FrameToken>,
    at: Instant,
    resolved_scroll: f64,
    needs_followup: bool,
) {
    let Some(token) = token else { return };
    RECORDER.with(|r| {
        if let Some(scope) = &mut r.borrow_mut().active {
            scope.painted(token, at, resolved_scroll, needs_followup);
        }
    });
}

// Cached prepaint state from a different scope must never label a new paint.
pub(crate) fn activate_paint(token: Option<FrameToken>) -> bool {
    RECORDER.with(|r| {
        let r = r.borrow();
        let Some(frame) = r
            .active
            .as_ref()
            .and_then(|scope| scope.frames.iter().find(|f| Some(f.id) == token))
        else {
            return false;
        };
        if frame.paint_end.is_some() {
            return false;
        }
        super::set_frame_origin(frame.id.0, frame.start);
        true
    })
}

impl Recorder {
    fn drain(&mut self) {
        let drained = self
            .journal
            .as_mut()
            .expect("initialized presentation journal")
            .collect_unseen();
        let scope = self.active.as_mut().expect("active scope");
        if drained.lost > 0 {
            scope.invalid = Some("presentation_journal_loss");
        }
        for entry in drained.entries {
            scope.journal_entry(entry);
        }
    }
}

pub(super) fn observe_response(
    before: &VisualState,
    target: &VisualState,
    scroll_op: bool,
) -> Response {
    RECORDER.with(|r| {
        let mut r = r.borrow_mut();
        r.drain();
        r.active
            .as_ref()
            .expect("active scope")
            .response(before, target, scroll_op)
    })
}

pub(super) fn finish(at: Instant) -> Scope {
    RECORDER.with(|r| {
        let mut r = r.borrow_mut();
        r.drain();
        r.pending_root = None;
        let mut scope = r.active.take().expect("active scope");
        scope.end = Some(at);
        scope
    })
}

#[cfg(test)]
mod tests;
