//! Every row of the conflict table of 10.6 as a pair of concurrent changes, with what `apply` makes of them in both server
//! orders. `doc_conflicts.rs` folds them, `sync_conflicts.rs` has two replicas make them.

use orbit_core::doc::Adjustment::*;
use orbit_core::doc::*;
use orbit_core::ids::*;

use super::*;

pub const A: ChangeId = ChangeId(0xa);
pub const B: ChangeId = ChangeId(0xb);

pub struct Pair {
    pub name: &'static str,
    pub row: &'static str,
    /// what both authors had seen
    pub base: Vec<Vec<Op>>,
    pub a: Vec<Op>,
    pub b: Vec<Op>,
    /// with `a` sequenced first: what `b` records, and the state
    pub a_first: (Vec<Adjustment>, &'static str),
    pub b_first: (Vec<Adjustment>, &'static str),
}

/// `g[x] a b`, as in the tests of the apply table.
pub fn base() -> Vec<Op> {
    vec![
        group(1, None, None, "g"),
        insert(2, None, Some(1), "a"),
        insert(3, None, Some(2), "b"),
        insert(4, Some(1), None, "x"),
    ]
}

fn renamed(id: u128, name: &str) -> Adjustment {
    Renamed(r(id), name.into())
}

pub fn pairs() -> Vec<Pair> {
    let same = "SetField and SetField on one field (likewise two renames, two notes)";
    let edit = "SetField / SetName / SetNote and Delete of the same record or an ancestor; Move of a record and Delete of that record";
    let out = "Move of a record out of a subtree that another replica deletes";
    let under = "Insert or Move under a record another replica deleted";
    let moves = "Move and Move";
    let names = "two records given one name in one scope";
    let position = "two inserts at one position";
    let flags = "Delete and Restore";
    let twice = "Delete and Delete, or Restore and Restore, of one record";
    let clean = "two clean edits whose combination breaks the building";
    let i = Replaced(c(1));
    vec![
        Pair {
            name: "set_field_set_field",
            row: same,
            base: vec![base()],
            a: vec![set(2, "w", "1m")],
            b: vec![set(2, "w", "2m")],
            a_first: (vec![Replaced(A)], "g[x] a{w=2m} b"),
            b_first: (vec![Replaced(B)], "g[x] a{w=1m} b"),
        },
        Pair {
            name: "rename_rename",
            row: same,
            base: vec![base()],
            a: vec![name(2, "p")],
            b: vec![name(2, "q")],
            a_first: (vec![Replaced(A)], "g[x] q b"),
            b_first: (vec![Replaced(B)], "g[x] p b"),
        },
        Pair {
            name: "note_note",
            row: same,
            base: vec![base()],
            a: vec![note(2, "p")],
            b: vec![note(2, "q")],
            a_first: (vec![Replaced(A)], "g[x] a\"q\" b"),
            b_first: (vec![Replaced(B)], "g[x] a\"p\" b"),
        },
        Pair {
            name: "set_field_delete",
            row: edit,
            base: vec![base()],
            a: vec![set(2, "w", "1m")],
            b: vec![del(2)],
            a_first: (vec![i.clone()], "g[x] -a{w=1m} b"),
            b_first: (vec![OnTombstone], "g[x] -a{w=1m} b"),
        },
        Pair {
            name: "set_name_delete",
            row: edit,
            base: vec![base()],
            a: vec![name(2, "p")],
            b: vec![del(2)],
            a_first: (vec![i.clone()], "g[x] -p b"),
            b_first: (vec![OnTombstone, i.clone()], "g[x] -p b"),
        },
        Pair {
            name: "set_note_delete",
            row: edit,
            base: vec![base()],
            a: vec![note(2, "p")],
            b: vec![del(2)],
            a_first: (vec![i.clone()], "g[x] -a\"p\" b"),
            b_first: (vec![OnTombstone, i.clone()], "g[x] -a\"p\" b"),
        },
        Pair {
            name: "set_field_delete_ancestor",
            row: edit,
            base: vec![base()],
            a: vec![set(4, "w", "1m")],
            b: vec![del(1)],
            a_first: (vec![i.clone()], "-g[x{w=1m}] a b"),
            b_first: (vec![UnderDeleted], "-g[x{w=1m}] a b"),
        },
        Pair {
            name: "move_delete",
            row: edit,
            base: vec![base()],
            a: vec![mv(2, Some(1), None)],
            b: vec![del(2)],
            a_first: (vec![i.clone()], "g[-a x] b"),
            b_first: (vec![OnTombstone, i.clone()], "g[-a x] b"),
        },
        Pair {
            name: "move_out_delete_subtree",
            row: out,
            base: vec![base()],
            a: vec![mv(4, None, None)],
            b: vec![del(1)],
            a_first: (vec![i.clone()], "x -g a b"),
            b_first: (vec![i.clone()], "x -g a b"),
        },
        Pair {
            name: "move_out_delete_subtree_name_taken",
            row: out,
            base: vec![base(), vec![name(4, "a")]],
            a: vec![mv(4, None, None)],
            b: vec![del(1)],
            a_first: (vec![i.clone()], "a_2 -g a b"),
            b_first: (vec![i.clone(), renamed(4, "a_2")], "a_2 -g a b"),
        },
        Pair {
            name: "insert_under_deleted",
            row: under,
            base: vec![base()],
            a: vec![insert(5, Some(1), Some(4), "y")],
            b: vec![del(1)],
            a_first: (vec![i.clone()], "-g[x y] a b"),
            b_first: (vec![UnderDeleted], "-g[x y] a b"),
        },
        Pair {
            name: "move_under_deleted",
            row: under,
            base: vec![base()],
            a: vec![mv(2, Some(1), None)],
            b: vec![del(1)],
            a_first: (vec![i.clone()], "-g[a x] b"),
            b_first: (vec![UnderDeleted, i.clone()], "-g[a x] b"),
        },
        Pair {
            name: "move_move",
            row: moves,
            base: vec![base()],
            a: vec![mv(3, None, None)],
            b: vec![mv(3, Some(1), None)],
            a_first: (vec![Replaced(A)], "g[b x] a"),
            b_first: (vec![Replaced(B)], "b g[x] a"),
        },
        Pair {
            name: "move_move_cycle",
            row: moves,
            base: vec![base()],
            a: vec![mv(2, Some(3), None)],
            b: vec![mv(3, Some(2), None)],
            a_first: (vec![Cycle], "g[x] b[a]"),
            b_first: (vec![Cycle], "g[x] a[b]"),
        },
        Pair {
            name: "insert_insert_one_name",
            row: names,
            base: vec![base()],
            a: vec![insert(5, None, None, "n")],
            b: vec![insert(6, None, Some(3), "n")],
            a_first: (vec![renamed(6, "n_2")], "n g[x] a b n_2"),
            b_first: (vec![renamed(5, "n_2")], "n_2 g[x] a b n"),
        },
        Pair {
            name: "rename_insert_one_name",
            row: names,
            base: vec![base()],
            a: vec![name(2, "n")],
            b: vec![insert(6, None, Some(3), "n")],
            a_first: (vec![renamed(6, "n_2")], "g[x] n b n_2"),
            b_first: (vec![i.clone(), renamed(2, "n_2")], "g[x] n_2 b n"),
        },
        Pair {
            name: "insert_insert_one_position",
            row: position,
            base: vec![base()],
            a: vec![insert(5, None, Some(2), "p")],
            b: vec![insert(6, None, Some(2), "q")],
            a_first: (vec![], "g[x] a q p b"),
            b_first: (vec![], "g[x] a p q b"),
        },
        Pair {
            name: "delete_restore",
            row: flags,
            base: vec![base(), vec![del(2)]],
            a: vec![del(2)],
            b: vec![restore(2)],
            a_first: (vec![Replaced(A)], "g[x] a b"),
            b_first: (vec![Replaced(B)], "g[x] -a b"),
        },
        Pair {
            name: "delete_delete",
            row: twice,
            base: vec![base()],
            a: vec![del(2)],
            b: vec![del(2)],
            a_first: (vec![Replaced(A)], "g[x] -a b"),
            b_first: (vec![Replaced(B)], "g[x] -a b"),
        },
        Pair {
            name: "restore_restore",
            row: twice,
            base: vec![base(), vec![del(2)]],
            a: vec![restore(2)],
            b: vec![restore(2)],
            a_first: (vec![Replaced(A)], "g[x] a b"),
            b_first: (vec![Replaced(B)], "g[x] a b"),
        },
        Pair {
            name: "set_field_set_other_field",
            row: clean,
            base: vec![base()],
            a: vec![set(2, "w", "1m")],
            b: vec![set(2, "h", "2m")],
            a_first: (vec![], "g[x] a{h=2m,w=1m} b"),
            b_first: (vec![], "g[x] a{h=2m,w=1m} b"),
        },
        // `b` is the undo of the last change of the base, and `a` an edit of the same slot.
        Pair {
            name: "undo_and_edit",
            row: "an undo and a later edit of the same slot",
            base: vec![base(), vec![set(2, "w", "1m")]],
            a: vec![set(2, "w", "2m")],
            b: vec![guard(c(2), reset(2, "w"), ChangeId::NIL)],
            a_first: (vec![GuardFailed], "g[x] a{w=2m} b"),
            b_first: (vec![Replaced(B)], "g[x] a{w=2m} b"),
        },
    ]
}
