//! Structural replay against either the live arena or a sparse trial view.
use super::{DocumentArena, Node, NodeId, Slot};
use std::collections::HashMap;

pub(crate) trait ReplayArena {
    fn get(&self, id: NodeId) -> Option<&Node>;
    fn get_mut(&mut self, id: NodeId) -> Option<&mut Node>;
    fn node_any(&self, id: NodeId) -> Option<&Node>;
    fn frozen_node(&self, id: NodeId) -> Option<&Node>;
    fn snapshot(&mut self, id: NodeId);
    fn resurrect(&mut self, id: NodeId) -> bool;
    fn tombstone(&mut self, id: NodeId);
    fn structure_changed(&mut self);

    fn children(&self, parent: NodeId) -> ReplayChildren<'_, Self>
    where
        Self: Sized,
    {
        ReplayChildren {
            arena: self,
            next: self.get(parent).and_then(|n| n.first_child),
        }
    }

    fn detach(&mut self, id: NodeId) {
        let Some(node) = self.get(id) else { return };
        let (parent, prev, next) = (node.parent, node.prev_sibling, node.next_sibling);
        self.structure_changed();
        if let Some(p) = parent.and_then(|p| self.get_mut(p)) {
            if p.first_child == Some(id) {
                p.first_child = next;
            }
            if p.last_child == Some(id) {
                p.last_child = prev;
            }
        }
        if let Some(n) = prev.and_then(|p| self.get_mut(p)) {
            n.next_sibling = next;
        }
        if let Some(n) = next.and_then(|p| self.get_mut(p)) {
            n.prev_sibling = prev;
        }
        if let Some(n) = self.get_mut(id) {
            n.parent = None;
            n.prev_sibling = None;
            n.next_sibling = None;
        }
    }

    fn insert_after(&mut self, parent: NodeId, after: Option<NodeId>, child: NodeId) -> bool {
        let valid_parent = self.get(parent).is_some();
        let valid_child = self.get(child).is_some() && child != parent && Some(child) != after;
        let valid_anchor =
            after.is_none_or(|id| self.get(id).is_some_and(|n| n.parent == Some(parent)));
        if !valid_parent || !valid_child || !valid_anchor {
            return false;
        }
        self.structure_changed();
        self.detach(child);
        let next = match after {
            Some(prev) => self.get(prev).and_then(|n| n.next_sibling),
            None => self.get(parent).and_then(|n| n.first_child),
        };
        if let Some(c) = self.get_mut(child) {
            c.parent = Some(parent);
            c.prev_sibling = after;
            c.next_sibling = next;
        }
        match after {
            Some(prev) => {
                if let Some(n) = self.get_mut(prev) {
                    n.next_sibling = Some(child);
                }
            }
            None => {
                if let Some(p) = self.get_mut(parent) {
                    p.first_child = Some(child);
                }
            }
        }
        if let Some(n) = next.and_then(|n| self.get_mut(n)) {
            n.prev_sibling = Some(child);
        }
        if let Some(p) = self.get_mut(parent) {
            if after == p.last_child || p.last_child.is_none() {
                p.last_child = Some(child);
            }
            if p.first_child.is_none() {
                p.first_child = Some(child);
            }
        }
        true
    }

    fn append_child(&mut self, parent: NodeId, child: NodeId) -> bool {
        let last = self.get(parent).and_then(|p| p.last_child);
        if last == Some(child) {
            return self.get(child).is_some_and(|n| n.parent == Some(parent));
        }
        self.insert_after(parent, last, child)
    }
}

pub(crate) struct ReplayChildren<'a, A> {
    arena: &'a A,
    next: Option<NodeId>,
}

impl<A: ReplayArena> Iterator for ReplayChildren<'_, A> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let id = self.next?;
        self.next = self.arena.get(id).and_then(|n| n.next_sibling);
        Some(id)
    }
}

impl ReplayArena for DocumentArena {
    fn get(&self, id: NodeId) -> Option<&Node> {
        self.get(id)
    }
    fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.get_mut(id)
    }
    fn node_any(&self, id: NodeId) -> Option<&Node> {
        self.node_any(id)
    }
    fn frozen_node(&self, id: NodeId) -> Option<&Node> {
        self.frozen_node(id)
    }
    fn snapshot(&mut self, id: NodeId) {
        self.snapshot(id);
    }
    fn resurrect(&mut self, id: NodeId) -> bool {
        self.resurrect(id)
    }
    fn tombstone(&mut self, id: NodeId) {
        self.tombstone(id);
    }
    fn structure_changed(&mut self) {
        self.structure_epoch += 1;
    }
}

/// Reads untouched slots from the original arena. Writes and frozen-state changes
/// stay here, including across multiple splices; dropping a failed trial is atomic.
pub(crate) struct ReplayOverlay<'a> {
    base: &'a DocumentArena,
    slots: HashMap<u32, Slot>,
    frozen: HashMap<u32, Option<Node>>,
}

impl<'a> ReplayOverlay<'a> {
    pub(crate) fn new(base: &'a DocumentArena) -> Self {
        Self {
            base,
            slots: HashMap::new(),
            frozen: HashMap::new(),
        }
    }

    fn slot(&self, index: u32) -> Option<&Slot> {
        self.slots
            .get(&index)
            .or_else(|| self.base.slots.get(index as usize))
    }

    fn slot_mut(&mut self, index: u32) -> Option<&mut Slot> {
        let base = self.base.slots.get(index as usize)?;
        Some(self.slots.entry(index).or_insert_with(|| base.clone()))
    }

    fn freeze(&mut self, id: NodeId, overwrite: bool) {
        if !overwrite && self.frozen_node(id).is_some() {
            return;
        }
        if let Some(node) = self.get(id).cloned() {
            self.frozen.insert(id.index, Some(node));
        }
    }

    #[cfg(test)]
    pub(crate) fn copied_slots(&self) -> usize {
        self.slots.len()
    }
}

impl ReplayArena for ReplayOverlay<'_> {
    fn get(&self, id: NodeId) -> Option<&Node> {
        let slot = self.slot(id.index)?;
        (slot.live && slot.generation == id.generation.get()).then_some(&slot.node)
    }

    fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.get(id)?;
        Some(&mut self.slot_mut(id.index)?.node)
    }

    fn node_any(&self, id: NodeId) -> Option<&Node> {
        let slot = self.slot(id.index)?;
        (slot.generation == id.generation.get()).then_some(&slot.node)
    }

    fn frozen_node(&self, id: NodeId) -> Option<&Node> {
        self.node_any(id)?;
        match self.frozen.get(&id.index) {
            Some(node) => node.as_ref(),
            None => self.base.frozen.get(&id.index),
        }
    }

    fn snapshot(&mut self, id: NodeId) {
        self.freeze(id, true);
    }

    fn resurrect(&mut self, id: NodeId) -> bool {
        let Some(slot) = self.slot(id.index) else {
            return false;
        };
        if slot.generation != id.generation.get() {
            return false;
        }
        debug_assert!(
            !slot.retired,
            "resurrect reached a retired slot: the history bookkeeping lost a reference"
        );
        let frozen = self.frozen_node(id).cloned();
        self.frozen.insert(id.index, None);
        let slot = self.slot_mut(id.index).expect("validated slot");
        if let Some(node) = frozen {
            slot.node = node;
        }
        slot.node.parent = None;
        slot.node.prev_sibling = None;
        slot.node.next_sibling = None;
        slot.live = true;
        true
    }

    fn tombstone(&mut self, id: NodeId) {
        if self.get(id).is_none() {
            return;
        }
        self.freeze(id, false);
        self.slot_mut(id.index).expect("live slot").live = false;
    }

    fn structure_changed(&mut self) {}
}
