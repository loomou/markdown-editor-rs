use super::block_edit::{emit_preview, wants_preview};
use super::emit;
use super::flow_policy::{apply_quote_alert_lead, flow_top_margin, nested_list_margin_top};
use super::theme::LayoutTheme;
use crate::box_tree::{
    BoxChildren, BoxIntern, BoxNode, BoxStore, BoxStyleStore, BoxTree, DeferredBox, LayoutBoxId,
    LazyEstimator, LeafMetrics, TextWidths, TypeSlot,
};
use crate::style::BoxLayoutStyle;
use md_core::Px;
use md_core::block::BlockKind;
use md_core::document::Document;
use md_core::document::NodeId;

#[derive(Clone, Copy, Debug)]
pub struct ComposeWindow {
    pub top: Px,
    pub bottom: Px,
    pub avail_width: Px,
}

impl LeafMetrics {
    pub(super) fn text_height(
        self,
        theme: &LayoutTheme,
        text_width: Px,
        kind: BlockKind,
        avail: Px,
    ) -> Px {
        let style = theme.style_for(kind);
        if kind == BlockKind::Mermaid {
            return self.mermaid_max_height
                + style.top_border_padding()
                + style.bottom_border_padding();
        }
        if kind == BlockKind::Image {
            let inner = (avail - style.inline_border_padding()).max(1.0);
            let cap_rows = if text_width == 0.0 {
                0.0
            } else {
                (text_width / inner).ceil().max(1.0)
            };
            return self.image_placeholder_height.min(self.image_max_height)
                + cap_rows * self.line_height
                + style.top_border_padding()
                + style.bottom_border_padding();
        }
        if kind == BlockKind::Math {
            return (self.line_height * 2.0).min(self.math_max_height)
                + style.top_border_padding()
                + style.bottom_border_padding();
        }
        let inner = (avail - style.inline_border_padding()).max(1.0);
        let est_rows = if text_width == 0.0 {
            1.0
        } else {
            (text_width / inner).ceil().max(1.0)
        };
        let kind_mult = match kind {
            BlockKind::Heading(1) => self.heading1_mult,
            BlockKind::Heading(_) => self.heading_mult,
            BlockKind::TableRow => self.table_row_mult,
            _ => 1.0,
        };
        let mut content = est_rows * self.line_height * kind_mult;
        if kind == BlockKind::CodeBlock || kind == BlockKind::MetadataBlock {
            content = content.min(self.code_max_height);
        }
        content + style.top_border_padding() + style.bottom_border_padding()
    }

    fn leaf_height(
        self,
        theme: &LayoutTheme,
        doc: &Document,
        id: NodeId,
        kind: BlockKind,
        avail: Px,
        widths: Option<&TextWidths>,
    ) -> Px {
        let width = if matches!(kind, BlockKind::Mermaid | BlockKind::Math) {
            0.0
        } else if let Some(widths) = widths {
            f64::from(widths.get(doc, id)) * 0.5 * self.em_width
        } else {
            crate::box_tree::estimated_text_width(self.em_width, doc.display(id))
        };
        self.text_height(theme, width, kind, avail)
    }

    fn edit_state_height(
        self,
        theme: &LayoutTheme,
        doc: &Document,
        id: NodeId,
        kind: BlockKind,
        avail: Px,
        widths: Option<&TextWidths>,
    ) -> Px {
        let source_text: &str = if kind.supports_block_edit() {
            doc.block_source(id)
        } else {
            doc.display(id)
        };
        let width = crate::box_tree::estimated_text_width(self.em_width, source_text);
        let frame = self.text_height(theme, width, kind, avail);
        let gap = theme.style_for(BlockKind::CodeBlock).margin.top;
        let preview = self.leaf_height(theme, doc, id, kind, avail, widths);
        frame + gap + preview
    }
}

pub fn compose_window(
    doc: &Document,
    theme: &LayoutTheme,
    window: ComposeWindow,
    metrics: &LeafMetrics,
) -> BoxTree {
    let mut nodes = BoxStore::default();
    let mut intern = BoxIntern::default();
    let mut styles = BoxStyleStore::default();
    let mut deferred = crate::box_tree::DeferredStore::default();
    let widths = std::rc::Rc::new(TextWidths::new(doc));
    let root = emit_root_windowed(
        doc,
        theme,
        window,
        metrics,
        &mut nodes,
        &mut styles,
        &mut intern,
        &mut deferred,
        Some(&widths),
    );
    BoxTree {
        nodes,
        intern,
        styles,
        root,
        deferred,
        lazy: Some(LazyEstimator {
            metrics: *metrics,
            revision: doc.revision(),
            block_edit: doc.block_edit(),
            viewport: std::cell::Cell::new(window.avail_width),
            text_widths: widths,
        }),
    }
}

pub fn compose_into(tree: &mut BoxTree, doc: &Document, theme: &LayoutTheme, id: LayoutBoxId) {
    if tree.nodes.contains_key(&id) {
        tree.deferred.remove(&id);
        return;
    }
    let Some(deferred) = tree.deferred.remove(&id) else {
        return;
    };
    let Some(index) = id.block() else {
        return;
    };
    let Some(node_id) = doc.live_id(index) else {
        return;
    };
    let cid = emit(
        doc,
        node_id,
        deferred.parent,
        theme,
        &mut tree.nodes,
        &mut tree.styles,
        &mut tree.intern,
    );
    debug_assert_eq!(cid, id);
    if let Some(parent) = deferred.parent
        && let Some(p) = emit_preview(
            doc,
            node_id,
            cid,
            Some(parent),
            theme,
            &mut tree.nodes,
            &mut tree.styles,
            &mut tree.intern,
        )
    {
        insert_preview_after(&mut tree.nodes, parent, cid, p);
    }
}

fn insert_preview_after(
    nodes: &mut BoxStore,
    parent: LayoutBoxId,
    frame: LayoutBoxId,
    preview: LayoutBoxId,
) {
    let Some(node) = nodes.get_mut(&parent) else {
        return;
    };
    match &mut node.children {
        BoxChildren::Vertical(kids) | BoxChildren::Island(kids) => {
            if kids.contains(&preview) {
                return;
            }
            if let Some(i) = kids.iter().position(|c| *c == frame) {
                kids.insert(i + 1, preview);
            } else {
                kids.push(preview);
            }
        }
        BoxChildren::None => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_root_windowed(
    doc: &Document,
    theme: &LayoutTheme,
    window: ComposeWindow,
    metrics: &LeafMetrics,
    nodes: &mut BoxStore,
    styles: &mut BoxStyleStore,
    intern: &mut BoxIntern,
    deferred: &mut crate::box_tree::DeferredStore,
    widths: Option<&TextWidths>,
) -> LayoutBoxId {
    let node = doc.arena.get(doc.root).expect("live root");
    if node.content_revision == 0 || node.structure_revision == 0 {
        panic!("node {} missing revision", doc.root.index);
    }
    let box_id = LayoutBoxId::for_kind(node.kind, doc.root.index);
    let style = container_style(theme, doc, doc.root, node.kind);
    let pad_top = style.top_border_padding();
    let pad_bottom = style.bottom_border_padding();
    let child_avail = (window.avail_width - style.inline_border_padding()).max(0.0);
    let parent_gap = container_gap(theme, doc, doc.root, node.kind);
    let kids: Vec<NodeId> = doc.arena.children(doc.root).collect();
    let mut child_ids: Vec<LayoutBoxId> = Vec::with_capacity(kids.len());
    let mut y = pad_top;
    let mut prev_mb: Option<Px> = None;
    let mut scratch = HeightScratch::default();
    let child_count = kids.len();
    let mut previous_paragraph = None;
    for (index, c) in kids.into_iter().enumerate() {
        let cn = doc.arena.get(c).expect("live child");
        let cid = LayoutBoxId::for_kind(cn.kind, c.index);
        let paragraph = if cn.kind == BlockKind::Paragraph {
            widths.and_then(|w| super::retheme::paragraph_estimate(doc, c, w))
        } else {
            None
        };
        let (mt, mb, h) = if let Some(key) = paragraph {
            if let Some((previous, values)) = previous_paragraph
                && previous == key
            {
                values
            } else {
                use crate::box_tree::ParagraphLead;
                let style = theme.style_for(BlockKind::Paragraph);
                let top = match key.lead {
                    ParagraphLead::Document if theme.doc_lead_zero => 0.0,
                    ParagraphLead::Heading => theme.paragraph_lead_top,
                    _ => style.margin.top,
                };
                let height = metrics.text_height(
                    theme,
                    f64::from(key.width) * 0.5 * metrics.em_width,
                    cn.kind,
                    child_avail,
                );
                let values = (top, style.margin.bottom, height);
                previous_paragraph = Some((key, values));
                values
            }
        } else {
            (
                node_margin_top(theme, doc, c, cn.kind),
                theme.style_for(cn.kind).margin.bottom,
                subtree_height_with_scratch(
                    doc,
                    theme,
                    metrics,
                    c,
                    child_avail,
                    widths,
                    &mut scratch,
                ),
            )
        };
        let gap = match prev_mb {
            None => mt,
            Some(prev) => prev + parent_gap + mt,
        };
        let start = y + gap;
        let end = start + h;
        if start < window.bottom && end > window.top {
            let emitted = emit(doc, c, Some(box_id), theme, nodes, styles, intern);
            child_ids.push(emitted);
            if let Some(p) =
                emit_preview(doc, c, emitted, Some(box_id), theme, nodes, styles, intern)
            {
                child_ids.push(p);
            }
        } else {
            // Reserve the remaining root slots once when the initial viewport
            // ends. A fully composed document allocates no deferred table.
            if deferred.is_empty() && window.top == 0.0 && start >= window.bottom {
                deferred.reserve(child_count - index);
            }
            let value = DeferredBox {
                parent: Some(box_id),
                height: h,
                margin_top: mt,
                margin_bottom: mb,
            };
            if let Some(key) = paragraph {
                deferred.insert_paragraph(cid, key, value);
            } else {
                deferred.insert(cid, value);
            }
            child_ids.push(cid);
        }
        y = end;
        prev_mb = Some(mb);
    }
    let _ = (y, pad_bottom);
    let children = if node.kind.is_vertical_container() {
        BoxChildren::Vertical(child_ids)
    } else if child_ids.is_empty() {
        BoxChildren::None
    } else {
        panic!(
            "root kind {:?} cannot take {} windowed children",
            node.kind,
            child_ids.len()
        );
    };
    let mut root_style = theme.style_for(node.kind);
    root_style.margin.top = flow_top_margin(theme, doc, doc.root, node.kind);
    nodes.insert(
        box_id,
        BoxNode {
            id: box_id,
            kind: node.kind,
            style_id: styles.intern(root_style),
            parent: None,
            children,
            text_id: intern.push(super::block_edit::box_snapshot(doc, doc.root, false)),
            extra: node.extra,
            content_revision: node.content_revision,
            content_generation: doc.root.generation.get(),
            edit_source: false,
            type_slot: TypeSlot::FromKind,
        },
    );
    box_id
}

pub(super) fn subtree_height(
    doc: &Document,
    theme: &LayoutTheme,
    metrics: &LeafMetrics,
    id: NodeId,
    avail: Px,
) -> Px {
    subtree_height_with_widths(doc, theme, metrics, id, avail, None)
}

// Shared by sibling estimates; never retained by the tree or an edit.
#[derive(Default)]
pub(super) struct HeightScratch {
    stack: Vec<EstimateFrame>,
}

struct EstimateFrame {
    id: NodeId,
    avail: Px,
    acc: Px,
    prev_mb: Option<Px>,
    gap: Px,
    host: Option<usize>,
    reported: bool,
}

pub(super) fn subtree_height_with_widths(
    doc: &Document,
    theme: &LayoutTheme,
    metrics: &LeafMetrics,
    id: NodeId,
    avail: Px,
    widths: Option<&TextWidths>,
) -> Px {
    subtree_height_with_scratch(
        doc,
        theme,
        metrics,
        id,
        avail,
        widths,
        &mut HeightScratch::default(),
    )
}

pub(super) fn subtree_height_with_scratch(
    doc: &Document,
    theme: &LayoutTheme,
    metrics: &LeafMetrics,
    id: NodeId,
    avail: Px,
    widths: Option<&TextWidths>,
    scratch: &mut HeightScratch,
) -> Px {
    let node = doc.arena.get(id).expect("live node");
    if !node.kind.is_vertical_container() {
        return if wants_preview(doc, id) {
            metrics.edit_state_height(theme, doc, id, node.kind, avail, widths)
        } else {
            metrics.leaf_height(theme, doc, id, node.kind, avail, widths)
        };
    }
    fn report(
        doc: &Document,
        theme: &LayoutTheme,
        stack: &mut [EstimateFrame],
        host: Option<usize>,
        id: NodeId,
        h: Px,
        result: &mut Px,
    ) {
        let Some(host) = host else {
            *result = h;
            return;
        };
        let kind = doc
            .arena
            .get(id)
            .map(|n| n.kind)
            .unwrap_or(BlockKind::Paragraph);
        let mt = node_margin_top(theme, doc, id, kind);
        let mb = theme.style_for(kind).margin.bottom;
        let (prev, gap) = {
            let f = &stack[host];
            (f.prev_mb, f.gap)
        };
        let spacing = match prev {
            None => mt,
            Some(prev) => prev + gap + mt,
        };
        let f = &mut stack[host];
        f.acc += spacing + h;
        f.prev_mb = Some(mb);
    }
    let stack = &mut scratch.stack;
    debug_assert!(stack.is_empty());
    stack.push(EstimateFrame {
        id,
        avail,
        acc: 0.0,
        prev_mb: None,
        gap: 0.0,
        host: None,
        reported: false,
    });
    let mut result: Px = 0.0;
    while let Some(frame) = stack.pop() {
        if frame.reported {
            let h = frame.acc + frame.prev_mb.unwrap_or(0.0);
            report(doc, theme, stack, frame.host, frame.id, h, &mut result);
            continue;
        }
        let node = doc.arena.get(frame.id).expect("live node");
        if !node.kind.is_vertical_container() {
            let h = if wants_preview(doc, frame.id) {
                metrics.edit_state_height(theme, doc, frame.id, node.kind, frame.avail, widths)
            } else {
                metrics.leaf_height(theme, doc, frame.id, node.kind, frame.avail, widths)
            };
            report(doc, theme, stack, frame.host, frame.id, h, &mut result);
            continue;
        }
        let style = container_style(theme, doc, frame.id, node.kind);
        let child_avail = (frame.avail - style.inline_border_padding()).max(0.0);
        let gap = container_gap(theme, doc, frame.id, node.kind);
        let mut child = node.last_child;
        if child.is_none() {
            let h = style.top_border_padding() + style.bottom_border_padding();
            report(doc, theme, stack, frame.host, frame.id, h, &mut result);
            continue;
        }
        let host = stack.len();
        stack.push(EstimateFrame {
            id: frame.id,
            avail: frame.avail,
            acc: style.top_border_padding() + style.bottom_border_padding(),
            prev_mb: None,
            gap,
            host: frame.host,
            reported: true,
        });
        // Push siblings in reverse document order without allocating a
        // temporary child list for every offscreen container.
        while let Some(c) = child {
            child = doc.arena.get(c).expect("live child").prev_sibling;
            stack.push(EstimateFrame {
                id: c,
                avail: child_avail,
                acc: 0.0,
                prev_mb: None,
                gap: 0.0,
                host: Some(host),
                reported: false,
            });
        }
    }
    result
}

fn container_style(
    theme: &LayoutTheme,
    doc: &Document,
    id: NodeId,
    kind: BlockKind,
) -> BoxLayoutStyle {
    let mut style = theme.style_for(kind);
    if kind == BlockKind::List {
        style.gap = container_gap(theme, doc, id, kind);
        if let Some(top) = nested_list_margin_top(theme, doc, id) {
            style.margin.top = top;
        }
    }
    apply_quote_alert_lead(theme, kind, doc.extra(id), &mut style);
    style
}

fn container_gap(theme: &LayoutTheme, doc: &Document, id: NodeId, kind: BlockKind) -> Px {
    if kind == BlockKind::List {
        if doc.extra(id).list_loose() {
            theme.list_loose_gap
        } else {
            theme.list_tight_gap
        }
    } else {
        theme.style_for(kind).gap
    }
}

pub(super) fn node_margin_top(
    theme: &LayoutTheme,
    doc: &Document,
    id: NodeId,
    kind: BlockKind,
) -> Px {
    if kind == BlockKind::List
        && let Some(top) = nested_list_margin_top(theme, doc, id)
    {
        return top;
    }
    flow_top_margin(theme, doc, id, kind)
}
