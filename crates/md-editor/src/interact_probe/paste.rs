//! Existing-document clipboard and deletion measurements in an actual app window.
use super::*;
use crate::view::CursorMotion;
use gpui::ClipboardItem;
use md_core::block::BlockKind;
use md_core::document::{Caret, Command, PasteIntent, Sel};
use serde_json::json;

fn payload(bytes: usize) -> String {
    let mut text = String::with_capacity(bytes);
    while text.len() + 128 <= bytes {
        text.push_str(&"p".repeat(126));
        text.push_str("\n\n");
    }
    text.push_str(&"q".repeat(bytes - text.len()));
    // Keep an exact byte count without a trailing blank paragraph.
    if text.ends_with('\n') {
        text.replace_range(bytes - 2.., "qq");
    }
    text
}

pub(super) fn fingerprint(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf29ce484222325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}")
}

pub(super) fn press(key: &str, window: &mut Window, cx: &mut App) {
    let key = Keystroke::parse_with_os(key, host_operating_system())
        .expect("valid paste benchmark keystroke");
    window.dispatch_keystroke(key, cx);
}

pub(super) async fn settle(wcx: &mut AsyncWindowContext, shell: &WeakEntity<Shell>) {
    wcx.background_executor().timer(SETTLE).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    for _ in 0..2 {
        if !next_frame_until(wcx, deadline).await {
            invalid_run(wcx, "paste_setup_frame_timeout").await;
        }
    }
    while wcx
        .update(|_, cx| stamp(shell, cx).is_none_or(|s| s.pending_visual))
        .unwrap_or(true)
    {
        if !next_frame_until(wcx, deadline).await {
            invalid_run(wcx, "paste_setup_pending_visual").await;
        }
    }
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
    let source = std::fs::read_to_string(path.as_ref().expect("paste input document"))
        .expect("read paste input document");
    let shell = weak.upgrade().expect("paste window");
    let window_id = wcx
        .update(|window, cx| {
            timeline::initialize(cx);
            window.window_handle().window_id().as_u64()
        })
        .unwrap();
    let reps = reps_from_env();
    let cases = std::env::var("MARKDOWN_EDITOR_RS_PASTE_CASES").unwrap_or_else(|_| {
        [32, 16_384, 262_144]
            .into_iter()
            .flat_map(|bytes| {
                [
                    "local-forward",
                    "local-reverse",
                    "far-forward",
                    "far-reverse",
                ]
                .map(move |case| format!("{case}-{bytes}"))
            })
            .chain(std::iter::once("caret-262144".into()))
            .collect::<Vec<_>>()
            .join(",")
    });
    emit(&format!(
        "paste-start reps={reps} cases={cases} endpoint=dispatch_to_settled_present"
    ));
    let mut epoch = 0;
    let mut all_valid = true;
    for case in cases.split(',') {
        let (selection, operation) = case.rsplit_once('-').expect("selection and operation");
        let (key, bytes) = match operation {
            "backspace" => ("backspace", 0),
            "delete" => ("delete", 0),
            bytes => ("ctrl-v", bytes.parse().expect("paste payload size")),
        };
        let deleting = bytes == 0;
        assert!(deleting || [32, 16_384, 262_144].contains(&bytes));
        assert!(
            [
                "local-forward",
                "local-reverse",
                "far-forward",
                "far-reverse",
                "same-forward",
                "same-reverse",
                "caret"
            ]
            .contains(&selection)
        );
        assert!(!deleting || selection != "caret");
        let text = if deleting {
            "clipboard unchanged during deletion".into()
        } else {
            payload(bytes)
        };
        for rep in 0..=reps {
            epoch += 1;
            reset_document(wcx, &weak, &source, &None);
            let (sel, before_text, expected, expected_cursor, leaf_count, span) = wcx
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
                        assert!(leaves.len() >= 8, "fixture needs eight paragraphs");
                        let from = leaves.len() / 3;
                        let to = if selection == "caret" || selection.starts_with("same") {
                            from
                        } else if selection.starts_with("far") {
                            (from + 1024).min(leaves.len() - 2)
                        } else {
                            from + 1
                        };
                        let first = Caret {
                            block: leaves[from],
                            offset: 8,
                        };
                        let last = Caret {
                            block: leaves[to],
                            offset: if selection == "caret" { 8 } else { 16 },
                        };
                        let (anchor, head) = if selection.ends_with("reverse") {
                            (last, first)
                        } else {
                            (first, last)
                        };
                        view.place_cursor(anchor, CursorMotion::Move);
                        if anchor != head {
                            view.place_cursor(head, CursorMotion::Extend);
                        }
                        let sel = view.editing_sel();
                        assert_eq!(sel, Sel { anchor, head });
                        let original = view.state.doc.document.to_markdown();
                        // The fixture uses plain paragraphs, whose expected paste
                        // intent is independent of paste_host's implementation.
                        // Reference application and full comparisons are untimed.
                        let mut reference = Doc::new(view.state.doc.document.clone());
                        reference.enable_trailing_blank();
                        let command = match key {
                            "backspace" => Command::DeleteBackward,
                            "delete" => Command::DeleteForward,
                            _ => Command::Paste {
                                text: text.clone(),
                                intent: PasteIntent::IndependentFragment,
                            },
                        };
                        let cursor = reference.apply(sel, command);
                        let expected = reference.document.to_markdown();
                        if deleting {
                            // Independent string oracle: do not validate a core
                            // deletion only against another call to that core.
                            let paragraphs: Vec<_> = source.split("\n\n").collect();
                            assert_eq!(paragraphs.len(), leaves.len());
                            let merged =
                                format!("{}{}", &paragraphs[from][..8], &paragraphs[to][16..]);
                            let plain = paragraphs[..from]
                                .iter()
                                .copied()
                                .chain(std::iter::once(merged.as_str()))
                                .chain(paragraphs[to + 1..].iter().copied())
                                .collect::<Vec<_>>()
                                .join("\n\n");
                            assert_eq!(expected, plain);
                        }
                        cx.notify();
                        (sel, original, expected, cursor, leaves.len(), to - from)
                    })
                })
                .unwrap();
            wcx.update(|_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                assert_eq!(
                    cx.read_from_clipboard().and_then(|item| item.text()),
                    Some(text.clone())
                );
            })
            .unwrap();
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
                    press(key, window, cx);
                    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
                    timeline::input_completed(1);
                    (before, start, elapsed)
                })
                .unwrap();
            let deadline = start + Duration::from_secs(10);
            let (after, response) = loop {
                if !next_frame_until(wcx, deadline).await {
                    invalid_run(wcx, "paste_response_timeout").await;
                }
                let after = wcx.update(|_, cx| stamp(&weak, cx).unwrap()).unwrap();
                let response = timeline::observe_response(&before.visual, &after.visual, false);
                if !after.pending_visual && response.present_end_ms.is_some() {
                    break (after, response);
                }
                if Instant::now() >= deadline {
                    invalid_run(wcx, "paste_target_frame_missing").await;
                }
            };
            let scope = timeline::finish(Instant::now());
            EPOCH.store(0, Ordering::Relaxed);
            clear_frame_origin();
            let evidence = wcx
                .update(|_, cx| {
                    let view = shell.read(cx).editor().read(cx);
                    let actual = view.state.doc.document.to_markdown();
                    json!({
                        "document_matches": actual == expected,
                        "cursor_matches": view.state.cursor == expected_cursor,
                        "selection_cleared": view.state.selection.is_none(),
                        "dirty": view.state.doc.is_dirty(),
                        "actual_bytes": actual.len(), "expected_bytes": expected.len(),
                        "document_fnv1a64": fingerprint(&actual),
                        "expected_fnv1a64": fingerprint(&expected),
                        "clipboard_matches": cx.read_from_clipboard().and_then(|item| item.text()).as_deref() == Some(text.as_str()),
                    })
                })
                .unwrap();
            // Verify both history transitions in the native app, after ending
            // the paste timeline so they cannot inflate its response endpoint.
            wcx.update(|window, cx| press("ctrl-z", window, cx))
                .unwrap();
            settle(wcx, &weak).await;
            let undo_ok = wcx
                .update(|_, cx| {
                    let view = shell.read(cx).editor().read(cx);
                    view.state.doc.document.to_markdown() == before_text
                        && view.editing_sel() == sel
                })
                .unwrap();
            wcx.update(|window, cx| press("ctrl-y", window, cx))
                .unwrap();
            settle(wcx, &weak).await;
            let redo_ok = wcx
                .update(|_, cx| {
                    let view = shell.read(cx).editor().read(cx);
                    view.state.doc.document.to_markdown() == expected
                        && view.state.cursor == expected_cursor
                        && view.state.selection.is_none()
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
            let host = costs(&PASTE_HOST);
            let read = costs(&PASTE_READ);
            let apply = costs(&PASTE_APPLY);
            let note = costs(&PASTE_NOTE);
            let valid = [
                "document_matches",
                "cursor_matches",
                "selection_cleared",
                "dirty",
                "clipboard_matches",
            ]
            .iter()
            .all(|key| evidence[*key] == true)
                && undo_ok
                && redo_ok
                && scope.invalid.is_none()
                && after.revision > before.revision
                && [&host, &read, &apply, &note]
                    .iter()
                    .all(|costs| costs.len() == usize::from(!deleting));
            all_valid &= valid;
            emit(&format!(
                "paste-sample {}",
                json!({
                    "case":case,"rep":rep,"warmup":rep==0,"valid":valid,
                    "operation":if deleting { key } else { "paste" },
                    "payload_bytes":bytes,"document_paragraphs":leaf_count,"selection_span":span,
                    "dispatch_ms":dispatch_ms,"response":response.json(),
                    "host_ms":host,"read_ms":read,"apply_ms":apply,"note_ms":note,
                    "undo_ok":undo_ok,"redo_ok":redo_ok,"evidence":evidence,
                    "before":before.visual.json(),"after":after.visual.json(),"timeline":scope.json(),
                })
            ));
            if !valid {
                invalid_run(wcx, "paste_correctness_or_timeline").await;
            }
        }
    }
    emit(&format!("paste-complete valid={all_valid}"));
    let _ = wcx.update(|_, cx| cx.quit());
}
