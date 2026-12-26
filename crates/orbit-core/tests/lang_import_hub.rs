//! 10.7 with text imports: "with two to four replicas, random ops (including ... undo, redo and text imports of stale
//! exports) and random faults, after quiescence" the replicas converge (case 1), nothing is silent (case 9), and importing
//! one text twice changes nothing the second time (case 5).
//!
//! `sync_convergence` stands in for an import with an edit that has an old `base_seq`. Here each replica has a text file
//! beside it, with the row that the store keeps, and imports what an author made of that text.

mod doc_support;
mod lang_common;
mod lang_import_support;
mod sync_support;

use doc_support::{del, group, insert, mv, name, note, r, set, unname, DOC};
use lang_common::catalog::catalog;
use lang_import_support::{edit, exported, Ids as Fresh};
use orbit_core::doc::*;
use orbit_core::lang::{import_with, TextBase};
use orbit_core::sync::{Fault, Head, MemoryHub, Response};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use sync_support::*;

struct Author {
    row: TextBase,
    /// Records that came from texts have ids of their own.
    ids: u128,
    imports: usize,
    stale: usize,
}

#[derive(Clone, Debug)]
enum Act {
    /// An edit of the document.
    Edit(Vec<Op>),
    /// What an author does to the text that was last exported or imported. The ids are places in that text.
    Text(Vec<Op>),
    /// The file is written anew from the document.
    Export,
    Undo,
    Redo,
    Sync(u8),
    Trouble(Fault),
    Cut(bool),
}

fn op() -> impl Strategy<Value = Op> {
    let id = 1u128..10;
    let parent = prop::option::of(1u128..5);
    prop_oneof![
        4 => (id.clone(), 1..5u32).prop_map(|(i, n)| set(i, "size", &format!("{n}m"))),
        2 => (id.clone(), 0..4usize).prop_map(|(i, n)| name(i, ["p", "q", "s", "t"][n])),
        1 => id.clone().prop_map(unname),
        1 => (id.clone(), 0..3usize).prop_map(|(i, n)| note(i, ["one", "two", "three"][n])),
        2 => (id.clone(), parent.clone(), prop::option::of(id.clone())).prop_map(|(i, p, a)| mv(i, p, a)),
        1 => id.prop_map(del),
        1 => (20u128..24, parent).prop_map(|(i, p)| insert(i, p, None, "new")),
    ]
}

fn act() -> impl Strategy<Value = Act> {
    let trouble = prop_oneof![
        Just(Fault::LostRequest),
        Just(Fault::LostResponse),
        Just(Fault::Duplicate),
        (0..12u64).prop_map(Fault::Delay),
        Just(Fault::Throttle { retry_after_ms: 5 }),
    ];
    let ops = || prop::collection::vec(op(), 1..4);
    prop_oneof![
        4 => ops().prop_map(Act::Edit),
        5 => ops().prop_map(Act::Text),
        1 => Just(Act::Export),
        1 => Just(Act::Undo),
        1 => Just(Act::Redo),
        6 => (1..12u8).prop_map(Act::Sync),
        3 => trouble.prop_map(Act::Trouble),
        1 => any::<bool>().prop_map(Act::Cut),
    ]
}

/// The text after an author has edited it. Only a group holds statements.
fn edited(text: &str, ops: &[Op]) -> String {
    let mut seen = Document::new(DOC);
    let empty = exported(&seen);
    let start = import_with(&seen, &empty, text, &mut Fresh(1), catalog()).unwrap();
    edit(&mut seen, start.ops);
    for op in ops {
        let mut op = op.clone();
        if let Op::Move { parent, .. } | Op::Insert { parent, .. } = &mut op {
            let there = parent.and_then(|p| seen.records.get(&p));
            *parent = there.filter(|p| p.kind == RecordKind::Group).map(|p| p.id);
        }
        edit(&mut seen, vec![op]);
    }
    exported(&seen).text
}

fn export(peer: &Peer) -> TextBase {
    let mut row = exported(peer.replica.optimistic());
    row.seq = peer.replica.confirmed().seq;
    row
}

impl Author {
    fn import(&mut self, peer: &mut Peer, ops: &[Op]) {
        let text = edited(&self.row.text, ops);
        let doc = peer.replica.optimistic().clone();
        let mut fresh = Fresh(self.ids);
        self.ids += 0x100;
        let mut out = import_with(&doc, &self.row, &text, &mut fresh, catalog()).unwrap();
        self.imports += 1;
        self.stale += usize::from(!out.both_changed.is_empty() || !out.left_alone.is_empty());
        peer.replica.edit_based(&out.label, out.ops, out.base_seq);
        peer.commit();
        out.base.seq = out.base.seq.min(peer.replica.confirmed().seq);
        self.row = out.base;

        let now = peer.replica.optimistic();
        let again = import_with(now, &self.row, &text, &mut Fresh(self.ids), catalog()).unwrap();
        assert!(again.ops.is_empty(), "{:#?}\n{text}", again.ops);
    }
}

/// Everything that happens, and how many imports there were and how many met what others did.
fn run(count: usize, acts: Vec<(usize, Act)>) -> (usize, usize) {
    let mut hub = MemoryHub::new();
    let mut peers: Vec<Peer> = (0..count)
        .map(|n| Peer::new(&format!("user {n}"), 0x1_0000 * (n as u128 + 1)))
        .collect();
    let groups = (1..5).map(|i| group(i, None, None, if i < 3 { "" } else { "g" }));
    let blocks = (5..9).map(|i| insert(i, Some(i - 4), None, if i < 7 { "" } else { "p" }));
    peers[0].edit(groups.chain(blocks).collect());
    quiesce(&mut hub, &mut peers);
    let mut authors: Vec<Author> = peers
        .iter()
        .enumerate()
        .map(|(n, p)| Author {
            row: export(p),
            ids: 0x100_0000 * (n as u128 + 1),
            imports: 0,
            stale: 0,
        })
        .collect();
    for (at, (who, act)) in acts.into_iter().enumerate() {
        let who = who % count;
        let (peer, author) = (&mut peers[who], &mut authors[who]);
        match act {
            Act::Edit(ops) => {
                // An id is given to one record only.
                let own = |op| match op {
                    Op::Insert {
                        id,
                        parent,
                        after,
                        kind,
                        name,
                        fields,
                        note,
                    } => Op::Insert {
                        id: r(id.0 + 0x1000 * (at as u128 + 1)),
                        parent,
                        after,
                        kind,
                        name,
                        fields,
                        note,
                    },
                    op => op,
                };
                peer.edit(ops.into_iter().map(own).collect());
            }
            Act::Text(ops) => author.import(peer, &ops),
            Act::Export => author.row = export(peer),
            Act::Undo => drop(peer.undo()),
            Act::Redo => drop(peer.redo()),
            Act::Sync(steps) => {
                if let Some(log) = hub.log(DOC) {
                    let head = Head {
                        seq: log.len() as u64,
                        format: OP_FORMAT,
                    };
                    peer.replica.handle(Response::Head(head));
                }
                for _ in 0..steps {
                    peer.step(&mut hub, None);
                }
            }
            Act::Trouble(fault) => hub.inject(&peer.user, fault),
            Act::Cut(cut) => hub.partition(&peer.user, cut),
        }
        peer.replica.optimistic().check().unwrap();
    }
    quiesce(&mut hub, &mut peers);
    let log = assert_converged(&hub, &peers);
    for peer in &peers {
        assert!(peer.replica.refused().is_empty());
        let mine = &peer.replica.state().mine;
        assert_eq!(peer.told(), oracle(&log.changes, mine), "{}", peer.user);
    }
    (
        authors.iter().map(|a| a.imports).sum(),
        authors.iter().map(|a| a.stale).sum(),
    )
}

fn acts(most: usize) -> impl Strategy<Value = Vec<(usize, Act)>> {
    prop::collection::vec((0..12usize, act()), 1..most)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 100, rng_seed: RngSeed::Fixed(107), failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn texts_among_replicas(count in 2..=4usize, acts in acts(30)) {
        run(count, acts);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 5000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "a long run"]
    fn texts_among_replicas_at_length(count in 2..=4usize, acts in acts(60)) {
        run(count, acts);
    }
}

/// The histories are of the kind that they are meant to be.
#[test]
fn many_of_the_texts_are_stale() {
    use proptest::strategy::ValueTree;
    let mut runner = proptest::test_runner::TestRunner::deterministic();
    let (mut imports, mut stale) = (0, 0);
    for _ in 0..40 {
        let acts = acts(40).new_tree(&mut runner).unwrap().current();
        let (a, b) = run(3, acts);
        (imports, stale) = (imports + a, stale + b);
    }
    assert!(imports > 100 && stale * 4 > imports, "{stale} of {imports}");
}
