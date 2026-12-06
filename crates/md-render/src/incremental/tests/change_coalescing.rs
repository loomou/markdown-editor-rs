use super::coalesce_chained_removals;
use md_core::block::{BlockKind, NodeExtra};
use md_core::document::{ChangeSet, DocChange, NodeId};
use std::borrow::Cow;

fn id(index: u32) -> NodeId {
    NodeId::at(index, 1)
}

fn splice(
    parent: u32,
    before: Option<NodeId>,
    removed: Vec<NodeId>,
    inserted: Vec<NodeId>,
) -> DocChange {
    DocChange::TreeSpliced {
        parent: id(parent),
        before,
        removed,
        inserted,
    }
}

fn changes(events: Vec<DocChange>) -> ChangeSet {
    ChangeSet {
        before_revision: 5,
        after_revision: 12,
        changes: events,
    }
}

// An independent sibling-list replay checks both anchor validity and exact
// removal ranges; matching only the final set would miss ordering mistakes.
fn replay(mut children: Vec<NodeId>, events: &ChangeSet) -> Vec<NodeId> {
    for event in &events.changes {
        if let DocChange::TreeSpliced {
            parent,
            before,
            removed,
            inserted,
        } = event
        {
            assert_eq!(*parent, id(0));
            let start = before.map_or(0, |before| {
                children.iter().position(|&n| n == before).unwrap() + 1
            });
            assert_eq!(&children[start..start + removed.len()], removed);
            children.splice(start..start + removed.len(), inserted.iter().copied());
        }
    }
    children
}

#[test]
fn removal_chains_preserve_replay_with_insertions_at_both_ends() {
    for count in 2..=8 {
        let initial: Vec<_> = (1..=count).map(id).collect();
        for start in 0..initial.len() - 1 {
            for end in start + 2..=initial.len() {
                let mut events = vec![splice(0, initial.last().copied(), vec![], vec![id(100)])];
                for pos in (start..end).rev() {
                    events.push(DocChange::TextChanged {
                        node: initial[pos],
                        old_revision: 1,
                        new_revision: 2,
                        range: 0..1,
                        deleted: "x".into(),
                        inserted: String::new(),
                    });
                    events.push(splice(
                        0,
                        pos.checked_sub(1).map(|i| initial[i]),
                        vec![initial[pos]],
                        vec![],
                    ));
                }
                events.push(splice(
                    0,
                    start.checked_sub(1).map(|i| initial[i]),
                    vec![],
                    vec![id(101), id(102)],
                ));
                let original = changes(events);
                let merged = coalesce_chained_removals(&original);
                assert!(matches!(merged, Cow::Owned(_)));
                assert_eq!(merged.before_revision, original.before_revision);
                assert_eq!(merged.after_revision, original.after_revision);
                assert_eq!(
                    replay(initial.clone(), &original),
                    replay(initial.clone(), &merged)
                );
                assert_eq!(
                    merged
                        .changes
                        .iter()
                        .filter(|e| matches!(e, DocChange::TreeSpliced { .. }))
                        .count(),
                    3
                );
                let texts = |set: &ChangeSet| {
                    set.changes
                        .iter()
                        .filter(|e| matches!(e, DocChange::TextChanged { .. }))
                        .cloned()
                        .collect::<Vec<_>>()
                };
                assert_eq!(texts(&merged), texts(&original));
            }
        }
    }
}

#[test]
fn insertions_between_chains_preserve_their_position() {
    let original = changes(vec![
        splice(0, Some(id(4)), vec![id(5)], vec![]),
        splice(0, Some(id(3)), vec![id(4)], vec![]),
        splice(0, Some(id(3)), vec![], vec![id(7)]),
        splice(0, Some(id(2)), vec![id(3)], vec![]),
        splice(0, Some(id(1)), vec![id(2)], vec![]),
    ]);
    let merged = coalesce_chained_removals(&original);
    assert_eq!(merged.changes.len(), 3);
    assert_eq!(merged.changes[1], original.changes[2]);
    let expected = vec![id(1), id(7), id(6)];
    assert_eq!(replay((1..=6).map(id).collect(), &original), expected);
    assert_eq!(replay((1..=6).map(id).collect(), &merged), expected);
}

#[test]
fn removal_chains_do_not_cross_structural_or_attribute_barriers() {
    for barrier in [
        splice(0, Some(id(2)), vec![], vec![id(8)]),
        splice(0, Some(id(2)), vec![id(4)], vec![id(8)]),
        splice(20, None, vec![id(21)], vec![]),
        DocChange::DocumentReplaced,
        DocChange::AttrsChanged {
            node: id(0),
            old_kind: BlockKind::Paragraph,
            new_kind: BlockKind::Heading(1),
            old_extra: NodeExtra::None,
            new_extra: NodeExtra::None,
        },
    ] {
        let original = changes(vec![
            splice(0, Some(id(2)), vec![id(3)], vec![]),
            barrier,
            splice(0, Some(id(1)), vec![id(2)], vec![]),
        ]);
        assert!(matches!(
            coalesce_chained_removals(&original),
            Cow::Borrowed(_)
        ));
    }
}

#[test]
fn unrelated_or_reused_node_ids_do_not_form_a_removal_chain() {
    for next in [
        splice(0, Some(id(4)), vec![id(5)], vec![]),
        splice(20, Some(id(1)), vec![id(2)], vec![]),
        splice(0, Some(id(1)), vec![NodeId::at(2, 2)], vec![]),
    ] {
        let original = changes(vec![splice(0, Some(id(2)), vec![id(3)], vec![]), next]);
        assert!(matches!(
            coalesce_chained_removals(&original),
            Cow::Borrowed(_)
        ));
    }
}
