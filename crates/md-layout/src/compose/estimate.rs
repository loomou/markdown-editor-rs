//! Bounded, immutable inputs for repeated deferred subtree estimates.
use super::{LayoutTheme, LeafMetrics, wants_preview};
use crate::box_tree::{DeferredBox, EstimateMargin, EstimateOp, MarginValue, TextWidths};
use md_core::block::BlockKind;
use md_core::document::{Document, NodeId};

const MAX_RECIPE_OPS: usize = 128;

#[derive(Default)]
pub(super) struct RecipeBuilder {
    pending: Vec<Option<NodeId>>,
    ops: Vec<EstimateOp>,
}

impl RecipeBuilder {
    pub(super) fn recipe(
        &mut self,
        doc: &Document,
        root: NodeId,
        widths: &TextWidths,
    ) -> Option<&[EstimateOp]> {
        self.pending.clear();
        self.ops.clear();
        if doc.arena.get(root)?.parent != Some(doc.root) {
            return None;
        }
        let pending = &mut self.pending;
        let ops = &mut self.ops;
        pending.push(Some(root));
        while let Some(next) = pending.pop() {
            if ops.len() == MAX_RECIPE_OPS {
                return None;
            }
            let Some(id) = next else {
                ops.push(EstimateOp::Close);
                continue;
            };
            let node = doc.arena.get(id)?;
            if wants_preview(doc, id) {
                return None;
            }
            let kind = node.kind;
            let margin = super::flow_policy::estimate_margin(doc, id, kind);
            if kind.is_vertical_container() {
                ops.push(EstimateOp::Open {
                    kind,
                    margin,
                    loose: node.extra.list_loose(),
                    alert: node.extra.quote_alert().is_some(),
                });
                pending.push(None);
                let mut child = node.last_child;
                while let Some(id) = child {
                    if ops.len() + pending.len() >= MAX_RECIPE_OPS {
                        return None;
                    }
                    pending.push(Some(id));
                    child = doc.arena.get(id)?.prev_sibling;
                }
            } else {
                let width = if matches!(kind, BlockKind::Math | BlockKind::Mermaid) {
                    0
                } else {
                    widths.get(doc, id)
                };
                ops.push(EstimateOp::Leaf {
                    kind,
                    margin,
                    width,
                });
            }
        }
        Some(ops)
    }
}

impl EstimateMargin {
    fn resolve(self, theme: &LayoutTheme, kind: BlockKind) -> f64 {
        if self.doc_lead && theme.doc_lead_zero || self.item_lead && theme.list_item_lead_zero {
            return 0.0;
        }
        match self.value {
            MarginValue::Own => theme.style_for(kind).margin.top,
            MarginValue::Paragraph => theme.style_for(BlockKind::Paragraph).margin.top,
            MarginValue::Quote => theme.quote_paragraph_top,
            MarginValue::Footnote => theme.footnote_item_top,
            MarginValue::Heading => theme.paragraph_lead_top,
            MarginValue::NestedList => theme.list_nested_top,
            MarginValue::Zero => 0.0,
        }
    }
}

struct Frame {
    kind: BlockKind,
    margin: EstimateMargin,
    width: f64,
    height: f64,
    bottom: Option<f64>,
    gap: f64,
}

#[derive(Default)]
pub(super) struct RecipeScratch {
    stack: Vec<Frame>,
}

impl RecipeScratch {
    fn report(
        &mut self,
        theme: &LayoutTheme,
        kind: BlockKind,
        margin: EstimateMargin,
        height: f64,
        value: &mut DeferredBox,
    ) {
        let top = margin.resolve(theme, kind);
        let bottom = theme.style_for(kind).margin.bottom;
        if let Some(parent) = self.stack.last_mut() {
            let gap = parent.bottom.map_or(top, |prev| prev + parent.gap + top);
            parent.height += gap + height;
            parent.bottom = Some(bottom);
        } else {
            value.height = height;
            value.margin_top = top;
            value.margin_bottom = bottom;
        }
    }

    pub(super) fn estimate(
        &mut self,
        ops: &[EstimateOp],
        theme: &LayoutTheme,
        metrics: LeafMetrics,
        width: f64,
        value: &mut DeferredBox,
    ) {
        debug_assert!(self.stack.is_empty());
        for op in ops {
            match *op {
                EstimateOp::Open {
                    kind,
                    margin,
                    loose,
                    alert,
                } => {
                    let mut style = theme.style_for(kind);
                    if kind == BlockKind::BlockQuote && alert {
                        style.padding.top = theme.quote_alert_lead;
                    }
                    let avail = self.stack.last().map_or(width, |p| p.width);
                    let gap = if kind == BlockKind::List {
                        if loose {
                            theme.list_loose_gap
                        } else {
                            theme.list_tight_gap
                        }
                    } else {
                        style.gap
                    };
                    self.stack.push(Frame {
                        kind,
                        margin,
                        width: (avail - style.inline_border_padding()).max(0.0),
                        height: style.top_border_padding() + style.bottom_border_padding(),
                        bottom: None,
                        gap,
                    });
                }
                EstimateOp::Leaf {
                    kind,
                    margin,
                    width: text_width,
                } => {
                    let avail = self.stack.last().map_or(width, |p| p.width);
                    let height = metrics.text_height(
                        theme,
                        f64::from(text_width) * 0.5 * metrics.em_width,
                        kind,
                        avail,
                    );
                    self.report(theme, kind, margin, height, value);
                }
                EstimateOp::Close => {
                    let f = self.stack.pop().expect("balanced recipe");
                    self.report(
                        theme,
                        f.kind,
                        f.margin,
                        f.height + f.bottom.unwrap_or(0.0),
                        value,
                    );
                }
            }
        }
        debug_assert!(self.stack.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use md_core::document::{Caret, FocusBias, editor_options, load_markdown};

    #[test]
    fn captured_margins_match_live_policy_for_nested_containers_and_theme_flags() {
        use crate::compose::FlowMetrics;
        use crate::style::{BoxLayoutStyle, Edges};
        let doc = load_markdown(
            "# heading\n\nprose\n\n> # quoted heading\n>\n> prose\n>\n> - first\n>   - nested\n> - second\n>\n> > deep quote\n\n- # item heading\n\n  prose\n\n  - nested later\n\nref[^1]\n\n[^1]: # note heading\n\n    text\n\n    > quote in footnote\n\n    - list in footnote\n\n| a | b |\n| --- | --- |\n| c | d |",
            editor_options(),
        );
        let mut pending: Vec<_> = doc.arena.children(doc.root).collect();
        let mut ids = Vec::new();
        while let Some(id) = pending.pop() {
            ids.push(id);
            pending.extend(doc.arena.children(id));
        }
        assert!(ids.len() > 20);
        for doc_zero in [false, true] {
            for item_zero in [false, true] {
                let mut theme = LayoutTheme::from_resolver(|_| BoxLayoutStyle {
                    margin: Edges {
                        top: 13.0,
                        ..Edges::ZERO
                    },
                    display: crate::style::BoxDisplay::FlowStack,
                    padding: Edges::ZERO,
                    border: Edges::ZERO,
                    gap: 0.0,
                })
                .with_flow_metrics(FlowMetrics {
                    paragraph_lead_top: 5.0,
                    quote_paragraph_top: 7.0,
                    footnote_item_top: 11.0,
                    quote_alert_lead: 19.0,
                    quote_paragraph_slot: crate::box_tree::TypeSlot::Quote,
                    list_item_lead_zero: item_zero,
                    doc_lead_zero: doc_zero,
                });
                theme.doc_lead_zero = doc_zero;
                theme.list_item_lead_zero = item_zero;
                theme.list_nested_top = 17.0;
                for &id in &ids {
                    let kind = doc.arena.get(id).unwrap().kind;
                    let captured = super::super::flow_policy::estimate_margin(&doc, id, kind);
                    assert_eq!(
                        captured.resolve(&theme, kind),
                        super::super::window::node_margin_top(&theme, &doc, id, kind),
                        "{id:?} {kind:?} doc={doc_zero} item={item_zero}"
                    );
                }
            }
        }
    }

    #[test]
    fn construction_scratch_recovers_after_oversized_and_preview_subtrees() {
        let oversized = (0..200)
            .map(|i| format!("> paragraph {i}\n>\n"))
            .collect::<String>();
        let mut doc = load_markdown(
            &format!(
                "{oversized}\n\n# heading\n\n> ![image](example.png)\n>\n> text\n\n- small\n- list"
            ),
            editor_options(),
        );
        let roots: Vec<_> = doc.arena.children(doc.root).collect();
        assert_eq!(roots.len(), 4);
        let widths = TextWidths::new(&doc);
        let mut builder = RecipeBuilder::default();
        let expected = builder.recipe(&doc, roots[3], &widths).unwrap().to_vec();
        assert!(builder.recipe(&doc, roots[0], &widths).is_none());
        assert_eq!(builder.recipe(&doc, roots[3], &widths).unwrap(), expected);
        let image = doc
            .text_leaves()
            .into_iter()
            .find(|&block| {
                doc.arena.get(doc.live_id(block).unwrap()).unwrap().kind == BlockKind::Image
            })
            .unwrap();
        doc.retarget_inline_focus_biased(
            Caret {
                block: image,
                offset: 0,
            },
            FocusBias::Neutral,
        );
        assert!(builder.recipe(&doc, roots[2], &widths).is_none());
        assert_eq!(builder.recipe(&doc, roots[3], &widths).unwrap(), expected);
        let child = doc.arena.children(roots[3]).next().unwrap();
        assert!(builder.recipe(&doc, child, &widths).is_none());
        assert_eq!(builder.recipe(&doc, roots[3], &widths).unwrap(), expected);
    }
}
