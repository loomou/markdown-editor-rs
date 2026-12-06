use super::theme::LayoutTheme;
use crate::box_tree::{BoxStore, BoxStyleStore, LayoutBoxId, TypeSlot};
use crate::style::BoxLayoutStyle;
use md_core::block::{BlockKind, NodeExtra};
use md_core::document::Document;
use md_core::document::NodeId;

pub(super) fn apply_list_metrics(
    doc: &Document,
    id: NodeId,
    box_id: LayoutBoxId,
    theme: &LayoutTheme,
    nodes: &mut BoxStore,
    styles: &mut BoxStyleStore,
) {
    let extra = doc.extra(id);
    let kids: Vec<NodeId> = doc.arena.children(id).collect();
    let n = kids.len() as u64;
    let has_task = kids.iter().any(|c| doc.extra(*c).task_checked().is_some());
    let mut pad = theme.list_gutter_min;
    if let Some(start) = extra.ordered_start() {
        let last = start.saturating_add(n.saturating_sub(1));
        let digits = (last.max(1).ilog10() + 1) as md_core::Px;
        pad = pad.max(digits * theme.list_digit_width + theme.list_marker_gap);
    }
    if has_task {
        pad += theme.list_task_extra;
    }
    let gap = if extra.list_loose() {
        theme.list_loose_gap
    } else {
        theme.list_tight_gap
    };
    let Some(current_style_id) = nodes.get(&box_id).map(|node| node.style_id) else {
        return;
    };
    let original = *styles.get(current_style_id);
    let mut style = original;
    style.padding.left = pad;
    style.gap = gap;
    if let Some(top) = nested_list_margin_top(theme, doc, id) {
        style.margin.top = top;
        if theme.list_nested_indent > 0.0 {
            style.padding.left = theme.list_nested_indent.max(pad);
        }
    }
    let style_id = if style == original {
        current_style_id
    } else {
        styles.intern(style)
    };
    if let Some(node) = nodes.get_mut(&box_id) {
        node.style_id = style_id;
        node.extra = extra;
    }
}

fn is_list_item_lead(doc: &Document, id: NodeId) -> bool {
    is_kind_lead(doc, id, BlockKind::ListItem)
}

pub(super) fn nested_list_margin_top(
    theme: &LayoutTheme,
    doc: &Document,
    id: NodeId,
) -> Option<md_core::Px> {
    let item = doc.arena.get(id).and_then(|n| n.parent).filter(|p| {
        doc.arena
            .get(*p)
            .is_some_and(|pn| pn.kind == BlockKind::ListItem)
    })?;
    let on_the_item_line = doc
        .arena
        .get(item)
        .is_some_and(|pn| pn.first_child == Some(id));
    Some(if on_the_item_line {
        0.0
    } else {
        theme.list_nested_top
    })
}

fn is_kind_lead(doc: &Document, id: NodeId, parent_kind: BlockKind) -> bool {
    doc.arena.get(id).is_some_and(|n| {
        n.parent.is_some_and(|p| {
            doc.arena
                .get(p)
                .is_some_and(|pn| pn.kind == parent_kind && pn.first_child == Some(id))
        })
    })
}

fn has_checked_task_ancestor(doc: &Document, id: NodeId) -> bool {
    let mut cur = doc.arena.get(id).and_then(|n| n.parent);
    while let Some(p) = cur {
        let Some(n) = doc.arena.get(p) else {
            break;
        };
        if n.kind == BlockKind::ListItem && doc.extra(p).task_checked() == Some(true) {
            return true;
        }
        cur = n.parent;
    }
    false
}

fn has_ancestor_kind(doc: &Document, id: NodeId, kind: BlockKind) -> bool {
    let mut cur = doc.arena.get(id).and_then(|n| n.parent);
    while let Some(p) = cur {
        let Some(n) = doc.arena.get(p) else {
            break;
        };
        if n.kind == kind {
            return true;
        }
        cur = n.parent;
    }
    false
}

fn prev_is_heading(doc: &Document, id: NodeId, level: u8) -> bool {
    doc.arena.get(id).is_some_and(|n| {
        n.prev_sibling.is_some_and(|p| {
            doc.arena
                .get(p)
                .is_some_and(|pn| pn.kind == BlockKind::Heading(level))
        })
    })
}

fn is_prose(kind: BlockKind) -> bool {
    matches!(kind, BlockKind::Paragraph | BlockKind::Heading(_))
}

fn wrapper_lead_top(theme: &LayoutTheme, doc: &Document, id: NodeId) -> Option<md_core::Px> {
    if is_kind_lead(doc, id, BlockKind::BlockQuote) {
        return Some(theme.quote_paragraph_top);
    }
    if is_kind_lead(doc, id, BlockKind::FootnoteDefinition) {
        return Some(theme.footnote_item_top);
    }
    None
}

pub(super) fn flow_top_margin(
    theme: &LayoutTheme,
    doc: &Document,
    id: NodeId,
    kind: BlockKind,
) -> md_core::Px {
    let base = if matches!(kind, BlockKind::Heading(_) | BlockKind::Table) {
        theme.style_for(BlockKind::Paragraph).margin.top
    } else {
        theme.style_for(kind).margin.top
    };
    if theme.doc_lead_zero && is_kind_lead(doc, id, BlockKind::DocRoot) {
        return 0.0;
    }
    if is_list_item_lead(doc, id) {
        if kind == BlockKind::List {
            return base;
        }
        if theme.list_item_lead_zero {
            return 0.0;
        }
    }
    if (is_prose(kind) || kind == BlockKind::BlockQuote)
        && has_ancestor_kind(doc, id, BlockKind::BlockQuote)
    {
        return theme.quote_paragraph_top;
    }
    if is_prose(kind) && prev_is_heading(doc, id, 1) {
        return theme.paragraph_lead_top;
    }
    if is_prose(kind) && has_ancestor_kind(doc, id, BlockKind::FootnoteDefinition) {
        return theme.footnote_item_top;
    }
    if let Some(top) = wrapper_lead_top(theme, doc, id) {
        return top;
    }
    base
}

pub(super) fn apply_quote_alert_lead(
    theme: &LayoutTheme,
    kind: BlockKind,
    extra: NodeExtra,
    style: &mut BoxLayoutStyle,
) {
    if kind != BlockKind::BlockQuote {
        return;
    }
    style.padding.top = if extra.quote_alert().is_some() {
        theme.quote_alert_lead
    } else {
        theme.style_for(kind).padding.top
    };
}

pub(super) fn type_slot_for(
    theme: &LayoutTheme,
    doc: &Document,
    id: NodeId,
    kind: BlockKind,
    extra: NodeExtra,
) -> TypeSlot {
    if extra.table_header() {
        return TypeSlot::TableHeader;
    }
    if has_checked_task_ancestor(doc, id) {
        return TypeSlot::TaskDone;
    }
    if kind == BlockKind::FootnoteDefinition
        || (kind == BlockKind::Paragraph
            && has_ancestor_kind(doc, id, BlockKind::FootnoteDefinition))
    {
        return TypeSlot::Footnote;
    }
    if kind == BlockKind::Paragraph && has_ancestor_kind(doc, id, BlockKind::BlockQuote) {
        return theme.quote_paragraph_slot;
    }
    TypeSlot::FromKind
}

/// Capture theme-independent margin inputs for an immutable deferred recipe.
pub(super) fn estimate_margin(
    doc: &Document,
    id: NodeId,
    kind: BlockKind,
) -> crate::box_tree::EstimateMargin {
    use crate::box_tree::{EstimateMargin, MarginValue};
    let node = doc.arena.get(id).expect("live estimate node");
    let parent = node.parent.and_then(|id| doc.arena.get(id));
    let first = parent.is_some_and(|parent| parent.first_child == Some(id));
    let parent_kind = parent.map(|parent| parent.kind);
    if kind == BlockKind::List && parent_kind == Some(BlockKind::ListItem) {
        return EstimateMargin {
            doc_lead: false,
            item_lead: false,
            value: if first {
                MarginValue::Zero
            } else {
                MarginValue::NestedList
            },
        };
    }
    // Resolve both ancestor policies in one walk. Keep the direct parent and
    // first-child result for the remaining policies instead of looking them
    // up separately for each margin flag.
    let prose = is_prose(kind);
    let mut quote = false;
    let mut footnote = false;
    if prose || kind == BlockKind::BlockQuote {
        let mut ancestor = parent;
        while let Some(node) = ancestor {
            if node.kind == BlockKind::BlockQuote {
                quote = true;
                break;
            }
            footnote |= node.kind == BlockKind::FootnoteDefinition;
            ancestor = node.parent.and_then(|id| doc.arena.get(id));
        }
    }
    let value = if quote {
        MarginValue::Quote
    } else if prose
        && node
            .prev_sibling
            .and_then(|id| doc.arena.get(id))
            .is_some_and(|node| node.kind == BlockKind::Heading(1))
    {
        MarginValue::Heading
    } else if prose && footnote {
        MarginValue::Footnote
    } else if first && parent_kind == Some(BlockKind::BlockQuote) {
        MarginValue::Quote
    } else if first && parent_kind == Some(BlockKind::FootnoteDefinition) {
        MarginValue::Footnote
    } else if matches!(kind, BlockKind::Heading(_) | BlockKind::Table) {
        MarginValue::Paragraph
    } else {
        MarginValue::Own
    };
    EstimateMargin {
        doc_lead: first && parent_kind == Some(BlockKind::DocRoot),
        item_lead: kind != BlockKind::List && first && parent_kind == Some(BlockKind::ListItem),
        value,
    }
}
