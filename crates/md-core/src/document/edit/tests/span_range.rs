use super::*;
use crate::document::{editor_options, load_markdown};

#[test]
fn selected_rules_match_leaf_rank_boundaries() {
    // Textless endpoints include the gap at that edge. Rank the whole tree
    // independently to check the range walk for every ordered pair of leaves.
    for body in [
        "alpha\n\n***\n\nomega",
        "> alpha\n>\n> ***\n>\n> omega",
        "- alpha\n- > ***\n  >\n  > omega",
        "| a | b |\n| --- | --- |\n\n***\n\n| x | y |\n| --- | --- |",
        "[^n]: alpha\n\n    ***\n\n    omega",
    ] {
        let source = format!("***\n\n>\n\n{body}\n\n>\n\n***");
        let doc = load_markdown(&source, editor_options());
        let leaves = doc.text_leaves();
        let mut seen = 0;
        let rules: Vec<_> = doc
            .preorder()
            .into_iter()
            .filter_map(|id| {
                let node = doc.arena.get(id).unwrap();
                if node.kind.is_text_leaf() {
                    seen += 1;
                }
                (node.kind == BlockKind::ThematicBreak).then_some((id, seen))
            })
            .collect();
        for lo in 0..leaves.len() {
            for hi in lo..leaves.len() {
                for top in [false, true] {
                    for bottom in [false, true] {
                        let low = lo + usize::from(!top);
                        let high = hi + usize::from(bottom);
                        let expected: Vec<_> = rules
                            .iter()
                            .filter(|(_, rank)| *rank >= low && *rank <= high)
                            .map(|(id, _)| *id)
                            .collect();
                        assert_eq!(
                            doomed_structures(&doc, leaves[lo], leaves[hi], Edges { top, bottom }),
                            expected,
                            "{source:?}: {lo}..{hi}, top={top}, bottom={bottom}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn detached_endpoints_do_not_cover_rules() {
    let mut doc = load_markdown("alpha\n\n***\n\nomega", editor_options());
    let leaves = doc.text_leaves();
    doc.arena.detach(doc.live_id(leaves[1]).unwrap());
    assert!(doomed_structures(&doc, leaves[0], leaves[1], Edges::default()).is_empty());
}
