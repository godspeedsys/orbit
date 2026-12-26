//! Work package: Storage and sync. Implements the replica, "a state machine with no I/O of its own" (10.6), with undo
//! (10.3). What it tells its user is in `notices.rs`.
//!
//! **Driving it.** Ask [`Replica::next_request`], commit [`Replica::take_dirty`] to the store, carry the request out, hand
//! the answer to [`Replica::handle`], commit again. The commit before a push matters: it is what marks the changes as sent
//! (10.5). One request is out at a time, and every request is answered: with `Response::Failed` when it was given up, and
//! an answer that comes after that is thrown away. Only `Response::Head` may come unasked, from a subscription.
//!
//! **What is confirmed comes from a pull.** A push only says which numbers its changes were given; they leave the pending
//! queue when they are pulled and folded in their place among the others.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::doc::encode::{encode_change, encode_ops, log_hash_start, StateDigest};
use crate::doc::undo::not_undone;
use crate::doc::{
    fold_with, Adjustment, Applied, ApplyFn, Change, Document, Edit, Field, Op, RecordKind, SlotName, APPLY_REV,
    OP_FORMAT,
};
use crate::expr::{ExprSrc, KindRef};
use crate::ids::{ChangeId, DocId, IdSource, Loc, RecordId, ReplicaId, Sym};
use crate::sync::{
    BlobHash, Pulled, PushResult, Request, Response, Transport, TransportError, MAX_CHANGE_BYTES, MAX_CHANGE_OPS,
    MAX_FIELD_BYTES, MAX_PULL_BYTES, MAX_PULL_CHANGES, MAX_PUSH_BYTES, MAX_PUSH_CHANGES,
};

/// Confirmed and optimistic documents, pending queue, undo stacks and notices. It does no I/O: it says what it needs next
/// and is told what came back (10.6).
pub struct Replica {
    pub(super) state: ReplicaState,
    /// The confirmed document with the pending queue applied.
    optimistic: Document,
    ids: Box<dyn IdSource>,
    pub(super) program: Program,
    /// of `state.confirmed`
    digest: StateDigest,
    /// where each change stands in the log
    pub(super) seqs: BTreeMap<ChangeId, u64>,
    /// Beside each change of the log, what its ops met; None for one folded before this replica was loaded.
    pub(super) edits: Vec<Option<Vec<Edit>>>,
    /// The confirmed state is known to be what `program` makes of the log.
    verified: bool,
    stop: Option<Stop>,

    /// The server knows the document and is known to hold all we have pulled.
    connected: bool,
    /// the highest sequence number the server is known to have reached
    server_head: u64,
    in_flight: Option<InFlight>,
    /// The part of the own log that has come from the store so far, when it is wanted for a re-fold.
    refold: Option<Vec<Pulled>>,
    /// assets to fetch
    wanted: VecDeque<BlobHash>,
    dirty: Dirty,
}

/// The implementation of `apply` a replica runs, and its revision.
#[derive(Clone, Copy, Debug)]
pub struct Program {
    pub rev: u16,
    pub apply: ApplyFn,
}

impl Program {
    /// The one of this program.
    pub const RUNNING: Program = Program { rev: APPLY_REV, apply: Document::apply_tracked };
}

/// Why no new edits are taken.
struct Stop {
    why: String,
    /// The log may be read on. False when nothing more can be learned from this server or with this program.
    pulls: bool,
}

enum InFlight {
    Head,
    Push(Vec<ChangeId>),
    Pull,
    LocalLog,
    Blob(BlobHash),
}

/// How much of the state the store has.
#[derive(Default)]
struct Dirty {
    /// rows of the log
    log: usize,
    records: BTreeSet<RecordId>,
    mine: Vec<ChangeId>,
    notices: usize,
    refused: usize,
    acknowledged: usize,
    refolded: bool,
}

/// What folding a run of changes means for the queue and the undo stack.
#[derive(Default)]
struct Folded {
    count: usize,
    /// the replica's own changes, each with its confirmed inverse
    confirmed: BTreeMap<ChangeId, Vec<Op>>,
    /// own changes that were folded as no-ops because their log is not this one
    lost: Vec<ChangeId>,
    /// a foreign change was
    mismatch: bool,
}

impl Replica {
    /// Gives back everything the replica holds, in the form `from_parts` takes. Section 10.6.
    pub fn into_parts(self) -> ReplicaState {
        self.state
    }

    /// Everything the replica holds: what `Store::commit` reads beside the delta. Section 10.5.
    pub fn state(&self) -> &ReplicaState {
        &self.state
    }

    /// The confirmed document: the fold of the log up to `head`. Section 10.6.
    pub fn confirmed(&self) -> &Document {
        &self.state.confirmed
    }

    /// Confirmed with the pending queue applied. Section 10.6.
    pub fn optimistic(&self) -> &Document {
        &self.optimistic
    }

    /// Unacknowledged, persisted in `local_notices`. Section 10.6.
    pub fn notices(&self) -> &[Notice] {
        &self.state.notices
    }

    /// Changes the server or the fold would not take, kept for the author. Section 10.6.
    pub fn refused(&self) -> &[RefusedChange] {
        &self.state.refused
    }

    /// Why the replica takes no new edits, when it does not. Section 10.6.
    pub fn read_only(&self) -> Option<&str> {
        self.stop.as_ref().map(|stop| stop.why.as_str())
    }

    /// The assets that any field names, those of tombstones and pending changes included: "a blob is kept while any field,
    /// live or tombstoned, names it". Section 10.6.
    pub fn assets(&self) -> BTreeSet<BlobHash> {
        let records = self.state.confirmed.records.values().chain(self.optimistic.records.values());
        let values = records.flat_map(|record| record.fields.values()).filter_map(|field| field.value.as_ref());
        values.flat_map(|value| value.0.split("sha256:").skip(1)).filter_map(hash_at_start).collect()
    }

    /// Asks for assets the store has no bytes for. They arrive in `SyncOutcome::blobs`. Section 10.6.
    pub fn fetch_blobs(&mut self, missing: &[BlobHash]) {
        for hash in missing {
            if !self.wanted.contains(hash) {
                self.wanted.push_back(*hash);
            }
        }
    }
}

/// The hash that `asset("sha256:…")` spells, given the text behind the colon.
fn hash_at_start(text: &str) -> Option<BlobHash> {
    let digits = text.get(..64)?;
    crate::doc::unhex(digits).map(BlobHash)
}

/// Making, loading and saving.
impl Replica {
    /// A replica of a document that has no history yet. It is its own sequencer until [`Replica::attach`]: to join a
    /// document that is on a server, attach a new replica of its id and sync. Section 10.6.
    pub fn new(doc: DocId, id: ReplicaId, ids: Box<dyn IdSource>) -> Replica {
        Replica::with_program(ReplicaState::new(doc, id), ids, Program::RUNNING)
    }

    /// A replica rebuilt from its saved state: what `Store::replica` loads. If another revision of `apply` folded that
    /// state, the log is folded again here, and the next `take_dirty` holds all of it. Section 10.6.
    pub fn from_parts(state: ReplicaState, ids: Box<dyn IdSource>) -> Replica {
        Replica::with_program(state, ids, Program::RUNNING)
    }

    /// `from_parts` with a given `apply`, for the tests of 10.7 case 11.
    pub fn with_program(state: ReplicaState, ids: Box<dyn IdSource>, program: Program) -> Replica {
        let dirty = Dirty {
            log: state.log.len(),
            notices: state.notices.len(),
            refused: state.refused.len(),
            ..Dirty::default()
        };
        let mut replica = Replica {
            optimistic: Document::new(state.doc),
            ids,
            program,
            digest: StateDigest::of(&state.confirmed),
            seqs: state.log.iter().map(|pulled| (pulled.change.id, pulled.seq)).collect(),
            edits: vec![None; state.log.len()],
            verified: state.log.is_empty(),
            stop: None,
            connected: false,
            server_head: 0,
            in_flight: None,
            refold: None,
            wanted: VecDeque::new(),
            dirty,
            state,
        };
        let state = &replica.state;
        if !is_whole(&state.log, state.head) {
            replica.halt(LOG_INCOMPLETE.into());
        } else if state.folded_rev != program.rev
            || state.hashes.len() != state.log.len() + 1
            || state.confirmed.seq != state.head
        {
            let log = state.log.clone();
            replica.fold_again(log);
        } else if replica.divergence().is_some() {
            // Read-only from the start; the notice waits until the log has been folded again.
            replica.judge(false);
            replica.refold = Some(Vec::new());
        }
        replica.rebase();
        replica
    }

    /// What changed since the last call: what `Store::commit` writes. Section 10.6.
    pub fn take_dirty(&mut self) -> ReplicaDelta {
        let state = &self.state;
        let dirty = std::mem::take(&mut self.dirty);
        self.dirty.log = state.log.len();
        self.dirty.notices = state.notices.len();
        self.dirty.refused = state.refused.len();
        let from = if dirty.refolded { 0 } else { dirty.log };
        ReplicaDelta {
            confirmed: state
                .log
                .iter()
                .zip(state.hashes.iter().skip(1))
                .skip(from)
                .map(|(p, h)| (p.clone(), *h))
                .collect(),
            records: if dirty.refolded { Vec::new() } else { dirty.records.into_iter().collect() },
            pending: state.pending.clone(),
            undo: state.undo.clone(),
            mine: dirty.mine,
            notices: state.notices.iter().skip(dirty.notices).cloned().collect(),
            refused: state.refused.iter().skip(dirty.refused).cloned().collect(),
            acknowledged: dirty.acknowledged,
            refolded: dirty.refolded,
        }
    }

    /// Local sequencer to remote: re-queue the log as pending (10.5). Nothing happens to a replica that has a remote.
    /// Section 10.6.
    ///
    /// The changes keep their ids and their `prev` links and get `base_seq` 0. An undo whose target is re-queued with it
    /// waits for it like any undo of a pending change (10.3): what it is to put back depends on where its target lands. That
    /// goes for every change of an undo that took several.
    /// All of them count as sent. A copy of this file has them too and may have pushed them, so an undo must not take one
    /// back by dropping it here.
    pub fn attach(&mut self) {
        if self.state.remote {
            return;
        }
        let start = log_hash_start(self.state.doc);
        let log: Vec<Change> = std::mem::take(&mut self.state.log).into_iter().map(|pulled| pulled.change).collect();
        let mut waits: Vec<Option<ChangeId>> = Vec::new();
        // The changes so far, by the first op of their inverse, the latest last.
        let mut inverses: BTreeMap<Vec<u8>, Vec<(ChangeId, Vec<Op>)>> = BTreeMap::new();
        let (mut doc, mut digest, mut hashes) = (Document::new(self.state.doc), StateDigest::default(), Vec::new());
        for (at, change) in log.iter().enumerate() {
            if waits.len() == at {
                let known = change.ops.first().and_then(|op| inverses.get(&encode_ops(std::slice::from_ref(op))));
                let rest = log.get(at..).unwrap_or_default();
                let undone = known.and_then(|known| {
                    known.iter().rev().find_map(|(target, inverse)| Some((*target, spelled_by(rest, inverse)?)))
                });
                match undone {
                    Some((target, changes)) => waits.extend(std::iter::repeat_n(Some(target), changes)),
                    None => waits.push(None),
                }
            }
            let inverse = fold_with(self.program.apply, &mut doc, &mut digest, &mut hashes, change).applied.inverse;
            if let Some(op) = inverse.first() {
                let first = encode_ops(std::slice::from_ref(op));
                inverses.entry(first).or_default().push((change.id, inverse));
            }
        }
        for (mut change, waits_for) in log.into_iter().zip(waits) {
            (change.base_seq, change.base_hash) = (0, start);
            self.state.pending.push(PendingChange { change, sent: true, waits_for });
        }
        for entry in &mut self.state.undo {
            entry.confirmed &= !self.seqs.contains_key(&entry.change);
        }
        self.state.remote = true;
        self.clear_confirmed();
        self.connected = false;
        self.dirty.refolded = true;
        self.rebase();
    }

    /// Back to the state before any change.
    fn clear_confirmed(&mut self) {
        self.state.confirmed = Document::new(self.state.doc);
        self.state.head = 0;
        self.state.hashes = vec![log_hash_start(self.state.doc)];
        self.state.log.clear();
        self.state.folded_rev = self.program.rev;
        self.digest = StateDigest::default();
        self.seqs.clear();
        self.edits.clear();
        self.verified = true;
    }

    /// Drops the first `upto` notices, which the user has seen. Section 10.6.
    pub fn acknowledge(&mut self, upto: usize) {
        let gone = upto.min(self.state.notices.len());
        self.state.notices.drain(..gone);
        let stored = gone.min(self.dirty.notices);
        self.dirty.notices -= stored;
        self.dirty.acknowledged += stored;
    }
}

const LOG_INCOMPLETE: &str = "the file does not hold the whole log of this document";

/// How many of the changes at the front of a log an undo is made of, given all its ops. None: they are not that undo.
fn spelled_by(log: &[Change], undo: &[Op]) -> Option<usize> {
    let mut left = undo;
    for (at, change) in log.iter().enumerate() {
        left = left.strip_prefix(change.ops.as_slice()).filter(|_| !change.ops.is_empty())?;
        if left.is_empty() {
            return Some(at + 1);
        }
    }
    None
}

/// Whether these are the changes 1 to `head`.
fn is_whole(log: &[Pulled], head: u64) -> bool {
    log.len() as u64 == head && log.iter().zip(1..).all(|(pulled, seq)| pulled.seq == seq)
}

/// Editing.
impl Replica {
    /// Makes a change: appends it to pending and applies it to the optimistic document. Section 10.6.
    ///
    /// - With its own sequencer the replica confirms it at once.
    /// - No ops make no change, and the answer is the nil id.
    /// - An action too large for one change becomes several, labelled `(1/n)`, and the id is the last one's.
    /// - A replica that is read-only, or a value or an op that no change can carry, puts the change with [`Replica::refused`]
    ///   and leaves the document as it is.
    pub fn edit(&mut self, label: &str, ops: Vec<Op>) -> ChangeId {
        self.edit_based(label, ops, self.state.head)
    }

    /// The same as `edit`, for an edit whose author had seen the document at `base_seq` and nothing later: a text import
    /// (`lang::Imported`). The change is stamped with that sequence number and the log hash there, "and that is what the
    /// conflict notices of 10.6 must compare against". `base_seq` is not above the confirmed head. Section 10.4, step 5.
    pub fn edit_based(&mut self, label: &str, ops: Vec<Op>, base_seq: u64) -> ChangeId {
        if ops.is_empty() {
            return ChangeId::NIL;
        }
        let base_seq = base_seq.min(self.state.head);
        if let Some(why) = self.read_only().map(|why| format!("read-only: {why}")) {
            return self.refuse_edit(label, ops, base_seq, why);
        }
        if ops.iter().any(|op| matches!(op, Op::Undecodable(_))) {
            // It would be sent as the text it holds, and others might read ops in that.
            return self.refuse_edit(label, ops, base_seq, "text that did not decode is not an op".into());
        }
        let parts = match split(label, &ops, ops.len()) {
            Ok(parts) => parts,
            Err(why) => return self.refuse_edit(label, ops, base_seq, why),
        };
        self.drop_entries(|entry| entry.undone);
        let count = parts.len();
        let mut last = ChangeId::NIL;
        for (at, ops) in parts.into_iter().enumerate() {
            let change = self.stamp(part_label(label, at + 1, count), ops, base_seq);
            last = change.id;
            let inverse = self.make(change, None).inverse;
            let confirmed = !self.state.remote;
            self.state.undo.push(UndoEntry { change: last, inverse, confirmed, undone: false, joined: false });
        }
        last
    }

    fn refuse_edit(&mut self, label: &str, ops: Vec<Op>, base_seq: u64, why: String) -> ChangeId {
        let change = self.stamp(label.to_string(), ops, base_seq);
        let id = change.id;
        self.own(id);
        self.refuse(change, why);
        id
    }

    fn own(&mut self, id: ChangeId) {
        if self.state.mine.insert(id) {
            self.dirty.mine.push(id);
        }
    }

    fn stamp(&mut self, label: String, ops: Vec<Op>, base_seq: u64) -> Change {
        Change {
            id: ChangeId(self.ids.next()),
            replica: self.state.id,
            prev: self.last_made(),
            base_seq,
            base_hash: self.hash_at(base_seq),
            format: OP_FORMAT,
            apply_rev: self.program.rev,
            label,
            ops,
        }
    }

    /// "The previous change made in the same file, confirmed or not; nil for the first."
    fn last_made(&self) -> ChangeId {
        let confirmed =
            || self.state.log.iter().rev().map(|pulled| pulled.change.id).find(|id| self.state.mine.contains(id));
        self.state.pending.last().map(|pending| pending.change.id).or_else(confirmed).unwrap_or(ChangeId::NIL)
    }

    /// The log hash at a sequence number that is not above the head.
    fn hash_at(&self, seq: u64) -> [u8; 32] {
        usize::try_from(seq).ok().and_then(|seq| self.state.hashes.get(seq)).copied().unwrap_or_default()
    }

    /// Queues a change, or confirms it where the replica is the sequencer, and applies it to the optimistic document.
    fn make(&mut self, change: Change, waits_for: Option<ChangeId>) -> Applied {
        self.own(change.id);
        let applied = (self.program.apply)(&mut self.optimistic, &change, &mut StateDigest::default()).applied;
        if self.state.remote {
            self.state.pending.push(PendingChange { change, sent: false, waits_for });
        } else {
            let seq = self.state.head.saturating_add(1);
            self.fold(Pulled { seq, change, user: None, server_ms: None }, true, &mut Folded::default());
        }
        applied
    }

    /// Undoes the newest step not yet undone: a new change made of guarded inverses, or, when the change to undo was never
    /// sent, its removal from the queue. None: there is nothing to undo (10.3). Section 10.6.
    ///
    /// The step is off the stack whatever comes of it, unless the replica is read-only: what could not be put back is in the
    /// report, and the next undo reaches the step below.
    pub fn undo(&mut self) -> Option<UndoReport> {
        let stack = &self.state.undo;
        let last = stack.iter().rposition(|entry| !entry.undone)?;
        let before = stack.get(..last)?.iter().rev().take_while(|entry| !entry.undone);
        let joins = stack.get(..=last)?.iter().rev().take_while(|entry| entry.joined);
        self.turn(last - before.zip(joins).count(), last, "undo")
    }

    /// Puts back what the last undo took away, with the mirror-image guards. None: there is nothing to redo (10.3).
    /// Section 10.6.
    pub fn redo(&mut self) -> Option<UndoReport> {
        let stack = &self.state.undo;
        let first = stack.iter().position(|entry| entry.undone)?;
        let more = stack.iter().skip(first + 1).take_while(|entry| entry.undone && entry.joined).count();
        self.turn(first, first + more, "redo")
    }

    /// Takes a step of the undo stack, the entries `first` to `last`, to its other side. Undo and redo are one mechanism
    /// (`doc/undo.rs`), and so are their two rules for a change that is not confirmed (10.3).
    fn turn(&mut self, first: usize, last: usize, word: &str) -> Option<UndoReport> {
        let mut step = self.state.undo.get(first..=last)?.to_vec();
        let undoing = step.iter().any(|entry| !entry.undone);
        if undoing {
            // The last change made is the first to be taken back. The other side is stored in that order.
            step.reverse();
        }
        let mut turned = Turned::default();
        if self.stop.is_some() {
            step.iter().for_each(|entry| turned.leave(&entry.inverse));
            return Some(turned.report);
        }
        for entry in step {
            self.turn_change(entry, word, &mut turned);
        }
        let mut made = turned.made;
        if undoing {
            made.reverse();
        }
        for (at, entry) in made.iter_mut().enumerate() {
            (entry.undone, entry.joined) = (undoing, at > 0);
        }
        self.state.undo.splice(first..=last, made);
        if turned.stale {
            self.rebase();
        }
        Some(turned.report)
    }

    /// Takes back what one change of a step did.
    fn turn_change(&mut self, entry: UndoEntry, word: &str, turned: &mut Turned) {
        let newest = self.state.pending.last().filter(|last| last.change.id == entry.change && !last.sent);
        if let Some(PendingChange { change, waits_for, .. }) = newest.cloned() {
            // Rule 1. If the dropped change was itself the undo of one still pending, the step is that one again.
            self.state.pending.pop();
            turned.stale = true;
            turned.made.push(UndoEntry {
                change: waits_for.unwrap_or(change.id),
                inverse: change.ops,
                confirmed: waits_for.is_none(),
                undone: false,
                joined: false,
            });
            return;
        }

        // Rule 2.
        let target = self.pending_label(entry.change);
        let waits_for = target.is_some().then_some(entry.change);
        let label = match target.or_else(|| self.log_label(entry.change)) {
            Some(label) => format!("{word} {label}"),
            None => word.to_string(),
        };
        let parts = if waits_for.is_some() {
            // What a held undo is made of is settled when it is released, and so is how many changes it takes. Until then it
            // is one, however large, and also when its target does nothing at present: it may do something where it lands.
            vec![entry.inverse]
        } else {
            let Divided { parts, left, .. } = divide(&label, &entry.inverse);
            turned.leave(&left);
            parts
        };
        if turned.stale && !parts.is_empty() {
            self.rebase();
            turned.stale = false;
        }
        if parts.is_empty() {
            // The change did nothing, or nothing of it can be taken back. There is no change on the other side either.
            turned.made.push(UndoEntry {
                change: ChangeId::NIL,
                inverse: Vec::new(),
                confirmed: true,
                undone: false,
                joined: false,
            });
        }
        let count = parts.len();
        for (at, ops) in parts.into_iter().enumerate() {
            let change = self.stamp(part_label(&label, at + 1, count), ops.clone(), self.state.head);
            let id = change.id;
            let applied = self.make(change, waits_for);
            turned.report.change = Some(id);
            turned.report.held |= waits_for.is_some();
            turned.missed(not_undone(&ops, &applied));
            let confirmed = !self.state.remote;
            turned.made.push(UndoEntry {
                change: id,
                inverse: applied.inverse,
                confirmed,
                undone: false,
                joined: false,
            });
        }
    }

    /// Takes entries off the undo stack. What is left of a step stays one step, and does not become part of the one before.
    fn drop_entries(&mut self, gone: impl Fn(&UndoEntry) -> bool) {
        let mut headless = false;
        self.state.undo.retain_mut(|entry| {
            if gone(entry) {
                headless |= !entry.joined;
                return false;
            }
            entry.joined &= !headless;
            headless = false;
            true
        });
    }

    fn pending_label(&self, id: ChangeId) -> Option<String> {
        self.state.pending.iter().find(|pending| pending.change.id == id).map(|pending| pending.change.label.clone())
    }

    fn log_label(&self, id: ChangeId) -> Option<String> {
        let seq = usize::try_from(*self.seqs.get(&id)?).ok()?;
        self.state.log.get(seq.checked_sub(1)?).map(|pulled| pulled.change.label.clone())
    }
}

/// A slot as notices and reports name it. A `Loc` can name a field; for anything else it names the record alone.
pub(super) fn loc(record: RecordId, slot: Option<&SlotName>) -> Loc {
    let field = match slot {
        Some(SlotName::Field(key)) => Some(key.clone()),
        _ => None,
    };
    Loc { record, field, tokens: None }
}

/// The label of one of the changes that an action became.
fn part_label(label: &str, part: usize, of: usize) -> String {
    if of > 1 {
        format!("{label} ({part}/{of})")
    } else {
        label.to_string()
    }
}

/// What a step of the undo stack has become so far on its other side.
#[derive(Default)]
struct Turned {
    /// in the order they were made or dropped
    made: Vec<UndoEntry>,
    report: UndoReport,
    /// Changes were dropped from the queue and are still in the optimistic document.
    stale: bool,
}

impl Turned {
    /// These ops of the undo are not carried out.
    fn leave(&mut self, ops: &[Op]) {
        self.missed(ops.iter().filter_map(Op::target).map(|(record, slot)| loc(record, Some(&slot))).collect());
    }

    fn missed(&mut self, slots: Vec<Loc>) {
        self.report.not_undone.extend(slots);
    }
}

/// Cuts an undo into changes that keep to the limits of 10.6. It is made of guards, so it is larger than what it undoes, and
/// the values it puts back can be larger still.
fn divide(label: &str, undo: &[Op]) -> Divided {
    let (mut fit, mut left, mut reason) = (Vec::new(), Vec::new(), None);
    for op in undo {
        match split(label, std::slice::from_ref(op), undo.len()) {
            Ok(_) => fit.push(op.clone()),
            Err(why) => {
                left.push(op.clone());
                reason.get_or_insert(why);
            }
        }
    }
    // Each of them fits a change of its own, with the same room.
    let parts = split(label, &fit, undo.len()).unwrap_or_default();
    Divided { parts, left, why: reason.unwrap_or_default() }
}

/// An undo in changes.
struct Divided {
    parts: Vec<Vec<Op>>,
    /// The ops that no change can carry. The others do not depend on them: what is too large writes a value or a note.
    left: Vec<Op>,
    /// why there are such ops
    why: String,
}

/// Cuts the ops of one action into changes that keep to the limits of 10.6, or says why that cannot be done. `most`: no
/// label counts more parts than this.
fn split(label: &str, ops: &[Op], most: usize) -> Result<Vec<Vec<Op>>, String> {
    let too_large = |op: &Op| {
        let field = |value: &ExprSrc| value.0.len() > MAX_FIELD_BYTES;
        let note = |note: &Option<String>| note.as_ref().is_some_and(|note| note.len() > MAX_FIELD_BYTES);
        match op {
            Op::Insert { fields, note: text, .. } => fields.values().any(field) || note(text),
            Op::SetField { value, .. } => value.as_ref().is_some_and(field),
            Op::SetNote { note: text, .. } => note(text),
            _ => false,
        }
    };
    let inner = |op: &Op| match op {
        Op::Guarded { op, .. } => too_large(op),
        op => too_large(op),
    };
    if ops.iter().any(inner) {
        return Err(format!("E-FIELD-TOO-LARGE: a value is at most {MAX_FIELD_BYTES} bytes"));
    }
    // The change without its ops, with the longest numbers it can have.
    let frame = Change {
        id: ChangeId::NIL,
        replica: ReplicaId(0),
        prev: ChangeId::NIL,
        base_seq: u64::MAX,
        base_hash: [0; 32],
        format: u16::MAX,
        apply_rev: u16::MAX,
        label: part_label(label, most, most),
        ops: Vec::new(),
    };
    let room = MAX_CHANGE_BYTES.saturating_sub(encode_change(&frame).len());
    // One op in a list: its own length, and two for the brackets or for the comma.
    let size = |op: &Op| encode_ops(std::slice::from_ref(op)).len();

    let mut parts: Vec<Vec<Op>> = Vec::new();
    let mut left = 0;
    let mut add = |op: Op, size: usize| {
        match parts.last_mut() {
            Some(part) if size <= left && part.len() < MAX_CHANGE_OPS => part.push(op),
            _ => {
                left = room;
                parts.push(vec![op]);
            }
        }
        left = left.saturating_sub(size);
    };
    for op in ops {
        let bytes = size(op);
        if bytes <= room {
            add(op.clone(), bytes);
            continue;
        }
        // "An `Insert` whose fields alone would exceed the cap is emitted with the fields that fit, and the rest follow as
        // `SetField`s."
        let Op::Insert { id, parent, after, kind, name, fields, note } = op else {
            return Err(format!("one op is larger than a change may be, {MAX_CHANGE_BYTES} bytes"));
        };
        let insert = |fields: BTreeMap<Sym, ExprSrc>| Op::Insert {
            id: *id,
            parent: *parent,
            after: *after,
            kind: kind.clone(),
            name: name.clone(),
            fields,
            note: note.clone(),
        };
        let mut bytes = size(&insert(BTreeMap::new()));
        if bytes > room {
            return Err(format!("one op is larger than a change may be, {MAX_CHANGE_BYTES} bytes"));
        }
        let (mut fit, mut rest) = (BTreeMap::new(), Vec::new());
        for (key, value) in fields {
            let set = Op::SetField { id: *id, field: key.clone(), value: Some(value.clone()) };
            // A field takes less room inside the `Insert` than by itself.
            let more = size(&set);
            if bytes + more <= room {
                bytes += more;
                fit.insert(key.clone(), value.clone());
            } else if more <= room {
                rest.push((set, more));
            } else {
                return Err(format!("one field is larger than a change may be, {MAX_CHANGE_BYTES} bytes"));
            }
        }
        add(insert(fit), bytes);
        for (set, more) in rest {
            add(set, more);
        }
    }
    Ok(parts)
}

/// Folding and rebasing.
impl Replica {
    /// Folds the next change of the log. `tell`: raise the notices it gives; a re-fold does not repeat them.
    fn fold(&mut self, pulled: Pulled, tell: bool, folded: &mut Folded) {
        let change = &pulled.change;
        let (id, base_seq) = (change.id, change.base_seq);
        let own = self.state.mine.contains(&id);
        let state = &mut self.state;
        let tracked = fold_with(self.program.apply, &mut state.confirmed, &mut self.digest, &mut state.hashes, change);
        state.head = state.confirmed.seq;
        self.dirty.records.extend(tracked.records.iter().copied());
        folded.count += 1;

        let mismatch = matches!(tracked.applied.adjusted[..], [(_, Adjustment::BaseMismatch)]);
        if tell {
            self.tell_of(change, &tracked);
        }
        self.seqs.insert(id, pulled.seq);
        self.edits.push(Some(tracked.edits));
        if mismatch && own {
            folded.lost.push(id);
            let why = "made on a log that is not the server's: it has no effect anywhere".to_string();
            self.refuse(change.clone(), why);
        } else if own {
            folded.confirmed.insert(id, tracked.applied.inverse);
        } else if mismatch {
            // A number at or above its own says nothing about either log.
            folded.mismatch |= base_seq < pulled.seq;
        }
        self.state.log.push(pulled);
    }

    /// What follows from having folded: inverses, released undos, the queue, and the optimistic document unless `in_step`
    /// says that it already is what it would become.
    /// `again`: these are changes that had been confirmed before.
    fn settle(&mut self, folded: Folded, in_step: bool, again: bool) {
        for entry in &mut self.state.undo {
            if let Some(inverse) = folded.confirmed.get(&entry.change) {
                // An entry that waits for nothing, and here its change is: it was dropped unsent, and a copy of this file,
                // made while it was pending, has pushed it. The step is on that side again.
                entry.undone ^= entry.confirmed && !again;
                (entry.inverse, entry.confirmed) = (inverse.clone(), true);
            }
        }
        let seqs = &self.seqs;
        self.state.pending.retain(|pending| !seqs.contains_key(&pending.change.id));
        let mut stale = !in_step || !folded.lost.is_empty();
        self.forget(folded.lost);
        let mut targets: Vec<ChangeId> = self.state.pending.iter().filter_map(|pending| pending.waits_for).collect();
        targets.dedup();
        for target in targets {
            if let Some(inverse) = folded.confirmed.get(&target) {
                stale |= self.release(target, inverse);
            }
        }
        if stale {
            self.rebase();
        }
    }

    /// Makes the undo that waited for `target` of the confirmed inverse, "wherever it landed". It may have to put back far more
    /// than it seemed when it was made, so this is where it is cut into changes. Whether the optimistic document is to be
    /// built again is the answer.
    ///
    /// An undo can be more than one change before that: `attach` queues the log as it was. Those keep their ids, and their
    /// number too, because a copy of this file has them as well.
    fn release(&mut self, target: ChangeId, inverse: &[Op]) -> bool {
        let of_target = self.state.pending.iter().filter(|pending| pending.waits_for == Some(target));
        let held: Vec<PendingChange> = of_target.cloned().collect();
        let (Some(first), Some(last)) = (held.first(), held.last()) else { return false };
        let label = &first.change.label;
        let whole = label.strip_suffix(&part_label("", 1, held.len())).unwrap_or(label);
        let Divided { mut parts, mut left, mut why } = divide(whole, inverse);
        let is_awaited = |change: ChangeId| self.state.pending.iter().any(|pending| pending.waits_for == Some(change));
        if parts.len() > held.len() && held.iter().any(|undo| undo.sent || is_awaited(undo.change.id)) {
            left.extend(parts.split_off(held.len()).into_iter().flatten());
            why = "the undo has become too large for the changes it was made as".into();
        }

        let count = parts.len();
        let mut parts = parts.into_iter();
        let mut stale = false;
        for (at, undo) in held.iter().enumerate() {
            let Some(pending) = self.state.pending.iter_mut().find(|pending| pending.change.id == undo.change.id)
            else {
                continue;
            };
            // One that has nothing left to do is still a change that was made, and is pushed like one.
            let ops = parts.next().unwrap_or_default();
            stale |= pending.change.ops != ops;
            (pending.change.ops, pending.waits_for) = (ops, None);
            if !undo.sent {
                pending.change.label = part_label(whole, at + 1, count);
            }
        }
        let mut behind = last.change.id;
        for (at, ops) in parts.enumerate() {
            stale = true;
            let label = part_label(whole, held.len() + at + 1, count);
            let id = ChangeId(self.ids.next());
            self.follow(behind, Change { id, prev: behind, label, ops, ..last.change.clone() });
            behind = id;
        }
        if !left.is_empty() {
            let rest = self.stamp(whole.to_string(), left, self.state.head);
            self.own(rest.id);
            self.refuse(rest, why);
        }
        stale
    }

    /// Queues a change directly behind the pending `behind`, as a part of the same step of the undo stack.
    fn follow(&mut self, behind: ChangeId, change: Change) {
        let id = change.id;
        self.own(id);
        for pending in self.state.pending.iter_mut().filter(|pending| !pending.sent && pending.change.prev == behind) {
            pending.change.prev = id;
        }
        let at = self.state.pending.iter().position(|pending| pending.change.id == behind);
        let at = at.map_or(self.state.pending.len(), |at| at + 1);
        self.state.pending.insert(at, PendingChange { change, sent: false, waits_for: None });

        // There is no entry when an edit has cleared what could be redone.
        let Some(at) = self.state.undo.iter().position(|entry| entry.change == behind) else { return };
        let Some(entry) = self.state.undo.get_mut(at) else { return };
        let mut new =
            UndoEntry { change: id, inverse: Vec::new(), confirmed: false, undone: entry.undone, joined: true };
        if entry.undone {
            // The next to redo comes first, and that is the last made.
            std::mem::swap(&mut new.joined, &mut entry.joined);
            self.state.undo.insert(at, new);
        } else {
            self.state.undo.insert(at + 1, new);
        }
    }

    /// "Set `optimistic` to a copy of `confirmed` and re-apply every remaining pending change." The provisional inverses
    /// are taken again on the way, and an undo that waits for its target is made of the new one: all of it in its first change
    /// if it has several, until `release` deals it out.
    fn rebase(&mut self) {
        self.optimistic = self.state.confirmed.clone();
        let mut digest = StateDigest::default();
        let mut inverses: BTreeMap<ChangeId, Vec<Op>> = BTreeMap::new();
        let mut undone = BTreeSet::new();
        for pending in &mut self.state.pending {
            if let Some((target, inverse)) = pending.waits_for.and_then(|target| inverses.get_key_value(&target)) {
                pending.change.ops = if undone.insert(*target) { inverse.clone() } else { Vec::new() };
            }
            let applied = (self.program.apply)(&mut self.optimistic, &pending.change, &mut digest).applied;
            inverses.insert(pending.change.id, applied.inverse);
        }
        for entry in self.state.undo.iter_mut().filter(|entry| !entry.confirmed) {
            if let Some(inverse) = inverses.remove(&entry.change) {
                entry.inverse = inverse;
            }
        }
    }

    /// Changes that will never have an effect leave the undo stack, and so do the undos that waited for them.
    fn forget(&mut self, mut gone: Vec<ChangeId>) {
        while let Some(id) = gone.pop() {
            self.drop_entries(|entry| entry.change == id);
            let waiting = self.state.pending.iter().filter(|pending| pending.waits_for == Some(id));
            let waiting: Vec<ChangeId> = waiting.map(|pending| pending.change.id).collect();
            for undo in waiting {
                self.unqueue(undo);
                gone.push(undo);
            }
        }
    }

    /// Takes a change out of the queue. The next one, if it has not been sent, follows on the one before.
    fn unqueue(&mut self, id: ChangeId) -> Option<Change> {
        let at = self.state.pending.iter().position(|pending| pending.change.id == id)?;
        let change = self.state.pending.remove(at).change;
        for pending in self.state.pending.iter_mut().filter(|pending| !pending.sent && pending.change.prev == id) {
            pending.change.prev = change.prev;
        }
        Some(change)
    }

    /// Keeps a change that was not taken, for its author.
    fn refuse(&mut self, change: Change, reason: String) {
        if self.state.refused.iter().all(|refused| refused.change.id != change.id) {
            self.tell(Notice::Refused { change: change.id, reason: reason.clone() });
            self.state.refused.push(RefusedChange { change, reason });
        }
    }

    /// Folds the whole log from 1 with the running program, "since stale state is the cheap explanation".
    fn fold_again(&mut self, log: Vec<Pulled>) {
        let before = (std::mem::take(&mut self.state.hashes), self.state.folded_rev, self.state.confirmed.clone());
        let to_write = self.dirty.records.clone();
        self.clear_confirmed();
        let mut folded = Folded::default();
        for pulled in log {
            self.fold(pulled, false, &mut folded);
        }
        if before == (self.state.hashes.clone(), self.state.folded_rev, self.state.confirmed.clone()) {
            self.dirty.records = to_write;
        } else {
            self.dirty.refolded = true;
        }
        // What was never sent can still say what it was really made on.
        for pending in self.state.pending.iter_mut().filter(|pending| !pending.sent) {
            let base = usize::try_from(pending.change.base_seq).ok().and_then(|seq| self.state.hashes.get(seq));
            pending.change.base_hash = base.copied().unwrap_or(pending.change.base_hash);
            pending.change.apply_rev = self.program.rev;
        }
        self.settle(folded, false, true);
        self.stop = None;
        self.judge(true);
    }

    /// The first foreign change that was made on another log than this one by an `apply` that is not older: the fault may be
    /// here. Section 10.6.
    fn divergence(&self) -> Option<Notice> {
        let differs = |pulled: &&Pulled| {
            let change = &pulled.change;
            change.apply_rev >= self.program.rev
                && change.base_seq < pulled.seq
                && change.base_hash != self.hash_at(change.base_seq)
                && !self.state.mine.contains(&change.id)
        };
        let change = &self.state.log.iter().find(differs)?.change;
        Some(Notice::Diverged { seq: change.base_seq, author: change.replica, their_rev: change.apply_rev })
    }

    /// "The replica that saw the mismatch then decides about itself."
    fn judge(&mut self, tell: bool) {
        if self.stop.is_some() {
            return;
        }
        if let Some(diverged) = self.divergence() {
            if tell {
                self.tell(diverged);
            }
            let why = "this program folds the document's history differently from another one: update it".to_string();
            self.stop = Some(Stop { why, pulls: true });
        }
    }

    /// Goes read-only for good: nothing more is asked of the server.
    fn halt(&mut self, why: String) {
        self.tell(Notice::ReadOnly { why: why.clone() });
        self.stop = Some(Stop { why, pulls: false });
    }
}

/// Syncing.
impl Replica {
    /// What the replica needs next. None: nothing to do until an edit or a head move, or an answer is outstanding.
    /// Section 10.6.
    ///
    /// The changes of a push are marked as sent here, so `take_dirty` is to be committed before the push leaves (10.5).
    pub fn next_request(&mut self) -> Option<Request> {
        let (request, in_flight) = self.plan()?;
        if let InFlight::Push(ids) = &in_flight {
            for pending in self.state.pending.iter_mut().take(ids.len()) {
                pending.sent = true;
            }
        }
        self.in_flight = Some(in_flight);
        Some(request)
    }

    fn plan(&self) -> Option<(Request, InFlight)> {
        if self.in_flight.is_some() || !self.state.remote {
            return None;
        }
        if let Some(have) = &self.refold {
            let request = Request::LocalLog { after: have.len() as u64, max_count: MAX_PULL_CHANGES };
            return Some((request, InFlight::LocalLog));
        }
        if self.stop.as_ref().is_some_and(|stop| !stop.pulls) {
            return None;
        }
        if !self.connected {
            // A replica that has pulled nothing cannot tell whether the document was ever created.
            let request = if self.state.head == 0 { Request::Create { title: self.title() } } else { Request::Head };
            return Some((request, InFlight::Head));
        }
        if self.server_head > self.state.head {
            let request =
                Request::Pull { after: self.state.head, max_count: MAX_PULL_CHANGES, max_bytes: MAX_PULL_BYTES };
            return Some((request, InFlight::Pull));
        }
        // A replica that has diverged "still pushes the changes it already has pending" (10.5): it may be the one that is
        // right, and if it is not they come back to their author as refused.
        let batch = self.batch();
        if !batch.is_empty() {
            let ids = batch.iter().map(|change| change.id).collect();
            return Some((Request::Push(batch), InFlight::Push(ids)));
        }
        let hash = *self.wanted.front()?;
        Some((Request::GetBlob(hash), InFlight::Blob(hash)))
    }

    /// The first pending changes, up to one that is held and within the caps of a push. The first one is always among them, as
    /// a page always holds a change: if it is too large, the server says so, and the queue goes on without it.
    fn batch(&self) -> Vec<Change> {
        let mut bytes = 0;
        let free = self.state.pending.iter().take(MAX_PUSH_CHANGES).take_while(|pending| pending.waits_for.is_none());
        let fits = free.enumerate().take_while(|(at, pending)| {
            bytes += encode_change(&pending.change).len();
            *at == 0 || bytes <= MAX_PUSH_BYTES
        });
        fits.map(|(_, pending)| pending.change.clone()).collect()
    }

    /// What to call the document on the server: the title its `document` block states as plain text, or that block's name.
    fn title(&self) -> String {
        let kind = RecordKind::Block(KindRef::Builtin("document".into()));
        let doc = &self.optimistic;
        let Some(record) = doc.records.values().find(|record| record.kind == kind && doc.is_live(record.id)) else {
            return String::new();
        };
        let stated = |field: &Field| {
            let text = field.value.as_ref()?.0.trim().strip_prefix('"')?.strip_suffix('"')?.to_string();
            (!text.contains(['"', '\\', '{'])).then_some(text)
        };
        let title = record.fields.get(TITLE).and_then(stated);
        title.or_else(|| record.name.as_ref().map(|name| name.to_string())).unwrap_or_default()
    }

    /// Takes in what came back for a request: folds pulled changes, rebases what is pending, settles pushes, and
    /// says what happened. Section 10.6.
    pub fn handle(&mut self, response: Response) -> SyncOutcome {
        let known = self.state.notices.len();
        let mut out = SyncOutcome::default();
        let got_somewhere = match (response, self.in_flight.take()) {
            (Response::Head(head), asked) => {
                let solicited = matches!(asked, Some(InFlight::Head));
                if !solicited {
                    self.in_flight = asked;
                }
                self.take_head(head.seq, head.format, solicited)
            }
            (Response::Pushed(results), Some(InFlight::Push(ids))) => self.take_results(&ids, results, &mut out),
            (Response::Pulled(page), Some(InFlight::LocalLog)) => self.take_local_log(page),
            (Response::Pulled(page), Some(InFlight::Pull)) => self.take_page(page, &mut out),
            (Response::Blob(hash, bytes), Some(InFlight::Blob(asked))) if hash == asked => {
                self.wanted.retain(|wanted| *wanted != hash);
                if BlobHash::of(&bytes) == hash {
                    out.blobs.push((hash, bytes));
                } else {
                    out.failed = Some(TransportError::BadBlob);
                }
                true
            }
            (Response::Failed(error), asked) => {
                self.take_failure(&error, asked);
                out.failed = Some(error);
                false
            }
            // Not an answer to what was asked: a driver's mistake, which must not be taken for one.
            (_, asked) => {
                self.in_flight = asked;
                false
            }
        };
        out.notices = self.state.notices.iter().skip(known).cloned().collect();
        out.more = got_somewhere && self.plan().is_some();
        out
    }

    fn take_head(&mut self, seq: u64, format: u16, solicited: bool) -> bool {
        if format > OP_FORMAT {
            self.halt(format!(
                "E-FORMAT-NEWER: the document is in op format {format}, and this program knows {OP_FORMAT}"
            ));
        } else if seq >= self.state.head {
            self.server_head = self.server_head.max(seq);
            self.connected |= solicited;
        } else if solicited {
            let head = self.state.head;
            self.halt(format!("the server is at change {seq} and this file at {head}: the server has lost history, or the document there is another one"));
        } else {
            // An old answer to a subscription is no evidence. Ask.
            self.connected = false;
        }
        true
    }

    fn take_failure(&mut self, error: &TransportError, asked: Option<InFlight>) {
        match (error, asked) {
            (TransportError::NoSuchDocument, _) if self.state.head == 0 => self.connected = false,
            (TransportError::NoSuchDocument, _) => self.halt("the server does not have this document any more".into()),
            (TransportError::NoSuchBlob | TransportError::BadBlob, Some(InFlight::Blob(hash))) => {
                self.wanted.retain(|wanted| *wanted != hash);
            }
            _ => {}
        }
    }

    /// "The server returns the existing `seq` for a `ChangeId` it already has." The changes stay pending until they are
    /// pulled; only a refusal settles one here.
    fn take_results(&mut self, ids: &[ChangeId], results: Vec<PushResult>, out: &mut SyncOutcome) -> bool {
        let answered = !results.is_empty();
        let mut refused = false;
        for (id, result) in ids.iter().zip(results) {
            match result {
                PushResult::Sequenced(seq) if seq <= self.state.head => {
                    self.halt(format!("the server says that change {seq} is one that it did not hand out as that"));
                }
                PushResult::Sequenced(seq) => {
                    out.pushed += 1;
                    self.server_head = self.server_head.max(seq);
                }
                PushResult::Refused(reason) => {
                    if let Some(change) = self.unqueue(*id) {
                        self.refuse(change, reason);
                        self.forget(vec![*id]);
                        refused = true;
                    }
                }
            }
        }
        if refused {
            self.rebase();
        }
        answered
    }

    fn take_page(&mut self, page: Vec<Pulled>, out: &mut SyncOutcome) -> bool {
        let mut folded = Folded::default();
        // While nothing comes back but the queue itself, in its order, the optimistic document stays as it is.
        let mut in_step = true;
        for pulled in page {
            if let Some(ours) = pulled.seq.checked_sub(1).and_then(|at| self.state.log.get(usize::try_from(at).ok()?)) {
                if ours.change.id == pulled.change.id {
                    continue;
                }
                self.halt(format!("change {} is another one on the server than here", pulled.seq));
                break;
            }
            if pulled.seq != self.state.head.saturating_add(1) {
                break;
            }
            if pulled.change.format > OP_FORMAT {
                self.halt(format!(
                    "E-FORMAT-NEWER: change {} is in op format {}, and this program knows {OP_FORMAT}",
                    pulled.seq, pulled.change.format
                ));
                break;
            }
            if self.seqs.contains_key(&pulled.change.id) {
                self.halt(format!("the server hands out one change twice, the second time as {}", pulled.seq));
                break;
            }
            in_step &= self.state.pending.get(folded.count).is_some_and(|pending| pending.change == pulled.change);
            self.fold(pulled, true, &mut folded);
        }
        let (count, mismatch) = (folded.count, folded.mismatch);
        out.pulled = count as u64;
        if count > 0 {
            self.settle(folded, in_step, false);
        } else {
            // The server has nothing where it said it had. The next head will tell.
            self.server_head = self.state.head;
            self.connected = false;
        }
        self.server_head = self.server_head.max(self.state.head);
        if mismatch && self.verified {
            self.judge(true);
        } else if mismatch && self.refold.is_none() {
            self.refold = Some(Vec::new());
        }
        count > 0
    }

    fn take_local_log(&mut self, page: Vec<Pulled>) -> bool {
        let Some(mut have) = self.refold.take() else { return false };
        let empty = page.is_empty();
        have.extend(page);
        if (have.len() as u64) < self.state.head && !empty {
            self.refold = Some(have);
        } else if is_whole(&have, self.state.head) {
            self.fold_again(have);
        } else {
            self.halt(LOG_INCOMPLETE.into());
        }
        true
    }

    /// Blocking convenience: one request, one handle. With nothing to ask for, it asks whether the head has moved.
    /// Section 10.6.
    ///
    /// It is for a replica that lives in memory. A driver with a store has to commit between `next_request` and the push,
    /// and answers `Request::LocalLog` from its file; here the log in memory answers it.
    pub fn sync_step(&mut self, t: &mut dyn Transport) -> SyncOutcome {
        if self.in_flight.is_none() && self.state.remote && self.plan().is_none() {
            self.connected = false;
        }
        let Some(request) = self.next_request() else { return SyncOutcome::default() };
        let response = request.send(t, self.state.doc);
        self.handle(response.unwrap_or_else(|| Response::Pulled(self.state.log.clone())))
    }
}

/// The parameter of a `document` block that holds its title (8.1).
const TITLE: &str = "title";

impl ReplicaState {
    /// The state of a document that has no history, with the replica as its own sequencer.
    pub fn new(doc: DocId, id: ReplicaId) -> ReplicaState {
        ReplicaState {
            doc,
            id,
            remote: false,
            folded_rev: APPLY_REV,
            confirmed: Document::new(doc),
            head: 0,
            hashes: vec![log_hash_start(doc)],
            log: Vec::new(),
            pending: Vec::new(),
            undo: Vec::new(),
            mine: BTreeSet::new(),
            notices: Vec::new(),
            refused: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplicaState {
    pub doc: DocId,
    pub id: ReplicaId,
    pub remote: bool,
    pub folded_rev: u16,
    pub confirmed: Document,
    pub head: u64,
    /// the log hash at every sequence number up to head
    pub hashes: Vec<[u8; 32]>,
    /// the confirmed log, change 1 first: what an author had seen, an undo's target and `attach` are read from it
    pub log: Vec<Pulled>,
    pub pending: Vec<PendingChange>,
    pub undo: Vec<UndoEntry>,
    pub mine: BTreeSet<ChangeId>,
    pub notices: Vec<Notice>,
    pub refused: Vec<RefusedChange>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingChange {
    pub change: Change,
    /// the server may have it, from here or from a copy of this file
    pub sent: bool,
    /// an undo is held until this change is confirmed, and is then made of its confirmed inverse (10.3)
    pub waits_for: Option<ChangeId>,
}

/// One change of the undo stack. Those not undone come first, the newest last; the undone ones follow, the next to redo
/// first. A step of the stack is one change, or several when its undo did not fit one (`joined`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoEntry {
    /// the change that brought the step to where it is: the edit, or its undo, or the redo of that; nil when that took no
    /// change
    pub change: ChangeId,
    /// what takes it to the other side: the inverse of `change`, or, when `change` was dropped unsent, its ops
    pub inverse: Vec<Op>,
    /// false: `change` is pending, and `inverse` still the provisional one
    pub confirmed: bool,
    pub undone: bool,
    /// it is one step with the entry before it: they are undone and redone together
    pub joined: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedChange {
    pub change: Change,
    pub reason: String,
}

/// What `Store::commit` writes. The rest of what it stores (`remote`, `folded_rev`, the head) it reads from
/// [`Replica::state`].
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ReplicaDelta {
    /// new log rows, each with its log hash; after a re-fold every row there is, in place of those stored
    pub confirmed: Vec<(Pulled, [u8; 32])>,
    /// records of `confirmed()` to rewrite from it
    pub records: Vec<RecordId>,
    // whole: both are short
    pub pending: Vec<PendingChange>,
    pub undo: Vec<UndoEntry>,
    // additions
    pub mine: Vec<ChangeId>,
    pub notices: Vec<Notice>,
    pub refused: Vec<RefusedChange>,
    /// how many of the stored notices, the oldest first, have been acknowledged; taken off before `notices` are added
    pub acknowledged: usize,
    /// doc_* is to be rebuilt whole from `confirmed()`, and log_changes from `confirmed`
    pub refolded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct UndoReport {
    /// the change that was made, the last one if it took several; None when an unsent change was dropped instead, or there was
    /// nothing to do or nothing that could be done
    pub change: Option<ChangeId>,
    /// it is not pushed until its target is confirmed (10.3)
    pub held: bool,
    /// the slots it could not put back
    pub not_undone: Vec<Loc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SyncOutcome {
    /// changes folded
    pub pulled: u64,
    /// changes the server gave a number
    pub pushed: u64,
    /// there is a next request, and this step got somewhere: false after a failure, for the driver to wait and try again
    pub more: bool,
    pub notices: Vec<Notice>,
    /// what stopped the step
    pub failed: Option<TransportError>,
    /// assets that arrived and are what they claim to be, for the driver to store
    pub blobs: Vec<(BlobHash, Vec<u8>)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Notice {
    /// one of my ops did not have its plain effect
    Adjusted {
        change: ChangeId,
        op: usize,
        how: Adjustment,
    },
    /// I replaced a value touched by a change I had not seen
    Overwrote {
        change: ChangeId,
        op: usize,
        theirs: ChangeId,
    },
    /// someone replaced a value I wrote
    Overwritten {
        mine: ChangeId,
        by: ChangeId,
        at: Loc,
    },
    /// a delete and an edit that did not see each other
    DeletedUnseen {
        delete: ChangeId,
        edit: ChangeId,
        at: Loc,
    },
    Refused {
        change: ChangeId,
        reason: String,
    },
    ReadOnly {
        why: String,
    },
    /// a change's base_hash is not this log's hash at seq
    Diverged {
        seq: u64,
        author: ReplicaId,
        their_rev: u16,
    },
}
