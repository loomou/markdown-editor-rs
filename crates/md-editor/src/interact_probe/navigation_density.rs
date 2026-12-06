//! Targeted navigation/density measurements in a real native app window.
use super::*;
use crate::view::CursorMotion;
use md_core::block::BlockKind;
use md_core::doc::Cursor;
use md_core::document::Command;
use serde_json::{Value, json};

fn press(key: &str, window: &mut Window, cx: &mut App) {
    window.dispatch_keystroke(
        Keystroke::parse_with_os(key, host_operating_system()).expect("benchmark keystroke"),
        cx,
    );
}

async fn settle(wcx: &mut AsyncWindowContext, weak: &WeakEntity<Shell>) {
    wcx.background_executor().timer(SETTLE).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    for _ in 0..2 {
        if !next_frame_until(wcx, deadline).await {
            invalid_run(wcx, "nav_density_setup_timeout").await;
        }
    }
    while wcx
        .update(|_, cx| stamp(weak, cx).is_none_or(|s| s.pending_visual))
        .unwrap_or(true)
    {
        if !next_frame_until(wcx, deadline).await {
            invalid_run(wcx, "nav_density_pending_setup").await;
        }
    }
}

fn geometry(view: &crate::view::EditorView) -> Value {
    let snap = view.state.last_stable.as_ref().map(|s| &s.snapshot);
    let caret_visible = snap.is_some_and(|s| {
        s.caret_device
            .is_some_and(|(_, y, _, h)| y >= -0.5 && y + h <= s.viewport.1 + 0.5)
    });
    json!({
        "caret_visible":caret_visible,
        "caret":snap.and_then(|s|s.caret_device),
        "total_height":snap.map(|s|s.total_height),
        "viewport":snap.map(|s|s.viewport),
        "selection_rects":snap.map(|s|s.selection_device.len()),
        "absent_visible":snap.map(|s|s.absent_visible.len()),
        "visible_blocks":snap.map(|s|s.texts.iter().map(|t|t.block).collect::<Vec<_>>()),
        "pending_visual":view.probe_pending_visual(),
    })
}

pub(super) async fn run(
    wcx: &mut AsyncWindowContext,
    weak: WeakEntity<Shell>,
    path: Option<PathBuf>,
) {
    wcx.background_executor().timer(START_DELAY).await;
    if let Err(reason) = wait_for_startup(wcx, &weak, path.as_deref()).await {
        invalid_run(wcx, reason).await;
    }
    let source =
        std::fs::read_to_string(path.as_ref().expect("input document")).expect("read document");
    let shell = weak.upgrade().expect("live window");
    let window_id = wcx
        .update(|window, cx| {
            timeline::initialize(cx);
            window.window_handle().window_id().as_u64()
        })
        .unwrap();
    let reps = reps_from_env();
    let cases =
        std::env::var("MARKDOWN_EDITOR_RS_NAV_DENSITY_CASES").expect("explicit scenario list");
    emit(&format!("nav-density-start reps={reps} cases={cases}"));
    let mut epoch = 0;
    for case in cases.split(',') {
        let navigation = case.strip_prefix("nav-");
        let density = case.strip_prefix("density-");
        assert!(navigation.is_some() || density.is_some());
        let edited = case.contains("edited-");
        let far = case.contains("far-");
        let (from, to) = if let Some(density) = density {
            match density.rsplit('-').next().unwrap() {
                "compact" => (1.0, 0.8),
                "relaxed" => (0.8, 1.25),
                "normal" => (1.25, 1.0),
                _ => panic!("unknown density case"),
            }
        } else {
            (1.0, 1.0)
        };
        reset_document(wcx, &weak, &source, &None);
        let leaves = wcx
            .update(|_, cx| {
                let view = shell.read(cx).editor().read(cx);
                view.state
                    .doc
                    .text_leaves()
                    .into_iter()
                    .filter(|&block| {
                        view.state.doc.kind(block) == Some(BlockKind::Paragraph)
                            && view
                                .state
                                .doc
                                .caret_text(block)
                                .is_some_and(|s| s.len() > 20)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap();
        assert!(leaves.len() >= 8);
        for rep in 0..=reps {
            epoch += 1;
            let block = leaves[if navigation.is_some() || far {
                leaves.len() / 2
            } else {
                0
            }];
            wcx.update(|window, cx| {
                let editor = shell.read(cx).editor().clone();
                editor.update(cx, |view, cx| {
                    let mut theme = view.state.theme;
                    theme.edge_scale = from;
                    view.set_theme(theme, cx);
                    view.place_cursor(Cursor { block, offset: 8 }, CursorMotion::Move);
                    // Parking at a deterministic block also exercises deferred
                    // expansion. It is setup, outside the measured interval.
                    view.jump_to_block(block);
                    window.focus(&view.focus, cx);
                    cx.notify();
                });
            })
            .unwrap();
            settle(wcx, &weak).await;
            if edited {
                wcx.update(|_, cx| {
                    let editor = shell.read(cx).editor().clone();
                    editor.update(cx, |view, cx| {
                        view.apply_cmd(Command::Insert {
                            text: "edited text ".into(),
                        });
                        cx.notify();
                    });
                })
                .unwrap();
                settle(wcx, &weak).await;
            }
            let expected_text = wcx
                .update(|_, cx| {
                    shell
                        .read(cx)
                        .editor()
                        .read(cx)
                        .state
                        .doc
                        .document
                        .to_markdown()
                })
                .unwrap();
            settle(wcx, &weak).await;
            let (before, before_geometry, start, dispatch_ms) = wcx
                .update(|window, cx| {
                    let before = stamp(&weak, cx).unwrap();
                    assert!(!before.pending_visual);
                    let before_geometry = geometry(shell.read(cx).editor().read(cx));
                    EPOCH.store(epoch, Ordering::Relaxed);
                    let start = timeline::begin(
                        if rep == 0 { "warmup" } else { "sample" },
                        epoch,
                        window_id,
                    );
                    if let Some(key) = navigation {
                        press(key, window, cx);
                    } else {
                        let editor = shell.read(cx).editor().clone();
                        editor.update(cx, |view, cx| {
                            let mut theme = view.state.theme;
                            theme.edge_scale = to;
                            view.set_theme(theme, cx);
                        });
                    }
                    let dispatch = start.elapsed().as_secs_f64() * 1000.0;
                    timeline::input_completed(1);
                    (before, before_geometry, start, dispatch)
                })
                .unwrap();
            let deadline = start + Duration::from_secs(10);
            let (after, response) = loop {
                if !next_frame_until(wcx, deadline).await {
                    invalid_run(wcx, "nav_density_response_timeout").await;
                }
                let after = wcx.update(|_, cx| stamp(&weak, cx).unwrap()).unwrap();
                let response = timeline::observe_response(&before.visual, &after.visual, false);
                if !after.pending_visual && response.present_end_ms.is_some() {
                    break (after, response);
                }
            };
            let scope = timeline::finish(Instant::now());
            EPOCH.store(0, Ordering::Relaxed);
            clear_frame_origin();
            let evidence = wcx
                .update(|_, cx| {
                    let view = shell.read(cx).editor().read(cx);
                    let before_cursor = before.visual.json()["cursor"].clone();
                    let after_cursor = after.visual.json()["cursor"].clone();
                    let start = (
                        before_cursor[0].as_u64().unwrap(),
                        before_cursor[1].as_u64().unwrap(),
                    );
                    let end = (
                        after_cursor[0].as_u64().unwrap(),
                        after_cursor[1].as_u64().unwrap(),
                    );
                    let selection_ok = if navigation.is_some_and(|s| s.starts_with("shift-")) {
                        view.state.selection.is_some_and(|(a, b)| {
                            (u64::from(a.block), a.offset as u64) == start && b == view.state.cursor
                        })
                    } else {
                        view.state.selection.is_none()
                    };
                    let direction_ok = navigation.is_none_or(|key| {
                        if key.ends_with("up") {
                            end < start
                        } else {
                            end > start
                        }
                    });
                    json!({
                        "document_matches":view.state.doc.document.to_markdown() == expected_text,
                        "selection_ok":selection_ok,"direction_ok":direction_ok,
                        "density_ok":view.state.theme.edge_scale == to,
                        "cursor_preserved":navigation.is_some() || start == end,
                        "geometry":geometry(view),
                    })
                })
                .unwrap();
            settle(wcx, &weak).await;
            let stable = wcx
                .update(|_, cx| stamp(&weak, cx).unwrap().visual == after.visual)
                .unwrap();
            // A far jump after each density toggle checks the updated height
            // index and deferred expansion; excluded from the toggle timer.
            let remote_geometry = if density.is_some() {
                wcx.update(|_, cx| {
                    let editor = shell.read(cx).editor().clone();
                    editor.update(cx, |view, cx| {
                        view.jump_to_block(leaves[leaves.len() - 2]);
                        cx.notify();
                    });
                })
                .unwrap();
                settle(wcx, &weak).await;
                Some(
                    wcx.update(|_, cx| geometry(shell.read(cx).editor().read(cx)))
                        .unwrap(),
                )
            } else {
                None
            };
            let costs = |slot: &Mutex<Vec<Cost>>| {
                slot.lock()
                    .unwrap()
                    .iter()
                    .filter(|v| v.epoch == epoch)
                    .map(|v| json!({"frame_id":v.frame,"ms":v.ms}))
                    .collect::<Vec<_>>()
            };
            let valid = [
                "document_matches",
                "selection_ok",
                "direction_ok",
                "density_ok",
                "cursor_preserved",
            ]
            .iter()
            .all(|key| evidence[*key] == true)
                && scope.invalid.is_none()
                && stable
                && !COST_OVERFLOW.load(Ordering::Relaxed)
                && evidence["geometry"]["absent_visible"] == 0
                && (navigation.is_none() || evidence["geometry"]["caret_visible"] == true)
                && remote_geometry
                    .as_ref()
                    .is_none_or(|g| g["caret_visible"] == true && g["absent_visible"] == 0);
            emit(&format!(
                "nav-density-sample {}",
                json!({
                    "case":case,"rep":rep,"warmup":rep==0,"valid":valid,"document_paragraphs":leaves.len(),
                    "dispatch_ms":dispatch_ms,"response":response.json(),"before":before.visual.json(),
                    "after":after.visual.json(),"before_geometry":before_geometry,"evidence":evidence,
                    "stable_after_extra_frames":stable,"remote_geometry":remote_geometry,"timeline":scope.json(),
                    "costs":{"engine":costs(&ENGINE_DUR),"assemble":costs(&ASSEMBLE_DUR),
                        "geometry":costs(&GEOMETRY_DUR),"changes":costs(&CHANGES_DUR),
                        "block_edit":costs(&BLOCK_EDIT_DUR),"stabilise":costs(&STABILISE_DUR),
                        "caret":costs(&CARET_DUR),"paint":costs(&PAINT_DUR),"status":costs(&STATUS_DUR)},
                })
            ));
            if !valid {
                invalid_run(wcx, "nav_density_correctness_or_timeline").await;
            }
            if edited {
                wcx.update(|window, cx| press("ctrl-z", window, cx))
                    .unwrap();
                settle(wcx, &weak).await;
            }
        }
    }
    emit("nav-density-complete valid=true");
    let _ = wcx.update(|_, cx| cx.quit());
}
