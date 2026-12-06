use super::support::{editor_with_doc, focus_editor, place_caret};
use crate::view::{EditorElement, EditorView};
use gpui::TestAppContext;
use gpui::VisualTestContext;
use gpui::{point, px, size};
use md_core::Px;
use md_core::block::BlockKind;

const VIEW_W: f32 = 800.0;
const VIEW_H: f32 = 600.0;

type DeviceRect = (Px, Px, Px, Px);
type SettledFrame = (Px, Px, Option<DeviceRect>);

fn tall_mixed_doc() -> String {
    let mut md = String::new();
    for i in 0..60 {
        md.push_str(&format!(
            "## heading {i}\n\npara {i}: {}\n\n",
            "word ".repeat(14)
        ));
        md.push_str(&format!(
            "```rust\nfn f{i}() {{\n    let x = {i};\n    x\n}}\n```\n\n"
        ));
        if i % 6 == 5 {
            md.push_str("| a | b |\n| --- | --- |\n| c | d |\n| e | f |\n\n");
        }
    }
    md
}

fn wrapped_paragraphs(count: usize) -> String {
    let mut md = String::new();
    for i in 0..count {
        md.push_str(&format!("para {i}: {}\n\n", "word ".repeat(120)));
    }
    md
}

fn draw_settled(cx: &mut VisualTestContext, editor: &gpui::Entity<EditorView>) -> SettledFrame {
    let mut last = None;
    for _ in 0..8 {
        let drawn = cx.draw(
            point(px(0.0), px(0.0)),
            size(px(VIEW_W), px(VIEW_H)),
            |_, _| EditorElement {
                state: editor.clone(),
            },
        );
        let snap = &drawn.1.frame.snapshot;
        let done = !drawn.1.refresh;
        last = Some((snap.scroll, drawn.1.frame.total_height, snap.caret_device));
        if done {
            break;
        }
    }
    last.expect("a draw happened")
}

fn caret_is_visible(caret: Option<DeviceRect>) -> bool {
    caret.is_some_and(|(_, y, _, h)| y >= -0.5 && y + h <= f64::from(VIEW_H) + 0.5)
}

#[gpui::test]
fn enter_at_the_bottom_edge_keeps_the_caret_inside_the_frame_it_builds(cx: &mut TestAppContext) {
    let mut md = String::new();
    for i in 0..40 {
        md.push_str(&format!("para {i}: {}\n\n", "word ".repeat(18)));
    }
    let (editor, cx) = editor_with_doc(&md, cx);
    focus_editor(&editor, cx);
    place_caret(&editor, cx, 0, 0);
    let _ = draw_settled(cx, &editor);
    for _ in 0..40 {
        cx.simulate_keystrokes("down");
        let _ = draw_settled(cx, &editor);
    }

    crate::view::prepaint::clear_built_frames();
    for _ in 0..4 {
        cx.simulate_keystrokes("enter");
        let _ = draw_settled(cx, &editor);
    }
    let frames = crate::view::prepaint::built_frames();

    assert!(
        !frames.is_empty(),
        "the keystroke did not build a frame at all"
    );
    let outside: Vec<_> = frames
        .iter()
        .filter(|(_, caret)| !caret_is_visible(*caret))
        .collect();
    assert!(
        outside.is_empty(),
        "{} of {} frames were built with the caret outside the viewport: {outside:?}",
        outside.len(),
        frames.len()
    );
}

#[gpui::test]
fn arrow_keys_keep_the_caret_inside_the_viewport(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc(&tall_mixed_doc(), cx);
    focus_editor(&editor, cx);
    place_caret(&editor, cx, 0, 0);
    let _ = draw_settled(cx, &editor);
    let mut lost = Vec::new();
    for i in 0..80 {
        cx.simulate_keystrokes("down");
        let (_, _, caret) = draw_settled(cx, &editor);
        if !caret_is_visible(caret) {
            lost.push((i, caret));
        }
    }
    assert!(
        lost.is_empty(),
        "the caret left the viewport on {} of 80 presses: {lost:?}",
        lost.len()
    );
}

#[gpui::test]
fn a_single_arrow_press_moves_the_caret_by_one_line(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc(&wrapped_paragraphs(20), cx);
    focus_editor(&editor, cx);
    place_caret(&editor, cx, 10, 0);
    let (scroll, _, caret) = draw_settled(cx, &editor);
    let (_, y, _, h) = caret.expect("the caret is in view");
    cx.update(|_, app| {
        editor.update(app, |v, _| {
            v.state.scroll = scroll + y - (f64::from(VIEW_H) - h) - 1.0;
            v.follow_caret = false;
        })
    });
    let cursor = |cx: &mut VisualTestContext| {
        cx.update(|_, app| {
            let v = editor.read(app);
            (v.state.cursor.block, v.state.cursor.offset)
        })
    };
    let (block, before) = cursor(cx);
    cx.simulate_keystrokes("down");
    let _ = draw_settled(cx, &editor);
    let (at, after) = cursor(cx);
    assert_eq!(
        at, block,
        "a caret on the last visible line jumped out of the paragraph to offset {after}"
    );
    assert!(
        after > before,
        "a caret on the last visible line did not step a line: {before} -> {after}"
    );
}

#[gpui::test]
fn down_from_the_start_of_a_wrapped_paragraph_reaches_the_next_line(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc(&wrapped_paragraphs(6), cx);
    focus_editor(&editor, cx);
    place_caret(&editor, cx, 2, 0);
    let (_, _, before) = draw_settled(cx, &editor);
    let (bx, by, _, _) = before.expect("the caret is painted");
    let (block, offset) = cursor_of(&editor, cx);

    cx.simulate_keystrokes("down");

    let (_, _, after) = draw_settled(cx, &editor);
    let (ax, ay, _, _) = after.expect("the caret is painted");
    let (block_after, offset_after) = cursor_of(&editor, cx);
    assert_eq!(
        block_after, block,
        "down left the paragraph instead of stepping one line"
    );
    assert!(
        offset_after > offset,
        "down did not advance the offset: {offset} -> {offset_after}"
    );
    assert!(
        ay > by + 1.0,
        "down stayed on the same line: y {by} -> {ay} (offset {offset} -> {offset_after})"
    );
    assert!(
        (ax - bx).abs() < 1.0,
        "down slid to the end of the line: x {bx} -> {ax} (offset {offset} -> {offset_after})"
    );
}

fn cursor_of(
    editor: &gpui::Entity<EditorView>,
    cx: &mut VisualTestContext,
) -> (md_core::block::BlockId, usize) {
    cx.update(|_, app| {
        let v = editor.read(app);
        (v.state.cursor.block, v.state.cursor.offset)
    })
}

#[gpui::test]
fn queued_navigation_paints_the_final_caret_and_selection_on_its_first_draw(
    cx: &mut TestAppContext,
) {
    use crate::view::{CursorMotion, Direction, PendingPage, PendingVertical};
    let (editor, cx) = editor_with_doc(&wrapped_paragraphs(60), cx);
    focus_editor(&editor, cx);
    for page in [false, true] {
        for dir in [Direction::Prev, Direction::Next] {
            for motion in [CursorMotion::Move, CursorMotion::Extend] {
                place_caret(&editor, cx, 30, 200);
                let _ = draw_settled(cx, &editor);
                let before = cursor_of(&editor, cx);
                cx.update(|_, app| {
                    editor.update(app, |v, _| {
                        if page {
                            v.pending_page = Some(PendingPage {
                                dir,
                                motion,
                                anchor: None,
                            });
                        } else {
                            v.pending_vertical = Some(PendingVertical {
                                dir,
                                motion,
                                column: None,
                            });
                        }
                    });
                });
                crate::view::prepaint::clear_built_frames();
                let drawn = cx
                    .draw(
                        point(px(0.0), px(0.0)),
                        size(px(VIEW_W), px(VIEW_H)),
                        |_, _| EditorElement {
                            state: editor.clone(),
                        },
                    )
                    .1;
                let built = crate::view::prepaint::built_frames();
                assert!(built.len() <= 4, "navigation work must be bounded");
                assert!(
                    !drawn.refresh,
                    "ordinary navigation should settle before painting"
                );
                assert!(caret_is_visible(drawn.frame.caret_device));
                let after = cursor_of(&editor, cx);
                assert_ne!(before, after);
                assert_eq!(after > before, dir == Direction::Next);
                cx.update(|_, app| {
                    let v = editor.read(app);
                    assert!(v.pending_page.is_none() && v.pending_vertical.is_none());
                    assert!(v.vertical_verify.is_none() && !v.follow_caret);
                    if motion == CursorMotion::Extend {
                        let (anchor, end) = v.state.selection.expect("extended selection");
                        assert_eq!((anchor.block, anchor.offset), before);
                        assert_eq!((end.block, end.offset), after);
                        assert!(!drawn.frame.selection_device.is_empty());
                    } else {
                        assert!(v.state.selection.is_none());
                        assert!(drawn.frame.selection_device.is_empty());
                    }
                });
                let first = (
                    drawn.frame.scroll,
                    drawn.frame.caret_device,
                    drawn.frame.selection_device.clone(),
                );
                drop(drawn);
                let next = cx
                    .draw(
                        point(px(0.0), px(0.0)),
                        size(px(VIEW_W), px(VIEW_H)),
                        |_, _| EditorElement {
                            state: editor.clone(),
                        },
                    )
                    .1;
                assert_eq!(
                    first,
                    (
                        next.frame.scroll,
                        next.frame.caret_device,
                        next.frame.selection_device.clone()
                    )
                );
                assert_eq!(after, cursor_of(&editor, cx));
            }
        }
    }
}

#[gpui::test]
fn page_keys_scroll_a_page_and_keep_the_caret_in_view(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc(&tall_mixed_doc(), cx);
    focus_editor(&editor, cx);
    place_caret(&editor, cx, 0, 0);
    let (top, total, _) = draw_settled(cx, &editor);
    assert_eq!(top, 0.0);
    let mut scroll = top;
    for i in 0..8 {
        cx.simulate_keystrokes("pagedown");
        let (next, _, caret) = draw_settled(cx, &editor);
        assert!(
            next > scroll,
            "pagedown {i} did not move the viewport: {scroll} -> {next}"
        );
        assert!(
            caret_is_visible(caret),
            "pagedown {i} left the caret outside the viewport: {caret:?}"
        );
        scroll = next;
    }
    assert!(
        scroll < total - f64::from(VIEW_H),
        "the pages ran off the end of the document"
    );
    for i in 0..8 {
        cx.simulate_keystrokes("pageup");
        let (next, _, caret) = draw_settled(cx, &editor);
        assert!(
            next < scroll,
            "pageup {i} did not move the viewport: {scroll} -> {next}"
        );
        assert!(
            caret_is_visible(caret),
            "pageup {i} left the caret outside the viewport: {caret:?}"
        );
        scroll = next;
    }
    assert_eq!(
        scroll, top,
        "pageup did not return to the start of the document"
    );
}

#[gpui::test]
fn scrolling_estimated_blocks_paints_at_the_requested_offset(cx: &mut TestAppContext) {
    let mut md = String::new();
    for i in 0..120 {
        let words = [3, 9, 20, 40, 70][i % 5];
        md.push_str(&format!(
            "para {i}: {}\n\n",
            format!("word{i} ").repeat(words)
        ));
    }
    let (editor, cx) = editor_with_doc(&md, cx);
    focus_editor(&editor, cx);
    let draw = |cx: &mut VisualTestContext, editor: &gpui::Entity<EditorView>| {
        let drawn = cx.draw(
            point(px(0.0), px(0.0)),
            size(px(800.0), px(600.0)),
            |_, _| EditorElement {
                state: editor.clone(),
            },
        );
        drawn.1.frame.snapshot.scroll
    };
    place_caret(&editor, cx, 20, 0);
    let _ = draw(cx, &editor);
    cx.update(|_, app| {
        app.write_to_clipboard(gpui::ClipboardItem::new_string(
            "## t\n\n```rust\nfn x() {}\n```\n\n- a\n- b\n".into(),
        ))
    });
    cx.simulate_keystrokes("secondary-v");
    let mut drift = Vec::new();
    for _ in 0..120 {
        let want = cx.update(|_, app| {
            editor.update(app, |v, _| {
                v.state.scroll += 13.0;
                v.state.scroll
            })
        });
        let got = draw(cx, &editor);
        if (got - want).abs() > 1e-6 {
            drift.push((want, got));
        }
    }
    assert!(
        drift.is_empty(),
        "what was painted drifted from what was requested: {drift:?}"
    );
}

#[gpui::test]
fn select_all_delete_paints_the_empty_document_at_the_top(cx: &mut TestAppContext) {
    let mut md = String::new();
    for i in 0..120 {
        let words = [3, 9, 20, 40, 70][i % 5];
        md.push_str(&format!(
            "para {i}: {}\n\n",
            format!("word{i} ").repeat(words)
        ));
    }
    let (editor, cx) = editor_with_doc(&md, cx);
    focus_editor(&editor, cx);
    let draw = |cx: &mut VisualTestContext, editor: &gpui::Entity<EditorView>| {
        let drawn = cx.draw(
            point(px(0.0), px(0.0)),
            size(px(800.0), px(600.0)),
            |_, _| EditorElement {
                state: editor.clone(),
            },
        );
        let snap = &drawn.1.frame.snapshot;
        (
            snap.scroll,
            drawn.1.frame.total_height,
            snap.caret_device,
            snap.texts.len(),
        )
    };
    place_caret(&editor, cx, 0, 0);
    let _ = draw(cx, &editor);
    cx.update(|_, app| {
        editor.update(app, |v, _| {
            v.state.scroll = 4_000.0;
        })
    });
    let (before, _, _, _) = draw(cx, &editor);
    assert!(before > 0.0);
    cx.simulate_keystrokes("secondary-a");
    let _ = draw(cx, &editor);
    cx.simulate_keystrokes("backspace");

    let (scroll, total, caret, texts) = draw(cx, &editor);
    let state_scroll = cx.update(|_, app| editor.read(app).state.scroll);
    assert_eq!(scroll, 0.0, "an empty document still painted at {scroll}");
    assert_eq!(
        state_scroll, 0.0,
        "the scroll amount is stuck outside the document: {state_scroll}"
    );
    assert!(
        total <= 600.0,
        "an empty document's total height is {total}"
    );
    assert!(caret.is_some(), "the empty document painted no caret");
    assert_eq!(texts, 1, "the empty document published {texts} text pieces");

    cx.simulate_keystrokes("z");
    let (scroll, _, typed_caret, texts) = draw(cx, &editor);
    assert_eq!(scroll, 0.0);
    assert_eq!(
        texts, 2,
        "the body plus the trailing empty paragraph published {texts} text pieces"
    );
    let (x0, _, _, _) = caret.expect("caret");
    let (x1, _, _, _) = typed_caret.expect("caret after typing");
    assert!(
        x1 > x0,
        "after typing the caret did not move forward: {x0} -> {x1}"
    );
    let md_after = cx.update(|_, app| editor.read(app).state.doc.document.to_markdown());
    assert_eq!(md_after, "z");
}

#[gpui::test]
fn shrinking_the_document_pulls_the_viewport_back_into_range(cx: &mut TestAppContext) {
    let mut md = String::new();
    for i in 0..120 {
        md.push_str(&format!("para {i}: {}\n\n", "word ".repeat(20)));
    }
    let (editor, cx) = editor_with_doc(&md, cx);
    focus_editor(&editor, cx);
    let draw = |cx: &mut VisualTestContext, editor: &gpui::Entity<EditorView>| {
        let drawn = cx.draw(
            point(px(0.0), px(0.0)),
            size(px(800.0), px(600.0)),
            |_, _| EditorElement {
                state: editor.clone(),
            },
        );
        let snap = &drawn.1.frame.snapshot;
        (snap.scroll, drawn.1.frame.total_height, snap.caret_device)
    };
    place_caret(&editor, cx, 0, 0);
    let _ = draw(cx, &editor);
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_keystrokes("backspace");
    cx.update(|_, app| {
        editor.update(app, |v, _| {
            v.state.scroll = 4_000.0;
            v.follow_caret = false;
        })
    });
    let (scroll, total, caret) = draw(cx, &editor);
    assert!(
        total <= 600.0,
        "an empty document's total height is {total}"
    );
    assert_eq!(
        scroll, 0.0,
        "the viewport stayed outside the document at {scroll}"
    );
    let (_, y, _, _) = caret.expect("caret");
    assert!(y >= 0.0, "the caret is painted above the viewport at {y}");
}

#[gpui::test]
fn select_all_does_not_move_the_viewport(cx: &mut TestAppContext) {
    let mut md = String::new();
    for i in 0..120 {
        md.push_str(&format!("para {i}: {}\n\n", "word ".repeat(20)));
    }
    let (editor, cx) = editor_with_doc(&md, cx);
    focus_editor(&editor, cx);
    let draw = |cx: &mut VisualTestContext, editor: &gpui::Entity<EditorView>| {
        let drawn = cx.draw(
            point(px(0.0), px(0.0)),
            size(px(800.0), px(600.0)),
            |_, _| EditorElement {
                state: editor.clone(),
            },
        );
        drawn.1.frame.snapshot.scroll
    };
    place_caret(&editor, cx, 0, 0);
    let _ = draw(cx, &editor);
    cx.update(|_, app| {
        editor.update(app, |v, _| {
            v.state.scroll = 2_000.0;
        })
    });
    let before = draw(cx, &editor);
    assert!(
        (before - 2_000.0).abs() < 1.0,
        "even the starting viewport is wrong: {before}"
    );

    cx.simulate_keystrokes("secondary-a");
    let after = draw(cx, &editor);
    let state_scroll = cx.update(|_, app| editor.read(app).state.scroll);
    assert!(
        (after - before).abs() < 1.0,
        "select-all flung the viewport to {after}"
    );
    assert_eq!(
        state_scroll, 2_000.0,
        "select-all changed the scroll amount: {state_scroll}"
    );

    let (sel, first, last, end) = cx.update(|_, app| {
        let v = editor.read(app);
        let mut leaves = v.state.doc.text_leaves();
        if leaves.len() > 1 {
            let last = *leaves.last().expect("leaf");
            if v.state.doc.kind(last) == Some(BlockKind::Paragraph)
                && v.state.doc.caret_text(last).is_some_and(|t| t.is_empty())
            {
                leaves.pop();
            }
        }
        let last = *leaves.last().expect("leaf");
        let end = v.state.doc.caret_text(last).map_or(0, |t| t.len());
        (v.state.selection, leaves[0], last, end)
    });
    let (anchor, head) = sel.expect("select-all must leave a selection");
    assert_eq!((anchor.block, anchor.offset), (first, 0));
    assert_eq!((head.block, head.offset), (last, end));
}

#[cfg(feature = "bench-support")]
#[gpui::test]
fn probe_keeps_followup_pending_after_prepaint_transfers_the_stale_flag(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc(&tall_mixed_doc(), cx);
    focus_editor(&editor, cx);
    let _ = draw_settled(cx, &editor);
    // Inspect in the same foreground update: TestAppContext may otherwise
    // flush the followup draw automatically before the assertion runs.
    cx.update(|window, app| {
        editor.update(app, |view, _| view.stale_paint = true);
        window.refresh();
        let _ = window.draw(app);
        let view = editor.read(app);
        assert!(!view.stale_paint, "prepaint consumed the original flag");
        assert!(
            view.probe_pending_visual(),
            "the probe must still wait for the queued draw"
        );
    });
    let _ = draw_settled(cx, &editor);
    assert!(!cx.update(|_, app| editor.read(app).probe_pending_visual()));
}
