use super::EditorView;
use gpui::{Context, Priority, Task};
use md_content::shaper::HighlightLanguage;

#[derive(Default)]
pub(super) struct HighlightJobs {
    queue: Vec<HighlightLanguage>,
    warm: Option<Vec<HighlightLanguage>>,
    task: Option<Task<()>>,
    // Cleared only by a frame containing the final colors, not by worker completion.
    visible: Vec<HighlightLanguage>,
}

impl HighlightJobs {
    #[cfg(any(test, feature = "bench-support"))]
    pub(super) fn pending_visual(&self) -> bool {
        !self.visible.is_empty()
    }
}

impl EditorView {
    pub(super) fn schedule_highlights(
        &mut self,
        requests: Vec<HighlightLanguage>,
        visible: impl Iterator<Item = HighlightLanguage>,
        cx: &mut Context<'_, Self>,
    ) {
        let mut queue = Vec::new();
        // Visible colors take priority over configurations encountered during layout.
        for lang in visible {
            if !queue.contains(&lang) {
                queue.push(lang);
            }
        }
        self.highlights.visible.clone_from(&queue);
        for lang in requests {
            if !queue.contains(&lang) {
                queue.push(lang);
            }
        }
        // Snapshot only this document's known languages once, after its first
        // prepaint. Later frames scan at most 14 tokens, not the document map.
        // The actual query compilation remains on background workers.
        let known = &self.doc_maps.block_code_lang;
        let warm = self.highlights.warm.get_or_insert_with(|| {
            let mut languages = Vec::new();
            for name in known.values() {
                if let Some(lang) = HighlightLanguage::for_name(name)
                    && !lang.is_initialized()
                    && !languages.contains(&lang)
                {
                    languages.push(lang);
                }
            }
            languages
        });
        for &lang in warm.iter() {
            if !lang.is_initialized() && !queue.contains(&lang) {
                queue.push(lang);
            }
        }
        self.highlights.queue = queue;
        if self.highlights.task.is_some() || self.highlights.queue.is_empty() {
            return;
        }
        let doc_id = self.state.doc.identity();
        self.highlights.task = Some(cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |v, _| {
                    if v.state.doc.identity() != doc_id {
                        return None;
                    }
                    if v.highlights.queue.is_empty() {
                        v.highlights.task = None;
                        None
                    } else {
                        let lang = v.highlights.queue.remove(0);
                        let priority = if v.highlights.visible.contains(&lang) {
                            Priority::Medium
                        } else {
                            Priority::Low
                        };
                        Some((lang, priority))
                    }
                });
                let Ok(Some((lang, priority))) = next else {
                    break;
                };
                // At most one compilation per view at a time. The process-wide
                // OnceLock also deduplicates concurrent windows without UI locking.
                cx.background_executor()
                    .spawn_with_priority(priority, async move { lang.prepare() })
                    .await;
                let updated = this.update(cx, |v, cx| {
                    if v.state.doc.identity() != doc_id {
                        return false;
                    }
                    v.highlights.queue.retain(|&queued| queued != lang);
                    if let Some(warm) = &mut v.highlights.warm {
                        warm.retain(|&queued| queued != lang);
                    }
                    // Colors do not affect metrics. Keep layout, caret, selection,
                    // and unrelated artifacts; readiness changes only syntax keys.
                    if v.highlights.visible.contains(&lang) {
                        cx.notify();
                    }
                    true
                });
                if !matches!(updated, Ok(true)) {
                    break;
                }
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext};
    use md_core::doc::Doc;
    use md_core::document::{editor_options, load_markdown};
    use md_theme::DocumentTheme;
    use std::{cell::Cell, rc::Rc};

    fn observe(
        view: &gpui::Entity<EditorView>,
        cx: &TestAppContext,
    ) -> (Rc<Cell<usize>>, gpui::Subscription) {
        let count = Rc::new(Cell::new(0));
        let output = count.clone();
        let subscription =
            cx.update(|app| app.observe(view, move |_, _| count.set(count.get() + 1)));
        (output, subscription)
    }

    fn editor(cx: &mut TestAppContext) -> gpui::Entity<EditorView> {
        cx.new(|cx| {
            EditorView::new(
                Doc::new(load_markdown("body\n", editor_options())),
                DocumentTheme::one_dark(),
                cx,
            )
        })
    }

    #[gpui::test]
    fn each_waiting_view_is_notified_and_completion_waits_for_colored_paint(
        cx: &mut TestAppContext,
    ) {
        let a = editor(cx);
        let b = editor(cx);
        let (changes_a, _a) = observe(&a, cx);
        let (changes_b, _b) = observe(&b, cx);
        let lang = HighlightLanguage::for_name("typescript").unwrap();
        for view in [&a, &b] {
            view.update(cx, |v, cx| {
                v.schedule_highlights(vec![lang], [lang].into_iter(), cx);
                assert!(v.highlights.pending_visual());
                #[cfg(feature = "bench-support")]
                assert!(v.probe_pending_visual());
            });
        }
        cx.run_until_parked();
        assert!(lang.is_initialized());
        assert!(changes_a.get() > 0);
        assert!(changes_b.get() > 0);
        for view in [&a, &b] {
            view.update(cx, |v, cx| {
                assert!(v.highlights.task.is_none());
                assert!(
                    v.highlights.pending_visual(),
                    "compilation is not a painted response"
                );
                v.schedule_highlights(Vec::new(), std::iter::empty(), cx);
                assert!(!v.highlights.pending_visual());
                assert!(v.highlights.task.is_none());
            });
        }
    }

    #[gpui::test]
    fn replacing_document_cancels_old_notifications_and_pending_visual_work(
        cx: &mut TestAppContext,
    ) {
        let view = editor(cx);
        let lang = HighlightLanguage::for_name("rust").unwrap();
        view.update(cx, |v, cx| {
            v.schedule_highlights(vec![lang], [lang].into_iter(), cx);
            v.replace_document(
                Doc::new(load_markdown("replacement\n", editor_options())),
                cx,
            );
            assert!(v.highlights.task.is_none());
            assert!(!v.highlights.pending_visual());
        });
        let (changes, _subscription) = observe(&view, cx);
        cx.run_until_parked();
        assert_eq!(changes.get(), 0);
        view.update(cx, |v, _| assert!(!v.highlights.pending_visual()));
    }

    #[gpui::test]
    fn layout_prefetch_does_not_count_as_visible_work_and_closed_views_are_safe(
        cx: &mut TestAppContext,
    ) {
        let view = editor(cx);
        view.update(cx, |v, cx| {
            let lang = HighlightLanguage::for_name("cpp").unwrap();
            v.schedule_highlights(vec![lang], std::iter::empty(), cx);
            assert!(!v.highlights.pending_visual());
        });
        drop(view);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn document_languages_warm_without_redrawing_unaffected_content(cx: &mut TestAppContext) {
        let view = editor(cx);
        let (changes, _subscription) = observe(&view, cx);
        let lang = HighlightLanguage::for_name("tsx").unwrap();
        view.update(cx, |v, cx| {
            v.doc_maps.block_code_lang = Rc::new(
                [
                    (1, "tsx".to_string()),
                    (2, "tsx".to_string()),
                    (3, "unknown".to_string()),
                ]
                .into(),
            );
            v.schedule_highlights(Vec::new(), std::iter::empty(), cx);
            assert!(!v.highlights.pending_visual());
            assert!(
                v.highlights.queue.len() <= 1,
                "aliases and blocks share one preparation"
            );
        });
        cx.run_until_parked();
        assert!(lang.is_initialized());
        assert_eq!(
            changes.get(),
            0,
            "offscreen compilation must not repaint the window"
        );
        view.update(cx, |v, cx| {
            assert!(v.highlights.task.is_none());
            assert!(v.highlights.warm.is_some());
            v.schedule_highlights(Vec::new(), std::iter::empty(), cx);
            assert!(
                v.highlights.task.is_none(),
                "completed work must not restart each frame"
            );
        });
    }
}
