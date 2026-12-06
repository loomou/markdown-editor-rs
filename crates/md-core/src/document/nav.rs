use super::{Caret, Document, NodeId, Sel};
use crate::block::{BlockId, BlockKind};
use std::cmp::Ordering;

impl Document {
    pub(crate) fn preorder_next(&self, id: NodeId) -> Option<NodeId> {
        let node = self.arena.get(id)?;
        if let Some(first) = node.first_child {
            return Some(first);
        }
        self.preorder_after(id)
    }

    pub(crate) fn preorder_after(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = id;
        loop {
            if cur == self.root {
                return None;
            }
            let n = self.arena.get(cur)?;
            if let Some(next) = n.next_sibling {
                return Some(next);
            }
            cur = n.parent?;
        }
    }

    /// Walk an immutable range without first collecting the entire document.
    /// `end` is excluded; `None` continues to the end of the tree.
    pub(crate) fn preorder_range(
        &self,
        start: NodeId,
        end: Option<NodeId>,
    ) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(start), |&id| self.preorder_next(id))
            .take_while(move |&id| Some(id) != end)
    }

    pub(crate) fn preorder_prev(&self, id: NodeId) -> Option<NodeId> {
        if id == self.root {
            return None;
        }
        let node = self.arena.get(id)?;
        if let Some(prev) = node.prev_sibling {
            let mut cur = prev;
            while let Some(last) = self.arena.get(cur).and_then(|n| n.last_child) {
                cur = last;
            }
            return Some(cur);
        }
        node.parent
    }

    pub(crate) fn next_text_leaf(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = id;
        loop {
            cur = self.preorder_next(cur)?;
            if self.arena.get(cur)?.kind.is_text_leaf() {
                return Some(cur);
            }
        }
    }

    pub(crate) fn prev_text_leaf(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = id;
        loop {
            cur = self.preorder_prev(cur)?;
            if self.arena.get(cur)?.kind.is_text_leaf() {
                return Some(cur);
            }
        }
    }

    pub fn first_text_leaf(&self) -> Option<BlockId> {
        if self.arena.get(self.root)?.kind.is_text_leaf() {
            return Some(self.root.index);
        }
        self.next_text_leaf(self.root).map(|id| id.index)
    }

    pub fn whole_document_sel(&self) -> Option<Sel> {
        let first = self.first_text_leaf()?;
        let mut last = self.root;
        while let Some(child) = self.arena.get(last)?.last_child {
            last = child;
        }
        if !self.arena.get(last)?.kind.is_text_leaf() {
            last = self.prev_text_leaf(last)?;
        }
        let trailing_blank = first != last.index
            && self.arena.get(last)?.kind == BlockKind::Paragraph
            && self.caret_text(last).is_empty();
        if trailing_blank {
            let previous = self.prev_text_leaf(last)?;
            let sel = self.sel_over_endpoints(first, previous.index);
            if sel.anchor != sel.head {
                return Some(sel);
            }
        }
        Some(self.sel_over_endpoints(first, last.index))
    }

    fn sel_over_endpoints(&self, first: BlockId, last: BlockId) -> Sel {
        let mut anchor = self
            .textless_block_before(self.live_id(first).expect("live first"))
            .unwrap_or(first);
        let head = self
            .textless_block_after(self.live_id(last).expect("live last"))
            .unwrap_or(last);
        let head_offset = self
            .live_id(head)
            .map(|id| self.caret_text(id).len())
            .unwrap_or(0);
        if anchor == head {
            anchor = self
                .outermost_wrapper(self.live_id(head).expect("live head"))
                .unwrap_or(anchor);
        }
        Sel {
            anchor: Caret {
                block: anchor,
                offset: 0,
            },
            head: Caret {
                block: head,
                offset: head_offset,
            },
        }
    }

    fn outermost_wrapper(&self, id: NodeId) -> Option<BlockId> {
        let mut out = None;
        let mut cur = self.arena.get(id).and_then(|node| node.parent);
        while let Some(parent) = cur {
            if parent == self.root {
                break;
            }
            out = Some(parent.index);
            cur = self.arena.get(parent).and_then(|node| node.parent);
        }
        out
    }

    fn textless_block_before(&self, stop: NodeId) -> Option<BlockId> {
        let mut cur = self.root;
        while let Some(next) = self.preorder_next(cur) {
            if next == stop {
                return None;
            }
            if !self.subtree_has_text_leaf(next) {
                return Some(next.index);
            }
            cur = next;
        }
        None
    }

    fn textless_block_after(&self, start: NodeId) -> Option<BlockId> {
        let mut cur = self.preorder_next(start);
        while let Some(next) = cur {
            if !self.subtree_has_text_leaf(next) {
                return Some(next.index);
            }
            cur = self.preorder_next(next);
        }
        None
    }

    pub(crate) fn subtree_has_text_leaf(&self, id: NodeId) -> bool {
        let mut current = id;
        loop {
            let Some(node) = self.arena.get(current) else {
                return false;
            };
            if node.kind.is_text_leaf() {
                return true;
            }
            if let Some(child) = node.first_child {
                current = child;
                continue;
            }
            loop {
                if current == id {
                    return false;
                }
                let Some(node) = self.arena.get(current) else {
                    return false;
                };
                if let Some(next) = node.next_sibling {
                    current = next;
                    break;
                }
                let Some(parent) = node.parent else {
                    return false;
                };
                current = parent;
            }
        }
    }

    pub fn nth_text_leaf_from(&self, from: BlockId, delta: i32) -> Option<BlockId> {
        let mut cur = self.live_id(from)?;
        for _ in 0..delta.unsigned_abs() {
            cur = if delta < 0 {
                self.prev_text_leaf(cur)?
            } else {
                self.next_text_leaf(cur)?
            };
        }
        if !self.arena.get(cur)?.kind.is_text_leaf() {
            return None;
        }
        Some(cur.index)
    }

    pub fn cmp_reading_order(&self, a: BlockId, b: BlockId) -> Ordering {
        let (Some(a_id), Some(b_id)) = (self.live_id(a), self.live_id(b)) else {
            return a.cmp(&b);
        };
        if a_id == b_id {
            return Ordering::Equal;
        }
        if let Some(ord) = self.order_compare(a_id, b_id) {
            return ord;
        }
        let chain = |from: NodeId| {
            let mut out = Vec::new();
            let mut cur = Some(from);
            while let Some(id) = cur {
                out.push(id);
                cur = self.arena.get(id).and_then(|n| n.parent);
            }
            out
        };
        let a_chain = chain(a_id);
        let b_chain = chain(b_id);
        let (mut i, mut j) = (a_chain.len(), b_chain.len());
        while i > 0 && j > 0 && a_chain[i - 1] == b_chain[j - 1] {
            i -= 1;
            j -= 1;
        }
        if i == 0 {
            return Ordering::Less;
        }
        if j == 0 {
            return Ordering::Greater;
        }
        let (fa, fb) = (a_chain[i - 1], b_chain[j - 1]);
        let mut cur = fa;
        while let Some(next) = self.arena.get(cur).and_then(|n| n.next_sibling) {
            if next == fb {
                return Ordering::Less;
            }
            cur = next;
        }
        Ordering::Greater
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    #[test]
    fn endpoint_selection_matches_the_original_leaf_list_semantics() {
        use crate::document::{Caret, Sel};
        fn old_selection(doc: &Document) -> Option<Sel> {
            let leaves = doc.text_leaves();
            let select = |leaves: &[u32]| {
                let first = *leaves.first()?;
                let last = *leaves.last()?;
                let mut anchor = doc
                    .textless_block_before(doc.live_id(first)?)
                    .unwrap_or(first);
                let head = doc.textless_block_after(doc.live_id(last)?).unwrap_or(last);
                let offset = doc.caret_text(doc.live_id(head)?).len();
                if anchor == head {
                    anchor = doc.outermost_wrapper(doc.live_id(head)?).unwrap_or(anchor);
                }
                Some(Sel {
                    anchor: Caret {
                        block: anchor,
                        offset: 0,
                    },
                    head: Caret {
                        block: head,
                        offset,
                    },
                })
            };
            if leaves.len() > 1
                && doc.kind(*leaves.last()?) == Some(BlockKind::Paragraph)
                && doc.caret_text(doc.live_id(*leaves.last()?)?).is_empty()
                && let Some(sel) = select(&leaves[..leaves.len() - 1])
                && sel.anchor != sel.head
            {
                return Some(sel);
            }
            select(&leaves)
        }
        let mut cases: Vec<String> = vec![
            "# heading\n\n```\ncode\n```\n".into(),
            "![alt](x.png)\n\ntext[^1]\n\n[^1]: note\n".into(),
        ];
        for before in ["", "---\n\n", ">\n\n", "-\n\n"] {
            for body in [
                "",
                "a\n\n",
                "> text\n\n",
                "- a\n  - b\n\n",
                "|a|\n|-|\n|b|\n\n",
            ] {
                for after in ["", "---\n\n", ">\n\n", "\n\n\n"] {
                    cases.push(format!("{before}{body}{after}"));
                }
            }
        }
        for source in cases {
            let mut doc =
                crate::document::load_markdown(&source, crate::document::editor_options());
            assert_eq!(doc.whole_document_sel(), old_selection(&doc), "{source:?}");
            doc.ensure_trailing_blank();
            assert_eq!(
                doc.whole_document_sel(),
                old_selection(&doc),
                "with filler: {source:?}"
            );
        }
    }
}
