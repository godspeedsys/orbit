//! Work package: Storage and sync. Implements undo and redo as changes made of guarded ops, and which inverse is
//! used (10.3).
//!
//! Undo and redo are one mechanism. Applying a change yields its inverse, `Applied.inverse`; an **undo** is a new change
//! made of exactly those ops, and applying *that* change yields the mirror image, which is the **redo**. The inverse of
//! any op, guarded or not, is
//!
//! ```text
//! Guarded { expect: the writer the op left, op: write the old content back, stamp: the writer it found }
//! ```
//!
//! For a plain op of change `C` over a slot of writer `w` that is `expect: C, stamp: w`; for the undo of it, which left
//! `w` where it found `C`, it is `expect: w, stamp: C`, the redo of 10.3.

use std::collections::BTreeSet;

use crate::doc::{Applied, Document, Op, Record, Slot};
use crate::ids::{ChangeId, Loc, RecordId, Sym};

/// One slot of a record: a field, or one of its four attributes. Section 10.2.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SlotName {
    Field(Sym),
    Name,
    Place,
    Live,
    Note,
}

impl Op {
    /// The slot the op overwrites, looking through a guard. None for an `Insert`, which writes a whole new record, and
    /// for an op that did not decode.
    pub fn target(&self) -> Option<(RecordId, SlotName)> {
        match self {
            Op::SetField { id, field, .. } => Some((*id, SlotName::Field(field.clone()))),
            Op::SetName { id, .. } => Some((*id, SlotName::Name)),
            Op::SetNote { id, .. } => Some((*id, SlotName::Note)),
            Op::Move { id, .. } => Some((*id, SlotName::Place)),
            Op::Delete { id } | Op::Restore { id } => Some((*id, SlotName::Live)),
            Op::Guarded { op, .. } => match **op {
                // One level only: a guard over a guard does not decode (10.2).
                Op::Guarded { .. } => None,
                ref inner => inner.target(),
            },
            Op::Insert { .. } | Op::Undecodable(_) => None,
        }
    }
}

impl Record {
    /// Who wrote a slot and who last touched it; the nil ids for a field that was never written.
    pub fn slot(&self, slot: &SlotName) -> Slot {
        match slot {
            SlotName::Field(key) => self.fields.get(key).map(|field| field.slot).unwrap_or_default(),
            SlotName::Name => self.by.name,
            SlotName::Place => self.by.place,
            SlotName::Live => self.by.live,
            SlotName::Note => self.by.note,
        }
    }
}

impl Document {
    /// The op that would write a slot's present content back: a `SetField` of the value, a `SetName`, a `SetNote`, a
    /// `Move` to the present parent and predecessor, or the op that sets the deleted flag as it is. None for a record
    /// that does not exist. Section 10.3.
    pub fn write_back(&self, id: RecordId, slot: &SlotName) -> Option<Op> {
        let record = self.records.get(&id)?;
        Some(match slot {
            SlotName::Field(key) => Op::SetField {
                id,
                field: key.clone(),
                value: record.fields.get(key).and_then(|field| field.value.clone()),
            },
            SlotName::Name => Op::SetName { id, name: record.name.clone() },
            SlotName::Note => Op::SetNote { id, note: record.note.clone() },
            SlotName::Place => Op::Move { id, parent: record.parent, after: self.previous_sibling(id) },
            SlotName::Live if record.deleted => Op::Delete { id },
            SlotName::Live => Op::Restore { id },
        })
    }

    /// The sibling a record stands directly behind, tombstones included; None when it is the first.
    pub fn previous_sibling(&self, id: RecordId) -> Option<RecordId> {
        let siblings = self.children(self.records.get(&id)?.parent);
        let at = siblings.iter().position(|sibling| *sibling == id)?;
        siblings.get(at.checked_sub(1)?).copied()
    }
}

/// `op` behind a guard. Section 10.2.
pub fn guarded(expect: ChangeId, op: Op, stamp: ChangeId) -> Op {
    Op::Guarded { expect, op: Box::new(op), stamp }
}

/// The slots an undo or a redo could not put back, each once, in the order of its ops: what `UndoReport.not_undone`
/// says ("1 of 3 edits not undone: `shell.thickness` was changed after yours"). `ops` are the ops of the undo and
/// `applied` is what applying them gave. A `Loc` can name a field; for a name, a position, a note or the deleted flag it
/// names the record alone. Section 10.3.
pub fn not_undone(ops: &[Op], applied: &Applied) -> Vec<Loc> {
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for (index, how) in &applied.adjusted {
        if !how.is_no_op() {
            continue;
        }
        let Some((record, slot)) = ops.get(*index).and_then(Op::target) else { continue };
        if seen.insert((record, slot.clone())) {
            let field = match slot {
                SlotName::Field(key) => Some(key),
                _ => None,
            };
            found.push(Loc { record, field, tokens: None });
        }
    }
    found
}
