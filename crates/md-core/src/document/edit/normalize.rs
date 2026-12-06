use super::super::Document;
use super::super::arena::NodeId;
use super::super::change::DocChange;
use super::Caret;
use crate::block::{BlockId, BlockKind, NodeExtra};
use crate::document::write::needs_blank_between;

const COVERED_WRAPPER_ROUNDS: usize = 8;

#[cfg(test)]
#[path = "tests/normalize_range.rs"]
mod range_tests;

pub(crate) fn tombstone(doc: &mut Document, id: NodeId) {
    doc.arena.detach(id);
    doc.arena.tombstone(id);
}

pub(crate) fn prune_empty_up(doc: &mut Document, start: NodeId, changes: &mut Vec<DocChange>) {
    let mut cur = Some(start);
    while let Some(id) = cur {
        let Some(node) = doc.arena.get(id) else {
            return;
        };
        let parent = node.parent;
        let prev = node.prev_sibling;
        let empty = matches!(node.kind, BlockKind::List | BlockKind::ListItem)
            && node.first_child.is_none();
        if !empty {
            return;
        }
        tombstone(doc, id);
        if let Some(p) = parent {
            changes.push(DocChange::TreeSpliced {
                parent: p,
                before: prev,
                removed: vec![id],
                inserted: Vec::new(),
            });
            doc.bump_structure(p);
        }
        cur = parent;
    }
}

pub(crate) fn sync_loose_up(doc: &mut Document, start: NodeId, changes: &mut Vec<DocChange>) {
    sync_loose_up_inner(doc, start, changes, None);
}

pub(crate) fn drop_covered_empty_wrappers(
    doc: &mut Document,
    span: &[BlockId],
    from_start: bool,
    caret: Caret,
    changes: &mut Vec<DocChange>,
) -> Caret {
    let span_set: std::collections::HashSet<BlockId> = span.iter().copied().collect();
    let mut caret = caret;
    let mut candidates: Vec<NodeId> = Vec::new();
    for &block in span {
        let Some(mut id) = doc.live_id(block) else {
            continue;
        };
        while let Some(node) = doc.arena.get(id) {
            if is_emptiable_wrapper(node.kind) && !candidates.contains(&id) {
                candidates.push(id);
            }
            let Some(parent) = node.parent else {
                break;
            };
            id = parent;
        }
    }
    candidates.sort_by_key(|&id| std::cmp::Reverse(wrapper_depth(doc, id)));
    for wrapper in candidates {
        caret = drop_covered_wrapper(doc, wrapper, &span_set, caret, changes);
    }
    let mut handled: Vec<NodeId> = Vec::new();
    let mut rounds = 0;
    while rounds < COVERED_WRAPPER_ROUNDS {
        let Some(mut fresh) = empty_wrappers_in_span(doc, span, from_start, &handled) else {
            break;
        };
        if fresh.is_empty() {
            break;
        }
        fresh.sort_by_key(|&id| std::cmp::Reverse(wrapper_depth(doc, id)));
        for wrapper in fresh {
            handled.push(wrapper);
            caret = drop_covered_wrapper(doc, wrapper, &span_set, caret, changes);
        }
        rounds += 1;
    }
    caret
}

fn is_emptiable_wrapper(kind: BlockKind) -> bool {
    matches!(kind, BlockKind::BlockQuote | BlockKind::FootnoteDefinition)
}

fn empty_wrappers_in_span(
    doc: &Document,
    span: &[BlockId],
    from_start: bool,
    handled: &[NodeId],
) -> Option<Vec<NodeId>> {
    let first = *span.first()?;
    let last = *span.last()?;
    if !super::span::in_tree(doc, first) || !super::span::in_tree(doc, last) {
        return None;
    }
    let first = doc.live_id(first)?;
    let last = doc.live_id(last)?;
    if !doc.arena.get(first)?.kind.is_text_leaf() || !doc.arena.get(last)?.kind.is_text_leaf() {
        return None;
    }
    // Keep the existing prefix cleanup when deletion starts at offset zero.
    // Otherwise only nodes between the selected leaves can be covered.
    let start = if from_start { doc.root } else { first };
    let mut fresh = Vec::new();
    for id in doc.preorder_range(start, None) {
        if id == last {
            return Some(fresh);
        }
        let Some(node) = doc.arena.get(id) else {
            continue;
        };
        if is_emptiable_wrapper(node.kind)
            && node.first_child.is_none()
            && node.parent.is_some()
            && !handled.contains(&id)
        {
            fresh.push(id);
        }
    }
    None
}

fn drop_covered_wrapper(
    doc: &mut Document,
    wrapper: NodeId,
    span_set: &std::collections::HashSet<BlockId>,
    caret: Caret,
    changes: &mut Vec<DocChange>,
) -> Caret {
    if doc.arena.get(wrapper).is_none() {
        return caret;
    }
    let covered = doc
        .preorder_range(wrapper, doc.preorder_after(wrapper))
        .all(|id| {
            doc.arena
                .get(id)
                .is_none_or(|node| !node.kind.is_text_leaf() || span_set.contains(&id.index))
        });
    if !covered {
        return caret;
    }
    drop_emptied_wrapper(doc, wrapper, caret, changes)
}

fn wrapper_depth(doc: &Document, id: NodeId) -> usize {
    let mut depth = 0;
    let mut walk = doc.arena.get(id).and_then(|n| n.parent);
    while let Some(p) = walk {
        if doc
            .arena
            .get(p)
            .is_some_and(|n| is_emptiable_wrapper(n.kind))
        {
            depth += 1;
        }
        walk = doc.arena.get(p).and_then(|n| n.parent);
    }
    depth
}

fn under_node(doc: &Document, mut id: NodeId, root: NodeId) -> bool {
    loop {
        if id == root {
            return true;
        }
        match doc.arena.get(id).and_then(|n| n.parent) {
            Some(p) => id = p,
            None => return false,
        }
    }
}

fn drop_emptied_wrapper(
    doc: &mut Document,
    wrapper: NodeId,
    caret: Caret,
    changes: &mut Vec<DocChange>,
) -> Caret {
    let Some(host) = doc.arena.get(wrapper).and_then(|n| n.parent) else {
        return caret;
    };
    let wrapper_prev = doc.arena.get(wrapper).and_then(|n| n.prev_sibling);
    if let Some(id) = doc.live_id(caret.block)
        && under_node(doc, id, wrapper)
        && doc.arena.get(id).is_some_and(|n| n.kind.is_text_leaf())
    {
        let leaf_parent = doc
            .arena
            .get(id)
            .and_then(|n| n.parent)
            .expect("a node under a wrapper always has a parent");
        let leaf_prev = doc.arena.get(id).and_then(|n| n.prev_sibling);
        doc.arena.detach(id);
        doc.arena.insert_after(host, Some(wrapper), id);
        doc.bump_structure(host);
        changes.push(DocChange::TreeSpliced {
            parent: leaf_parent,
            before: leaf_prev,
            removed: vec![id],
            inserted: Vec::new(),
        });
        changes.push(DocChange::TreeSpliced {
            parent: host,
            before: Some(wrapper),
            removed: Vec::new(),
            inserted: vec![id],
        });
    }
    let mut stack = vec![wrapper];
    while let Some(id) = stack.pop() {
        doc.arena.snapshot(id);
        stack.extend(doc.arena.children(id));
    }
    doc.arena.detach(wrapper);
    let mut stack = vec![(wrapper, false)];
    while let Some((id, visited)) = stack.pop() {
        if visited {
            doc.arena.tombstone(id);
            continue;
        }
        let children: Vec<NodeId> = doc.arena.children(id).collect();
        stack.push((id, true));
        stack.extend(children.into_iter().rev().map(|c| (c, false)));
    }
    doc.bump_structure(host);
    changes.push(DocChange::TreeSpliced {
        parent: host,
        before: wrapper_prev,
        removed: vec![wrapper],
        inserted: Vec::new(),
    });
    if doc.arena.get(host).is_some() {
        prune_empty_up(doc, host, changes);
        if doc.arena.get(host).is_some() {
            sync_loose_up(doc, host, changes);
        }
    }
    caret
}

pub(crate) fn sync_loose_after_join(
    doc: &mut Document,
    start: NodeId,
    joined_list: NodeId,
    changes: &mut Vec<DocChange>,
) {
    sync_loose_up_inner(doc, start, changes, Some(joined_list));
}

fn sync_loose_up_inner(
    doc: &mut Document,
    start: NodeId,
    changes: &mut Vec<DocChange>,
    clear_source_loose: Option<NodeId>,
) {
    let mut cur = Some(start);
    while let Some(id) = cur {
        let Some(node) = doc.arena.get(id) else {
            return;
        };
        let parent = node.parent;
        if node.kind == BlockKind::List {
            sync_loose(doc, id, changes, clear_source_loose == Some(id));
        }
        cur = parent;
    }
}

fn sync_loose(
    doc: &mut Document,
    list: NodeId,
    changes: &mut Vec<DocChange>,
    clear_source_loose: bool,
) {
    let extra = doc.extra(list);
    let structural_loose = doc.arena.children(list).any(|item| {
        let mut previous: Option<NodeId> = None;
        doc.arena.children(item).any(|child| {
            let needs = previous.is_some_and(|prev| needs_blank_between(doc, prev, child));
            previous = Some(child);
            needs
        })
    });
    let source_loose = extra.list_source_loose() && !clear_source_loose;
    let want = source_loose || structural_loose;
    if extra.list_loose() == want && extra.list_source_loose() == source_loose {
        return;
    }
    let old_extra = extra;
    doc.set_extra(
        list,
        NodeExtra::List {
            start: extra.ordered_start(),
            marker: extra.list_marker(),
            loose: want,
            source_loose,
        },
    );
    changes.push(doc.attrs_change(list, BlockKind::List, old_extra));
}

impl Document {
    pub(crate) fn ensure_trailing_blank(&mut self) {
        let root = self.root;
        let last = self.arena.get(root).and_then(|n| n.last_child);
        if last.is_some_and(|id| is_blank_paragraph(self, id)) {
            return;
        }
        // Appending the editor's empty filler preserves all loaded text/resource data.
        let initial_load = self.take_initial_load();
        let before_rev = self.revision();
        let para = self.alloc_leaf(BlockKind::Paragraph);
        self.arena.append_child(root, para);
        self.trailing_blank_filler = Some(para);
        self.bump_structure(root);
        let _ = self.commit(
            before_rev,
            vec![DocChange::TreeSpliced {
                parent: root,
                before: last,
                removed: Vec::new(),
                inserted: vec![para],
            }],
        );
        if let Some(mut initial) = initial_load {
            if let Some(counts) = initial.counts.as_mut() {
                counts.record(para, "");
            }
            self.restore_initial_load(initial);
        }
    }

    pub(crate) fn ensure_trailing_blank_at(&mut self, caret: Caret) -> Caret {
        ensure_trailing_blank_paragraph(self, caret)
    }

    pub(crate) fn clamp_live_caret(&self, caret: Caret) -> Caret {
        if let Some(id) = self.live_id(caret.block) {
            let text = self.caret_text(id);
            let offset = crate::document::floor_char_boundary(text, caret.offset.min(text.len()));
            return Caret {
                block: caret.block,
                offset,
            };
        }
        match self.first_text_leaf() {
            Some(block) => Caret { block, offset: 0 },
            None => caret,
        }
    }
}

pub(crate) fn is_blank_paragraph(doc: &Document, id: NodeId) -> bool {
    doc.arena
        .get(id)
        .is_some_and(|n| n.kind == BlockKind::Paragraph)
        && matches!(doc.extra(id), NodeExtra::None)
        && doc.display(id).is_empty()
        && doc.leaf_source(id).trim().is_empty()
}

pub(crate) fn ensure_trailing_blank_paragraph(doc: &mut Document, caret: Caret) -> Caret {
    let root = doc.root;
    let before_rev = doc.revision();
    let mut changes = Vec::new();
    loop {
        let last = doc.arena.get(root).and_then(|n| n.last_child);
        let prev = last.and_then(|id| doc.arena.get(id).and_then(|n| n.prev_sibling));
        let redundant = prev.is_some_and(|id| caret.block == id.index)
            && last.is_some_and(|id| is_blank_paragraph(doc, id))
            && prev.is_some_and(|id| is_blank_paragraph(doc, id));
        if !redundant {
            break;
        }
        let id = last.expect("last");
        let before = prev.expect("prev");
        tombstone(doc, id);
        doc.bump_structure(root);
        changes.push(DocChange::TreeSpliced {
            parent: root,
            before: Some(before),
            removed: vec![id],
            inserted: Vec::new(),
        });
    }
    let last = doc.arena.get(root).and_then(|n| n.last_child);
    if !last.is_some_and(|id| is_blank_paragraph(doc, id)) {
        let para = doc.alloc_leaf(BlockKind::Paragraph);
        doc.arena.append_child(root, para);
        doc.trailing_blank_filler = Some(para);
        doc.bump_structure(root);
        changes.push(DocChange::TreeSpliced {
            parent: root,
            before: last,
            removed: Vec::new(),
            inserted: vec![para],
        });
    }
    if !changes.is_empty() {
        let _ = doc.commit(before_rev, changes);
    }
    caret
}
