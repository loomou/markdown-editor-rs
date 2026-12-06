use gpui::TestAppContext;
use md_content::shaper::{GpuiShaper, ShapeCache, ShapeMedia};
use md_core::block::BlockKind;
use md_core::doc::{Cursor, Doc};
use md_core::document::{Caret, Command, Sel, editor_options, load_markdown};
use md_core::inline::InlineRun;
use md_layout::box_tree::LayoutBoxId;
use md_layout::island::FallbackSolver;
use md_layout::shaper::{MeasureKind, MeasureResult, ShapeIdentity, TextMeasure};
use md_layout::spine::FlowItemKind;
use md_layout::style::BoxLayoutEnvironment;
use md_render::frame::{FrameContext, FrameRequest, from_assembly};
use md_render::incremental::{Estimator, IncrementalEngine, ScrollAnchor};
use md_render::snap::SnapOperator;
use md_render::snapshot::SnapshotRevs;
use md_theme::DocumentTheme;
use std::collections::HashMap;
use std::rc::Rc;

#[test]
fn resize_columns_after_offscreen_rows_released() {
    let source = format!("| a | b |\n| --- | --- |\n{}", "| x | y |\n".repeat(1000));
    let doc = Doc::new(load_markdown(&source, editor_options()));
    let table = doc
        .document
        .arena
        .children(doc.document.root)
        .find(|id| doc.document.kind(id.index) == Some(BlockKind::Table))
        .expect("table")
        .index;
    let theme = DocumentTheme::one_dark();
    let env = BoxLayoutEnvironment::default();
    let mut engine = IncrementalEngine::with_window(
        &doc.document,
        env,
        Estimator::from_theme(&theme),
        theme.layout_theme(),
        0.0,
        300.0,
    );
    let _ = engine.assemble_with_doc(
        &doc.document,
        ScrollAnchor::top(),
        300.0,
        &FlatMeasure,
        &FallbackSolver,
    );
    engine.set_table_col_tracks(&HashMap::from([(table, vec![180.0, 220.0])]));

    let total = engine.total_height();
    let bottom = engine.anchor_at_y(total - 1.0, &FlatMeasure, &FallbackSolver);
    let _ = engine.assemble_with_doc(&doc.document, bottom, 300.0, &FlatMeasure, &FallbackSolver);
}

struct FlatMeasure;

impl TextMeasure for FlatMeasure {
    fn begin_island(&self) {}
    fn measure(
        &self,
        _text: &str,
        _runs: &[InlineRun],
        width: f64,
        _kind: MeasureKind,
        _block: BlockKind,
        _ident: ShapeIdentity,
    ) -> MeasureResult {
        MeasureResult {
            width,
            height: 20.0,
            rows: 1,
            first_baseline: 16.0,
        }
    }
}

fn shaper(window: &gpui::Window, app: &gpui::App, theme: &DocumentTheme) -> GpuiShaper {
    GpuiShaper::new(
        window,
        app,
        theme,
        1.0,
        ShapeCache::new(),
        ShapeMedia {
            mermaid_fitted: Rc::new(Default::default()),
            math_metrics: Rc::new(Default::default()),
            math_gen: 0,
            image_sizes: Rc::new(HashMap::new()),
            image_failed: Rc::new(Default::default()),
            image_gen: 0,
            link_dests: Rc::new(HashMap::new()),
            link_raw: Rc::new(Default::default()),
            block_image_dest: Rc::new(Default::default()),
            block_code_lang: Rc::new(Default::default()),
        },
    )
}

#[gpui::test]
fn selection_after_front_split_with_deferred_end(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let source = (0..300)
            .map(|i| format!("paragraph {i}\n\n"))
            .collect::<String>();
        let mut doc = Doc::new(load_markdown(&source, editor_options()));
        let first = doc.text_leaves()[0];
        let (_, inserted) = doc.document.split_leaf(first, 0);
        let last = *doc.text_leaves().last().unwrap();
        assert!(inserted > last, "fixture must have non-document-order IDs");
        let start = Cursor { block: inserted, offset: 0 };
        let end = Cursor { block: last, offset: doc.text(last).unwrap().len() };
        let theme = DocumentTheme::one_dark();
        let env = BoxLayoutEnvironment::default();
        let shaper = shaper(window, app, &theme);
        let snap = SnapOperator::new(1.0);
        let mut engine = IncrementalEngine::with_window(
            &doc.document,
            env,
            Estimator::from_theme(&theme),
            theme.layout_theme(),
            0.0,
            300.0,
        );
        let (assembly, published) = engine.assemble_with_doc(
            &doc.document,
            ScrollAnchor::top(),
            300.0,
            &shaper,
            &FallbackSolver,
        );
        assert!(
            !assembly.tree.nodes().contains_key(&LayoutBoxId::frame(last)),
            "fixture end must be deferred"
        );
        let frame = from_assembly(
            FrameContext { doc: &doc, env, shaper: &shaper, snap: &snap, theme: &theme },
            &FrameRequest {
                viewport: (env.viewport_width, 300.0),
                scroll: published.resolved_top,
                cursor: start,
                selection: Some((start, end)),
                marked: None,
                search_query: "",
                search_skip: None,
            },
            assembly,
            SnapshotRevs::default(),
        );
        assert!(
            !frame.texts.is_empty(),
            "fixture must render visible text fragments"
        );
        assert!(
            !frame.selection_device.is_empty(),
            "selecting from new front paragraph through deferred last paragraph must highlight visible text"
        );

        let (assembly, published) = engine.assemble_with_doc(
            &doc.document,
            ScrollAnchor::top(),
            300.0,
            &shaper,
            &FallbackSolver,
        );
        let flipped = from_assembly(
            FrameContext { doc: &doc, env, shaper: &shaper, snap: &snap, theme: &theme },
            &FrameRequest {
                viewport: (env.viewport_width, 300.0),
                scroll: published.resolved_top,
                cursor: start,
                selection: Some((end, start)),
                marked: None,
                search_query: "",
                search_skip: None,
            },
            assembly,
            SnapshotRevs::default(),
        );
        assert!(
            !flipped.selection_device.is_empty(),
            "reversed selection direction must highlight the same visible text"
        );
        assert_eq!(
            frame.selection_device,
            flipped.selection_device,
            "selection rectangles must be direction-independent"
        );
    });
}

#[gpui::test]
fn visible_selection_matches_leaf_rectangles_across_deferred_nested_ranges(
    cx: &mut TestAppContext,
) {
    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let source = "paragraph text alpha\n\n> quote text\n>\n> - first\n>   - nested\n> - last\n\n| a | b |\n| --- | --- |\n| c | d |\n\nend paragraph\n\n".repeat(60);
        let mut doc = Doc::new(load_markdown(&source, editor_options()));
        let first = doc.first_text_leaf().unwrap();
        let (_, inserted) = doc.document.split_leaf(first, 1);
        let leaves = doc.text_leaves();
        assert!(inserted > *leaves.last().unwrap());
        let positions: HashMap<_, _> = leaves.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        let theme = DocumentTheme::one_dark();
        let env = BoxLayoutEnvironment::default();
        let shaper = shaper(window, app, &theme);
        let snap = SnapOperator::new(1.0);
        for fraction in [0.0, 0.45, 0.98] {
            let mut engine = IncrementalEngine::with_window(
                &doc.document, env, Estimator::from_theme(&theme), theme.layout_theme(), 0.0, 300.0,
            );
            let anchor = engine.anchor_at_y(engine.total_height() * fraction, &shaper, &FallbackSolver);
            let (assembly, published) = engine.assemble_with_doc(
                &doc.document, anchor, 300.0, &shaper, &FallbackSolver,
            );
            assert!(assembly.tree.has_deferred());
            let cursor = Cursor { block: inserted, offset: 0 };
            let render = |selection, marked| from_assembly(
                FrameContext { doc: &doc, env, shaper: &shaper, snap: &snap, theme: &theme },
                &FrameRequest {
                    viewport: (env.viewport_width, 300.0), scroll: published.resolved_top,
                    cursor, selection, marked, search_query: "", search_skip: None,
                },
                md_layout::assembly::Assembly {
                    tree: Rc::clone(&assembly.tree),
                    table_cons: Rc::clone(&assembly.table_cons),
                    heights: assembly.heights.clone(),
                    geometries: assembly.geometries.clone(),
                    window: assembly.window.clone(),
                    island_stats: Default::default(),
                }, SnapshotRevs::default(),
            );
            let base = render(None, None);
            let visible: std::collections::BTreeSet<_> = base.texts.iter()
                .filter(|text| text.box_id.is_caret_role()).map(|text| text.block)
                .chain(base.cells.iter().map(|cell| cell.block)).collect();
            assert!(!visible.is_empty());
            let table = leaves.iter().position(|&id| doc.kind(id) == Some(BlockKind::TableCell)).unwrap();
            for (lo, hi) in [(1, leaves.len() - 1), (1, 30), (120, 200), (table, table + 3)] {
                let start = Cursor { block: leaves[lo], offset: 1 };
                let end = Cursor { block: leaves[hi], offset: doc.text(leaves[hi]).unwrap().len() };
                // A single-leaf selection needs no ordering at all. Assemble the
                // expected highlight from these independent pieces in visible-ID order.
                let mut expected = Vec::new();
                for &block in &visible {
                    let position = positions[&block];
                    if position < lo || position > hi { continue; }
                    let from = Cursor { block, offset: if block == start.block { start.offset } else { 0 } };
                    let to = Cursor { block, offset: if block == end.block { end.offset } else { doc.text(block).unwrap().len() } };
                    expected.extend(render(Some((from, to)), None).selection_device.iter().copied());
                }
                for selection in [(start, end), (end, start)] {
                    let mut actual = render(Some(selection), None).selection_device.clone();
                    actual.sort_by_key(|rect| rect.block);
                    assert_eq!(actual, expected, "scroll {fraction}, range {lo}..{hi}");
                }
            }
            let block = *visible.first().unwrap();
            let range = 0..doc.text(block).unwrap().len();
            let selected = render(Some((Cursor { block, offset: range.end }, Cursor { block, offset: 0 })), None);
            let marked = render(None, Some((block, range)));
            assert_eq!(
                selected.selection_device.iter().map(|rect| rect.rect).collect::<Vec<_>>(),
                marked.ime_device,
                "IME marked range must retain the same single-leaf geometry"
            );
        }
    });
}

#[test]
fn deleting_a_deferred_leaf_updates_spine_height() {
    let source = (0..300)
        .map(|i| format!("paragraph {i}\n\n"))
        .collect::<String>();
    let mut doc = Doc::new(load_markdown(&source, editor_options()));
    let last = *doc.text_leaves().last().unwrap();
    let theme = DocumentTheme::one_dark();
    let env = BoxLayoutEnvironment::default();
    let make = |doc: &Doc| {
        IncrementalEngine::with_window(
            &doc.document,
            env,
            Estimator::from_theme(&theme),
            theme.layout_theme(),
            0.0,
            300.0,
        )
    };
    let mut engine = make(&doc);
    let (changes, _, _) = doc
        .document
        .merge_into_prev(last)
        .expect("merge two ordinary cold paragraphs");
    let settlement = engine.apply_changes(&doc.document, &changes);
    let cold = make(&doc);
    println!(
        "updated_height={} fresh_height={} full_clear={}",
        engine.total_height(),
        cold.total_height(),
        settlement.structural_full_clear,
    );
    assert_eq!(
        engine.total_height(),
        cold.total_height(),
        "deleted deferred leaf must no longer contribute height",
    );
}

#[test]
fn deleting_two_deferred_leaves_accumulates_no_height() {
    let source = (0..300)
        .map(|i| format!("paragraph {i}\n\n"))
        .collect::<String>();
    let mut doc = Doc::new(load_markdown(&source, editor_options()));
    let theme = DocumentTheme::one_dark();
    let env = BoxLayoutEnvironment::default();
    let make = |doc: &Doc| {
        IncrementalEngine::with_window(
            &doc.document,
            env,
            Estimator::from_theme(&theme),
            theme.layout_theme(),
            0.0,
            300.0,
        )
    };
    let mut engine = make(&doc);
    for _ in 0..2 {
        let last = *doc.text_leaves().last().unwrap();
        let (changes, _, _) = doc
            .document
            .merge_into_prev(last)
            .expect("merge two ordinary cold paragraphs");
        let _ = engine.apply_changes(&doc.document, &changes);
    }
    let cold = make(&doc);
    assert_eq!(
        engine.total_height(),
        cold.total_height(),
        "two deferred deletions must both leave the spine",
    );
}

#[test]
fn cold_edit_after_resize_uses_current_width() {
    let markdown = format!("head\n\n{}\n\ntail\n", "word ".repeat(500));
    let mut doc = Doc::new(load_markdown(&markdown, editor_options()));
    let theme = DocumentTheme::formal();
    let mut engine = IncrementalEngine::with_window(
        &doc.document,
        BoxLayoutEnvironment {
            viewport_width: 800.0,
            content_inset: 0.0,
        },
        Estimator::from_theme(&theme),
        theme.layout_theme(),
        0.0,
        0.0,
    );
    engine.set_viewport_width(200.0);
    let block = doc.text_leaves()[1];
    doc.apply(
        Sel::collapsed(Caret { block, offset: 0 }),
        Command::Insert {
            text: "more ".into(),
        },
    );
    let changes = doc.take_changes();
    engine.apply_changes(&doc.document, &changes);

    let rebuilt = IncrementalEngine::with_window(
        &doc.document,
        BoxLayoutEnvironment {
            viewport_width: 200.0,
            content_inset: 0.0,
        },
        Estimator::from_theme(&theme),
        theme.layout_theme(),
        0.0,
        0.0,
    );
    println!(
        "resized={:?} rebuilt={:?}",
        engine.total_height(),
        rebuilt.total_height()
    );
    assert_eq!(
        engine.total_height(),
        rebuilt.total_height(),
        "a cold edit after resizing must estimate with the current width"
    );
}

#[test]
fn cold_edit_without_resize_still_matches_cold_window() {
    let markdown = format!("head\n\n{}\n\ntail\n", "word ".repeat(500));
    let mut doc = Doc::new(load_markdown(&markdown, editor_options()));
    let theme = DocumentTheme::formal();
    let mut engine = IncrementalEngine::with_window(
        &doc.document,
        BoxLayoutEnvironment {
            viewport_width: 400.0,
            content_inset: 0.0,
        },
        Estimator::from_theme(&theme),
        theme.layout_theme(),
        0.0,
        0.0,
    );
    let block = doc.text_leaves()[1];
    doc.apply(
        Sel::collapsed(Caret { block, offset: 0 }),
        Command::Insert {
            text: "more ".into(),
        },
    );
    let changes = doc.take_changes();
    engine.apply_changes(&doc.document, &changes);
    let rebuilt = IncrementalEngine::with_window(
        &doc.document,
        BoxLayoutEnvironment {
            viewport_width: 400.0,
            content_inset: 0.0,
        },
        Estimator::from_theme(&theme),
        theme.layout_theme(),
        0.0,
        0.0,
    );
    assert_eq!(engine.total_height(), rebuilt.total_height());
}

struct PreviewMeasure;

impl TextMeasure for PreviewMeasure {
    fn begin_island(&self) {}

    fn measure(
        &self,
        text: &str,
        _: &[InlineRun],
        width: f64,
        _: MeasureKind,
        kind: BlockKind,
        ident: ShapeIdentity,
    ) -> MeasureResult {
        let height = if kind == BlockKind::Image && !ident.edit_source {
            1000.0
        } else {
            (text.chars().count() as f64 * 8.0 / width.max(1.0))
                .ceil()
                .max(1.0)
                * 20.0
        };
        MeasureResult {
            width,
            height,
            rows: (height / 20.0) as u32,
            first_baseline: 15.0,
        }
    }
}

#[test]
fn return_to_preview_reconstructs_its_frame() {
    let markdown = format!("![alt](/image.png)\n\n{}", "tail\n\n".repeat(200));
    let mut doc = Doc::new(load_markdown(&markdown, editor_options()));
    let block = doc.text_leaves()[0];
    doc.retarget_focus(Caret { block, offset: 0 });
    assert_eq!(doc.block_edit(), Some(block));
    let theme = DocumentTheme::formal();
    let mut engine = IncrementalEngine::with_window(
        &doc.document,
        BoxLayoutEnvironment {
            viewport_width: 800.0,
            content_inset: 0.0,
        },
        Estimator::from_theme(&theme),
        theme.layout_theme(),
        0.0,
        1200.0,
    );
    let preview = LayoutBoxId::preview(block);
    let (first, _) = engine.assemble_with_doc(
        &doc.document,
        ScrollAnchor::top(),
        1200.0,
        &PreviewMeasure,
        &FallbackSolver,
    );
    let preview_top = first
        .window
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .find_map(|entry| {
            matches!(entry.kind, FlowItemKind::Content { box_id } if box_id == preview)
                .then_some(entry.top)
        })
        .unwrap();
    drop(first);

    for _ in 0..10 {
        let far = engine.anchor_at_y(5000.0, &PreviewMeasure, &FallbackSolver);
        let _ =
            engine.assemble_with_doc(&doc.document, far, 100.0, &PreviewMeasure, &FallbackSolver);
    }
    let far = engine.anchor_at_y(5000.0, &PreviewMeasure, &FallbackSolver);
    let (away, _) =
        engine.assemble_with_doc(&doc.document, far, 100.0, &PreviewMeasure, &FallbackSolver);
    assert!(!away.tree.nodes().contains_key(&preview));
    assert!(
        !away.tree.nodes().contains_key(&LayoutBoxId::frame(block)),
        "fixture: the frame must actually be released"
    );
    drop(away);

    let inside = engine.anchor_at_y(preview_top + 600.0, &PreviewMeasure, &FallbackSolver);
    let (back, published) = engine.assemble_with_doc(
        &doc.document,
        inside,
        100.0,
        &PreviewMeasure,
        &FallbackSolver,
    );
    eprintln!(
        "top={}, iterations={}",
        published.resolved_top, published.iterations
    );
    assert!(
        back.geometries.contains_key(&preview),
        "returning into the preview must reconstruct it before publishing"
    );
}
