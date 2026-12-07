use super::support::{editor_with_doc, focus_editor, place_caret};
use crate::view::clipboard::hosts_plain_text_paste;
use crate::view::{CursorMotion, EditorElement, EditorView};
use gpui::TestAppContext;
use gpui::VisualTestContext;
use gpui::{Modifiers, MouseButton, point, px, size};
use md_core::block::BlockKind;
use md_core::doc::Cursor;

fn clipboard(cx: &mut VisualTestContext) -> String {
    cx.update(|_, app| {
        app.read_from_clipboard()
            .and_then(|it| it.text())
            .unwrap_or_default()
    })
}

fn well_copy_point(
    editor: &gpui::Entity<EditorView>,
    cx: &mut VisualTestContext,
    kind: BlockKind,
    nth: usize,
) -> (f32, f32) {
    let (_, prepaint) = cx.draw(
        point(px(0.0), px(0.0)),
        size(px(800.0), px(600.0)),
        |_, _| EditorElement {
            state: editor.clone(),
        },
    );
    let piece = prepaint
        .frame
        .snapshot
        .texts
        .iter()
        .filter(|t| t.kind == kind && !t.edit_source)
        .nth(nth)
        .unwrap_or_else(|| panic!("piece {nth} of {kind:?} must be in the first frame"))
        .clone();
    let card = prepaint
        .frame
        .decorations
        .iter()
        .find(|d| d.hit_block == piece.block && d.role == piece.box_id.role)
        .map(|d| d.rect_device)
        .unwrap_or_else(|| {
            panic!("the well-card decoration of {kind:?} must be in the first frame")
        });
    cx.update(|_, app| {
        let view = editor.read(app);
        let d = &view.state.theme.decoration;
        (
            card.0 as f32 + card.2 as f32 - d.well_lang_right as f32 - 8.0,
            card.1 as f32 + d.well_head_h as f32 * 0.5,
        )
    })
}

#[gpui::test]
fn double_click_selects_unicode_word(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("hello world\n", cx);
    focus_editor(&editor, cx);
    place_caret(&editor, cx, 0, 2);
    let span = cx.update(|_, app| {
        editor.update(app, |view, _| {
            view.select_word_at(view.state.cursor);
            view.state.selection.map(|(a, b)| (a.offset, b.offset))
        })
    });
    assert_eq!(span, Some((0, 5)));
}

#[gpui::test]
fn double_click_selects_cjk_ideograph(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("😀😀😀😀\n", cx);
    focus_editor(&editor, cx);
    place_caret(&editor, cx, 0, 0);
    let span = cx.update(|_, app| {
        editor.update(app, |view, _| {
            view.select_word_at(view.state.cursor);
            view.state.selection.map(|(a, b)| (a.offset, b.offset))
        })
    });
    assert_eq!(span, Some((0, "😀".len())));
}

fn select_range(
    editor: &gpui::Entity<EditorView>,
    cx: &mut VisualTestContext,
    leaf: usize,
    from: usize,
    to: usize,
) {
    place_caret(editor, cx, leaf, from);
    cx.update(|_, app| {
        editor.update(app, |view, _| {
            let block = view.state.doc.text_leaves()[leaf];
            view.place_cursor(Cursor { block, offset: to }, CursorMotion::Extend);
        })
    });
}

fn leaf_texts(editor: &gpui::Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, app| {
        let view = editor.read(app);
        let mut texts: Vec<String> = view
            .state
            .doc
            .text_leaves()
            .into_iter()
            .map(|b| view.state.doc.text(b).unwrap_or("").to_string())
            .collect();
        if texts.len() > 1 && texts.last().is_some_and(|s| s.is_empty()) {
            texts.pop();
        }
        texts
    })
}

#[gpui::test]
fn ctrl_c_copies_selection_as_markdown(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("hello **bold** world\n", cx);
    focus_editor(&editor, cx);
    place_caret(&editor, cx, 0, 8);
    assert_eq!(
        leaf_texts(&editor, cx),
        vec!["hello **bold** world".to_string()]
    );
    select_range(&editor, cx, 0, 6, 14);
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(cx), "**bold**");
    assert_eq!(
        leaf_texts(&editor, cx),
        vec!["hello **bold** world".to_string()]
    );
}

#[gpui::test]
fn extending_selection_keeps_revealed_inline(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("hello **bold** world\n", cx);
    focus_editor(&editor, cx);
    place_caret(&editor, cx, 0, 8);
    assert!(leaf_texts(&editor, cx)[0].contains("**"));
    select_range(&editor, cx, 0, 6, 14);
    assert_eq!(
        leaf_texts(&editor, cx),
        vec!["hello **bold** world".to_string()]
    );
}

#[gpui::test]
fn dragging_out_of_a_collapsed_paragraph_keeps_inline_source(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("hello **bold** world\n\nbeta\n", cx);
    focus_editor(&editor, cx);
    cx.update(|_, app| {
        editor.update(app, |view, _| {
            let leaves = view.state.doc.text_leaves();
            view.state.cursor = Cursor {
                block: leaves[0],
                offset: 6,
            };
            view.select_anchor = None;
            view.place_cursor(
                Cursor {
                    block: leaves[1],
                    offset: 2,
                },
                CursorMotion::Extend,
            );
        })
    });
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(cx), "**bold** world\n\nbe");
}

#[gpui::test]
fn ctrl_c_without_a_selection_leaves_the_clipboard_alone(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("hello\n", cx);
    focus_editor(&editor, cx);
    cx.update(|_, app| app.write_to_clipboard(gpui::ClipboardItem::new_string("keep".into())));
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(cx), "keep");
}

#[gpui::test]
fn ctrl_v_pastes_into_the_same_paragraph(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("hello\n", cx);
    focus_editor(&editor, cx);
    cx.update(|_, app| app.write_to_clipboard(gpui::ClipboardItem::new_string("xx".into())));
    cx.update(|_, app| {
        editor.update(app, |view, _| {
            let block = view.state.doc.text_leaves()[0];
            view.place_cursor(Cursor { block, offset: 2 }, CursorMotion::Move);
        })
    });
    cx.simulate_keystrokes("secondary-v");
    assert_eq!(leaf_texts(&editor, cx), vec!["hexxllo".to_string()]);
    let offset = cx.update(|_, app| editor.read(app).state.cursor.offset);
    assert_eq!(offset, 4);
}

#[gpui::test]
fn copy_then_paste_round_trips_inline_source(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("hello **bold** world\n", cx);
    focus_editor(&editor, cx);
    place_caret(&editor, cx, 0, 8);
    select_range(&editor, cx, 0, 6, 14);
    cx.simulate_keystrokes("secondary-c");
    cx.update(|_, app| {
        editor.update(app, |view, _| {
            let block = view.state.doc.text_leaves()[0];
            let end = view.state.doc.text(block).unwrap_or("").len();
            view.place_cursor(Cursor { block, offset: end }, CursorMotion::Move);
        })
    });
    cx.simulate_keystrokes("secondary-v");
    let markdown = cx.update(|_, app| editor.read(app).state.doc.document.to_markdown());
    assert_eq!(markdown, "hello **bold** world**bold**");
    let leaves = cx.update(|_, app| editor.read(app).state.doc.text_leaves().len());
    assert_eq!(leaves, 2);
}

#[gpui::test]
fn ctrl_x_cuts_the_selection_and_undo_restores_it(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("alpha\n\nbeta\n", cx);
    focus_editor(&editor, cx);
    cx.update(|_, app| {
        editor.update(app, |view, _| {
            let leaves = view.state.doc.text_leaves();
            view.state.cursor = Cursor {
                block: leaves[0],
                offset: 2,
            };
            view.select_anchor = None;
            view.place_cursor(
                Cursor {
                    block: leaves[1],
                    offset: 3,
                },
                CursorMotion::Extend,
            );
        })
    });
    cx.simulate_keystrokes("secondary-x");
    assert_eq!(clipboard(cx), "pha\n\nbet");
    assert_eq!(leaf_texts(&editor, cx), vec!["ala".to_string()]);
    cx.update(|_, app| editor.update(app, |view, _| view.undo()));
    assert_eq!(
        leaf_texts(&editor, cx),
        vec!["alpha".to_string(), "beta".to_string()]
    );
}

#[gpui::test]
fn paste_inside_a_code_block_stays_literal(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("```rust\nfn x() {}\n```\n", cx);
    focus_editor(&editor, cx);
    cx.update(|_, app| app.write_to_clipboard(gpui::ClipboardItem::new_string("# t\n".into())));
    cx.update(|_, app| {
        editor.update(app, |view, _| {
            let block = view.state.doc.text_leaves()[0];
            view.place_cursor(Cursor { block, offset: 0 }, CursorMotion::Move);
        })
    });
    cx.simulate_keystrokes("secondary-v");
    let (kinds, text) = cx.update(|_, app| {
        let view = editor.read(app);
        let leaves = view.state.doc.text_leaves();
        (
            leaves
                .iter()
                .filter_map(|&b| view.state.doc.kind(b))
                .collect::<Vec<_>>(),
            view.state.doc.text(leaves[0]).unwrap_or("").to_string(),
        )
    });
    assert_eq!(kinds[0], BlockKind::CodeBlock);
    assert_eq!(text, "# t\nfn x() {}");
}

#[gpui::test]
fn ctrl_a_then_copy_takes_the_whole_document(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("# title\n\nhello\n\n- a\n- b\n", cx);
    focus_editor(&editor, cx);
    cx.simulate_keystrokes("secondary-a");
    let span = cx.update(|_, app| {
        let view = editor.read(app);
        view.state.selection.map(|(a, b)| (a.offset, b.offset))
    });
    assert_eq!(span, Some((0, 1)));
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(cx), "# title\n\nhello\n\n- a\n- b");
}

#[gpui::test]
fn well_head_copy_button_exports_the_whole_block(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("```rust\nfn x() {}\n```\n", cx);
    focus_editor(&editor, cx);
    let (x, y) = well_copy_point(&editor, cx, BlockKind::CodeBlock, 0);
    let caret_before = cx.update(|_, app| editor.read(app).state.cursor.block);
    cx.simulate_mouse_down(point(px(x), px(y)), MouseButton::Left, Modifiers::none());
    assert_eq!(clipboard(cx), "```rust\nfn x() {}\n```");
    cx.update(|_, app| {
        let view = editor.read(app);
        assert_eq!(
            view.well_copy_done,
            Some(caret_before),
            "the checkmark state must land on the clicked block"
        );
        assert_eq!(
            view.state.cursor.block, caret_before,
            "clicking the copy button must not move the caret"
        );
    });
}

#[gpui::test]
fn well_head_copy_math_exports_the_fence_form(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("$$\nR_{dirty} = 1\n$$\n", cx);
    focus_editor(&editor, cx);
    let (x, y) = well_copy_point(&editor, cx, BlockKind::Math, 0);
    cx.simulate_mouse_down(point(px(x), px(y)), MouseButton::Left, Modifiers::none());
    assert_eq!(clipboard(cx), "$$\nR_{dirty} = 1\n$$");
}

#[gpui::test]
fn pasting_a_copied_front_matter_does_not_open_a_second_one(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("---\ntitle: hi\n---\n\nbody\n", cx);
    focus_editor(&editor, cx);
    let (x, y) = well_copy_point(&editor, cx, BlockKind::MetadataBlock, 0);
    cx.simulate_mouse_down(point(px(x), px(y)), MouseButton::Left, Modifiers::none());
    assert_eq!(clipboard(cx), "---\ntitle: hi\n---");

    cx.update(|_, app| {
        editor.update(app, |view, _| {
            let block = view.state.doc.text_leaves()[1];
            let offset = view.state.doc.text(block).unwrap_or("").len();
            view.place_cursor(Cursor { block, offset }, CursorMotion::Move);
        })
    });
    cx.simulate_keystrokes("secondary-v");
    cx.update(|_, app| {
        let view = editor.read(app);
        let leaves = view.state.doc.text_leaves();
        let kinds: Vec<BlockKind> = leaves
            .iter()
            .filter_map(|&b| view.state.doc.kind(b))
            .collect();
        assert_eq!(
            kinds
                .iter()
                .filter(|k| **k == BlockKind::MetadataBlock)
                .count(),
            1,
            "a paste must not open a second front matter: {kinds:?}"
        );
        assert_eq!(
            view.state.doc.document.to_markdown(),
            "---\ntitle: hi\n---\n\nbody\n\n---\n\ntitle: hi\n\n---\n"
        );
    });
}

#[gpui::test]
fn well_copy_check_mark_fades_and_a_second_click_resets_it(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("```rust\nfn a() {}\n```\n\n```python\nprint(1)\n```\n", cx);
    focus_editor(&editor, cx);
    let (ax, ay) = well_copy_point(&editor, cx, BlockKind::CodeBlock, 0);
    cx.simulate_mouse_down(point(px(ax), px(ay)), MouseButton::Left, Modifiers::none());
    let first = cx.update(|_, app| editor.read(app).well_copy_done);
    assert!(first.is_some(), "the first click must light the checkmark");

    let (bx, by) = well_copy_point(&editor, cx, BlockKind::CodeBlock, 1);
    cx.simulate_mouse_down(point(px(bx), px(by)), MouseButton::Left, Modifiers::none());
    cx.update(|_, app| {
        let view = editor.read(app);
        let done = view
            .well_copy_done
            .expect("the checkmark must still be lit after the second click");
        assert_ne!(
            Some(done),
            first,
            "the second click must move to another block, not be erased by the old task reverting"
        );
    });

    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1600));
    cx.run_until_parked();
    cx.update(|_, app| {
        assert_eq!(
            editor.read(app).well_copy_done,
            None,
            "the checkmark must revert when the timer fires"
        );
    });
}

#[gpui::test]
fn select_all_backspace_clears_a_heading_document(cx: &mut TestAppContext) {
    for md in ["# heading\n123\n", "# heading\n\n123\n"] {
        let (editor, cx) = editor_with_doc(md, cx);
        focus_editor(&editor, cx);
        cx.simulate_keystrokes("secondary-a");
        cx.simulate_keystrokes("backspace");
        cx.update(|_, app| {
            let view = editor.read(app);
            let leaves = view.state.doc.text_leaves();
            assert_eq!(leaves.len(), 1, "{md:?}");
            assert_eq!(
                view.state.doc.kind(leaves[0]),
                Some(BlockKind::Paragraph),
                "{md:?}"
            );
            assert_eq!(view.state.doc.text(leaves[0]), Some(""), "{md:?}");
            assert_eq!(
                view.state.doc.document.to_markdown(),
                "",
                "{md:?} must not leave the heading marker behind"
            );
        });
    }
}

#[gpui::test]
fn select_all_backspace_clears_a_single_block_document(cx: &mut TestAppContext) {
    for md in [
        "# heading\n",
        "> quote\n",
        "```\ncode\n```\n",
        "```\n```\n",
        "> - item\n",
        "> | a | b |\n> | --- | --- |\n> | c | d |\n",
        "> > ---\n",
        "> ```\n> ```\n",
        "- ```\n  ```\n",
        "> #\n",
        "-\n",
        "[^1]:\n",
        "---\n\n---\n",
    ] {
        let (editor, cx) = editor_with_doc(md, cx);
        focus_editor(&editor, cx);
        cx.simulate_keystrokes("secondary-a");
        cx.simulate_keystrokes("backspace");
        cx.update(|_, app| {
            let view = editor.read(app);
            let leaves = view.state.doc.text_leaves();
            assert_eq!(leaves.len(), 1, "{md:?}");
            assert_eq!(
                view.state.doc.kind(leaves[0]),
                Some(BlockKind::Paragraph),
                "{md:?}"
            );
            assert_eq!(view.state.doc.text(leaves[0]), Some(""), "{md:?}");
            assert_eq!(
                view.state.doc.document.to_markdown(),
                "",
                "{md:?} must not leave the block marker behind"
            );
        });
    }
}

#[gpui::test]
fn select_all_backspace_clears_a_front_matter_opened_by_the_keyboard(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("", cx);
    focus_editor(&editor, cx);
    cx.simulate_input("---");
    cx.simulate_keystrokes("enter");
    cx.update(|_, app| {
        let view = editor.read(app);
        assert_eq!(
            view.state.doc.kind(view.state.doc.text_leaves()[0]),
            Some(BlockKind::MetadataBlock),
            "the dash rule on the first line must open a front matter"
        );
    });

    cx.simulate_keystrokes("secondary-a");
    cx.update(|_, app| {
        let view = editor.read(app);
        let (anchor, head) = view
            .state
            .selection
            .expect("select all must keep a selection on a front matter");
        assert_ne!(
            anchor, head,
            "select all must not collapse onto a caret inside the front matter"
        );
    });

    cx.simulate_keystrokes("backspace");
    cx.update(|_, app| {
        let view = editor.read(app);
        let leaves = view.state.doc.text_leaves();
        assert_eq!(leaves.len(), 1);
        assert_eq!(view.state.doc.kind(leaves[0]), Some(BlockKind::Paragraph));
        assert_eq!(view.state.doc.text(leaves[0]), Some(""));
        assert_eq!(
            view.state.doc.document.to_markdown(),
            "",
            "select all must not leave the front matter behind"
        );
    });
}

#[gpui::test]
fn select_all_backspace_clears_a_document_that_opens_with_a_break(cx: &mut TestAppContext) {
    for md in ["---\n123\n", "123\n\n---\n", "---\n"] {
        let (editor, cx) = editor_with_doc(md, cx);
        focus_editor(&editor, cx);
        cx.simulate_keystrokes("secondary-a");
        cx.simulate_keystrokes("backspace");
        cx.update(|_, app| {
            let view = editor.read(app);
            let leaves = view.state.doc.text_leaves();
            assert_eq!(leaves.len(), 1, "{md:?}");
            assert_eq!(
                view.state.doc.kind(leaves[0]),
                Some(BlockKind::Paragraph),
                "{md:?}"
            );
            assert_eq!(
                view.state.doc.document.to_markdown(),
                "",
                "{md:?} must not leave the thematic break behind"
            );
        });
    }
}

#[gpui::test]
fn backspace_after_selecting_text_inside_a_fenced_quote_keeps_the_container(
    cx: &mut TestAppContext,
) {
    let (editor, cx) = editor_with_doc("> ```\n> abc\n> ```\n", cx);
    focus_editor(&editor, cx);
    select_range(&editor, cx, 0, 0, 3);
    cx.simulate_keystrokes("backspace");
    let markdown = cx.update(|_, app| editor.read(app).state.doc.document.to_markdown());
    assert_eq!(markdown, "> ```\n> ```\n");
}

#[gpui::test]
fn backspace_after_selecting_part_of_a_quoted_paragraph_keeps_the_quote(cx: &mut TestAppContext) {
    for (md, from, to, expected) in [
        ("> abc\n", 1, 3, "> a"),
        ("> abc\n", 0, 3, "> \n>\n"),
        ("- abc\n", 1, 3, "- a"),
        ("> > abc\n", 0, 3, "> > \n> >\n"),
    ] {
        let (editor, cx) = editor_with_doc(md, cx);
        focus_editor(&editor, cx);
        select_range(&editor, cx, 0, from, to);
        cx.simulate_keystrokes("backspace");
        let markdown = cx.update(|_, app| editor.read(app).state.doc.document.to_markdown());
        assert_eq!(markdown, expected, "{md:?} {from}..{to}");
    }
}

#[gpui::test]
fn paste_host_reads_through_a_select_all_that_reaches_a_break(cx: &mut TestAppContext) {
    for md in ["---\n123\n", "123\n\n---\n"] {
        let (editor, cx) = editor_with_doc(md, cx);
        focus_editor(&editor, cx);
        cx.simulate_keystrokes("secondary-a");
        cx.update(|_, app| {
            assert_eq!(
                editor.read(app).paste_host(),
                Some(BlockKind::Paragraph),
                "{md:?}"
            );
        });
    }
}

#[gpui::test]
fn cross_block_paste_uses_the_first_text_kind_in_both_directions(cx: &mut TestAppContext) {
    use md_core::document::{Command, PasteIntent};
    let filler = "middle paragraph\n\n".repeat(80);
    let cases = [
        (
            "```\nfirst code\n```\n\nlast paragraph\n".to_owned(),
            BlockKind::CodeBlock,
        ),
        (
            "first paragraph\n\n```\nlast code\n```\n".to_owned(),
            BlockKind::Paragraph,
        ),
        (
            "```\nfirst code\n```\n\n```\nlast code\n```\n".to_owned(),
            BlockKind::CodeBlock,
        ),
        (
            format!("first paragraph\n\n{filler}last paragraph\n"),
            BlockKind::Paragraph,
        ),
        (
            format!("```\nfirst code\n```\n\n{filler}last paragraph\n"),
            BlockKind::CodeBlock,
        ),
        (
            "| first | second |\n| --- | --- |\n| third | last |\n".to_owned(),
            BlockKind::Paragraph,
        ),
    ];
    for (source, expected_kind) in cases {
        for reverse in [false, true] {
            let (editor, cx) = editor_with_doc(&source, cx);
            focus_editor(&editor, cx);
            let (before, expected, expected_cursor, selection) = cx.update(|_, app| {
                editor.update(app, |view, _| {
                    let leaves: Vec<_> = view
                        .state
                        .doc
                        .text_leaves()
                        .into_iter()
                        .filter(|&id| {
                            view.state
                                .doc
                                .caret_text(id)
                                .is_some_and(|text| !text.is_empty())
                        })
                        .collect();
                    let first = Cursor {
                        block: leaves[0],
                        offset: 1,
                    };
                    let last = Cursor {
                        block: *leaves.last().unwrap(),
                        offset: 2,
                    };
                    let (anchor, head) = if reverse {
                        (last, first)
                    } else {
                        (first, last)
                    };
                    view.place_cursor(anchor, CursorMotion::Move);
                    view.place_cursor(head, CursorMotion::Extend);
                    assert_eq!(
                        view.paste_host(),
                        Some(expected_kind),
                        "{source:?}, reverse={reverse}"
                    );
                    let before = view.state.doc.document.to_markdown();
                    let selection = view.editing_sel();
                    let mut reference = md_core::doc::Doc::new(view.state.doc.document.clone());
                    reference.enable_trailing_blank();
                    let intent = if expected_kind == BlockKind::CodeBlock {
                        PasteIntent::PlainText
                    } else {
                        PasteIntent::IndependentFragment
                    };
                    let cursor = reference.apply(
                        selection,
                        Command::Paste {
                            text: "**new**\n\né€ 👩‍💻".into(),
                            intent,
                        },
                    );
                    (before, reference.document.to_markdown(), cursor, selection)
                })
            });
            cx.update(|_, app| {
                app.write_to_clipboard(gpui::ClipboardItem::new_string("**new**\n\né€ 👩‍💻".into()))
            });
            cx.simulate_keystrokes("secondary-v");
            cx.update(|_, app| {
                let view = editor.read(app);
                assert_eq!(
                    view.state.doc.document.to_markdown(),
                    expected,
                    "{source:?}, reverse={reverse}"
                );
                assert_eq!(view.state.cursor, expected_cursor);
                assert!(view.state.selection.is_none());
            });
            cx.simulate_keystrokes("secondary-z");
            cx.update(|_, app| {
                let view = editor.read(app);
                assert_eq!(view.state.doc.document.to_markdown(), before);
                assert_eq!(view.editing_sel(), selection);
            });
            #[cfg(target_os = "macos")]
            cx.simulate_keystrokes("secondary-shift-z");
            #[cfg(not(target_os = "macos"))]
            cx.simulate_keystrokes("secondary-y");
            cx.update(|_, app| {
                let view = editor.read(app);
                assert_eq!(view.state.doc.document.to_markdown(), expected);
                assert_eq!(view.state.cursor, expected_cursor);
            });
        }
    }
}

#[gpui::test]
fn paste_host_preserves_textless_and_missing_endpoint_fallbacks(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("---\n\n```\ncode\n```\n\nparagraph\n\n---\n", cx);
    cx.update(|_, app| {
        editor.update(app, |view, _| {
            let leaves = view.state.doc.text_leaves();
            let code = leaves
                .iter()
                .copied()
                .find(|&id| view.state.doc.kind(id) == Some(BlockKind::CodeBlock))
                .unwrap();
            let paragraph = leaves
                .iter()
                .copied()
                .find(|&id| view.state.doc.caret_text(id) == Some("paragraph"))
                .unwrap();
            let whole = view.state.doc.whole_document_sel().unwrap();
            let cases = [
                (whole.anchor.block, paragraph, BlockKind::CodeBlock),
                (paragraph, whole.head.block, BlockKind::Paragraph),
                (u32::MAX, paragraph, BlockKind::CodeBlock),
                (paragraph, u32::MAX, BlockKind::Paragraph),
                (u32::MAX, u32::MAX - 1, BlockKind::CodeBlock),
                (code, paragraph, BlockKind::CodeBlock),
                (paragraph, code, BlockKind::CodeBlock),
            ];
            for (a, h, expected) in cases {
                view.state.selection = Some((
                    Cursor {
                        block: a,
                        offset: 0,
                    },
                    Cursor {
                        block: h,
                        offset: 0,
                    },
                ));
                assert_eq!(view.paste_host(), Some(expected), "anchor={a}, head={h}");
            }
        })
    });
}

#[test]
fn plain_text_paste_hosts_cover_the_front_matter() {
    for kind in [
        BlockKind::CodeBlock,
        BlockKind::MetadataBlock,
        BlockKind::Mermaid,
        BlockKind::Math,
        BlockKind::TableCell,
        BlockKind::Image,
    ] {
        assert!(
            hosts_plain_text_paste(Some(kind)),
            "{kind:?} must take a literal paste"
        );
    }
    assert!(!hosts_plain_text_paste(Some(BlockKind::Paragraph)));
    assert!(!hosts_plain_text_paste(Some(BlockKind::Heading(2))));
    assert!(!hosts_plain_text_paste(None));
}
