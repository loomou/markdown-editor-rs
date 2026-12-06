//! The document owns the incremental index, so renderer change consumption
//! cannot invalidate the status bar's line prefixes.
use md_core::doc::Doc;

pub(super) struct LineIndex;

impl LineIndex {
    pub(super) fn before(&mut self, doc: &Doc, block: u32) -> usize {
        doc.document.display_lines_before(block)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use md_core::document::{Caret, Command, Sel, editor_options, load_markdown};

    fn expected(doc: &Doc, target: u32) -> usize {
        let mut lines = 0;
        doc.for_each_text_leaf(|id, text| {
            if id == target {
                return false;
            }
            lines += text.bytes().filter(|&b| b == b'\n').count() + 1;
            true
        });
        lines
    }

    #[test]
    fn navigation_and_text_edits_reuse_the_prefix() {
        let mut doc = Doc::new(load_markdown(&"a\nb\n\n".repeat(1000), editor_options()));
        let leaves = doc.text_leaves();
        let mut index = LineIndex;
        assert_eq!(index.before(&doc, leaves[0]), 0);
        for &block in leaves.iter().rev() {
            assert_eq!(index.before(&doc, block), expected(&doc, block));
        }
        assert_eq!(index.before(&doc, leaves[999]), 1998);
        assert_eq!(index.before(&doc, leaves[998]), 1996);
        doc.apply(
            Sel::collapsed(Caret {
                block: leaves[0],
                offset: 1,
            }),
            Command::SoftBreak,
        );
        assert_eq!(index.before(&doc, leaves[999]), expected(&doc, leaves[999]));
    }

    #[test]
    fn structure_history_missing_changes_and_new_identity_invalidate_positions() {
        let mut doc = Doc::new(load_markdown(
            "one\ntwo\n\n> three\n>\n> four\n\nlast",
            editor_options(),
        ));
        let mut index = LineIndex;
        let check = |index: &mut LineIndex, doc: &Doc| {
            for block in doc.text_leaves().into_iter().rev() {
                assert_eq!(index.before(doc, block), expected(doc, block));
            }
        };
        check(&mut index, &doc);
        doc.take_changes();
        let first = doc.first_text_leaf().unwrap();
        doc.apply(
            Sel::collapsed(Caret {
                block: first,
                offset: 2,
            }),
            Command::Break,
        );
        check(&mut index, &doc);
        doc.take_changes();
        doc.undo().unwrap();
        check(&mut index, &doc);
        doc.take_changes();
        doc.redo().unwrap();
        doc.take_changes(); // Even consumed notifications must never leave stale lines.
        check(&mut index, &doc);
        let replacement = Doc::new(load_markdown("x\n\ny\nz", editor_options()));
        check(&mut index, &replacement);
    }
}
