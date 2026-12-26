//! What the sync tests share: a store that holds only what `take_dirty` has told it, a peer that drives a replica as a
//! program with a file does, and an oracle that works the notices out from the log by brute force.
#![allow(dead_code)]

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::ids::*;
use orbit_core::sync::*;

use crate::doc_support::*;

/// Ids that count up, and go on counting after a restart.
#[derive(Clone)]
pub struct Ids(Rc<Cell<u128>>);

impl Ids {
    pub fn from(first: u128) -> Ids {
        Ids(Rc::new(Cell::new(first)))
    }
}

impl IdSource for Ids {
    fn next(&mut self) -> u128 {
        self.0.replace(self.0.get() + 1)
    }
}

/// The `.orb` file of the tests. It is written from deltas alone, in the way the tables of 10.5 are: a record is written
/// again only when the delta names it, with the sibling it stands behind.
#[derive(Clone)]
pub struct File {
    pub state: ReplicaState,
    behind: BTreeMap<RecordId, Option<RecordId>>,
}

impl File {
    pub fn new(state: ReplicaState) -> File {
        let behind = state.confirmed.records.keys().map(|id| (*id, state.confirmed.previous_sibling(*id))).collect();
        File { state, behind }
    }

    /// One transaction. What the file then holds has to be what the replica holds.
    pub fn commit(&mut self, replica: &mut Replica) {
        let delta = replica.take_dirty();
        let now = replica.state();
        let state = &mut self.state;
        (state.remote, state.folded_rev) = (now.remote, now.folded_rev);
        let mut records = delta.records.clone();
        if delta.refolded {
            state.log.clear();
            state.hashes.truncate(1);
            state.confirmed.records.clear();
            self.behind.clear();
            records = now.confirmed.records.keys().copied().collect();
        }
        for (pulled, hash) in delta.confirmed {
            state.log.push(pulled);
            state.hashes.push(hash);
        }
        state.head = state.log.len() as u64;
        state.confirmed.seq = state.head;
        for id in records {
            state.confirmed.records.insert(id, now.confirmed.records[&id].clone());
            self.behind.insert(id, now.confirmed.previous_sibling(id));
        }
        let order = self.order();
        self.state.confirmed.order = order;
        let state = &mut self.state;
        state.pending = delta.pending;
        state.undo = delta.undo;
        state.mine.extend(delta.mine);
        state.notices.drain(..delta.acknowledged);
        state.notices.extend(delta.notices);
        state.refused.extend(delta.refused);
        assert!(self.state == *now, "the delta does not say all that changed");
    }

    fn order(&self) -> BTreeMap<Option<RecordId>, Vec<RecordId>> {
        let mut next = BTreeMap::new();
        for (id, behind) in &self.behind {
            next.insert((self.state.confirmed.records[id].parent, *behind), *id);
        }
        let parents: BTreeSet<Option<RecordId>> = next.keys().map(|(parent, _)| *parent).collect();
        let siblings = |parent| {
            let first = next.get(&(parent, None)).copied();
            std::iter::successors(first, |id| next.get(&(parent, Some(*id))).copied()).collect()
        };
        parents.into_iter().map(|parent| (parent, siblings(parent))).collect()
    }

    /// `Request::LocalLog`, in small pages.
    pub fn log(&self, after: u64) -> Vec<Pulled> {
        self.state.log.iter().skip(after as usize).take(7).cloned().collect()
    }
}

/// Where a process is killed. Section 10.7, case 15.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kill {
    /// after the request was made and before anything was written
    BeforeCommit,
    /// after "sent" was written and before the request left
    BeforeSend,
    /// after the server answered
    BeforeHandle,
    /// after the answer was taken in and before that was written
    AfterHandle,
}

/// A user, their file and the process that has it open.
pub struct Peer {
    pub user: String,
    pub replica: Replica,
    pub file: File,
    pub ids: Ids,
    pub program: Program,
}

impl Peer {
    /// A new file, not attached to anything. `first_id` is the id of the first change it makes.
    pub fn local(user: &str, first_id: u128) -> Peer {
        let id = ReplicaId(first_id);
        Peer::open(user, File::new(ReplicaState::new(DOC, id)), Ids::from(first_id), Program::RUNNING)
    }

    pub fn open(user: &str, file: File, ids: Ids, program: Program) -> Peer {
        let replica = Replica::with_program(file.state.clone(), Box::new(ids.clone()), program);
        let mut peer = Peer { user: user.into(), replica, file, ids, program };
        peer.commit();
        peer
    }

    /// Attached to the hub, and not yet synced.
    pub fn new(user: &str, first_id: u128) -> Peer {
        let mut peer = Peer::local(user, first_id);
        peer.attach();
        peer
    }

    /// The file is copied, and the copy opened by someone else.
    pub fn copy(&self, user: &str, first_id: u128) -> Peer {
        Peer::open(user, self.file.clone(), Ids::from(first_id), self.program)
    }

    pub fn commit(&mut self) {
        self.file.commit(&mut self.replica);
    }

    pub fn attach(&mut self) {
        self.replica.attach();
        self.commit();
    }

    pub fn edit(&mut self, ops: Vec<Op>) -> ChangeId {
        let id = self.replica.edit("edit", ops);
        self.commit();
        id
    }

    pub fn undo(&mut self) -> Option<UndoReport> {
        let report = self.replica.undo();
        self.commit();
        report
    }

    pub fn redo(&mut self) -> Option<UndoReport> {
        let report = self.replica.redo();
        self.commit();
        report
    }

    /// The process ends, whatever it had not written is gone, and another one opens the file.
    pub fn restart(&mut self) {
        self.replica = Replica::with_program(self.file.state.clone(), Box::new(self.ids.clone()), self.program);
        self.commit();
    }

    /// One request and its answer, with the commits of 10.5. None: there is nothing to ask for.
    pub fn step(&mut self, hub: &mut MemoryHub, kill: Option<Kill>) -> Option<SyncOutcome> {
        let request = self.replica.next_request()?;
        if kill == Some(Kill::BeforeCommit) {
            self.restart();
            return Some(SyncOutcome::default());
        }
        self.commit();
        if kill == Some(Kill::BeforeSend) {
            self.restart();
            return Some(SyncOutcome::default());
        }
        let response = match &request {
            Request::LocalLog { after, .. } => Response::Pulled(self.file.log(*after)),
            request => request.send(&mut hub.link(&self.user), DOC).expect("a request for the server"),
        };
        if kill == Some(Kill::BeforeHandle) {
            self.restart();
            return Some(SyncOutcome::default());
        }
        let outcome = self.replica.handle(response);
        if kill == Some(Kill::AfterHandle) {
            self.restart();
            return Some(outcome);
        }
        self.commit();
        Some(outcome)
    }

    /// Hears where the server is, as from a subscription, and syncs until there is nothing to do.
    pub fn sync(&mut self, hub: &mut MemoryHub) {
        if let Some(log) = hub.log(DOC) {
            self.replica.handle(Response::Head(Head { seq: log.len() as u64, format: OP_FORMAT }));
        }
        for _ in 0..20_000 {
            if self.step(hub, None).is_none() {
                return;
            }
        }
        panic!("{} never comes to rest", self.user);
    }

    pub fn confirmed(&self) -> String {
        outline(self.replica.confirmed())
    }

    pub fn optimistic(&self) -> String {
        outline(self.replica.optimistic())
    }

    pub fn log_hash(&self) -> [u8; 32] {
        *self.replica.state().hashes.last().unwrap()
    }

    /// The notices, sorted: what is told does not depend on when it was.
    pub fn told(&self) -> BTreeSet<String> {
        sorted(self.replica.notices())
    }
}

pub fn sorted(notices: &[Notice]) -> BTreeSet<String> {
    let set: BTreeSet<String> = notices.iter().map(|notice| format!("{notice:?}")).collect();
    assert_eq!(set.len(), notices.len(), "a notice is told once");
    set
}

/// Ends all trouble and syncs everybody until nobody has anything to do.
pub fn quiesce(hub: &mut MemoryHub, peers: &mut [Peer]) {
    hub.heal();
    for _ in 0..3 {
        for peer in peers.iter_mut() {
            peer.sync(hub);
        }
    }
}

/// 10.7, case 1: every replica holds the hub's fold, and nothing is pending.
pub fn assert_converged(hub: &MemoryHub, peers: &[Peer]) -> Log {
    let mut log = Log::new();
    for pulled in hub.log(DOC).unwrap() {
        log.fold(pulled.change);
    }
    for peer in peers {
        let user = &peer.user;
        assert_eq!(outline(peer.replica.confirmed()), outline(&log.doc), "{user}");
        assert_eq!(hex(&state_hash(peer.replica.confirmed())), hex(&state_hash(&log.doc)), "{user}");
        assert_eq!(hex(&peer.log_hash()), hex(log.hashes.last().unwrap()), "{user}");
        assert!(peer.replica.state().pending.is_empty(), "{user}");
        assert_eq!(peer.replica.optimistic(), peer.replica.confirmed(), "{user}");
        assert_eq!(peer.replica.read_only(), None, "{user}");
    }
    log
}

/// The notices of 10.6 that a file with these changes of its own should hold, worked out from the text of the spec over the
/// whole log, with every state kept and no state shared with the replica.
pub fn oracle(changes: &[Change], mine: &BTreeSet<ChangeId>) -> BTreeSet<String> {
    struct Touch {
        op: usize,
        record: RecordId,
        slot: Option<SlotName>,
        before: Document,
        after: Document,
    }
    let seq_of: BTreeMap<ChangeId, u64> = changes.iter().zip(1..).map(|(change, seq)| (change.id, seq)).collect();
    let above = |doc: &Document, id: RecordId| -> Vec<RecordId> { doc.ancestors(id).map(|record| record.id).collect() };
    let at = |touch: &Touch| {
        let field = match &touch.slot {
            Some(SlotName::Field(key)) => Some(key.clone()),
            _ => None,
        };
        Loc { record: touch.record, field, tokens: None }
    };

    let mut told = BTreeSet::new();
    let mut doc = Document::new(DOC);
    let mut touches: Vec<Vec<Touch>> = Vec::new();
    for (change, seq) in changes.iter().zip(1u64..) {
        // What the author had seen: up to the base, and their own chain of changes, however long.
        let mut chain = BTreeSet::new();
        let mut next = change.prev;
        while let Some(seq) = seq_of.get(&next) {
            chain.insert(next);
            next = changes[*seq as usize - 1].prev;
        }
        let unseen =
            |other: ChangeId| other != change.id && seq_of[&other] > change.base_seq && !chain.contains(&other);
        let concerns = |other: ChangeId| mine.contains(&other) != mine.contains(&change.id);
        let mut tell = |notice: Notice| {
            told.insert(format!("{notice:?}"));
        };

        // The state after each op, by folding the change cut short.
        let cut = |ops: usize| {
            let mut state = doc.clone();
            let applied = state.apply(&Change { ops: change.ops[..ops].to_vec(), ..change.clone() });
            (state, applied)
        };
        let (after, applied) = cut(change.ops.len());
        let mut done = Vec::new();
        for (op, what) in change.ops.iter().enumerate() {
            let nothing = |(at, how): &(usize, Adjustment)| {
                *at == op && (how.is_no_op() || (*how == Adjustment::BadName && !matches!(what, Op::Insert { .. })))
            };
            if applied.adjusted.contains(&(0, Adjustment::Undecodable)) || applied.adjusted.iter().any(nothing) {
                continue;
            }
            let (record, slot) = match what {
                Op::Insert { id, .. } => (*id, None),
                other => other.target().map(|(id, slot)| (id, Some(slot))).unwrap(),
            };
            done.push(Touch { op, record, slot, before: cut(op).0, after: cut(op + 1).0 });
        }

        if mine.contains(&change.id) {
            for (op, how) in &applied.adjusted {
                if !matches!(how, Adjustment::Replaced(_)) {
                    tell(Notice::Adjusted { change: change.id, op: *op, how: how.clone() });
                }
            }
        }
        for touch in &done {
            // The last touch of the slot this op overwrote.
            if let Some(slot) = &touch.slot {
                let last = touch.before.records[&touch.record].slot(slot).touched;
                if last != ChangeId::NIL && unseen(last) && concerns(last) {
                    if mine.contains(&change.id) {
                        tell(Notice::Overwrote { change: change.id, op: touch.op, theirs: last });
                    } else {
                        tell(Notice::Overwritten { mine: last, by: change.id, at: at(touch) });
                    }
                }
            }
        }
        // Tombstones the change ran into, each told at the first op that met it.
        let mut met = BTreeSet::new();
        for touch in &done {
            for state in [&touch.after, &touch.before] {
                for id in above(state, touch.record).into_iter().chain([touch.record]) {
                    let Some(record) = state.records.get(&id).filter(|record| record.deleted) else { continue };
                    if id == touch.record && touch.slot == Some(SlotName::Live) {
                        continue;
                    }
                    let delete = record.by.live.touched;
                    if delete != change.id && unseen(delete) && concerns(delete) && met.insert(id) {
                        tell(Notice::DeletedUnseen { delete, edit: change.id, at: at(touch) });
                    }
                }
            }
        }
        // The window of each delete.
        for touch in &done {
            let inner = match &change.ops[touch.op] {
                Op::Guarded { op, .. } => op,
                op => op,
            };
            if !matches!(inner, Op::Delete { .. }) {
                continue;
            }
            let gone = touch.record;
            for (earlier, edits) in changes[..seq as usize - 1].iter().zip(&touches) {
                if !unseen(earlier.id) || !concerns(earlier.id) {
                    continue;
                }
                let first = edits.iter().find(|edit| {
                    let own_flag = edit.slot == Some(SlotName::Live);
                    let moved_out = edit.slot == Some(SlotName::Place)
                        && above(&edit.before, edit.record).contains(&gone)
                        && !above(&edit.after, edit.record).contains(&gone);
                    (edit.record == gone && !own_flag) || above(&after, edit.record).contains(&gone) || moved_out
                });
                if let Some(edit) = first {
                    tell(Notice::DeletedUnseen { delete: change.id, edit: earlier.id, at: at(edit) });
                }
            }
        }
        doc = after;
        touches.push(done);
    }
    told
}
