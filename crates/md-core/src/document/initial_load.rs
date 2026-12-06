use super::{Document, NodeId};
use crate::block::NodeExtra;

/// Storage transferred to the status bar once, before it starts folding edits.
/// Slots use `NodeId::index`; a zero generation denotes an uncounted slot.
#[derive(Clone, Default)]
pub struct LoadedTextCounts {
    pub words: Vec<u32>,
    pub chars: Vec<u32>,
    pub(crate) lines: Option<Vec<u32>>,
    pub generation: Vec<u32>,
    pub total_words: usize,
    pub total_chars: usize,
}

impl LoadedTextCounts {
    pub(crate) fn record(&mut self, node: NodeId, text: &str) -> u32 {
        let slot = node.index as usize;
        if self.generation.len() <= slot {
            self.words.resize(slot + 1, 0);
            self.chars.resize(slot + 1, 0);
            self.generation.resize(slot + 1, 0);
        }
        if let Some(lines) = self.lines.as_mut()
            && lines.len() <= slot
        {
            lines.resize(slot + 1, 0);
        }
        self.forget(node);
        let mut words = 0;
        let mut chars = 0;
        let mut ascii_chars = 0;
        let mut in_word = false;
        for ch in text.chars() {
            chars += 1;
            ascii_chars += u32::from(ch.is_ascii());
            let word = !ch.is_whitespace();
            words += usize::from(word && !in_word);
            in_word = word;
        }
        self.words[slot] = words as u32;
        self.chars[slot] = chars as u32;
        if let Some(counts) = self.lines.as_mut() {
            // A byte count can be vectorized independently of Unicode word
            // and character classification. Do not add another dependency to
            // that per-scalar loop; LF is a single-byte UTF-8 character.
            counts[slot] = text.bytes().filter(|&byte| byte == b'\n').count() as u32 + 1;
        }
        self.generation[slot] = node.generation.get();
        self.total_words += words;
        self.total_chars += chars;
        // ASCII takes half an em; every other scalar takes one em. This is
        // bounded by the display byte length, just like the leaf's offsets.
        (chars as u32 - ascii_chars) * 2 + ascii_chars
    }

    pub(crate) fn forget(&mut self, node: NodeId) {
        let slot = node.index as usize;
        if self.generation.get(slot).copied() != Some(node.generation.get()) {
            return;
        }
        self.total_words -= self.words[slot] as usize;
        self.total_chars -= self.chars[slot] as usize;
        self.words[slot] = 0;
        self.chars[slot] = 0;
        if let Some(lines) = self.lines.as_mut().and_then(|lines| lines.get_mut(slot)) {
            *lines = 0;
        }
        self.generation[slot] = 0;
    }
}

#[derive(Default)]
pub(crate) struct InitialLoadBuilder {
    pub counts: LoadedTextCounts,
    pub text_widths: Vec<u32>,
    pub resource_nodes: Vec<NodeId>,
}

impl InitialLoadBuilder {
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        // The summary uses arena indices, including the unused zero slot.
        let capacity = if capacity == 0 { 0 } else { capacity + 1 };
        Self {
            counts: LoadedTextCounts {
                words: Vec::with_capacity(capacity),
                chars: Vec::with_capacity(capacity),
                lines: Some(Vec::with_capacity(capacity)),
                generation: Vec::with_capacity(capacity),
                ..Default::default()
            },
            text_widths: Vec::with_capacity(capacity),
            resource_nodes: Vec::new(),
        }
    }
}

pub(crate) fn is_resource(extra: NodeExtra) -> bool {
    extra.image_dest().is_some()
        || matches!(extra, NodeExtra::CodeFence { .. })
        || extra.front_matter_marker().is_some()
}

#[derive(Clone)]
pub(crate) struct InitialLoad {
    revision: u64,
    structure_epoch: u64,
    pub counts: Option<LoadedTextCounts>,
    pub text_widths: Option<Vec<u32>>,
    extras: Option<Vec<(u32, NodeExtra)>>,
}

impl Document {
    pub(crate) fn install_initial_load(&mut self, mut prepared: InitialLoadBuilder) {
        *self.line_index.get_mut() =
            super::line_index::LineIndex::seeded(self, Some(&prepared.counts));
        // Only the document index retains line weights after loading.
        prepared.counts.lines = None;
        let extras = prepared
            .resource_nodes
            .into_iter()
            .filter_map(|id| {
                let extra = self.arena.get(id)?.extra;
                is_resource(extra).then_some((id.index, extra))
            })
            .collect();
        *self.initial_load.get_mut() = Some(InitialLoad {
            revision: self.revision,
            structure_epoch: self.arena.structure_epoch(),
            counts: Some(prepared.counts),
            text_widths: Some(prepared.text_widths),
            extras: Some(extras),
        });
    }

    pub(crate) fn take_initial_load(&self) -> Option<InitialLoad> {
        self.initial_load.borrow_mut().take().filter(|data| {
            data.revision == self.revision
                && data.structure_epoch == self.arena.structure_epoch()
                && self.focus.is_none()
                && self.block_edit.is_none()
        })
    }

    pub(crate) fn restore_initial_load(&self, mut data: InitialLoad) {
        if data.counts.is_none() && data.extras.is_none() && data.text_widths.is_none() {
            return;
        }
        data.revision = self.revision;
        data.structure_epoch = self.arena.structure_epoch();
        *self.initial_load.borrow_mut() = Some(data);
    }

    /// Returns initial display-text counts once; edits invalidate unconsumed data.
    pub fn take_loaded_text_counts(&self) -> Option<LoadedTextCounts> {
        let mut data = self.take_initial_load()?;
        let counts = data.counts.take();
        self.restore_initial_load(data);
        counts
    }

    /// One-shot estimated widths, in half-em units indexed by block ID. They
    /// share the initial summary's revision guard; the layout owns them after transfer.
    /// These are load-time values: they apply only to nodes still at content
    /// revision 1 and slot generation 1. Later edits/reuse require a fresh width.
    pub fn take_loaded_text_widths(&self) -> Option<Vec<u32>> {
        let mut data = self.take_initial_load()?;
        let widths = data.text_widths.take();
        self.restore_initial_load(data);
        widths
    }

    /// Returns image, code and front-matter metadata without another tree walk.
    pub fn take_loaded_extras(&self) -> Option<Vec<(u32, NodeExtra)>> {
        let mut data = self.take_initial_load()?;
        let extras = data.extras.take();
        self.restore_initial_load(data);
        extras
    }
}

#[cfg(test)]
mod tests {
    use super::is_resource;
    use crate::doc::Doc;
    use crate::document::{editor_options, load_markdown_owned};

    #[test]
    fn large_inline_tree_does_not_reserve_summary_slots_for_inline_nodes() {
        let source = "**a long bold phrase with several words** ".repeat(20_000);
        let doc = load_markdown_owned(source, editor_options());
        let counts = doc.take_loaded_text_counts().expect("initial counts");
        assert_eq!(counts.total_words, 20_000 * 7);
        assert!(counts.words.capacity() <= 4);
        assert!(counts.chars.capacity() <= 4);
        assert!(counts.generation.capacity() <= 4);
        assert!(doc.take_loaded_text_widths().expect("widths").capacity() <= 4);
    }

    #[test]
    fn loaded_summary_matches_tree_after_editor_initialization() {
        for (index, source) in [
            "",
            "---\n\n---\n\nhello\n",
            "\u{feff}---\r\ntitle: €🙂\r\n---\r\n\r\nhello\u{2003}world\r\n\r\n![alt](pic.png)\r\n\r\n```rust\r\nlet n = 1;\r\n```\r\n\r\n<div>HTML text</div>\r\n\r\n\\*escaped\\* &amp; **bold**\r\n\r\n$$\r\nx + y\r\n$$\r\n",
        ]
        .into_iter()
        .enumerate()
        {
            let mut doc = Doc::new(load_markdown_owned(source.into(), editor_options()));
            doc.enable_trailing_blank();
            let doc = &doc.document;
            assert!(!doc.source.starts_with('\u{feff}'));
            assert!(!doc.source.contains('\r'));
            // Status and resource caches may consume their data in either order.
            let (counts, mut extras) = if index % 2 == 0 {
                let counts = doc.take_loaded_text_counts().expect("loaded counts");
                (counts, doc.take_loaded_extras().expect("loaded extras"))
            } else {
                let extras = doc.take_loaded_extras().expect("loaded extras");
                (doc.take_loaded_text_counts().expect("loaded counts"), extras)
            };
            assert_eq!(extras.len(), [0, 1, 3][index]);
            let mut totals = (0, 0);
            let widths = doc.take_loaded_text_widths().expect("loaded text widths");
            doc.for_each_text_leaf(|block, text| {
                let words = text.split_whitespace().count();
                let chars = text.chars().count();
                let id = doc.live_id(block).expect("live leaf");
                assert_eq!(counts.generation[block as usize], id.generation.get());
                assert_eq!(id.generation.get(), 1, "loaded width generation");
                assert_eq!(doc.arena.get(id).unwrap().content_revision, 1, "loaded width revision");
                assert_eq!(counts.words[block as usize] as usize, words);
                assert_eq!(counts.chars[block as usize] as usize, chars);
                let expected: u32 = text.chars().map(|ch| if ch.is_ascii() { 1 } else { 2 }).sum();
                assert_eq!(widths.get(block as usize).copied().unwrap_or(0), expected);
                totals.0 += words;
                totals.1 += chars;
                true
            });
            assert_eq!((counts.total_words, counts.total_chars), totals);
            let mut expected_extras = Vec::new();
            doc.for_each_extra(|block, extra| {
                if is_resource(extra) {
                    expected_extras.push((block, extra));
                }
            });
            extras.sort_unstable_by_key(|(block, _)| *block);
            assert!(counts.lines.is_none(), "filler must not recreate the released scratch array");
            expected_extras.sort_unstable_by_key(|(block, _)| *block);
            assert_eq!(extras, expected_extras);
            assert!(doc.take_loaded_text_counts().is_none());
            assert!(doc.take_loaded_extras().is_none());
            assert!(doc.take_loaded_text_widths().is_none());
        }
    }

    #[test]
    fn editing_discards_unconsumed_loaded_summary() {
        let mut doc = load_markdown_owned("hello world".into(), editor_options());
        let leaf = doc.first_text_leaf().expect("leaf");
        let _ = doc.replace_text(leaf, 0..5, "updated");
        assert_eq!(doc.text_of(leaf), Some("updated world"));
        assert!(doc.take_loaded_text_counts().is_none());
        assert!(doc.take_loaded_extras().is_none());
        assert!(doc.take_loaded_text_widths().is_none());
    }
}
