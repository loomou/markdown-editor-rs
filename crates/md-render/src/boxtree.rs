use crate::snapshot::AtomSpan;
use md_core::Px;
use md_core::block::BlockId;
use md_layout::box_tree::{BoxChildren, BoxOwner, BoxTree, LayoutBoxId};
use std::collections::{BTreeMap, BTreeSet};

pub fn inline_offset(tree: &BoxTree, id: LayoutBoxId, content_inset: Px) -> Px {
    let mut x = content_inset;
    let chain = tree.ancestor_chain(id);
    for anc in &chain[..chain.len().saturating_sub(1)] {
        let s = tree.style(*anc);
        x += s.border.left + s.padding.left;
    }
    x
}

pub fn block_id_of(id: LayoutBoxId) -> Option<BlockId> {
    md_layout::hot_path::add_adapter_to_block();
    match id.owner {
        BoxOwner::Block(b) => Some(b),
        BoxOwner::DocStart => None,
    }
}

pub(crate) fn for_each_visible_text_box(
    tree: &BoxTree,
    spans: &BTreeMap<LayoutBoxId, AtomSpan>,
    mut visit: impl FnMut(LayoutBoxId),
) {
    let mut seen = BTreeSet::new();
    for id in spans.keys() {
        let Some(node) = tree.nodes().get(id) else {
            continue;
        };
        match node.children() {
            BoxChildren::Island(cells) => {
                for cell in cells {
                    if seen.insert(*cell) {
                        visit(*cell);
                    }
                }
            }
            BoxChildren::None
                if node.kind().is_text_leaf() && id.is_caret_role() && seen.insert(*id) =>
            {
                visit(*id);
            }
            _ => {}
        }
    }
}
