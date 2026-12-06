//! Native clipboard copies, including cold, repeated and structurally edited ranges.
use super::*;
use crate::view::CursorMotion;
use gpui::ClipboardItem;
use md_core::block::BlockKind;
use md_core::document::{Caret, Sel};
use paste::{fingerprint, press, settle};
use serde_json::json;

async fn read_clipboard(wcx: &mut AsyncWindowContext) -> (String, usize) {
    // Clipboard listeners can briefly own the clipboard after a write. These
    // reads run outside the measured timeline; incorrect available data still
    // fails validation rather than triggering another copy or being ignored.
    for attempt in 1..=20 {
        let text = wcx
            .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
            .unwrap();
        if let Some(text) = text {
            return (text, attempt);
        }
        wcx.background_executor()
            .timer(Duration::from_millis(10))
            .await;
    }
    (String::new(), 20)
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
    let source = std::fs::read_to_string(path.as_ref().expect("copy input document"))
        .expect("read copy input document");
    let shell = weak.upgrade().expect("copy window");
    let window_id = wcx
        .update(|window, cx| {
            timeline::initialize(cx);
            window.window_handle().window_id().as_u64()
        })
        .unwrap();
    let reps = reps_from_env();
    let cases = std::env::var("MARKDOWN_EDITOR_RS_COPY_CASES").unwrap_or_else(|_| {
        ["local", "far", "all"]
            .into_iter()
            .flat_map(|span| {
                ["forward", "reverse"]
                    .into_iter()
                    .flat_map(move |direction| {
                        ["first", "repeat", "edited", "select"]
                            .map(move |state| format!("{span}-{direction}-{state}"))
                    })
            })
            .collect::<Vec<_>>()
            .join(",")
    });
    emit(&format!("copy-start reps={reps} cases={cases}"));
    let mut epoch = 0;
    for case in cases.split(',') {
        let parts: Vec<_> = case.split('-').collect();
        assert_eq!(parts.len(), 3);
        let (range, direction, state) = (parts[0], parts[1], parts[2]);
        assert!(["local", "far", "all"].contains(&range));
        assert!(["forward", "reverse"].contains(&direction));
        assert!(["first", "repeat", "edited", "select"].contains(&state));
        for rep in 0..=reps {
            epoch += 1;
            reset_document(wcx, &weak, &source, &None);
            settle(wcx, &weak).await;
            if state == "edited" {
                wcx.update(|window, cx| {
                    let editor = shell.read(cx).editor().clone();
                    editor.update(cx, |view, cx| {
                        window.focus(&view.focus, cx);
                        let block = view.state.doc.first_text_leaf().expect("first leaf");
                        view.place_cursor(Caret { block, offset: 1 }, CursorMotion::Move);
                        cx.notify();
                    });
                    press("enter", window, cx);
                })
                .unwrap();
                settle(wcx, &weak).await;
            }
            let (sel, original, expected, leaf_count, span, dirty) = wcx
                .update(|window, cx| {
                    let editor = shell.read(cx).editor().clone();
                    editor.update(cx, |view, cx| {
                        window.focus(&view.focus, cx);
                        let leaves: Vec<_> = view
                            .state
                            .doc
                            .text_leaves()
                            .into_iter()
                            .filter(|&id| {
                                view.state.doc.kind(id) == Some(BlockKind::Paragraph)
                                    && view.state.doc.caret_text(id).is_some_and(|s| s.len() > 20)
                            })
                            .collect();
                        assert!(leaves.len() >= 8);
                        let from = if range == "all" { 0 } else { leaves.len() / 3 };
                        let to = match range {
                            "all" => leaves.len() - 1,
                            "far" => (from + 1024).min(leaves.len() - 2),
                            _ => from + 1,
                        };
                        let first = Caret {
                            block: leaves[from],
                            offset: 8,
                        };
                        let last = Caret {
                            block: leaves[to],
                            offset: 16,
                        };
                        let sel = if direction == "forward" {
                            Sel {
                                anchor: first,
                                head: last,
                            }
                        } else {
                            Sel {
                                anchor: last,
                                head: first,
                            }
                        };
                        view.place_cursor(sel.anchor, CursorMotion::Move);
                        if state != "select" {
                            view.place_cursor(sel.head, CursorMotion::Extend);
                        }
                        // Copy on an independent snapshot so the oracle cannot warm
                        // the measured document's reading-order index.
                        let reference = view.state.doc.document.clone();
                        let expected = reference.copy_markdown(sel);
                        let original = view.state.doc.document.to_markdown();
                        cx.notify();
                        (
                            sel,
                            original,
                            expected,
                            leaves.len(),
                            to - from,
                            view.state.doc.is_dirty(),
                        )
                    })
                })
                .unwrap();
            assert!(!expected.is_empty());
            settle(wcx, &weak).await;
            if state == "repeat" {
                wcx.update(|window, cx| press("ctrl-c", window, cx))
                    .unwrap();
                settle(wcx, &weak).await;
            }
            wcx.update(|_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string("copy benchmark sentinel".into()));
            })
            .unwrap();
            let (sentinel, _) = read_clipboard(wcx).await;
            if sentinel != "copy benchmark sentinel" {
                invalid_run(wcx, "copy_clipboard_setup_failed").await;
            }
            // The sentinel write notifies OS clipboard listeners. Let their
            // processing finish before timing the real copy, as with other
            // benchmark setup mutations. This does not retry a measured write.
            settle(wcx, &weak).await;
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
                    if state == "select" {
                        let editor = shell.read(cx).editor().clone();
                        editor.update(cx, |view, cx| {
                            view.place_cursor(sel.head, CursorMotion::Extend);
                            cx.notify();
                        });
                    }
                    press("ctrl-c", window, cx);
                    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
                    timeline::input_completed(1);
                    (before, start, elapsed)
                })
                .unwrap();
            let deadline = start + Duration::from_secs(10);
            let (after, response) = loop {
                if !next_frame_until(wcx, deadline).await {
                    invalid_run(wcx, "copy_response_timeout").await;
                }
                let after = wcx.update(|_, cx| stamp(&weak, cx).unwrap()).unwrap();
                let response = timeline::observe_response(&before.visual, &after.visual, false);
                if !after.pending_visual
                    && (response.present_end_ms.is_some() || response.status == "no_visual_change")
                {
                    break (after, response);
                }
                if Instant::now() >= deadline {
                    invalid_run(wcx, "copy_target_frame_missing").await;
                }
            };
            let scope = timeline::finish(Instant::now());
            EPOCH.store(0, Ordering::Relaxed);
            clear_frame_origin();
            let (clipboard, read_attempts) = read_clipboard(wcx).await;
            let evidence = wcx
                .update(|_, cx| {
                    let view = shell.read(cx).editor().read(cx);
                    let actual = view.state.doc.document.to_markdown();
                    json!({
                        "document_matches": actual == original,
                        "selection_matches": view.editing_sel() == sel,
                        "dirty_matches": view.state.doc.is_dirty() == dirty,
                        "clipboard_matches": clipboard == expected,
                        "clipboard_bytes": clipboard.len(),
                        "clipboard_fnv1a64": fingerprint(&clipboard),
                        "document_fnv1a64": fingerprint(&actual),
                    })
                })
                .unwrap();
            let costs = |slot: &Mutex<Vec<Cost>>| {
                slot.lock()
                    .unwrap()
                    .iter()
                    .filter(|v| v.epoch == epoch)
                    .map(|v| v.ms)
                    .collect::<Vec<_>>()
            };
            let body = costs(&COPY_BODY);
            let write = costs(&CLIP_WRITE);
            let valid = [
                "document_matches",
                "selection_matches",
                "dirty_matches",
                "clipboard_matches",
            ]
            .iter()
            .all(|key| evidence[*key] == true)
                && body.len() == 1
                && write.len() == 1
                && after.revision == before.revision
                && after.clipboard_writes == before.clipboard_writes + 1
                && scope.invalid.is_none()
                && (state != "select" || response.present_end_ms.is_some());
            emit(&format!(
                "copy-sample {}",
                json!({
                    "case":case,"rep":rep,"warmup":rep==0,"valid":valid,
                    "document_paragraphs":leaf_count,"selection_span":span,
                    "dispatch_ms":dispatch_ms,"copy_body_ms":body,"clip_write_ms":write,
                    "response":response.json(),"evidence":evidence,
                    "clipboard_read_attempts":read_attempts,
                    "before":before.visual.json(),"after":after.visual.json(),"timeline":scope.json(),
                })
            ));
            if !valid {
                invalid_run(wcx, "copy_correctness_or_timeline").await;
            }
        }
    }
    emit("copy-complete valid=true");
    let _ = wcx.update(|_, cx| cx.quit());
}
