//! Section 14, language: "for every document reachable through `apply`, importing `print(d)` into `d` yields an empty
//! change, apart from the `SetName` of synthesised names, and `print(parse(s))` is a fixed point, including documents with
//! shadowed, deleted, unnamed and unparseable content"; and 10.7 cases 4, 5 and 8 for random documents.

mod lang_common;
mod lang_import_support;

use lang_common::catalog::catalog;
use lang_import_support::*;
use orbit_core::doc::*;
use orbit_core::expr::ExprSrc;
use orbit_core::ids::*;
use orbit_core::lang::rebase_with;
use proptest::prelude::*;

/// The change is empty apart from names for records that have none.
fn only_names(doc: &Document, ops: &[Op]) {
    for op in ops {
        let named =
            matches!(op, Op::SetName { id, name: Some(_) } if doc.records[id].name.is_none());
        assert!(named, "{op:?}\n{}", exported(doc).text);
    }
}

fn unchanged(doc: &Document) {
    let base = exported(doc);
    // The second text is not the same, so its statements have to be found.
    for text in [base.text.clone(), base.text.clone() + "\n"] {
        let out = imported(doc, &base, &text);
        only_names(doc, &out.ops);
        assert!(
            out.both_changed.is_empty(),
            "{:?}\n{text}",
            out.both_changed
        );
        assert!(out.left_alone.is_empty(), "{:?}\n{text}", out.left_alone);
        assert_eq!(
            (out.base.idmap, out.base.seq),
            (base.idmap.clone(), doc.seq)
        );

        let mut after = doc.clone();
        edit(&mut after, out.ops);
        let again = exported(&after);
        let more = imported(&after, &again, &(again.text.clone() + "\n"));
        assert!(more.ops.is_empty(), "{:?}\n{}", more.ops, again.text);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 600, failure_persistence: None, max_shrink_iters: 5000, ..ProptestConfig::default() })]

    #[test]
    fn importing_what_was_printed_changes_nothing(doc in document()) {
        unchanged(&doc.0);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 30_000, max_global_rejects: 30_000, failure_persistence: None, max_shrink_iters: 5000, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "a long run"]
    fn importing_what_was_printed_changes_nothing_at_length(doc in document()) {
        unchanged(&doc.0);
    }
}

/// A text with every id in it written alike: a record that is made anew has another id than the one it stands for.
fn without_ids(text: &str) -> String {
    let mut parts = text.split('@');
    let mut out = parts.next().unwrap_or("").to_string();
    for part in parts {
        let id = part.len() >= 26 && part[..26].bytes().all(|b| b.is_ascii_alphanumeric());
        out.push('@');
        out.push_str(if id { &part[26..] } else { part });
    }
    out
}

/// The member of a group as it is stored, which is by itself (2.4).
fn flat(text: &ExprSrc) -> ExprSrc {
    let mut text = text.0.to_string();
    while let Some(at) = text.find(".@").filter(|at| *at >= 27) {
        text.replace_range(at - 27..=at, "");
    }
    ExprSrc(text.into())
}

fn writable(name: Option<Sym>) -> Option<Sym> {
    name.filter(|n| !matches!(&**n, "if" | "in" | "wall"))
}

/// Without what a text can say in two ways, or cannot say: paths to members, and names that are reserved words or, for a
/// `define`, kinds.
fn plainly(doc: &Document, ops: &mut [Op]) -> Document {
    let mut out = doc.clone();
    let mut edits = Vec::new();
    for r in doc.records.values() {
        let (id, name) = (r.id, r.name.clone());
        if writable(name.clone()) != name {
            edits.push(Op::SetName { id, name: None });
        }
        for (field, value) in r
            .fields
            .iter()
            .filter_map(|(k, f)| Some((k, f.value.as_ref()?)))
        {
            if flat(value) != *value {
                edits.push(Op::SetField {
                    id,
                    field: field.clone(),
                    value: Some(flat(value)),
                });
            }
        }
    }
    edit(&mut out, edits);
    for op in ops {
        match op {
            Op::Insert { name, fields, .. } => {
                *name = writable(name.take());
                fields.values_mut().for_each(|v| *v = flat(v));
            }
            Op::SetName { name, .. } => *name = writable(name.take()),
            Op::SetField { value: Some(v), .. } => *v = flat(v),
            _ => {}
        }
    }
    out
}

/// 10.7 case 5: "After each, `print` of the document equals the imported text." Here the text is that of another document,
/// which some ops made of the first.
fn becomes(doc: &Document, mut ops: Vec<Op>) -> Result<(), TestCaseError> {
    let doc = plainly(doc, &mut ops);
    let mut target = doc.clone();
    edit(&mut target, ops);
    let (base, text) = (exported(&doc), exported(&target).text);
    // A statement written with its id where it had a name says nothing of that name, and what mentioned it finds nothing.
    let by_id = |text: &str, id: RecordId| {
        let heads = ["let", "param", "define"];
        heads
            .iter()
            .any(|w| text.contains(&format!("{w} {}", id.spelled())))
    };
    let lost = |id: &&RecordId| by_id(&text, **id) && !by_id(&base.text, **id);
    prop_assume!(!base.idmap.iter().any(|id| lost(&id)));
    let Ok(out) = try_import(&doc, &base, &text) else {
        return Err(TestCaseError::reject("a new mistake of syntax"));
    };
    let mut after = doc.clone();
    let applied = edit(&mut after, out.ops.clone());
    // A name that the text does not show, of a `require` or of what no text can hold, is in the way: that is reported.
    let mut met = applied.adjusted.iter().filter_map(|(_, how)| match how {
        Adjustment::Renamed(id, _) => Some(*id),
        _ => None,
    });
    if let Some(id) = met.next() {
        let told = met
            .chain([id])
            .all(|id| out.both_changed.iter().any(|(l, _)| l.record == id));
        prop_assert!(told, "{:?}\n{}\n{text}", out, base.text);
        return Ok(());
    }
    let no_ops = applied.adjusted.iter().any(|(_, how)| how.is_no_op());
    prop_assert!(!no_ops, "{:?} {:?}", out.ops, applied.adjusted);
    // A member of a group is stored as itself (2.4), so a text can say one thing in two ways.
    let now = exported(&after).text;
    if without_ids(&now) != without_ids(&text) {
        // A name that could not be written (2.4) can be written now, or the other way round.
        let more = imported(&after, &exported(&after), &text).ops;
        let same = |op: &Op| match op {
            Op::SetName { id, name } => {
                let was = doc.records.get(id).and_then(|r| r.name.clone());
                after.records[id].name == *name || name.is_none() && after.records[id].name == was
            }
            _ => false,
        };
        prop_assert!(
            more.iter().all(same),
            "{more:?}\n{:?}\n{}\n{text}\n{now}",
            out.ops,
            base.text
        );
    }
    // The new row holds: the same text again changes nothing.
    let again = imported(&after, &out.base, &(text + "\n"));
    prop_assert!(again.ops.is_empty(), "{:?}", again.ops);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 600, failure_persistence: None, max_shrink_iters: 5000, ..ProptestConfig::default() })]

    #[test]
    fn the_document_becomes_the_text(doc in document(), ops in ops(1..5)) {
        becomes(&doc.0, ops)?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 30_000, max_global_rejects: 30_000, failure_persistence: None, max_shrink_iters: 5000, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "a long run"]
    fn the_document_becomes_the_text_at_length(doc in document(), ops in ops(1..8)) {
        becomes(&doc.0, ops)?;
    }
}

/// Whether the text of a document says what an op would undo. What it does not show the import cannot see change, such as
/// a name that cannot be written; of that only the notices of 10.6 tell.
fn shows(doc: &Document, undo: Op) -> bool {
    let mut without = doc.clone();
    let done = edit(&mut without, vec![undo]).adjusted.is_empty();
    done && exported(&without).text != exported(doc).text
}

/// 10.4: "A stale file therefore cannot revert an edit it did not touch or delete a block it never saw." The text is made
/// from `was` by some ops while others brought the document to where it is now. Whatever they wrote is still there
/// afterwards, or the import says that it is not.
fn nothing_is_lost(was: &Document, mine: Vec<Op>, theirs: Vec<Op>) -> Result<(), TestCaseError> {
    let mut edited = was.clone();
    edit(&mut edited, mine);
    let base = exported(was);
    let mut now = was.clone();
    edit(&mut now, theirs);
    let Ok(out) = try_import(&now, &base, &exported(&edited).text) else {
        return Err(TestCaseError::reject("a new mistake of syntax"));
    };
    let mut after = now.clone();
    edit(&mut after, out.ops.clone());
    let told = |id: RecordId, field: Option<&Sym>| {
        out.both_changed
            .iter()
            .any(|(l, _)| l.record == id && l.field.as_ref() == field)
    };
    let all = || {
        format!(
            "{out:#?}\n{}\n{}\n{}",
            base.text,
            exported(&now).text,
            exported(&after).text
        )
    };
    let shown = exported(&now).idmap;
    for r in now.records.values().filter(|r| now.is_live(r.id)) {
        let id = r.id;
        let (old, new) = (was.records.get(&id), &after.records[&id]);
        let there = old.is_some() && was.is_live(id);
        prop_assert!(
            after.is_live(id) || there || told(id, None),
            "{id:?} was added\n{}",
            all()
        );
        for (key, field) in &r.fields {
            let before = old
                .and_then(|o| o.fields.get(key))
                .and_then(|f| f.value.as_ref());
            let kept = after.is_live(id) && new.fields[key].value == field.value;
            let theirs = there && before != field.value.as_ref();
            let told = told(id, Some(key)) || !shown.contains(&id) && told(id, None);
            let undo = Op::SetField {
                id,
                field: key.clone(),
                value: before.cloned(),
            };
            prop_assert!(
                kept || !theirs || told || !shows(&now, undo),
                "{id:?} {key}\n{}",
                all()
            );
        }
        if !there {
            continue;
        }
        let old = &was.records[&id];
        let kept = |same: bool| same && after.is_live(id) || told(id, None);
        let undo = Op::SetName {
            id,
            name: old.name.clone(),
        };
        let named = old.name == r.name || kept(new.name == r.name) || !shows(&now, undo);
        prop_assert!(named, "name {id:?}\n{}", all());
        let undo = Op::SetNote {
            id,
            note: old.note.clone(),
        };
        let noted = old.note == r.note || kept(new.note == r.note) || !shows(&now, undo);
        prop_assert!(noted, "note {id:?}\n{}", all());
        prop_assert!(
            old.parent == r.parent || kept(new.parent == r.parent),
            "place {id:?}\n{}",
            all()
        );
    }
    // What the document deleted stays deleted, and what is listed as left alone is.
    for r in now.records.values().filter(|r| r.deleted) {
        prop_assert!(after.records[&r.id].deleted, "{:?}\n{}", r.id, all());
    }
    for l in &out.left_alone {
        let whole = vec![SlotName::Name, SlotName::Place, SlotName::Note];
        let slots = l.field.clone().map_or(whole, |f| vec![SlotName::Field(f)]);
        let (a, b) = (&now.records[&l.record], &after.records[&l.record]);
        prop_assert!(
            slots.iter().any(|s| a.slot(s) == b.slot(s)),
            "{l:?}\n{}",
            all()
        );
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 600, failure_persistence: None, max_shrink_iters: 5000, ..ProptestConfig::default() })]

    #[test]
    fn a_stale_text_reverts_nothing(doc in document(), mine in ops(1..5), theirs in ops(1..5)) {
        nothing_is_lost(&doc.0, mine, theirs)?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 30_000, max_global_rejects: 30_000, failure_persistence: None, max_shrink_iters: 5000, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "a long run"]
    fn a_stale_text_reverts_nothing_at_length(doc in document(), mine in ops(1..8), theirs in ops(1..8)) {
        nothing_is_lost(&doc.0, mine, theirs)?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, failure_persistence: None, max_shrink_iters: 5000, ..ProptestConfig::default() })]

    /// `--base` with the text as it is exported now, only spelled in another way, finds the row that an export would store.
    #[test]
    fn rebasing_on_the_text_of_now_gives_its_row(doc in document()) {
        let base = exported(&doc.0);
        let found = rebase_with(&doc.0, &(base.text.clone() + "\n"), "model.oil", catalog()).unwrap();
        prop_assert_eq!((found.idmap, found.seq), (base.idmap, base.seq));
    }
}
