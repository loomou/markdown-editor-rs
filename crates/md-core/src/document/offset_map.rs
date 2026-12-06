use std::fmt;

/// Byte offsets for a leaf whose source and display are identical need no table.
#[derive(Clone)]
pub(crate) enum OffsetMap {
    Identity(usize),
    Dense(Vec<usize>),
}

impl Default for OffsetMap {
    fn default() -> Self {
        Self::Dense(Vec::new())
    }
}

impl From<Vec<usize>> for OffsetMap {
    fn from(values: Vec<usize>) -> Self {
        if !values.is_empty() && values.iter().enumerate().all(|(i, &v)| i == v) {
            Self::Identity(values.len() - 1)
        } else {
            Self::Dense(values)
        }
    }
}

impl OffsetMap {
    pub(crate) fn identity(len: usize) -> Self {
        Self::Identity(len)
    }

    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Identity(len) => len + 1,
            Self::Dense(values) => values.len(),
        }
    }

    pub(crate) fn last(&self) -> Option<&usize> {
        match self {
            Self::Identity(len) => Some(len),
            Self::Dense(values) => values.last(),
        }
    }

    pub(crate) fn iter(&self) -> impl ExactSizeIterator<Item = usize> + '_ {
        (0..self.len()).map(|i| self.value(i))
    }

    pub(crate) fn push(&mut self, value: usize) {
        if let Self::Identity(len) = self {
            if value == *len + 1 {
                *len += 1;
                return;
            }
            *self = Self::Dense((0..=*len).collect());
        }
        if let Self::Dense(values) = self {
            values.push(value);
        }
    }
}

impl fmt::Debug for OffsetMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

/// Shared read operations for compact leaf maps and mutable focus projections.
pub(crate) trait OffsetAccess {
    fn len(&self) -> usize;
    fn value(&self, index: usize) -> usize;
    fn dense_values(&self) -> Option<&[usize]>;
    fn identity_len(&self) -> Option<usize> {
        None
    }
    fn to_vec(&self) -> Vec<usize> {
        if let Some(values) = self.dense_values() {
            return values.to_vec();
        }
        (0..self.len()).map(|i| self.value(i)).collect()
    }
    fn partition_point(&self, predicate: impl Fn(usize) -> bool) -> usize {
        if let Some(values) = self.dense_values() {
            return values.partition_point(|&value| predicate(value));
        }
        let mut lo = 0;
        let mut hi = self.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if predicate(self.value(mid)) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

impl OffsetAccess for OffsetMap {
    fn len(&self) -> usize {
        self.len()
    }
    fn value(&self, index: usize) -> usize {
        match self {
            Self::Identity(len) => {
                assert!(index <= *len);
                index
            }
            Self::Dense(values) => values[index],
        }
    }
    fn dense_values(&self) -> Option<&[usize]> {
        match self {
            Self::Identity(_) => None,
            Self::Dense(values) => Some(values),
        }
    }
    fn identity_len(&self) -> Option<usize> {
        match self {
            Self::Identity(len) => Some(*len),
            Self::Dense(_) => None,
        }
    }
}

impl OffsetAccess for [usize] {
    fn len(&self) -> usize {
        <[usize]>::len(self)
    }
    fn value(&self, index: usize) -> usize {
        self[index]
    }
    fn dense_values(&self) -> Option<&[usize]> {
        Some(self)
    }
}

impl OffsetAccess for Vec<usize> {
    fn len(&self) -> usize {
        Vec::len(self)
    }
    fn value(&self, index: usize) -> usize {
        self[index]
    }
    fn dense_values(&self) -> Option<&[usize]> {
        Some(self)
    }
}

impl<const N: usize> OffsetAccess for [usize; N] {
    fn len(&self) -> usize {
        N
    }
    fn value(&self, index: usize) -> usize {
        self[index]
    }
    fn dense_values(&self) -> Option<&[usize]> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::bind;

    #[test]
    fn compact_offsets_preserve_mapping_and_dense_transition() {
        for len in [0, 1, "é€👩‍💻".len(), 4096] {
            let mut compact = OffsetMap::identity(len);
            let mut dense: Vec<_> = (0..=len).collect();
            for at in [0, 1, len / 2, len, len + 1, usize::MAX] {
                assert_eq!(
                    bind::source_to_display(&compact, at),
                    bind::source_to_display(&dense, at)
                );
                assert_eq!(
                    bind::display_to_source_first(&compact, at),
                    bind::display_to_source_first(&dense, at)
                );
                assert_eq!(
                    bind::display_to_source_inner(&compact, at),
                    bind::display_to_source_inner(&dense, at)
                );
                assert_eq!(
                    bind::display_to_source_outer(&compact, at),
                    bind::display_to_source_outer(&dense, at)
                );
                assert_eq!(
                    bind::display_to_source_content_end(&compact, at),
                    bind::display_to_source_content_end(&dense, at)
                );
            }
            compact.push(len);
            dense.push(len);
            assert_eq!(compact.to_vec(), dense);
            assert_eq!(bind::display_to_source_inner(&compact, len), len + 1);
            assert_eq!(bind::display_to_source_first(&compact, len), len);
        }
    }
}
