//! Every row of the conflict table of 10.6, in both server orders: what the state becomes and what `apply` records. Who
//! is told is the replica's part. Each case is also a conformance vector in `tests/vectors/conflicts.json`.

mod doc_support;

use doc_support::pairs::*;
use doc_support::*;
use orbit_core::doc::Adjustment::GuardFailed;
use orbit_core::doc::*;
use orbit_core::ids::*;

/// The base, then both changes, each by an author who has seen the base alone.
fn sequence(base: &[Vec<Op>], changes: [(ChangeId, &[Op]); 2]) -> Log {
    let mut log = Log::of(base.to_vec());
    let seen = log.head();
    for (id, ops) in changes {
        log.fold(log.change(id, seen, ops.to_vec()));
    }
    log
}

fn both_orders(pair: &Pair) -> [Log; 2] {
    let (a, b) = ((A, &pair.a[..]), (B, &pair.b[..]));
    [sequence(&pair.base, [a, b]), sequence(&pair.base, [b, a])]
}

#[test]
fn conflict_table_every_row_in_both_orders() {
    for pair in pairs() {
        let [a_first, b_first] = both_orders(&pair);
        assert_eq!((a_first.adjusted(), &*outline(&a_first.doc)), pair.a_first, "{}, a first", pair.name);
        assert_eq!((b_first.adjusted(), &*outline(&b_first.doc)), pair.b_first, "{}, b first", pair.name);
    }
}

#[test]
fn conflict_table_vectors() {
    let vectors = pairs()
        .iter()
        .flat_map(|pair| {
            let [a_first, b_first] = both_orders(pair);
            [
                vector(&format!("{}/a_first", pair.name), pair.row, &a_first),
                vector(&format!("{}/b_first", pair.name), pair.row, &b_first),
            ]
        })
        .collect();
    check_vectors("conflicts.json", vectors);
}

/// "The record is deleted and carries the edit; `Restore` returns it edited", and an insert or a move under a deleted
/// record "appears on `Restore`".
#[test]
fn a_restore_returns_what_the_tombstone_carries() {
    for (name, back) in [
        ("set_field_delete", "g[x] a{w=1m} b"),
        ("set_name_delete", "g[x] p b"),
        ("set_field_delete_ancestor", "g[x{w=1m}] a b"),
        ("move_delete", "g[a x] b"),
        ("insert_under_deleted", "g[x y] a b"),
        ("move_under_deleted", "g[a x] b"),
    ] {
        let pair = pairs().into_iter().find(|pair| pair.name == name).unwrap();
        for mut log in both_orders(&pair) {
            let deleted = pair.b.iter().map(|op| op.target().unwrap().0 .0).next().unwrap();
            log.commit(vec![restore(deleted)]);
            assert_eq!(outline(&log.doc), back, "{name}");
        }
    }
}

/// "The later change is its writer, so undoing the earlier one changes nothing", and undoing the later one hands the flag
/// back to the earlier.
#[test]
fn the_undo_of_the_earlier_of_two_deletes_or_restores() {
    for (name, stays, undone) in [("delete_delete", "g[x] -a b", "g[x] a b"), ("restore_restore", "g[x] a b", "g[x] -a b")] {
        let pair = pairs().into_iter().find(|pair| pair.name == name).unwrap();
        let [log, _] = both_orders(&pair);
        let [first, second] = [log.folded.len() - 2, log.folded.len() - 1].map(|at| log.folded[at].applied.inverse.clone());

        let mut earlier = log.clone();
        earlier.commit(first.clone());
        assert_eq!((earlier.adjusted(), &*outline(&earlier.doc)), (vec![GuardFailed], stays), "{name}");

        let mut later = log.clone();
        later.commit(second);
        assert_eq!(outline(&later.doc), stays, "{name}");
        assert_eq!(later.doc.records[&r(2)].by.live.by, A, "{name}");
        later.commit(first);
        assert_eq!(outline(&later.doc), undone, "{name}");
    }
}
