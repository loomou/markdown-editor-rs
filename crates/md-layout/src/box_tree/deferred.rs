use super::{
    BoxOwner, BoxRole, DeferredBox, EstimateInput, EstimateInputRef, EstimateOp, LayoutBoxId,
};
use std::collections::HashMap;
use std::rc::Rc;

const NONE: u32 = u32::MAX;
const SHARED: u32 = 1 << 31;
const MAX_SUMMARIES: usize = 1024;
pub(crate) const ESTIMATE_PAGE: u32 = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ParagraphLead {
    Normal,
    Document,
    Heading,
}

/// Inputs to the root-paragraph estimator, independent of theme and viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ParagraphEstimate {
    pub width: u32,
    pub lead: ParagraphLead,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct EstimateCache {
    entries: Vec<(EstimateInput, DeferredBox)>,
    paragraphs: HashMap<ParagraphEstimate, u32>,
    subtrees: HashMap<Rc<[EstimateOp]>, u32>,
    last: Option<u32>,
}

impl EstimateCache {
    /// Resolve a borrowed input before estimating or allocating its owned key.
    /// New entries are immediately available to the rest of this refresh.
    pub(crate) fn resolve(
        &mut self,
        input: EstimateInputRef<'_>,
        value: &mut DeferredBox,
        estimate: impl FnOnce(&mut DeferredBox),
    ) -> Option<u32> {
        let cached = self
            .last
            .filter(|&i| self.entries[i as usize].0.as_ref() == input)
            .or_else(|| match input {
                EstimateInputRef::Paragraph(key) => self.paragraphs.get(&key).copied(),
                EstimateInputRef::Subtree(ops) => self.subtrees.get(ops).copied(),
            });
        if let Some(i) = cached {
            let cached = self.entries[i as usize].1;
            debug_assert_eq!(cached.parent, value.parent);
            *value = cached;
            self.last = Some(i);
            return Some(i);
        }
        estimate(value);
        if self.entries.len() == MAX_SUMMARIES {
            return None;
        }
        let i = self.entries.len() as u32;
        let key = match input {
            EstimateInputRef::Paragraph(key) => {
                self.paragraphs.insert(key, i);
                EstimateInput::Paragraph(key)
            }
            EstimateInputRef::Subtree(ops) => {
                let ops: Rc<[EstimateOp]> = ops.into();
                self.subtrees.insert(ops.clone(), i);
                EstimateInput::Subtree(ops)
            }
        };
        self.entries.push((key, *value));
        self.last = Some(i);
        Some(i)
    }
}

/// Direct block/role lookup. Ordinary root paragraphs share estimates; exact
/// released heights and other subtrees retain individual dense entries.
#[derive(Clone, Debug, Default)]
pub(crate) struct DeferredStore {
    dense: Vec<(LayoutBoxId, DeferredBox)>,
    index: [Vec<u32>; 5],
    other: HashMap<LayoutBoxId, u32>,
    summaries: EstimateCache,
    pages: Vec<u64>,
    len: usize,
}

fn slot(id: LayoutBoxId) -> Option<(usize, usize)> {
    let BoxOwner::Block(block) = id.owner else {
        return None;
    };
    if id.local_key != 0 {
        return None;
    }
    let role = match id.role {
        BoxRole::Frame => 0,
        BoxRole::Preview => 1,
        BoxRole::Cell => 2,
        BoxRole::Bar => 3,
        BoxRole::Slot => 4,
    };
    Some((role, block as usize))
}

impl DeferredStore {
    pub(crate) fn len(&self) -> usize {
        self.len
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub(crate) fn reserve(&mut self, additional: usize) {
        self.index[0].reserve(additional);
    }
    fn location(&self, id: &LayoutBoxId) -> Option<u32> {
        let value = match slot(*id) {
            Some((role, block)) => *self.index[role].get(block)?,
            None => *self.other.get(id)?,
        };
        (value != NONE).then_some(value)
    }
    fn set_location(&mut self, id: LayoutBoxId, value: u32) {
        if let Some((role, block)) = slot(id) {
            let index = &mut self.index[role];
            if index.len() <= block {
                index.resize(block + 1, NONE);
            }
            index[block] = value;
        } else if value == NONE {
            self.other.remove(&id);
        } else {
            self.other.insert(id, value);
        }
    }
    fn touch(&mut self, id: LayoutBoxId) {
        if let Some(block) = id.block() {
            let page = (block / ESTIMATE_PAGE) as usize;
            if self.pages.len() <= page {
                self.pages.resize(page + 1, 0);
            }
            self.pages[page] = self.pages[page]
                .checked_add(1)
                .expect("estimate epoch exhausted");
        }
    }
    pub(crate) fn page_version(&self, page: u32) -> u64 {
        self.pages.get(page as usize).copied().unwrap_or(0)
    }
    pub(crate) fn summary_id(&self, id: LayoutBoxId) -> Option<u32> {
        self.location(&id).filter(|p| p & SHARED != 0)
    }
    pub(crate) fn get(&self, id: &LayoutBoxId) -> Option<&DeferredBox> {
        self.location(id).map(|pos| {
            if pos & SHARED != 0 {
                &self.summaries.entries[(pos & !SHARED) as usize].1
            } else {
                &self.dense[pos as usize].1
            }
        })
    }
    pub(crate) fn get_mut(&mut self, id: &LayoutBoxId) -> Option<&mut DeferredBox> {
        let pos = self.location(id)?;
        let pos = if pos & SHARED != 0 {
            let value = self.summaries.entries[(pos & !SHARED) as usize].1;
            self.insert(*id, value);
            self.location(id).expect("detached estimate")
        } else {
            self.touch(*id);
            pos
        };
        Some(&mut self.dense[pos as usize].1)
    }
    pub(crate) fn contains_key(&self, id: &LayoutBoxId) -> bool {
        self.location(id).is_some()
    }
    pub(crate) fn insert(&mut self, id: LayoutBoxId, value: DeferredBox) -> Option<DeferredBox> {
        let old = self.remove(&id);
        let pos = u32::try_from(self.dense.len()).expect("deferred storage exhausted");
        assert!(pos < SHARED);
        self.set_location(id, pos);
        self.dense.push((id, value));
        self.len += 1;
        self.touch(id);
        old
    }
    pub(crate) fn insert_paragraph(
        &mut self,
        id: LayoutBoxId,
        key: ParagraphEstimate,
        mut value: DeferredBox,
    ) {
        let original = value;
        if let Some(group) =
            self.summaries
                .resolve(EstimateInputRef::Paragraph(key), &mut value, |_| {})
        {
            debug_assert_eq!(original, value);
            self.share(id, group);
        } else {
            self.insert(id, value);
        }
    }
    fn share(&mut self, id: LayoutBoxId, group: u32) {
        assert_eq!(id, LayoutBoxId::frame(id.block().expect("root block")));
        self.remove(&id);
        self.set_location(id, group | SHARED);
        self.len += 1;
        self.touch(id);
    }
    pub(crate) fn remove(&mut self, id: &LayoutBoxId) -> Option<DeferredBox> {
        let pos = self.location(id)?;
        let value = if pos & SHARED != 0 {
            self.summaries.entries[(pos & !SHARED) as usize].1
        } else {
            let (_, value) = self.dense.swap_remove(pos as usize);
            if let Some(&(moved, _)) = self.dense.get(pos as usize) {
                self.set_location(moved, pos);
            }
            value
        };
        self.set_location(*id, NONE);
        self.len -= 1;
        self.touch(*id);
        Some(value)
    }
    /// A caller skipped change synchronization. Preserve values while detaching
    /// all shared inputs so the next retheme rechecks the current document.
    pub(crate) fn detach_summaries(&mut self) {
        if self.summaries.entries.is_empty() {
            return;
        }
        for block in 0..self.index[0].len() {
            let pos = self.index[0][block];
            if pos != NONE && pos & SHARED != 0 {
                let value = self.summaries.entries[(pos & !SHARED) as usize].1;
                self.insert(LayoutBoxId::frame(block as u32), value);
            }
        }
        self.summaries.entries.clear();
        self.summaries.paragraphs.clear();
        self.summaries.subtrees.clear();
        self.summaries.last = None;
    }
    pub(crate) fn refresh_summaries(
        &mut self,
        mut estimate: impl FnMut(&EstimateInput, &mut DeferredBox),
    ) {
        for (key, value) in &mut self.summaries.entries {
            estimate(key, value);
        }
    }
    /// Refresh records in place and share each new input immediately. Removing
    /// a shared record moves the last individual into its slot for the next
    /// iteration, without collecting temporary inputs or copying all IDs.
    pub(crate) fn refresh_individuals(
        &mut self,
        mut refresh: impl FnMut(LayoutBoxId, &mut DeferredBox, &mut EstimateCache) -> Option<u32>,
    ) {
        let mut i = 0;
        while let Some((id, value)) = self.dense.get_mut(i) {
            let id = *id;
            if let Some(group) = refresh(id, value, &mut self.summaries) {
                debug_assert_eq!(id, LayoutBoxId::frame(id.block().expect("root block")));
                self.dense.swap_remove(i);
                if let Some(&(moved, _)) = self.dense.get(i) {
                    self.set_location(moved, i as u32);
                }
                self.set_location(id, group | SHARED);
                self.touch(id);
            } else {
                i += 1;
            }
        }
    }
    pub(crate) fn get_with_summary(&self, id: &LayoutBoxId) -> Option<(&DeferredBox, Option<u32>)> {
        let pos = self.location(id)?;
        Some(if pos & SHARED != 0 {
            (
                &self.summaries.entries[(pos & !SHARED) as usize].1,
                Some(pos),
            )
        } else {
            (&self.dense[pos as usize].1, None)
        })
    }
    #[cfg(test)]
    pub(crate) fn estimate_count(&self) -> usize {
        self.dense.len() + self.summaries.entries.len()
    }
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = (LayoutBoxId, &DeferredBox)> {
        self.dense.iter().map(|(id, value)| (*id, value)).chain(
            self.index[0]
                .iter()
                .enumerate()
                .filter(|&(_, &pos)| pos != NONE && pos & SHARED != 0)
                .map(|(block, &pos)| {
                    (
                        LayoutBoxId::frame(block as u32),
                        &self.summaries.entries[(pos & !SHARED) as usize].1,
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_refresh_estimates_each_repeated_subtree_once_and_visits_fallbacks() {
        use crate::box_tree::{EstimateMargin, MarginValue};
        use md_core::block::BlockKind;
        let mut store = DeferredStore::default();
        let initial = DeferredBox {
            parent: Some(LayoutBoxId::frame(0)),
            height: 1.0,
            margin_top: 2.0,
            margin_bottom: 3.0,
        };
        for block in 1..4097 {
            store.insert(LayoutBoxId::frame(block), initial);
            if block % 13 == 0 {
                store.insert(LayoutBoxId::preview(block), initial);
            }
        }
        let snapshot = store.clone();
        let mut visits = HashMap::new();
        let mut estimates = 0;
        store.refresh_individuals(|id, value, cache| {
            *visits.entry(id).or_insert(0) += 1;
            if id.role == BoxRole::Preview {
                value.height = 900.0;
                return None;
            }
            let width = id.block().unwrap() % 11;
            let ops = [EstimateOp::Leaf {
                kind: BlockKind::CodeBlock,
                margin: EstimateMargin {
                    doc_lead: false,
                    item_lead: false,
                    value: MarginValue::Own,
                },
                width,
            }];
            cache.resolve(EstimateInputRef::Subtree(&ops), value, |value| {
                estimates += 1;
                value.height = f64::from(width) + 10.0;
            })
        });
        assert_eq!(estimates, 11, "first refresh must reuse earlier inputs");
        assert_eq!(store.len(), snapshot.len());
        assert_eq!(visits.len(), store.len());
        assert!(visits.values().all(|&n| n == 1));
        for (id, old) in snapshot.iter() {
            assert_eq!(*old, initial);
            let new = store.get(&id).unwrap();
            assert_eq!(new.parent, old.parent);
            assert_eq!(new.margin_top, old.margin_top);
            assert_eq!(new.margin_bottom, old.margin_bottom);
            if id.role == BoxRole::Preview {
                assert_eq!(new.height, 900.0);
                assert!(store.summary_id(id).is_none());
            } else {
                assert_eq!(new.height, f64::from(id.block().unwrap() % 11) + 10.0);
                assert!(store.summary_id(id).is_some());
                let page = id.block().unwrap() / ESTIMATE_PAGE;
                assert!(store.page_version(page) > snapshot.page_version(page));
            }
        }
    }

    #[test]
    fn full_cache_refreshes_unshared_values_and_still_reuses_existing_inputs() {
        let mut store = DeferredStore::default();
        let initial = DeferredBox {
            parent: Some(LayoutBoxId::frame(0)),
            height: 1.0,
            margin_top: 2.0,
            margin_bottom: 3.0,
        };
        for block in 1..=2048 {
            store.insert(LayoutBoxId::frame(block), initial);
        }
        let refresh = |store: &mut DeferredStore, offset: f64| {
            let mut evaluations = 0;
            store.refresh_individuals(|id, value, cache| {
                let width = id.block().unwrap();
                cache.resolve(
                    EstimateInputRef::Paragraph(ParagraphEstimate {
                        width,
                        lead: ParagraphLead::Normal,
                    }),
                    value,
                    |value| {
                        evaluations += 1;
                        value.height = f64::from(width) + offset;
                    },
                )
            });
            evaluations
        };
        assert_eq!(refresh(&mut store, 10.0), 2048);
        assert_eq!(store.summaries.entries.len(), MAX_SUMMARIES);
        assert_eq!(store.dense.len(), 1024);
        let shared = LayoutBoxId::frame(1);
        assert!(store.summary_id(shared).is_some());
        store.get_mut(&shared).unwrap().height = -1.0;
        store.refresh_summaries(|_, value| value.height += 10.0);
        assert_eq!(refresh(&mut store, 20.0), 1024);
        assert!(store.summary_id(shared).is_some());
        assert_eq!(store.len(), 2048);
        for block in 1..=2048 {
            assert_eq!(
                store.get(&LayoutBoxId::frame(block)).unwrap().height,
                f64::from(block) + 20.0
            );
        }
    }

    #[test]
    fn removal_reuse_roles_and_cloning_preserve_lookup() {
        let mut store = DeferredStore::default();
        let mut expected = HashMap::new();
        for round in 0..8 {
            for block in 1..300 {
                for id in [LayoutBoxId::frame(block), LayoutBoxId::preview(block)] {
                    if (block + round) % 3 == 0 {
                        assert_eq!(store.remove(&id).map(|d| d.height), expected.remove(&id));
                    } else {
                        let height = f64::from(block + round);
                        let value = DeferredBox {
                            parent: None,
                            height,
                            margin_top: 0.0,
                            margin_bottom: 0.0,
                        };
                        assert_eq!(
                            store.insert(id, value).map(|d| d.height),
                            expected.insert(id, height)
                        );
                    }
                }
            }
            let clone = store.clone();
            assert_eq!(clone.len(), expected.len());
            for (&id, &height) in &expected {
                assert_eq!(clone.get(&id).unwrap().height, height);
            }
            assert_eq!(
                store
                    .iter()
                    .map(|(id, d)| (id, d.height))
                    .collect::<HashMap<_, _>>(),
                expected
            );
        }
    }
    #[test]
    fn shared_estimates_detach_independently_and_bound_varied_inputs() {
        let mut store = DeferredStore::default();
        let value = DeferredBox {
            parent: Some(LayoutBoxId::frame(1)),
            height: 20.0,
            margin_top: 4.0,
            margin_bottom: 3.0,
        };
        let key = ParagraphEstimate {
            width: 20,
            lead: ParagraphLead::Normal,
        };
        for block in 2..500 {
            store.insert_paragraph(LayoutBoxId::frame(block), key, value);
        }
        assert_eq!(store.estimate_count(), 1);
        let snapshot = store.clone();
        let changed = LayoutBoxId::frame(300);
        store.get_mut(&changed).unwrap().height = 77.0;
        store.refresh_summaries(|_, value| value.height = 30.0);
        assert_eq!(store.get(&changed).unwrap().height, 77.0);
        assert_eq!(store.get(&LayoutBoxId::frame(301)).unwrap().height, 30.0);
        assert_eq!(snapshot.get(&changed).unwrap().height, 20.0);
        assert_eq!(store.remove(&changed).unwrap().height, 77.0);
        store.insert(changed, value);
        assert_eq!(store.get(&changed), Some(&value));
        for i in 0..2000 {
            let unique = ParagraphEstimate {
                width: 1000 + i,
                ..key
            };
            store.insert_paragraph(LayoutBoxId::frame(1000 + i), unique, value);
        }
        assert_eq!(store.summaries.entries.len(), MAX_SUMMARIES);
        assert_eq!(store.len(), 2498);
        for block in 1000..3000 {
            assert_eq!(store.get(&LayoutBoxId::frame(block)), Some(&value));
        }
        store.detach_summaries();
        assert!(store.summaries.entries.is_empty());
        assert_eq!(store.dense.len(), store.len());
        for block in 1000..3000 {
            assert_eq!(store.get(&LayoutBoxId::frame(block)), Some(&value));
        }
    }
}
