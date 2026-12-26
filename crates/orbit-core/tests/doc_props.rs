//! Property tests of documents (section 14): `apply` never panics on arbitrary op sequences and leaves names unique in
//! every live scope; undo and redo; canonical encoding; convergence of independent work.
//!
//! `Log::fold` checks at every step the invariants of the document (`Document::check`: `order` against `records`, no
//! cycle, unique names), the running digest against one computed from nothing, the list of records to rewrite, and that a
//! change read back from its own bytes has the same effect.

mod doc_support;

use std::collections::BTreeMap;

use doc_support::*;
use orbit_core::doc::encode::*;
use orbit_core::doc::undo::not_undone;
use orbit_core::doc::*;
use orbit_core::expr::KindRef;
use orbit_core::ids::*;
use proptest::prelude::*;
use proptest::sample::select;

const LONG: &str = "a23456789_123456789_123456789_123456789_123456789_123456789_1234";

/// Few ids, so that ops meet: 1 to 9 get inserted sooner or later.
fn id() -> impl Strategy<Value = u128> {
    1..=9u128
}

fn parent() -> impl Strategy<Value = Option<u128>> {
    prop_oneof![2 => Just(None), 5 => id().prop_map(Some)]
}

fn kind() -> impl Strategy<Value = RecordKind> {
    let wall = KindRef::Builtin("wall".into());
    prop_oneof![
        4 => Just(RecordKind::Block(wall.clone())),
        4 => Just(RecordKind::Group),
        2 => Just(RecordKind::Let),
        2 => Just(RecordKind::For),
        2 => Just(RecordKind::If),
        1 => Just(RecordKind::Else),
        1 => Just(RecordKind::Define),
        1 => Just(RecordKind::Section("void".into())),
        1 => Just(RecordKind::Param),
        1 => Just(RecordKind::Require),
        1 => Just(RecordKind::Defaults(wall)),
        1 => Just(RecordKind::Block(KindRef::Defined(RecordId(1)))),
    ]
}

fn any_name() -> impl Strategy<Value = Option<Sym>> {
    let good = select(vec!["a", "a_2", "a_3", "b", LONG]);
    prop_oneof![
        8 => good.prop_map(|name| Some(name.into())),
        2 => Just(None),
        1 => ".{0,3}".prop_map(|name| Some(name.as_str().into())),
    ]
}

fn key() -> impl Strategy<Value = Sym> {
    let good = select(vec!["w", "h", "@00000000000000000000000001"]);
    prop_oneof![8 => good.prop_map(Sym::from), 1 => ".{0,3}".prop_map(|key| key.as_str().into())]
}

fn value() -> impl Strategy<Value = Option<String>> {
    prop::option::of(prop_oneof![4 => "[1-9]m", 1 => ".{0,4}"])
}

fn write() -> impl Strategy<Value = Op> {
    prop_oneof![
        2 => (id(), key(), value()).prop_map(|(id, field, value)| Op::SetField { id: r(id), field, value: value.map(|text| src(&text)) }),
        3 => (id(), any_name()).prop_map(|(id, name)| Op::SetName { id: r(id), name }),
        1 => (id(), value()).prop_map(|(id, note)| Op::SetNote { id: r(id), note }),
        4 => (id(), parent(), prop::option::of(id())).prop_map(|(id, parent, after)| mv(id, parent, after)),
        2 => id().prop_map(del),
        3 => id().prop_map(restore),
    ]
}

fn insertion() -> impl Strategy<Value = Op> {
    let fields = prop::collection::btree_map(key(), "[1-9]m", 0..3);
    (id(), parent(), prop::option::of(id()), kind(), any_name(), fields, value()).prop_map(
        |(id, parent, after, kind, name, fields, note)| {
            let fields: BTreeMap<Sym, _> = fields.into_iter().map(|(key, text)| (key, src(&text))).collect();
            Op::Insert { id: r(id), parent: parent.map(r), after: after.map(r), kind, name, fields, note }
        },
    )
}

fn op() -> impl Strategy<Value = Op> {
    // Changes are c(1), c(2), …; a guard names one of the first few or the nil id, and so holds now and then.
    let change = || prop_oneof![1 => Just(ChangeId::NIL), 6 => (1..=8u128).prop_map(c)];
    prop_oneof![
        6 => insertion(),
        8 => write(),
        4 => (change(), write(), change()).prop_map(|(expect, op, stamp)| guard(expect, op, stamp)),
    ]
}

/// Now and then a change that does not decode.
fn change_ops() -> impl Strategy<Value = Vec<Op>> {
    let bad = prop_oneof![
        insertion().prop_map(|op| guard(c(1), op, c(1))),
        write().prop_map(|op| guard(c(1), guard(c(1), op, c(1)), c(1))),
        ".{0,3}".prop_map(|word| insert_kind(9, None, None, RecordKind::Section((word + " ").as_str().into()), "")),
    ];
    prop_oneof![
        20 => prop::collection::vec(op(), 0..5),
        1 => (prop::collection::vec(op(), 0..2), bad).prop_map(|(mut ops, bad)| { ops.push(bad); ops }),
        1 => ".{0,5}".prop_map(|text| vec![Op::Undecodable(text)]),
    ]
}

/// A tree of records to work on: each stands under an earlier one or at the root, wherever its kind may.
fn tree() -> impl Strategy<Value = Vec<Op>> {
    let container = select(vec![RecordKind::Group, RecordKind::Group, RecordKind::For, RecordKind::If, RecordKind::Define]);
    let one = (prop_oneof![3 => container, 2 => kind()], any_name(), any::<prop::sample::Index>());
    prop::collection::vec(one, 3..9).prop_map(|records| {
        let one = |(at, (kind, name, under)): (usize, (RecordKind, Option<Sym>, prop::sample::Index))| {
            let (id, under) = (at as u128 + 1, under.index(at + 1) as u128);
            let op = insert_kind(id, (under > 0).then_some(under), None, kind, "");
            match op {
                Op::Insert { id, parent, after, kind, fields, note, .. } => {
                    Op::Insert { id, parent, after, kind, name, fields, note }
                }
                other => other,
            }
        };
        records.into_iter().enumerate().map(one).collect()
    })
}

/// Most histories start with a tree, some with nothing.
fn history(length: usize) -> impl Strategy<Value = Vec<Vec<Op>>> {
    let tree = prop_oneof![6 => tree(), 1 => Just(Vec::new())];
    (tree, prop::collection::vec(change_ops(), 0..length))
        .prop_map(|(tree, changes)| [vec![tree], changes].concat())
}

/// The slots whose writer an undo of `change` finds in place, with their content before and who wrote it then.
fn restorable(before: &Document, now: &Document, change: ChangeId, ops: &[Op]) -> Vec<(RecordId, SlotName, Option<Op>, ChangeId)> {
    let mut found = Vec::new();
    for (id, slot) in ops.iter().filter_map(Op::target) {
        // Names can be forced and moves refused; the other slots come back whatever else happened.
        let plain = matches!(slot, SlotName::Field(_) | SlotName::Note | SlotName::Live);
        let (Some(old), Some(record)) = (before.records.get(&id), now.records.get(&id)) else { continue };
        if plain && record.slot(&slot).by == change {
            found.push((id, slot.clone(), before.write_back(id, &slot), old.slot(&slot).by));
        }
    }
    found
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1500, failure_persistence: None, ..ProptestConfig::default() })]

    /// 10.7 case 8. The checks are in `Log::fold`.
    #[test]
    fn apply_is_total(changes in history(14)) {
        Log::of(changes);
    }

    /// 10.2: "convergence is by construction": the same log gives the same state, bytes and hashes.
    #[test]
    fn apply_is_deterministic(changes in history(8)) {
        let (one, two) = (Log::of(changes.clone()), Log::of(changes));
        prop_assert_eq!(encode_document(&one.doc), encode_document(&two.doc));
        prop_assert_eq!(one.hashes, two.hashes);
    }

    /// 10.7 case 2: whatever happens later, a record that was inserted exists.
    #[test]
    fn nothing_inserted_is_ever_lost(changes in history(10)) {
        let mut log = Log::new();
        let mut known: Vec<RecordId> = Vec::new();
        for ops in changes {
            log.commit(ops);
            prop_assert!(known.iter().all(|id| log.doc.records.contains_key(id)));
            known = log.doc.records.keys().copied().collect();
        }
    }

    /// 10.3: undoing a change puts back the content and the writers of before, and redoing it those of after.
    #[test]
    fn undo_and_redo_restore_the_state(changes in history(10), ops in change_ops()) {
        let mut log = Log::of(changes);
        let before = log.doc.clone();
        let undo = log.commit(ops).inverse.clone();
        let after = log.doc.clone();

        let redo = log.commit(undo.clone()).inverse.clone();
        prop_assert_eq!(undone_to(&log.doc, &before), untouched(&before));
        prop_assert!(not_undone(&undo, log.last()).is_empty());

        let again = log.commit(redo).inverse.clone();
        prop_assert_eq!(untouched(&log.doc), untouched(&after));
        prop_assert_eq!(state_digest(&untouched(&log.doc)), state_digest(&untouched(&after)));
        prop_assert_eq!(again, undo);
    }

    /// 10.3: undoing down a whole stack returns to the start, and redoing up it to the end.
    #[test]
    fn a_stack_unwinds_and_rewinds(base in history(5), edits in prop::collection::vec(change_ops(), 1..6)) {
        let mut log = Log::of(base);
        let before = log.doc.clone();
        let mut stack = Vec::new();
        for ops in edits {
            stack.push(log.commit(ops).inverse.clone());
        }
        let after = log.doc.clone();
        let mut redos = Vec::new();
        for undo in stack.into_iter().rev() {
            redos.push(log.commit(undo).inverse.clone());
        }
        prop_assert_eq!(undone_to(&log.doc, &before), untouched(&before));
        for redo in redos.into_iter().rev() {
            log.commit(redo);
        }
        prop_assert_eq!(untouched(&log.doc), untouched(&after));
    }

    /// 10.7 case 6: an undo restores every slot no one else has written since, and leaves the others alone.
    #[test]
    fn undo_restores_what_nobody_else_wrote(base in history(6), ops in prop::collection::vec(write(), 1..5), foreign in history(4)) {
        let mut log = Log::of(base);
        let before = log.doc.clone();
        let mine = c(log.head() as u128 + 1);
        let undo = log.commit(ops.clone()).inverse.clone();
        for ops in foreign {
            log.commit(ops);
        }
        let now = log.doc.clone();
        let expected = restorable(&before, &now, mine, &ops);
        log.commit(undo.clone());
        for (id, slot, content, writer) in expected {
            prop_assert_eq!(log.doc.write_back(id, &slot), content);
            prop_assert_eq!(log.doc.records[&id].slot(&slot).by, writer);
        }
        for (id, slot) in undo.iter().filter_map(Op::target) {
            let written_since = now.records[&id].slot(&slot).by != mine;
            // What the undo makes live again may bring a name that is taken by now, whoever gave it.
            let forced = |how: &Adjustment| slot == SlotName::Name && matches!(how, Adjustment::Renamed(renamed, _) if *renamed == id);
            if written_since && !log.adjusted().iter().any(forced) {
                prop_assert_eq!(log.doc.records[&id].slot(&slot), now.records[&id].slot(&slot));
            }
        }
    }

    /// Changes that do not meet converge in every order, to the same bytes: three authors, each in a group of their own.
    #[test]
    fn independent_work_encodes_the_same_in_every_order(
        work in prop::collection::vec(history(5), 3),
        turns in prop::collection::vec(0..3usize, 0..18),
    ) {
        let own = |author: usize, id: RecordId| r(1000 * (author as u128 + 1) + id.0);
        let groups: Vec<Op> = (0..3).map(|author| group(own(author, r(0)).0, None, None, "")).collect();
        let mut queues: Vec<Vec<(ChangeId, Vec<Op>)>> = Vec::new();
        for (author, changes) in work.iter().enumerate() {
            let changes = changes.iter().enumerate().map(|(n, ops)| {
                let ops = ops.iter().map(|op| within(op, &|id| own(author, id))).collect();
                (ChangeId(1000 * (author as u128 + 1) + n as u128), ops)
            });
            queues.push(changes.collect());
        }
        let run = |order: &[usize]| {
            let mut doc = Document::new(DOC);
            let template = Log::new();
            doc.apply(&template.change(c(1), 0, groups.clone()));
            let mut next = [0; 3];
            for author in order.iter().copied().chain([0; 6]).chain([1; 6]).chain([2; 6]) {
                if let Some((id, ops)) = queues[author].get(next[author]) {
                    next[author] += 1;
                    doc.apply(&template.change(*id, 0, ops.clone()));
                }
            }
            doc.check().unwrap();
            doc
        };
        let (one, two) = (run(&[]), run(&turns));
        prop_assert_eq!(encode_document(&one), encode_document(&two));
        prop_assert_eq!(state_hash(&one), state_hash(&two));
        prop_assert_eq!(state_digest(&one), state_digest(&two));
    }

    /// 10.2, "on every replica alike": ops given as a list, or as a string that holds any text, are after a stay in the
    /// store what they were when they arrived. Text that decodes is no string of a change.
    #[test]
    fn the_store_gives_back_the_change_that_arrived(ops in change_ops(), cut in any::<prop::sample::Index>(), byte in any::<u8>(), quoted in any::<bool>(), format in 0..=OP_FORMAT) {
        let mut text = encode_ops(&ops);
        if byte < 128 && !text.is_empty() {
            let at = cut.index(text.len());
            text[at] = byte;
        }
        let text = String::from_utf8_lossy(&text).into_owned();
        let member = if quoted { serde_json::to_string(&text).unwrap() } else { text.clone() };
        let frame = String::from_utf8(encode_change(&Change { format, ..Log::new().change(c(1), 0, vec![]) })).unwrap();
        let decodes = decode_ops(format, text.as_bytes()).is_ok();
        match decode_change(frame.replace("\"ops\":[]", &format!("\"ops\":{member}")).as_bytes()) {
            Ok(change) => {
                prop_assert_eq!(decode_log_ops(change.format, &encode_ops(&change.ops)), Ok(change.ops.clone()));
                prop_assert!(!(quoted && decodes));
            }
            Err(_) if quoted => prop_assert!(decodes),
            Err(_) => prop_assert!(!decodes),
        }
    }

    /// The decoders take any bytes, and what they accept has one spelling.
    #[test]
    fn decoders_take_anything(bytes in prop::collection::vec(any::<u8>(), 0..40), ops in change_ops(), at in any::<prop::sample::Index>(), byte in any::<u8>()) {
        let mut near = encode_change(&Log::new().change(c(1), 0, ops));
        let at = at.index(near.len());
        near[at] = byte;
        for bytes in [bytes, near] {
            if let Ok(change) = decode_change(&bytes) {
                let written = encode_change(&change);
                // Ops that do not decode are written as a string; everything else as it was read.
                prop_assert!(written == bytes || matches!(change.ops[..], [Op::Undecodable(_)]));
                prop_assert_eq!(decode_change(&written), Ok(change));
            }
            if let Ok(ops) = decode_ops(OP_FORMAT, &bytes) {
                prop_assert_eq!(encode_ops(&ops), bytes.clone());
            }
            if let Ok(notice) = decode_notice(&bytes) {
                prop_assert_eq!(encode_notice(&notice), bytes);
            }
        }
    }

    #[test]
    fn record_ids_round_trip(id in any::<u128>()) {
        prop_assert_eq!(RecordId::parse_spelled(&RecordId(id).spelled()), Some(RecordId(id)));
        prop_assert!(is_field_key(&RecordId(id).spelled()) && !is_name(&RecordId(id).spelled()));
    }

    #[test]
    fn record_kinds_have_one_text(text in "(block|defaults|section|group|let|x)?:?@?[a-z0-9_ ]{0,27}") {
        if let Some(kind) = RecordKind::from_text(&text) {
            prop_assert_eq!(kind.to_text(), text);
        }
    }
}

/// The op with every record id mapped, and the root replaced by the author's own group.
fn within(op: &Op, own: &dyn Fn(RecordId) -> RecordId) -> Op {
    let parent_of = |parent: &Option<RecordId>| Some(own(parent.unwrap_or(r(0))));
    match op.clone() {
        Op::Insert { id, parent, after, kind, name, fields, note } => {
            Op::Insert { id: own(id), parent: parent_of(&parent), after: after.map(own), kind, name, fields, note }
        }
        Op::SetField { id, field, value } => Op::SetField { id: own(id), field, value },
        Op::SetName { id, name } => Op::SetName { id: own(id), name },
        Op::SetNote { id, note } => Op::SetNote { id: own(id), note },
        Op::Move { id, parent, after } => Op::Move { id: own(id), parent: parent_of(&parent), after: after.map(own) },
        Op::Delete { id } => Op::Delete { id: own(id) },
        Op::Restore { id } => Op::Restore { id: own(id) },
        Op::Guarded { expect, op, stamp } => Op::Guarded { expect, op: Box::new(within(&op, own)), stamp },
        Op::Undecodable(text) => Op::Undecodable(text),
    }
}

/// The generators reach what they are for: every adjustment turns up, and not only on its own.
#[test]
fn the_generators_reach_every_adjustment() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let mut runner = TestRunner::deterministic();
    let mut seen = BTreeMap::<String, usize>::new();
    for _ in 0..1500 {
        let changes = history(14).new_tree(&mut runner).unwrap().current();
        for tracked in Log::of(changes).folded {
            for (_, how) in tracked.applied.adjusted {
                let text = format!("{how:?}");
                *seen.entry(text.split('(').next().unwrap().to_string()).or_default() += 1;
            }
        }
    }
    for how in [
        "NoSuchRecord", "Exists", "BadParent", "BadName", "Cycle", "AnchorMissing", "Renamed", "OnTombstone",
        "UnderDeleted", "GuardFailed", "Undecodable", "Replaced",
    ] {
        assert!(seen.get(how).is_some_and(|count| *count > 40), "{how}: {seen:?}");
    }
}
