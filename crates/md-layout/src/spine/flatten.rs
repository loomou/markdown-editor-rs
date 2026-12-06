use super::FlowSpine;
use super::chunks::Chunked;
use super::fenwick::Fenwick;
use super::item::{FlowItem, FlowItemKind};
use crate::box_tree::{BoxTree, LayoutBoxId};
use crate::flow::HeightState;
use md_core::Px;
use std::collections::BTreeMap;

impl FlowSpine {
    pub fn flatten(
        tree: &BoxTree,
        viewport_width: Px,
        heights: &dyn Fn(LayoutBoxId, Px) -> HeightState,
    ) -> Self {
        Self::flatten_with(tree, viewport_width, heights, true)
    }

    pub(crate) fn flatten_complete(
        tree: &BoxTree,
        viewport_width: Px,
        heights: &dyn Fn(LayoutBoxId, Px) -> HeightState,
    ) -> Self {
        Self::flatten_with(tree, viewport_width, heights, false)
    }

    fn flatten_with(
        tree: &BoxTree,
        viewport_width: Px,
        heights: &dyn Fn(LayoutBoxId, Px) -> HeightState,
        collapse_nested: bool,
    ) -> Self {
        crate::hot_path::add_flow_lower();
        let mut tmp = Self::blank();
        let cap = if collapse_nested && tree.deferred_len() >= super::deferred::RANGE_THRESHOLD {
            tree.nodes.len().saturating_add(
                tree.deferred_len()
                    .div_ceil(super::deferred::RANGE_CAPACITY)
                    * 3,
            )
        } else if collapse_nested {
            tree.nodes.len().saturating_add(tree.deferred_len())
        } else {
            tree.nodes
                .len()
                .saturating_add(tree.deferred_len())
                .saturating_mul(3)
        };
        let mut items = Vec::with_capacity(cap);
        tmp.push_lowered(
            tree,
            tree.root,
            viewport_width,
            heights,
            collapse_nested,
            &mut items,
        );
        let mut spine = Self::from_items(items);
        spine.deferred_ranges = tmp.deferred_ranges;
        spine.deferred_range_of = tmp.deferred_range_of;
        spine.viewport_width = viewport_width;
        spine
    }

    fn blank() -> Self {
        FlowSpine {
            items: Chunked::new(),
            fenwick: Fenwick::empty(),
            content_of: BTreeMap::new(),
            open_of: BTreeMap::new(),
            close_of: BTreeMap::new(),
            collapsed_of: BTreeMap::new(),
            deferred_ranges: Default::default(),
            deferred_range_of: Vec::new(),
            estimated_count: 0,
            content_count: 0,
            exact_content_in_epoch: 0,
            noncontent_estimated: 0,
            layout_epoch: 1,
            next_index: 1,
            free_ids: Vec::new(),
            viewport_width: 0.0,
        }
    }

    pub(crate) fn from_items(items: Vec<FlowItem>) -> Self {
        let mut content_of = BTreeMap::new();
        let mut open_of = BTreeMap::new();
        let mut close_of = BTreeMap::new();
        let mut collapsed_of = BTreeMap::new();
        let mut estimated_count = 0u32;
        let mut content_count = 0u32;
        let mut exact_content_in_epoch = 0u32;
        let mut noncontent_estimated = 0u32;
        let mut heights = Vec::with_capacity(items.len());
        let mut next_index = 1u32;
        let layout_epoch = 1u64;
        let mut items = items;
        for item in items.iter_mut() {
            item.height_epoch = layout_epoch;
            match item.kind {
                FlowItemKind::Content { box_id } => {
                    content_of.insert(box_id, item.id);
                    content_count += 1;
                    if item.height.is_exact() {
                        exact_content_in_epoch += 1;
                    }
                }
                FlowItemKind::ContainerOpen { box_id, .. } => {
                    open_of.insert(box_id, item.id);
                    if !item.height.is_exact() {
                        noncontent_estimated += 1;
                    }
                }
                FlowItemKind::ContainerClose { box_id, .. } => {
                    close_of.insert(box_id, item.id);
                    if !item.height.is_exact() {
                        noncontent_estimated += 1;
                    }
                }
                FlowItemKind::Collapsed { box_id } => {
                    collapsed_of.insert(box_id, item.id);
                    if !item.height.is_exact() {
                        noncontent_estimated += 1;
                    }
                }
                FlowItemKind::Gap | FlowItemKind::DeferredRange { .. } => {
                    if !item.height.is_exact() {
                        noncontent_estimated += 1;
                    }
                }
            }
            if !item.height.is_exact() {
                estimated_count += 1;
            }
            heights.push(item.height.px());
            next_index = next_index.max(item.id.index.saturating_add(1));
        }
        debug_assert_eq!(
            estimated_count,
            noncontent_estimated + content_count.saturating_sub(exact_content_in_epoch)
        );
        FlowSpine {
            fenwick: Fenwick::from_heights(&heights),
            items: Chunked::from_items(items),
            content_of,
            open_of,
            close_of,
            collapsed_of,
            deferred_ranges: Default::default(),
            deferred_range_of: Vec::new(),
            estimated_count,
            content_count,
            exact_content_in_epoch,
            noncontent_estimated,
            layout_epoch,
            next_index,
            free_ids: Vec::new(),
            viewport_width: 0.0,
        }
    }
}
