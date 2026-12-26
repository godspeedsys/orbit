//! 10.7, case 9, "nothing silent": for every pair of concurrent changes of the conflict table of 10.6, in both server orders,
//! each author named in the "who is told" column holds the notice, after a restart between pull and display. And the
//! vectors that fix the difference between the writer of a slot and who touched it last.
//!
//! The cases are kept in `tests/vectors/notices.json`.

mod doc_support;
mod sync_support;

use std::collections::BTreeSet;

use doc_support::pairs::{pairs, A, B};
use doc_support::*;
use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::ids::*;
use orbit_core::sync::*;
use serde_json::{json, Value};
use sync_support::*;

fn at(record: u128, field: &str) -> Loc {
    Loc { record: r(record), field: (!field.is_empty()).then(|| field.into()), tokens: None }
}

/// The first op of `change` did not have its plain effect.
fn adjusted(change: ChangeId, how: Adjustment) -> Notice {
    Notice::Adjusted { change, op: 0, how }
}

/// What the author of the later change is told, and the author of the earlier one.
fn over(later: ChangeId, earlier: ChangeId, at: Loc) -> [Notice; 2] {
    [Notice::Overwrote { change: later, op: 0, theirs: earlier }, Notice::Overwritten { mine: earlier, by: later, at }]
}

fn unseen(delete: ChangeId, edit: ChangeId, at: Loc) -> Notice {
    Notice::DeletedUnseen { delete, edit, at }
}

/// The column "who is told": what A and B hold when A's change is sequenced first, and when B's is.
fn told(pair: &str) -> [(Vec<Notice>, Vec<Notice>); 2] {
    use Adjustment::*;
    // Two writes of one slot.
    let same_slot = |loc: Loc| {
        let ([b, a], [a_too, b_too]) = (over(B, A, loc.clone()), over(A, B, loc));
        [(vec![a], vec![b]), (vec![a_too], vec![b_too])]
    };
    // A's edit against B's delete: both, in either order. When it comes second the editor also hears what `apply` said.
    let deleted = |loc: Loc, late: Vec<Adjustment>| {
        let notice = unseen(B, A, loc);
        let mut editor: Vec<Notice> = late.into_iter().map(|how| adjusted(A, how)).collect();
        editor.push(notice.clone());
        [(vec![notice.clone()], vec![notice.clone()]), (editor, vec![notice])]
    };
    let renamed = |id: u128, name: &str| Renamed(r(id), name.into());
    match pair {
        "set_field_set_field" => same_slot(at(2, "w")),
        "rename_rename" | "note_note" | "delete_restore" | "delete_delete" | "restore_restore" => same_slot(at(2, "")),
        "move_move" => same_slot(at(3, "")),
        "set_field_delete" => deleted(at(2, "w"), vec![OnTombstone]),
        "set_name_delete" | "set_note_delete" | "move_delete" => deleted(at(2, ""), vec![OnTombstone]),
        "set_field_delete_ancestor" => deleted(at(4, "w"), vec![UnderDeleted]),
        "move_out_delete_subtree" => deleted(at(4, ""), vec![]),
        // The name is taken where the record comes to stand, whatever B did.
        "move_out_delete_subtree_name_taken" => {
            let [(mut a_first, b), second] = deleted(at(4, ""), vec![renamed(4, "a_2")]);
            a_first.push(adjusted(A, renamed(4, "a_2")));
            [(a_first, b), second]
        }
        "insert_under_deleted" => deleted(at(5, ""), vec![UnderDeleted]),
        "move_under_deleted" => deleted(at(2, ""), vec![UnderDeleted]),
        "move_move_cycle" => [(vec![], vec![adjusted(B, Cycle)]), (vec![adjusted(A, Cycle)], vec![])],
        "insert_insert_one_name" => {
            [(vec![], vec![adjusted(B, renamed(6, "n_2"))]), (vec![adjusted(A, renamed(5, "n_2"))], vec![])]
        }
        "rename_insert_one_name" => {
            [(vec![], vec![adjusted(B, renamed(6, "n_2"))]), (vec![adjusted(A, renamed(2, "n_2"))], vec![])]
        }
        "insert_insert_one_position" | "set_field_set_other_field" => [(vec![], vec![]), (vec![], vec![])],
        "undo_and_edit" => {
            let [a, b] = over(A, B, at(2, "w"));
            [(vec![], vec![adjusted(B, GuardFailed)]), (vec![a], vec![b])]
        }
        other => panic!("nobody has said who is told of {other}"),
    }
}

fn set_of(notices: &[Notice]) -> BTreeSet<String> {
    sorted(notices)
}

/// Pulls and pushes until there is nothing to do, and is killed before anything is shown.
fn sync_and_restart(peer: &mut Peer, hub: &mut MemoryHub) {
    peer.sync(hub);
    peer.restart();
}

/// A log vector with what each file holds: the changes that are its own, and its notices.
fn notice_vector(name: &str, spec: &str, hub: &MemoryHub, peers: &[Peer]) -> Value {
    let mut log = Log::new();
    for pulled in hub.log(DOC).unwrap() {
        log.fold(pulled.change);
    }
    let mut vector = vector(name, spec, &log);
    let read = |bytes: Vec<u8>| serde_json::from_slice::<Value>(&bytes).unwrap();
    let told = peers.iter().map(|peer| {
        let state = peer.replica.state();
        let notices: Vec<Value> = state.notices.iter().map(|notice| read(encode_notice(notice))).collect();
        json!({ "mine": state.mine, "notices": notices })
    });
    vector["told"] = told.collect();
    vector
}

fn conflict_table() -> Vec<Value> {
    let mut vectors = Vec::new();
    for pair in pairs() {
        for (a_first, expected) in [true, false].into_iter().zip(told(pair.name)) {
            let name = format!("{}/{}", pair.name, if a_first { "a_first" } else { "b_first" });
            let mut hub = MemoryHub::new();
            let mut author = Peer::new("author", c(1).0);
            for ops in &pair.base {
                author.edit(ops.clone());
            }
            author.sync(&mut hub);
            let (mut a, mut b) = (Peer::new("a", A.0), Peer::new("b", B.0));
            for peer in [&mut a, &mut b] {
                peer.sync(&mut hub);
            }
            assert_eq!((a.edit(pair.a.clone()), b.edit(pair.b.clone())), (A, B));
            let (first, second) = if a_first { (&mut a, &mut b) } else { (&mut b, &mut a) };
            sync_and_restart(first, &mut hub);
            sync_and_restart(second, &mut hub);
            sync_and_restart(first, &mut hub);
            author.sync(&mut hub);

            let outcome = if a_first { pair.a_first.1 } else { pair.b_first.1 };
            assert_eq!(a.confirmed(), outcome, "{name}");
            assert_eq!(a.told(), set_of(&expected.0), "{name}: what a is told");
            assert_eq!(b.told(), set_of(&expected.1), "{name}: what b is told");
            assert!(author.told().is_empty(), "{name}: both had seen the base");
            let peers = [author, a, b];
            assert_converged(&hub, &peers);
            vectors.push(notice_vector(&name, pair.row, &hub, &peers));
        }
    }
    vectors
}

/// Who acts: `Mine` is A, who makes a change and undoes it, and `Theirs` is B, who had seen neither.
#[derive(Clone, Copy, PartialEq)]
enum Turn {
    Mine,
    Undo,
    Theirs,
}

const A1: ChangeId = ChangeId(0xa1);
const A2: ChangeId = ChangeId(0xa2);
const B1: ChangeId = ChangeId(0xb1);

/// A change and its undo by A and a foreign change by B, sequenced in the given order.
fn undo_against(mine: Vec<Op>, theirs: Vec<Op>, order: [Turn; 3]) -> (MemoryHub, Vec<Peer>) {
    let mut hub = MemoryHub::new();
    let mut a = Peer::new("a", A1.0);
    let mut b = Peer::new("b", B1.0);
    let mut author = Peer::new("author", c(1).0);
    author.edit(vec![group(1, None, None, "g"), insert(4, Some(1), None, "x"), set(4, "w", "1m")]);
    for peer in [&mut author, &mut a, &mut b] {
        peer.sync(&mut hub);
    }
    assert_eq!(b.edit(theirs), B1);
    if order[0] == Turn::Theirs {
        b.sync(&mut hub);
    }
    assert_eq!(a.edit(mine), A1);
    // The push is lost, so the server may have it: the undo is held.
    hub.inject("a", Fault::LostRequest);
    a.step(&mut hub, None);
    if order[1] == Turn::Theirs {
        // Now it arrives, and B's behind it.
        a.step(&mut hub, None);
        b.sync(&mut hub);
    }
    let report = a.undo().unwrap();
    assert_eq!((report.change, report.held), (Some(A2), true));
    a.sync(&mut hub);
    b.sync(&mut hub);
    a.sync(&mut hub);
    a.restart();
    b.restart();
    let peers = vec![a, b];
    let expected: Vec<ChangeId> = order
        .iter()
        .map(|turn| match turn {
            Turn::Mine => A1,
            Turn::Undo => A2,
            Turn::Theirs => B1,
        })
        .collect();
    let log = assert_converged(&hub, &peers);
    let sequenced: Vec<ChangeId> = log.changes.iter().skip(1).map(|change| change.id).collect();
    assert_eq!(sequenced, expected);
    (hub, peers)
}

fn writer_and_toucher() -> Vec<Value> {
    use Turn::*;
    let edit = "an edit and its undo against a foreign edit of the same field";
    let delete = "a delete and its undo against a foreign edit inside the subtree";
    let w = || at(4, "w");
    let [b_over_a1, a1_by_b] = over(B1, A1, w());
    let [b_over_a2, a2_by_b] = over(B1, A2, w());
    let [a1_over_b, b_by_a1] = over(A1, B1, w());
    let both = unseen(A1, B1, w());
    let failed = adjusted(A2, Adjustment::GuardFailed);
    let under = adjusted(B1, Adjustment::UnderDeleted);
    let cases = [
        // B had seen neither: that the field looks untouched again does not make the edit unmade.
        ("edit_undo/foreign_last", edit, [Mine, Undo, Theirs], "g[x{w=9m}]", vec![a2_by_b], vec![b_over_a2]),
        ("edit_undo/foreign_between", edit, [Mine, Theirs, Undo], "g[x{w=9m}]", vec![a1_by_b, failed], vec![b_over_a1]),
        ("edit_undo/foreign_first", edit, [Theirs, Mine, Undo], "g[x{w=9m}]", vec![a1_over_b], vec![b_by_a1]),
        // By the time B's edit lands nothing is deleted, and it stands.
        ("delete_undo/foreign_last", delete, [Mine, Undo, Theirs], "g[x{w=9m}]", vec![], vec![]),
        (
            "delete_undo/foreign_between",
            delete,
            [Mine, Theirs, Undo],
            "g[x{w=9m}]",
            vec![both.clone()],
            vec![both.clone(), under],
        ),
        ("delete_undo/foreign_first", delete, [Theirs, Mine, Undo], "g[x{w=9m}]", vec![both.clone()], vec![both]),
    ];
    let run = |(name, spec, order, outcome, of_a, of_b): (&str, &str, [Turn; 3], &str, Vec<Notice>, Vec<Notice>)| {
        let mine = if spec == edit { vec![set(4, "w", "2m")] } else { vec![del(1)] };
        let (hub, peers) = undo_against(mine, vec![set(4, "w", "9m")], order);
        assert_eq!(peers[0].confirmed(), outcome, "{name}");
        assert_eq!(peers[0].told(), set_of(&of_a), "{name}: a");
        assert_eq!(peers[1].told(), set_of(&of_b), "{name}: b");
        notice_vector(name, spec, &hub, &peers)
    };
    cases.into_iter().map(run).collect()
}

#[test]
fn case_09_who_is_told() {
    check_vectors("notices.json", [conflict_table(), writer_and_toucher()].concat());
}

/// The third vector of case 9, "a move out of a subtree against a foreign delete of it", is a row of the table.
#[test]
fn every_row_has_a_vector_in_both_orders() {
    let vectors: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(vector_path("notices.json")).unwrap()).unwrap();
    assert_eq!(vectors.len(), 2 * pairs().len() + 6);
    let rows: BTreeSet<&str> = vectors.iter().map(|vector| vector["spec"].as_str().unwrap()).collect();
    assert_eq!(rows.len(), 11 + 2);
}

/// The vectors from the file alone: a replica is given the log and told which changes are its own.
#[test]
fn notice_vectors_from_the_file_alone() {
    let bytes = |value: &Value| serde_json::to_vec(value).unwrap();
    let vectors: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(vector_path("notices.json")).unwrap()).unwrap();
    for vector in vectors {
        let steps = vector["steps"].as_array().unwrap();
        let page: Vec<Pulled> = steps
            .iter()
            .zip(1..)
            .map(|(step, seq)| Pulled {
                seq,
                change: decode_change(&bytes(&step["change"])).unwrap(),
                user: None,
                server_ms: None,
            })
            .collect();
        for told in vector["told"].as_array().unwrap() {
            let mine = serde_json::from_value(told["mine"].clone()).unwrap();
            let state = ReplicaState { remote: true, mine, ..ReplicaState::new(DOC, ReplicaId(1)) };
            let mut replica = Replica::from_parts(state, Box::new(Ids::from(1)));
            replica.next_request();
            replica.handle(Response::Head(Head { seq: page.len() as u64, format: OP_FORMAT }));
            replica.next_request();
            // In two pages, as it may come.
            replica.handle(Response::Pulled(page[..1].to_vec()));
            replica.next_request();
            replica.handle(Response::Pulled(page[1..].to_vec()));
            let expected: BTreeSet<String> = told["notices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|notice| format!("{:?}", decode_notice(&bytes(notice)).unwrap()))
                .collect();
            assert_eq!(sorted(replica.notices()), expected, "{}", vector["name"]);
            assert_eq!(hex(&state_hash(replica.confirmed())), vector["state_hash"], "{}", vector["name"]);
        }
    }
}

/// Case 4: "an export at sequence 10, a collaborator's `SetField` on `shell.thickness` at 12, and an import of the old
/// text with its own edit of that field. The import's change carries `base_seq` 10, both authors receive `Overwrote` and
/// `Overwritten`."
#[test]
fn case_04_an_import_of_a_stale_export() {
    let mut hub = MemoryHub::new();
    let (mut a, mut b) = (Peer::new("a", A1.0), Peer::new("b", B1.0));
    a.edit(vec![insert(1, None, None, "shell"), set(1, "thickness", "20cm")]);
    for n in 2..=10 {
        a.edit(vec![insert(n, None, None, "")]);
    }
    a.sync(&mut hub);
    b.sync(&mut hub);
    assert_eq!(a.replica.state().head, 10);
    b.edit(vec![insert(11, None, None, "")]);
    let theirs = b.edit(vec![set(1, "thickness", "30cm")]);
    b.sync(&mut hub);
    a.sync(&mut hub);
    assert_eq!(a.replica.state().head, 12);

    let mine = a.replica.edit_based("import", vec![set(1, "thickness", "25cm")], 10);
    a.commit();
    let change = a.replica.state().pending[0].change.clone();
    assert_eq!((change.base_seq, change.base_hash), (10, a.replica.state().hashes[10]));
    a.sync(&mut hub);
    b.sync(&mut hub);
    let [overwrote, overwritten] = over(mine, theirs, at(1, "thickness"));
    assert_eq!(a.told(), set_of(&[overwrote]));
    assert_eq!(b.told(), set_of(&[overwritten]));

    // The same edit by an author who had seen the collaborator's says nothing.
    a.edit(vec![set(1, "thickness", "26cm")]);
    b.sync(&mut hub);
    a.sync(&mut hub);
    b.sync(&mut hub);
    assert_eq!((a.told().len(), b.told().len()), (1, 1));
}
