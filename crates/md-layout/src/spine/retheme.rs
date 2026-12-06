use super::fenwick::Fenwick;
use super::gap::{FlowBoundary, gap_height};
use super::tree_walk::subtree_height_cached;
use super::{FlowItemKind, FlowSpine};
use crate::box_tree::{BoxTree, LayoutBoxId};
use crate::flow::HeightState;
use md_core::Px;
use std::collections::HashMap;

impl FlowSpine {
    #[cfg(test)]
    pub(crate) fn retheme_child_visits(&self) -> usize {
        self.deferred_ranges
            .values()
            .map(|range| range.refreshed_children)
            .sum()
    }

    /// Refresh geometry while preserving item IDs, expanded subtrees, range
    /// membership and lookup maps. The document topology must be unchanged.
    pub fn retheme(&mut self, tree: &BoxTree, heights: &dyn Fn(LayoutBoxId, Px) -> HeightState) {
        let mut parents: Vec<(LayoutBoxId, FlowBoundary)> = Vec::new();
        let mut values = Vec::with_capacity(self.len());
        let mut subtree_heights = HashMap::new();
        let mut range_totals = HashMap::new();
        self.invalidate_layout_epoch();
        self.noncontent_estimated = 0;
        let mut items = self.items.range(0..self.len()).peekable();
        while let Some(item) = items.next() {
            let kind = item.kind;
            let (height, completed) = match kind {
                FlowItemKind::ContainerOpen { box_id } => {
                    parents.push((box_id, FlowBoundary::Start));
                    (
                        HeightState::Exact(tree.style(box_id).top_border_padding()),
                        None,
                    )
                }
                FlowItemKind::ContainerClose { box_id } => {
                    assert_eq!(parents.pop().map(|p| p.0), Some(box_id));
                    (
                        HeightState::Exact(tree.style(box_id).bottom_border_padding()),
                        Some(box_id),
                    )
                }
                FlowItemKind::Content { box_id } => {
                    let avail = tree.avail_width(box_id, self.viewport_width);
                    (
                        HeightState::Estimated(heights(box_id, avail).px()),
                        Some(box_id),
                    )
                }
                FlowItemKind::Collapsed { box_id } => {
                    // A deferred child has no materialized node/ancestor chain.
                    let height = tree.deferred_height(box_id).unwrap_or_else(|| {
                        subtree_height_cached(
                            tree,
                            box_id,
                            tree.avail_width(box_id, self.viewport_width),
                            heights,
                            &mut subtree_heights,
                        )
                    });
                    (HeightState::Estimated(height), Some(box_id))
                }
                FlowItemKind::DeferredRange { first } => {
                    let (height, last) = self
                        .deferred_ranges
                        .get_mut(&first)
                        .expect("existing range")
                        .retheme(tree, &mut range_totals);
                    (HeightState::Estimated(height), Some(last))
                }
                FlowItemKind::Gap => {
                    let (parent, before) = *parents.last().expect("gap has a container");
                    let after = match items.peek().expect("gap has a successor").kind {
                        FlowItemKind::ContainerClose { box_id } => {
                            assert_eq!(box_id, parent);
                            FlowBoundary::End
                        }
                        FlowItemKind::ContainerOpen { box_id }
                        | FlowItemKind::Content { box_id }
                        | FlowItemKind::Collapsed { box_id } => FlowBoundary::Child(box_id),
                        FlowItemKind::DeferredRange { first } => FlowBoundary::Child(first),
                        FlowItemKind::Gap => unreachable!("consecutive gaps"),
                    };
                    (
                        HeightState::Exact(gap_height(tree, parent, before, after)),
                        None,
                    )
                }
            };
            if let Some(child) = completed
                && let Some((_, before)) = parents.last_mut()
            {
                *before = FlowBoundary::Child(child);
            }
            if !item.is_content() && !height.is_exact() {
                self.noncontent_estimated += 1;
            }
            values.push(height);
        }
        drop(items);
        assert!(parents.is_empty());
        self.estimated_count = self.noncontent_estimated + self.content_count;
        let mut heights = values.iter().copied();
        self.items.for_each_mut(|item| {
            item.height = heights.next().expect("one height per item");
            item.height_epoch = self.layout_epoch;
        });
        self.fenwick = Fenwick::from_height_fn(values.len(), |i| values[i].px());
    }
}
