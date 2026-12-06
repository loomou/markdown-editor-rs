use super::flow_policy::{
    apply_list_metrics, apply_quote_alert_lead, flow_top_margin, type_slot_for,
};
use super::window::{HeightScratch, node_margin_top, subtree_height_with_scratch};
use super::{LayoutTheme, LeafMetrics};
use crate::box_tree::{
    BoxChildren, BoxRole, BoxStyleStore, BoxTree, EstimateInput, EstimateInputRef,
    ParagraphEstimate, ParagraphLead, TextWidths,
};
use md_core::block::BlockKind;
use md_core::document::Document;

/// Restyle existing boxes without replacing their structure or text snapshots.
/// Deferred subtrees remain deferred; only their estimated heights are refreshed.
pub fn retheme(tree: &mut BoxTree, doc: &Document, theme: &LayoutTheme, metrics: LeafMetrics) {
    #[cfg(feature = "hot_path")]
    let started = std::time::Instant::now();
    let ids: Vec<_> = tree.nodes.live_nodes().map(|node| node.id).collect();
    let mut styles = BoxStyleStore::default();
    for &id in &ids {
        let node = tree.nodes.get_mut(&id).expect("existing box");
        if matches!(id.role, BoxRole::Bar | BoxRole::Slot) {
            continue; // Recreated from the new host style below.
        }
        let mut style = theme.style_for(node.kind);
        if let Some(live) = id.block().and_then(|block| doc.live_id(block)) {
            if id.role == BoxRole::Preview {
                style.margin.top = theme.style_for(BlockKind::CodeBlock).margin.top;
            } else {
                style.margin.top = flow_top_margin(theme, doc, live, node.kind);
                apply_quote_alert_lead(theme, node.kind, node.extra, &mut style);
                if node.edit_source {
                    style.margin.bottom = 0.0;
                    style.padding = theme.style_for(BlockKind::CodeBlock).padding;
                }
            }
            node.type_slot = type_slot_for(theme, doc, live, node.kind, node.extra);
        }
        node.style_id = styles.intern(style);
    }
    tree.styles = styles;
    for id in ids {
        if !matches!(id.role, BoxRole::Frame | BoxRole::Cell) {
            continue;
        }
        let Some(live) = id.block().and_then(|block| doc.live_id(block)) else {
            continue;
        };
        if tree.get(id).kind() == BlockKind::List {
            apply_list_metrics(doc, live, id, theme, &mut tree.nodes, &mut tree.styles);
        }
        super::emit_chrome(live.index, id, theme, &mut tree.nodes, &mut tree.styles);
    }
    #[cfg(feature = "hot_path")]
    crate::hot_path::record_time("restyle_nodes", started.elapsed());
    let Some(lazy) = tree.lazy.as_mut() else {
        return;
    };
    let previous_edit = lazy.block_edit;
    lazy.block_edit = doc.block_edit();
    let missed_changes = lazy.revision != doc.revision();
    lazy.revision = doc.revision();
    lazy.metrics = metrics;
    let viewport = lazy.viewport.get();
    let widths = lazy.text_widths.clone();
    if missed_changes {
        tree.deferred.detach_summaries();
    }
    // Entering block-source mode can change the estimate without emitting a
    // document revision. Recheck both endpoints, including deferred ancestors.
    if previous_edit != doc.block_edit() {
        for block in [previous_edit, doc.block_edit()].into_iter().flatten() {
            if let Some(live) = doc.live_id(block)
                && let Some((id, _)) = super::deferred_ancestor_of(tree, doc, live)
            {
                let _ = tree.deferred.get_mut(&id);
            }
        }
    }
    #[cfg(feature = "hot_path")]
    let started = std::time::Instant::now();
    let parents: std::collections::HashMap<_, _> = tree
        .nodes
        .live_nodes()
        .filter(|node| !matches!(node.children, BoxChildren::None))
        .map(|node| (node.id, tree.content_width(node.id, viewport)))
        .collect();
    let mut scratch = HeightScratch::default();
    let root_width = tree.content_width(tree.root, viewport);
    let paragraph = theme.style_for(BlockKind::Paragraph);
    let paragraph_inner = (root_width - paragraph.inline_border_padding()).max(1.0);
    let estimate = |key: ParagraphEstimate, deferred: &mut crate::box_tree::DeferredBox| {
        let width = f64::from(key.width) * 0.5 * metrics.em_width;
        deferred.height = (width / paragraph_inner).ceil().max(1.0) * metrics.line_height
            + paragraph.top_border_padding()
            + paragraph.bottom_border_padding();
        deferred.margin_top = match key.lead {
            ParagraphLead::Document if theme.doc_lead_zero => 0.0,
            ParagraphLead::Heading => theme.paragraph_lead_top,
            _ => paragraph.margin.top,
        };
        deferred.margin_bottom = paragraph.margin.bottom;
    };
    let mut recipes = super::estimate::RecipeScratch::default();
    let mut builder = super::estimate::RecipeBuilder::default();
    tree.deferred.refresh_summaries(|input, value| match input {
        EstimateInput::Paragraph(key) => estimate(*key, value),
        EstimateInput::Subtree(ops) => recipes.estimate(ops, theme, metrics, root_width, value),
    });
    // Visit unshared records directly. Repeated root subtrees are interned on
    // the first density change; startup need not construct their recipes.
    tree.deferred.refresh_individuals(|id, deferred, cache| {
        let live = doc
            .live_id(id.block().expect("deferred block"))
            .expect("live deferred block");
        let node = doc.arena.get(live).expect("live deferred node");
        let kind = node.kind;
        if kind == BlockKind::Paragraph
            && let Some(key) = paragraph_estimate(doc, live, &widths)
        {
            return cache.resolve(EstimateInputRef::Paragraph(key), deferred, |value| {
                estimate(key, value);
            });
        }
        if let Some(ops) = builder.recipe(doc, live, &widths) {
            return cache.resolve(EstimateInputRef::Subtree(ops), deferred, |value| {
                recipes.estimate(ops, theme, metrics, root_width, value);
            });
        }
        let parent = deferred.parent.expect("deferred child has a parent");
        let avail = *parents.get(&parent).expect("materialized deferred parent");
        deferred.height = subtree_height_with_scratch(
            doc,
            theme,
            &metrics,
            live,
            avail,
            Some(&widths),
            &mut scratch,
        );
        deferred.margin_top = node_margin_top(theme, doc, live, kind);
        deferred.margin_bottom = theme.style_for(kind).margin.bottom;
        None
    });
    #[cfg(feature = "hot_path")]
    crate::hot_path::record_time("deferred_estimate", started.elapsed());
}

/// Root paragraph summaries exclude source/preview modes and retain the margin
/// policy, so arbitrary themes and viewport changes can recompute the value.
pub(super) fn paragraph_estimate(
    doc: &Document,
    id: md_core::document::NodeId,
    widths: &TextWidths,
) -> Option<ParagraphEstimate> {
    let node = doc.arena.get(id)?;
    if node.kind != BlockKind::Paragraph
        || node.parent != Some(doc.root)
        || super::wants_preview(doc, id)
    {
        return None;
    }
    let lead = if node.prev_sibling.is_none() {
        ParagraphLead::Document
    } else if node.prev_sibling.is_some_and(|prev| {
        doc.arena
            .get(prev)
            .is_some_and(|n| n.kind == BlockKind::Heading(1))
    }) {
        ParagraphLead::Heading
    } else {
        ParagraphLead::Normal
    };
    Some(ParagraphEstimate {
        width: widths.get(doc, id),
        lead,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::window::subtree_height_with_widths;
    use crate::compose::{ComposeWindow, FlowMetrics, ListMetrics, compose, compose_window};
    use crate::style::{BoxDisplay, BoxLayoutStyle, Edges};
    use md_core::document::{Caret, FocusBias, editor_options, load_markdown};

    fn theme(k: f64) -> LayoutTheme {
        LayoutTheme::from_resolver(|kind| BoxLayoutStyle {
            display: BoxDisplay::FlowStack,
            margin: Edges {
                top: 9.0 * k,
                bottom: 7.0 * k,
                ..Edges::ZERO
            },
            padding: Edges {
                top: 3.0 * k,
                bottom: 2.0 * k,
                left: if kind == BlockKind::CodeBlock {
                    13.0 * k
                } else {
                    4.0 * k
                },
                right: 5.0 * k,
            },
            border: Edges {
                left: k,
                ..Edges::ZERO
            },
            gap: k,
        })
        .with_list_metrics(ListMetrics {
            list_gutter_min: 28.0 * k,
            list_digit_width: 10.0 * k,
            list_task_extra: 16.0 * k,
            list_marker_gap: 8.0 * k,
            list_tight_gap: 0.0,
            list_loose_gap: 20.0 * k,
            list_nested_top: 8.0 * k,
            list_nested_indent: 12.0 * k,
        })
        .with_flow_metrics(FlowMetrics {
            paragraph_lead_top: 18.0 * k,
            quote_paragraph_top: 11.0 * k,
            quote_alert_lead: 28.0 * k,
            quote_paragraph_slot: crate::box_tree::TypeSlot::Quote,
            list_item_lead_zero: true,
            doc_lead_zero: true,
            footnote_item_top: 12.0 * k,
        })
    }

    fn metrics() -> LeafMetrics {
        LeafMetrics {
            line_height: 20.0,
            em_width: 16.0,
            heading1_mult: 1.5,
            heading_mult: 1.2,
            table_row_mult: 1.2,
            mermaid_max_height: 420.0,
            image_placeholder_height: 80.0,
            code_max_height: 420.0,
            math_max_height: 420.0,
            image_max_height: 720.0,
        }
    }

    const CONTENT: &str = "# Heading\n\ntext **bold** é€😀\n\n> [!NOTE]\n> quote\n>\n> second\n\n99. ordered\n100. next\n    - [x] nested task\n\n| head | value |\n| --- | --- |\n| a | b |\n\n```rust\nfn main() {}\n```\n\n```mermaid\ngraph TD; A-->B\n```\n\n$$\nx^2\n$$\n\n![caption](image.png)\n\nfootnote[^1]\n\n[^1]: note\n";

    fn same_boxes(actual: &BoxTree, expected: &BoxTree) {
        assert_eq!(actual.nodes.len(), expected.nodes.len());
        for (id, node) in &actual.nodes {
            let other = expected.get(*id);
            assert_eq!(
                actual.style_of(node),
                expected.style_of(other),
                "{id:?} {:?}",
                node.kind
            );
            assert_eq!(actual.text_of(node), expected.text_of(other));
            assert_eq!(node.type_slot, other.type_slot);
            assert_eq!(node.parent, other.parent);
            assert_eq!(
                format!("{:?}", node.children),
                format!("{:?}", other.children)
            );
            assert_eq!(node.edit_source, other.edit_source);
        }
    }

    #[test]
    fn restyling_matches_fresh_composition_including_lists_and_media_edit_previews() {
        let mut doc = load_markdown(CONTENT, editor_options());
        let mut targets = vec![None];
        targets.extend(
            doc.text_leaves()
                .into_iter()
                .filter(|&id| doc.kind(id).is_some_and(|k| k.supports_block_edit()))
                .map(Some),
        );
        for target in targets {
            let block = target.unwrap_or(doc.text_leaves()[0]);
            doc.retarget_inline_focus_biased(Caret { block, offset: 0 }, FocusBias::Neutral);
            let mut tree = compose(&doc, &theme(1.0));
            let text_ids: Vec<_> = (&tree.nodes)
                .into_iter()
                .map(|(id, n)| (*id, n.text_id))
                .collect();
            for k in [0.8, 1.25, 1.0, 0.8] {
                retheme(&mut tree, &doc, &theme(k), metrics());
                same_boxes(&tree, &compose(&doc, &theme(k)));
                assert_eq!(
                    text_ids,
                    (&tree.nodes)
                        .into_iter()
                        .map(|(id, n)| (*id, n.text_id))
                        .collect::<Vec<_>>()
                );
                assert!(
                    tree.styles.len() < 64,
                    "style storage must not grow per toggle"
                );
            }
        }
    }

    #[test]
    fn retheme_refreshes_nested_subtrees_released_after_scrolling() {
        let doc = load_markdown(CONTENT, editor_options());
        let viewport = 330.0;
        let mut tree = compose_window(
            &doc,
            &theme(1.0),
            ComposeWindow {
                top: 0.0,
                bottom: f64::MAX,
                avail_width: viewport,
            },
            &metrics(),
        );
        let nested: Vec<_> = (&tree.nodes)
            .into_iter()
            .filter(|(_, n)| n.kind == BlockKind::Paragraph && n.parent != Some(tree.root))
            .map(|(&id, _)| id)
            .collect();
        assert!(nested.len() >= 3);
        for &id in &nested {
            super::super::defer_composed(&mut tree, id, -1.0);
        }
        for k in [0.8, 1.25, 1.0] {
            retheme(&mut tree, &doc, &theme(k), metrics());
            for (id, d) in tree.deferred.iter() {
                let live = doc.live_id(id.block().unwrap()).unwrap();
                let avail = tree.content_width(d.parent.unwrap(), viewport);
                let expected =
                    subtree_height_with_widths(&doc, &theme(k), &metrics(), live, avail, None);
                assert_eq!(d.height, expected, "{id:?}");
            }
        }
        for id in nested {
            super::super::compose_into(&mut tree, &doc, &theme(1.0), id);
        }
        same_boxes(&tree, &compose(&doc, &theme(1.0)));
    }

    #[test]
    fn deferred_widths_are_refreshed_after_text_edits() {
        let mut doc = load_markdown(&CONTENT.repeat(80), editor_options());
        let window = ComposeWindow {
            top: 0.0,
            bottom: 0.0,
            avail_width: 330.0,
        };
        let mut tree = compose_window(&doc, &theme(1.0), window, &metrics());
        let last = *doc.text_leaves().last().unwrap();
        doc.replace_text(last, 0..0, &"new text é€😀 ".repeat(100));
        for k in [0.8, 1.25, 1.0] {
            retheme(&mut tree, &doc, &theme(k), metrics());
            let fresh = compose_window(&doc, &theme(k), window, &metrics());
            assert_eq!(tree.deferred.len(), fresh.deferred.len());
            for (id, d) in tree.deferred.iter() {
                let other = fresh.deferred.get(&id).unwrap();
                assert_eq!(
                    (d.height, d.margin_top, d.margin_bottom),
                    (other.height, other.margin_top, other.margin_bottom),
                    "{id:?}"
                );
            }
        }
    }

    #[test]
    fn root_paragraph_estimates_follow_viewport_focus_and_released_exact_heights() {
        let mut doc = load_markdown(
            &format!(
                "first\n\n# heading\n\n{}\n\nlast",
                "**long é€** ".repeat(100)
            ),
            editor_options(),
        );
        let mut tree = compose_window(
            &doc,
            &theme(1.0),
            ComposeWindow {
                top: 0.0,
                bottom: f64::MAX,
                avail_width: 500.0,
            },
            &metrics(),
        );
        for block in doc.text_leaves() {
            let live = doc.live_id(block).unwrap();
            let id =
                crate::box_tree::LayoutBoxId::for_kind(doc.arena.get(live).unwrap().kind, block);
            super::super::defer_composed(&mut tree, id, 12345.0);
        }
        let leaves = doc.text_leaves();
        for (width, k) in [(500.0, 0.8), (120.0, 1.25), (720.0, 1.0)] {
            tree.set_lazy_viewport(width);
            doc.retarget_inline_focus_biased(
                Caret {
                    block: leaves[2],
                    offset: 3,
                },
                FocusBias::Neutral,
            );
            doc.replace_text(leaves[0], 0..0, "changed é€ ");
            retheme(&mut tree, &doc, &theme(k), metrics());
            let fresh = compose_window(
                &doc,
                &theme(k),
                ComposeWindow {
                    top: 0.0,
                    bottom: 0.0,
                    avail_width: width,
                },
                &metrics(),
            );
            assert_eq!(tree.deferred.len(), fresh.deferred.len());
            for (id, d) in tree.deferred.iter() {
                let other = fresh.deferred.get(&id).unwrap();
                assert_eq!(
                    (d.height, d.margin_top, d.margin_bottom),
                    (other.height, other.margin_top, other.margin_bottom),
                    "{id:?}"
                );
            }
        }
    }

    #[test]
    fn rethemed_spine_preserves_ids_and_matches_fresh_heights_after_expansion() {
        use crate::flow::HeightState;
        use crate::spine::FlowSpine;
        let doc = load_markdown(&CONTENT.repeat(120), editor_options());
        let window = ComposeWindow {
            top: 0.0,
            bottom: 2500.0,
            avail_width: 330.0,
        };
        let mut tree = compose_window(&doc, &theme(1.0), window, &metrics());
        let heights = |_: crate::box_tree::LayoutBoxId, _: f64| HeightState::Estimated(24.0);
        let mut spine = FlowSpine::flatten(&tree, window.avail_width, &heights);
        spine.expand_deferred_in(0.0, 1000.0);
        let _ = spine.expand_visible(&tree, 0.0, 1000.0, &heights);
        let ids: Vec<_> = (0..spine.len()).map(|i| spine.item_at(i).id).collect();
        for k in [0.8, 1.25, 1.0] {
            retheme(&mut tree, &doc, &theme(k), metrics());
            spine.retheme(&tree, &heights);
            assert_eq!(
                ids,
                (0..spine.len())
                    .map(|i| spine.item_at(i).id)
                    .collect::<Vec<_>>()
            );
            let reference = FlowSpine::flatten_complete(&tree, window.avail_width, &heights);
            assert!((reference.total_height() - spine.total_height()).abs() < 0.00001);
        }
        spine.expand_deferred_in(0.0, spine.total_height());
        let _ = spine.expand_visible(&tree, 0.0, spine.total_height(), &heights);
        let reference = FlowSpine::flatten_complete(&tree, window.avail_width, &heights);
        assert_eq!(spine.len(), reference.len());
        for i in 0..spine.len() {
            let a = spine.item_at(i);
            let b = reference.item_at(i);
            assert_eq!(format!("{:?}", a.kind), format!("{:?}", b.kind));
            assert!((a.height.px() - b.height.px()).abs() < 0.00001);
            assert!(
                (spine.item_top(a.id).unwrap() - reference.item_top(b.id).unwrap()).abs() < 0.00001
            );
        }
    }
    #[test]
    fn paragraph_summaries_bound_retheme_work_and_keep_edited_ranges_exact() {
        use crate::box_tree::LayoutBoxId;
        use crate::flow::HeightState;
        use crate::spine::FlowSpine;
        let mut doc = load_markdown(
            &"ordinary paragraph é€ text\n\n".repeat(8192),
            editor_options(),
        );
        let window = ComposeWindow {
            top: 0.0,
            bottom: 100.0,
            avail_width: 330.0,
        };
        let mut tree = compose_window(&doc, &theme(1.0), window, &metrics());
        let _ = doc.take_changes();
        let heights = |_: LayoutBoxId, _: f64| HeightState::Estimated(24.0);
        let mut spine = FlowSpine::flatten(&tree, window.avail_width, &heights);
        assert!(tree.deferred.estimate_count() <= 2);
        let block = doc.text_leaves()[4100];
        let id = LayoutBoxId::frame(block);
        let snapshot = tree.clone();
        let old_height = snapshot.deferred_height(id).unwrap();
        let changes = doc.replace_text(block, 0..0, &"changed é€ ".repeat(40));
        super::super::sync_layout(&mut tree, &doc, &changes, &theme(1.0));
        for (k, width) in [(0.8, 330.0), (1.25, 130.0), (1.0, 700.0), (0.8, 330.0)] {
            tree.set_lazy_viewport(width);
            retheme(&mut tree, &doc, &theme(k), metrics());
            spine.retheme(&tree, &heights);
            assert!(
                tree.deferred.estimate_count() <= 3,
                "one edit detached the whole document"
            );
            assert!(
                spine.retheme_child_visits() <= 512,
                "unchanged ranges were walked"
            );
            assert_eq!(
                snapshot.deferred_height(id),
                Some(old_height),
                "published snapshot changed"
            );
            let fresh = compose_window(
                &doc,
                &theme(k),
                ComposeWindow {
                    bottom: 0.0,
                    avail_width: width,
                    ..window
                },
                &metrics(),
            );
            for (id, value) in tree.deferred.iter() {
                assert_eq!(value, fresh.deferred.get(&id).unwrap());
            }
            let reference = FlowSpine::flatten_complete(&tree, window.avail_width, &heights);
            assert!((spine.total_height() - reference.total_height()).abs() < 0.00001);
            for index in [4099, 4100, 4101, 7000] {
                let target = LayoutBoxId::frame(doc.text_leaves()[index]);
                let expected = reference
                    .item_top(reference.collapsed_id(target).unwrap())
                    .unwrap();
                assert!((spine.deferred_top(target).unwrap() - expected).abs() < 0.00001);
            }
        }
        let target = LayoutBoxId::frame(doc.text_leaves()[7000]);
        let top = spine.deferred_top(target).unwrap();
        spine.expand_deferred_for(target);
        assert!(
            (spine.item_top(spine.collapsed_id(target).unwrap()).unwrap() - top).abs() < 0.00001
        );
        assert!(tree.deferred_height(id).unwrap() > old_height);
    }

    #[test]
    fn summaries_follow_history_structure_focus_and_missing_changes() {
        use md_core::doc::Doc;
        use md_core::document::{Command, Sel};
        let mut doc = Doc::new(load_markdown(
            &format!("# title\n\n{}", "**paragraph é€**\n\n".repeat(1200)),
            editor_options(),
        ));
        let window = ComposeWindow {
            top: 0.0,
            bottom: 0.0,
            avail_width: 330.0,
        };
        let mut tree = compose_window(&doc.document, &theme(1.0), window, &metrics());
        let first = doc.text_leaves()[1];
        let middle = doc.text_leaves()[600];
        for step in 0..8 {
            match step {
                0 => {
                    doc.apply(
                        Sel::collapsed(Caret {
                            block: middle,
                            offset: 2,
                        }),
                        Command::Insert {
                            text: "long é€ ".repeat(50),
                        },
                    );
                }
                1 => {
                    doc.undo().unwrap();
                }
                2 => {
                    doc.redo().unwrap();
                }
                3 => {
                    doc.document.split_leaf(first, 3);
                }
                4 => {
                    doc.document.retarget_inline_focus_biased(
                        Caret {
                            block: first,
                            offset: 1,
                        },
                        FocusBias::Neutral,
                    );
                }
                5 => {
                    doc.document.replace_text(middle, 0..0, "missed update ");
                }
                6 => {
                    doc.document.replace_text(first, 0..0, "later update ");
                }
                _ => {
                    doc.document.retarget_inline_focus_biased(
                        Caret {
                            block: middle,
                            offset: 0,
                        },
                        FocusBias::Neutral,
                    );
                }
            }
            let changes = doc.take_changes();
            // Step 5 deliberately drops a change set; step 6 must recover it.
            if step == 5 {
                continue;
            }
            super::super::sync_layout(&mut tree, &doc.document, &changes, &theme(1.0));
            retheme(&mut tree, &doc.document, &theme(1.0), metrics());
            let fresh = compose_window(&doc.document, &theme(1.0), window, &metrics());
            for (id, value) in tree.deferred.iter() {
                assert_eq!(
                    value,
                    fresh.deferred.get(&id).unwrap(),
                    "step {step}, {id:?}"
                );
            }
        }
    }
    #[test]
    fn mixed_recipes_share_inputs_and_follow_nested_edits_history_and_preview() {
        use md_core::doc::Doc;
        use md_core::document::{Command, Sel};
        let mut doc = Doc::new(load_markdown(&CONTENT.repeat(100), editor_options()));
        let window = ComposeWindow {
            top: 0.0,
            bottom: 0.0,
            avail_width: 330.0,
        };
        let mut tree = compose_window(&doc.document, &theme(1.0), window, &metrics());
        let quote_leaf = doc
            .document
            .text_leaves()
            .into_iter()
            .find(|&block| {
                let id = doc.document.live_id(block).unwrap();
                doc.document.arena.get(id).unwrap().parent.is_some_and(|p| {
                    doc.document.arena.get(p).unwrap().kind == BlockKind::BlockQuote
                })
            })
            .unwrap();
        let image = doc
            .document
            .text_leaves()
            .into_iter()
            .find(|&block| doc.kind(block) == Some(BlockKind::Image))
            .unwrap();
        for step in 0..7 {
            match step {
                1 => {
                    doc.apply(
                        Sel::collapsed(Caret {
                            block: quote_leaf,
                            offset: 2,
                        }),
                        Command::Insert {
                            text: "changed é€ ".repeat(30),
                        },
                    );
                }
                2 => {
                    doc.undo().unwrap();
                }
                3 => {
                    doc.redo().unwrap();
                }
                4 => {
                    doc.document.split_leaf(quote_leaf, 4);
                }
                5 => {
                    doc.document.retarget_inline_focus_biased(
                        Caret {
                            block: image,
                            offset: 0,
                        },
                        FocusBias::Neutral,
                    );
                }
                6 => {
                    doc.document.retarget_inline_focus_biased(
                        Caret {
                            block: quote_leaf,
                            offset: 0,
                        },
                        FocusBias::Neutral,
                    );
                }
                _ => {}
            }
            let changes = doc.take_changes();
            super::super::sync_layout(&mut tree, &doc.document, &changes, &theme(1.0));
            for (width, scale, zero) in
                [(330.0, 0.8, true), (120.0, 1.25, false), (700.0, 1.0, true)]
            {
                let mut themed = theme(scale);
                themed.doc_lead_zero = zero;
                themed.list_item_lead_zero = zero;
                let mut measured = metrics();
                measured.line_height *= scale;
                measured.em_width *= scale;
                tree.set_lazy_viewport(width);
                retheme(&mut tree, &doc.document, &themed, measured);
                assert!(
                    tree.deferred.estimate_count() < 60,
                    "mixed document lost sharing: {}",
                    tree.deferred.estimate_count()
                );
                let fresh = compose_window(
                    &doc.document,
                    &themed,
                    ComposeWindow {
                        avail_width: width,
                        ..window
                    },
                    &measured,
                );
                for (id, value) in tree.deferred.iter() {
                    assert_eq!(
                        value,
                        fresh.deferred.get(&id).unwrap(),
                        "step {step}, {id:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn oversized_mixed_recipe_keeps_the_exact_iterative_fallback() {
        let source = (0..200)
            .map(|i| format!("> paragraph {i}\n>\n"))
            .collect::<String>();
        let doc = load_markdown(&source, editor_options());
        let window = ComposeWindow {
            top: 0.0,
            bottom: 0.0,
            avail_width: 330.0,
        };
        let mut tree = compose_window(&doc, &theme(1.0), window, &metrics());
        let quote = doc.arena.children(doc.root).next().unwrap();
        assert!(
            super::super::estimate::RecipeBuilder::default()
                .recipe(&doc, quote, &tree.lazy.as_ref().unwrap().text_widths)
                .is_none()
        );
        for k in [0.8, 1.25, 1.0] {
            retheme(&mut tree, &doc, &theme(k), metrics());
            let fresh = compose_window(&doc, &theme(k), window, &metrics());
            for (id, value) in tree.deferred.iter() {
                assert_eq!(value, fresh.deferred.get(&id).unwrap());
            }
        }
    }
}
