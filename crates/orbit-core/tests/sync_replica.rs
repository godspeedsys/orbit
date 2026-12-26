//! The replica of 10.6 step by step: what it asks for and when, undo before and after confirmation (10.3), limits, what a
//! store is told, attaching and copies, divergence, and the other numbered cases of 10.7 that are not random.

mod doc_support;
mod sync_support;

use std::collections::BTreeSet;

use doc_support::*;
use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::expr::KindRef;
use orbit_core::ids::*;
use orbit_core::sync::*;
use sync_support::*;

fn head(seq: u64) -> Response {
    Response::Head(Head { seq, format: OP_FORMAT })
}

/// Two peers who have both seen `ops`, which the first made as one change.
fn pair(ops: Vec<Op>) -> (MemoryHub, Peer, Peer) {
    let mut hub = MemoryHub::new();
    let (mut a, mut b) = (Peer::new("a", 0xa1), Peer::new("b", 0xb1));
    a.edit(ops);
    a.sync(&mut hub);
    b.sync(&mut hub);
    (hub, a, b)
}

fn one() -> Vec<Op> {
    vec![insert(1, None, None, "a")]
}

fn width(peer: &Peer) -> Option<String> {
    let field = peer.replica.optimistic().records.get(&r(1))?.fields.get("w")?;
    Some(field.value.as_ref()?.0.to_string())
}

// ---- requests

#[test]
fn a_replica_with_its_own_sequencer_confirms_at_once_and_asks_for_nothing() {
    let mut a = Peer::local("a", 0xa1);
    let first = a.edit(one());
    let second = a.edit(vec![set(1, "w", "1m")]);
    let state = a.replica.state();
    assert_eq!((state.head, state.pending.len(), state.remote), (2, 0, false));
    assert_eq!(state.mine, BTreeSet::from([first, second]));
    let change = &state.log[1].change;
    assert_eq!((change.prev, change.base_seq, change.base_hash), (first, 1, state.hashes[1]));
    assert_eq!((change.format, change.apply_rev, change.replica), (OP_FORMAT, APPLY_REV, ReplicaId(0xa1)));
    assert_eq!((&state.log[1].user, state.log[1].server_ms), (&None, None));
    assert_eq!(a.replica.optimistic(), a.replica.confirmed());
    assert_eq!(a.replica.next_request(), None);
    assert_eq!(a.replica.sync_step(&mut MemoryHub::new()), SyncOutcome::default());
}

#[test]
fn requests_in_order() {
    let mut hub = MemoryHub::new();
    let mut a = Peer::new("a", 0xa1);
    let title = vec![with_fields(
        insert_kind(1, None, None, RecordKind::Block(KindRef::Builtin("document".into())), "doc"),
        &[("title", "\"Hill House\"")],
    )];
    let id = a.edit(title);
    // Nothing pulled: the document may not exist.
    let request = a.replica.next_request().unwrap();
    assert_eq!(request, Request::Create { title: "Hill House".into() });
    assert_eq!(a.replica.next_request(), None, "one request at a time");
    let out = a.replica.handle(request.send(&mut hub, DOC).unwrap());
    assert!(out.more && !a.replica.state().pending[0].sent);

    let Some(Request::Push(changes)) = a.replica.next_request() else { panic!() };
    assert_eq!(changes[0].id, id);
    assert!(a.replica.state().pending[0].sent, "marked before it leaves");
    let out = a.replica.handle(Response::Pushed(hub.push(DOC, &changes).unwrap()));
    assert_eq!((out.pushed, out.pulled, out.more), (1, 0, true));
    assert_eq!(a.replica.state().pending.len(), 1, "a number is not a confirmation");

    let request = a.replica.next_request().unwrap();
    assert_eq!(request, Request::Pull { after: 0, max_count: MAX_PULL_CHANGES, max_bytes: MAX_PULL_BYTES });
    let out = a.replica.handle(request.send(&mut hub, DOC).unwrap());
    assert_eq!((out.pushed, out.pulled, out.more), (0, 1, false));
    assert_eq!((a.replica.state().head, a.replica.state().pending.len()), (1, 0));
    assert_eq!(a.replica.next_request(), None);

    // The head moves.
    let mut b = Peer::new("b", 0xb1);
    b.sync(&mut hub);
    b.edit(vec![insert(2, None, None, "b")]);
    b.sync(&mut hub);
    assert!(a.replica.handle(head(2)).more);
    assert!(matches!(a.replica.next_request(), Some(Request::Pull { after: 1, .. })));
    // An answer to another question is not taken for the answer to this one.
    assert_eq!(a.replica.handle(Response::Pushed(vec![PushResult::Sequenced(9)])), SyncOutcome::default());
    assert_eq!(a.replica.next_request(), None);
    // The subscription may speak meanwhile.
    a.replica.handle(head(2));
    assert_eq!(a.replica.next_request(), None);
    assert_eq!(a.replica.handle(Response::Pulled(hub.pull(DOC, 1, 9, 9999).unwrap())).pulled, 1);

    // After a restart it asks where the server is before anything else.
    a.commit();
    a.restart();
    assert_eq!(a.replica.next_request(), Some(Request::Head));
    assert!(!a.replica.handle(head(2)).more);
    assert_eq!(a.replica.next_request(), None);
}

#[test]
fn a_document_without_a_plain_title() {
    let kind = RecordKind::Block(KindRef::Builtin("document".into()));
    for (fields, expected) in [
        (vec![], "doc"),
        (vec![("title", "\"{name}\"")], "doc"),
        (vec![("title", "name")], "doc"),
        (vec![("title", "\"\"")], ""),
    ] {
        let mut a = Peer::new("a", 0xa1);
        a.edit(vec![with_fields(insert_kind(1, None, None, kind.clone(), "doc"), &fields)]);
        assert_eq!(a.replica.next_request(), Some(Request::Create { title: expected.into() }));
    }
    assert_eq!(Peer::new("a", 0xa1).replica.next_request(), Some(Request::Create { title: "".into() }));
}

#[test]
fn a_failure_is_reported_and_the_request_made_again() {
    for error in
        [TransportError::Offline, TransportError::Throttled { retry_after_ms: 9 }, TransportError::Unauthorized]
    {
        let (_, mut a, _) = pair(one());
        a.edit(vec![set(1, "w", "1m")]);
        let request = a.replica.next_request();
        let out = a.replica.handle(Response::Failed(error.clone()));
        assert_eq!((out.failed, out.more), (Some(error), false), "the driver decides when to try again");
        assert_eq!(a.replica.next_request(), request, "and it is the same push");
    }
}

#[test]
fn a_push_that_is_answered_in_part_or_not_at_all() {
    let (_, mut a, _) = pair(one());
    for n in 0..3 {
        a.edit(vec![set(1, "w", &format!("{n}m"))]);
    }
    a.replica.next_request().unwrap();
    assert!(!a.replica.handle(Response::Pushed(vec![])).more);
    a.replica.next_request().unwrap();
    let out = a.replica.handle(Response::Pushed(vec![PushResult::Sequenced(2)]));
    assert_eq!((out.pushed, a.replica.state().pending.len()), (1, 3));
}

#[test]
fn a_push_holds_16_changes_and_2_mib() {
    let (_, mut a, _) = pair(one());
    for n in 0..20 {
        a.edit(vec![set(1, "w", &format!("{n}m"))]);
    }
    let Some(Request::Push(changes)) = a.replica.next_request() else { panic!() };
    assert_eq!(changes.len(), 16);
    assert_eq!(a.replica.state().pending.iter().filter(|pending| pending.sent).count(), 16);

    let (_, mut a, _) = pair(one());
    let text = "x".repeat(60 << 10);
    for _ in 0..10 {
        a.edit(["a", "b", "c", "d"].iter().map(|key| set(1, key, &text)).collect());
    }
    let Some(Request::Push(changes)) = a.replica.next_request() else { panic!() };
    assert_eq!(changes.len(), 8);
}

#[test]
fn a_page_with_a_gap_is_taken_up_to_the_gap() {
    let (mut hub, mut a, b) = pair(one());
    for n in 0..4 {
        a.edit(vec![set(1, "w", &format!("{n}m"))]);
    }
    a.sync(&mut hub);
    let mut page = hub.log(DOC).unwrap();
    page.remove(3);
    let mut b = b;
    b.replica.handle(head(5));
    b.replica.next_request().unwrap();
    let out = b.replica.handle(Response::Pulled(page));
    assert_eq!((out.pulled, out.more, b.replica.state().head), (2, true, 3));
    // An empty page where there should be something: it asks where the server is, and not in a loop.
    b.replica.next_request().unwrap();
    assert!(!b.replica.handle(Response::Pulled(vec![])).more);
    assert_eq!(b.replica.next_request(), Some(Request::Head));
    b.replica.handle(head(5));
    b.commit();
    b.sync(&mut hub);
    assert_converged(&hub, &[a, b]);
}

// ---- editing and limits

#[test]
fn an_edit_without_ops_makes_no_change() {
    let mut a = Peer::new("a", 0xa1);
    let before = a.replica.state().clone();
    assert_eq!(a.edit(vec![]), ChangeId::NIL);
    assert_eq!(a.replica.state(), &before);
}

#[test]
fn a_value_that_is_too_large_is_refused() {
    let most = "x".repeat(MAX_FIELD_BYTES);
    let more = "x".repeat(MAX_FIELD_BYTES + 1);
    let mut a = Peer::new("a", 0xa1);
    a.edit(one());
    a.edit(vec![set(1, "w", &most), note(1, &most)]);
    assert!(a.replica.refused().is_empty());
    let before = a.replica.optimistic().clone();
    let too_much = [
        set(1, "w", &more),
        note(1, &more),
        with_fields(insert(2, None, None, ""), &[("w", &more)]),
        guard(c(1), set(1, "w", &more), c(1)),
    ];
    for (at, op) in too_much.into_iter().enumerate() {
        let id = a.edit(vec![name(1, "z"), op]);
        let refused = &a.replica.refused()[at];
        assert_eq!(refused.change.id, id);
        assert!(refused.reason.starts_with("E-FIELD-TOO-LARGE"), "{}", refused.reason);
        assert_eq!(a.replica.notices()[at], Notice::Refused { change: id, reason: refused.reason.clone() });
    }
    assert_eq!((a.replica.optimistic(), a.replica.state().pending.len()), (&before, 2));
}

#[test]
fn an_action_of_too_many_ops_becomes_several_changes() {
    let mut a = Peer::new("a", 0xa1);
    a.edit(one());
    a.replica.edit("import", (1..=4001).map(|n| set(1, "w", &format!("{n}mm"))).collect());
    a.commit();
    let pending = &a.replica.state().pending[1..];
    let shape: Vec<(&str, usize)> = pending.iter().map(|p| (p.change.label.as_str(), p.change.ops.len())).collect();
    assert_eq!(shape, [("import (1/3)", 2000), ("import (2/3)", 2000), ("import (3/3)", 1)]);
    assert_eq!(pending[2].change.prev, pending[1].change.id);
    assert_eq!(width(&a).as_deref(), Some("4001mm"));
    // They are undone one by one: treating them as one is deferred.
    a.undo();
    assert_eq!(width(&a).as_deref(), Some("4000mm"));
}

#[test]
fn an_insert_that_is_too_large_goes_on_in_set_fields() {
    let text = "\n".repeat(MAX_FIELD_BYTES - 1);
    let fields = [("a", &*text), ("b", &text), ("c", &text), ("d", "1m")];
    let whole = with_fields(insert(1, None, None, "big"), &fields);
    let mut hub = MemoryHub::new();
    let mut a = Peer::new("a", 0xa1);
    a.edit(vec![insert(2, None, None, ""), whole.clone(), set(2, "w", "1m")]);
    let changes: Vec<Change> = a.replica.state().pending.iter().map(|pending| pending.change.clone()).collect();
    assert_eq!(changes.len(), 3);
    assert!(changes.iter().all(|change| encode_change(change).len() <= MAX_CHANGE_BYTES));
    let mut expected = Document::new(DOC);
    expected.apply(&Log::new().change(c(1), 0, vec![insert(2, None, None, ""), whole, set(2, "w", "1m")]));
    assert_eq!(outline(a.replica.optimistic()), outline(&expected));
    a.sync(&mut hub);
    assert!(a.replica.refused().is_empty());
    assert_converged(&hub, &[a]);
}

#[test]
fn an_op_that_no_change_can_hold_is_refused() {
    let mut a = Peer::new("a", 0xa1);
    let huge = "x".repeat(MAX_CHANGE_BYTES);
    a.edit(vec![name(1, &huge)]);
    a.edit(vec![insert(1, None, None, &huge)]);
    // Every byte of the value takes six in the encoding, so it fits a field and no change.
    let escaped = "\u{1}".repeat(MAX_FIELD_BYTES);
    a.edit(vec![with_fields(insert(1, None, None, ""), &[("w", &escaped)])]);
    assert_eq!((a.replica.refused().len(), a.replica.state().pending.len()), (3, 0));
}

#[test]
fn a_change_the_server_refuses_is_kept_for_its_author_and_the_queue_goes_on() {
    let (mut hub, mut a, b) = pair(one());
    let first = a.edit(vec![set(1, "w", "1m")]);
    let bad = a.edit(vec![insert(2, None, None, "b")]);
    let undo = a.edit(vec![set(1, "h", "1m")]);
    let Some(Request::Push(changes)) = a.replica.next_request() else { panic!() };
    // Undone before the answer comes: held, for the change may have arrived.
    a.undo().unwrap();
    let second = a.undo().unwrap();
    assert!(second.held);
    let good = hub.push(DOC, &[changes[0].clone(), changes[2].clone()]).unwrap();
    let results = vec![good[0].clone(), PushResult::Refused("no".into()), good[1].clone()];
    let out = a.replica.handle(Response::Pushed(results));
    a.commit();
    assert_eq!((out.pushed, out.notices), (2, vec![Notice::Refused { change: bad, reason: "no".into() }]));
    assert_eq!(a.replica.refused(), [RefusedChange { change: changes[1].clone(), reason: "no".into() }]);
    let queue: Vec<ChangeId> = a.replica.state().pending.iter().map(|pending| pending.change.id).collect();
    assert_eq!(queue.len(), 3, "the undo of a change that never was is gone with it: {queue:?}");
    assert_eq!((queue[0], queue[1]), (first, undo));
    assert!(a.replica.state().undo.iter().all(|entry| entry.change != bad && Some(entry.change) != second.change));
    a.sync(&mut hub);
    assert_eq!(a.confirmed(), "a{w=1m}");
    let mut peers = [a, b];
    quiesce(&mut hub, &mut peers);
    assert_converged(&hub, &peers);
    assert_eq!(peers[0].replica.refused().len(), 1);
}

#[test]
fn the_next_change_follows_on_the_one_before_a_refused_one() {
    let (_, mut a, _) = pair(one());
    for n in 0..17 {
        a.edit(vec![set(1, "w", &format!("{n}m"))]);
    }
    a.replica.next_request().unwrap();
    let mut results: Vec<PushResult> = (0..15).map(|n| PushResult::Sequenced(n + 2)).collect();
    results.push(PushResult::Refused("no".into()));
    a.replica.handle(Response::Pushed(results));
    let pending = &a.replica.state().pending;
    assert_eq!((pending.len(), pending[15].sent), (16, false));
    assert_eq!(pending[15].change.prev, pending[14].change.id);
}

// ---- undo

#[test]
fn case_06_an_unsent_change_is_dropped_and_redo_issues_it_again() {
    let (mut hub, mut a, b) = pair(one());
    let id = a.edit(vec![set(1, "w", "1m")]);
    assert_eq!(a.undo(), Some(UndoReport { change: None, held: false, not_undone: vec![] }));
    assert_eq!((a.replica.state().pending.len(), width(&a)), (0, None));
    let report = a.redo().unwrap();
    assert!(!report.held && report.change.is_some_and(|new| new != id));
    assert_eq!((a.replica.state().pending.len(), width(&a).as_deref()), (1, Some("1m")));
    assert_eq!(a.redo(), None);
    a.sync(&mut hub);
    // And from there on it is a change like any other.
    let report = a.undo().unwrap();
    assert_eq!((report.held, width(&a)), (false, None));
    let mut peers = [a, b];
    quiesce(&mut hub, &mut peers);
    assert_eq!(peers[1].confirmed(), "a");
    assert_converged(&hub, &peers);
}

#[test]
fn case_06_a_sent_change_is_undone_by_a_change_that_waits() {
    let (mut hub, mut a, _) = pair(one());
    let id = a.edit(vec![set(1, "w", "1m")]);
    let request = a.replica.next_request().unwrap();
    let report = a.undo().unwrap();
    assert!(report.held && report.not_undone.is_empty());
    assert_eq!(width(&a), None, "it takes effect here at once");
    assert_eq!(a.replica.state().pending[1].waits_for, Some(id));
    assert_eq!(a.replica.state().pending[1].change.label, "undo edit");
    // The push is lost. The next one still holds the change alone.
    a.replica.handle(Response::Failed(TransportError::Offline));
    assert_eq!(a.replica.next_request(), Some(request.clone()));
    a.replica.handle(request.send(&mut hub, DOC).unwrap());
    let pull = a.replica.next_request().unwrap();
    a.replica.handle(pull.send(&mut hub, DOC).unwrap());
    let pending = &a.replica.state().pending;
    assert_eq!((pending.len(), pending[0].waits_for), (1, None));
    assert!(
        matches!(a.replica.next_request(), Some(Request::Push(changes)) if changes[0].id == report.change.unwrap())
    );
}

/// Redoing a held undo takes it out of the queue; the change it was to take back stands as it did.
#[test]
fn case_06_a_held_undo_is_dropped_by_its_redo() {
    let (mut hub, mut a, _) = pair(one());
    a.edit(vec![set(1, "w", "1m")]);
    a.replica.next_request().unwrap();
    let before = a.replica.state().clone();
    for _ in 0..2 {
        a.undo().unwrap();
        assert_eq!(a.redo(), Some(UndoReport { change: None, held: false, not_undone: vec![] }));
        assert_eq!((&a.replica.state().pending, &a.replica.state().undo), (&before.pending, &before.undo));
    }
    a.replica.handle(Response::Failed(TransportError::Offline));
    a.sync(&mut hub);
    a.undo().unwrap();
    a.sync(&mut hub);
    assert_eq!(a.confirmed(), "a");
}

/// "An offline edit, an offline undo and a concurrent foreign write to the same field end with the foreign value",
/// whether the edit was dropped or had been sent, and on whichever side of it the foreign write lands.
#[test]
fn case_06_an_offline_edit_its_offline_undo_and_a_foreign_write() {
    for sent in [false, true] {
        for foreign_first in [false, true] {
            let (mut hub, mut a, mut b) = pair(vec![insert(1, None, None, "a"), set(1, "w", "1m")]);
            b.edit(vec![set(1, "w", "9m")]);
            a.edit(vec![set(1, "w", "2m")]);
            if sent {
                hub.inject("a", if foreign_first { Fault::LostRequest } else { Fault::LostResponse });
                a.step(&mut hub, None);
            }
            assert_eq!(a.undo().unwrap().held, sent);
            assert_eq!(width(&a).as_deref(), Some("1m"));
            let mut peers = if foreign_first { [b, a] } else { [a, b] };
            peers[0].sync(&mut hub);
            quiesce(&mut hub, &mut peers);
            assert_eq!(peers[0].confirmed(), "a{w=9m}", "sent {sent}, foreign first {foreign_first}");
            assert_converged(&hub, &peers);
        }
    }
}

/// Set, set, undo, undo, redo, redo, with a foreign write after so many steps.
#[test]
fn case_06_a_stack_with_a_foreign_write_at_every_position() {
    let f = "9m";
    for (at, expected) in ["2m", "2m", f, f, f, f, f].into_iter().enumerate() {
        let (mut hub, mut a, mut b) = pair(one());
        for step in 0..=6 {
            if step == at {
                b.sync(&mut hub);
                b.edit(vec![set(1, "w", f)]);
                b.sync(&mut hub);
                a.sync(&mut hub);
            }
            match step {
                0 | 1 => {
                    a.edit(vec![set(1, "w", &format!("{}m", step + 1))]);
                }
                2 | 3 => drop(a.undo()),
                4 | 5 => drop(a.redo()),
                _ => {}
            }
            a.sync(&mut hub);
        }
        b.sync(&mut hub);
        assert_eq!(width(&a).as_deref(), Some(expected), "foreign write at {at}");
        a.sync(&mut hub);
        assert_converged(&hub, &[a, b]);
    }
}

/// Insert, delete, undo, undo, redo, redo, and the same with two renames; synced after every step, and not at all.
#[test]
fn case_06_insert_delete_and_rename_rename() {
    for (first, second, middle, start) in [
        (vec![insert(2, None, Some(1), "b")], vec![del(2)], "a b", "a -b"),
        (vec![name(1, "b")], vec![name(1, "c")], "b", "a"),
    ] {
        for online in [true, false] {
            let (mut hub, mut a, b) = pair(one());
            a.edit(first.clone());
            if online {
                a.sync(&mut hub);
            }
            a.edit(second.clone());
            let end = a.optimistic();
            let mut seen = Vec::new();
            for step in 0..4 {
                if online {
                    a.sync(&mut hub);
                }
                if step < 2 { a.undo() } else { a.redo() }.unwrap();
                seen.push(a.optimistic());
            }
            // An insert that was never sent leaves nothing at all.
            let start = if online { start } else { "a" };
            assert_eq!(seen, [middle, start, middle, &end], "online {online}");
            let mut peers = [a, b];
            quiesce(&mut hub, &mut peers);
            assert_eq!(peers[1].confirmed(), end);
            assert_converged(&hub, &peers);
        }
    }
}

#[test]
fn an_undo_says_what_it_could_not_put_back() {
    let (mut hub, mut a, mut b) = pair(one());
    let id = a.edit(vec![set(1, "w", "1m"), set(1, "h", "1m"), name(1, "z")]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    b.edit(vec![set(1, "w", "2m")]);
    b.sync(&mut hub);
    a.sync(&mut hub);
    let report = a.undo().unwrap();
    assert_eq!(report.not_undone, [Loc { record: r(1), field: Some("w".into()), tokens: None }]);
    assert_eq!(a.optimistic(), "a{w=2m}");
    a.sync(&mut hub);
    let failed = Notice::Adjusted { change: report.change.unwrap(), op: 2, how: Adjustment::GuardFailed };
    assert!(a.replica.notices().contains(&failed), "{:?}", a.replica.notices());
    assert_ne!(report.change, Some(id));
}

#[test]
fn a_new_edit_clears_what_could_be_redone() {
    let mut a = Peer::local("a", 0xa1);
    assert_eq!((a.undo(), a.redo()), (None, None));
    a.edit(one());
    a.edit(vec![set(1, "w", "1m")]);
    a.undo().unwrap();
    a.edit(vec![set(1, "h", "1m")]);
    assert_eq!(a.redo(), None);
    a.undo().unwrap();
    a.undo().unwrap();
    assert_eq!((a.undo(), a.optimistic()), (None, "-a".into()));
}

#[test]
fn undoing_a_change_that_did_nothing_makes_no_change() {
    let mut a = Peer::local("a", 0xa1);
    a.edit(vec![del(7)]);
    let nothing = Some(UndoReport { change: None, held: false, not_undone: vec![] });
    assert_eq!((a.undo(), a.redo(), a.undo(), a.undo()), (nothing.clone(), nothing.clone(), nothing, None));
    assert_eq!(a.replica.state().head, 1);
}

// ---- notices and the store

#[test]
fn notices_wait_until_they_are_acknowledged() {
    let (mut hub, mut a, mut b) = pair(one());
    for n in 0..3 {
        a.edit(vec![set(1, "w", &format!("{n}m"))]);
        b.edit(vec![set(1, "w", &format!("{n}cm"))]);
        a.sync(&mut hub);
        b.sync(&mut hub);
        a.sync(&mut hub);
    }
    assert_eq!((a.replica.notices().len(), b.replica.notices().len()), (3, 3));
    a.restart();
    let last = a.replica.notices()[2].clone();
    a.replica.acknowledge(2);
    a.commit();
    a.restart();
    assert_eq!(a.replica.notices(), [last]);
    // Acknowledged before the store ever heard of it.
    b.edit(vec![del(1)]);
    a.edit(vec![set(1, "w", "7m")]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    a.replica.handle(head(9));
    let request = a.replica.next_request().unwrap();
    let out = a.replica.handle(request.send(&mut hub, DOC).unwrap());
    assert_eq!(out.notices, a.replica.notices()[1..]);
    assert!(!out.notices.is_empty());
    a.replica.acknowledge(usize::MAX);
    let delta = a.replica.take_dirty();
    assert_eq!((delta.acknowledged, delta.notices.len()), (1, 0));
}

#[test]
fn take_dirty_says_what_changed_and_only_that() {
    let (mut hub, mut a, mut b) =
        pair(vec![insert(1, None, None, "a"), insert(2, None, Some(1), "b"), insert(3, None, Some(2), "c")]);
    let quiet = a.replica.take_dirty();
    assert_eq!(quiet, ReplicaDelta { undo: a.replica.state().undo.clone(), ..ReplicaDelta::default() });
    let id = b.edit(vec![mv(3, None, None), set(2, "w", "1m")]);
    let delta = b.replica.take_dirty();
    assert_eq!((delta.confirmed.len(), delta.pending.len()), (0, 1));
    b.sync(&mut hub);
    a.replica.handle(head(2));
    let request = a.replica.next_request().unwrap();
    a.replica.handle(request.send(&mut hub, DOC).unwrap());
    let delta = a.replica.take_dirty();
    // The moved one, the one it now stands before, and the one written to.
    assert_eq!(delta.records, [r(1), r(2), r(3)]);
    assert_eq!((delta.confirmed[0].0.change.id, delta.confirmed[0].1), (id, a.replica.state().hashes[2]));
    assert!(delta.mine.is_empty() && !delta.refolded);
}

#[test]
fn from_parts_and_into_parts_are_one_state() {
    let (mut hub, mut a, _) = pair(one());
    a.edit(vec![set(1, "w", "1m")]);
    hub.inject("a", Fault::LostResponse);
    a.step(&mut hub, None);
    a.undo();
    let state = a.replica.state().clone();
    let optimistic = a.replica.optimistic().clone();
    let mut again = Replica::from_parts(state.clone(), Box::new(Ids::from(0xaf)));
    assert_eq!(again.optimistic(), &optimistic);
    assert!(!again.take_dirty().refolded);
    assert_eq!(again.into_parts(), state);
}

#[test]
fn a_file_without_its_whole_log_is_read_only() {
    let (_, a, _) = pair(one());
    let state = ReplicaState { log: vec![], ..a.replica.state().clone() };
    let mut replica = Replica::from_parts(state, Box::new(Ids::from(0xaf)));
    assert!(replica.read_only().is_some());
    assert!(matches!(replica.notices(), [Notice::ReadOnly { .. }]));
    assert_eq!(outline(replica.confirmed()), "a", "what there is can be seen");
    assert_eq!(replica.next_request(), None);
    // An edit is not taken, and not lost.
    let id = replica.edit("edit", vec![del(1)]);
    assert_eq!((outline(replica.optimistic()), replica.refused()[0].change.id), ("a".into(), id));
    assert_eq!(replica.undo().unwrap().not_undone.len(), 1);
}

// ---- the server

#[test]
fn a_server_behind_the_replica_makes_it_read_only() {
    let (mut hub, mut a, _) = pair(one());
    a.edit(vec![set(1, "w", "1m")]);
    a.sync(&mut hub);
    // An old value of the subscription is a reason to ask, and nothing more.
    a.replica.handle(head(1));
    assert_eq!(a.replica.read_only(), None);
    a.sync(&mut hub);
    assert_eq!(a.replica.read_only(), None);
    hub.lose_history(DOC, 1);
    a.sync(&mut hub);
    assert!(a.replica.read_only().unwrap().contains("lost history"));
    assert!(matches!(a.replica.notices(), [Notice::ReadOnly { .. }]));
    assert_eq!(a.replica.next_request(), None);
}

#[test]
fn a_server_with_another_history() {
    let (mut hub, mut a, mut b) = pair(one());
    hub.lose_history(DOC, 0);
    let mut stranger = Peer::new("c", 0xc1);
    stranger.edit(vec![insert(9, None, None, "z")]);
    stranger.edit(vec![insert(8, None, None, "y")]);
    stranger.sync(&mut hub);
    // The page overlaps what the replica has.
    a.replica.handle(head(2));
    a.replica.next_request().unwrap();
    a.replica.handle(Response::Pulled(hub.log(DOC).unwrap()));
    assert!(a.replica.read_only().unwrap().contains("another one"));
    // A number for a new change at which the replica already has another.
    b.edit(vec![set(1, "w", "1m")]);
    b.replica.next_request().unwrap();
    b.replica.handle(Response::Pushed(vec![PushResult::Sequenced(1)]));
    assert!(b.replica.read_only().is_some());
}

#[test]
fn a_document_that_is_gone_from_the_server() {
    let (_, mut a, _) = pair(one());
    a.edit(vec![del(1)]);
    a.replica.next_request().unwrap();
    a.replica.handle(Response::Failed(TransportError::NoSuchDocument));
    assert!(a.replica.read_only().is_some());
    // One that was never there is created.
    let mut b = Peer::new("b", 0xb1);
    b.replica.next_request().unwrap();
    b.replica.handle(Response::Failed(TransportError::NoSuchDocument));
    assert!(matches!(b.replica.next_request(), Some(Request::Create { .. })));
}

#[test]
fn a_newer_op_format_stops_the_replica_before_it() {
    let (_, mut a, mut b) = pair(one());
    let state = a.replica.state();
    let change = |id: u128, format: u16| Change {
        id: ChangeId(id),
        format,
        base_seq: 1,
        base_hash: state.hashes[1],
        ..state.log[0].change.clone()
    };
    let pulled = |seq: u64, change: Change| Pulled { seq, change, user: None, server_ms: None };
    let page = vec![pulled(2, change(7, 1)), pulled(3, change(8, 2)), pulled(4, change(9, 1))];
    a.replica.handle(head(4));
    a.replica.next_request().unwrap();
    assert_eq!(a.replica.handle(Response::Pulled(page)).pulled, 1);
    assert_eq!(a.replica.state().head, 2);
    assert!(a.replica.read_only().unwrap().starts_with("E-FORMAT-NEWER"));
    assert_eq!(a.replica.next_request(), None);
    b.replica.handle(Response::Head(Head { seq: 1, format: 2 }));
    assert!(b.replica.read_only().unwrap().starts_with("E-FORMAT-NEWER"));
}

// ---- 10.7, cases 3, 10, 11, 13, 14, 15

/// Case 3, with authors who write different slots of the same records at once.
#[test]
fn case_03_what_nobody_else_writes_is_in_effect() {
    let (mut hub, a, b) =
        pair(vec![group(1, None, None, "g"), insert(2, None, Some(1), "a"), insert(3, None, Some(2), "b")]);
    let c = Peer::new("c", 0xc1);
    let mut peers = [a, b, c];
    peers[2].sync(&mut hub);
    peers[0].edit(vec![set(2, "w", "1m"), name(3, "z"), insert(4, Some(1), None, "p")]);
    peers[1].edit(vec![set(2, "h", "2m"), mv(3, Some(1), None), note(2, "n")]);
    peers[2].edit(vec![del(3), set(3, "w", "3m"), insert(5, None, Some(3), "q")]);
    quiesce(&mut hub, &mut peers);
    assert_converged(&hub, &peers);
    assert_eq!(peers[0].confirmed(), "g[-z{w=3m} p] a{h=2m,w=1m}\"n\" q");
}

#[test]
fn case_10_ten_thousand_changes_behind() {
    let mut hub = MemoryHub::new();
    let replica = |id: u128| {
        let mut replica = Replica::new(DOC, ReplicaId(id), Box::new(Ids::from(id)));
        replica.attach();
        replica
    };
    let (mut a, mut b, mut c) = (replica(0xa0000), replica(0xb0000), replica(0xc0000));
    let sync = |replica: &mut Replica, hub: &mut MemoryHub| {
        let mut pages = 0;
        while {
            let out = replica.sync_step(hub);
            pages += u32::from(out.pulled > 0);
            out.more
        } {}
        pages
    };
    a.edit("edit", vec![insert(1, None, None, "a")]);
    sync(&mut a, &mut hub);
    sync(&mut b, &mut hub);
    for n in 0..10_000 {
        a.edit("edit", vec![if n % 10 == 0 { insert(n + 2, None, None, "") } else { set(1, "w", &format!("{n}mm")) }]);
    }
    b.edit("edit", vec![set(1, "w", "1m")]);
    sync(&mut a, &mut hub);
    assert!(a.state().pending.is_empty());
    assert!(sync(&mut b, &mut hub) >= 6, "in pages of 2,000");
    sync(&mut a, &mut hub);
    assert!(sync(&mut c, &mut hub) >= 6);
    assert_eq!(hub.log(DOC).unwrap().len(), 10_002);
    for replica in [&a, &b, &c] {
        assert_eq!(replica.state().hashes.last(), a.state().hashes.last());
        assert_eq!(state_hash(replica.optimistic()), state_hash(a.confirmed()));
    }
    let slot = a.confirmed().records[&r(1)].fields["w"].slot;
    assert_eq!(slot.by, ChangeId(0xb0000), "b came last");
    assert_eq!(b.notices().len(), 1);
}

/// One row of the table changed: a `SetField` on a deleted record is not applied.
fn faulty(doc: &mut Document, change: &Change, digest: &mut StateDigest) -> Tracked {
    let on_tombstone = |op: &Op| match op {
        Op::SetField { id, .. } => doc.records.get(id).is_some_and(|record| record.deleted),
        _ => false,
    };
    let ops = change.ops.iter().filter(|op| !on_tombstone(op)).cloned().collect();
    doc.apply_tracked(&Change { ops, ..change.clone() }, digest)
}

/// Two true replicas and a faulty one that has just folded the first change it folds wrongly.
fn with_a_faulty_one(rev: u16) -> (MemoryHub, [Peer; 2], Peer) {
    let (mut hub, mut a, mut b) = pair(one());
    let mut bad = Peer::new("bad", 0xbad1);
    bad.program = Program { rev, apply: faulty };
    bad.restart();
    bad.sync(&mut hub);
    a.edit(vec![del(1)]);
    a.edit(vec![set(1, "w", "1m")]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    bad.sync(&mut hub);
    assert_ne!(bad.log_hash(), a.log_hash());
    assert_eq!(bad.replica.read_only(), None, "nothing says so yet");
    (hub, [a, b], bad)
}

#[test]
fn case_11_a_faulty_older_program_is_contained() {
    let (mut hub, mut good, mut bad) = with_a_faulty_one(APPLY_REV - 1);
    let lost = [bad.edit(vec![insert(2, None, None, "lost")]), bad.edit(vec![insert(3, None, None, "too")])];
    bad.sync(&mut hub);
    assert_eq!(bad.confirmed(), "too lost -a", "it believes in them");
    // The others fold them as no-ops, stay together with the hub, and go on.
    for (peer, new) in good.iter_mut().zip([4, 5]) {
        peer.sync(&mut hub);
        assert!(!peer.confirmed().contains("lost") && peer.confirmed().contains("-a{w=1m}"));
        peer.edit(vec![insert(new, None, None, "")]);
        peer.sync(&mut hub);
    }
    good[0].sync(&mut hub);
    let log = assert_converged(&hub, &good);
    assert_eq!(log.folded[3].applied.adjusted, [(0, Adjustment::BaseMismatch)]);
    let on_tombstone = Notice::Adjusted { change: log.changes[2].id, op: 0, how: Adjustment::OnTombstone };
    assert_eq!((good[0].replica.notices(), good[1].replica.notices()), (&[on_tombstone][..], &[][..]));

    // The first foreign change made on the true log stops the faulty one. It folds its own log again first.
    bad.replica.handle(head(hub.log(DOC).unwrap().len() as u64));
    let pull = bad.step(&mut hub, None).unwrap();
    assert_eq!(pull.pulled, 2);
    let seq = good[0].replica.state().log[5].change.base_seq;
    let diverged = Notice::Diverged { seq, author: ReplicaId(0xa1), their_rev: APPLY_REV };
    assert_eq!(bad.replica.notices().to_vec(), vec![diverged.clone()]);
    assert!(bad.replica.read_only().is_some());
    let refused = bad.edit(vec![del(2)]);
    assert_eq!(bad.replica.refused().len(), 1);
    // It is still read-only after a restart, takes the log from its file, and finds the same.
    bad.restart();
    assert!(bad.replica.read_only().is_some());
    assert!(matches!(bad.replica.next_request(), Some(Request::LocalLog { after: 0, .. })));
    bad.restart();
    bad.sync(&mut hub);
    assert!(bad.replica.read_only().is_some());
    assert_eq!(bad.replica.notices()[0], diverged);
    // It goes on pulling.
    good[0].edit(vec![set(1, "w", "2m")]);
    good[0].sync(&mut hub);
    good[1].sync(&mut hub);
    bad.sync(&mut hub);
    assert_eq!(bad.replica.state().head, hub.log(DOC).unwrap().len() as u64);

    // With the program updated.
    bad.program = Program::RUNNING;
    bad.restart();
    bad.sync(&mut hub);
    let kept: Vec<ChangeId> = bad.replica.refused().iter().map(|refused| refused.change.id).collect();
    assert_eq!(kept, [refused, lost[0], lost[1]]);
    let [a, b] = good;
    let mut peers = [a, b, bad];
    // Its author can make them again.
    let again = peers[2].replica.refused()[1].change.ops.clone();
    peers[2].edit(again);
    quiesce(&mut hub, &mut peers);
    assert!(peers[0].confirmed().contains("lost"));
    assert_converged(&hub, &peers);
}

#[test]
fn case_11_with_equal_revisions_both_sides_stop() {
    let (mut hub, mut good, mut bad) = with_a_faulty_one(APPLY_REV);
    bad.edit(vec![insert(2, None, None, "lost")]);
    bad.sync(&mut hub);
    good[0].edit(vec![insert(3, None, None, "")]);
    good[0].sync(&mut hub);
    good[1].sync(&mut hub);
    bad.sync(&mut hub);
    for peer in good.iter().chain([&bad]) {
        assert!(peer.replica.read_only().is_some(), "{}", peer.user);
        assert!(peer.replica.notices().iter().any(|notice| matches!(notice, Notice::Diverged { .. })));
    }
    assert_eq!(good[0].log_hash(), good[1].log_hash(), "the two that agree still do");
}

/// What a faulty program had queued and never sent was made on a log that can be named after all.
#[test]
fn case_11_unsent_changes_survive_the_update() {
    let (mut hub, good, mut bad) = with_a_faulty_one(APPLY_REV - 1);
    bad.edit(vec![insert(2, None, None, "kept")]);
    bad.program = Program::RUNNING;
    bad.restart();
    let [a, b] = good;
    let mut peers = [a, b, bad];
    quiesce(&mut hub, &mut peers);
    assert_converged(&hub, &peers);
    assert_eq!(peers[0].confirmed(), "kept -a{w=1m}");
    assert!(peers[2].replica.refused().is_empty());
}

/// "Stale state is the cheap explanation": a file whose tables are not the fold of its log heals itself.
#[test]
fn case_11_stale_state_is_folded_again() {
    let (mut hub, mut a, mut b) = {
        let (hub, [a, _], bad) = with_a_faulty_one(APPLY_REV - 1);
        (hub, a, bad)
    };
    // The tables of the faulty program under the name of the true one.
    b.file.state.folded_rev = APPLY_REV;
    b.program = Program::RUNNING;
    b.restart();
    assert_eq!((b.confirmed(), b.replica.read_only()), ("-a".into(), None));
    a.edit(vec![insert(5, None, None, "")]);
    a.sync(&mut hub);
    b.replica.handle(head(4));
    let steps = std::iter::from_fn(|| b.step(&mut hub, None)).count();
    assert_eq!(steps, 3, "a head, a page, and its own log");
    assert_eq!(b.replica.read_only(), None);
    assert!(b.replica.notices().is_empty());
    assert_converged(&hub, &[a, b]);
}

/// The part of case 13 that is the replica's: which blobs a document names, and that bytes are checked on arrival.
#[test]
fn case_13_blobs() {
    let (mut hub, mut a, mut b) = pair(one());
    let (hash, missing) = (BlobHash::of(b"pixels"), BlobHash::of(b"gone"));
    let asset = |hash: BlobHash| format!("asset(\"sha256:{}\")", hex(&hash.0));
    hub.put_blob(DOC, hash, "image/png", b"pixels").unwrap();
    a.edit(vec![set(1, "map", &asset(hash)), set(1, "logo", &asset(missing)), set(1, "bad", "asset(\"sha256:12é\")")]);
    a.edit(vec![del(1)]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    assert_eq!(b.replica.assets(), BTreeSet::from([hash, missing]), "a tombstone names them still");
    b.replica.fetch_blobs(&[hash, missing, hash]);
    let out = b.step(&mut hub, None).unwrap();
    assert_eq!((out.blobs, out.more), (vec![(hash, b"pixels".to_vec())], true));
    let out = b.step(&mut hub, None).unwrap();
    assert_eq!((out.failed, out.blobs), (Some(TransportError::NoSuchBlob), vec![]));
    assert_eq!(b.replica.next_request(), None, "the driver says when to ask again");
    // Bytes that are not what they are called.
    b.replica.fetch_blobs(&[hash]);
    assert_eq!(b.replica.next_request(), Some(Request::GetBlob(hash)));
    let out = b.replica.handle(Response::Blob(hash, b"others".to_vec()));
    assert_eq!((out.failed, out.blobs), (Some(TransportError::BadBlob), vec![]));
}

#[test]
fn attaching_queues_the_log_again() {
    let mut hub = MemoryHub::new();
    let mut a = Peer::local("a", 0xa1);
    a.edit(one());
    a.edit(vec![set(1, "w", "1m")]);
    a.undo().unwrap();
    let before = a.replica.state().clone();
    let optimistic = a.replica.optimistic().clone();
    a.attach();
    let state = a.replica.state();
    assert_eq!((state.remote, state.head, state.pending.len()), (true, 0, 3));
    for (pending, pulled) in state.pending.iter().zip(&before.log) {
        assert_eq!((pending.change.id, pending.change.prev), (pulled.change.id, pulled.change.prev));
        assert_eq!((pending.change.base_seq, pending.change.base_hash), (0, log_hash_start(DOC)));
        assert_eq!(pending.change.ops, pulled.change.ops);
    }
    assert_eq!(state.pending[2].waits_for, Some(state.pending[1].change.id));
    assert_eq!(a.replica.optimistic(), &optimistic);
    a.replica.attach();
    assert_eq!(a.replica.state().pending.len(), 3, "once is enough");
    a.sync(&mut hub);
    assert_eq!(a.replica.confirmed(), &optimistic);
    assert!(a.told().is_empty());
    a.redo().unwrap();
    assert_eq!(width(&a).as_deref(), Some("1m"));
}

#[test]
fn case_14_copies() {
    let mut hub = MemoryHub::new();
    let mut a = Peer::local("a", 0xa1);
    a.edit(vec![insert(1, None, None, "a"), insert(2, None, Some(1), "b")]);
    a.edit(vec![set(1, "w", "1m")]);
    let mut b = a.copy("b", 0xb1);
    // The same record, and different ones; and each has an undo of its own.
    let of_a = a.edit(vec![set(1, "w", "2m")]);
    let of_b = b.edit(vec![set(1, "w", "3m")]);
    a.edit(vec![insert(3, None, None, "c")]);
    b.edit(vec![insert(4, None, None, "d")]);
    a.attach();
    b.attach();
    a.sync(&mut hub);
    b.sync(&mut hub);
    a.sync(&mut hub);
    let log = assert_converged(&hub, &[]);
    assert_eq!(log.changes.len(), 2 + 2 + 2, "the shared changes are sequenced once");
    let w = Loc { record: r(1), field: Some("w".into()), tokens: None };
    assert_eq!(b.replica.notices(), [Notice::Overwrote { change: of_b, op: 0, theirs: of_a }]);
    assert_eq!(a.replica.notices(), [Notice::Overwritten { mine: of_a, by: of_b, at: w }]);
    // An undo in one copy leaves what the other made alone.
    a.undo().unwrap();
    assert_eq!(a.optimistic(), "d -c a{w=3m} b");
    let report = a.undo().unwrap();
    assert_eq!((report.not_undone.len(), a.optimistic()), (1, "d -c a{w=3m} b".into()));
    let mut peers = [a, b];
    quiesce(&mut hub, &mut peers);
    assert_eq!(peers[1].undo().map(|_| peers[1].optimistic()).unwrap(), "-d -c a{w=3m} b");
    peers[1].undo().unwrap();
    assert_eq!(peers[1].optimistic(), "-d -c a{w=2m} b");
    quiesce(&mut hub, &mut peers);
    assert_converged(&hub, &peers);
}

/// A file attached again as a copy of one that has been synced all along: an offline undo in the tail puts back what stood
/// when its target landed, not when it was made.
#[test]
fn case_14_an_undo_in_the_tail_of_a_copy() {
    let mut hub = MemoryHub::new();
    let mut a = Peer::local("a", 0xa1);
    a.edit(vec![insert(1, None, None, "a"), set(1, "w", "1m")]);
    let mut b = a.copy("b", 0xb1);
    a.edit(vec![set(1, "w", "9m")]);
    b.edit(vec![set(1, "w", "2m")]);
    b.undo().unwrap();
    a.attach();
    a.sync(&mut hub);
    b.attach();
    let mut peers = [a, b];
    quiesce(&mut hub, &mut peers);
    assert_eq!(peers[1].confirmed(), "a{w=9m}");
    assert_converged(&hub, &peers);
}

/// A file copied while a change was pending: one side takes it back unsent, the other sends it.
#[test]
fn case_14_a_copy_sends_what_the_original_dropped() {
    let (mut hub, mut a, _) = pair(one());
    a.edit(vec![set(1, "w", "1m")]);
    let mut copy = a.copy("copy", 0xc1);
    assert_eq!(a.undo().unwrap().change, None);
    copy.sync(&mut hub);
    a.sync(&mut hub);
    assert_eq!(width(&a).as_deref(), Some("1m"), "it was made after all");
    // So it is there to be undone, and not to be redone.
    assert_eq!(a.redo(), None);
    a.undo().unwrap();
    let mut peers = [a, copy];
    quiesce(&mut hub, &mut peers);
    assert_eq!(peers[1].confirmed(), "a");
    assert_converged(&hub, &peers);
}

/// Case 15 on the store of these tests: a kill at every point of every request, one at a time.
#[test]
fn case_15_a_kill_at_every_point() {
    for kill in [Kill::BeforeCommit, Kill::BeforeSend, Kill::BeforeHandle, Kill::AfterHandle] {
        for at in 0..12 {
            let (mut hub, mut a, b) = pair(one());
            let first = a.edit(vec![set(1, "w", "1m")]);
            let mut undo = None;
            for step in 0..12 {
                if step == 3 {
                    undo = a.undo().unwrap().change;
                }
                a.step(&mut hub, (step == at).then_some(kill));
            }
            let mut peers = [a, b];
            quiesce(&mut hub, &mut peers);
            let log = assert_converged(&hub, &peers);
            let made: Vec<ChangeId> = log.changes.iter().skip(1).map(|change| change.id).collect();
            assert_eq!(made, [Some(first), undo].into_iter().flatten().collect::<Vec<_>>(), "{kill:?} at {at}");
            assert_eq!(peers[0].confirmed(), "a", "{kill:?} at {at}");
        }
    }
}

#[test]
fn everything_works_through_sync_step_alone() {
    let mut hub = MemoryHub::new();
    let mut replicas: Vec<Replica> = (1..=2u128)
        .map(|n| {
            let mut replica = Replica::new(DOC, ReplicaId(n), Box::new(Ids::from(n << 8)));
            replica.attach();
            replica
        })
        .collect();
    replicas[0].edit("edit", vec![insert(1, None, None, "a")]);
    replicas[1].edit("edit", vec![insert(2, None, None, "a")]);
    for _ in 0..2 {
        for replica in &mut replicas {
            while replica.sync_step(&mut hub).more {}
        }
    }
    assert_eq!(outline(replicas[0].confirmed()), "a_2 a");
    assert_eq!(replicas[0].confirmed(), replicas[1].confirmed());
    // At rest it asks whether the head has moved.
    replicas[1].edit("edit", vec![del(1)]);
    while replicas[1].sync_step(&mut hub).more {}
    assert!(replicas[0].sync_step(&mut hub).more);
    assert_eq!(replicas[0].sync_step(&mut hub).pulled, 1);
}
