//! Status-bar navigation and structural edits in the real Windows app.
use super::*;
use crate::view::CursorMotion;
use md_core::block::BlockKind;
use md_core::document::{Caret, load_markdown_owned};
use paste::{fingerprint, press, settle};
use serde_json::json;

fn expected_counts(doc: &Doc, cursor: Caret) -> (usize, usize, usize, usize) {
    let mut line = 1;
    let mut words = 0;
    let mut chars = 0;
    let mut preceding = true;
    let text = doc.text(cursor.block).unwrap_or("");
    let offset = md_core::document::floor_char_boundary(text, cursor.offset.min(text.len()));
    let prefix = &text[..offset];
    let column = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    doc.for_each_text_leaf(|block, text| {
        words += text.split_whitespace().count();
        chars += text.chars().count();
        if preceding {
            if block == cursor.block {
                line += prefix.bytes().filter(|&byte| byte == b'\n').count();
                preceding = false;
            } else {
                line += text.bytes().filter(|&byte| byte == b'\n').count() + 1;
            }
        }
        true
    });
    (line, column, words, chars)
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
    let source = std::fs::read_to_string(path.expect("status input document")).unwrap();
    let shell = weak.upgrade().unwrap();
    let window_id = wcx
        .update(|window, cx| {
            timeline::initialize(cx);
            window.window_handle().window_id().as_u64()
        })
        .unwrap();
    let cases = std::env::var("MARKDOWN_EDITOR_RS_STATUS_CASES").expect("status cases");
    let reps = reps_from_env();
    let mut epoch = 0;
    emit(&format!("status-start reps={reps} cases={cases}"));
    for case in cases.split(',') {
        assert!(
            [
                "jump-middle",
                "jump-end",
                "revisit-end",
                "end-break",
                "end-backspace",
                "end-softbreak",
                "end-undo",
                "end-redo",
                "front-break-jump",
                "batch-breaks",
                "replace-jump",
                "end-delete-range"
            ]
            .contains(&case)
        );
        for rep in 0..=reps {
            epoch += 1;
            wcx.update(|_, cx| {
                let editor = shell.read(cx).editor().clone();
                editor.update(cx, |view, cx| {
                    view.replace_document(
                        Doc::new(load_markdown_owned(source.clone(), editor_options())),
                        cx,
                    );
                    cx.notify();
                });
            })
            .unwrap();
            settle(wcx, &weak).await;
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
                                    .text(block)
                                    .is_some_and(|text| text.len() > 20)
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap();
            assert!(leaves.len() >= 8);
            let last = *leaves.last().unwrap();
            let jump = |block, window: &mut Window, cx: &mut App| {
                let editor = shell.read(cx).editor().clone();
                editor.update(cx, |view, cx| {
                    window.focus(&view.focus, cx);
                    view.place_cursor(Caret { block, offset: 8 }, CursorMotion::Move);
                    view.jump_to_block(block);
                    cx.notify();
                });
            };
            if !matches!(case, "jump-middle" | "jump-end" | "replace-jump") {
                wcx.update(|window, cx| jump(last, window, cx)).unwrap();
                settle(wcx, &weak).await;
            }
            if case == "revisit-end" || case == "front-break-jump" {
                wcx.update(|window, cx| jump(leaves[0], window, cx))
                    .unwrap();
                settle(wcx, &weak).await;
            }
            if matches!(case, "end-backspace" | "end-undo" | "end-redo") {
                wcx.update(|window, cx| press("enter", window, cx)).unwrap();
                settle(wcx, &weak).await;
            }
            if case == "end-redo" {
                wcx.update(|window, cx| press("ctrl-z", window, cx))
                    .unwrap();
                settle(wcx, &weak).await;
            }
            if case == "end-delete-range" {
                wcx.update(|window, cx| {
                    let editor = shell.read(cx).editor().clone();
                    editor.update(cx, |view, cx| {
                        window.focus(&view.focus, cx);
                        view.place_cursor(
                            Caret {
                                block: leaves[leaves.len() - 4],
                                offset: 4,
                            },
                            CursorMotion::Move,
                        );
                        view.place_cursor(
                            Caret {
                                block: last,
                                offset: 8,
                            },
                            CursorMotion::Extend,
                        );
                        cx.notify();
                    });
                })
                .unwrap();
                settle(wcx, &weak).await;
            }
            let (prior_leaves, prior_newlines, prior_fingerprint) = wcx
                .update(|_, cx| {
                    let doc = &shell.read(cx).editor().read(cx).state.doc;
                    let mut leaves = 0usize;
                    let mut newlines = 0usize;
                    doc.for_each_text_leaf(|_, text| {
                        leaves += 1;
                        newlines += text.bytes().filter(|&b| b == b'\n').count();
                        true
                    });
                    (leaves, newlines, fingerprint(&doc.document.to_markdown()))
                })
                .unwrap();
            let (before, start, dispatch_ms) = wcx
                .update(|window, cx| {
                    let before = stamp(&weak, cx).unwrap();
                    assert!(!before.pending_visual);
                    EPOCH.store(epoch, Ordering::Relaxed);
                    let start = timeline::begin(
                        if rep == 0 { "warmup" } else { "sample" },
                        epoch,
                        window_id,
                    );
                    match case {
                        "jump-middle" => jump(leaves[leaves.len() / 2], window, cx),
                        "jump-end" | "revisit-end" => jump(last, window, cx),
                        "end-break" => press("enter", window, cx),
                        "end-backspace" | "end-delete-range" => press("backspace", window, cx),
                        "end-softbreak" => press("shift-enter", window, cx),
                        "end-undo" => press("ctrl-z", window, cx),
                        "end-redo" => press("ctrl-y", window, cx),
                        "front-break-jump" => {
                            press("enter", window, cx);
                            jump(last, window, cx);
                        }
                        "batch-breaks" => {
                            for _ in 0..4 {
                                press("enter", window, cx);
                            }
                        }
                        "replace-jump" => {
                            let editor = shell.read(cx).editor().clone();
                            editor.update(cx, |view, cx| {
                                view.replace_document(
                                    Doc::new(load_markdown_owned(source.clone(), editor_options())),
                                    cx,
                                );
                                let block = view
                                    .state
                                    .doc
                                    .document
                                    .whole_document_sel()
                                    .unwrap()
                                    .head
                                    .block;
                                view.place_cursor(Caret { block, offset: 0 }, CursorMotion::Move);
                                view.jump_to_block(block);
                                cx.notify();
                            });
                        }
                        _ => unreachable!(),
                    }
                    let ms = start.elapsed().as_secs_f64() * 1000.0;
                    timeline::input_completed(1);
                    (before, start, ms)
                })
                .unwrap();
            let deadline = start + Duration::from_secs(10);
            let (after, response) = loop {
                if !next_frame_until(wcx, deadline).await {
                    invalid_run(wcx, "status_response_timeout").await;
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
            let evidence = wcx.update(|_, cx| {
                let view = shell.read(cx).editor().read(cx);
                let expected = expected_counts(&view.state.doc, view.state.cursor);
                let actual = shell.read(cx).bench_status_counts();
                let snapshot = &view.state.last_stable.as_ref().unwrap().snapshot;
                let mut leaves = 0usize;
                let mut newlines = 0usize;
                view.state.doc.for_each_text_leaf(|_, text| {
                    leaves += 1;
                    newlines += text.bytes().filter(|&b| b == b'\n').count();
                    true
                });
                let document_fingerprint = fingerprint(&view.state.doc.document.to_markdown());
                let operation_matches = match case {
                    "jump-middle" | "jump-end" | "revisit-end" | "replace-jump" => document_fingerprint == prior_fingerprint,
                    "end-break" | "end-redo" | "front-break-jump" => leaves == prior_leaves + 1,
                    "batch-breaks" => leaves == prior_leaves + 4,
                    "end-backspace" | "end-undo" => leaves + 1 == prior_leaves,
                    "end-softbreak" => leaves == prior_leaves && newlines == prior_newlines + 1,
                    "end-delete-range" => leaves + 3 == prior_leaves,
                    _ => false,
                };
                json!({"status_matches":actual == expected,"status":actual,"expected_status":expected,
                    "operation_matches":operation_matches,"leaves":leaves,"prior_leaves":prior_leaves,
                    "newlines":newlines,"prior_newlines":prior_newlines,"document_fnv1a64":document_fingerprint,
                    "caret_visible":snapshot.caret_device.is_some_and(|(_, y, _, h)| y >= -0.5 && y + h <= snapshot.viewport.1 + 0.5),
                    "absent_visible":snapshot.absent_visible.len(),"selection_rects":snapshot.selection_device.len(),
                    "total_height":snapshot.total_height,"caret":snapshot.caret_device,
                })
            }).unwrap();
            settle(wcx, &weak).await;
            let stable = wcx
                .update(|_, cx| stamp(&weak, cx).unwrap().visual == after.visual)
                .unwrap();
            let costs = |slot: &Mutex<Vec<Cost>>| {
                slot.lock()
                    .unwrap()
                    .iter()
                    .filter(|v| v.epoch == epoch)
                    .map(|v| json!({"frame_id":v.frame,"ms":v.ms}))
                    .collect::<Vec<_>>()
            };
            let status = costs(&STATUS_DUR);
            let valid = evidence["status_matches"] == true
                && evidence["operation_matches"] == true
                && evidence["caret_visible"] == true
                && evidence["absent_visible"] == 0
                && !status.is_empty()
                && stable
                && scope.invalid.is_none()
                && !COST_OVERFLOW.load(Ordering::Relaxed);
            emit(&format!(
                "status-sample {}",
                json!({"case":case,"rep":rep,"warmup":rep==0,"valid":valid,
                "dispatch_ms":dispatch_ms,"response":response.json(),"before":before.visual.json(),"after":after.visual.json(),
                "evidence":evidence,"stable_after_extra_frames":stable,"timeline":scope.json(),
                "costs":{"status":status,"geometry":costs(&GEOMETRY_DUR),"changes":costs(&CHANGES_DUR),"paint":costs(&PAINT_DUR)}})
            ));
            if !valid {
                invalid_run(wcx, "status_correctness_or_timeline").await;
            }
        }
    }
    emit("status-complete valid=true");
    let _ = wcx.update(|_, cx| cx.quit());
}
