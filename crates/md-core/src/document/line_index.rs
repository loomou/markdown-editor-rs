//! Display-line prefixes maintained independently of the renderer's consumable
//! change queue. The loader seeds weights while it already counts display text.
mod sequence;
#[cfg(test)]
mod tests;

use super::{DocChange, Document, LoadedTextCounts, NodeId};
use sequence::Sequence;
use std::collections::HashSet;

#[derive(Clone, Default)]
pub(super) struct LineIndex {
    sequence: Option<Sequence>,
    epoch: u64,
    text: HashSet<NodeId>,
    roots: HashSet<NodeId>,
    parents: HashSet<NodeId>,
}

#[cfg(test)]
std::thread_local! {
    static COUNTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn count(doc: &Document, id: NodeId) -> usize {
    if !doc
        .arena
        .get(id)
        .is_some_and(|node| node.kind.is_text_leaf())
    {
        return 0;
    }
    #[cfg(test)]
    COUNTED.with(|n| n.set(n.get() + 1));
    doc.display(id).bytes().filter(|&b| b == b'\n').count() + 1
}

impl LineIndex {
    /// Reuse an already current preorder for range comparisons. Never build or
    /// fold the line index here: copying a cold fragment must stay local, and
    /// pending structural edits must be observed before these ranks are valid.
    pub(super) fn cached_order(
        &self,
        epoch: u64,
        a: NodeId,
        b: NodeId,
    ) -> Option<std::cmp::Ordering> {
        if self.epoch != epoch || !self.roots.is_empty() || !self.parents.is_empty() {
            return None;
        }
        let sequence = self.sequence.as_ref()?;
        (sequence.contains(a) && sequence.contains(b))
            .then(|| sequence.rank(a.index).cmp(&sequence.rank(b.index)))
    }

    pub(super) fn seeded(doc: &Document, counts: Option<&LoadedTextCounts>) -> Self {
        #[cfg(test)]
        BUILDS.with(|n| n.set(n.get() + 1));
        let mut sequence = Sequence::new(doc.arena.slot_count());
        let mut spine = Vec::new();
        let mut pending = vec![doc.root];
        while let Some(id) = pending.pop() {
            let node = doc.arena.get(id).expect("live preorder node");
            // Read each node once. The general successor walk rereads leaves
            // and ancestors when returning from nested containers.
            if let Some(sibling) = node.next_sibling {
                pending.push(sibling);
            }
            if let Some(child) = node.first_child {
                pending.push(child);
            }
            let slot = id.index as usize;
            let lines = if !node.kind.is_text_leaf() {
                0
            } else if let Some(counts) = counts
                .filter(|counts| counts.generation.get(slot).copied() == Some(id.generation.get()))
            {
                counts.lines.as_ref().expect("loading line counts")[slot] as usize
            } else {
                count(doc, id)
            };
            sequence.prepare(id, lines, node.last_child);
            sequence.append(id.index, &mut spine);
        }
        sequence.finish(spine);
        Self {
            sequence: Some(sequence),
            epoch: doc.arena.structure_epoch(),
            ..Self::default()
        }
    }

    /// Only remember node IDs, not cloned text payloads. Multiple internal
    /// commits can observe an incomplete edit, so fold against the final tree.
    pub(super) fn record(&mut self, changes: &[DocChange], epoch: u64) {
        if self.sequence.is_none() {
            return;
        }
        self.epoch = epoch;
        for change in changes {
            match change {
                DocChange::DocumentReplaced => {
                    *self = Self::default();
                    return;
                }
                DocChange::TextChanged { node, .. } | DocChange::AttrsChanged { node, .. } => {
                    self.text.insert(*node);
                }
                DocChange::TreeSpliced {
                    parent,
                    removed,
                    inserted,
                    ..
                } => {
                    self.parents.insert(*parent);
                    self.roots.extend(removed.iter().chain(inserted).copied());
                }
                // Reference reprojection emits TextChanged for affected leaves.
                DocChange::ReferenceDefsChanged { .. } | DocChange::TableAlignOverflow { .. } => {}
            }
        }
    }

    fn fold(&mut self, doc: &Document) -> bool {
        let sequence = self.sequence.as_mut().expect("initialized sequence");
        let mut ranges: Vec<(u32, u32)> = Vec::with_capacity(self.roots.len());
        // Compute old subtree intervals before changing any cached child links.
        for &id in &self.roots {
            if !sequence.contains(id) {
                continue;
            }
            let mut last = id;
            while let Some(child) = sequence.entries[last.index as usize].last_child() {
                if !sequence.contains(child) {
                    return false;
                }
                last = child;
            }
            ranges.push((sequence.rank(id.index), sequence.rank(last.index) + 1));
        }
        ranges.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
        for (start, end) in ranges {
            if let Some(previous) = merged.last_mut()
                && start <= previous.1
            {
                previous.1 = previous.1.max(end);
            } else {
                merged.push((start, end));
            }
        }
        for (start, end) in merged.into_iter().rev() {
            sequence.remove(start, end);
        }
        // A moved container carries its descendants. A predecessor might itself
        // be newly inserted; install that missing chain first, once per node.
        let roots = std::mem::take(&mut self.roots);
        for &id in &roots {
            if !topmost_attached(doc, id, &roots) {
                continue;
            }
            let mut nodes = doc.preorder_range(id, doc.preorder_after(id)).peekable();
            while let Some(node) = nodes.next() {
                if sequence.contains(node) {
                    continue;
                }
                let mut missing = vec![node];
                let mut previous = doc.preorder_prev(node);
                while let Some(prev) = previous {
                    if sequence.contains(prev) {
                        break;
                    }
                    missing.push(prev);
                    previous = doc.preorder_prev(prev);
                }
                let at = previous.map_or(0, |id| sequence.rank(id.index) + 1);
                missing.reverse();
                // New descendants and any missing predecessor chain form a
                // single run. Build its groups once instead of splitting and
                // merging the document tree for each pasted node.
                while nodes.peek().is_some_and(|&node| !sequence.contains(node)) {
                    missing.push(nodes.next().unwrap());
                }
                let mut slots = Vec::with_capacity(missing.len());
                for node in missing {
                    let changed = self.text.remove(&node);
                    let cached = sequence
                        .entries
                        .get(node.index as usize)
                        .filter(|entry| entry.generation == node.generation.get());
                    let lines = if !changed && cached.is_some() {
                        sequence.lines(node.index)
                    } else {
                        count(doc, node)
                    };
                    let last_child = doc.arena.get(node).expect("live inserted node").last_child;
                    sequence.prepare(node, lines, last_child);
                    slots.push(node.index);
                }
                sequence.insert_many(&slots, at);
            }
        }
        for id in self.parents.drain() {
            if sequence.contains(id)
                && let Some(node) = doc.arena.get(id)
            {
                sequence.entries[id.index as usize].set_last_child(node.last_child);
            }
        }
        for id in self.text.drain() {
            if sequence.contains(id) {
                sequence.update(id.index, count(doc, id));
            } else if let Some(entry) = sequence.entries.get_mut(id.index as usize)
                && entry.generation == id.generation.get()
            {
                // A leaf can change and be deleted before the next query. Its
                // old weight must not be reused if a later undo resurrects it.
                entry.generation = 0;
            }
        }
        true
    }

    fn before(&mut self, doc: &Document, block: u32) -> usize {
        if self.sequence.is_none()
            && let Some(lines) = short_prefix(doc, block)
        {
            return lines;
        }
        if self.sequence.is_none() || self.epoch != doc.arena.structure_epoch() || !self.fold(doc) {
            *self = Self::seeded(doc, None);
        }
        let sequence = self.sequence.as_ref().unwrap();
        if let Some(id) = doc.live_id(block)
            && sequence.contains(id)
            && doc
                .arena
                .get(id)
                .is_some_and(|node| node.kind.is_text_leaf())
        {
            sequence.prefix(id.index)
        } else {
            sequence.sum(sequence.root)
        }
    }
}

/// A fragment's caret usually remains near its start, including after a small
/// paste. A bounded walk avoids materializing an index for the untouched tail.
/// Owned file loads still seed the index, so first far jumps remain indexed.
fn short_prefix(doc: &Document, block: u32) -> Option<usize> {
    let mut lines = 0;
    for id in doc.preorder_range(doc.root, None).take(64) {
        if !doc.arena.get(id)?.kind.is_text_leaf() {
            continue;
        }
        if id.index == block {
            return Some(lines);
        }
        lines += count(doc, id);
    }
    None
}

fn topmost_attached(doc: &Document, mut id: NodeId, roots: &HashSet<NodeId>) -> bool {
    loop {
        if id == doc.root {
            return true;
        }
        let Some(parent) = doc.arena.get(id).and_then(|node| node.parent) else {
            return false;
        };
        // Overlapping notifications must not traverse one inserted subtree once
        // per ancestor. Its highest dirty root installs all of its descendants.
        if roots.contains(&parent) {
            return false;
        }
        id = parent;
    }
}

impl Document {
    /// Number of display lines in text leaves preceding `block`. Each leaf
    /// contributes one line plus its newlines, matching status-bar semantics.
    /// Missing/non-text targets return the total, as a stopped leaf walk does.
    pub fn display_lines_before(&self, block: u32) -> usize {
        let mut index = self.line_index.borrow_mut();
        // Non-owned loads (fragments/tests) need no index just to show line one.
        if index.sequence.is_none() && self.first_text_leaf() == Some(block) {
            return 0;
        }
        index.before(self, block)
    }
}
