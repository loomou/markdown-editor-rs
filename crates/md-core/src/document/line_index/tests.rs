use super::*;
use crate::block::BlockKind;
use crate::doc::Doc;
use crate::document::{
    Caret, Command, PasteIntent, Sel, TableOp, editor_options, load_markdown, load_markdown_owned,
};

fn check(doc: &Document) {
    let mut prefix = 0;
    doc.for_each_text_leaf(|id, text| {
        assert_eq!(doc.display_lines_before(id), prefix, "block {id}");
        prefix += 1 + text.bytes().filter(|&b| b == b'\n').count();
        true
    });
    assert_eq!(doc.display_lines_before(u32::MAX), prefix);
    assert_eq!(doc.display_lines_before(doc.root.index), prefix);
    let index = doc.line_index.borrow();
    let sequence = index.sequence.as_ref().unwrap();
    assert_eq!(
        sequence.validate(),
        doc.preorder().iter().map(|id| id.index).collect::<Vec<_>>()
    );
}

fn reset_work() {
    COUNTED.with(|n| n.set(0));
    WORK.with(|n| n.set(0));
    BUILDS.with(|n| n.set(0));
}

#[test]
fn range_order_reuses_loaded_ranks_without_accepting_pending_structure() {
    use crate::document::arena::READS;
    use std::cmp::Ordering::{Greater, Less};

    let mut doc = load_markdown_owned("paragraph\n\n".repeat(20_000), editor_options());
    let first = doc.live_id(doc.first_text_leaf().unwrap()).unwrap();
    let last = doc.live_id(doc.text_leaves()[19_999]).unwrap();
    reset_work();
    READS.with(|n| n.set(0));
    assert_eq!(doc.range_order_compare(first, last), Some(Less));
    assert_eq!(doc.range_order_compare(last, first), Some(Greater));
    assert_eq!(READS.with(|n| n.get()), 0, "reuse the existing preorder");
    assert_eq!(BUILDS.with(|n| n.get()), 0);

    doc.arena.detach(first);
    doc.arena.append_child(doc.root, first);
    // Even before the change ledger is updated, the arena epoch rejects old ranks.
    assert_eq!(doc.range_order_compare(first, last), Some(Greater));
    doc.push_change(DocChange::TreeSpliced {
        parent: doc.root,
        before: None,
        removed: vec![first],
        inserted: vec![first],
    });
    assert_eq!(doc.range_order_compare(first, last), Some(Greater));
    let old = doc.line_index.borrow();
    assert_eq!(
        old.cached_order(doc.arena.structure_epoch(), first, last),
        None
    );
    drop(old);
    doc.display_lines_before(first.index);
    READS.with(|n| n.set(0));
    assert_eq!(doc.range_order_compare(first, last), Some(Greater));
    assert_eq!(READS.with(|n| n.get()), 0);
    assert_eq!(BUILDS.with(|n| n.get()), 0, "fold the move incrementally");

    let cold = load_markdown("first\n\nlast", editor_options());
    let a = cold.live_id(cold.first_text_leaf().unwrap()).unwrap();
    let b = cold.live_id(cold.text_leaves()[1]).unwrap();
    assert_eq!(cold.range_order_compare(a, b), Some(Less));
    assert!(
        cold.line_index.borrow().sequence.is_none(),
        "do not build a cold index"
    );
}

#[test]
fn loaded_prefixes_reuse_counts_and_keep_editor_filler() {
    for source in [
        "",
        "a\nb\n\nc",
        "---\n\n---\n\nhello",
        "## €🙂\n\n> quote\n> line\n>\n> - first\n> - **second**\n\n$$\nx+y\n$$\n\n| a | b |\n| --- | --- |\n| c | d |\n\n```rs\na\nb\n```",
        "p\n\n![a](x)\n\n<div>one\ntwo</div>\n\nlast",
    ] {
        reset_work();
        let mut doc = Doc::new(load_markdown_owned(source.into(), editor_options()));
        assert_eq!(COUNTED.with(|n| n.get()), 0, "reuse loaded statistics");
        doc.enable_trailing_blank();
        doc.document.take_loaded_text_counts().unwrap();
        doc.take_changes();
        check(&doc.document);
        assert!(
            COUNTED.with(|n| n.get()) <= 1,
            "only the added filler is new"
        );
        assert_eq!(BUILDS.with(|n| n.get()), 1);
    }
}

#[test]
fn first_leaf_of_a_fragment_needs_no_index() {
    let doc = load_markdown(&"a\nb\n\n".repeat(1000), editor_options());
    reset_work();
    assert_eq!(doc.display_lines_before(doc.first_text_leaf().unwrap()), 0);
    assert_eq!(COUNTED.with(|n| n.get()), 0);
    assert_eq!(BUILDS.with(|n| n.get()), 0);
    check(&doc);
}

#[test]
fn cold_small_paste_only_counts_the_nearby_prefix() {
    for size in [100, 10_000] {
        let mut doc = Doc::new(load_markdown(
            &"original\n\n".repeat(size),
            editor_options(),
        ));
        let first = doc.first_text_leaf().unwrap();
        let caret = doc.apply(
            Sel::collapsed(Caret {
                block: first,
                offset: 0,
            }),
            Command::Paste {
                text: "first\n\n> quote\n> line\n\nlast".into(),
                intent: PasteIntent::IndependentFragment,
            },
        );
        doc.take_changes();
        let mut expected = 0;
        doc.document.for_each_text_leaf(|id, text| {
            if id == caret.block {
                return false;
            }
            expected += 1 + text.bytes().filter(|&b| b == b'\n').count();
            true
        });
        reset_work();
        assert_eq!(doc.document.display_lines_before(caret.block), expected);
        assert_eq!(BUILDS.with(|n| n.get()), 0);
        assert!(COUNTED.with(|n| n.get()) < 10);
        assert!(doc.document.line_index.borrow().sequence.is_none());
        // A later far query may seed the fragment; it must see the completed edit.
        check(&doc.document);
    }
}

#[test]
fn local_edits_do_not_rebuild_or_scan_the_document_prefix() {
    for size in [100, 10_000] {
        let mut doc = Doc::new(load_markdown_owned(
            "aa\nbb\n\n".repeat(size),
            editor_options(),
        ));
        let last = doc.text_leaves()[size - 1];
        reset_work();
        assert_eq!(doc.document.display_lines_before(last), 2 * (size - 1));
        assert_eq!(
            COUNTED.with(|n| n.get()),
            0,
            "first far jump uses the loader's index"
        );
        let mut caret = Caret {
            block: last,
            offset: 1,
        };
        for command in [Command::SoftBreak, Command::Break, Command::DeleteBackward] {
            reset_work();
            caret = doc.apply(Sel::collapsed(caret), command);
            doc.take_changes();
            let _ = doc.document.display_lines_before(caret.block);
            assert_eq!(BUILDS.with(|n| n.get()), 0);
            assert!(COUNTED.with(|n| n.get()) <= 3);
            assert!(
                WORK.with(|n| n.get()) < 250,
                "bounded balanced-tree updates"
            );
            check(&doc.document);
        }
        for undo in [true, true, false, false] {
            reset_work();
            let result = if undo { doc.undo() } else { doc.redo() };
            let caret = result.unwrap().head;
            doc.take_changes();
            let _ = doc.document.display_lines_before(caret.block);
            assert_eq!(BUILDS.with(|n| n.get()), 0);
            assert!(COUNTED.with(|n| n.get()) <= 3);
            assert!(WORK.with(|n| n.get()) < 250);
            check(&doc.document);
        }
    }
}

#[test]
fn coalesced_edits_focus_and_history_match_a_full_leaf_walk() {
    for seed in 1..=4u64 {
        let mut random = seed;
        let mut doc = Doc::new(load_markdown_owned(
            "# heading\n\na **bold\ntext** €🙂\n\n> quote\n>\n> second\n\n- first\n- second\n- third\n\n```rs\nx\ny\n```\n\nlast".into(), editor_options()));
        doc.enable_trailing_blank();
        reset_work();
        for step in 0..160 {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
            let leaves = doc.text_leaves();
            let block = leaves[(random as usize >> 16) % leaves.len()];
            let text = doc.caret_text(block).unwrap();
            let offset = crate::document::floor_char_boundary(
                text,
                (random as usize >> 24) % (text.len() + 1),
            );
            let caret = doc.retarget_focus(Caret { block, offset });
            let command = match (random >> 32) % 12 {
                0 => Command::SoftBreak,
                1 => Command::Break,
                2 => Command::DeleteBackward,
                3 => Command::DeleteForward,
                4 => Command::Indent,
                5 => Command::Outdent,
                6 => Command::WrapList {
                    ordered: false,
                    task: None,
                },
                7 => Command::Paste {
                    text: "p\n\n> q\n> r".into(),
                    intent: PasteIntent::IndependentFragment,
                },
                8 => {
                    doc.undo();
                    doc.take_changes();
                    continue;
                }
                9 => {
                    doc.redo();
                    doc.take_changes();
                    continue;
                }
                _ => Command::Insert {
                    text: "€🙂 x".into(),
                },
            };
            doc.apply(Sel::collapsed(caret), command);
            doc.take_changes();
            if step % 5 == 0 {
                check(&doc.document);
            }
        }
        check(&doc.document);
        assert_eq!(
            BUILDS.with(|n| n.get()),
            0,
            "ordinary edits remain incremental"
        );
    }
}

#[test]
fn table_reorder_resize_and_delete_update_subtree_weights() {
    let mut doc = Doc::new(load_markdown_owned(
        "before\n\n| a | b |\n| --- | --- |\n| c | d |\n| e | f |\n\nafter".into(),
        editor_options(),
    ));
    check(&doc.document);
    reset_work();
    let mut caret = Caret {
        block: doc
            .text_leaves()
            .into_iter()
            .find(|&id| doc.kind(id) == Some(BlockKind::TableCell))
            .unwrap(),
        offset: 0,
    };
    for op in [
        TableOp::InsertRowBelow,
        TableOp::InsertColumnRight,
        TableOp::MoveRowDown,
        TableOp::MoveColumnRight,
        TableOp::MoveRowTo { index: 0 },
        TableOp::MoveColumnTo { index: 0 },
        TableOp::Resize { rows: 6, cols: 4 },
        TableOp::DeleteRow,
        TableOp::DeleteColumn,
        TableOp::DeleteTable,
    ] {
        caret = doc.apply(Sel::collapsed(caret), Command::Table(op));
        doc.take_changes();
        check(&doc.document);
        doc.undo().unwrap();
        doc.take_changes();
        check(&doc.document);
        doc.redo().unwrap();
        doc.take_changes();
        check(&doc.document);
    }
    assert_eq!(BUILDS.with(|n| n.get()), 0);
}

#[test]
fn generation_reuse_and_direct_arena_changes_cannot_leave_stale_lines() {
    let mut doc = load_markdown_owned("a\nb\n\nsecond\n\nthird".into(), editor_options());
    check(&doc);
    let removed = doc.live_id(doc.first_text_leaf().unwrap()).unwrap();
    doc.arena.detach(removed);
    doc.arena.tombstone(removed);
    doc.push_change(DocChange::TreeSpliced {
        parent: doc.root,
        before: None,
        removed: vec![removed],
        inserted: vec![],
    });
    doc.reclaim(&[]);
    let fresh = doc.alloc_leaf(BlockKind::Paragraph);
    assert_eq!(fresh.index, removed.index);
    assert_ne!(fresh.generation, removed.generation);
    doc.arena.append_child(doc.root, fresh);
    doc.push_change(DocChange::TreeSpliced {
        parent: doc.root,
        before: None,
        removed: vec![],
        inserted: vec![fresh],
    });
    doc.replace_text(fresh.index, 0..0, "new\nmore\nlines");
    doc.take_changes();
    check(&doc);
    // Public arena mutation without a ledger entry is an explicit fallback.
    doc.arena.detach(fresh);
    check(&doc);
}

#[test]
fn cloned_documents_have_independent_index_and_pending_edits() {
    let mut doc = load_markdown_owned("first\n\nsecond\nline\n\nthird".into(), editor_options());
    let first = doc.first_text_leaf().unwrap();
    doc.replace_text(first, 0..0, "extra\n");
    let mut copy = doc.clone();
    copy.replace_text(first, 0..0, "another\n");
    doc.take_changes();
    copy.take_changes();
    check(&doc);
    check(&copy);
    let last = doc.text_leaves().last().copied().unwrap();
    assert_eq!(
        copy.display_lines_before(last),
        doc.display_lines_before(last) + 1
    );
}

#[test]
fn moving_nested_subtrees_and_editing_the_old_last_child_is_incremental() {
    let mut doc = load_markdown_owned(
        "first\n\n> a\n>\n> > b\n> >\n> > c\n\nlast".into(),
        editor_options(),
    );
    check(&doc);
    let quote = doc
        .arena
        .children(doc.root)
        .find(|&id| doc.arena.get(id).unwrap().kind == BlockKind::BlockQuote)
        .unwrap();
    let nested = doc
        .arena
        .children(quote)
        .find(|&id| doc.arena.get(id).unwrap().kind == BlockKind::BlockQuote)
        .unwrap();
    let tail = doc.arena.get(nested).unwrap().last_child.unwrap();
    doc.arena.detach(tail);
    doc.arena.append_child(doc.root, tail);
    doc.push_changes(vec![
        DocChange::TreeSpliced {
            parent: nested,
            before: None,
            removed: vec![tail],
            inserted: vec![],
        },
        DocChange::TreeSpliced {
            parent: doc.root,
            before: None,
            removed: vec![],
            inserted: vec![tail],
        },
    ]);
    doc.arena.detach(quote);
    doc.arena.append_child(doc.root, quote);
    doc.push_change(DocChange::TreeSpliced {
        parent: doc.root,
        before: None,
        removed: vec![quote],
        inserted: vec![quote],
    });
    reset_work();
    check(&doc);
    assert_eq!(BUILDS.with(|n| n.get()), 0);
    assert_eq!(
        COUNTED.with(|n| n.get()),
        0,
        "moved leaves retain their weights"
    );
}
