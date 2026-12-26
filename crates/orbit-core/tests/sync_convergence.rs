//! The convergence properties of 10.7 on in-memory documents: two to four replicas, random edits of the same few records,
//! undo, redo and stale imports, random faults, restarts and copies. The notices are checked against an oracle.

mod doc_support;
mod sync_support;

use std::collections::{BTreeMap, BTreeSet};

use doc_support::*;
use orbit_core::doc::*;
use orbit_core::ids::*;
use orbit_core::sync::*;
use proptest::prelude::*;
use sync_support::*;

/// What one op does, chosen by numbers that are read against the document at the time.
type Seed = (u8, u16, u16, u16);

#[derive(Clone, Debug)]
enum Act {
    Edit(Vec<Seed>),
    /// An edit by someone who saw the document some changes ago: a text import.
    Import(Vec<Seed>, u8),
    Undo,
    Redo,
    /// some requests, in good order
    Sync(u8),
    Trouble(Fault),
    Kill(Kill),
    Cut(bool),
}

fn act() -> impl Strategy<Value = Act> {
    let seeds = || prop::collection::vec(any::<Seed>(), 1..4);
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
        10 => seeds().prop_map(Act::Edit),
        2 => (seeds(), any::<u8>()).prop_map(|(seeds, back)| Act::Import(seeds, back)),
        4 => Just(Act::Undo),
        2 => Just(Act::Redo),
        10 => (1..8u8).prop_map(Act::Sync),
        3 => fault.prop_map(Act::Trouble),
        2 => kill.prop_map(Act::Kill),
        1 => any::<bool>().prop_map(Act::Cut),
    ]
}

/// An op on the records there are. New ids start at 1000 times the peer's number.
fn op(seed: Seed, doc: &Document, new: &mut impl FnMut() -> RecordId) -> Op {
    let (what, a, b, d) = seed;
    let ids: Vec<RecordId> = doc.records.keys().copied().collect();
    let pick = |n: u16| ids.get(n as usize % ids.len().max(1)).copied();
    let named = |n: u16| ["a", "b", "a_2"][n as usize % 3];
    let holder = |n: u16| pick(n).filter(|id| !n.is_multiple_of(4) && doc.records[id].kind == RecordKind::Group);
    let place = |n: u16, m: u16| {
        let parent = holder(n);
        let siblings = doc.children(parent);
        (parent, siblings.get(m as usize % (siblings.len() + 1)).copied())
    };
    let Some(id) = pick(a) else { return insert(new().0, None, None, named(b)) };
    match what % 16 {
        0..=2 => {
            let (parent, after) = place(b, d);
            let kind = if d % 2 == 0 { RecordKind::Group } else { wall() };
            Op::Insert {
                id: new(),
                parent,
                after,
                kind,
                name: Some(named(a).into()),
                fields: Default::default(),
                note: None,
            }
        }
        3..=6 => Op::SetField {
            id,
            field: ["w", "h"][b as usize % 2].into(),
            value: (d % 5 > 0).then(|| src(&format!("{d}m"))),
        },
        7 | 8 => Op::SetName { id, name: (d % 5 > 0).then(|| named(b).into()) },
        9 => Op::SetNote { id, note: Some(format!("{d}")) },
        10..=12 => {
            let (parent, after) = place(b, d);
            Op::Move { id, parent, after }
        }
        13 | 14 => Op::Delete { id },
        _ => Op::Restore { id },
    }
}

/// What the test knows to have happened: every change that was made, and not taken back unsent.
#[derive(Default)]
struct Made {
    standing: BTreeSet<ChangeId>,
    /// taken back before they were sent
    dropped: BTreeSet<ChangeId>,
    /// each undo and redo with the change it takes back
    turned: Vec<(ChangeId, ChangeId)>,
    /// how many records have been given an id
    records: u128,
}

fn run(peers: &mut [Peer], hub: &mut MemoryHub, acts: Vec<(usize, Act)>, made: &mut Made) {
    for (who, act) in acts {
        let at = who % peers.len();
        let peer = &mut peers[at];
        let pending =
            |peer: &Peer| -> BTreeSet<ChangeId> { peer.replica.state().pending.iter().map(|p| p.change.id).collect() };
        let before = pending(peer);
        match act {
            Act::Edit(ref seeds) | Act::Import(ref seeds, _) => {
                let mut ops = Vec::new();
                for seed in seeds {
                    let mut new = || {
                        made.records += 1;
                        r(1000 * (at as u128 + 1) + made.records)
                    };
                    ops.push(op(*seed, peer.replica.optimistic(), &mut new));
                }
                let head = peer.replica.state().head;
                let base = match act {
                    Act::Import(_, back) => head.saturating_sub(u64::from(back % 6)),
                    _ => head,
                };
                made.standing.insert(peer.replica.edit_based("edit", ops, base));
                peer.commit();
            }
            Act::Undo | Act::Redo => {
                let undo = matches!(act, Act::Undo);
                let mut stack = peer.replica.state().undo.iter();
                let entry = if undo { stack.rfind(|entry| !entry.undone) } else { stack.find(|entry| entry.undone) };
                let target = entry.map(|entry| entry.change);
                let report = if matches!(act, Act::Undo) { peer.undo() } else { peer.redo() };
                if let Some(change) = report.and_then(|report| report.change) {
                    made.standing.insert(change);
                    made.turned.push((change, target.unwrap()));
                }
                for dropped in before.difference(&pending(peer)) {
                    made.standing.remove(dropped);
                    made.dropped.insert(*dropped);
                }
            }
            Act::Sync(steps) => {
                if let Some(log) = hub.log(DOC) {
                    peer.replica.handle(Response::Head(Head { seq: log.len() as u64, format: OP_FORMAT }));
                }
                for _ in 0..steps {
                    peer.step(hub, None);
                }
            }
            Act::Trouble(fault) => hub.inject(&peer.user, fault),
            Act::Kill(kill) => {
                peer.step(hub, Some(kill));
            }
            Act::Cut(cut) => hub.partition(&peer.user, cut),
        }
        // The optimistic document is what the definition says at every moment.
        let state = peer.replica.state();
        let mut expected = state.confirmed.clone();
        for pending in &state.pending {
            expected.apply(&pending.change);
        }
        assert_eq!(peer.replica.optimistic(), &expected);
        expected.check().unwrap();
    }
}

/// Cases 1, 2, 9 and 15, and that nothing which was made is missing.
fn check(peers: &[Peer], hub: &MemoryHub, made: &Made) {
    let log = assert_converged(hub, peers);
    let sequenced: BTreeSet<ChangeId> = log.changes.iter().map(|change| change.id).collect();
    assert_eq!(sequenced.len(), log.changes.len(), "each change is sequenced once");
    assert!(made.standing.is_subset(&sequenced), "a change is missing: {:?}", made.standing.difference(&sequenced));
    assert!(made.dropped.is_disjoint(&sequenced), "a change that was taken back unsent is on the server");
    // 10.3, "which inverse": whenever an undo was made and wherever it landed, it is made of what its target really did.
    let seq_of: BTreeMap<ChangeId, usize> =
        log.changes.iter().enumerate().map(|(at, change)| (change.id, at)).collect();
    for (undo, target) in &made.turned {
        if let (Some(undo), Some(target)) = (seq_of.get(undo), seq_of.get(target)) {
            assert_eq!(log.changes[*undo].ops, log.folded[*target].applied.inverse);
        }
    }
    let inserted: Vec<RecordId> = log
        .changes
        .iter()
        .flat_map(|change| &change.ops)
        .filter_map(|op| match op {
            Op::Insert { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    for peer in peers {
        assert!(inserted.iter().all(|id| peer.replica.confirmed().records.contains_key(id)));
        assert!(peer.replica.refused().is_empty());
        assert_eq!(peer.told(), oracle(&log.changes, &peer.replica.state().mine), "{}", peer.user);
    }
}

fn started(count: usize, hub: &mut MemoryHub) -> Vec<Peer> {
    let mut peers: Vec<Peer> =
        (0..count).map(|at| Peer::new(&format!("user {at}"), 0x1000 * (at as u128 + 1))).collect();
    peers[0].edit(vec![
        group(1, None, None, "g"),
        insert(2, None, Some(1), "a"),
        group(3, Some(1), None, "a"),
        insert(4, Some(3), None, "x"),
    ]);
    quiesce(hub, &mut peers);
    peers
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, failure_persistence: None, ..ProptestConfig::default() })]

    /// Two to four replicas, everything at random.
    #[test]
    fn replicas_converge_and_nothing_is_silent(
        count in 2..=4usize,
        acts in prop::collection::vec((any::<prop::sample::Index>().prop_map(|at| at.index(12)), act()), 1..50),
    ) {
        let mut hub = MemoryHub::new();
        let mut peers = started(count, &mut hub);
        let mut made = Made::default();
        run(&mut peers, &mut hub, acts, &mut made);
        quiesce(&mut hub, &mut peers);
        check(&peers, &hub, &made);
    }

    /// Case 14: a file is copied, both copies edit while they are attached to nothing, and then both attach.
    #[test]
    fn copies_converge(
        before in prop::collection::vec(act(), 0..12),
        after in prop::collection::vec((0..2usize, act()), 0..24),
        synced in prop::collection::vec((0..2usize, act()), 0..16),
    ) {
        let mut hub = MemoryHub::new();
        let mut original = vec![Peer::local("original", 0x1000)];
        original[0].edit(vec![group(1, None, None, "g"), insert(2, None, Some(1), "a"), insert(4, Some(1), None, "x")]);
        let edits_only = |act: &Act| matches!(act, Act::Edit(_) | Act::Import(..) | Act::Undo | Act::Redo);
        let mut made = Made::default();
        let alone = before.into_iter().filter(edits_only).map(|act| (0, act)).collect();
        run(&mut original, &mut hub, alone, &mut made);
        let copy = original[0].copy("copy", 0x2000);
        let mut peers = vec![original.remove(0), copy];
        let apart = after.into_iter().filter(|(_, act)| edits_only(act)).collect();
        run(&mut peers, &mut hub, apart, &mut made);
        for peer in &mut peers {
            // Everything is confirmed again, and told again.
            peer.replica.acknowledge(usize::MAX);
            peer.attach();
        }
        run(&mut peers, &mut hub, synced, &mut made);
        quiesce(&mut hub, &mut peers);
        check(&peers, &hub, &made);
    }

    /// Case 7: a page that comes again, or a push that is made again, changes nothing.
    #[test]
    fn replays_change_nothing(acts in prop::collection::vec((0..3usize, act()), 1..30), from in any::<prop::sample::Index>()) {
        let mut hub = MemoryHub::new();
        let mut peers = started(3, &mut hub);
        run(&mut peers, &mut hub, acts, &mut Made::default());
        quiesce(&mut hub, &mut peers);
        let log = hub.log(DOC).unwrap();
        let from = from.index(log.len());
        let changes: Vec<Change> = log[from..].iter().map(|pulled| pulled.change.clone()).collect();
        for batch in changes.chunks(MAX_PUSH_CHANGES) {
            let seqs: Vec<PushResult> = batch.iter().map(|change| PushResult::Sequenced(1 + log.iter().position(|p| p.change.id == change.id).unwrap() as u64)).collect();
            prop_assert_eq!(hub.push(DOC, batch).unwrap(), seqs);
        }
        prop_assert_eq!(hub.log(DOC).unwrap(), log.clone());
        for peer in &mut peers {
            let before = peer.replica.state().clone();
            // Make it ask, and answer with changes it has.
            peer.replica.handle(Response::Head(Head { seq: before.head + 1, format: OP_FORMAT }));
            let asked = peer.replica.next_request();
            prop_assert!(matches!(asked, Some(Request::Pull { .. })), "{asked:?}");
            let out = peer.replica.handle(Response::Pulled(log[from..].to_vec()));
            prop_assert_eq!(out, SyncOutcome::default());
            prop_assert_eq!(peer.replica.state(), &before);
        }
    }
}

/// The generator reaches what it is for: every kind of notice, and not only now and then.
#[test]
fn the_generator_reaches_every_notice() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let mut runner = TestRunner::deterministic();
    let mut reached = BTreeMap::<String, usize>::new();
    for _ in 0..150 {
        let acts = prop::collection::vec((0..3usize, act()), 30..50).new_tree(&mut runner).unwrap().current();
        let mut hub = MemoryHub::new();
        let mut peers = started(3, &mut hub);
        run(&mut peers, &mut hub, acts, &mut Made::default());
        quiesce(&mut hub, &mut peers);
        for notice in peers.iter().flat_map(|peer| peer.replica.notices()) {
            let text = match notice {
                Notice::Adjusted { how, .. } => format!("{how:?}"),
                other => format!("{other:?}"),
            };
            *reached.entry(text.split([' ', '(']).next().unwrap().to_string()).or_default() += 1;
        }
    }
    for what in
        ["Overwrote", "Overwritten", "DeletedUnseen", "Renamed", "OnTombstone", "UnderDeleted", "GuardFailed", "Cycle"]
    {
        assert!(reached.get(what).is_some_and(|count| *count > 10), "{what}: {reached:?}");
    }
}
