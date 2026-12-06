use crate::box_tree::LayoutBoxId;
use md_core::Px;
use std::collections::{BTreeMap, HashMap};

mod chunks;
mod collapse;
mod deferred;
mod expand;
mod fenwick;
mod flatten;
mod gap;
mod height;
mod item;
mod query;
mod retheme;
mod splice;
mod tree_walk;
mod window;

#[cfg(test)]
mod tests;

use chunks::Chunked;
pub use collapse::COLLAPSE_QUOTA;
use fenwick::Fenwick;
pub use item::{FlowItem, FlowItemId, FlowItemKind};
pub use window::{ContainerSpan, FlowWindow, FlowWindowEntry};

pub struct FlowSpine {
    items: Chunked,
    fenwick: Fenwick,
    content_of: BTreeMap<LayoutBoxId, FlowItemId>,
    open_of: BTreeMap<LayoutBoxId, FlowItemId>,
    close_of: BTreeMap<LayoutBoxId, FlowItemId>,
    collapsed_of: BTreeMap<LayoutBoxId, FlowItemId>,
    deferred_ranges: HashMap<LayoutBoxId, deferred::DeferredRange>,
    deferred_range_of: Vec<u32>,
    estimated_count: u32,
    content_count: u32,
    exact_content_in_epoch: u32,
    noncontent_estimated: u32,
    layout_epoch: u64,
    next_index: u32,
    free_ids: Vec<FlowItemId>,
    viewport_width: Px,
}
