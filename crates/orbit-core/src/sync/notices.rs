//! Work package: Storage and sync. Implements the notices of 10.6: "nothing that affects a user's work is silent, and
//! nothing depends on the order in which the server happened to sequence two changes".
//!
//! They are computed from the confirmed log as each change is folded, and a replica keeps those that name a change of its
//! own. Two definitions carry all of it:
//!
//! - The author of `D` had **seen** `W` when `W` was sequenced at or before `D.base_seq`, or lies on `D`'s `prev` chain.
//! - A change is a file's **own** when its id is in the file's `mine`.
//!
//! Two changes of one file were made one after the other, so neither is ever news to the author of the other. That also
//! holds where the chain between them is broken by a change that the server refused.

use std::collections::BTreeSet;

use crate::doc::encode::StateDigest;
use crate::doc::{fold_with, Adjustment, Change, Document, Edit, Op, SlotName, Tracked};
use crate::ids::{ChangeId, RecordId};
use crate::sync::replica::loc;
use crate::sync::{Notice, Replica};

/// What the author of the change being folded had seen, asked about changes sequenced before it.
struct Seen<'a> {
    replica: &'a Replica,
    change: &'a Change,
    own: bool,
    chain: Option<BTreeSet<ChangeId>>,
}

impl Seen<'_> {
    /// Whether this replica is to speak of `other`: it is of a different author, who had not been heard, and one of the
    /// two changes is this file's own.
    fn is_news(&mut self, other: ChangeId) -> bool {
        let replica = self.replica;
        other != self.change.id
            && self.own != replica.state.mine.contains(&other)
            && replica.seqs.get(&other).is_some_and(|seq| *seq > self.change.base_seq)
            && !self.chain.get_or_insert_with(|| replica.chain(self.change)).contains(&other)
    }
}

impl Replica {
    /// Adds a notice, unless the same one is still waiting to be acknowledged.
    pub(super) fn tell(&mut self, notice: Notice) {
        if !self.state.notices.contains(&notice) {
            self.state.notices.push(notice);
        }
    }

    /// The changes on the `prev` chain of `change` that are in the log above its `base_seq`.
    fn chain(&self, change: &Change) -> BTreeSet<ChangeId> {
        let mut chain = BTreeSet::new();
        let (mut next, mut above) = (change.prev, u64::MAX);
        while let Some(seq) = self.seqs.get(&next).copied().filter(|seq| *seq > change.base_seq && *seq < above) {
            chain.insert(next);
            above = seq;
            let at = usize::try_from(seq - 1).ok();
            let Some(pulled) = at.and_then(|at| self.state.log.get(at)) else { break };
            next = pulled.change.prev;
        }
        chain
    }

    /// Raises the notices of a change that has just been folded and is not in the log yet.
    pub(super) fn tell_of(&mut self, change: &Change, tracked: &Tracked) {
        let deletes = deleted_by(change, &tracked.edits);
        if !deletes.is_empty() {
            self.learn_edits_after(change.base_seq);
        }
        let own = self.state.mine.contains(&change.id);
        let mut seen = Seen { replica: self, change, own, chain: None };
        let mut found = Vec::new();

        // "Every adjustment to one of the replica's own ops." `Replaced` is the plain effect of writing over something:
        // whether it is worth a word is the next question.
        if own {
            let remarks = tracked.applied.adjusted.iter().filter(|(_, how)| !matches!(how, Adjustment::Replaced(_)));
            found.extend(remarks.map(|(op, how)| Notice::Adjusted { change: change.id, op: *op, how: how.clone() }));
        }

        // "A `Replaced` whose overwritten slot was last touched by a change the overwriting author had not seen."
        for over in &tracked.overwritten {
            let theirs = over.before.touched;
            if !seen.is_news(theirs) {
                continue;
            }
            found.push(if own {
                Notice::Overwrote { change: change.id, op: over.op, theirs }
            } else {
                Notice::Overwritten { mine: theirs, by: change.id, at: loc(over.record, Some(&over.slot)) }
            });
        }

        // "An op of `W` that lands on or under a tombstone whose flag was last touched by a `Delete` that `W`'s author had
        // not seen." One notice for each tombstone, at the first op that met it.
        let mut met = BTreeSet::new();
        for edit in &tracked.edits {
            for (tombstone, delete) in &edit.tombstones {
                if seen.is_news(*delete) && met.insert(*tombstone) {
                    let at = loc(edit.record, edit.slot.as_ref());
                    found.push(Notice::DeletedUnseen { delete: *delete, edit: change.id, at });
                }
            }
        }

        // The other order: the window of a `Delete`. One notice for each record it deletes and change it never saw.
        let window = usize::try_from(change.base_seq).unwrap_or(usize::MAX);
        for record in &deletes {
            for (pulled, edits) in self.state.log.iter().zip(&self.edits).skip(window) {
                let edit = pulled.change.id;
                if !seen.is_news(edit) {
                    continue;
                }
                let touches = |edit: &&Edit| touches(&self.state.confirmed, edit, *record);
                if let Some(first) = edits.iter().flatten().find(touches) {
                    let at = loc(first.record, first.slot.as_ref());
                    found.push(Notice::DeletedUnseen { delete: change.id, edit, at });
                }
            }
        }
        for notice in found {
            self.tell(notice);
        }
    }

    /// Makes sure that `edits` is known for every change above a sequence number. Where a record stood when an old change
    /// was folded is not stored; the log says it again.
    fn learn_edits_after(&mut self, seq: u64) {
        let from = usize::try_from(seq).unwrap_or(usize::MAX);
        if self.edits.iter().skip(from).all(Option::is_some) {
            return;
        }
        let (mut doc, mut digest, mut hashes) = (Document::new(self.state.doc), StateDigest::default(), Vec::new());
        for (pulled, edits) in self.state.log.iter().zip(&mut self.edits) {
            let tracked = fold_with(self.program.apply, &mut doc, &mut digest, &mut hashes, &pulled.change);
            edits.get_or_insert(tracked.edits);
        }
    }
}

/// The records whose flag a change set with a `Delete`, guarded or not, each once.
fn deleted_by(change: &Change, edits: &[Edit]) -> BTreeSet<RecordId> {
    let is_delete = |op: &Op| match op {
        Op::Guarded { op, .. } => matches!(**op, Op::Delete { .. }),
        op => matches!(op, Op::Delete { .. }),
    };
    edits.iter().filter(|edit| change.ops.get(edit.op).is_some_and(is_delete)).map(|edit| edit.record).collect()
}

/// Whether an edit is "on the record or on a descendant it hides, or moved a record out from under it". Two writes of the
/// flag itself are not: they are `Overwrote` and `Overwritten`.
fn touches(doc: &Document, edit: &Edit, deleted: RecordId) -> bool {
    if edit.record == deleted {
        return edit.slot != Some(SlotName::Live);
    }
    edit.left.contains(&deleted) || doc.ancestors(edit.record).any(|above| above.id == deleted)
}
