use super::*;
use std::time::Duration;

fn at(scope: &Scope, ms: u64) -> Instant {
    scope.start + Duration::from_millis(ms)
}
fn scope() -> Scope {
    Scope::new("sample", 10, Instant::now(), 1)
}
fn target() -> VisualState {
    VisualState {
        revision: 2,
        cursor: (0, 1),
        ..VisualState::test_state()
    }
}
fn frame(scope: &mut Scope, id: u64, step: usize, state: VisualState, start: u64, end: u64) {
    scope.step = step;
    let token = FrameToken(id);
    scope
        .frame(token, at(scope, start), "shell_render")
        .unwrap();
    let prepaint = at(scope, start + 1);
    let f = scope.frames.last_mut().unwrap();
    f.prepaint = Some(prepaint);
    f.state = Some(state.clone());
    scope.painted(token, at(scope, end), state.scroll, false);
}
fn presentation(
    scope: &Scope,
    draw_start: u64,
    draw_end: u64,
    start: u64,
    end: u64,
) -> Presentation {
    Presentation {
        signal_at: None,
        draw_start: at(scope, draw_start),
        draw_end: at(scope, draw_end),
        start: at(scope, start),
        end: at(scope, end),
    }
}

#[test]
fn input_response_uses_target_frame_and_same_sample_timestamps() {
    let mut s = scope();
    let before = VisualState::test_state();
    frame(&mut s, 1, 0, before.clone(), 1, 3); // dispatch-triggered draw BEFORE the handler
    frame(&mut s, 2, 1, target(), 19, 21);
    let r = s.response(&before, &target(), false);
    assert_eq!(r.status, "matched");
    assert_eq!(r.frame, Some(2));
    assert_eq!(r.cpu_ms, Some(21.0)); // includes the wait, not just the 2 ms draw
    assert!(r.present_end_ms.is_none());
}

#[test]
fn selection_offsets_cursor_and_document_identity_are_required() {
    let mut s = scope();
    let before = VisualState {
        selection: Some(((0, 1), (0, 3))),
        ..VisualState::test_state()
    };
    let target = VisualState {
        cursor: (0, 5),
        selection: Some(((0, 1), (0, 5))),
        ..before.clone()
    };
    frame(&mut s, 1, 1, before.clone(), 1, 3);
    frame(
        &mut s,
        2,
        1,
        VisualState {
            document: 99,
            ..target.clone()
        },
        4,
        6,
    );
    frame(
        &mut s,
        3,
        1,
        VisualState {
            cursor: (0, 4),
            ..target.clone()
        },
        7,
        9,
    );
    assert_eq!(
        s.response(&before, &target, false).status,
        "missing_target_frame"
    );
    frame(&mut s, 4, 1, target.clone(), 10, 12);
    assert_eq!(s.response(&before, &target, false).frame, Some(4));
}

#[test]
fn copy_combination_can_paint_after_selection_before_copy_returns() {
    let mut s = scope();
    let before = VisualState::test_state();
    let selected = VisualState {
        cursor: (0, 8),
        selection: Some(((0, 0), (0, 8))),
        ..before.clone()
    };
    frame(&mut s, 1, 0, before.clone(), 1, 3);
    frame(&mut s, 2, 1, selected.clone(), 4, 6); // synchronous draw at start of Ctrl+C
    s.step = 2;
    assert_eq!(s.response(&before, &selected, false).cpu_ms, Some(6.0));
    assert_eq!(
        s.response(&selected, &selected, false).status,
        "no_visual_change"
    );
}

#[test]
fn present_matches_actual_window_draw_and_can_use_a_later_frame() {
    let mut s = scope();
    frame(&mut s, 1, 1, target(), 2, 4); // superseded without submission
    frame(&mut s, 2, 1, target(), 10, 12);
    let p = presentation(&s, 9, 13, 14, 16);
    s.present(2, p); // another window
    assert!(s.frames[1].presentation.is_none());
    s.present(1, p);
    let r = s.response(&VisualState::test_state(), &target(), false);
    assert_eq!(r.frame, Some(1));
    assert_eq!(r.presented_frame, Some(2));
    assert_eq!(r.cpu_ms, Some(4.0));
    assert_eq!(r.present_start_ms, Some(14.0));
    assert_eq!(r.present_end_ms, Some(16.0));
    assert!(r.json()["displayed_ms"].is_null());
}

#[test]
fn incomplete_frame_and_invalid_timeline_cannot_report_success() {
    let mut s = scope();
    s.frame(FrameToken(1), at(&s, 1), "shell_render");
    assert_eq!(
        s.response(&VisualState::test_state(), &target(), false)
            .status,
        "missing_target_frame"
    );
    s.painted(FrameToken(1), at(&s, 2), 0.0, false); // no prepaint
    assert_eq!(s.invalid, Some("invalid_frame_order"));
    assert!(
        s.response(&VisualState::test_state(), &target(), false)
            .cpu_ms
            .is_none()
    );
    let mut s = scope();
    s.present(1, presentation(&s, 10, 15, 14, 16));
    assert_eq!(s.invalid, Some("invalid_present_order"));
}

#[test]
fn scroll_burst_requires_final_event_when_layout_adjusts_offset() {
    let mut s = scope();
    let before = VisualState::test_state();
    let requested = VisualState {
        scroll: 1000.0,
        resolved_scroll: 980.0,
        ..before.clone()
    };
    frame(
        &mut s,
        1,
        7,
        VisualState {
            scroll: 700.0,
            ..before.clone()
        },
        1,
        3,
    );
    s.step = 8;
    assert_eq!(
        s.response(&before, &requested, true).status,
        "missing_target_frame"
    );
    frame(
        &mut s,
        2,
        8,
        VisualState {
            scroll: 980.0,
            ..before.clone()
        },
        4,
        6,
    );
    assert_eq!(s.response(&before, &requested, true).frame, Some(2));
}

#[test]
fn cached_token_from_previous_scope_is_rejected() {
    RECORDER.with(|r| {
        let mut r = r.borrow_mut();
        let mut reset = scope();
        reset.phase = "reset";
        frame(&mut reset, 41, 0, target(), 1, 3);
        r.active = Some(reset);
        let mut sample = scope();
        frame(&mut sample, 42, 1, target(), 4, 6);
        r.active = Some(sample);
    });
    assert!(!activate_paint(Some(FrameToken(41))));
    painted(Some(FrameToken(41)), Instant::now(), 0.0, false);
    RECORDER.with(|r| {
        let mut r = r.borrow_mut();
        let s = r.active.take().unwrap();
        assert_eq!(s.frames.len(), 1);
        assert!(s.invalid.is_none());
    });
}

#[test]
fn journal_loss_and_capacity_exhaustion_fail_closed() {
    let mut s = scope();
    frame(&mut s, 1, 1, target(), 1, 3);
    s.invalid = Some("presentation_journal_loss");
    assert_eq!(
        s.response(&VisualState::test_state(), &target(), false)
            .status,
        "invalid_timeline"
    );
    let mut s = scope();
    for id in 0..=FRAME_CAP {
        s.frame(FrameToken(id as u64), s.start, "shell_render");
    }
    assert_eq!(s.invalid, Some("frame_capacity_exceeded"));
}

#[test]
fn scrolling_inside_a_code_well_is_a_visual_change() {
    let mut s = scope();
    let before = VisualState::test_state();
    let target = VisualState {
        wells: vec![(7, 0.0, 120.0)],
        ..before
    };
    frame(&mut s, 1, 1, before.clone(), 1, 3);
    assert_eq!(
        s.response(&before, &target, true).status,
        "missing_target_frame"
    );
    frame(&mut s, 2, 1, target.clone(), 4, 6);
    assert_eq!(s.response(&before, &target, true).frame, Some(2));
}

#[test]
fn a_cached_editor_does_not_carry_its_root_into_the_next_dispatch() {
    RECORDER.with(|r| {
        let mut r = r.borrow_mut();
        let mut s = scope();
        s.frame(FrameToken(7), s.start, "shell_render");
        r.active = Some(s);
        r.pending_root = Some(FrameToken(7));
    });
    input_completed(1);
    RECORDER.with(|r| {
        let mut r = r.borrow_mut();
        assert!(r.pending_root.is_none());
        assert_eq!(r.active.take().unwrap().step, 1);
    });
}

#[test]
fn a_frame_that_queued_a_followup_cannot_be_the_final_response() {
    let mut s = scope();
    let before = VisualState::test_state();
    let target = target();
    frame(&mut s, 1, 1, target.clone(), 10, 12);
    s.frames[0].needs_followup = Some(true);
    s.present(1, presentation(&s, 9, 13, 14, 15));
    let incomplete = s.response(&before, &target, false);
    assert_eq!(incomplete.status, "missing_target_frame");
    assert!(incomplete.present_end_ms.is_none());
    frame(&mut s, 2, 1, target.clone(), 26, 28);
    s.present(1, presentation(&s, 25, 29, 30, 31));
    let complete = s.response(&before, &target, false);
    assert_eq!(complete.frame, Some(2));
    assert_eq!(complete.cpu_ms, Some(28.0));
    assert_eq!(complete.present_end_ms, Some(31.0));
}

#[test]
fn scheduling_preserves_missing_and_pre_scope_signals_without_inventing_a_frame() {
    let mut s = scope();
    let old = s.start - Duration::from_millis(3);
    s.signal(
        2,
        PlatformSignal {
            at: Some(old),
            handled: at(&s, 1),
            source: "native_callback",
        },
    );
    s.signal(
        1,
        PlatformSignal {
            at: Some(old),
            handled: old,
            source: "native_callback",
        },
    );
    s.signal(
        1,
        PlatformSignal {
            at: Some(old),
            handled: at(&s, 2),
            source: "native_callback",
        },
    );
    s.signal(
        1,
        PlatformSignal {
            at: None,
            handled: at(&s, 8),
            source: "native_callback",
        },
    );
    s.skip(2, at(&s, 3), "no_render_needed");
    s.skip(1, old, "no_render_needed");
    s.skip(1, at(&s, 3), "no_render_needed");
    let json = s.json();
    assert_eq!(json["scheduling"]["signals"].as_array().unwrap().len(), 2);
    assert_eq!(json["scheduling"]["signals"][0]["signal_ms"], -3.0);
    assert!(json["scheduling"]["signals"][1]["signal_ms"].is_null());
    assert_eq!(json["scheduling"]["skips"].as_array().unwrap().len(), 1);
    assert!(
        s.frames.is_empty(),
        "idle callbacks must not fabricate visual frames"
    );
    assert!(s.invalid.is_none());
}

#[test]
fn scheduling_overflow_and_reversed_timestamps_are_invalid() {
    let mut s = scope();
    s.signal(
        1,
        PlatformSignal {
            at: Some(at(&s, 3)),
            handled: at(&s, 2),
            source: "local_schedule",
        },
    );
    assert_eq!(s.invalid, Some("invalid_platform_signal_order"));
    let mut s = scope();
    for _ in 0..=SCHEDULE_CAP {
        s.signal(
            1,
            PlatformSignal {
                at: None,
                handled: at(&s, 2),
                source: "native_callback",
            },
        );
    }
    assert_eq!(s.invalid, Some("platform_signal_capacity_exceeded"));
    assert_eq!(s.signals.len(), SCHEDULE_CAP);
    let mut s = scope();
    for _ in 0..=SCHEDULE_CAP {
        s.skip(1, at(&s, 2), "reentrant_draw");
    }
    assert_eq!(s.invalid, Some("frame_skip_capacity_exceeded"));
    assert_eq!(s.skips.len(), SCHEDULE_CAP);
}

#[test]
fn presentation_carries_its_exact_signal_not_the_nearest_callback() {
    let mut s = scope();
    frame(&mut s, 1, 1, target(), 2, 4); // synchronous draw, no platform signal
    frame(&mut s, 2, 1, target(), 20, 22);
    s.signal(
        1,
        PlatformSignal {
            at: Some(at(&s, 17)),
            handled: at(&s, 18),
            source: "native_callback",
        },
    );
    s.signal(
        1,
        PlatformSignal {
            at: Some(at(&s, 18)),
            handled: at(&s, 19),
            source: "local_schedule",
        },
    );
    let mut p = presentation(&s, 19, 23, 24, 25);
    p.signal_at = Some(at(&s, 17));
    s.present(1, p);
    let json = s.json();
    assert!(json["frames"][0]["window_frame_signal_ms"].is_null());
    assert_eq!(json["frames"][1]["window_frame_signal_ms"], 17.0);
    assert!(s.invalid.is_none());
}

#[test]
fn journal_decoder_retains_platform_sources_and_each_skip_reason() {
    use gpui::profiler::journal::{
        ForegroundJournalEntry as Entry, FrameSkipReason, FrameSkipped, IntervalBoundary,
        PlatformSignal as Signal,
    };
    let mut s = scope();
    // WindowId::from constructs a slot-map key, not its serialized u64 value.
    s.window = gpui::WindowId::from(1).as_u64();
    for (offset, source) in [
        (2, gpui::FrameRequestSource::NativeCallback),
        (4, gpui::FrameRequestSource::LocalSchedule),
    ] {
        s.journal_entry(Entry::PlatformSignal(Signal {
            window_id: gpui::WindowId::from(1),
            signal_at: Some(at(&s, offset)),
            handled_at: at(&s, offset + 1),
            source,
        }));
    }
    for reason in [
        FrameSkipReason::NoRenderNeeded,
        FrameSkipReason::InactiveFrameRateLimit,
        FrameSkipReason::LowPowerFrameRateLimit,
        FrameSkipReason::ThermalFrameRateLimit,
    ] {
        s.journal_entry(Entry::Boundary(IntervalBoundary::FrameSkipped(
            FrameSkipped {
                window_id: gpui::WindowId::from(1),
                at: at(&s, 6),
                reason,
            },
        )));
    }
    s.journal_entry(Entry::ReentrantFrameSkipped {
        window_id: gpui::WindowId::from(1),
        at: at(&s, 7),
    });
    assert_eq!(s.signals[0].source, "native_callback");
    assert_eq!(s.signals[1].source, "local_schedule");
    assert_eq!(
        s.skips.iter().map(|s| s.reason).collect::<Vec<_>>(),
        [
            "no_render_needed",
            "inactive_frame_rate_limit",
            "low_power_frame_rate_limit",
            "thermal_frame_rate_limit",
            "reentrant_draw"
        ]
    );
    s.journal_entry(Entry::Discontinuity { lost: 1 });
    assert_eq!(s.invalid, Some("presentation_journal_loss"));
}

#[test]
fn outline_endpoint_waits_until_the_correct_row_is_rendered() {
    let mut s = scope();
    s.required_outline = Some(42);
    let before = VisualState::test_state();
    frame(&mut s, 1, 1, target(), 2, 4);
    s.frames[0].outline_current = Some(7);
    let p = presentation(&s, 1, 5, 6, 7);
    s.present(1, p);
    assert_eq!(
        s.response(&before, &target(), false).status,
        "missing_target_frame"
    );
    frame(&mut s, 2, 1, target(), 10, 12);
    s.frames[1].outline_current = Some(42);
    let p = presentation(&s, 9, 13, 14, 16);
    s.present(1, p);
    let response = s.response(&before, &target(), false);
    assert_eq!(response.frame, Some(2));
    assert_eq!(response.presented_frame, Some(2));
    assert_eq!(response.present_end_ms, Some(16.0));
}
