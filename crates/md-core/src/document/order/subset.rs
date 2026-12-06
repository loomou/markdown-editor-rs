use super::{Document, NodeId};
use crate::block::BlockId;
use std::collections::HashMap;

impl Document {
    /// Relative reading-order ranks for just the requested blocks, in input order.
    /// Missing or detached blocks have no rank. Ranks are comparable only within
    /// this result: they are not offsets into the full document.
    ///
    /// Selection painting can ask for its endpoints and visible leaves together.
    /// The cold path visits their ancestor chains and scans each branching sibling
    /// list once, skipping unrelated descendants. It never builds the full index.
    /// Only requested ranks are retained, so subsequent paints can reuse them until
    /// a structural edit or a request for a different set of blocks.
    pub fn reading_order_ranks(&self, blocks: &[BlockId]) -> Vec<Option<u32>> {
        let ids: Vec<_> = blocks.iter().map(|&block| self.live_id(block)).collect();
        let epoch = self.arena.structure_epoch();
        let mut order = self.order.borrow_mut();
        if order.epoch == epoch {
            return ids
                .iter()
                .map(|id| {
                    id.and_then(|id| order.rank.get(id.index as usize).copied())
                        .filter(|&rank| rank != 0)
                })
                .collect();
        }
        if order.subset_epoch != epoch
            || ids
                .iter()
                .flatten()
                .any(|id| !order.subset_rank.contains_key(id))
        {
            order.subset_rank = self.build_subset_rank(&ids);
            order.subset_epoch = epoch;
        }
        ids.iter()
            .map(|id| id.and_then(|id| order.subset_rank.get(&id).copied()))
            .collect()
    }

    fn build_subset_rank(&self, ids: &[Option<NodeId>]) -> HashMap<NodeId, u32> {
        // An induced tree of requested nodes and their ancestors. Child vectors
        // contain only branches needed by this query, not the document's children.
        let mut branches: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        let mut ranks: HashMap<_, _> = ids.iter().flatten().map(|&id| (id, 0)).collect();
        for &id in ids.iter().flatten() {
            let mut cur = Some(id);
            let mut child = None;
            while let Some(id) = cur {
                let known = branches.contains_key(&id);
                let children = branches.entry(id).or_default();
                if let Some(child) = child {
                    children.push(child);
                }
                if known {
                    break;
                }
                child = Some(id);
                cur = self.arena.get(id).and_then(|node| node.parent);
            }
        }
        let mut pending = vec![self.root];
        let mut next = 1;
        while let Some(id) = pending.pop() {
            if let Some(rank) = ranks.get_mut(&id) {
                *rank = next;
                next += 1;
            }
            let Some(children) = branches.get(&id) else {
                continue;
            };
            if children.len() < 2 {
                pending.extend(children);
                continue;
            }
            let pivot = children[0];
            let (mut forward, mut backward) = (Some(pivot), Some(pivot));
            let mut after = Vec::new();
            let mut before = Vec::new();
            let mut remaining = children.len() - 1;
            // Start at a requested sibling, stopping as soon as the other queried
            // branches are found. Node IDs need not follow reading order after edits.
            while remaining > 0 && (forward.is_some() || backward.is_some()) {
                forward = forward.and_then(|id| self.arena.get(id)?.next_sibling);
                if let Some(id) = forward
                    && branches.contains_key(&id)
                {
                    after.push(id);
                    remaining -= 1;
                }
                if remaining == 0 {
                    break;
                }
                backward = backward.and_then(|id| self.arena.get(id)?.prev_sibling);
                if let Some(id) = backward
                    && branches.contains_key(&id)
                {
                    before.push(id);
                    remaining -= 1;
                }
            }
            pending.extend(after.into_iter().rev());
            pending.push(pivot);
            pending.extend(before);
        }
        ranks.retain(|_, rank| *rank != 0);
        ranks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Doc;
    use crate::document::arena::READS;
    use crate::document::order::{rebuilds, reset_rebuilds};
    use crate::document::{Caret, Command, Sel, editor_options, load_markdown};

    fn assert_order(doc: &Document, blocks: &[BlockId]) {
        let expected: HashMap<_, _> = doc
            .preorder()
            .into_iter()
            .enumerate()
            .map(|(rank, id)| (id.index, rank))
            .collect();
        let ranks = doc.reading_order_ranks(blocks);
        for (i, a) in blocks.iter().enumerate() {
            for (j, b) in blocks.iter().enumerate() {
                assert_eq!(
                    ranks[i].zip(ranks[j]).map(|(a, b)| a.cmp(&b)),
                    expected.get(a).zip(expected.get(b)).map(|(a, b)| a.cmp(b)),
                    "blocks {a}/{b}"
                );
            }
        }
    }

    #[test]
    fn subsets_match_preorder_with_ancestors_duplicates_and_nonordered_ids() {
        let mut doc = load_markdown(
            &"# title\n\n> quote\n>\n> - first\n>   - nested\n> - last\n\n| a | b |\n| --- | --- |\n| c | d |\n\n---\n\nend\n\n".repeat(8),
            editor_options(),
        );
        doc.split_leaf(doc.first_text_leaf().unwrap(), 1);
        let nodes = doc.preorder();
        reset_rebuilds();
        for step in 1..17 {
            let mut blocks: Vec<_> = nodes.iter().step_by(step).map(|id| id.index).collect();
            blocks.reverse();
            blocks.extend_from_within(..3.min(blocks.len()));
            doc.order.borrow_mut().subset_epoch = u64::MAX;
            assert_order(&doc, &blocks);
            blocks.reverse();
            assert_order(&doc, &blocks);
            assert!(doc.order.borrow().subset_rank.len() <= blocks.len());
        }
        assert_eq!(rebuilds(), 0);
        assert!(doc.order.borrow().rank.is_empty());
    }

    #[test]
    fn subset_work_skips_unrequested_descendants_and_suffix() {
        let mut work = Vec::new();
        for size in [400, 20_000] {
            let source = format!(
                "{}{}\n\n{}{}",
                "prefix\n\n".repeat(90),
                "> unselected\n>\n".repeat(size),
                "selected\n\n".repeat(100),
                "suffix\n\n".repeat(size)
            );
            let doc = load_markdown(&source, editor_options());
            let root_children: Vec<_> = doc.arena.children(doc.root).map(|id| id.index).collect();
            let mut blocks = vec![root_children[70], root_children[170]];
            blocks.extend_from_slice(&root_children[140..160]);
            reset_rebuilds();
            READS.with(|reads| reads.set(0));
            let ranks = doc.reading_order_ranks(&blocks);
            let reads = READS.with(std::cell::Cell::get);
            assert!(ranks.iter().all(Option::is_some));
            assert_eq!(rebuilds(), 0);
            assert!(reads < 300, "size {size}: {reads}");
            assert_eq!(doc.order.borrow().subset_rank.len(), blocks.len());
            assert!(doc.order.borrow().rank.is_empty());
            work.push(reads);
        }
        assert_eq!(work[0], work[1]);
    }

    #[test]
    fn batch_shares_far_sibling_walk_and_repaints_and_copy_reuse_it() {
        let doc = load_markdown(&"paragraph\n\n".repeat(20_000), editor_options());
        let leaves = doc.text_leaves();
        let mut blocks = vec![leaves[70], leaves[4070]];
        READS.with(|reads| reads.set(0));
        doc.reading_order_ranks(&blocks);
        let endpoint_reads = READS.with(std::cell::Cell::get);
        blocks.extend_from_slice(&leaves[2000..2080]);
        READS.with(|reads| reads.set(0));
        doc.reading_order_ranks(&blocks);
        let batch_reads = READS.with(std::cell::Cell::get);
        assert!(
            batch_reads < endpoint_reads + 200,
            "{endpoint_reads}/{batch_reads}"
        );
        assert!(batch_reads < 5000, "{batch_reads}");
        assert!(doc.order.borrow().rank.is_empty());

        blocks.reverse();
        READS.with(|reads| reads.set(0));
        doc.reading_order_ranks(&blocks);
        assert_eq!(
            doc.range_order_compare(
                doc.live_id(leaves[4070]).unwrap(),
                doc.live_id(leaves[70]).unwrap()
            ),
            Some(std::cmp::Ordering::Greater)
        );
        assert_eq!(READS.with(std::cell::Cell::get), 0);
    }

    #[test]
    fn subset_cache_tracks_moves_split_undo_and_redo() {
        let mut doc = Doc::new(load_markdown(
            &"paragraph\n\n".repeat(256),
            editor_options(),
        ));
        let leaves = doc.text_leaves();
        let mut blocks = vec![leaves[0], leaves[128], leaves[255], leaves[1]];
        assert_order(&doc.document, &blocks);
        let inserted = doc.apply(
            Sel::collapsed(Caret {
                block: leaves[0],
                offset: 1,
            }),
            Command::Break,
        );
        assert!(inserted.block > leaves[255]);
        blocks.push(inserted.block);
        assert_order(&doc.document, &blocks);
        doc.undo().unwrap();
        assert_order(&doc.document, &blocks);
        doc.redo().unwrap();
        assert_order(&doc.document, &blocks);
        let first = doc.document.live_id(leaves[0]).unwrap();
        doc.document.arena.detach(first);
        let root = doc.document.root;
        doc.document.arena.append_child(root, first);
        assert_order(&doc.document, &blocks);
        let ranks = doc.document.reading_order_ranks(&blocks);
        assert!(ranks[0] > ranks[2]);
        assert!(doc.document.order.borrow().rank.is_empty());
    }

    #[test]
    fn subset_reuses_existing_full_rank_and_handles_unavailable_blocks() {
        let mut doc = load_markdown(&"paragraph\n\n".repeat(256), editor_options());
        let leaves = doc.text_leaves();
        let detached = doc.live_id(leaves[128]).unwrap();
        doc.arena.detach(detached);
        assert_eq!(doc.reading_order_ranks(&[]), Vec::<Option<u32>>::new());
        let blocks = [leaves[0], leaves[128], u32::MAX, leaves[255], leaves[0]];
        assert_order(&doc, &blocks);
        doc.cmp_reading_order(leaves[0], leaves[255]);
        reset_rebuilds();
        READS.with(|reads| reads.set(0));
        let ranks = doc.reading_order_ranks(&blocks);
        assert!(ranks[0].is_some());
        assert_eq!(ranks[1], None);
        assert_eq!(ranks[2], None);
        assert!(ranks[0] < ranks[3]);
        assert_eq!(ranks[0], ranks[4]);
        assert_eq!(rebuilds(), 0);
        assert_eq!(READS.with(std::cell::Cell::get), 0);
    }
}
