//! Native handler-to-present navigation measurements. Query input debounce and
//! OS mouse/keyboard delivery are outside this suite's interval.
use super::Op;
use crate::Shell;
use gpui::{App, WeakEntity, Window};
use md_core::block::BlockKind;
use serde_json::{Value, json};

const LABELS: [&str; 3] = ["NAVBENCH_head", "NAVBENCH_middle", "NAVBENCH_tail"];
const QUERY: &str = "NAVBENCH_";

pub(super) fn targets(shell: &WeakEntity<Shell>, cx: &App) -> Option<[u32; 3]> {
    let shell = shell.upgrade()?;
    let view = shell.read(cx).editor().read(cx);
    let mut targets = [0; 3];
    let mut counts = [0; 3];
    view.state
        .doc
        .document
        .for_each_collapsed_text_leaf(|block, text| {
            if matches!(
                view.state.doc.document.kind(block),
                Some(BlockKind::Heading(_))
            ) {
                for (index, label) in LABELS.iter().enumerate() {
                    if text.contains(label) {
                        targets[index] = block;
                        counts[index] += 1;
                    }
                }
            }
            true
        });
    (counts == [1; 3] && targets.windows(2).all(|p| p[0] < p[1])).then_some(targets)
}

fn target_index(op: Op, rep: usize) -> usize {
    match op {
        Op::SearchFirst | Op::OutlineFirst => 1 + rep % 2,
        Op::SearchNext => (rep + 1) % 3,
        Op::SearchPrevious => (rep + 2) % 3,
        Op::OutlineRepeat => rep % 3,
        _ => unreachable!(),
    }
}

pub(super) fn prepare(
    shell: &WeakEntity<Shell>,
    op: Op,
    rep: usize,
    targets: &[u32; 3],
    window: &mut Window,
    cx: &mut App,
) {
    let shell = shell.upgrade().expect("live benchmark window");
    shell.update(cx, |shell, cx| shell.bench_set_outline(true, cx));
    let editor = shell.read(cx).editor().clone();
    editor.update(cx, |view, cx| {
        match op {
            Op::SearchNext | Op::SearchPrevious => {
                view.set_search_query(QUERY);
                for _ in 0..rep % 3 {
                    view.search_step(1);
                }
            }
            Op::OutlineRepeat => {
                view.clear_search();
                view.jump_to_block(targets[(target_index(op, rep) + 2) % 3]);
            }
            _ => {}
        }
        window.focus(&view.focus, cx);
        cx.notify();
    });
}

pub(super) fn dispatch(
    shell: &WeakEntity<Shell>,
    op: Op,
    rep: usize,
    targets: &[u32; 3],
    window: &mut Window,
    cx: &mut App,
) {
    let shell = shell.upgrade().expect("live benchmark window");
    let editor = shell.read(cx).editor().clone();
    editor.update(cx, |view, cx| {
        match op {
            Op::SearchFirst => view.set_search_query(LABELS[target_index(op, rep)]),
            Op::SearchNext => view.search_step(1),
            Op::SearchPrevious => view.search_step(-1),
            Op::OutlineFirst | Op::OutlineRepeat => {
                super::timeline::require_outline(targets[target_index(op, rep)]);
                // The outline row click uses this same handler and focus/notify.
                view.jump_to_block(targets[target_index(op, rep)]);
                window.focus(&view.focus, cx);
            }
            _ => unreachable!(),
        }
        cx.notify();
    });
}

pub(super) fn evidence(
    shell: &WeakEntity<Shell>,
    op: Op,
    rep: usize,
    targets: &[u32; 3],
    cx: &App,
) -> Value {
    let shell = shell.upgrade().expect("live benchmark window");
    let shell = shell.read(cx);
    let view = shell.editor().read(cx);
    let index = target_index(op, rep);
    let target = targets[index];
    let search = matches!(op, Op::SearchFirst | Op::SearchNext | Op::SearchPrevious);
    let expected_matches = if matches!(op, Op::SearchFirst) { 1 } else { 3 };
    let snapshot = view.state.last_stable.as_ref().map(|frame| &frame.snapshot);
    let visible = snapshot.is_some_and(|snapshot| {
        snapshot.texts.iter().any(|text| {
            text.block == target
                && text.content_origin_device.1 < snapshot.viewport.1
                && text.content_origin_device.1 + text.view_height > 0.0
        })
    });
    let highlighted = snapshot.is_some_and(|snapshot| {
        snapshot.search_active_device.iter().any(|r| {
            r.block == target
                && r.rect.2 > 0.0
                && r.rect.3 > 0.0
                && r.rect.1 < snapshot.viewport.1
                && r.rect.1 + r.rect.3 > 0.0
        })
    });
    let active = view
        .search
        .active
        .and_then(|index| view.search.matches.get(index));
    let selected = active.is_some_and(|m| {
        let range = view.state.doc.visual_range(m.block, m.start..m.end);
        view.state.selection.is_some_and(|(a, b)| {
            a.block == target
                && b.block == target
                && a.offset == range.start
                && b.offset == range.end
        })
    });
    let (outline_current, outline_count) = shell.bench_outline_state();
    let valid = view.state.cursor.block == target
        && visible
        && !view.probe_pending_visual()
        && if search {
            view.search.matches.len() == expected_matches
                && !view.search.capped
                && highlighted
                && selected
                && active.is_some_and(|m| m.block == target)
        } else {
            outline_current == Some(target)
        };
    json!({"valid": valid, "target_block": target, "location": (["head","middle","tail"][index]),
        "visible": visible, "highlighted": highlighted, "selected": selected,
        "matches": view.search.matches.len(), "expected_matches": if search {Some(expected_matches)} else {None},
        "outline_current": outline_current, "outline_count": outline_count,
        "pending_visual": view.probe_pending_visual(), "requested_scroll": view.state.scroll,
        "resolved_scroll": view.state.resolved_top, "reveal": view.search.reveal,
        "target_top": view.state.incremental.as_ref().and_then(|engine| engine.content_top(target)),
        "follow_line": view.state.resolved_top + view.follow_line_slack(),
        "snapshot_scroll": snapshot.map(|s| s.scroll),
        "visible_blocks": snapshot.map(|s| s.texts.iter().map(|t| t.block).collect::<Vec<_>>()),
        "endpoint": "handler_to_settled_present", "input_debounce_included": false})
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, px, size};
    use md_core::{
        doc::Doc,
        document::{editor_options, load_markdown},
    };

    fn settle(cx: &mut gpui::VisualTestContext) {
        // The test platform does not advance native frame callbacks while
        // parked. Drive followup frames just as the native observer does.
        for _ in 0..8 {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
    }

    #[gpui::test]
    fn navigation_reaches_remote_headings_with_correct_search_and_outline(cx: &mut TestAppContext) {
        let mut source = String::new();
        for (index, label) in LABELS.iter().enumerate() {
            let marker = "#".repeat([4, 1, 4][index]);
            source.push_str(&format!("{marker} {label} €🙂\n\n"));
            source
                .push_str(&format!("paragraph {index} text\n\n> quote\n\n- list\n\n").repeat(550));
        }
        let (shell, cx) = cx.add_window_view(|_, cx| {
            Shell::new(Doc::new(load_markdown(&source, editor_options())), cx)
        });
        cx.simulate_resize(size(px(1000.0), px(700.0)));
        cx.update(|_, app| {
            shell
                .read(app)
                .editor()
                .clone()
                .update(app, |view, _| view.stop_blink())
        });
        settle(cx);
        let weak = shell.downgrade();
        let targets = cx.update(|_, app| targets(&weak, app)).unwrap();
        for op in [
            Op::SearchFirst,
            Op::SearchNext,
            Op::SearchPrevious,
            Op::OutlineFirst,
            Op::OutlineRepeat,
        ] {
            for rep in 0..3 {
                if op.resets() {
                    cx.update(|_, app| {
                        shell.read(app).editor().clone().update(app, |view, cx| {
                            view.replace_document(
                                Doc::new(load_markdown(&source, editor_options())),
                                cx,
                            );
                            view.stop_blink();
                            cx.notify();
                        });
                    });
                    settle(cx);
                }
                cx.update(|window, app| prepare(&weak, op, rep, &targets, window, app));
                settle(cx);
                cx.update(|window, app| dispatch(&weak, op, rep, &targets, window, app));
                settle(cx);
                let evidence = cx.update(|_, app| evidence(&weak, op, rep, &targets, app));
                assert_eq!(
                    evidence["valid"],
                    true,
                    "{} rep={rep}: {evidence}",
                    op.name()
                );
            }
        }
    }

    #[gpui::test]
    fn remote_navigation_survives_edits_resize_theme_and_sidebar_changes(cx: &mut TestAppContext) {
        use md_core::document::Command;
        use md_theme::{DocumentTheme, LineBreakMode};

        let mut source = String::new();
        for (index, label) in LABELS.iter().enumerate() {
            let marker = "#".repeat([4, 1, 4][index]);
            source.push_str(&format!("{marker} {label} €🙂\n\n"));
            source.push_str(&"paragraph text **bold** text\n\n> quote\n\n- list\n\n".repeat(550));
        }
        let (shell, cx) = cx.add_window_view(|_, cx| {
            Shell::new(Doc::new(load_markdown(&source, editor_options())), cx)
        });
        cx.simulate_resize(size(px(1100.0), px(700.0)));
        cx.update(|_, app| {
            shell
                .read(app)
                .editor()
                .clone()
                .update(app, |view, _| view.stop_blink())
        });
        settle(cx);
        let weak = shell.downgrade();
        let targets = cx.update(|_, app| targets(&weak, app)).unwrap();
        for (rep, width) in [960.0, 1200.0, 1050.0].into_iter().enumerate() {
            cx.update(|_, app| {
                shell.update(app, |shell, cx| shell.bench_set_outline(false, cx));
                shell.read(app).editor().clone().update(app, |view, cx| {
                    view.clear_search();
                    view.jump_to_block(targets[0]);
                    view.apply_cmd(Command::Insert {
                        text: "edited text ".repeat(30),
                    });
                    let mut theme = DocumentTheme::one_light();
                    theme.edge_scale = if rep == 1 { 1.25 } else { 0.8 };
                    theme.line_break.mode = if rep == 2 {
                        LineBreakMode::Justify
                    } else {
                        LineBreakMode::Greedy
                    };
                    view.set_theme(theme, cx);
                    cx.notify();
                });
            });
            cx.simulate_resize(size(px(width), px(700.0)));
            settle(cx);
            // Search while the sidebar is closed, then reopen it for outline jumps.
            cx.update(|window, app| dispatch(&weak, Op::SearchFirst, rep, &targets, window, app));
            settle(cx);
            let search = cx.update(|_, app| evidence(&weak, Op::SearchFirst, rep, &targets, app));
            assert_eq!(search["valid"], true, "closed sidebar rep={rep}: {search}");
            for op in [Op::OutlineRepeat, Op::SearchNext, Op::SearchPrevious] {
                cx.update(|window, app| prepare(&weak, op, rep, &targets, window, app));
                settle(cx);
                cx.update(|window, app| dispatch(&weak, op, rep, &targets, window, app));
                settle(cx);
                let state = cx.update(|_, app| evidence(&weak, op, rep, &targets, app));
                assert_eq!(state["valid"], true, "{} rep={rep}: {state}", op.name());
            }
        }
    }
}
