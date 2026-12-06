use super::{Document, NodeId};
use std::cmp::Ordering;
use std::collections::HashMap;

mod subset;

#[derive(Clone)]
pub(crate) struct OrderIndex {
    epoch: u64,
    rank: Vec<u32>,
    subset_epoch: u64,
    subset_rank: HashMap<NodeId, u32>,
}

impl OrderIndex {
    pub(crate) fn empty() -> Self {
        OrderIndex {
            epoch: u64::MAX,
            rank: Vec::new(),
            subset_epoch: u64::MAX,
            subset_rank: HashMap::new(),
        }
    }
}

#[cfg(test)]
std::thread_local! {
    pub(super) static REBUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn rebuilds() -> usize {
    REBUILDS.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(super) fn reset_rebuilds() {
    REBUILDS.with(|count| count.set(0));
}

impl Document {
    pub(crate) fn order_compare(&self, a: NodeId, b: NodeId) -> Option<Ordering> {
        let epoch = self.arena.structure_epoch();
        let mut order = self.order.borrow_mut();
        if order.epoch != epoch {
            // Nearby selections should not require a rank for the entire tree.
            // Bound the walk so repeated far-apart comparisons still use the index.
            if let Some(result) = self.local_order_compare(a, b) {
                return Some(result);
            }
            order.rank = self.build_rank();
            order.epoch = epoch;
        }
        let a_rank = *order.rank.get(a.index as usize)?;
        let b_rank = *order.rank.get(b.index as usize)?;
        if a_rank == 0 || b_rank == 0 {
            return None;
        }
        Some(a_rank.cmp(&b_rank))
    }

    /// Compare one range without constructing an index for unrelated subtrees.
    /// Copying consumes the range once; it does not need random-access ranks.
    pub(super) fn range_order_compare(&self, a: NodeId, b: NodeId) -> Option<Ordering> {
        if a == b {
            return Some(Ordering::Equal);
        }
        {
            let order = self.order.borrow();
            if order.epoch == self.arena.structure_epoch()
                && let (Some(&ar), Some(&br)) = (
                    order.rank.get(a.index as usize),
                    order.rank.get(b.index as usize),
                )
                && ar != 0
                && br != 0
            {
                return Some(ar.cmp(&br));
            }
            if order.subset_epoch == self.arena.structure_epoch()
                && let (Some(ar), Some(br)) = (order.subset_rank.get(&a), order.subset_rank.get(&b))
            {
                return Some(ar.cmp(br));
            }
        }
        if let Some(order) =
            self.line_index
                .borrow()
                .cached_order(self.arena.structure_epoch(), a, b)
        {
            return Some(order);
        }
        if let Some(order) = self.local_order_compare(a, b) {
            return Some(order);
        }
        let chain = |from| {
            let mut path = Vec::new();
            let mut cur = Some(from);
            while let Some(id) = cur {
                path.push(id);
                cur = self.arena.get(id).and_then(|node| node.parent);
            }
            path
        };
        let (a_path, b_path) = (chain(a), chain(b));
        if a_path.last() != b_path.last() {
            return None;
        }
        let (mut i, mut j) = (a_path.len(), b_path.len());
        while i > 0 && j > 0 && a_path[i - 1] == b_path[j - 1] {
            i -= 1;
            j -= 1;
        }
        if i == 0 {
            return Some(Ordering::Less);
        }
        if j == 0 {
            return Some(Ordering::Greater);
        }
        let (branch, target) = (a_path[i - 1], b_path[j - 1]);
        // Walk siblings in both directions. A reverse range must stop at its
        // other endpoint too, rather than scanning the unselected suffix.
        let (mut forward, mut backward) = (Some(branch), Some(branch));
        while forward.is_some() || backward.is_some() {
            forward = forward.and_then(|id| self.arena.get(id)?.next_sibling);
            if forward == Some(target) {
                return Some(Ordering::Less);
            }
            backward = backward.and_then(|id| self.arena.get(id)?.prev_sibling);
            if backward == Some(target) {
                return Some(Ordering::Greater);
            }
        }
        None
    }

    fn local_order_compare(&self, a: NodeId, b: NodeId) -> Option<Ordering> {
        // Walk both directions from a: this also handles ancestors and reverse selections.
        let (mut forward, mut backward) = (Some(a), Some(a));
        for _ in 0..32 {
            forward = forward.and_then(|id| self.preorder_next(id));
            if forward == Some(b) {
                return Some(Ordering::Less);
            }
            backward = backward.and_then(|id| self.preorder_prev(id));
            if backward == Some(b) {
                return Some(Ordering::Greater);
            }
            if forward.is_none() && backward.is_none() {
                break;
            }
        }
        None
    }

    fn build_rank(&self) -> Vec<u32> {
        #[cfg(test)]
        REBUILDS.with(|count| count.set(count.get() + 1));
        let mut rank = vec![0u32; self.arena.slot_count()];
        let mut next = 1u32;
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            rank[id.index as usize] = next;
            next += 1;
            let mut child = self.arena.get(id).and_then(|node| node.last_child);
            while let Some(c) = child {
                stack.push(c);
                child = self.arena.get(c).and_then(|node| node.prev_sibling);
            }
        }
        rank
    }
}
