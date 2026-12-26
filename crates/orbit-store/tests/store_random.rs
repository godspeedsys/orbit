//! Random edits committed step by step: at every step the file gives back the state digest, the log hash and everything
//! else that the replica in memory holds (section 14, documents; the store's part of 10.7).

#[path = "../../orbit-core/tests/doc_support/mod.rs"]
mod doc_support;
mod store_support;
#[path = "../../orbit-core/tests/sync_support/mod.rs"]
mod sync_support;

use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::ids::*;
use orbit_core::lang::TextBase;
use orbit_core::sync::*;
use proptest::prelude::*;
use store_support::*;
use sync_support::Kill;

/// What one op does, chosen by numbers that are read against the document at the time.
type Seed = (u8, u16, u16, u16);

#[derive(Clone, Debug)]
enum Act {
    Edit(Vec<Seed>),
    /// Several edits, or an edit and its undo, that are written in one commit.
    Burst(Vec<Seed>, bool),
    /// An edit by someone who saw the document some changes ago, with the text it came from.
    Import(Vec<Seed>, u8),
    /// one that is larger than a change may be
    Large(u8),
    Undo,
    Redo,
    Acknowledge(u8),
    Restart,
    Attach,
    /// some requests, in good order
    Sync(u8),
    Trouble(Fault),
    /// The process is killed at one of the four points of a request, or before it has written an edit (10.7, case 15).
    Kill(Kill),
    KillEdit(Vec<Seed>),
}

fn act() -> impl Strategy<Value = Act> {
    let seeds = || prop::collection::vec(any::<Seed>(), 1..4);
    prop_oneof![
        10 => seeds().prop_map(Act::Edit),
        3 => (seeds(), any::<bool>()).prop_map(|(seeds, undo)| Act::Burst(seeds, undo)),
        2 => (seeds(), any::<u8>()).prop_map(|(seeds, back)| Act::Import(seeds, back)),
        1 => any::<u8>().prop_map(Act::Large),
        5 => Just(Act::Undo),
        3 => Just(Act::Redo),
        1 => (0..3u8).prop_map(Act::Acknowledge),
        2 => Just(Act::Restart),
        1 => seeds().prop_map(Act::KillEdit),
    ]
}

/// The same with a server.
fn shared_act() -> impl Strategy<Value = Act> {
    let kill = prop_oneof![
        Just(Kill::BeforeCommit),
        Just(Kill::BeforeSend),
        Just(Kill::BeforeHandle),
        Just(Kill::AfterHandle),
    ];
    let fault = prop_oneof![
        Just(Fault::LostRequest),
        Just(Fault::LostResponse),
        Just(Fault::Duplicate),
        (0..12u64).prop_map(Fault::Delay),
    ];
    prop_oneof![
        27 => act(),
        1 => Just(Act::Attach),
        10 => (1..8u8).prop_map(Act::Sync),
        2 => fault.prop_map(Act::Trouble),
        4 => kill.prop_map(Act::Kill),
    ]
}

/// An op on the records there are, or on one there is not.
fn op(seed: Seed, doc: &Document, new: &mut impl FnMut() -> u128) -> Op {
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
    match what % 20 {
        0..=4 => {
            let (parent, after) = place(b, d);
            let kind = if d % 2 == 0 { RecordKind::Group } else { wall() };
            let key = ["w", "@00000000000000000000000001", "not a key"][a as usize % 3];
            with_fields(insert_kind(new(), parent, after, kind, named(a)), &[(key, "1m")])
        }
        5..=7 => set(id, ["w", "h"][b as usize % 2], &format!("{d}m")),
        8 => reset(id, "w"),
        9 | 10 => name(id, named(b)),
        11 => unname(id),
        12 => note(id, &format!("{d}\n\"é\"")),
        13..=15 => {
            let (parent, after) = place(b, d);
            mv(id, parent, after)
        }
        16 | 17 => del(id),
        18 => restore(id),
        _ => match d % 4 {
            0 => insert_kind(new(), None, None, RecordKind::Section("two words".into()), ""),
            1 => Op::Undecodable("refused".into()),
            _ => del(999_999),
        },
    }
}

/// `FilePeer::commit` compares the file with the replica after every act.
fn run(peers: &mut [FilePeer], hub: &mut MemoryHub, acts: Vec<(usize, Act)>) {
    let mut records = 0;
    for (who, act) in acts {
        let at = who % peers.len();
        let peer = &mut peers[at];
        let mut ops = |peer: &FilePeer, seeds: &[Seed]| -> Vec<Op> {
            let mut new = || {
                records += 1;
                1000 * (at as u128 + 1) + records
            };
            seeds.iter().map(|seed| op(*seed, peer.replica.optimistic(), &mut new)).collect()
        };
        match act {
            Act::Edit(seeds) => {
                let ops = ops(peer, &seeds);
                peer.edit(ops);
            }
            Act::Burst(seeds, undo) => {
                for seed in seeds {
                    let ops = ops(peer, &[seed]);
                    peer.replica.edit("burst", ops);
                }
                if undo {
                    peer.replica.undo();
                }
                peer.commit();
            }
            Act::Import(seeds, back) => {
                let ops = ops(peer, &seeds);
                let head = peer.replica.state().head;
                let id = peer.replica.edit_based("import", ops, head.saturating_sub(u64::from(back % 6)));
                let base = TextBase { path: "a.oil".into(), text: hex_id(id), idmap: vec![RecordId(id.0)], seq: head };
                peer.commit_with(Some(&base), &[]);
                assert_eq!(peer.store.text_base("a.oil").unwrap(), Some(base));
            }
            Act::Large(n) => {
                let ids: Vec<RecordId> = peer.replica.optimistic().records.keys().copied().take(6).collect();
                let long = n.to_string().repeat(50_000 / n.to_string().len());
                peer.edit(ids.into_iter().map(|id| set(id.0, "w", &long)).collect());
            }
            Act::Undo => drop(peer.undo()),
            Act::Redo => drop(peer.redo()),
            Act::Acknowledge(upto) => {
                peer.replica.acknowledge(upto.into());
                peer.commit();
            }
            Act::Restart => peer.restart(),
            Act::Attach => peer.attach(),
            Act::Sync(steps) => {
                if let Some(log) = hub.log(DOC).filter(|_| peer.replica.state().remote) {
                    peer.replica.handle(Response::Head(Head { seq: log.len() as u64, format: OP_FORMAT }));
                }
                for _ in 0..steps {
                    peer.step(hub);
                }
            }
            Act::Kill(kill) => {
                peer.step_until(hub, Some(kill));
            }
            Act::KillEdit(seeds) => {
                let ops = ops(peer, &seeds);
                let before = reopened(&peer.path);
                peer.replica.edit("lost", ops);
                assert_eq!(reopened(&peer.path), before);
                peer.restart();
            }
            Act::Trouble(fault) => hub.inject(&peer.user, fault),
        }
    }
}

fn hex_id(id: ChangeId) -> String {
    format!("{:032x}", id.0)
}

/// The confirmed state of a file is the fold of its log, computed from nothing, and SQLite finds nothing wrong with it.
fn check(peer: &FilePeer) {
    let state = reopened(&peer.path);
    let mut log = Log::new();
    for pulled in &state.log {
        log.fold(pulled.change.clone());
    }
    assert_eq!(hex(&state_digest(&state.confirmed)), hex(&log.digest.bytes()));
    assert_eq!(state.hashes, log.hashes);
    assert_eq!(table(&peer.path, "PRAGMA integrity_check"), ["ok"]);
    assert!(table(&peer.path, "PRAGMA foreign_key_check").is_empty());
}

fn alone(acts: Vec<Act>) {
    let mut peers = [FilePeer::local("alone", 0x1000)];
    run(&mut peers, &mut MemoryHub::new(), acts.into_iter().map(|act| (0, act)).collect());
    check(&peers[0]);
}

fn together(before: Vec<Act>, acts: Vec<(usize, Act)>) {
    let mut hub = MemoryHub::new();
    let mut original = [FilePeer::local("original", 0x10_0000)];
    run(&mut original, &mut hub, before.into_iter().map(|act| (0, act)).collect());
    let copy = original[0].copy("copy", 0x20_0000);
    let [original] = original;
    let mut peers = [original, copy, FilePeer::attached("other", 0x30_0000)];
    run(&mut peers, &mut hub, acts);
    hub.heal();
    peers.iter_mut().for_each(FilePeer::attach);
    for _ in 0..3 {
        peers.iter_mut().for_each(|peer| peer.sync(&mut hub));
    }
    let states: Vec<ReplicaState> = peers.iter().map(|peer| reopened(&peer.path)).collect();
    for (peer, state) in peers.iter().zip(&states) {
        check(peer);
        assert!(state.pending.is_empty(), "{}", peer.user);
        assert_eq!(hex(&state_hash(&state.confirmed)), hex(&state_hash(&states[0].confirmed)), "{}", peer.user);
        assert_eq!(state.hashes, states[0].hashes, "{}", peer.user);
        assert_eq!(state.log.len(), hub.log(DOC).map_or(0, |log| log.len()));
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 16, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn random_edits_reopen_to_the_same_state(acts in prop::collection::vec(act(), 1..40)) {
        alone(acts);
    }

    /// With a server, a copy of the file and another replica, faults and restarts.
    #[test]
    fn random_sync_reopens_to_the_same_state(
        before in prop::collection::vec(act(), 0..6),
        acts in prop::collection::vec((0..3usize, shared_act()), 1..40),
    ) {
        together(before, acts);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "the same for longer"]
    fn many_random_edits(acts in prop::collection::vec(act(), 1..80)) {
        alone(acts);
    }

    #[test]
    #[ignore = "the same for longer"]
    fn many_random_syncs(
        before in prop::collection::vec(act(), 0..12),
        acts in prop::collection::vec((0..3usize, shared_act()), 1..80),
    ) {
        together(before, acts);
    }
}
