//! Undo and redo as changes made of guarded ops (10.3), and the fixed vectors of 10.7 case 6. The sequences are also
//! conformance vectors in `tests/vectors/undo.json`.

mod doc_support;

use doc_support::*;
use orbit_core::doc::undo::not_undone;
use orbit_core::doc::*;
use orbit_core::ids::*;

/// The undo stack of one author, as a replica keeps it: undoing an entry leaves its redo in its place, and the reverse.
struct Author {
    done: Vec<Vec<Op>>,
    undone: Vec<Vec<Op>>,
}

#[derive(Clone)]
enum Step {
    Edit(Op),
    Undo,
    Redo,
}
use Step::*;

impl Author {
    fn new() -> Author {
        Author { done: vec![], undone: vec![] }
    }

    fn take(&mut self, log: &mut Log, step: &Step) {
        match step {
            Edit(op) => {
                self.undone.clear();
                self.done.push(log.commit(vec![op.clone()]).inverse.clone());
            }
            Undo => {
                let ops = self.done.pop().unwrap();
                self.undone.push(log.commit(ops).inverse.clone());
            }
            Redo => {
                let ops = self.undone.pop().unwrap();
                self.done.push(log.commit(ops).inverse.clone());
            }
        }
    }
}

const FOREIGN: ChangeId = ChangeId(0xf);

/// Runs the steps with a foreign change before step `at`, or none, and gives the picture after every change.
fn trace(base: &[Op], steps: &[Step], foreign: Option<(usize, &Op)>) -> (Log, Vec<String>) {
    let mut log = Log::of(vec![base.to_vec()]);
    let mut author = Author::new();
    let mut seen = Vec::new();
    for at in 0..=steps.len() {
        if let Some((_, op)) = foreign.filter(|(position, _)| *position == at) {
            log.fold(log.change(FOREIGN, log.head(), vec![op.clone()]));
            seen.push(outline(&log.doc));
        }
        if let Some(step) = steps.get(at) {
            author.take(&mut log, step);
            seen.push(outline(&log.doc));
        }
    }
    (log, seen)
}

/// Two writes of one slot, undo, undo, redo, redo, with a foreign write F at every position. `0` is the content before,
/// `1` and `2` the two writes. An undo or a redo acts exactly when the slot is as its author left it.
const TWO_WRITES: [(Option<usize>, &str); 8] = [
    (None, "121012"),
    (Some(0), "F121F12"),
    (Some(1), "1F2FFF2"),
    (Some(2), "12FFFFF"),
    (Some(3), "121FFFF"),
    (Some(4), "1210FFF"),
    (Some(5), "12101FF"),
    (Some(6), "121012F"),
];

/// `g h k a`: three groups and a wall.
fn base() -> Vec<Op> {
    vec![group(1, None, None, "g"), group(2, None, Some(1), "h"), group(3, None, Some(2), "k"), insert(4, None, Some(3), "a")]
}

/// For each kind of slot: the writes 1, 2 and F, and the pictures of 0, 1, 2 and F.
fn slots() -> Vec<(&'static str, [Op; 3], [&'static str; 4])> {
    vec![
        ("field", [set(4, "w", "1m"), set(4, "w", "2m"), set(4, "w", "9m")], ["g h k a", "g h k a{w=1m}", "g h k a{w=2m}", "g h k a{w=9m}"]),
        ("name", [name(4, "p"), name(4, "q"), name(4, "z")], ["g h k a", "g h k p", "g h k q", "g h k z"]),
        ("note", [note(4, "p"), note(4, "q"), note(4, "z")], ["g h k a", "g h k a\"p\"", "g h k a\"q\"", "g h k a\"z\""]),
        ("place", [mv(4, Some(1), None), mv(4, Some(2), None), mv(4, Some(3), None)], ["g h k a", "g[a] h k", "g h[a] k", "g h k[a]"]),
    ]
}

fn two_writes([first, second, _]: &[Op; 3]) -> Vec<Step> {
    vec![Edit(first.clone()), Edit(second.clone()), Undo, Undo, Redo, Redo]
}

#[test]
fn set_set_undo_undo_redo_redo_with_a_foreign_write_at_every_position() {
    for (slot, ops, pictures) in slots() {
        for (position, expected) in TWO_WRITES {
            let (_, seen) = trace(&base(), &two_writes(&ops), position.map(|at| (at, &ops[2])));
            let expected: Vec<&str> =
                expected.chars().map(|c| pictures["012F".find(c).unwrap()]).collect();
            assert_eq!(seen, expected, "{slot}, foreign write at {position:?}");
        }
    }
}

/// The deleted flag has two contents only, so its sequence is an insert and a delete.
#[test]
fn insert_delete_undo_undo_redo_redo_with_a_foreign_restore_at_every_position() {
    let steps = [Edit(insert(5, None, None, "n")), Edit(del(5)), Undo, Undo, Redo, Redo];
    let table: [(Option<usize>, [&str; 7]); 7] = [
        (None, ["n", "-n", "n", "-n", "n", "-n", ""]),
        (Some(1), ["n", "n", "-n", "n", "n", "n", "-n"]),
        (Some(2), ["n", "-n", "n", "n", "n", "n", "n"]),
        (Some(3), ["n", "-n", "n", "n", "n", "n", "n"]),
        (Some(4), ["n", "-n", "n", "-n", "n", "n", "n"]),
        (Some(5), ["n", "-n", "n", "-n", "n", "n", "n"]),
        (Some(6), ["n", "-n", "n", "-n", "n", "-n", "n"]),
    ];
    for (position, expected) in table {
        let foreign = restore(5);
        let (_, seen) = trace(&[], &steps, position.map(|at| (at, &foreign)));
        assert_eq!(seen, expected[..seen.len()], "foreign restore at {position:?}");
    }
}

/// "Set, set, undo, undo returns to the start": content and writers both, whichever slot it is.
#[test]
fn undoing_everything_returns_to_the_start() {
    for (slot, ops, _) in slots() {
        let start = Log::of(vec![base()]).doc;
        let (log, _) = trace(&base(), &two_writes(&ops)[..4], None);
        assert_eq!(untouched(&log.doc), untouched(&start), "{slot}");
        // The toucher is not put back: the slot still says that something happened.
        let slot = ops[0].target().unwrap().1;
        assert_eq!(log.doc.records[&r(4)].slot(&slot).touched, c(5));
        assert_ne!(state_digest_of(&log.doc), state_digest_of(&start));
    }
}

fn state_digest_of(doc: &Document) -> [u8; 32] {
    encode::state_digest(doc)
}

#[test]
fn undo_vectors() {
    let mut vectors = Vec::new();
    for (slot, ops, _) in slots() {
        for (position, _) in TWO_WRITES {
            let (log, _) = trace(&base(), &two_writes(&ops), position.map(|at| (at, &ops[2])));
            let at = position.map_or("none".into(), |at| at.to_string());
            vectors.push(vector(&format!("{slot}/foreign_{at}"), "10.7 case 6: set, set, undo, undo, redo, redo", &log));
        }
    }
    let steps = [Edit(insert(5, None, None, "n")), Edit(del(5)), Undo, Undo, Redo, Redo];
    vectors.push(vector("insert_delete", "10.7 case 6: insert, delete, undo, undo", &trace(&[], &steps, None).0));
    vectors.push(vector("move_back_past_the_suffix", "the undo of a Move that caused a rename", &suffix_log()));
    check_vectors("undo.json", vectors);
}

/// The exact ops of 10.3, for each op.
#[test]
fn the_inverse_of_each_op() {
    let inverse = |setup: Vec<Vec<Op>>, op: Op| Log::of([vec![base()], setup, vec![vec![op]]].concat()).last().inverse.clone();
    let nil = ChangeId::NIL;
    let was_set = || vec![vec![set(4, "w", "1m")]];
    assert_eq!(inverse(vec![], insert(5, None, None, "n")), [guard(c(2), del(5), nil)]);
    assert_eq!(inverse(vec![], set(4, "w", "1m")), [guard(c(2), reset(4, "w"), nil)]);
    assert_eq!(inverse(was_set(), set(4, "w", "2m")), [guard(c(3), set(4, "w", "1m"), c(2))]);
    assert_eq!(inverse(was_set(), reset(4, "w")), [guard(c(3), set(4, "w", "1m"), c(2))]);
    assert_eq!(inverse(vec![], name(4, "p")), [guard(c(2), name(4, "a"), c(1))]);
    assert_eq!(inverse(vec![], unname(4)), [guard(c(2), name(4, "a"), c(1))]);
    assert_eq!(inverse(vec![], note(4, "p")), [guard(c(2), Op::SetNote { id: r(4), note: None }, c(1))]);
    assert_eq!(inverse(vec![], mv(4, Some(1), None)), [guard(c(2), mv(4, None, Some(3)), c(1))]);
    assert_eq!(inverse(vec![], mv(1, None, Some(3))), [guard(c(2), mv(1, None, None), c(1))]);
    assert_eq!(inverse(vec![], del(4)), [guard(c(2), restore(4), c(1))]);
    assert_eq!(inverse(vec![vec![del(4)]], restore(4)), [guard(c(3), del(4), c(2))]);
    // A flag that was already so is handed back as it was found.
    assert_eq!(inverse(vec![vec![del(4)]], del(4)), [guard(c(3), del(4), c(2))]);
    assert_eq!(inverse(vec![], restore(4)), [guard(c(2), restore(4), c(1))]);
    // The inverse of an undo is the redo: expect the old writer, stamp the change that is done again.
    let undo = guard(c(2), reset(4, "w"), nil);
    assert_eq!(inverse(was_set(), undo), [guard(nil, set(4, "w", "1m"), c(2))]);
    // An op that did nothing has none.
    assert_eq!(inverse(vec![], set(99, "w", "1m")), []);
    assert_eq!(inverse(was_set(), guard(c(1), set(4, "w", "2m"), nil)), []);
}

#[test]
fn the_inverse_of_a_change_starts_with_its_last_op() {
    let mut log = Log::of(vec![base()]);
    let undo = log.commit(vec![set(4, "w", "1m"), set(4, "w", "2m"), del(4)]).inverse.clone();
    assert_eq!(undo, [guard(c(2), restore(4), c(1)), guard(c(2), set(4, "w", "1m"), c(2)), guard(c(2), reset(4, "w"), ChangeId::NIL)]);
    log.commit(undo);
    assert_eq!(outline(&log.doc), "g h k a");
}

/// "Undoing the op undoes the rename": name and flag, or name and place, both return.
#[test]
fn undoing_an_op_undoes_the_renames_it_forced() {
    // A subtree whose root and whose inner scope both collide when it comes back.
    let setup = vec![
        vec![group(1, None, None, "g"), insert(2, Some(1), None, "x")],
        vec![del(1)],
        vec![insert(3, Some(1), None, "x"), insert(4, None, None, "g")],
    ];
    let before = Log::of(setup.clone()).doc;
    for (op, after, back) in [
        (restore(1), "g g_2[x x_2]", "g -g[x x]"),
        (mv(2, None, None), "x g -g[x]", "g -g[x x]"),
    ] {
        let mut log = Log::of(setup.clone());
        let undo = log.commit(vec![op]).inverse.clone();
        assert_eq!(outline(&log.doc), after);
        log.commit(undo);
        assert_eq!(outline(&log.doc), back);
        assert_eq!(untouched(&log.doc), untouched(&before));
    }
}

/// `a` moves from a group that also has an `a_2` to one that has an `a`, and becomes `a_2` there. Going back with that
/// name it would be renamed again by the undo itself, and the guard on its name would then fail.
fn suffix_log() -> Log {
    let mut log = Log::of(vec![vec![
        group(1, None, None, "g"),
        insert(2, Some(1), None, "a"),
        insert(3, Some(1), Some(2), "a_2"),
        group(4, None, Some(1), "h"),
        insert(5, Some(4), None, "a"),
    ]]);
    let undo = log.commit(vec![mv(2, Some(4), None)]).inverse.clone();
    let redo = log.commit(undo).inverse.clone();
    log.commit(redo);
    log
}

#[test]
fn a_move_that_was_renamed_goes_back_past_the_suffix() {
    let log = suffix_log();
    let pictures: Vec<String> =
        (1..=4).map(|n| outline(&Log::of(log.changes[..n].iter().map(|change| change.ops.clone()).collect()).doc)).collect();
    assert_eq!(pictures, ["g[a a_2] h[a]", "g[a_2] h[a_2 a]", "g[a a_2] h[a]", "g[a_2] h[a_2 a]"]);
    assert_eq!(
        log.folded[1].applied.inverse,
        [guard(c(2), unname(2), c(2)), guard(c(2), mv(2, Some(1), None), c(1)), guard(c(2), name(2, "a"), c(1))]
    );
    for undone in &log.folded[2..] {
        assert!(undone.applied.adjusted.iter().all(|(_, how)| matches!(how, Adjustment::Replaced(_))));
    }
}

#[test]
fn an_undo_whose_old_name_was_taken_since_is_renamed_and_redone() {
    let mut log = Log::of(vec![base()]);
    let undo = log.commit(vec![del(4)]).inverse.clone();
    log.fold(log.change(FOREIGN, log.head(), vec![insert(5, None, Some(4), "a")]));
    let redo = log.commit(undo).inverse.clone();
    assert_eq!(outline(&log.doc), "g h k a_2 a");
    log.commit(redo);
    assert_eq!(outline(&log.doc), "g h k -a a");
}

/// "1 of 3 edits not undone: `shell.thickness` was changed after yours".
#[test]
fn a_partly_undone_change_names_what_stayed() {
    let mut log = Log::of(vec![base()]);
    let undo = log.commit(vec![set(4, "thickness", "1m"), set(4, "height", "3m"), name(4, "shell")]).inverse.clone();
    log.fold(log.change(FOREIGN, log.head(), vec![set(4, "thickness", "2m")]));
    log.commit(undo.clone());
    assert_eq!(outline(&log.doc), "g h k a{thickness=2m}");
    let loc = Loc { record: r(4), field: Some("thickness".into()), tokens: None };
    assert_eq!(not_undone(&undo, log.last()), [loc]);
}

#[test]
fn each_slot_that_stayed_is_named_once() {
    let mut log = suffix_log();
    let undo = log.last().inverse.clone();
    // Someone else names it: the guards before and after the move back both fail, over one slot.
    log.fold(log.change(FOREIGN, log.head(), vec![name(2, "z")]));
    log.commit(undo.clone());
    assert_eq!(outline(&log.doc), "g[z a_2] h[a]");
    assert_eq!(not_undone(&undo, log.last()), [Loc { record: r(2), field: None, tokens: None }]);
}

/// A move back that has become a cycle does nothing, and is reported like a failed guard.
#[test]
fn an_undo_that_would_make_a_cycle_is_reported() {
    let mut log = Log::of(vec![vec![group(1, None, None, "g"), group(2, Some(1), None, "h")]]);
    let undo = log.commit(vec![mv(2, None, None)]).inverse.clone();
    log.fold(log.change(FOREIGN, log.head(), vec![mv(1, Some(2), None)]));
    log.commit(undo.clone());
    assert_eq!(log.adjusted(), [Adjustment::Cycle]);
    assert_eq!(outline(&log.doc), "h[g]");
    assert_eq!(not_undone(&undo, log.last()), [Loc { record: r(2), field: None, tokens: None }]);
}

/// "An offline edit, an offline undo and a concurrent foreign write to the same field end with the foreign value",
/// wherever the foreign write is sequenced.
#[test]
fn an_edit_its_undo_and_a_foreign_write_end_with_the_foreign_value() {
    for position in 0..=2 {
        let (log, _) = trace(&base(), &[Edit(set(4, "w", "1m")), Undo], Some((position, &set(4, "w", "9m"))));
        assert_eq!(outline(&log.doc), "g h k a{w=9m}", "foreign write at {position}");
        assert_eq!(log.doc.records[&r(4)].fields["w"].slot.by, FOREIGN);
    }
}
