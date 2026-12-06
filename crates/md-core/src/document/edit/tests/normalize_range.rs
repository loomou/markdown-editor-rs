use super::*;
use crate::document::{editor_options, load_markdown};

#[test]
fn empty_wrapper_range_preserves_prefix_and_gap_boundaries() {
    for body in [
        "alpha\n\n>\n\nomega",
        "> alpha\n>\n> >\n>\n> omega",
        "- alpha\n- >\n- omega",
        "| a | b |\n| --- | --- |\n\n>\n\nend",
        "[^n]: alpha\n\n    >\n\n    omega",
    ] {
        let source = format!(">\n\nbefore\n\n>\n\n{body}\n\n>\n\nafter\n\n>");
        let mut doc = load_markdown(&source, editor_options());
        // Parsing seeds a blank paragraph in an empty quote. Simulate the
        // intermediate deletion state where its last child has been removed.
        for id in doc.preorder() {
            let node = doc.arena.get(id).unwrap();
            if node.kind.is_text_leaf()
                && doc.display(id).is_empty()
                && node
                    .parent
                    .and_then(|p| doc.arena.get(p))
                    .is_some_and(|p| is_emptiable_wrapper(p.kind))
            {
                doc.arena.detach(id);
            }
        }
        let leaves = doc.text_leaves();
        let mut seen = 0;
        let wrappers: Vec<_> = doc
            .preorder()
            .into_iter()
            .filter_map(|id| {
                let node = doc.arena.get(id).unwrap();
                if node.kind.is_text_leaf() {
                    seen += 1;
                }
                (is_emptiable_wrapper(node.kind) && node.first_child.is_none())
                    .then_some((id, seen))
            })
            .collect();
        assert!(!wrappers.is_empty());
        for lo in 0..leaves.len() {
            for hi in lo..leaves.len() {
                for from_start in [false, true] {
                    for handled in [vec![], vec![wrappers[0].0]] {
                        let low = if from_start { 0 } else { lo + 1 };
                        let expected: Vec<_> = wrappers
                            .iter()
                            .filter(|(id, rank)| {
                                *rank >= low && *rank <= hi && !handled.contains(id)
                            })
                            .map(|(id, _)| *id)
                            .collect();
                        assert_eq!(
                            empty_wrappers_in_span(&doc, &leaves[lo..=hi], from_start, &handled),
                            Some(expected),
                            "{source:?}: {lo}..{hi}, from_start={from_start}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn detached_span_does_not_clean_unrelated_wrappers() {
    let mut doc = load_markdown("alpha\n\n>\n\nomega\n\n>", editor_options());
    let leaves = doc.text_leaves();
    doc.arena
        .detach(doc.live_id(*leaves.last().unwrap()).unwrap());
    assert_eq!(empty_wrappers_in_span(&doc, &leaves, true, &[]), None);
}
