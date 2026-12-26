//! Work package: foundation (day-0 track "Documents", 15.2). Implements `Document::apply` and its case table (10.2).

use std::collections::{BTreeMap, BTreeSet};

use crate::doc::encode::{are_in_format, record_hash, StateDigest};
use crate::doc::undo::{guarded, SlotName};
use crate::doc::{
    is_field_key, is_name, Adjustment, Applied, Change, Document, Field, Op, Record, RecordKind, Slot, Writers,
    MAX_NAME, OP_FORMAT,
};
use crate::expr::ExprSrc;
use crate::ids::{ChangeId, RecordId, Sym};

/// The revision of this `apply`, which every change made here carries in `Change.apply_rev` and the store keeps as
/// `folded_rev`. It goes up when a program that failed the conformance vectors is corrected, and at no other time.
/// Section 10.5.
pub const APPLY_REV: u16 = 1;

/// What `Document::apply_tracked` says beside the outcome: what a replica's store has to rewrite, and what its notices
/// are computed from (10.6).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Tracked {
    pub applied: Applied,
    /// Every record whose canonical encoding changed: the ones written, and each neighbour that has a new preceding
    /// sibling. In the order of their ids.
    pub records: Vec<RecordId>,
    /// Every slot that was overwritten, in order, with its writer and toucher from before.
    pub overwritten: Vec<Overwritten>,
    /// Every op that took effect, in order, and what it met on its way.
    pub edits: Vec<Edit>,
}

/// One op that took effect, with what the notice `DeletedUnseen` is computed from (10.6). It is known only while the op is
/// being applied: neither the change nor the state after it says where a record stood before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    /// the op's index in the change
    pub op: usize,
    pub record: RecordId,
    /// the slot it wrote; None for an `Insert`, which wrote them all
    pub slot: Option<SlotName>,
    /// The deleted records at or above the record, before the op or after it, each with the change that last touched its
    /// flag. A `Delete` or a `Restore` does not count the record's own flag, which it overwrites.
    pub tombstones: Vec<(RecordId, ChangeId)>,
    /// For a `Move`: the records it stood under before and does not stand under now.
    pub left: Vec<RecordId>,
}

/// One slot an op overwrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overwritten {
    /// the op's index in the change
    pub op: usize,
    pub record: RecordId,
    pub slot: SlotName,
    pub before: Slot,
}

impl Document {
    /// The whole of merge semantics: applies a change with nothing but the state and the op. "Total and
    /// deterministic": every op on every state has a defined result, and everything that is not the plain effect is
    /// recorded in `adjusted`. Section 10.2.
    ///
    /// It counts the change in `seq`, whether or not it had an effect: the confirmed state at `n` is the fold over
    /// changes 1 to `n`. It does not compare `base_hash`, which takes the log and not the state: [`fold`](crate::doc::fold())
    /// does, and is what a replica calls.
    pub fn apply(&mut self, change: &Change) -> Applied {
        self.run(change, false).0.applied
    }

    /// `apply`, keeping `digest`, the state digest of this document, up to date at a cost that depends on what the change
    /// touches and not on the size of the document. Section 10.2, the log hash.
    pub fn apply_tracked(&mut self, change: &Change, digest: &mut StateDigest) -> Tracked {
        let (mut tracked, before) = self.run(change, true);
        for (id, old) in before {
            let new = self.records.get(&id).map(|record| record_hash(record, self.previous_sibling(id)));
            if old == new {
                continue;
            }
            if let Some(old) = old {
                digest.remove(&old);
            }
            if let Some(new) = new {
                digest.add(&new);
            }
            tracked.records.push(id);
        }
        tracked
    }

    /// Counts a change that is folded as a no-op for a reason `apply` cannot see. Section 10.2, `BaseMismatch`.
    pub(crate) fn pass_over(&mut self, how: Adjustment) -> Applied {
        self.seq = self.seq.saturating_add(1);
        Applied { inverse: Vec::new(), adjusted: vec![(0, how)] }
    }

    fn run(&mut self, change: &Change, track: bool) -> (Tracked, BTreeMap<RecordId, Option<[u8; 32]>>) {
        if change.format != OP_FORMAT || !are_in_format(&change.ops) {
            let applied = self.pass_over(Adjustment::Undecodable);
            return (Tracked { applied, ..Tracked::default() }, BTreeMap::new());
        }
        self.seq = self.seq.saturating_add(1);
        let mut run = Run {
            doc: self,
            change: change.id,
            op: 0,
            adjusted: Vec::new(),
            inverses: Vec::new(),
            overwritten: Vec::new(),
            edits: Vec::new(),
            before: track.then(BTreeMap::new),
        };
        for (index, op) in change.ops.iter().enumerate() {
            run.op = index;
            run.step(op);
        }
        // The last op is undone first.
        let inverse = run.inverses.into_iter().rev().flatten().collect();
        let applied = Applied { inverse, adjusted: run.adjusted };
        let before = run.before.unwrap_or_default();
        (Tracked { applied, records: Vec::new(), overwritten: run.overwritten, edits: run.edits }, before)
    }
}

/// A forced rename: the name a record had, and that name's slot, from before.
struct Rename {
    id: RecordId,
    old: Option<Sym>,
    slot: Slot,
}

/// One change being applied.
struct Run<'a> {
    doc: &'a mut Document,
    change: ChangeId,
    /// the index of the op being applied
    op: usize,
    adjusted: Vec<(usize, Adjustment)>,
    /// the inverse of each op that had an effect
    inverses: Vec<Vec<Op>>,
    overwritten: Vec<Overwritten>,
    edits: Vec<Edit>,
    /// When tracking: the hash of every touched record as it was before the change, None for one that did not exist.
    before: Option<BTreeMap<RecordId, Option<[u8; 32]>>>,
}

impl Run<'_> {
    fn adjust(&mut self, how: Adjustment) {
        self.adjusted.push((self.op, how));
    }

    /// To be called before anything in the record's encoding changes.
    fn touch(&mut self, id: RecordId) {
        if let Some(before) = &mut self.before {
            let doc = &*self.doc;
            before
                .entry(id)
                .or_insert_with(|| doc.records.get(&id).map(|record| record_hash(record, doc.previous_sibling(id))));
        }
    }

    /// Notes an op that took effect. `was_under` and `met` are the records above it and the tombstones over it from before
    /// the op, as [`Run::over`] gives them.
    fn note_edit(&mut self, id: RecordId, slot: Option<SlotName>, was_under: Vec<RecordId>, met: Vec<(RecordId, ChangeId)>) {
        if self.before.is_none() {
            return;
        }
        let (above, mut tombstones) = self.over(id, slot.as_ref());
        let left = was_under.into_iter().filter(|record| !above.contains(record)).collect();
        for tombstone in met {
            if !tombstones.contains(&tombstone) {
                tombstones.push(tombstone);
            }
        }
        self.edits.push(Edit { op: self.op, record: id, slot, tombstones, left });
    }

    /// The records above this one and the tombstones at or above it, for an op that writes `slot`.
    fn over(&self, id: RecordId, slot: Option<&SlotName>) -> (Vec<RecordId>, Vec<(RecordId, ChangeId)>) {
        if self.before.is_none() {
            return (Vec::new(), Vec::new());
        }
        let own = self.doc.records.get(&id).filter(|_| slot != Some(&SlotName::Live));
        let deleted = own.into_iter().chain(self.doc.ancestors(id)).filter(|record| record.deleted);
        let tombstones = deleted.map(|record| (record.id, record.by.live.touched)).collect();
        (self.doc.ancestors(id).map(|record| record.id).collect(), tombstones)
    }

    fn step(&mut self, op: &Op) {
        match op {
            Op::Insert { id, parent, after, kind, name, fields, note } => {
                self.insert(*id, *parent, *after, kind, name.as_ref(), fields, note.as_ref())
            }
            Op::Guarded { expect, op, stamp } => self.write(op, Some((*expect, *stamp))),
            _ => self.write(op, None),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn insert(
        &mut self,
        id: RecordId,
        parent: Option<RecordId>,
        after: Option<RecordId>,
        kind: &RecordKind,
        name: Option<&Sym>,
        fields: &BTreeMap<Sym, ExprSrc>,
        note: Option<&String>,
    ) {
        if self.doc.records.contains_key(&id) {
            return self.adjust(Adjustment::Exists);
        }
        if !self.accepts(parent, kind) {
            return self.adjust(Adjustment::BadParent);
        }
        let slot = Slot::written(self.change);
        let good_name = name.filter(|name| is_name(name));
        if good_name.is_none() && name.is_some() {
            self.adjust(Adjustment::BadName);
        }
        let mut kept = BTreeMap::new();
        for (key, value) in fields {
            if is_field_key(key) {
                kept.insert(key.clone(), Field { value: Some(value.clone()), slot });
            } else {
                self.adjust(Adjustment::BadName);
            }
        }
        self.touch(id);
        self.doc.records.insert(
            id,
            Record {
                id,
                parent,
                kind: kind.clone(),
                name: good_name.cloned(),
                fields: kept,
                note: note.cloned(),
                deleted: false,
                by: Writers { name: slot, place: slot, live: slot, note: slot },
            },
        );
        if self.doc.is_hidden(id) {
            self.adjust(Adjustment::UnderDeleted);
        }
        self.attach(id, parent, after);
        self.note_edit(id, None, Vec::new(), Vec::new());
        let renames = if self.doc.is_live(id) { self.settle_names(&[id]) } else { Vec::new() };
        let mut inverse = vec![guarded(self.change, Op::Delete { id }, ChangeId::NIL)];
        inverse.extend(renames.into_iter().map(|rename| self.name_back(rename)));
        self.inverses.push(inverse);
    }

    /// Every op but `Insert`: the writes of one slot, behind a guard or not.
    fn write(&mut self, op: &Op, guard: Option<(ChangeId, ChangeId)>) {
        let Some((id, slot)) = op.target() else { return };
        let Some(record) = self.doc.records.get(&id) else {
            return self.adjust(Adjustment::NoSuchRecord);
        };
        let (kind, deleted, before) = (record.kind.clone(), record.deleted, record.slot(&slot));
        if guard.is_some_and(|(expect, _)| expect != before.by) {
            return self.adjust(Adjustment::GuardFailed);
        }
        // Everything that can stop the op comes first, so that an op that does nothing changes nothing.
        let hidden = match op {
            Op::SetField { field, .. } if !is_field_key(field) => return self.adjust(Adjustment::BadName),
            Op::SetName { name: Some(name), .. } if !is_name(name) => return self.adjust(Adjustment::BadName),
            Op::Move { parent, .. } => {
                if !self.accepts(*parent, &kind) {
                    return self.adjust(Adjustment::BadParent);
                }
                if parent.is_some_and(|p| p == id || self.doc.ancestors(p).any(|above| above.id == id)) {
                    return self.adjust(Adjustment::Cycle);
                }
                parent.is_some_and(|p| !self.doc.is_live(p))
            }
            // A deleted record's own flag already says it, and a `Delete` hides the record as it was meant to.
            Op::SetField { .. } | Op::SetName { .. } | Op::SetNote { .. } => !deleted && self.doc.is_hidden(id),
            Op::Restore { .. } => self.doc.is_hidden(id),
            _ => false,
        };
        let Some(old) = self.doc.write_back(id, &slot) else { return };
        if hidden {
            self.adjust(Adjustment::UnderDeleted);
        }
        self.touch(id);
        let was_live = self.doc.is_live(id);
        let (was_under, met) = self.over(id, Some(&slot));
        if let Op::Move { parent, after, .. } = op {
            self.detach(id);
            if let Some(record) = self.doc.records.get_mut(&id) {
                record.parent = *parent;
            }
            // Behind itself means first (10.2), and nothing is worth saying about it.
            self.attach(id, *parent, after.filter(|after| *after != id));
        }
        let sets_flag = matches!(op, Op::Delete { .. } | Op::Restore { .. });
        if deleted && !sets_flag {
            self.adjust(Adjustment::OnTombstone);
        }
        let writer = if before.by == ChangeId::NIL { before.touched } else { before.by };
        if writer != ChangeId::NIL && writer != self.change {
            self.adjust(Adjustment::Replaced(writer));
        }
        self.overwritten.push(Overwritten { op: self.op, record: id, slot: slot.clone(), before });

        let now = Slot { by: guard.map_or(self.change, |(_, stamp)| stamp), touched: self.change };
        if let Some(record) = self.doc.records.get_mut(&id) {
            match op {
                Op::SetField { field, value, .. } => {
                    record.fields.insert(field.clone(), Field { value: value.clone(), slot: now });
                }
                Op::SetName { name, .. } => (record.name, record.by.name) = (name.clone(), now),
                Op::SetNote { note, .. } => (record.note, record.by.note) = (note.clone(), now),
                Op::Move { .. } => record.by.place = now,
                Op::Delete { .. } => (record.deleted, record.by.live) = (true, now),
                Op::Restore { .. } => (record.deleted, record.by.live) = (false, now),
                Op::Insert { .. } | Op::Guarded { .. } | Op::Undecodable(_) => {}
            }
        }

        self.note_edit(id, Some(slot.clone()), was_under, met);

        let incoming = match op {
            _ if !self.doc.is_live(id) => Vec::new(),
            Op::SetName { .. } => vec![id],
            // Nothing in the subtree was live: every scope inside it may hold two of a name by now.
            Op::Move { .. } | Op::Restore { .. } if !was_live => self.doc.visible_subtree(id),
            // The scopes inside a subtree that was live are as they were; only what joins a scope outside is new there.
            Op::Move { .. } => {
                let subtree = self.doc.visible_subtree(id);
                let inside: BTreeSet<RecordId> = subtree.iter().copied().collect();
                let joins = |id: &RecordId| self.doc.scope_of(*id).is_none_or(|scope| !inside.contains(&scope));
                subtree.iter().copied().filter(joins).collect()
            }
            _ => Vec::new(),
        };
        let renames = self.settle_names(&incoming);

        // A forced rename of the record a `SetName` names is part of that write: one slot, one inverse.
        let left = self.doc.records.get(&id).map_or(now.by, |record| record.slot(&slot).by);
        let back = guarded(left, old, before.by);
        let mut inverse = Vec::new();
        if slot == SlotName::Name {
            inverse.push(back);
        } else {
            if slot == SlotName::Place {
                // The forced name may be taken where the record goes back to, and the old one is taken where it is now:
                // it travels without a name.
                inverse.extend(renames.iter().map(|rename| {
                    guarded(self.change, Op::SetName { id: rename.id, name: None }, self.change)
                }));
            }
            inverse.push(back);
            inverse.extend(renames.into_iter().map(|rename| self.name_back(rename)));
        }
        self.inverses.push(inverse);
    }

    /// The guarded `SetName` that undoes a forced rename: the rename is a write by the current change.
    fn name_back(&self, rename: Rename) -> Op {
        guarded(self.change, Op::SetName { id: rename.id, name: rename.old }, rename.slot.by)
    }

    fn accepts(&self, parent: Option<RecordId>, kind: &RecordKind) -> bool {
        match parent {
            None => kind.may_stand_under(None),
            Some(parent) => {
                self.doc.records.get(&parent).is_some_and(|above| kind.may_stand_under(Some(&above.kind)))
            }
        }
    }

    /// Takes a record out of its parent's children.
    fn detach(&mut self, id: RecordId) {
        let Some(parent) = self.doc.records.get(&id).map(|record| record.parent) else { return };
        let siblings = self.doc.children(parent);
        let Some(at) = siblings.iter().position(|sibling| *sibling == id) else { return };
        if let Some(next) = siblings.get(at + 1).copied() {
            self.touch(next);
        }
        if let Some(siblings) = self.doc.order.get_mut(&parent) {
            siblings.remove(at);
            if siblings.is_empty() {
                self.doc.order.remove(&parent);
            }
        }
    }

    /// Puts a record directly behind `after`, first for None, or last when `after` is not a child of that parent.
    fn attach(&mut self, id: RecordId, parent: Option<RecordId>, after: Option<RecordId>) {
        let siblings = self.doc.children(parent);
        let at = match after {
            None => Some(0),
            Some(after) => siblings.iter().position(|sibling| *sibling == after).map(|at| at + 1),
        };
        let last = siblings.len();
        if let Some(next) = at.and_then(|at| siblings.get(at)).copied() {
            self.touch(next);
        }
        if at.is_none() {
            self.adjust(Adjustment::AnchorMissing);
        }
        self.doc.order.entry(parent).or_default().insert(at.unwrap_or(last), id);
    }

    /// The name-uniqueness rule of 10.2 for records that have just become live, been named or come into a scope, given in
    /// document order: each one whose name is held in its scope by another record, or by an earlier one of these, takes
    /// the first free `name_2`, `name_3`, …. A name is free when no live record of the scope has it, the records still to
    /// be looked at included, so a rename never causes another.
    fn settle_names(&mut self, incoming: &[RecordId]) -> Vec<Rename> {
        let named: Vec<(RecordId, Sym)> = incoming
            .iter()
            .filter_map(|id| Some((*id, self.doc.records.get(id)?.name.clone()?)))
            .collect();
        let ids: BTreeSet<RecordId> = named.iter().map(|(id, _)| *id).collect();
        let wanted: BTreeSet<&str> = named.iter().map(|(_, name)| &**name).collect();
        // Nearly every op ends here, after one pass over the names of the document.
        let rival = |record: &Record| {
            record.name.as_deref().is_some_and(|name| wanted.contains(name)) && !ids.contains(&record.id)
        };
        if named.is_empty() || (wanted.len() == named.len() && !self.doc.records.values().any(rival)) {
            return Vec::new();
        }

        #[derive(Default)]
        struct Scope {
            settled: BTreeSet<Sym>,
            waiting: BTreeMap<Sym, usize>,
        }
        let mut scopes: BTreeMap<Option<RecordId>, Scope> = BTreeMap::new();
        for (id, name) in &named {
            *scopes.entry(self.doc.scope_of(*id)).or_default().waiting.entry(name.clone()).or_default() += 1;
        }
        for record in self.doc.records.values().filter(|record| !ids.contains(&record.id)) {
            let Some(name) = &record.name else { continue };
            if let Some(scope) = scopes.get_mut(&self.doc.scope_of(record.id)) {
                if self.doc.is_live(record.id) {
                    scope.settled.insert(name.clone());
                }
            }
        }

        let mut renames = Vec::new();
        for (id, name) in named {
            let Some(scope) = scopes.get_mut(&self.doc.scope_of(id)) else { continue };
            if let Some(count) = scope.waiting.get_mut(&name) {
                *count -= 1;
                if *count == 0 {
                    scope.waiting.remove(&name);
                }
            }
            if scope.settled.insert(name.clone()) {
                continue;
            }
            let free = |name: &Sym| !scope.settled.contains(name) && !scope.waiting.contains_key(name);
            let Some(new) = (2u64..).map(|n| with_suffix(&name, n)).find(free) else { continue };
            scope.settled.insert(new.clone());
            self.touch(id);
            if let Some(record) = self.doc.records.get_mut(&id) {
                renames.push(Rename { id, old: record.name.replace(new.clone()), slot: record.by.name });
                record.by.name = Slot::written(self.change);
            }
            self.adjust(Adjustment::Renamed(id, new));
        }
        renames
    }
}

/// `name_n`, "the base being shortened where needed to keep 64 characters".
fn with_suffix(name: &str, n: u64) -> Sym {
    let suffix = format!("_{n}");
    let mut text: String = name.chars().take(MAX_NAME.saturating_sub(suffix.len())).collect();
    text.push_str(&suffix);
    text.into()
}
