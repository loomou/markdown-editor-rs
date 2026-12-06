//! A preorder sequence with a treap over small groups of arena slots. Links and
//! subtree sums belong to groups, not to every document node. Queries scan at
//! most one group; edits split/rejoin groups without rebuilding the document.
use super::super::NodeId;
use std::collections::HashMap;
use std::ops::Range;

pub(super) const NONE: u32 = u32::MAX;
const GROUP_SIZE: usize = 128;

#[derive(Clone)]
pub(super) struct Entry {
    pub generation: u32,
    group: u32,
    // Text leaves have a weight but no children; containers have a last child
    // but zero weight. A nonzero high word is a child's generation. Weights
    // larger than u32::MAX use the sequence's sparse overflow map.
    value: u64,
}

impl Entry {
    pub fn last_child(&self) -> Option<NodeId> {
        let generation = (self.value >> 32) as u32;
        (generation != 0).then(|| NodeId::at(self.value as u32, generation))
    }

    pub fn set_last_child(&mut self, child: Option<NodeId>) {
        if let Some(child) = child {
            debug_assert!(self.value == 0 || self.last_child().is_some());
            self.value = (u64::from(child.generation.get()) << 32) | u64::from(child.index);
        } else if self.last_child().is_some() {
            self.value = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_splices_match_a_flat_sequence_across_boundaries() {
        let mut tree = Sequence::new(4096);
        let mut flat = Vec::new();
        let mut spine = Vec::new();
        for slot in 0..4096u32 {
            let lines = slot as usize % 11;
            tree.prepare(NodeId::at(slot, 1), lines, None);
            tree.append(slot, &mut spine);
            flat.push((slot, lines));
        }
        tree.finish(spine);
        let mut next = 4096;
        let mut random = 7u64;
        for step in 0..800 {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
            let at = (random >> 20) as usize % flat.len();
            let end = (at + 1 + (random >> 40) as usize % 300).min(flat.len());
            if step % 3 == 0 {
                let moved = flat.drain(at..end).collect::<Vec<_>>();
                tree.remove(at as u32, end as u32);
                let dest = (random >> 24) as usize % (flat.len() + 1);
                let slots = moved
                    .iter()
                    .map(|&(slot, lines)| {
                        tree.prepare(NodeId::at(slot, 1), lines, None);
                        slot
                    })
                    .collect::<Vec<_>>();
                tree.insert_many(&slots, dest as u32);
                flat.splice(dest..dest, moved);
            } else if step % 3 == 1 {
                let count = 1 + (random >> 40) as usize % 260;
                let inserted = (0..count)
                    .map(|n| {
                        let slot = next;
                        next += 1;
                        let lines = n % 13;
                        tree.prepare(NodeId::at(slot, 1), lines, None);
                        (slot, lines)
                    })
                    .collect::<Vec<_>>();
                tree.insert_many(
                    &inserted.iter().map(|&(id, _)| id).collect::<Vec<_>>(),
                    at as u32,
                );
                flat.splice(at..at, inserted);
            } else {
                tree.remove(at as u32, end as u32);
                for (id, _) in flat.drain(at..end) {
                    assert!(!tree.contains(NodeId::at(id, 1)));
                }
            }
            let at = (random >> 12) as usize % flat.len();
            let lines = (random >> 48) as usize;
            flat[at].1 = lines;
            tree.update(flat[at].0, lines);
            assert_eq!(
                tree.validate(),
                flat.iter().map(|&(id, _)| id).collect::<Vec<_>>()
            );
            for at in [0, flat.len() / 2, flat.len() - 1] {
                assert_eq!(tree.rank(flat[at].0), at as u32);
                assert_eq!(
                    tree.prefix(flat[at].0),
                    flat[..at].iter().map(|&(_, n)| n).sum::<usize>()
                );
            }
            assert_eq!(
                tree.sum(tree.root),
                flat.iter().map(|&(_, n)| n).sum::<usize>()
            );
        }
    }

    #[test]
    fn repeated_small_edits_reuse_groups() {
        let mut tree = Sequence::new(1000);
        let mut spine = Vec::new();
        for slot in 0..1000 {
            tree.prepare(NodeId::at(slot, 1), 1, None);
            tree.append(slot, &mut spine);
        }
        tree.finish(spine);
        for generation in 1..=1000 {
            let id = NodeId::at(1000, generation);
            tree.prepare(id, 2, None);
            tree.insert_many(&[1000], 500);
            assert_eq!(tree.prefix(501), 503);
            tree.remove(500, 501);
            assert!(!tree.contains(id));
            assert_eq!(tree.prefix(999), 999);
        }
        assert!(
            tree.groups.len() < 16,
            "small edits must not accumulate group allocations"
        );
        tree.validate();
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn grouped_line_totals_are_not_truncated_to_u32() {
        let mut tree = Sequence::new(2);
        tree.prepare(NodeId::at(0, 1), u32::MAX as usize, None);
        tree.prepare(NodeId::at(1, 1), 10, None);
        tree.insert_many(&[0, 1], 0);
        assert_eq!(tree.sum(tree.root), u32::MAX as usize + 10);
        tree.update(0, u32::MAX as usize + 1);
        assert_eq!(tree.prefix(1), u32::MAX as usize + 1);
        tree.validate();
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn wide_weights_and_child_generations_survive_slot_reuse() {
        let mut tree = Sequence::new(4);
        let child = NodeId::at(2, u32::MAX);
        tree.prepare(NodeId::at(1, 1), 0, Some(child));
        tree.prepare(child, u32::MAX as usize + 10, None);
        tree.prepare(NodeId::at(3, 1), 1, None);
        tree.insert_many(&[1, 2, 3], 0);
        assert_eq!(tree.entries[1].last_child(), Some(child));
        assert_eq!(tree.prefix(3), u32::MAX as usize + 10);
        tree.update(2, u32::MAX as usize);
        assert_eq!(tree.prefix(3), u32::MAX as usize);
        tree.remove(0, 2);
        tree.prepare(NodeId::at(1, 2), 4, None);
        tree.prepare(NodeId::at(2, 1), 0, Some(NodeId::at(1, 2)));
        tree.insert_many(&[2, 1], 0);
        assert!(!tree.contains(child));
        assert_eq!(tree.entries[2].last_child(), Some(NodeId::at(1, 2)));
        assert_eq!(tree.prefix(3), 4);
        let cloned = tree.clone();
        tree.update(1, 7);
        assert_eq!(tree.prefix(3), 7);
        assert_eq!(cloned.prefix(3), 4);
        tree.validate();
    }
}

impl Default for Entry {
    fn default() -> Self {
        Self {
            generation: 0,
            group: NONE,
            value: 0,
        }
    }
}

/// Loaded nodes normally have consecutive arena slots. Keep those runs inline;
/// allocate an explicit order only when an edit makes a group nonconsecutive.
#[derive(Clone, Default)]
struct Slots {
    run: Range<u32>,
    explicit: Vec<u32>,
}

impl Slots {
    fn from_slice(slots: &[u32]) -> Self {
        if slots
            .windows(2)
            .all(|pair| pair[0].checked_add(1) == Some(pair[1]))
            && let (Some(&start), Some(&last)) = (slots.first(), slots.last())
            && let Some(end) = last.checked_add(1)
        {
            Self {
                run: start..end,
                explicit: Vec::new(),
            }
        } else {
            Self {
                run: 0..0,
                explicit: slots.to_vec(),
            }
        }
    }

    fn len(&self) -> usize {
        (self.run.end - self.run.start) as usize + self.explicit.len()
    }

    fn iter(&self) -> impl DoubleEndedIterator<Item = u32> + '_ {
        self.run.clone().chain(self.explicit.iter().copied())
    }

    fn position(&self, slot: u32) -> Option<usize> {
        if self.run.contains(&slot) {
            Some((slot - self.run.start) as usize)
        } else {
            self.explicit.iter().position(|&id| id == slot)
        }
    }

    fn push(&mut self, slot: u32) {
        if self.explicit.is_empty() && slot == self.run.end && slot != u32::MAX {
            self.run.end += 1;
        } else {
            self.materialize();
            self.explicit.push(slot);
        }
    }

    fn materialize(&mut self) {
        if self.explicit.is_empty() {
            self.explicit.reserve(GROUP_SIZE);
            self.explicit.extend(self.run.clone());
            self.run = 0..0;
        }
    }

    fn split_off(&mut self, at: usize) -> Self {
        if self.explicit.is_empty() {
            let middle = self.run.start + at as u32;
            let tail = Self {
                run: middle..self.run.end,
                explicit: Vec::new(),
            };
            self.run.end = middle;
            tail
        } else {
            Self {
                run: 0..0,
                explicit: self.explicit.split_off(at),
            }
        }
    }

    fn extend(&mut self, other: Self) {
        if self.explicit.is_empty() && other.explicit.is_empty() && self.run.end == other.run.start
        {
            self.run.end = other.run.end;
        } else {
            self.materialize();
            self.explicit.extend(other.iter());
        }
    }
}

#[derive(Clone)]
struct Group {
    slots: Slots,
    lines: usize,
    sum: usize,
    size: u32,
    left: u32,
    right: u32,
    parent: u32,
}

#[derive(Clone)]
pub(super) struct Sequence {
    pub entries: Vec<Entry>,
    wide_lines: HashMap<u32, usize>,
    groups: Vec<Group>,
    free: Vec<u32>,
    pub root: u32,
}

impl Sequence {
    pub fn new(slots: usize) -> Self {
        Self {
            // prepare writes each live entry once, instead of zeroing the
            // whole arena and then overwriting it during the loading walk.
            entries: Vec::with_capacity(slots.saturating_add(16)),
            wide_lines: HashMap::new(),
            groups: Vec::with_capacity(slots.div_ceil(GROUP_SIZE)),
            free: Vec::new(),
            root: NONE,
        }
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.entries
            .get(id.index as usize)
            .is_some_and(|e| e.generation == id.generation.get() && e.group != NONE)
    }

    pub fn prepare(&mut self, id: NodeId, lines: usize, last_child: Option<NodeId>) {
        let slot = id.index as usize;
        debug_assert!(last_child.is_none() || lines == 0);
        let value = self.weight(id.index, lines);
        let mut entry = Entry {
            generation: id.generation.get(),
            group: NONE,
            value,
        };
        entry.set_last_child(last_child);
        if slot < self.entries.len() {
            self.entries[slot] = entry;
        } else {
            if slot >= self.entries.capacity() {
                let slack = (self.entries.len() / 16).clamp(16, 4096);
                self.entries
                    .reserve_exact(slot + 1 + slack - self.entries.len());
            }
            self.entries.resize(slot, Entry::default());
            self.entries.push(entry);
        }
    }

    fn weight(&mut self, slot: u32, lines: usize) -> u64 {
        if lines > u32::MAX as usize {
            self.wide_lines.insert(slot, lines);
            u64::from(u32::MAX)
        } else {
            if !self.wide_lines.is_empty() {
                self.wide_lines.remove(&slot);
            }
            lines as u64
        }
    }

    pub fn lines(&self, slot: u32) -> usize {
        let value = self.entries[slot as usize].value;
        if value > u64::from(u32::MAX) {
            0
        } else if value == u64::from(u32::MAX) {
            self.wide_lines
                .get(&slot)
                .copied()
                .unwrap_or(u32::MAX as usize)
        } else {
            value as usize
        }
    }

    fn priority(group: u32) -> u64 {
        // SplitMix64 is a permutation: live groups have distinct priorities.
        let mut value = u64::from(group).wrapping_add(0x9e3779b97f4a7c15);
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
        value ^ (value >> 31)
    }

    fn size(&self, group: u32) -> u32 {
        if group == NONE {
            0
        } else {
            self.groups[group as usize].size
        }
    }

    pub fn sum(&self, group: u32) -> usize {
        if group == NONE {
            0
        } else {
            self.groups[group as usize].sum
        }
    }

    fn parent(&mut self, group: u32, parent: u32) {
        if group != NONE {
            self.groups[group as usize].parent = parent;
        }
    }

    fn pull(&mut self, group: u32) {
        let g = &self.groups[group as usize];
        let size = g.slots.len() as u32 + self.size(g.left) + self.size(g.right);
        let sum = g.lines + self.sum(g.left) + self.sum(g.right);
        let g = &mut self.groups[group as usize];
        g.size = size;
        g.sum = sum;
        #[cfg(test)]
        super::WORK.with(|work| work.set(work.get() + 1));
    }

    fn pull_path(&mut self, mut group: u32) {
        while group != NONE {
            self.pull(group);
            group = self.groups[group as usize].parent;
        }
    }

    fn new_group(&mut self, slots: Slots) -> u32 {
        let id = self.free.pop().unwrap_or(self.groups.len() as u32);
        let lines = slots
            .iter()
            .map(|slot| {
                self.entries[slot as usize].group = id;
                self.lines(slot)
            })
            .sum();
        let group = Group {
            size: slots.len() as u32,
            slots,
            lines,
            sum: lines,
            left: NONE,
            right: NONE,
            parent: NONE,
        };
        if id as usize == self.groups.len() {
            self.groups.push(group);
        } else {
            self.groups[id as usize] = group;
        }
        id
    }

    fn release(&mut self, group: u32) {
        self.groups[group as usize].slots = Slots::default();
        self.free.push(group);
    }

    fn append_group(&mut self, group: u32, spine: &mut Vec<u32>) -> u32 {
        let mut left = NONE;
        while spine
            .last()
            .is_some_and(|&last| Self::priority(last) > Self::priority(group))
        {
            left = spine.pop().unwrap();
            self.pull(left);
        }
        self.groups[group as usize].left = left;
        self.parent(left, group);
        let root = if let Some(&parent) = spine.last() {
            self.groups[parent as usize].right = group;
            self.parent(group, parent);
            spine[0]
        } else {
            group
        };
        spine.push(group);
        root
    }

    /// Only one in GROUP_SIZE loading nodes participates in treap construction.
    /// No document-sized scratch order vector or second initialization pass.
    pub fn append(&mut self, slot: u32, spine: &mut Vec<u32>) {
        if let Some(&group) = spine.last()
            && self.groups[group as usize].slots.len() < GROUP_SIZE
        {
            self.entries[slot as usize].group = group;
            let lines = self.lines(slot);
            let g = &mut self.groups[group as usize];
            g.slots.push(slot);
            g.lines += lines;
        } else {
            let group = self.new_group(Slots::from_slice(&[slot]));
            self.root = self.append_group(group, spine);
        }
    }

    pub fn finish(&mut self, spine: Vec<u32>) {
        for group in spine.into_iter().rev() {
            self.pull(group);
        }
    }

    fn position(&self, slot: u32) -> (u32, usize) {
        let group = self.entries[slot as usize].group;
        let offset = self.groups[group as usize]
            .slots
            .position(slot)
            .expect("indexed slot belongs to its group");
        (group, offset)
    }

    pub fn rank(&self, slot: u32) -> u32 {
        let (mut group, offset) = self.position(slot);
        let mut rank = self.size(self.groups[group as usize].left) + offset as u32;
        loop {
            let parent = self.groups[group as usize].parent;
            if parent == NONE {
                return rank;
            }
            let g = &self.groups[parent as usize];
            if g.right == group {
                rank += self.size(g.left) + g.slots.len() as u32;
            }
            group = parent;
        }
    }

    pub fn prefix(&self, slot: u32) -> usize {
        let (mut group, offset) = self.position(slot);
        let g = &self.groups[group as usize];
        let mut sum = self.sum(g.left)
            + g.slots
                .iter()
                .take(offset)
                .map(|id| self.lines(id))
                .sum::<usize>();
        loop {
            let parent = self.groups[group as usize].parent;
            if parent == NONE {
                return sum;
            }
            let g = &self.groups[parent as usize];
            if g.right == group {
                sum += self.sum(g.left) + g.lines;
            }
            group = parent;
        }
    }

    fn split(&mut self, root: u32, at: u32) -> (u32, u32) {
        if root == NONE {
            return (NONE, NONE);
        }
        let g = &self.groups[root as usize];
        let (left, right) = (g.left, g.right);
        let left_size = self.size(left);
        let end = left_size + g.slots.len() as u32;
        if at < left_size {
            let (a, b) = self.split(left, at);
            self.groups[root as usize].left = NONE;
            self.parent(root, NONE);
            self.pull(root);
            (a, self.merge(b, root))
        } else if at > end {
            let (a, b) = self.split(right, at - end);
            self.groups[root as usize].right = NONE;
            self.parent(root, NONE);
            self.pull(root);
            (self.merge(root, a), b)
        } else if at == left_size {
            self.groups[root as usize].left = NONE;
            self.parent(left, NONE);
            self.parent(root, NONE);
            self.pull(root);
            (left, root)
        } else if at == end {
            self.groups[root as usize].right = NONE;
            self.parent(right, NONE);
            self.parent(root, NONE);
            self.pull(root);
            (root, right)
        } else {
            let tail = self.groups[root as usize]
                .slots
                .split_off((at - left_size) as usize);
            let new = self.new_group(tail);
            let lines = self.groups[new as usize].lines;
            let g = &mut self.groups[root as usize];
            g.lines -= lines;
            g.left = NONE;
            g.right = NONE;
            g.parent = NONE;
            self.pull(root);
            self.parent(left, NONE);
            self.parent(right, NONE);
            (self.merge(left, root), self.merge(new, right))
        }
    }

    fn merge(&mut self, left: u32, right: u32) -> u32 {
        if left == NONE {
            self.parent(right, NONE);
            return right;
        }
        if right == NONE {
            self.parent(left, NONE);
            return left;
        }
        if Self::priority(left) < Self::priority(right) {
            let child = self.merge(self.groups[left as usize].right, right);
            self.groups[left as usize].right = child;
            self.parent(child, left);
            self.parent(left, NONE);
            self.pull(left);
            left
        } else {
            let child = self.merge(left, self.groups[right as usize].left);
            self.groups[right as usize].left = child;
            self.parent(child, right);
            self.parent(right, NONE);
            self.pull(right);
            right
        }
    }

    fn edge(&self, mut group: u32, right: bool) -> u32 {
        loop {
            let g = &self.groups[group as usize];
            let next = if right { g.right } else { g.left };
            if next == NONE {
                return group;
            }
            group = next;
        }
    }

    // Coalesce boundaries so repeated small edits do not leave one group per
    // inserted node. Neighbours of a cut are the only groups that can shrink.
    fn join(&mut self, left: u32, right: u32) -> u32 {
        if left == NONE || right == NONE {
            return self.merge(left, right);
        }
        let a = self.edge(left, true);
        let b = self.edge(right, false);
        let a_len = self.groups[a as usize].slots.len() as u32;
        let b_len = self.groups[b as usize].slots.len() as u32;
        if a_len + b_len > GROUP_SIZE as u32 {
            return self.merge(left, right);
        }
        let (left, a) = self.split(left, self.size(left) - a_len);
        let (b, right) = self.split(right, b_len);
        let tail = std::mem::take(&mut self.groups[b as usize].slots);
        for slot in tail.iter() {
            self.entries[slot as usize].group = a;
        }
        let lines = self.groups[b as usize].lines;
        let g = &mut self.groups[a as usize];
        g.slots.extend(tail);
        g.lines += lines;
        self.pull(a);
        self.release(b);
        let left = self.merge(left, a);
        self.merge(left, right)
    }

    /// Build an inserted run once, then splice its groups into the sequence.
    pub fn insert_many(&mut self, slots: &[u32], at: u32) {
        if slots.is_empty() {
            return;
        }
        let (left, right) = self.split(self.root, at);
        let mut spine = Vec::new();
        let mut middle = NONE;
        for chunk in slots.chunks(GROUP_SIZE) {
            let group = self.new_group(Slots::from_slice(chunk));
            middle = self.append_group(group, &mut spine);
        }
        self.finish(spine);
        let left = self.join(left, middle);
        self.root = self.join(left, right);
    }

    pub fn remove(&mut self, start: u32, end: u32) {
        if start == end {
            return;
        }
        let (left, rest) = self.split(self.root, start);
        let (removed, right) = self.split(rest, end - start);
        let mut stack = vec![removed];
        while let Some(group) = stack.pop() {
            if group == NONE {
                continue;
            }
            let g = &self.groups[group as usize];
            stack.extend([g.left, g.right]);
            for slot in g.slots.iter() {
                // Retain generations, child links and weights for moved subtrees.
                self.entries[slot as usize].group = NONE;
            }
            self.release(group);
            #[cfg(test)]
            super::WORK.with(|work| work.set(work.get() + 1));
        }
        self.root = self.join(left, right);
    }

    pub fn update(&mut self, slot: u32, lines: usize) {
        let old = self.lines(slot);
        if old == lines {
            return;
        }
        let value = self.weight(slot, lines);
        let e = &mut self.entries[slot as usize];
        debug_assert!(e.last_child().is_none());
        e.value = value;
        let group = e.group;
        let g = &mut self.groups[group as usize];
        g.lines = g.lines - old + lines;
        self.pull_path(group);
    }

    #[cfg(test)]
    pub fn validate(&self) -> Vec<u32> {
        fn walk(tree: &Sequence, root: u32, parent: u32, out: &mut Vec<u32>) -> (u32, usize) {
            if root == NONE {
                return (0, 0);
            }
            let g = &tree.groups[root as usize];
            assert_eq!(g.parent, parent);
            assert!(g.slots.len() > 0 && g.slots.len() <= GROUP_SIZE);
            if parent != NONE {
                assert!(Sequence::priority(parent) < Sequence::priority(root));
            }
            let (ls, lw) = walk(tree, g.left, root, out);
            let mut lines = 0;
            for slot in g.slots.iter() {
                assert_eq!(tree.entries[slot as usize].group, root);
                lines += tree.lines(slot);
                out.push(slot);
            }
            let (rs, rw) = walk(tree, g.right, root, out);
            assert_eq!(g.lines, lines);
            assert_eq!(g.size, g.slots.len() as u32 + ls + rs);
            assert_eq!(g.sum, lines + lw + rw);
            (g.size, g.sum)
        }
        let mut out = Vec::new();
        walk(self, self.root, NONE, &mut out);
        out
    }
}
