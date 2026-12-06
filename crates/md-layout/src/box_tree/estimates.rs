use md_core::block::BlockKind;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MarginValue {
    Own,
    Paragraph,
    Quote,
    Footnote,
    Heading,
    NestedList,
    Zero,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct EstimateMargin {
    pub doc_lead: bool,
    pub item_lead: bool,
    pub value: MarginValue,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum EstimateOp {
    Open {
        kind: BlockKind,
        margin: EstimateMargin,
        loose: bool,
        alert: bool,
    },
    Leaf {
        kind: BlockKind,
        margin: EstimateMargin,
        width: u32,
    },
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum EstimateInput {
    Paragraph(super::ParagraphEstimate),
    Subtree(Rc<[EstimateOp]>),
}

/// Borrow construction scratch until a previously unseen input needs storage.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EstimateInputRef<'a> {
    Paragraph(super::ParagraphEstimate),
    Subtree(&'a [EstimateOp]),
}

impl EstimateInput {
    pub(crate) fn as_ref(&self) -> EstimateInputRef<'_> {
        match self {
            Self::Paragraph(key) => EstimateInputRef::Paragraph(*key),
            Self::Subtree(ops) => EstimateInputRef::Subtree(ops),
        }
    }
}
