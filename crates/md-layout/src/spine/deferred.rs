use super::{FlowItem, FlowItemId, FlowItemKind, FlowSpine};
use crate::box_tree::{BoxTree, DeferredBox, ESTIMATE_PAGE, LayoutBoxId};
use crate::flow::HeightState;
use md_core::Px;
use std::collections::HashMap;

pub(super) const RANGE_CAPACITY: usize = 128;
pub(super) const RANGE_MIN: usize = 8;
pub(super) const RANGE_THRESHOLD: usize = 1024;

struct Child {
    box_id: LayoutBoxId,
    gap: Px,
    height: Px,
}

/// Only the range total enters the global height index. Opening a range is
/// bounded, and leaves its document model and unbuilt boxes untouched.
pub(super) struct DeferredRange {
    item: FlowItemId,
    parent: LayoutBoxId,
    children: Box<[Child]>,
    uniform: Option<UniformRange>,
    #[cfg(test)]
    pub(super) refreshed_children: usize,
}

struct UniformRange {
    summary: u32,
    pages: Box<[u32]>,
    version: u64,
    height: Px,
    gap: Px,
}

impl UniformRange {
    fn version(&self, tree: &BoxTree) -> u64 {
        self.pages
            .iter()
            .map(|&p| tree.deferred.page_version(p))
            .sum()
    }
}

impl DeferredRange {
    fn prepare_uniform(&mut self, tree: &BoxTree) {
        self.uniform = None;
        let Some(summary) = tree.deferred.summary_id(self.children[0].box_id) else {
            return;
        };
        let mut pages = Vec::new();
        for child in &self.children {
            if tree.deferred.summary_id(child.box_id) != Some(summary) {
                return;
            }
            let page = child.box_id.block().expect("range block") / ESTIMATE_PAGE;
            if !pages.contains(&page) {
                pages.push(page);
            }
        }
        let version = pages.iter().map(|&p| tree.deferred.page_version(p)).sum();
        self.uniform = Some(UniformRange {
            summary,
            pages: pages.into_boxed_slice(),
            version,
            height: self.children[0].height,
            gap: self.children[1].gap,
        });
    }

    fn values(&self, index: usize) -> (Px, Px) {
        if let Some(uniform) = &self.uniform {
            (if index == 0 { 0.0 } else { uniform.gap }, uniform.height)
        } else {
            (self.children[index].gap, self.children[index].height)
        }
    }

    pub(super) fn retheme(
        &mut self,
        tree: &BoxTree,
        totals: &mut HashMap<(u32, usize), Px>,
    ) -> (Px, LayoutBoxId) {
        #[cfg(test)]
        {
            self.refreshed_children = 0;
        }
        if self
            .uniform
            .as_ref()
            .is_some_and(|u| u.version(tree) != u.version)
        {
            self.uniform = None;
        }
        let last = self.children.last().expect("nonempty range").box_id;
        let parent_gap = tree.style(self.parent).gap;
        if let Some(uniform) = &mut self.uniform {
            let value = tree
                .deferred(self.children[0].box_id)
                .expect("shared range child");
            uniform.height = value.height;
            uniform.gap = value.margin_bottom + parent_gap + value.margin_top;
            // Preserve the original ordered floating-point sum. All ranges of
            // this summary and length reuse it, including their rounding.
            let total = *totals
                .entry((uniform.summary, self.children.len()))
                .or_insert_with(|| {
                    let mut total = value.height;
                    for _ in 1..self.children.len() {
                        total += uniform.gap + value.height;
                    }
                    total
                });
            return (total, last);
        }
        let mut previous_bottom = None;
        let mut total = 0.0;
        for child in &mut self.children {
            let deferred = tree.deferred(child.box_id).expect("deferred range child");
            child.gap =
                previous_bottom.map_or(0.0, |bottom| bottom + parent_gap + deferred.margin_top);
            child.height = deferred.height;
            total += child.gap + child.height;
            previous_bottom = Some(deferred.margin_bottom);
            #[cfg(test)]
            {
                self.refreshed_children += 1;
            }
        }
        self.prepare_uniform(tree);
        (total, last)
    }
}

impl FlowSpine {
    pub(super) fn push_deferred_range(
        &mut self,
        tree: &BoxTree,
        parent: LayoutBoxId,
        children: &[(LayoutBoxId, DeferredBox, Option<u32>)],
        out: &mut Vec<FlowItem>,
    ) {
        let first = children[0].0;
        let owner = first.block().expect("range starts at a block");
        let item = self.alloc_id();
        let mut total = 0.0;
        let parent_gap = tree.style(parent).gap;
        let mut previous_bottom = None;
        let mut shared = children[0].2;
        let mut pages = Vec::new();
        let children = children
            .iter()
            .map(|&(box_id, deferred, summary)| {
                if shared.is_some() {
                    if shared != summary {
                        shared = None;
                    } else {
                        let page = box_id.block().expect("range block") / ESTIMATE_PAGE;
                        if !pages.contains(&page) {
                            pages.push(page);
                        }
                    }
                }
                let gap =
                    previous_bottom.map_or(0.0, |bottom| bottom + parent_gap + deferred.margin_top);
                let height = deferred.height;
                total += gap + height;
                previous_bottom = Some(deferred.margin_bottom);
                let slot = box_id.block().expect("range child is a block") as usize;
                if self.deferred_range_of.len() <= slot {
                    self.deferred_range_of.resize(slot + 1, 0);
                }
                self.deferred_range_of[slot] = owner;
                Child {
                    box_id,
                    gap,
                    height,
                }
            })
            .collect();
        let mut range = DeferredRange {
            item,
            parent,
            children,
            uniform: None,
            #[cfg(test)]
            refreshed_children: 0,
        };
        if let Some(summary) = shared {
            let version = pages.iter().map(|&p| tree.deferred.page_version(p)).sum();
            range.uniform = Some(UniformRange {
                summary,
                pages: pages.into_boxed_slice(),
                version,
                height: range.children[0].height,
                gap: range.children[1].gap,
            });
        }
        self.deferred_ranges.insert(first, range);
        out.push(FlowItem::with_epoch(
            item,
            FlowItemKind::DeferredRange { first },
            HeightState::Estimated(total),
            self.layout_epoch,
        ));
    }

    pub fn is_grouped(&self, box_id: LayoutBoxId) -> bool {
        self.range_for(box_id).is_some()
    }

    /// Estimated document coordinate without opening the range. Heading lookup
    /// must also see unvisited siblings to preserve its ordered-search premise.
    pub fn deferred_top(&self, box_id: LayoutBoxId) -> Option<Px> {
        let range = self.deferred_ranges.get(&self.range_for(box_id)?)?;
        let mut top = self.item_top(range.item)?;
        for (index, child) in range.children.iter().enumerate() {
            let (gap, height) = range.values(index);
            top += gap;
            if child.box_id == box_id {
                return Some(top);
            }
            top += height;
        }
        None
    }

    fn range_for(&self, box_id: LayoutBoxId) -> Option<LayoutBoxId> {
        let block = box_id.block()?;
        if box_id != LayoutBoxId::frame(block) {
            return None;
        }
        let owner = *self.deferred_range_of.get(block as usize)?;
        (owner != 0).then(|| LayoutBoxId::frame(owner))
    }

    pub(super) fn remove_deferred_range(&mut self, first: LayoutBoxId) -> Option<DeferredRange> {
        let range = self.deferred_ranges.remove(&first)?;
        for child in &range.children {
            self.deferred_range_of[child.box_id.block().expect("range block") as usize] = 0;
        }
        Some(range)
    }

    /// Exposes only the bounded range containing a directly addressed box.
    pub fn expand_deferred_for(&mut self, box_id: LayoutBoxId) {
        if let Some(first) = self.range_for(box_id) {
            self.expand_deferred_range(first);
        }
    }

    fn expand_deferred_range(&mut self, first: LayoutBoxId) {
        let Some(range) = self.remove_deferred_range(first) else {
            return;
        };
        let pos = self.location(range.item).expect("indexed deferred range");
        let mut out = Vec::with_capacity(range.children.len() * 2 - 1);
        for (i, child) in range.children.iter().enumerate() {
            let (gap, height) = range.values(i);
            if i > 0 {
                out.push(FlowItem::with_epoch(
                    self.alloc_id(),
                    FlowItemKind::Gap,
                    HeightState::Exact(gap),
                    self.layout_epoch,
                ));
            }
            out.push(FlowItem::with_epoch(
                self.alloc_id(),
                FlowItemKind::Collapsed {
                    box_id: child.box_id,
                },
                HeightState::Estimated(height),
                self.layout_epoch,
            ));
        }
        self.splice(pos, 1, out);
    }

    pub fn expand_deferred_in(&mut self, top: Px, bottom: Px) {
        let pending: Vec<_> = self
            .items
            .range(self.visible(top, bottom))
            .filter_map(|item| match item.kind {
                FlowItemKind::DeferredRange { first } => Some(first),
                _ => None,
            })
            .collect();
        for first in pending {
            self.expand_deferred_range(first);
        }
    }

    pub(super) fn expand_deferred_children(&mut self, parent: LayoutBoxId) {
        let pending: Vec<_> = self
            .deferred_ranges
            .iter()
            .filter_map(|(&first, range)| (range.parent == parent).then_some(first))
            .collect();
        for first in pending {
            self.expand_deferred_range(first);
        }
    }
}
