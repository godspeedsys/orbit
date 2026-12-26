//! Undo and redo where one change is not enough (10.3 with the limits of 10.6), where the undone change does nothing at
//! present, and where an undo cannot be made: the stack always goes on, and what is not put back is told.

mod doc_support;
mod sync_support;

use std::collections::BTreeSet;

use doc_support::*;
use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::ids::*;
use orbit_core::sync::*;
use sync_support::*;

const KEYS: [&str; 5] = ["a", "b", "c", "d", "e"];

/// Sixty KiB: four such values fit a change, five do not.
fn big(letter: &str) -> String {
    letter.repeat(60 << 10)
}

fn clear() -> Vec<Op> {
    KEYS.iter().map(|key| reset(1, key)).collect()
}

/// The first letters of the five fields, `-` for one without a value.
fn letters(doc: &Document) -> String {
    let first =
        |key: &&str| doc.records[&r(1)].fields.get(*key).and_then(|field| field.value.as_ref()?.0.chars().next());
    KEYS.iter().map(|key| first(key).unwrap_or('-')).collect()
}

fn seen(peer: &Peer) -> String {
    letters(peer.replica.optimistic())
}

fn fill(peer: &mut Peer, letter: &str) {
    for keys in KEYS.chunks(4) {
        peer.edit(keys.iter().map(|key| set(1, key, &big(letter))).collect());
    }
}

fn labels(peer: &Peer) -> Vec<String> {
    peer.replica.state().pending.iter().map(|pending| pending.change.label.clone()).collect()
}

fn field_loc(key: &str) -> Loc {
    Loc { record: r(1), field: Some(key.into()), tokens: None }
}

/// Every change the server or the queue holds keeps to the limits.
fn assert_within_limits<'a>(changes: impl IntoIterator<Item = &'a Change>) {
    for change in changes {
        assert!(
            change.ops.len() <= MAX_CHANGE_OPS && encode_change(change).len() <= MAX_CHANGE_BYTES,
            "{}",
            change.label
        );
    }
}

// ---- an undo that takes several changes

#[test]
fn an_undo_of_several_changes_is_one_step() {
    let mut a = Peer::local("a", 0xa1);
    a.edit(vec![insert(1, None, None, "r")]);
    fill(&mut a, "x");
    a.edit(clear());
    let head = a.replica.state().head;
    let steps = a.replica.state().undo.len();
    for _ in 0..2 {
        let report = a.undo().unwrap();
        let state = a.replica.state();
        assert_eq!(
            report,
            UndoReport { change: Some(state.log.last().unwrap().change.id), held: false, not_undone: vec![] }
        );
        assert_eq!(seen(&a), "xxxxx");
        assert_eq!(a.redo().unwrap().not_undone, []);
        assert_eq!((seen(&a).as_str(), a.redo()), ("-----", None));
    }
    let state = a.replica.state();
    let made: Vec<&str> =
        state.log.iter().skip(head as usize).map(|pulled| pulled.change.label.as_str()).take(2).collect();
    assert_eq!(made, ["undo edit (1/2)", "undo edit (2/2)"]);
    assert_within_limits(state.log.iter().map(|pulled| &pulled.change));
    assert_eq!(state.undo.iter().filter(|entry| !entry.joined).count(), steps);
    // Down to the bottom and up again, a step at a time.
    for expected in ["xxxxx", "xxxx-", "-----"] {
        a.undo().unwrap();
        assert_eq!(seen(&a), expected);
    }
    a.undo().unwrap();
    assert_eq!((a.optimistic().as_str(), a.undo()), ("-r", None));
    for expected in ["-----", "xxxx-", "xxxxx", "-----"] {
        a.redo().unwrap();
        assert_eq!(seen(&a), expected);
    }
    assert_eq!(a.redo(), None);
}

/// Whatever becomes of the parts meanwhile: nothing, a push lost on the way out or back, everything confirmed, a restart.
#[test]
fn an_undo_of_several_changes_in_every_weather() {
    fn weather(kind: usize, a: &mut Peer, hub: &mut MemoryHub) {
        match kind {
            0 => {}
            1 | 2 => {
                hub.inject("a", if kind == 1 { Fault::LostRequest } else { Fault::LostResponse });
                a.step(hub, None);
            }
            3 => a.sync(hub),
            _ => a.restart(),
        }
    }
    // Every pair of weathers, at every pair of the three moments.
    for kinds in (0..25).map(|n| [n % 5, n / 5, (n % 5 + n / 5) % 5]) {
        let mut hub = MemoryHub::new();
        let (mut a, b) = (Peer::new("a", 0xa1), Peer::new("b", 0xb1));
        a.edit(vec![insert(1, None, None, "r")]);
        fill(&mut a, "x");
        a.sync(&mut hub);
        a.edit(clear());
        weather(kinds[0], &mut a, &mut hub);
        assert_eq!(a.undo().unwrap().not_undone, [], "{kinds:?}");
        assert_eq!(seen(&a), "xxxxx", "{kinds:?}");
        weather(kinds[1], &mut a, &mut hub);
        assert_eq!(a.redo().unwrap().not_undone, [], "{kinds:?}");
        assert_eq!((seen(&a).as_str(), a.redo()), ("-----", None), "{kinds:?}");
        weather(kinds[2], &mut a, &mut hub);
        assert_eq!(a.undo().unwrap().not_undone, [], "{kinds:?}");
        assert_eq!(seen(&a), "xxxxx", "{kinds:?}");
        let mut peers = [a, b];
        quiesce(&mut hub, &mut peers);
        assert_converged(&hub, &peers);
        assert_eq!(seen(&peers[1]), "xxxxx", "{kinds:?}");
        assert!(peers[0].replica.refused().is_empty() && peers[0].replica.notices().is_empty(), "{kinds:?}");
        assert_within_limits(hub.log(DOC).unwrap().iter().map(|pulled| &pulled.change));
        // The step below is still where it was.
        peers[0].undo().unwrap();
        assert_eq!(seen(&peers[0]), "xxxx-", "{kinds:?}");
    }
}

#[test]
fn a_new_edit_clears_all_of_a_step() {
    let mut a = Peer::local("a", 0xa1);
    a.edit(vec![insert(1, None, None, "r")]);
    fill(&mut a, "x");
    a.edit(clear());
    a.undo().unwrap();
    a.edit(vec![set(1, "w", "1m")]);
    assert_eq!(a.redo(), None);
    assert!(a.replica.state().undo.iter().all(|entry| !entry.undone && !entry.joined));
}

/// The server refuses one part of an undo. The other stays a step, and it does not run into the step before.
#[test]
fn a_step_that_loses_a_part() {
    for refused in 0..2 {
        let mut hub = MemoryHub::new();
        let mut a = Peer::new("a", 0xa1);
        a.edit(vec![insert(1, None, None, "r")]);
        fill(&mut a, "x");
        a.edit(clear());
        a.sync(&mut hub);
        a.undo().unwrap();
        let Some(Request::Push(changes)) = a.replica.next_request() else { panic!() };
        assert_eq!(changes.len(), 2);
        let mut results = Vec::new();
        for (at, change) in changes.iter().enumerate() {
            let sequenced = |hub: &mut MemoryHub| hub.push(DOC, std::slice::from_ref(change)).unwrap().remove(0);
            results.push(if at == refused { PushResult::Refused("no".into()) } else { sequenced(&mut hub) });
        }
        a.replica.handle(Response::Pushed(results));
        a.commit();
        a.sync(&mut hub);
        // The inverse of a change starts with that of its last op.
        let left = if refused == 0 { "x----" } else { "-xxxx" };
        assert_eq!(seen(&a), left);
        let undone: Vec<bool> =
            a.replica.state().undo.iter().filter(|entry| entry.undone).map(|entry| entry.joined).collect();
        assert_eq!(undone, [false], "refused {refused}");
        a.redo().unwrap();
        assert_eq!((seen(&a).as_str(), a.redo()), ("-----", None));
        a.undo().unwrap();
        assert_eq!(seen(&a), left);
        a.undo().unwrap();
        assert_eq!(a.replica.state().undo.iter().filter(|entry| entry.undone).count(), 2, "the step below, by itself");
    }
}

// ---- a held undo that grows

/// A clears five fields that B, sequenced first, has filled. A takes that back while it is on its way, so the undo is held,
/// and it seems to have nothing to put back.
fn outgrown() -> (MemoryHub, Peer, Peer, ChangeId) {
    let mut hub = MemoryHub::new();
    let (mut a, mut b) = (Peer::new("a", 0xa1), Peer::new("b", 0xb1));
    a.edit(vec![insert(1, None, None, "r")]);
    a.sync(&mut hub);
    b.sync(&mut hub);
    fill(&mut b, "y");
    a.edit(clear());
    hub.inject("a", Fault::LostRequest);
    a.step(&mut hub, None);
    b.sync(&mut hub);
    let report = a.undo().unwrap();
    assert!(report.held);
    (hub, a, b, report.change.unwrap())
}

#[test]
fn a_held_undo_is_cut_into_changes_when_it_is_released() {
    let (mut hub, mut a, b, undo) = outgrown();
    assert_eq!(labels(&a), ["edit", "undo edit"], "one change until then");
    while a.replica.state().pending[0].waits_for.is_some() || a.replica.state().pending[0].change.id != undo {
        a.step(&mut hub, None).unwrap();
    }
    assert_eq!(labels(&a), ["undo edit (1/2)", "undo edit (2/2)"]);
    let pending = &a.replica.state().pending;
    assert_eq!(pending[1].change.prev, undo);
    assert_within_limits(pending.iter().map(|pending| &pending.change));
    let undone: Vec<bool> =
        a.replica.state().undo.iter().filter(|entry| entry.undone).map(|entry| entry.joined).collect();
    assert_eq!(undone, [false, true], "still one step");
    assert_eq!(seen(&a), "yyyyy");
    let mut peers = [a, b];
    quiesce(&mut hub, &mut peers);
    let log = assert_converged(&hub, &peers);
    assert_eq!(seen(&peers[1]), "yyyyy");
    let sequenced: BTreeSet<ChangeId> = log.changes.iter().map(|change| change.id).collect();
    assert!(sequenced.contains(&undo) && peers[0].replica.refused().is_empty());
    assert!(peers[0].replica.state().mine.contains(&log.changes.last().unwrap().id), "the added part is A's own");
    peers[0].redo().unwrap();
    assert_eq!((seen(&peers[0]).as_str(), peers[0].redo()), ("-----", None));
    peers[0].undo().unwrap();
    assert_eq!(seen(&peers[0]), "yyyyy");
    quiesce(&mut hub, &mut peers);
    assert_converged(&hub, &peers);
}

/// With an edit made behind the undo: it follows on the last part, and there is nothing to redo.
#[test]
fn a_held_undo_is_cut_in_front_of_what_follows() {
    let (mut hub, mut a, b, _) = outgrown();
    let later = a.edit(vec![set(1, "w", "1m")]);
    a.sync(&mut hub);
    let mut peers = [a, b];
    quiesce(&mut hub, &mut peers);
    let log = assert_converged(&hub, &peers);
    let [.., first, second, last] = &log.changes[..] else { panic!() };
    assert_eq!((last.id, last.prev, second.prev), (later, second.id, first.id));
    assert_eq!((seen(&peers[1]).as_str(), peers[0].redo()), ("yyyyy", None));
    peers[0].undo().unwrap();
    assert!(peers[0].replica.optimistic().records[&r(1)].fields["w"].value.is_none());
    assert_eq!(seen(&peers[0]), "yyyyy", "the undo of the later edit alone");
}

// ---- values that no change can put back

/// Somebody's program writes a value over the 64 KiB of a field, in a change that the server takes.
fn oversized(hub: &mut MemoryHub, id: u128) {
    let log = assert_converged(hub, &[]);
    let change = log.change(ChangeId(id), log.head(), vec![set(1, "a", &"z".repeat(100 << 10)), set(1, "b", "2m")]);
    assert_eq!(hub.push(DOC, &[change]).unwrap(), [PushResult::Sequenced(log.head() + 1)]);
}

#[test]
fn an_undo_puts_back_what_it_can_and_names_the_rest() {
    let mut hub = MemoryHub::new();
    let mut a = Peer::new("a", 0xa1);
    a.edit(vec![insert(1, None, None, "r")]);
    a.edit(vec![set(1, "e", "1m")]);
    a.sync(&mut hub);
    oversized(&mut hub, 0xb1);
    a.sync(&mut hub);
    a.edit(vec![reset(1, "a"), reset(1, "b")]);
    a.sync(&mut hub);
    let report = a.undo().unwrap();
    assert!(report.change.is_some());
    assert_eq!((report.not_undone, seen(&a).as_str()), (vec![field_loc("a")], "-2--1"));
    // The step has been taken: the next undo is of the one below, and redo comes back up.
    a.undo().unwrap();
    assert_eq!(seen(&a), "-2---");
    a.redo().unwrap();
    a.redo().unwrap();
    assert_eq!((seen(&a).as_str(), a.redo()), ("----1", None));
    a.sync(&mut hub);
    assert_converged(&hub, &[a]);
}

/// Nothing of it can be put back.
#[test]
fn an_undo_that_cannot_be_made_is_reported_and_left_behind() {
    let mut hub = MemoryHub::new();
    let mut a = Peer::new("a", 0xa1);
    a.edit(vec![insert(1, None, None, "r")]);
    a.edit(vec![set(1, "e", "1m")]);
    a.sync(&mut hub);
    oversized(&mut hub, 0xb1);
    a.sync(&mut hub);
    a.edit(vec![reset(1, "a")]);
    a.sync(&mut hub);
    assert_eq!(a.undo(), Some(UndoReport { change: None, held: false, not_undone: vec![field_loc("a")] }));
    assert_eq!(seen(&a), "-2--1");
    a.undo().unwrap();
    assert_eq!(seen(&a), "-2---");
    a.redo().unwrap();
    assert_eq!(
        a.redo(),
        Some(UndoReport { change: None, held: false, not_undone: vec![] }),
        "there is nothing to do again"
    );
    assert_eq!((seen(&a).as_str(), a.redo()), ("-2--1", None));
    a.sync(&mut hub);
    assert_converged(&hub, &[a]);
}

/// The same limit met by one's own value: every byte of it takes six in the encoding, so that it fits a change as it is and
/// not behind a guard.
#[test]
fn a_value_that_does_not_fit_behind_a_guard() {
    let text = |bytes: usize| "\u{1}".repeat(bytes);
    let fits = |bytes: usize| {
        let mut a = Peer::local("a", 0xa1);
        a.edit(vec![insert(1, None, None, "r"), set(1, "w", &text(bytes))]);
        a.edit(vec![set(1, "w", &text(bytes))]);
        a.replica.refused().is_empty()
    };
    let most = (1..=MAX_CHANGE_BYTES / 6).rev().find(|bytes| fits(*bytes)).unwrap();
    let mut a = Peer::local("a", 0xa1);
    a.edit(vec![insert(1, None, None, "r")]);
    a.edit(vec![set(1, "a", &text(most))]);
    a.edit(vec![reset(1, "a"), set(1, "b", "1m")]);
    let report = a.undo().unwrap();
    assert_eq!((report.change.is_some(), report.not_undone), (true, vec![field_loc("a")]));
    assert!(a.replica.optimistic().records[&r(1)].fields["b"].value.is_none());
    a.undo().unwrap();
    a.undo().unwrap();
    assert_eq!((a.optimistic().as_str(), a.undo()), ("-r", None));
}

/// The undo is held and only its release shows that a value is too large. The author has been told that it was undone, so
/// they are told now that it was not.
#[test]
fn a_released_undo_that_cannot_be_made_is_refused() {
    let mut hub = MemoryHub::new();
    let (mut a, b) = (Peer::new("a", 0xa1), Peer::new("b", 0xb1));
    a.edit(vec![insert(1, None, None, "r")]);
    a.sync(&mut hub);
    a.edit(vec![reset(1, "a"), reset(1, "b")]);
    hub.inject("a", Fault::LostRequest);
    a.step(&mut hub, None);
    oversized(&mut hub, 0xc1);
    let undo = a.undo().unwrap().change.unwrap();
    let later = a.edit(vec![set(1, "e", "1m")]);
    let mut peers = [a, b];
    quiesce(&mut hub, &mut peers);
    let log = assert_converged(&hub, &peers);
    assert_eq!(log.changes[log.changes.len() - 2..].iter().map(|change| change.id).collect::<Vec<_>>(), [undo, later]);
    assert_eq!(seen(&peers[1]), "-2--1");
    let [refused] = peers[0].replica.refused() else { panic!() };
    assert_eq!(refused.change.label, "undo edit");
    assert!(refused.reason.starts_with("E-FIELD-TOO-LARGE"), "{}", refused.reason);
    assert_eq!(
        refused.change.ops.iter().filter_map(Op::target).collect::<Vec<_>>(),
        [(r(1), SlotName::Field("a".into()))]
    );
    let told = Notice::Refused { change: refused.change.id, reason: refused.reason.clone() };
    assert!(peers[0].replica.notices().contains(&told));
}

// ---- a change that does nothing at present

/// A's move is a cycle over what B did, so its undo has nothing to do. Then B takes theirs back before A's move arrives, and
/// the move has its effect after all. It was undone all the same.
#[test]
fn the_undo_of_a_change_that_does_nothing_yet() {
    for settled in [false, true] {
        let mut hub = MemoryHub::new();
        let (mut a, mut b) = (Peer::new("a", 0xa1), Peer::new("b", 0xb1));
        a.edit(vec![group(1, None, None, "g"), group(2, None, Some(1), "h")]);
        a.sync(&mut hub);
        b.sync(&mut hub);
        b.edit(vec![mv(1, Some(2), None)]);
        b.sync(&mut hub);
        a.edit(vec![mv(2, Some(1), None)]);
        hub.inject("a", Fault::LostRequest);
        a.step(&mut hub, None);
        // A pulls, and the push is lost once more.
        a.replica.handle(Response::Head(Head { seq: 2, format: OP_FORMAT }));
        a.step(&mut hub, None);
        assert_eq!((a.optimistic().as_str(), a.replica.state().head), ("h[g]", 2));
        let report = a.undo().unwrap();
        assert!(report.held && report.not_undone.is_empty());
        assert!(a.replica.state().pending[1].change.ops.is_empty());
        if settled {
            b.undo().unwrap();
            b.sync(&mut hub);
        }
        let mut peers = [a, b];
        quiesce(&mut hub, &mut peers);
        let log = assert_converged(&hub, &peers);
        assert_eq!(log.changes.last().unwrap().id, report.change.unwrap());
        assert_eq!(peers[1].confirmed(), if settled { "g h" } else { "h[g]" });
        // And it can be done again, where there is something to do.
        peers[0].redo().unwrap();
        assert_eq!(peers[0].optimistic(), if settled { "g[h]" } else { "h[g]" });
    }
}

#[test]
fn redo_of_the_undo_of_a_sent_change_that_did_nothing() {
    let mut hub = MemoryHub::new();
    let mut a = Peer::new("a", 0xa1);
    a.edit(vec![insert(1, None, None, "r")]);
    a.sync(&mut hub);
    a.edit(vec![del(7)]);
    hub.inject("a", Fault::LostRequest);
    a.step(&mut hub, None);
    let before = a.replica.state().clone();
    a.undo().unwrap();
    a.redo().unwrap();
    assert_eq!((&a.replica.state().undo, &a.replica.state().pending), (&before.undo, &before.pending));
    a.undo().unwrap();
    a.undo().unwrap();
    assert_eq!((a.optimistic().as_str(), a.undo()), ("-r", None));
    a.sync(&mut hub);
    assert_converged(&hub, &[a]);
}

// ---- attaching

/// An undo of several changes is queued again as those changes, and each waits for what they undo together.
#[test]
fn case_14_an_undo_of_several_changes_is_attached() {
    let mut a = Peer::local("a", 0xa1);
    a.edit(vec![insert(1, None, None, "r")]);
    fill(&mut a, "x");
    let cleared = a.edit(clear());
    a.undo().unwrap();
    let undone = a.edit(vec![set(1, "w", "1m")]);
    let before: Vec<Change> = a.replica.state().log.iter().map(|pulled| pulled.change.clone()).collect();
    let mut copy = a.copy("copy", 0xc1);

    // Alone, it comes back from the server as it was.
    let mut hub = MemoryHub::new();
    a.attach();
    let waits: Vec<Option<ChangeId>> = a.replica.state().pending.iter().map(|pending| pending.waits_for).collect();
    assert_eq!(waits, [None, None, None, None, Some(cleared), Some(cleared), None]);
    assert_eq!(seen(&a), "xxxxx");
    a.sync(&mut hub);
    let after = hub.log(DOC).unwrap();
    for (before, after) in before.iter().zip(&after) {
        assert_eq!((before.id, &before.label, before.prev), (after.change.id, &after.change.label, after.change.prev));
        assert!(before.ops == after.change.ops, "{}", before.label);
    }
    assert_eq!((after.len(), after.last().unwrap().change.id), (before.len(), undone));

    // The copy has the same changes, and they are sequenced once.
    copy.attach();
    copy.edit(vec![set(1, "h", "1m")]);
    let mut peers = [a, copy];
    quiesce(&mut hub, &mut peers);
    let log = assert_converged(&hub, &peers);
    assert_eq!(log.changes.len(), before.len() + 1);
    assert!(peers.iter().all(|peer| peer.replica.refused().is_empty() && peer.replica.notices().is_empty()));
}

/// The same with a first part that is as full as it can be: it is cut again in the same place.
#[test]
fn case_14_an_attached_undo_is_cut_where_it_was() {
    let with = |bytes: usize| {
        let mut a = Peer::local("a", 0xa1);
        a.edit(vec![insert(1, None, None, "r")]);
        for (key, bytes) in KEYS.iter().zip([60 << 10, bytes, MAX_FIELD_BYTES, MAX_FIELD_BYTES, MAX_FIELD_BYTES]) {
            a.edit(vec![set(1, key, &"x".repeat(bytes))]);
        }
        a.edit(clear());
        a.undo().unwrap();
        a
    };
    let ops = |a: &Peer| -> Vec<usize> {
        a.replica.state().log.iter().skip(7).map(|pulled| pulled.change.ops.len()).collect()
    };
    // The most that `b` can hold with four values in the first part.
    let (mut good, mut bad) = (60 << 10, MAX_FIELD_BYTES);
    assert_eq!((ops(&with(good)), ops(&with(bad))), (vec![4, 1], vec![3, 2]));
    while bad - good > 1 {
        let middle = (good + bad) / 2;
        *(if ops(&with(middle)) == [4, 1] { &mut good } else { &mut bad }) = middle;
    }
    let mut a = with(good);
    let mut hub = MemoryHub::new();
    a.attach();
    a.sync(&mut hub);
    assert_converged(&hub, std::slice::from_ref(&a));
    assert_eq!((ops(&a), seen(&a).as_str()), (vec![4, 1], "xxxxx"));
    assert!(a.replica.refused().is_empty());
}

/// Somebody else's values were there first, larger than those the undo was made for. What the changes it has cannot hold is
/// refused, for their ids and their number are those of every copy.
#[test]
fn case_14_an_attached_undo_that_grows() {
    let mut hub = MemoryHub::new();
    let mut a = Peer::local("a", 0xa1);
    a.edit(vec![insert(1, None, None, "r")]);
    let mut b = a.copy("b", 0xb1);
    a.edit(clear());
    let undo = a.undo().unwrap().change.unwrap();
    fill(&mut b, "y");
    b.attach();
    b.sync(&mut hub);
    a.attach();
    let mut peers = [a, b];
    quiesce(&mut hub, &mut peers);
    let log = assert_converged(&hub, &peers);
    assert_eq!(log.changes.last().unwrap().id, undo);
    let back = seen(&peers[1]);
    assert_eq!(back.matches('y').count(), 4, "{back}");
    let [refused] = peers[0].replica.refused() else { panic!() };
    assert_eq!(refused.change.ops.len(), 1);
    assert_within_limits(&log.changes);
}

/// A redo that waits for an attached undo gets what that undo did, no more and no less.
#[test]
fn case_14_a_redo_of_an_attached_undo_of_several_changes() {
    let mut hub = MemoryHub::new();
    let mut a = Peer::local("a", 0xa1);
    a.edit(vec![insert(1, None, None, "r")]);
    fill(&mut a, "x");
    a.edit(clear());
    a.undo().unwrap();
    a.attach();
    let report = a.redo().unwrap();
    assert!(report.held && report.not_undone.is_empty());
    assert_eq!((seen(&a).as_str(), a.redo()), ("-----", None));
    let mut peers = [a, Peer::new("b", 0xb1)];
    quiesce(&mut hub, &mut peers);
    assert_converged(&hub, &peers);
    assert_eq!(seen(&peers[1]), "-----");
    peers[0].undo().unwrap();
    assert_eq!(seen(&peers[0]), "xxxxx");
}

// ---- the queue

/// A change over every limit at the head of the queue, as a file of an earlier program may hold one: it is sent, refused and
/// set aside, and what is behind it goes on.
#[test]
fn a_pending_change_larger_than_a_push_is_refused_and_the_queue_goes_on() {
    let mut hub = MemoryHub::new();
    let mut a = Peer::new("a", 0xa1);
    a.edit(vec![insert(1, None, None, "r")]);
    a.sync(&mut hub);
    let huge = a.edit(vec![note(1, "n")]);
    let later = a.edit(vec![set(1, "w", "1m")]);
    a.file.state.pending[0].change.ops = vec![note(1, &"n".repeat(MAX_PUSH_BYTES))];
    a.restart();
    let Some(Request::Head) = a.replica.next_request() else { panic!() };
    a.replica.handle(Response::Head(Head { seq: 1, format: OP_FORMAT }));
    let Some(Request::Push(changes)) = a.replica.next_request() else { panic!() };
    assert_eq!(changes.iter().map(|change| change.id).collect::<Vec<_>>(), [huge], "alone");
    let answer = hub.push(DOC, &changes).unwrap();
    a.replica.handle(Response::Pushed(answer));
    a.commit();
    assert_eq!(a.replica.refused().iter().map(|refused| refused.change.id).collect::<Vec<_>>(), [huge]);
    a.sync(&mut hub);
    assert_eq!(hub.log(DOC).unwrap().last().unwrap().change.id, later);
    assert_converged(&hub, &[a]);
}

/// Text that did not decode is no op to make a change of: a string that holds good ops would be read as those.
#[test]
fn an_edit_of_undecoded_text_is_refused() {
    let mut a = Peer::new("a", 0xa1);
    let text = String::from_utf8(encode_ops(&[insert(1, None, None, "r")])).unwrap();
    let id = a.edit(vec![Op::Undecodable(text)]);
    assert_eq!((a.replica.refused()[0].change.id, a.replica.state().pending.len()), (id, 0));
}
