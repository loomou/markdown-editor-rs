use super::support::caret;
use crate::doc::Doc;
use crate::document::arena::READS;
use crate::document::{Command, Sel, editor_options, load_markdown};

#[test]
fn local_cross_block_delete_work_is_bounded_in_large_documents() {
    for size in [100, 10_000] {
        for quoted in [false, true] {
            for reverse in [false, true] {
                let mut paragraphs = vec!["untouched paragraph"; size];
                let middle = size / 3;
                paragraphs[middle] = if quoted {
                    "> alpha\n>\n> omega"
                } else {
                    "alpha\n\nomega"
                };
                let mut doc = Doc::new(load_markdown(&paragraphs.join("\n\n"), editor_options()));
                let leaves = doc.text_leaves();
                let a = caret(leaves[middle], 2);
                let b = caret(leaves[middle + 1], 3);
                let sel = if reverse {
                    Sel { anchor: b, head: a }
                } else {
                    Sel { anchor: a, head: b }
                };
                READS.with(|reads| reads.set(0));
                let cursor = doc.apply(sel, Command::DeleteBackward);
                let reads = READS.with(|reads| reads.get());
                assert!(
                    reads < 2_000,
                    "size={size}, quoted={quoted}, reverse={reverse}, reads={reads}"
                );
                assert_eq!(doc.caret_text(cursor.block), Some("alga"));
                assert_eq!(doc.text_leaves().len(), size);
            }
        }
    }
}

#[test]
fn cross_block_delete_keeps_outside_rules_and_round_trips_history() {
    for reverse in [false, true] {
        for command in [Command::DeleteBackward, Command::DeleteForward] {
            let mut doc = Doc::new(load_markdown(
                "before\n\n***\n\nalpha\n\n***\n\nomega\n\n***\n\nafter",
                editor_options(),
            ));
            let original = doc.document.to_markdown();
            let leaves = doc.text_leaves();
            let a = caret(leaves[1], 2);
            let b = caret(leaves[2], 3);
            let sel = if reverse {
                Sel { anchor: b, head: a }
            } else {
                Sel { anchor: a, head: b }
            };
            let cursor = doc.apply(sel, command);
            let deleted = doc.document.to_markdown();
            assert_eq!(deleted, "before\n\n***\n\nalga\n\n***\n\nafter");
            assert_eq!(doc.undo(), Some(sel));
            assert_eq!(doc.document.to_markdown(), original);
            assert_eq!(doc.redo(), Some(Sel::collapsed(cursor)));
            assert_eq!(doc.document.to_markdown(), deleted);
        }
    }
}
