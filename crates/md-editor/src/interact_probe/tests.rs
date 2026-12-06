use super::*;

#[test]
fn startup_gate_waits_for_installation_and_rejects_a_failed_open() {
    let requested = Path::new("large.md");
    let previous = Path::new("previous.md");
    assert_eq!(
        startup_state(true, Some(requested), None),
        StartupState::Loading
    );
    assert_eq!(
        startup_state(true, Some(requested), Some(previous)),
        StartupState::Loading
    );
    assert_eq!(
        startup_state(false, Some(requested), None),
        StartupState::Failed
    );
    assert_eq!(
        startup_state(false, Some(requested), Some(previous)),
        StartupState::Failed
    );
    assert_eq!(
        startup_state(false, Some(requested), Some(requested)),
        StartupState::Ready
    );
    // An empty document is a valid input: readiness depends on installation,
    // not on a nonzero byte count or a fixed amount of elapsed time.
    assert_eq!(startup_state(false, None, None), StartupState::Ready);
}

#[test]
fn raw_sample_keeps_extra_frames_key_costs_and_missing_marks() {
    let sample = Sample {
        navigation: None,
        scope: timeline::Scope::new("sample", 340, Instant::now(), 1),
        before: timeline::VisualState::test_state(),
        target: timeline::VisualState::test_state(),
        dispatch_target: timeline::VisualState::test_state(),
        pending_after_dispatch: false,
        observation_callbacks: 2,
        response: timeline::Response {
            status: "no_visual_change",
            ..Default::default()
        },
        op: 12,
        dispatch_ms: 5.0,
        pickup_ms: 12.0,
        period_ms: 16.0,
        pre_draw_ms: f64::NAN,
        post_draw_ms: 15.0,
        epoch: 340,
        moved: true,
        rebuilds: 0,
        rev_before: 1,
        rev_after: 1,
        clip_writes: 1,
        clip_bytes: 9,
        keys: vec![
            KeySample {
                key: "ctrl-shift-right",
                sequence: 1,
                start_ms: 0.0,
                end_ms: 2.0,
                dispatch_ms: 2.0,
                sync_renders: 1,
            },
            KeySample {
                key: "ctrl-c",
                sequence: 2,
                start_ms: 2.0,
                end_ms: 5.0,
                dispatch_ms: 3.0,
                sync_renders: 1,
            },
        ],
        sync_renders: 2,
    };
    let draws = [
        Cost {
            frame: 7,
            epoch: 339,
            ms: 99.0,
        },
        Cost {
            frame: 7,
            epoch: 340,
            ms: 1.7,
        },
        Cost {
            frame: 7,
            epoch: 340,
            ms: 2.4,
        },
        Cost {
            frame: 7,
            epoch: 341,
            ms: 88.0,
        },
    ];
    let copy = [Cost {
        frame: 7,
        epoch: 340,
        ms: 0.4,
    }];
    let spans = Spans {
        render: &[],
        prepaint_start: &[],
        prepaint_end: &[],
        paint_start: &[],
        paint_end: &draws,
        paint_dur: &[],
        status: &[],
        pre_build: &[],
        engine: &[],
        assemble: &[],
        geometry: &[],
        changes: &[],
        block_edit: &[],
        stabilise: &[],
        caret: &[],
        paste_read: &[],
        paste_apply: &[],
        paste_note: &[],
        clip_write: &[],
        copy_body: &copy,
    };
    let row = sample_record(&sample, &spans);
    let decoded: serde_json::Value = serde_json::from_str(&row.to_string()).unwrap();
    assert_eq!(decoded["op"], "copy_small");
    assert_eq!(decoded["schema"], 3);
    assert_eq!(decoded["phase"], "sample");
    assert_eq!(
        decoded["cost_frame_ids"]["paint_end"],
        serde_json::json!([7, 7])
    );
    assert!(decoded["response"]["input_to_editor_cpu_paint_ms"].is_null());
    assert!(decoded["response"]["displayed_ms"].is_null());
    assert_eq!(decoded["pre_draw_ms"], serde_json::Value::Null);
    assert_eq!(
        decoded["costs_ms"]["paint_end"],
        serde_json::json!([1.7, 2.4])
    );
    assert_eq!(decoded["costs_ms"]["copy_body"], serde_json::json!([0.4]));
    assert_eq!(decoded["costs_ms"]["assemble"], serde_json::json!([]));
    assert_eq!(decoded["sync_renders"], 2);
    assert_eq!(decoded["keys"][0]["sync_renders"], 1);
    assert_eq!(decoded["keys"][1]["dispatch_ms"], 3.0);
    assert_eq!(nth_at(&draws, 340, 0), Some(1.7));
}

#[test]
fn phase_costs_are_disabled_between_samples() {
    let costs = Mutex::new(Vec::new());
    EPOCH.store(0, Ordering::Relaxed);
    push(&costs, 999.0);
    EPOCH.store(71, Ordering::Relaxed);
    FRAME_ID.store(3, Ordering::Relaxed);
    push(&costs, 4.0);
    EPOCH.store(0, Ordering::Relaxed);
    clear_frame_origin();
    push(&costs, 888.0);
    let costs = costs.lock().unwrap();
    assert_eq!(costs.len(), 1);
    assert_eq!(at_frame(&costs, 71, 3), Some(4.0));
    assert_eq!(at_frame(&costs, 71, 4), None);
}

#[test]
fn frame_lookup_rejects_duplicates_and_different_frames() {
    let costs = [
        Cost {
            epoch: 1,
            frame: 10,
            ms: 2.0,
        },
        Cost {
            epoch: 1,
            frame: 11,
            ms: 3.0,
        },
    ];
    assert_eq!(at_frame(&costs, 1, 10), Some(2.0));
    assert_eq!(at_frame(&costs, 2, 10), None);
    let duplicated = [costs[0], costs[0]];
    assert_eq!(at_frame(&duplicated, 1, 10), None);
}

#[gpui::test]
fn real_editor_dispatch_and_paint_produce_a_matched_response(cx: &mut gpui::TestAppContext) {
    let (editor, cx) = cx.add_window_view(|_, cx| {
        crate::view::EditorView::new(
            Doc::new(load_markdown("alpha beta\n", editor_options())),
            md_theme::DocumentTheme::one_dark(),
            cx,
        )
    });
    cx.simulate_resize(gpui::size(px(800.0), px(600.0)));
    cx.update(|window, app| editor.read(app).focus.clone().focus(window, app));
    cx.run_until_parked();
    let (scope, before, target) = cx.update(|window, app| {
        timeline::initialize(app);
        let before = timeline::VisualState::read(editor.read(app));
        timeline::begin("sample", 901, window.window_handle().window_id().as_u64());
        window.dispatch_keystroke(
            Keystroke::parse_with_os("x", host_operating_system()).unwrap(),
            app,
        );
        timeline::input_completed(1);
        let target = timeline::VisualState::read(editor.read(app));
        let _ = window.draw(app);
        (timeline::finish(Instant::now()), before, target)
    });
    clear_frame_origin();
    assert_ne!(before, target, "the simulated input must reach the editor");
    assert!(scope.invalid.is_none(), "{:?}", scope.invalid);
    let response = scope.response(&before, &target, false);
    assert_eq!(response.status, "matched", "{}", scope.json());
    assert!(response.cpu_ms.is_some_and(|ms| ms >= 0.0));
    let record = scope.json();
    let matched = record["frames"]
        .as_array()
        .unwrap()
        .iter()
        .find(|frame| frame["frame_id"] == response.frame.unwrap())
        .unwrap();
    assert_eq!(matched["editor_cpu_paint_end_ms"], response.cpu_ms.unwrap());
    assert_eq!(matched["state"]["revision"], target.json()["revision"]);
}

#[gpui::test]
fn deferred_navigation_waits_for_the_resulting_cursor_selection_and_scroll(
    cx: &mut gpui::TestAppContext,
) {
    let text = (0..120)
        .map(|i| format!("paragraph {i} with several words\n\n"))
        .collect::<String>();
    let (editor, cx) = cx.add_window_view(|_, cx| {
        crate::view::EditorView::new(
            Doc::new(load_markdown(&text, editor_options())),
            md_theme::DocumentTheme::one_dark(),
            cx,
        )
    });
    cx.simulate_resize(gpui::size(px(800.0), px(600.0)));
    cx.update(|window, app| editor.read(app).focus.clone().focus(window, app));
    cx.run_until_parked();
    for (index, key) in ["shift-down", "pagedown", "shift-pagedown"]
        .into_iter()
        .enumerate()
    {
        let (before, immediate, pending) = cx.update(|window, app| {
            timeline::initialize(app);
            let before = timeline::VisualState::read(editor.read(app));
            timeline::begin(
                "sample",
                1000 + index as u64,
                window.window_handle().window_id().as_u64(),
            );
            window.dispatch_keystroke(
                Keystroke::parse_with_os(key, host_operating_system()).unwrap(),
                app,
            );
            timeline::input_completed(1);
            let view = editor.read(app);
            (
                before,
                timeline::VisualState::read(view),
                view.probe_pending_visual(),
            )
        });
        assert!(pending, "{key} should queue navigation for prepaint");
        assert_eq!(
            before, immediate,
            "dispatch alone must not imply no visual change"
        );
        let mut final_state = immediate;
        let mut complete = false;
        for _ in 0..12 {
            let pending = cx.update(|window, app| {
                // Test platform explicitly draws; runtime uses natural frame callbacks.
                window.refresh();
                let _ = window.draw(app);
                let view = editor.read(app);
                final_state = timeline::VisualState::read(view);
                view.probe_pending_visual()
            });
            let response = timeline::observe_response(&before, &final_state, false);
            if !pending && response.status == "matched" {
                complete = true;
                break;
            }
        }
        let scope = timeline::finish(Instant::now());
        clear_frame_origin();
        assert!(complete, "{key}: {}", scope.json());
        assert_ne!(before, final_state);
        let response = scope.response(&before, &final_state, false);
        assert_eq!(response.status, "matched");
        assert!(response.cpu_ms.is_some());
    }
}
