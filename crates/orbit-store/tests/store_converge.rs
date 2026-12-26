//! The convergence properties of 10.7 with two to four replicas that each live in a real `.orb` file and sync through a
//! `MemoryHub` with faults: random edits of the same few records, undo, redo, stale imports, acknowledged notices, kills and
//! copies of the files. What is compared at the end is what the files hold. The notices are checked against an oracle that
//! shares nothing with the replica.
//!
//! Not here: what 10.7 says of evaluated models (case 1) and of the text importer (cases 5, 8 and 12).

#[path = "../../orbit-core/tests/doc_support/mod.rs"]
mod doc_support;
mod store_support;
#[path = "../../orbit-core/tests/sync_support/mod.rs"]
mod sync_support;

use std::collections::{BTreeMap, BTreeSet};

use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::ids::*;
use orbit_core::lang::TextBase;
use orbit_core::sync::*;
use proptest::prelude::*;
use proptest::sample::Index;
use store_support::*;
use sync_support::{oracle, Kill};

/// What one op does, chosen by numbers that are read against the document at the time.
type Seed = (u8, u16, u16, u16);

#[derive(Clone, Debug)]
enum Act {
    Edit(Vec<Seed>),
    /// An edit by someone who saw the document some changes ago, with the base row of the text it came from.
    Import(Vec<Seed>, u8),
    Undo,
    Redo,
    Acknowledge(u8),
    /// some requests, in good order
    Sync(u8),
    Trouble(Fault),
    /// The process is killed at one of the four points of a request.
    Kill(Kill),
    /// The process is killed between an edit and its commit.
    KillEdit(Vec<Seed>),
    Restart,
    Cut(bool),
    Attach,
    /// The file is copied, and somebody else opens the copy.
    Copy,
}

fn seeds() -> impl Strategy<Value = Vec<Seed>> {
    prop::collection::vec(any::<Seed>(), 1..4)
}

/// What a user does by themselves.
fn alone() -> impl Strategy<Value = Act> {
    prop_oneof![
        10 => seeds().prop_map(Act::Edit),
        2 => (seeds(), any::<u8>()).prop_map(|(seeds, back)| Act::Import(seeds, back)),
        4 => Just(Act::Undo),
        2 => Just(Act::Redo),
        1 => (1..3u8).prop_map(Act::Acknowledge),
        1 => seeds().prop_map(Act::KillEdit),
        1 => Just(Act::Restart),
    ]
}

fn shared() -> impl Strategy<Value = Act> {
    let fault = prop_oneof![
        Just(Fault::LostRequest),
        Just(Fault::LostResponse),
        Just(Fault::Duplicate),
        (0..12u64).prop_map(Fault::Delay),
        Just(Fault::Throttle { retry_after_ms: 5 }),
    ];
    let kill = prop_oneof![
        Just(Kill::BeforeCommit),
        Just(Kill::BeforeSend),
        Just(Kill::BeforeHandle),
        Just(Kill::AfterHandle),
    ];
    prop_oneof![
        21 => alone(),
        10 => (1..8u8).prop_map(Act::Sync),
        3 => fault.prop_map(Act::Trouble),
        3 => kill.prop_map(Act::Kill),
        1 => any::<bool>().prop_map(Act::Cut),
    ]
}

/// The same with files that are copied and attached at any time.
fn with_copies() -> impl Strategy<Value = Act> {
    prop_oneof![16 => shared(), 1 => Just(Act::Attach), 2 => Just(Act::Copy)]
}

/// An op on the records there are. `own` is a field that nobody but this user writes.
fn op(seed: Seed, doc: &Document, own: &str, new: &mut impl FnMut() -> u128) -> Op {
    let (what, a, b, d) = seed;
    let ids: Vec<u128> = doc.records.keys().map(|id| id.0).collect();
    let pick = |n: u16| ids.get(n as usize % ids.len().max(1)).copied();
    let named = |n: u16| ["a", "b", "a_2"][n as usize % 3];
    let place = |n: u16, m: u16| {
        let parent = pick(n).filter(|id| !n.is_multiple_of(4) && doc.records[&r(*id)].kind == RecordKind::Group);
        let siblings = doc.children(parent.map(r));
        (parent, siblings.get(m as usize % (siblings.len() + 1)).map(|id| id.0))
    };
    let Some(id) = pick(a) else { return group(new(), None, None, named(b)) };
    match what % 18 {
        0..=2 => {
            let (parent, after) = place(b, d);
            let kind = if d % 2 == 0 { RecordKind::Group } else { wall() };
            insert_kind(new(), parent, after, kind, named(a))
        }
        3..=8 => {
            let field = ["w", "h", own][b as usize % 3];
            if d % 5 > 0 {
                set(id, field, &format!("{d}m"))
            } else {
                reset(id, field)
            }
        }
        9 => name(id, named(b)),
        10 => unname(id),
        11 => note(id, &format!("{d}")),
        12..=14 => {
            let (parent, after) = place(b, d);
            mv(id, parent, after)
        }
        15 | 16 => del(id),
        _ => restore(id),
    }
}

/// Users, their files and their server, and what the test knows to have happened.
struct World {
    hub: MemoryHub,
    peers: Vec<FilePeer>,
    /// beside each peer, the notices they have acknowledged
    seen: Vec<BTreeSet<String>>,
    /// and the last text they have imported
    texts: Vec<Option<TextBase>>,
    /// every change that was made and written, and not taken back unsent
    standing: BTreeSet<ChangeId>,
    /// taken back before they were sent
    dropped: BTreeSet<ChangeId>,
    /// each undo and redo with the change it takes back
    turned: Vec<(ChangeId, ChangeId)>,
    /// how many records have been given an id
    records: u128,
    copies: usize,
}

const PATH: &str = "model.oil";

impl World {
    /// `count` files that are attached to one server and hold the same four records.
    fn attached(count: usize) -> World {
        let peers = (0..count).map(|at| FilePeer::attached(&format!("user{at}"), 0x1_0000 * (at as u128 + 1)));
        let mut world = World::of(peers.collect());
        world.edit(
            0,
            vec![
                group(1, None, None, "g"),
                insert(2, None, Some(1), "a"),
                group(3, Some(1), None, "a"),
                insert(4, Some(3), None, "x"),
            ],
        );
        world.settle();
        world
    }

    fn of(mut peers: Vec<FilePeer>) -> World {
        peers.iter_mut().for_each(|peer| peer.watched = false);
        World {
            hub: MemoryHub::new(),
            seen: vec![BTreeSet::new(); peers.len()],
            texts: vec![None; peers.len()],
            peers,
            standing: BTreeSet::new(),
            dropped: BTreeSet::new(),
            turned: Vec::new(),
            records: 0,
            copies: 0,
        }
    }

    fn edit(&mut self, at: usize, ops: Vec<Op>) {
        let id = self.peers[at].edit(ops);
        self.standing.insert(id);
    }

    fn settle(&mut self) {
        quiesce(&mut self.hub, &mut self.peers);
    }

    fn ops(&mut self, at: usize, seeds: &[Seed]) -> Vec<Op> {
        let own = format!("own{at}");
        let doc = self.peers[at].replica.optimistic();
        let mut new = || {
            self.records += 1;
            1000 * (at as u128 + 1) + self.records
        };
        seeds.iter().map(|seed| op(*seed, doc, &own, &mut new)).collect()
    }

    /// Everything the server has to tell so far has been seen.
    fn acknowledge(&mut self, at: usize, upto: usize) {
        let replica = &mut self.peers[at].replica;
        let upto = upto.min(replica.notices().len());
        self.seen[at].extend(replica.notices()[..upto].iter().map(|notice| format!("{notice:?}")));
        replica.acknowledge(upto);
        self.peers[at].commit();
    }

    fn run(&mut self, acts: Vec<(Index, Act)>) {
        for (who, act) in acts {
            let at = who.index(self.peers.len());
            self.act(at, act);
            // The optimistic document is what the definition says at every moment.
            let replica = &self.peers[at].replica;
            let mut expected = replica.confirmed().clone();
            for pending in &replica.state().pending {
                expected.apply(&pending.change);
            }
            assert_eq!(replica.optimistic(), &expected);
            expected.check().unwrap();
        }
    }

    fn act(&mut self, at: usize, act: Act) {
        match act {
            Act::Edit(seeds) => {
                let ops = self.ops(at, &seeds);
                self.edit(at, ops);
            }
            Act::Import(seeds, back) => {
                let ops = self.ops(at, &seeds);
                let peer = &mut self.peers[at];
                let seq = peer.replica.state().head.saturating_sub(u64::from(back % 6));
                let id = peer.replica.edit_based("import", ops, seq);
                let base = TextBase { path: PATH.into(), text: format!("{id:?}"), idmap: vec![RecordId(id.0)], seq };
                peer.commit_with(Some(&base), &[]);
                self.standing.insert(id);
                self.texts[at] = Some(base);
            }
            Act::Undo | Act::Redo => self.turn(at, matches!(act, Act::Undo)),
            Act::Acknowledge(upto) => self.acknowledge(at, upto.into()),
            Act::Sync(steps) => {
                let peer = &mut self.peers[at];
                if let Some(log) = self.hub.log(DOC) {
                    peer.replica.handle(Response::Head(Head { seq: log.len() as u64, format: OP_FORMAT }));
                }
                for _ in 0..steps {
                    peer.step(&mut self.hub);
                }
            }
            Act::Trouble(fault) => self.hub.inject(&self.peers[at].user, fault),
            Act::Kill(kill) => {
                self.peers[at].step_until(&mut self.hub, Some(kill));
            }
            Act::KillEdit(seeds) => {
                let ops = self.ops(at, &seeds);
                self.peers[at].replica.edit("lost", ops);
                self.peers[at].restart();
            }
            Act::Restart => {
                let peer = &mut self.peers[at];
                assert_stored(&peer.path, &peer.replica);
                peer.restart();
            }
            Act::Cut(cut) => self.hub.partition(&self.peers[at].user, cut),
            Act::Attach => self.attach(at),
            Act::Copy => {
                if self.peers.len() < 4 {
                    self.copies += 1;
                    let user = format!("copy{}", self.copies);
                    let copy = self.peers[at].copy(&user, 0x100_0000 * self.copies as u128);
                    self.peers.push(copy);
                    self.seen.push(self.seen[at].clone());
                    self.texts.push(self.texts[at].clone());
                }
            }
        }
    }

    fn turn(&mut self, at: usize, undo: bool) {
        let queued = |peer: &FilePeer| -> BTreeSet<ChangeId> {
            peer.replica.state().pending.iter().map(|pending| pending.change.id).collect()
        };
        let peer = &mut self.peers[at];
        let before = queued(peer);
        let mut stack = peer.replica.state().undo.iter();
        let entry = if undo { stack.rfind(|entry| !entry.undone) } else { stack.find(|entry| entry.undone) };
        let target = entry.map(|entry| entry.change);
        let report = if undo { peer.undo() } else { peer.redo() };
        if let Some(change) = report.and_then(|report| report.change) {
            self.standing.insert(change);
            // The redo of a change that was dropped is that change made again.
            if !self.dropped.contains(&target.unwrap()) {
                self.turned.push((change, target.unwrap()));
            }
        }
        for dropped in before.difference(&queued(peer)) {
            self.standing.remove(dropped);
            self.dropped.insert(*dropped);
        }
    }

    /// Everything that was confirmed here is confirmed again by the server, and told again.
    fn attach(&mut self, at: usize) {
        if self.peers[at].replica.state().remote {
            return;
        }
        self.acknowledge(at, usize::MAX);
        self.seen[at].clear();
        self.peers[at].attach();
        if let Some(text) = &mut self.texts[at] {
            text.seq = 0;
        }
    }

    /// What each user sees in the field that is theirs, by record.
    fn own_values(&self) -> Vec<BTreeMap<RecordId, Option<String>>> {
        let of = |(at, peer): (usize, &FilePeer)| {
            let own: Sym = format!("own{at}").as_str().into();
            let records = peer.replica.optimistic().records.values();
            let value = |record: &Record| Some(record.fields.get(&own)?.value.as_ref()?.0.to_string());
            records.map(|record| (record.id, value(record))).collect()
        };
        self.peers.iter().enumerate().map(of).collect()
    }

    /// Cases 1, 2, 3, 6, 9, 14 and 15, once nobody has anything left to do.
    fn check(mut self) -> Log {
        let own = self.own_values();
        self.settle();
        let log = assert_converged(&self.hub, &self.peers);
        let sequenced: BTreeSet<ChangeId> = log.changes.iter().map(|change| change.id).collect();
        assert_eq!(sequenced.len(), log.changes.len(), "each change is sequenced once");
        let missing: Vec<_> = self.standing.difference(&sequenced).collect();
        assert!(missing.is_empty(), "no change is lost: {missing:?}");
        if self.copies == 0 {
            // A copy of a file may push what the file has taken back.
            assert!(self.dropped.is_disjoint(&sequenced), "a change that was taken back unsent is on the server");
            assert_eq!(sequenced.len(), self.standing.len(), "nor is there one that nobody made");
            // Case 3. Nobody else writes these fields, so their last word stands, on every replica alike.
            for (at, values) in own.iter().enumerate() {
                let own: Sym = format!("own{at}").as_str().into();
                for (id, value) in values {
                    let field = log.doc.records[id].fields.get(&own);
                    let now = field.and_then(|field| Some(field.value.as_ref()?.0.to_string()));
                    assert_eq!(&now, value, "{own} of {id:?}");
                }
            }
        }

        // Case 6, 10.3, "which inverse": whenever an undo was made and wherever it landed, it is made of what its target
        // really did.
        let place: BTreeMap<ChangeId, usize> =
            log.changes.iter().enumerate().map(|(at, change)| (change.id, at)).collect();
        for (undo, target) in &self.turned {
            if let (Some(undo), Some(target)) = (place.get(undo), place.get(target)) {
                assert_eq!(log.changes[*undo].ops, log.folded[*target].applied.inverse);
            }
        }
        // Case 2.
        for op in log.changes.iter().flat_map(|change| &change.ops) {
            if let Op::Insert { id, .. } = op {
                assert!(log.doc.records.contains_key(id), "every record that anybody inserted exists");
            }
        }
        // Cases 9 and 14: a file holds the notices that name its own changes, and no others.
        for (at, peer) in self.peers.iter().enumerate() {
            let state = reopened(&peer.path);
            assert_eq!(state.refused, [], "{}", peer.user);
            let told = peer.told();
            assert!(told.is_disjoint(&self.seen[at]), "{}: told twice", peer.user);
            let told: BTreeSet<String> = told.union(&self.seen[at]).cloned().collect();
            assert_eq!(told, oracle(&log.changes, &state.mine), "{}", peer.user);
            assert_eq!(peer.store.text_base(PATH).unwrap(), self.texts[at], "{}", peer.user);
        }
        log
    }
}

fn converge(count: usize, acts: Vec<(Index, Act)>) {
    let mut world = World::attached(count);
    world.run(acts);
    world.check();
}

/// Case 14, at random: two files, and copies of them made and attached at any time.
fn copies(before: Vec<Act>, acts: Vec<(Index, Act)>) {
    let mut world = World::of(vec![FilePeer::local("original", 0x1_0000), FilePeer::attached("other", 0x2_0000)]);
    world.edit(0, vec![group(1, None, None, "g"), insert(2, None, Some(1), "a"), insert(4, Some(1), None, "x")]);
    for act in before {
        world.act(0, act);
    }
    world.act(0, Act::Copy);
    world.run(acts);
    for at in 0..world.peers.len() {
        world.attach(at);
    }
    world.check();
}

/// Case 7: "replaying any prefix of pushes or pulls changes nothing", not one byte of any file.
fn replay(acts: Vec<(Index, Act)>, from: Index, upto: Index) {
    let mut world = World::attached(3);
    world.run(acts);
    world.settle();
    let log = world.hub.log(DOC).unwrap();
    let from = from.index(log.len());
    let part = &log[from..=from + upto.index(log.len() - from)];
    for batch in part.chunks(MAX_PUSH_CHANGES) {
        let changes: Vec<Change> = batch.iter().map(|pulled| pulled.change.clone()).collect();
        let seqs: Vec<PushResult> = batch.iter().map(|pulled| PushResult::Sequenced(pulled.seq)).collect();
        assert_eq!(world.hub.push(DOC, &changes).unwrap(), seqs);
    }
    assert_eq!(world.hub.log(DOC).unwrap(), log);
    for peer in &mut world.peers {
        let before = std::fs::read(&peer.path).unwrap();
        // Make it ask, and answer with changes it has.
        peer.replica.handle(Response::Head(Head { seq: log.len() as u64 + 1, format: OP_FORMAT }));
        assert!(matches!(peer.replica.next_request(), Some(Request::Pull { .. })));
        assert_eq!(peer.replica.handle(Response::Pulled(part.to_vec())), SyncOutcome::default());
        peer.commit();
        assert!(std::fs::read(&peer.path).unwrap() == before, "{}", peer.user);
    }
    assert_converged(&world.hub, &world.peers);
}

/// Any op at all, on ids that exist or not, with names and keys that are none.
fn any_op() -> impl Strategy<Value = Op> {
    let id = || prop_oneof![1..8u128, Just(0), Just(u128::MAX)];
    let some = move || prop::option::of(id());
    let text = || prop::sample::select(vec!["a", "a_2", "", "9", "é", "@1", "a b", "wall", "\u{0}"]);
    let kind = prop::sample::select(vec![
        RecordKind::Group,
        RecordKind::Let,
        RecordKind::If,
        RecordKind::Else,
        RecordKind::Define,
        RecordKind::Section("symbol".into()),
        RecordKind::Section("no word".into()),
        wall(),
    ]);
    let plain = prop_oneof![
        3 => (id(), some(), some(), kind, text(), text())
            .prop_map(|(id, parent, after, kind, name, key)| with_fields(insert_kind(id, parent, after, kind, name), &[(key, "1m")])),
        2 => (id(), text(), text()).prop_map(|(id, key, value)| set(id, key, value)),
        1 => (id(), text()).prop_map(|(id, key)| reset(id, key)),
        1 => (id(), text()).prop_map(|(id, new)| name(id, new)),
        1 => (id(), text()).prop_map(|(id, text)| note(id, text)),
        2 => (id(), some(), some()).prop_map(|(id, parent, after)| mv(id, parent, after)),
        2 => id().prop_map(del),
        2 => id().prop_map(restore),
        1 => Just(Op::Undecodable("{".into())),
    ];
    plain.prop_recursive(2, 4, 1, |inner| {
        (prop_oneof![Just(ChangeId::NIL), (0..9u128).prop_map(|n| ChangeId(0xbad0 + n))], inner)
            .prop_map(|(expect, op)| guard(expect, op, ChangeId::NIL))
    })
}

/// A change by a program that does as it likes: its ops, how far back it says it was made, and whether it knows the log
/// there.
type Odd = (Vec<Op>, u8, bool);

/// Case 8, "totality", with everything a server can hand out: the files take it, stay together and can be opened again.
fn strangers(acts: Vec<(Index, Act)>, odd: Vec<Odd>) {
    let mut world = World::attached(2);
    let count = odd.len();
    let mut acts = acts.into_iter();
    for (n, (ops, back, knows)) in odd.into_iter().enumerate() {
        let log = world.hub.log(DOC).unwrap();
        let mut fold = Log::new();
        for pulled in &log {
            fold.fold(pulled.change.clone());
        }
        let base_seq = log.len().saturating_sub(back.into());
        let change = Change {
            id: ChangeId(0xbad0 + n as u128),
            replica: ReplicaId(0xbad),
            prev: ChangeId(back.into()),
            base_seq: base_seq as u64,
            base_hash: if knows { fold.hashes[base_seq] } else { [back; 32] },
            format: OP_FORMAT,
            // A foreign change that does not know the log is the fault of an older program, or everybody stops (case 11).
            apply_rev: APPLY_REV - 1,
            label: "\u{0}é\"".into(),
            ops,
        };
        // As it comes over a wire.
        let change = decode_change(&encode_change(&change)).unwrap();
        assert!(matches!(world.hub.push(DOC, &[change]).unwrap()[..], [PushResult::Sequenced(_)]));
        world.run(acts.by_ref().take(3).collect());
    }
    world.settle();
    let log = assert_converged(&world.hub, &world.peers);
    let odd = log.changes.iter().filter(|change| change.replica == ReplicaId(0xbad)).count();
    assert_eq!(odd, count);
    world.peers.iter_mut().for_each(FilePeer::restart);
    assert_converged(&world.hub, &world.peers);
}

fn acts(act: impl Strategy<Value = Act>, most: usize) -> impl Strategy<Value = Vec<(Index, Act)>> {
    prop::collection::vec((any::<Index>(), act), 1..most)
}

fn odd() -> impl Strategy<Value = Vec<Odd>> {
    let knows = prop::bool::weighted(0.8);
    prop::collection::vec((prop::collection::vec(any_op(), 0..4), 0..6u8, knows), 1..12)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 40, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn files_converge_and_nothing_is_silent(count in 2..=4usize, acts in acts(shared(), 50)) {
        converge(count, acts);
    }

    #[test]
    fn case_14_copies_converge(before in prop::collection::vec(alone(), 0..8), acts in acts(with_copies(), 50)) {
        copies(before, acts);
    }

    #[test]
    fn case_07_replays_change_nothing(acts in acts(shared(), 24), from in any::<Index>(), upto in any::<Index>()) {
        replay(acts, from, upto);
    }

    #[test]
    fn case_08_whatever_a_stranger_sends(acts in acts(shared(), 30), odd in odd()) {
        strangers(acts, odd);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "the same for longer"]
    fn many_files_converge(count in 2..=4usize, acts in acts(shared(), 100)) {
        converge(count, acts);
    }

    #[test]
    #[ignore = "the same for longer"]
    fn many_copies_converge(before in prop::collection::vec(alone(), 0..12), acts in acts(with_copies(), 100)) {
        copies(before, acts);
    }

    #[test]
    #[ignore = "the same for longer"]
    fn much_from_strangers(acts in acts(shared(), 40), odd in odd()) {
        strangers(acts, odd);
    }
}

/// The generator reaches what it is for: every kind of notice, copies and kills included, and not only now and then.
#[test]
fn the_generator_reaches_every_notice() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let mut runner = TestRunner::deterministic();
    let mut reached = BTreeMap::<String, usize>::new();
    for _ in 0..25 {
        let acts = prop::collection::vec((any::<Index>(), shared()), 45..50).new_tree(&mut runner).unwrap().current();
        let mut world = World::attached(3);
        world.run(acts);
        world.settle();
        for peer in &world.peers {
            for notice in reopened(&peer.path).notices {
                let text = match notice {
                    Notice::Adjusted { how, .. } => format!("{how:?}"),
                    other => format!("{other:?}"),
                };
                *reached.entry(text.split([' ', '(']).next().unwrap().to_string()).or_default() += 1;
            }
        }
    }
    for what in ["Overwrote", "Overwritten", "DeletedUnseen", "Renamed", "OnTombstone", "UnderDeleted", "GuardFailed"] {
        assert!(reached.get(what).is_some_and(|count| *count > 2), "{what}: {reached:?}");
    }
}
