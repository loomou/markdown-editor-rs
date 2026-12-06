use super::support::{
    CountingMeasure, assert_tree_matches_cold, dummy_layout, estimator, loaded, long_doc,
};
use crate::incremental::anchor::ScrollAnchor;
use crate::incremental::engine::IncrementalEngine;
use md_core::doc::Doc;
use md_core::document::{Caret, Command, DocChange, PasteIntent, Sel};
use md_layout::box_tree::LayoutBoxId;
use md_layout::island::FallbackSolver;
use md_layout::spine::FlowItemKind;
use md_layout::style::BoxLayoutEnvironment;
use std::cell::Cell;

fn flow_order(engine: &IncrementalEngine) -> Vec<(u8, Option<LayoutBoxId>)> {
    (0..engine.spine.len())
        .map(|i| match engine.spine.item_at(i).kind {
            FlowItemKind::ContainerOpen { box_id } => (0, Some(box_id)),
            FlowItemKind::Gap => (1, None),
            FlowItemKind::Content { box_id } => (2, Some(box_id)),
            FlowItemKind::Collapsed { box_id } => (3, Some(box_id)),
            FlowItemKind::DeferredRange { first } => (4, Some(first)),
            FlowItemKind::ContainerClose { box_id } => (5, Some(box_id)),
        })
        .collect()
}

fn assert_layout(engine: &mut IncrementalEngine, doc: &Doc) {
    engine.sync_block_edit(&doc.document);
    assert_tree_matches_cold(engine, &doc.document);
    let cold = IncrementalEngine::new(
        &doc.document,
        BoxLayoutEnvironment::default(),
        estimator(),
        dummy_layout(),
    );
    assert_eq!(flow_order(engine), flow_order(&cold));
}

#[test]
fn cross_block_paste_keeps_unaffected_materialization_and_history() {
    for reverse in [false, true] {
        let mut doc = Doc::new(long_doc());
        let original = doc.document.to_markdown();
        let leaves = doc.document.text_leaves();
        let keep = LayoutBoxId::frame(leaves[0]);
        let mut engine = IncrementalEngine::new(
            &doc.document,
            BoxLayoutEnvironment::default(),
            estimator(),
            dummy_layout(),
        );
        let measure = CountingMeasure {
            calls: Cell::new(0),
        };
        engine.assemble_incremental(ScrollAnchor::top(), 600.0, &measure, &FallbackSolver);
        assert!(engine.store.is_materialized(keep));
        let keep_flow = engine.spine.content_id(keep).unwrap();
        let first = Caret {
            block: leaves[4],
            offset: 3,
        };
        let last = Caret {
            block: leaves[150],
            offset: 7,
        };
        let sel = if reverse {
            Sel {
                anchor: last,
                head: first,
            }
        } else {
            Sel {
                anchor: first,
                head: last,
            }
        };
        let cursor = doc.apply(
            sel,
            Command::Paste {
                text: "inserted one\n\ninserted two".into(),
                intent: PasteIntent::IndependentFragment,
            },
        );
        let pasted = doc.document.to_markdown();
        let changes = doc.take_changes();
        assert!(
            changes
                .changes
                .iter()
                .filter(|c| matches!(c, DocChange::TreeSpliced { .. }))
                .count()
                > 100
        );
        let settle = engine.apply_changes(&doc.document, &changes);
        assert!(!settle.structural_full_clear);
        assert_eq!(engine.doc_rebuilds(), 0);
        assert_eq!(engine.flatten_gens, 1);
        assert!(engine.store.is_materialized(keep));
        assert_eq!(engine.spine.content_id(keep), Some(keep_flow));
        assert_layout(&mut engine, &doc);
        engine.assemble_incremental(ScrollAnchor::top(), 600.0, &measure, &FallbackSolver);
        assert_eq!(doc.undo(), Some(sel));
        let changes = doc.take_changes();
        engine.apply_changes(&doc.document, &changes);
        assert_eq!(doc.document.to_markdown(), original);
        assert_layout(&mut engine, &doc);
        assert_eq!(doc.redo(), Some(Sel::collapsed(cursor)));
        let changes = doc.take_changes();
        engine.apply_changes(&doc.document, &changes);
        assert_eq!(doc.document.to_markdown(), pasted);
        assert_layout(&mut engine, &doc);
    }
}

#[test]
fn cross_block_paste_and_history_match_cold_layout_for_nested_documents() {
    let fixtures = [
        "alpha\n\nbeta\n\ngamma\n\ndelta\n\nomega",
        "before\n\n> alpha\n>\n> beta\n>\n> gamma\n>\n> delta\n\nafter",
        "before\n\n- alpha\n\n  beta\n\n  gamma\n- delta\n\nafter",
        "before\n\n- alpha\n  - beta\n  - gamma\n- delta\n\nafter",
        "before\n\n| alpha | beta |\n| --- | --- |\n| gamma | delta |\n\nafter",
        "before\n\n# heading\n\n---\n\n> quote\n\n```rust\ncode\n```\n\nfoot[^a]\n\n[^a]: note\n\nafter",
    ];
    let fragments = [
        "one\n\ntwo",
        "> quote\n\n- list one\n- list two",
        "# title\n\n| a | b |\n| --- | --- |\n| c | d |\n\n```rust\nfn x() {}\n```",
    ];
    for source in fixtures {
        let base = loaded(source);
        let leaves = base.text_leaves();
        for (from, to) in [(0, leaves.len() - 1), (1, leaves.len() - 2), (1, 2)] {
            for text in fragments {
                for reverse in [false, true] {
                    for interior in [false, true] {
                        let mut doc = Doc::new(base.clone());
                        let original = doc.document.to_markdown();
                        let mut engine = IncrementalEngine::new(
                            &doc.document,
                            BoxLayoutEnvironment::default(),
                            estimator(),
                            dummy_layout(),
                        );
                        let first = Caret {
                            block: leaves[from],
                            offset: usize::from(interior),
                        };
                        let last = Caret {
                            block: leaves[to],
                            offset: if interior {
                                1
                            } else {
                                doc.caret_text(leaves[to]).unwrap().len()
                            },
                        };
                        let sel = if reverse {
                            Sel {
                                anchor: last,
                                head: first,
                            }
                        } else {
                            Sel {
                                anchor: first,
                                head: last,
                            }
                        };
                        let cursor = doc.apply(
                            sel,
                            Command::Paste {
                                text: text.into(),
                                intent: PasteIntent::IndependentFragment,
                            },
                        );
                        let pasted = doc.document.to_markdown();
                        let changes = doc.take_changes();
                        engine.apply_changes(&doc.document, &changes);
                        assert_layout(&mut engine, &doc);
                        assert_eq!(doc.undo(), Some(sel));
                        let changes = doc.take_changes();
                        engine.apply_changes(&doc.document, &changes);
                        assert_eq!(
                            doc.document.to_markdown(),
                            original,
                            "source={source:?} fragment={text:?} from={from} to={to} reverse={reverse} interior={interior}"
                        );
                        assert_layout(&mut engine, &doc);
                        assert_eq!(doc.redo(), Some(Sel::collapsed(cursor)));
                        let changes = doc.take_changes();
                        engine.apply_changes(&doc.document, &changes);
                        assert_eq!(doc.document.to_markdown(), pasted);
                        assert_layout(&mut engine, &doc);
                    }
                }
            }
        }
    }
}
