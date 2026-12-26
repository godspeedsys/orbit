//! Work package: foundation. The memo table of 3.4. Queries are numbered as they are first asked for, and the entries refer
//! to one another by number, in both directions.
//!
//! What 3.4 describes as going from a request down through all that it read is done here from the other end. When the
//! revision moves on, the inputs that an edit may have changed are read again; each entry above one that did change becomes
//! suspect. A request for a suspect entry verifies what it read, with early cutoff, as 3.4 says; any other entry holds
//! without a look at what is below it. So an edit costs what it reaches, and not the size of the document.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

use crate::diag::Diag;
use crate::doc::Document;
use crate::eval::query::BodyRef;
use crate::eval::{Blocked, Query};
use crate::ids::RecordId;

pub(crate) type AnyArc = Arc<dyn Any + Send + Sync>;

/// The number of a query in its table.
pub(crate) type Id = u32;

/// One entry of the memo table (3.4).
pub(crate) struct Entry {
    pub value: Result<AnyArc, Blocked>,
    pub diags: Vec<Diag>,
    pub print: u128,
    /// what it read, with the fingerprints it saw
    pub deps: Arc<[(Id, u128)]>,
    /// the longest chain of queries from here to an input; 0 for a blocked value, which starts no new one
    pub depth: u32,
    /// It runs again at every revision: it lies on a cycle, it panicked, or it is too deep, and what it read does not say
    /// whether that is still so.
    pub volatile: bool,
    /// The query under which its diagnostics are sorted, when it is not this one: the first of a cycle.
    pub home: Option<Arc<Query>>,
}

struct Slot {
    query: Arc<Query>,
    entry: Option<Entry>,
    /// The query runs, or its reads are being verified.
    open: bool,
    /// Something below the entry has changed since it was found to hold.
    suspect: bool,
    /// the queries whose entries list this one among what they read
    readers: Vec<Id>,
}

/// Multiplies and rotates: the keys are ids, which are hashes already, and short words. The table is only looked up in, never
/// gone through, so its order is of no consequence.
#[derive(Default)]
pub(crate) struct Quick(u64);

impl Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            self.write_u64(part.iter().fold(0, |n, b| (n << 8) | u64::from(*b)));
        }
    }
    fn write_u8(&mut self, x: u8) {
        self.write_u64(x.into());
    }
    fn write_u32(&mut self, x: u32) {
        self.write_u64(x.into());
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_u128(&mut self, x: u128) {
        self.write_u64(x as u64);
        self.write_u64((x >> 64) as u64);
    }
    fn write_usize(&mut self, x: usize) {
        self.write_u64(x as u64);
    }
}

/// What the edits since the last evaluation may have changed.
#[derive(Default, Debug)]
pub(crate) struct Touched {
    /// the records that differ in anything
    pub records: BTreeSet<RecordId>,
    /// The bodies whose statements, or the names, kinds or presence of those, may differ: the changed records and all that
    /// stand round them, before and after.
    pub bodies: BTreeSet<RecordId>,
    /// There are such statements at all.
    pub shape: bool,
}

impl Touched {
    /// Notes that the statements in or round these records are others than they were. Where a record stands only the document
    /// says that it is in, so a move is noted by the document from before and by the one from after.
    pub fn reshaped(&mut self, records: impl IntoIterator<Item = RecordId>, doc: &Document) {
        self.shape = true;
        for r in records {
            self.bodies.insert(r);
            self.bodies.extend(doc.ancestors(r).map(|r| r.id));
        }
    }
}

#[derive(Default)]
pub(crate) struct Memo {
    ids: HashMap<Arc<Query>, Id, BuildHasherDefault<Quick>>,
    /// None for a number that is free.
    slots: Vec<Option<Slot>>,
    free: Vec<Id>,
    /// the inputs that are about a record, and the others
    inputs: BTreeMap<RecordId, Vec<Id>>,
    wide: Vec<Id>,
    /// the entries that run again at every revision
    volatile: BTreeSet<Id>,
    /// the entries with diagnostics
    telling: BTreeSet<Id>,
    /// how many entries there were when the table was last cleared of what nothing reaches
    kept: usize,
}

/// How many entries more than after the last clearing are let stand.
const SPARE: usize = 1024;
/// How many entries a search for the roots above the diagnostics may look at before it goes from the roots instead.
const LOOKED_AT: usize = 50_000;

impl Memo {
    /// The number of a query, new when it is asked for the first time.
    pub fn id(&mut self, q: &Query) -> Id {
        if let Some(id) = self.ids.get(q) {
            return *id;
        }
        let query = Arc::new(q.clone());
        let slot = Some(Slot { query: query.clone(), entry: None, open: false, suspect: false, readers: Vec::new() });
        let id = match self.free.pop() {
            Some(id) => id,
            None => {
                self.slots.push(None);
                self.slots.len() as Id - 1
            }
        };
        if let Some(place) = self.slots.get_mut(id as usize) {
            *place = slot;
        }
        if q.is_input() {
            match about(q) {
                Some(r) => self.inputs.entry(r).or_default().push(id),
                None => self.wide.push(id),
            }
        }
        self.ids.insert(query, id);
        id
    }

    fn slot(&self, id: Id) -> Option<&Slot> {
        self.slots.get(id as usize)?.as_ref()
    }

    fn slot_mut(&mut self, id: Id) -> Option<&mut Slot> {
        self.slots.get_mut(id as usize)?.as_mut()
    }

    pub fn query(&self, id: Id) -> Option<Arc<Query>> {
        self.slot(id).map(|s| s.query.clone())
    }

    pub fn entry(&self, id: Id) -> Option<&Entry> {
        self.slot(id)?.entry.as_ref()
    }

    pub fn entry_mut(&mut self, id: Id) -> Option<&mut Entry> {
        self.slot_mut(id)?.entry.as_mut()
    }

    /// The entry, if it is known to hold at this revision.
    pub fn sound(&self, id: Id) -> Option<&Entry> {
        self.slot(id).filter(|s| !s.suspect)?.entry.as_ref()
    }

    /// `sound`, of a query that may never have been asked for.
    pub fn find(&self, q: &Query) -> Option<&Entry> {
        self.sound(*self.ids.get(q)?)
    }

    /// The entry was verified: it holds.
    pub fn clear(&mut self, id: Id) {
        if let Some(s) = self.slot_mut(id) {
            s.suspect = false;
        }
    }

    pub fn keep(&mut self, id: Id, entry: Entry) {
        let set = |all: &mut BTreeSet<Id>, is: bool| if is { all.insert(id) } else { all.remove(&id) };
        set(&mut self.volatile, entry.volatile);
        set(&mut self.telling, !entry.diags.is_empty());
        let new = entry.deps.clone();
        let Some(s) = self.slot_mut(id) else { return };
        let old = s.entry.replace(entry).map(|e| e.deps);
        s.suspect = false;
        let old: &[(Id, u128)] = old.as_deref().unwrap_or_default();
        if old.len() == new.len() && old.iter().zip(new.iter()).all(|((a, _), (b, _))| a == b) {
            return;
        }
        let ids = |deps: &[(Id, u128)]| deps.iter().map(|(d, _)| *d).collect::<BTreeSet<Id>>();
        let (old, new) = (ids(old), ids(&new));
        for d in old.difference(&new) {
            if let Some(s) = self.slot_mut(*d) {
                s.readers.retain(|r| *r != id);
            }
        }
        for d in new.difference(&old) {
            if let Some(s) = self.slot_mut(*d) {
                s.readers.push(id);
            }
        }
    }

    // ---- From one revision to the next ----

    /// The inputs that may have changed.
    pub fn stale(&self, touched: &Touched) -> Vec<(Id, Arc<Query>)> {
        let mut found = Vec::new();
        for r in touched.records.union(&touched.bodies) {
            found.extend(self.inputs.get(r).into_iter().flatten());
        }
        found.extend(&self.wide);
        let whole = |q: &Query| matches!(q, Query::Imperial | Query::Units | Query::Document);
        let with = |id: Id| Some((id, self.query(id)?));
        // Which statements there are does not change with their fields.
        let read = |(_, q): &(Id, Arc<Query>)| touched.shape || about(q).is_some() || whole(q);
        found.into_iter().filter_map(with).filter(read).collect()
    }

    /// Everything above these entries, and above those that run again in any case, is suspect.
    pub fn suspect(&mut self, changed: Vec<Id>) {
        let mut open: Vec<Id> = Vec::new();
        for id in changed {
            open.extend(self.slot(id).iter().flat_map(|s| &s.readers));
        }
        open.extend(&self.volatile);
        while let Some(id) = open.pop() {
            let Some(s) = self.slot_mut(id).filter(|s| !s.suspect) else { continue };
            s.suspect = true;
            open.extend(&s.readers);
        }
    }

    pub fn is_open(&self, id: Id) -> bool {
        self.slot(id).is_some_and(|s| s.open)
    }

    pub fn set_open(&mut self, id: Id, open: bool) {
        if let Some(s) = self.slot_mut(id) {
            s.open = open;
        }
    }

    /// Every query that has a number, by the number.
    pub fn queries(&self) -> impl Iterator<Item = &Query> {
        self.slots.iter().flatten().map(|s| &*s.query)
    }

    /// Every query that one has read, directly or through others.
    pub fn reached(&self, from: Id) -> Vec<Arc<Query>> {
        let mut seen = std::collections::BTreeSet::from([from]);
        let mut open = vec![from];
        let mut found = Vec::new();
        while let Some(id) = open.pop() {
            let Some(e) = self.entry(id) else { continue };
            for (d, _) in e.deps.iter() {
                if seen.insert(*d) {
                    open.push(*d);
                    found.extend(self.query(*d));
                }
            }
        }
        found
    }

    /// The entries with diagnostics that the roots lead to, in no particular order, and whether entries were dropped: now and
    /// then the table is cleared of those that no root leads to.
    pub fn told(&mut self, roots: &[Id]) -> (Vec<Id>, bool) {
        if self.ids.len() <= self.kept + self.kept / 4 + SPARE {
            if let Some(found) = self.told_from_below(roots) {
                return (found, false);
            }
        }
        let dropped = self.retain_reached(roots);
        (self.telling.iter().copied().collect(), dropped)
    }

    /// Few entries have diagnostics, and seldom is one far from a root. None when it is too long a way.
    fn told_from_below(&self, roots: &[Id]) -> Option<Vec<Id>> {
        if self.telling.is_empty() {
            return Some(Vec::new());
        }
        let mut is_root = vec![false; self.slots.len()];
        for r in roots {
            if let Some(x) = is_root.get_mut(*r as usize) {
                *x = true;
            }
        }
        let mut looked = 0;
        let mut found = Vec::new();
        for from in &self.telling {
            let mut seen = BTreeSet::from([*from]);
            let mut open = vec![*from];
            while let Some(id) = open.pop() {
                looked += 1;
                if looked > LOOKED_AT {
                    return None;
                }
                if is_root.get(id as usize) == Some(&true) {
                    found.push(*from);
                    break;
                }
                open.extend(self.slot(id).iter().flat_map(|s| &s.readers).filter(|r| seen.insert(**r)));
            }
        }
        Some(found)
    }

    /// Drops the entries that no root leads to. No entry that stays refers to a number that goes. True when something was
    /// dropped.
    pub fn retain_reached(&mut self, roots: &[Id]) -> bool {
        let mut seen = vec![false; self.slots.len()];
        let mut open: Vec<Id> = roots.to_vec();
        while let Some(id) = open.pop() {
            match seen.get_mut(id as usize) {
                Some(s) if !*s => *s = true,
                _ => continue,
            }
            if let Some(e) = self.entry(id) {
                open.extend(e.deps.iter().map(|(d, _)| *d));
            }
        }
        let stays = |id: &Id| seen.get(*id as usize) == Some(&true);
        self.inputs.retain(|_, all| {
            all.retain(stays);
            !all.is_empty()
        });
        self.wide.retain(stays);
        self.volatile.retain(stays);
        self.telling.retain(stays);
        let mut dropped = false;
        for (place, id) in self.slots.iter_mut().zip(0..) {
            if stays(&id) {
                if let Some(s) = place {
                    s.readers.retain(stays);
                }
                continue;
            }
            if let Some(slot) = place.take() {
                self.ids.remove(&slot.query);
                self.free.push(id);
                dropped = true;
            }
        }
        self.kept = self.ids.len();
        dropped
    }
}

/// The record that decides, with what is in it, what an input is. None for one that depends on more.
fn about(q: &Query) -> Option<RecordId> {
    match q {
        Query::Field(r, _) | Query::FieldNames(r) | Query::Name(r) | Query::KindOf(r) | Query::Known(r) => Some(*r),
        Query::Contains(r) | Query::Scope(Some(r)) => Some(*r),
        Query::Children(b) | Query::Defaults(b, _) => match b {
            BodyRef::Of(r) | BodyRef::Else(r) => Some(*r),
            BodyRef::File => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::InstId;

    fn holding(deps: &[Id]) -> Entry {
        Entry {
            value: Ok(Arc::new(())),
            diags: Vec::new(),
            print: 0,
            deps: deps.iter().map(|d| (*d, 0)).collect(),
            depth: 0,
            volatile: false,
            home: None,
        }
    }

    #[test]
    fn a_query_keeps_its_number() {
        let mut m = Memo::default();
        let (a, b) = (m.id(&Query::Top(InstId(1))), m.id(&Query::Top(InstId(2))));
        assert_ne!(a, b);
        assert_eq!(m.id(&Query::Top(InstId(1))), a);
        assert_eq!(*m.query(b).unwrap(), Query::Top(InstId(2)));
        assert!(m.entry(a).is_none() && m.find(&Query::Units).is_none());
    }

    #[test]
    fn what_no_root_reaches_is_dropped_and_its_number_used_again() {
        let mut m = Memo::default();
        let q = |i| Query::Top(InstId(i));
        let ids: Vec<Id> = (0..4).map(|i| m.id(&q(i))).collect();
        // 0 reads 1; 2 and 3 read each other and 1, and no root leads to them.
        m.keep(ids[0], holding(&[ids[1]]));
        m.keep(ids[1], holding(&[]));
        m.keep(ids[2], holding(&[ids[3], ids[1]]));
        m.keep(ids[3], holding(&[ids[2]]));
        assert!(m.retain_reached(&[ids[0]]));
        assert_eq!(m.queries().cloned().collect::<Vec<_>>(), [q(0), q(1)]);
        assert!(m.find(&q(2)).is_none() && m.entry(ids[3]).is_none());
        let new = m.id(&q(9));
        assert!(new == ids[2] || new == ids[3]);
        assert!(m.entry(new).is_none(), "nothing is left of what had the number");
        assert_eq!(m.id(&q(0)), ids[0]);
        assert!(m.retain_reached(&[ids[0]]));
        assert!(!m.retain_reached(&[ids[0]]));
    }

    #[test]
    fn what_is_above_a_change_is_suspect() {
        let mut m = Memo::default();
        let ids: Vec<Id> = (0..5).map(|i| m.id(&Query::Top(InstId(i)))).collect();
        // 0 reads 1 and 2, 1 reads 3, 4 reads 2.
        for (i, deps) in [(3, vec![]), (2, vec![]), (1, vec![3]), (0, vec![1, 2]), (4, vec![2])] {
            m.keep(ids[i], holding(&deps.iter().map(|d: &usize| ids[*d]).collect::<Vec<_>>()));
        }
        let sound = |m: &Memo| ids.iter().map(|i| m.sound(*i).is_some()).collect::<Vec<_>>();
        assert_eq!(sound(&m), [true; 5]);
        m.suspect(vec![ids[3]]);
        assert_eq!(sound(&m), [false, false, true, true, true], "not the changed one itself, which was read again");
        m.clear(ids[1]);
        // 0 runs and reads only 2 now: 3 is no longer below it.
        m.keep(ids[0], holding(&[ids[2]]));
        m.suspect(vec![ids[3]]);
        assert_eq!(sound(&m), [true, false, true, true, true]);
        m.suspect(vec![ids[2]]);
        assert_eq!(sound(&m), [false, false, true, true, false]);
        // One that runs again at every revision takes its readers with it.
        for i in [0, 1, 4] {
            m.clear(ids[i]);
        }
        m.keep(ids[1], Entry { volatile: true, ..holding(&[ids[3]]) });
        m.keep(ids[0], holding(&[ids[1]]));
        m.suspect(vec![]);
        assert_eq!(sound(&m), [false, false, true, true, true]);
    }

    #[test]
    fn diagnostics_count_when_a_root_is_above_them() {
        let mut m = Memo::default();
        let ids: Vec<Id> = (0..5).map(|i| m.id(&Query::Top(InstId(i)))).collect();
        let told = |deps: &[Id]| Entry { diags: vec![crate::lang::expr::checker::diag("E-TYPE", "x".into())], ..holding(deps) };
        m.keep(ids[0], holding(&[ids[1]]));
        m.keep(ids[1], told(&[ids[2]]));
        m.keep(ids[2], told(&[]));
        // 3 and 4 are read by no root.
        m.keep(ids[3], told(&[ids[2], ids[4]]));
        m.keep(ids[4], told(&[]));
        assert_eq!(m.told(&[ids[0]]), (vec![ids[1], ids[2]], false));
        assert!(m.retain_reached(&[ids[0]]));
        assert_eq!(m.told(&[ids[0]]), (vec![ids[1], ids[2]], false));
        assert_eq!(m.told(&[ids[2]]).0, [ids[2]]);
    }
}
