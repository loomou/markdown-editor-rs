use super::{CursorMotion, EditorView, WellHeadHit};
use gpui::{ClipboardItem, Context};
use md_core::Px;
use md_core::block::{BlockId, BlockKind};
use md_core::doc::Cursor;
use md_core::document::{Command, PasteIntent, Sel};

pub(super) fn hosts_plain_text_paste(kind: Option<BlockKind>) -> bool {
    matches!(
        kind,
        Some(
            BlockKind::CodeBlock
                | BlockKind::MetadataBlock
                | BlockKind::Mermaid
                | BlockKind::Math
                | BlockKind::TableCell
                | BlockKind::Image
        )
    )
}

impl EditorView {
    pub(crate) fn copy(&mut self, cx: &mut Context<'_, Self>) {
        let Some((anchor, head)) = self.state.selection else {
            return;
        };
        #[cfg(feature = "bench-support")]
        let copy_started = std::time::Instant::now();
        let md = self.state.doc.copy_markdown(Sel { anchor, head });
        if md.is_empty() {
            return;
        }
        #[cfg(feature = "bench-support")]
        crate::interact_probe::note_clipboard_write(md.len());
        #[cfg(feature = "bench-support")]
        let write_started = std::time::Instant::now();
        cx.write_to_clipboard(ClipboardItem::new_string(md));
        #[cfg(feature = "bench-support")]
        {
            let write = write_started.elapsed();
            let copy = copy_started.elapsed();
            crate::interact_probe::record_clip_write(write);
            crate::interact_probe::record_copy_body(copy);
        }
    }

    pub(super) fn copy_well_source(&mut self, block: BlockId, cx: &mut Context<'_, Self>) {
        let end = self.state.doc.caret_text(block).map_or(0, |t| t.len());
        let md = self.state.doc.copy_markdown(Sel {
            anchor: Cursor { block, offset: 0 },
            head: Cursor { block, offset: end },
        });
        if !md.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(md));
        }
        self.well_copy_done = Some(block);
        self.well_copy_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |v, cx| {
                if v.well_copy_done == Some(block) {
                    v.well_copy_done = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn hover_well_copy(
        &mut self,
        heads: &[WellHeadHit],
        pos: (Px, Px),
        cx: &mut Context<'_, Self>,
    ) {
        let hit = heads
            .iter()
            .copied()
            .find(|h| h.contains(pos.0, pos.1))
            .map(|h| h.id);
        if self.well_copy_hover != hit {
            self.well_copy_hover = hit;
            cx.notify();
        }
    }

    pub(crate) fn cut(&mut self, cx: &mut Context<'_, Self>) {
        if self.state.selection.is_none() {
            return;
        }
        self.copy(cx);
        self.apply_cmd(Command::DeleteBackward);
        self.note_edit(cx);
    }

    pub(crate) fn paste(&mut self, cx: &mut Context<'_, Self>) {
        #[cfg(feature = "bench-support")]
        let read_started = std::time::Instant::now();
        let Some(text) = cx.read_from_clipboard().and_then(|it| it.text()) else {
            return;
        };
        #[cfg(feature = "bench-support")]
        let read = read_started.elapsed();
        if text.is_empty() {
            return;
        }
        #[cfg(feature = "bench-support")]
        let apply_started = std::time::Instant::now();
        let host = self.paste_host();
        #[cfg(feature = "bench-support")]
        crate::interact_probe::record_paste_host(apply_started.elapsed());
        let intent = if hosts_plain_text_paste(host) {
            PasteIntent::PlainText
        } else {
            PasteIntent::IndependentFragment
        };
        self.apply_cmd(Command::Paste { text, intent });
        #[cfg(feature = "bench-support")]
        let apply = apply_started.elapsed();
        #[cfg(feature = "bench-support")]
        let note_started = std::time::Instant::now();
        self.note_edit(cx);
        #[cfg(feature = "bench-support")]
        crate::interact_probe::record_paste_phases(read, apply, note_started.elapsed());
    }

    pub(crate) fn select_all(&mut self) {
        let Some(sel) = self.state.doc.whole_document_sel() else {
            return;
        };
        let follow = self.follow_caret;
        self.select_anchor = Some(sel.anchor);
        self.place_cursor(sel.head, CursorMotion::Extend);
        self.follow_caret = follow;
    }

    pub(super) fn paste_host(&self) -> Option<BlockKind> {
        let sel = self.editing_sel();
        if sel.anchor.block == sel.head.block {
            return self.state.doc.kind(sel.head.block);
        }
        let doc = &self.state.doc;
        let anchor = doc
            .kind(sel.anchor.block)
            .filter(|kind| kind.is_text_leaf());
        let head = doc.kind(sel.head.block).filter(|kind| kind.is_text_leaf());
        let first = match (anchor, head) {
            // Preserve the leaf-list fallback for textless selection endpoints:
            // a missing anchor selected the first leaf; a missing head the last.
            (None, _) => doc.kind(doc.first_text_leaf()?),
            (Some(kind), None) => Some(kind),
            // Only the kind is needed. Equal kinds need no document-order query,
            // including selections spanning many blocks in a large document.
            (Some(a), Some(h)) if a == h => Some(a),
            (Some(a), Some(h)) => Some(
                if doc
                    .document
                    .cmp_reading_order(sel.anchor.block, sel.head.block)
                    .is_gt()
                {
                    h
                } else {
                    a
                },
            ),
        };
        match first {
            Some(BlockKind::TableCell) => Some(BlockKind::Paragraph),
            other => other,
        }
    }
}
