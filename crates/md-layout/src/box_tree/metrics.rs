use md_core::Px;
use md_core::document::{Document, NodeId};
use std::cell::RefCell;

#[derive(Clone, Copy, Debug)]
struct TextWidth {
    revision: u64,
    generation: u32,
    value: u32,
}

#[derive(Debug)]
pub(crate) struct TextWidths {
    // Loading already computed these widths for generation/revision 1. Keep the
    // allocation intact; only edited or subsequently allocated leaves need stamps.
    loaded: RefCell<Vec<u32>>,
    changed: RefCell<std::collections::HashMap<u32, TextWidth>>,
    #[cfg(test)]
    scans: std::cell::Cell<usize>,
}

impl TextWidths {
    pub(crate) fn new(doc: &Document) -> Self {
        Self {
            loaded: RefCell::new(doc.take_loaded_text_widths().unwrap_or_default()),
            changed: RefCell::new(std::collections::HashMap::new()),
            #[cfg(test)]
            scans: std::cell::Cell::new(0),
        }
    }

    pub(crate) fn get(&self, doc: &Document, id: NodeId) -> u32 {
        let revision = doc
            .arena
            .get(id)
            .expect("live width owner")
            .content_revision;
        if revision == 1 && id.generation.get() == 1 {
            let mut loaded = self.loaded.borrow_mut();
            let slot = id.index as usize;
            if let Some(&width) = loaded.get(slot)
                && width != u32::MAX
            {
                return width;
            }
            let value = self.scan(doc, id);
            if loaded.len() <= slot {
                loaded.resize(slot + 1, u32::MAX);
            }
            loaded[slot] = value;
            return value;
        }
        let mut changed = self.changed.borrow_mut();
        if revision != u64::MAX
            && let Some(entry) = changed.get(&id.index)
            && entry.revision == revision
            && entry.generation == id.generation.get()
        {
            return entry.value;
        }
        let value = self.scan(doc, id);
        changed.insert(
            id.index,
            TextWidth {
                revision,
                generation: id.generation.get(),
                value,
            },
        );
        value
    }

    fn scan(&self, doc: &Document, id: NodeId) -> u32 {
        #[cfg(test)]
        self.scans.set(self.scans.get() + 1);
        doc.display(id)
            .chars()
            .map(|c| if c.is_ascii() { 1 } else { 2 })
            .sum()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LeafMetrics {
    pub line_height: Px,
    pub em_width: Px,
    pub heading1_mult: Px,
    pub heading_mult: Px,
    pub table_row_mult: Px,
    pub mermaid_max_height: Px,
    pub image_placeholder_height: Px,
    pub code_max_height: Px,
    pub math_max_height: Px,
    pub image_max_height: Px,
}

pub(crate) fn estimated_text_width(em_width: Px, text: &str) -> Px {
    let ems: Px = text
        .chars()
        .map(|ch| if ch.is_ascii() { 0.5 } else { 1.0 })
        .sum();
    ems * em_width
}

#[cfg(test)]
mod tests {
    use super::*;
    use md_core::document::{Caret, FocusBias, editor_options, load_markdown};

    #[test]
    fn loaded_widths_need_no_stamps_and_unloaded_widths_remain_compact() {
        use md_core::document::load_markdown_owned;
        let source = "plain é€ **bold** 😀\n\n".repeat(2048);
        for prepared in [true, false] {
            let mut doc = if prepared {
                load_markdown_owned(source.clone(), editor_options())
            } else {
                load_markdown(&source, editor_options())
            };
            let widths = TextWidths::new(&doc);
            let leaves = doc.text_leaves();
            for &block in &leaves {
                let id = doc.live_id(block).unwrap();
                assert_eq!(
                    f64::from(widths.get(&doc, id)),
                    estimated_text_width(2.0, doc.display(id))
                );
            }
            assert_eq!(widths.scans.get(), if prepared { 0 } else { leaves.len() });
            assert!(widths.changed.borrow().is_empty());
            let scanned = widths.scans.get();
            doc.replace_text(leaves[100], 0..0, "new ");
            for block in leaves {
                let id = doc.live_id(block).unwrap();
                assert_eq!(
                    f64::from(widths.get(&doc, id)),
                    estimated_text_width(2.0, doc.display(id))
                );
            }
            assert_eq!(widths.scans.get(), scanned + 1);
            assert_eq!(widths.changed.borrow().len(), 1);
        }
    }

    #[test]
    fn saturated_revisions_never_reuse_a_width() {
        let mut doc = load_markdown("plain", editor_options());
        let id = doc.live_id(doc.first_text_leaf().unwrap()).unwrap();
        let widths = TextWidths::new(&doc);
        doc.arena.get_mut(id).unwrap().content_revision = u64::MAX;
        widths.get(&doc, id);
        widths.get(&doc, id);
        assert_eq!(widths.scans.get(), 2);
    }

    #[test]
    fn editing_one_leaf_preserves_other_loaded_widths_through_history() {
        use md_core::doc::Doc;
        use md_core::document::{Command, Sel};
        let mut doc = Doc::new(md_core::document::load_markdown_owned(
            "first é€\n\nuntouched **bold**\n\nlast 😀".into(),
            editor_options(),
        ));
        let leaves = doc.document.text_leaves();
        let widths = TextWidths::new(&doc.document);
        let check = |doc: &Doc| {
            for &block in &leaves {
                let id = doc.document.live_id(block).unwrap();
                assert_eq!(
                    f64::from(widths.get(&doc.document, id)),
                    estimated_text_width(2.0, doc.document.display(id))
                );
            }
        };
        check(&doc);
        let scans = widths.scans.get();
        let sel = Sel::collapsed(Caret {
            block: leaves[0],
            offset: 1,
        });
        doc.apply(
            sel,
            Command::Insert {
                text: "changed é€".into(),
            },
        );
        check(&doc);
        assert_eq!(widths.scans.get(), scans + 1);
        doc.undo().unwrap();
        check(&doc);
        assert_eq!(widths.scans.get(), scans + 2);
        doc.redo().unwrap();
        check(&doc);
        assert_eq!(widths.scans.get(), scans + 3);
    }

    #[test]
    fn cached_widths_follow_inline_focus_and_text_edits() {
        let mut doc = load_markdown("**strong é€😀**\n\nplain\n", editor_options());
        let ids = doc.text_leaves();
        let widths = TextWidths::new(&doc);
        let width = |doc: &Document, block| {
            let id = doc.live_id(block).unwrap();
            let value = widths.get(doc, id);
            assert_eq!(f64::from(value), estimated_text_width(2.0, doc.display(id)));
            value
        };
        let collapsed = width(&doc, ids[0]);
        doc.retarget_inline_focus_biased(
            Caret {
                block: ids[0],
                offset: 2,
            },
            FocusBias::Neutral,
        );
        assert!(width(&doc, ids[0]) > collapsed);
        doc.retarget_inline_focus_biased(
            Caret {
                block: ids[1],
                offset: 0,
            },
            FocusBias::Neutral,
        );
        assert_eq!(width(&doc, ids[0]), collapsed);
        doc.replace_text(ids[0], 0..0, "longer é€ ");
        assert!(width(&doc, ids[0]) > collapsed);
    }
}
