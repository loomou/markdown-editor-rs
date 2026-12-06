use super::support::{editor_with_doc, focus_editor, place_caret};
use crate::view::{EditorElement, EditorView};
use gpui::TestAppContext;
use gpui::VisualTestContext;
use gpui::{point, px, size};
use md_theme::{DocumentTheme, LineBreakMode};
use std::rc::Rc;

#[gpui::test]
fn toggles_match_fresh_layout_with_selection_edits_and_media(cx: &mut TestAppContext) {
    use md_core::doc::Cursor;
    use md_core::document::Command;
    let md = "first paragraph with **bold** text é€😀\n\n> [!TIP]\n> quoted text\n\n99. numbered\n100. item\n    - [x] nested task\n\n| h | value |\n| --- | --- |\n| a | b |\n\n```rust\nfn main() {}\n```\n\n```mermaid\ngraph TD; A-->B\n```\n\n$$\nx^2\n$$\n\n![caption](missing.png)\n";
    let (editor, cx) = editor_with_doc(md, cx);
    focus_editor(&editor, cx);
    cx.run_until_parked();
    let draw = |cx: &mut VisualTestContext| {
        cx.draw(
            point(px(0.0), px(0.0)),
            size(px(450.0), px(2500.0)),
            |_, _| EditorElement {
                state: editor.clone(),
            },
        )
        .1
        .frame
    };
    let _ = draw(cx);
    for (step, (density, mode)) in [
        (0.8, LineBreakMode::Greedy),
        (1.25, LineBreakMode::Optimal),
        (1.0, LineBreakMode::Justify),
        (1.0, LineBreakMode::Greedy),
    ]
    .into_iter()
    .enumerate()
    {
        let state = cx.update(|_, app| {
            editor.update(app, |v, cx| {
                // Leave an edit pending to check the retheme path folds it first.
                match step {
                    0 => {
                        v.apply_cmd(Command::Insert {
                            text: "new text ".into(),
                        });
                    }
                    1 => {
                        v.undo();
                    }
                    2 => {
                        v.redo();
                    }
                    _ => {}
                }
                let block = v.state.cursor.block;
                v.state.selection =
                    Some((Cursor { block, offset: 0 }, Cursor { block, offset: 4 }));
                v.follow_caret = false;
                v.state.scroll = 0.0;
                let before = (
                    v.state.cursor,
                    v.state.selection,
                    v.state.doc.document.revision(),
                );
                let cache = v.state.shape_cache.clone();
                let mut theme = v.state.theme;
                theme.edge_scale = density;
                theme.line_break.mode = mode;
                v.set_theme(theme, cx);
                assert!(Rc::ptr_eq(&cache, &v.state.shape_cache));
                assert!(v.state.incremental.is_some());
                before
            })
        });
        let actual = draw(cx);
        assert!(actual.absent_visible.is_empty());
        cx.update(|_, app| {
            editor.update(app, |v, _| {
                assert_eq!(
                    state,
                    (
                        v.state.cursor,
                        v.state.selection,
                        v.state.doc.document.revision()
                    )
                );
                v.state.incremental = None;
                v.state.last_stable = None;
                v.state.incremental_anchor_override = None;
                v.state.incremental_last_anchor = None;
                v.state.shape_cache = md_content::shaper::ShapeCache::new();
            })
        });
        let expected = draw(cx);
        assert_eq!(actual.caret_device, expected.caret_device);
        assert_eq!(actual.selection_device, expected.selection_device);
        assert_eq!(actual.scroll, expected.scroll);
        let texts = |f: &md_render::snapshot::Frame| {
            f.texts
                .iter()
                .map(|t| {
                    (
                        t.box_id,
                        t.content_origin_device,
                        t.content_width,
                        t.view_height,
                        t.art.rows,
                        t.art.height,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(&actual), texts(&expected), "step {step}");
        let cells = |f: &md_render::snapshot::Frame| {
            f.cells
                .iter()
                .map(|c| {
                    (
                        c.cell_box,
                        c.rect_device,
                        c.content_origin_device,
                        c.art.rows,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(cells(&actual), cells(&expected), "step {step}");
        let decs = |f: &md_render::snapshot::Frame| {
            f.decorations
                .iter()
                .map(|d| {
                    (
                        d.hit_block,
                        d.role,
                        d.rect_device,
                        d.task,
                        d.gutter_label.clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(decs(&actual), decs(&expected), "step {step}");
    }
}

#[gpui::test]
fn toggling_after_scrolling_keeps_remote_caret_geometry_and_edits_correct(cx: &mut TestAppContext) {
    use md_core::document::Command;
    let paragraph = "words sample **strong** ".repeat(25);
    let md = (0..180)
        .map(|i| {
            format!("## Section {i}\n\n{paragraph}\n\n> nested quote\n>\n> - item\n> - second\n\n")
        })
        .collect::<String>();
    let (editor, cx) = editor_with_doc(&md, cx);
    focus_editor(&editor, cx);
    let draw = |cx: &mut VisualTestContext| {
        cx.draw(
            point(px(0.0), px(0.0)),
            size(px(500.0), px(480.0)),
            |_, _| EditorElement {
                state: editor.clone(),
            },
        )
        .1
        .frame
    };
    let _ = draw(cx);
    for (step, density) in [0.8, 1.25, 1.0].into_iter().enumerate() {
        let target = cx.update(|_, app| {
            editor.update(app, |v, _| {
                let leaves = v.state.doc.text_leaves();
                let target = leaves[leaves.len() * (step + 1) / 4];
                v.jump_to_block(target);
                target
            })
        });
        for _ in 0..4 {
            let _ = draw(cx);
        }
        cx.update(|_, app| {
            editor.update(app, |v, cx| {
                let mut theme = v.state.theme;
                theme.edge_scale = density;
                theme.line_break.mode = if step == 1 {
                    LineBreakMode::Justify
                } else {
                    LineBreakMode::Optimal
                };
                v.apply_cmd(Command::Insert {
                    text: "inserted ".into(),
                });
                v.set_theme(theme, cx);
                v.jump_to_block(target);
            })
        });
        let actual = draw(cx);
        assert!(actual.scroll > 0.0);
        assert!(actual.absent_visible.is_empty());
        let caret = actual.caret_device.expect("remote caret remains visible");
        assert!((0.0..80.0).contains(&caret.1), "caret={caret:?}");
        cx.update(|_, app| {
            editor.update(app, |v, _| {
                v.state.incremental = None;
                v.state.last_stable = None;
                v.state.incremental_anchor_override = None;
                v.state.incremental_last_anchor = None;
                v.state.shape_cache = md_content::shaper::ShapeCache::new();
                v.jump_to_block(target);
            })
        });
        let expected = draw(cx);
        let target_shape = |f: &md_render::snapshot::Frame| {
            let text = f
                .texts
                .iter()
                .find(|t| t.box_id.block() == Some(target))
                .expect("target is drawn");
            (
                text.content_width,
                text.view_height,
                text.art.rows,
                text.art.height,
            )
        };
        assert_eq!(target_shape(&actual), target_shape(&expected));
        let expected_caret = expected.caret_device.expect("fresh caret");
        assert!((caret.0 - expected_caret.0).abs() < 0.001);
        assert!((caret.1 - expected_caret.1).abs() < 0.001);
    }
}

#[gpui::test]
fn recoloring_keeps_the_layout_and_the_scroll_position(cx: &mut TestAppContext) {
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
        (
            drawn.1.frame.snapshot.scroll,
            drawn.1.frame.total_height,
            drawn.1.frame.snapshot.texts.len(),
        )
    };

    place_caret(&editor, cx, 0, 0);
    let _ = draw(cx, &editor);
    for _ in 0..40 {
        cx.update(|_, app| {
            editor.update(app, |v, _| {
                v.state.scroll += 60.0;
            })
        });
        let _ = draw(cx, &editor);
    }
    let before = draw(cx, &editor);
    assert!(before.0 > 0.0, "did not scroll: {before:?}");
    let (cache_before, invalidations_before) = cx.update(|_, app| {
        let v = editor.read(app);
        (
            Rc::clone(&v.state.shape_cache),
            v.state.shape_cache.stats().env_invalidations,
        )
    });

    cx.update(|_, app| {
        editor.update(app, |v, cx| {
            v.set_theme(DocumentTheme::one_light(), cx);
            assert!(
                v.state.incremental.is_some(),
                "recoloring dropped the engine"
            );
        })
    });
    let after = draw(cx, &editor);
    assert_eq!(before, after, "recoloring moved the layout");
    cx.update(|_, app| {
        let v = editor.read(app);
        assert!(
            Rc::ptr_eq(&cache_before, &v.state.shape_cache),
            "recoloring replaced the whole ShapeCache"
        );
        assert!(
            v.state.shape_cache.stats().env_invalidations > invalidations_before,
            "the old-color artifacts were not invalidated"
        );
        assert!(!v.state.theme.is_dark(), "the color scheme did not switch");
    });

    cx.update(|_, app| {
        editor.update(app, |v, cx| {
            let mut bigger = v.state.theme;
            for role in bigger.type_scale.roles_mut() {
                role.size_px += 2.0;
            }
            v.set_theme(bigger, cx);
            assert!(
                v.state.incremental.is_none(),
                "the old engine survived a font size change"
            );
        })
    });
    let resized = draw(cx, &editor);
    assert_ne!(
        before.1, resized.1,
        "two font sizes up and the total height did not change"
    );

    cx.update(|_, app| {
        editor.update(app, |v, cx| {
            let mut taller = v.state.theme;
            taller.type_scale.body.line_height_em += 0.2;
            v.set_theme(taller, cx);
            assert!(
                v.state.incremental.is_none(),
                "the old engine survived a body line height change"
            );
        })
    });
    let taller = draw(cx, &editor);
    assert_ne!(
        resized.1, taller.1,
        "the body line height changed but the total height did not"
    );
}

#[gpui::test]
fn switching_the_line_break_mode_relayouts_the_paragraph(cx: &mut TestAppContext) {
    let text = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen";
    let (editor, cx) = editor_with_doc(&format!("{text}\n"), cx);
    focus_editor(&editor, cx);
    let widths = [200.0, 260.0, 320.0, 360.0, 420.0, 480.0];
    let seams = |cx: &mut VisualTestContext, editor: &gpui::Entity<EditorView>, width: f32| {
        let (_, prepaint) = cx.draw(
            point(px(0.0), px(0.0)),
            size(px(width), px(600.0)),
            |_, _| EditorElement {
                state: editor.clone(),
            },
        );
        let art = prepaint
            .frame
            .snapshot
            .texts
            .iter()
            .find(|piece| piece.kind == md_core::block::BlockKind::Paragraph)
            .expect("the paragraph is in the publish window")
            .art
            .clone();
        art.lines
            .iter()
            .flat_map(|line| {
                line.wrap_boundaries
                    .iter()
                    .map(|b| line.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix].index)
            })
            .collect::<Vec<usize>>()
    };

    let greedy: Vec<Vec<usize>> = widths
        .iter()
        .map(|width| seams(cx, &editor, *width))
        .collect();
    assert!(
        greedy.iter().any(|seams| !seams.is_empty()),
        "premise: the paragraph wrapped at some of the widths"
    );

    cx.update(|_, app| {
        editor.update(app, |v, cx| {
            let mut themed = v.state.theme;
            themed.line_break.mode = LineBreakMode::Optimal;
            v.set_theme(themed, cx);
            assert_eq!(v.state.theme.line_break.mode, LineBreakMode::Optimal);
            assert!(
                v.state.incremental.is_some(),
                "a line break change discarded the document projection"
            );
        })
    });

    let optimal: Vec<Vec<usize>> = widths
        .iter()
        .map(|width| seams(cx, &editor, *width))
        .collect();
    assert!(
        greedy != optimal,
        "switching the mode left every boundary where greedy had put it"
    );
}

#[gpui::test]
fn a_selection_across_a_justified_row_reaches_the_right_margin(cx: &mut TestAppContext) {
    use md_core::block::BlockKind;
    use md_core::doc::Cursor;

    let line = "这是一个很长的中文段落，它包含「引号」、括号（以及）标点：需要正确地避头尾排版，不能把标点丢到行首，也不能把开括号留在行尾！";
    let text = format!("{line}{line}{line}");
    let (editor, cx) = editor_with_doc(&format!("{text}\n"), cx);
    focus_editor(&editor, cx);
    cx.update(|_, app| {
        editor.update(app, |v, cx| {
            let mut themed = v.state.theme;
            themed.line_break.mode = LineBreakMode::Justify;
            v.set_theme(themed, cx);
        });
    });
    cx.update(|_, app| {
        editor.update(app, |v, _| {
            let block = v.state.doc.text_leaves()[0];
            let end = text.len();
            v.state.cursor = Cursor { block, offset: end };
            v.state.selection = Some((Cursor { block, offset: 0 }, Cursor { block, offset: end }));
        });
    });

    let drawn = cx.draw(
        point(px(0.0), px(0.0)),
        size(px(800.0), px(600.0)),
        |_, _| EditorElement {
            state: editor.clone(),
        },
    );
    let snap = drawn.1.frame.snapshot;
    let piece = snap
        .texts
        .iter()
        .find(|piece| piece.kind == BlockKind::Paragraph)
        .expect("the paragraph is in the publish window")
        .clone();
    let inner = piece.content_width;
    let rects = &snap.selection_device;
    assert!(
        rects.len() >= 3,
        "premise: the paragraph wrapped into several rows, got {}",
        rects.len()
    );
    for (row, rect) in rects.iter().enumerate() {
        if row + 1 == rects.len() {
            continue;
        }
        assert!(
            (rect.rect.2 - inner).abs() < 1.0,
            "row {row} of the selection is {}px wide in a {inner}px measure",
            rect.rect.2
        );
    }
    assert!(
        rects.last().expect("a selection rect").rect.2 < inner - 1.0,
        "the last row of the selection was stretched to the measure"
    );
}

#[gpui::test]
fn the_engine_never_holds_a_layout_theme_the_view_has_moved_on_from(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("# t\n\npara with some words\n\n- a\n- b\n", cx);
    focus_editor(&editor, cx);
    let draw = |cx: &mut VisualTestContext, editor: &gpui::Entity<EditorView>| {
        let _ = cx.draw(
            point(px(0.0), px(0.0)),
            size(px(800.0), px(600.0)),
            |_, _| EditorElement {
                state: editor.clone(),
            },
        );
    };
    let check = |cx: &mut VisualTestContext, editor: &gpui::Entity<EditorView>, at: &str| {
        cx.update(|_, app| {
            let v = editor.read(app);
            let engine = v
                .state
                .incremental
                .as_ref()
                .expect("painted once, so there is an engine");
            assert_eq!(
                engine.layout_theme(),
                &v.state.theme.layout_theme(),
                "{at}: a box tree laid out with the old geometry is still in use"
            );
        });
    };

    draw(cx, &editor);
    check(cx, &editor, "initial");

    for theme in [
        DocumentTheme::one_light(),
        {
            let mut t = DocumentTheme::one_light();
            t.edge_scale = 1.25;
            t
        },
        DocumentTheme::one_dark(),
    ] {
        cx.update(|_, app| editor.update(app, |v, cx| v.set_theme(theme, cx)));
        draw(cx, &editor);
        check(cx, &editor, "after a theme change");
    }
}
