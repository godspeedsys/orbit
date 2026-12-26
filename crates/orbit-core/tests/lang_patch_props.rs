//! Patch, then parse, equals apply (2.8, 10.4): on the three model sources at random positions, and on random documents.

use std::collections::BTreeSet;

mod lang_common;
mod lang_import_support;
mod lang_patch_support;

use lang_common::catalog::catalog;
use lang_common::{model, MODELS};
use lang_import_support::{document, exported, insertion, key, name, note, value, Shown};
use lang_patch_support::*;
use orbit_core::diag::codes;
use orbit_core::doc::*;
use orbit_core::expr::{ExprSrc, KindRef};
use orbit_core::ids::*;
use orbit_core::lang::patch_all;
use proptest::prelude::*;
use proptest::sample::{select, Index};

/// An op at places that are still to be chosen.
#[derive(Clone, Debug)]
enum Draft {
    Set(Index, Index, Option<&'static str>),
    Name(Index, Option<&'static str>),
    Note(Index, Option<&'static str>),
    Move(Index, Index, bool),
    Delete(Index),
    Insert(Index, bool, &'static str, Option<&'static str>),
}

const VALUES: [&str; 6] = [
    "1.5m",
    "auto",
    "[1m, 2m]",
    "true",
    "2 * 3m + 10cm",
    "(1m, 2m)",
];
const KEYS: [&str; 8] = [
    "at", "height", "on", "material", "facing", "size", "through", "from",
];

fn draft() -> impl Strategy<Value = Draft> {
    let i = any::<Index>;
    prop_oneof![
        4 => (i(), i(), prop::option::weighted(0.7, select(&VALUES[..]))).prop_map(|(a, b, v)| Draft::Set(a, b, v)),
        2 => (i(), prop::option::weighted(0.8, select(vec!["fresh", "other"]))).prop_map(|(a, n)| Draft::Name(a, n)),
        2 => (i(), prop::option::weighted(0.7, select(vec!["One line.", "Two\nlines.", "Free.\n\nOwn."])))
            .prop_map(|(a, n)| Draft::Note(a, n)),
        2 => (i(), i(), any::<bool>()).prop_map(|(a, b, inside)| Draft::Move(a, b, inside)),
        1 => i().prop_map(Draft::Delete),
        3 => (i(), any::<bool>(), select(vec!["box", "wall", "group"]), prop::option::of(select(vec!["fresh", "more"])))
            .prop_map(|(a, inside, kind, name)| Draft::Insert(a, inside, kind, name)),
    ]
}

/// The op on a document. None where the document or the text cannot take it by the rules of the language.
fn op(doc: &Document, d: &Draft) -> Option<Op> {
    let ids: Vec<RecordId> = doc.records.keys().copied().collect();
    if ids.is_empty() {
        return None;
    }
    let pick = |i: &Index| &doc.records[i.get(&ids)];
    let place = |i: &Index, inside: bool| {
        let at = pick(i);
        let holds = matches!(at.kind, RecordKind::Block(_) | RecordKind::Group);
        let inside = inside && holds;
        match inside {
            true => (Some(at.id), None),
            false => (at.parent, Some(at.id)),
        }
    };
    Some(match d {
        Draft::Set(r, k, v) => {
            let r = pick(r);
            let own: Vec<Sym> = r.fields.keys().cloned().collect();
            let mut keys = own.clone();
            if matches!(r.kind, RecordKind::Block(_)) {
                keys.extend(KEYS.map(Sym::from));
            }
            if keys.is_empty() {
                return None;
            }
            let field = k.get(&keys).clone();
            let whole = !matches!(r.kind, RecordKind::Block(_) | RecordKind::Defaults(_));
            if whole && (v.is_none() || &*field == "var") {
                return None;
            }
            let value = v.map(|v| ExprSrc(v.into()));
            Op::SetField {
                id: r.id,
                field,
                value,
            }
        }
        Draft::Name(r, n) => {
            let r = pick(r);
            let named = matches!(r.kind, RecordKind::Block(_) | RecordKind::Group);
            if !named && (n.is_none() || r.name.is_none()) {
                return None;
            }
            Op::SetName {
                id: r.id,
                name: n.map(Sym::from),
            }
        }
        Draft::Note(r, n) => Op::SetNote {
            id: pick(r).id,
            note: n.map(String::from),
        },
        Draft::Move(r, to, inside) => {
            let (parent, after) = place(to, *inside);
            Op::Move {
                id: pick(r).id,
                parent,
                after,
            }
        }
        Draft::Delete(r) => Op::Delete { id: pick(r).id },
        Draft::Insert(to, inside, kind, name) => {
            let (parent, after) = place(to, *inside);
            let fields = match *kind {
                "group" => Default::default(),
                _ => [("height".into(), ExprSrc("2m".into()))].into(),
            };
            let kind = match *kind {
                "group" => RecordKind::Group,
                k => RecordKind::Block(KindRef::Builtin(k.into())),
            };
            Op::Insert {
                id: RecordId(0x1000),
                parent,
                after,
                kind,
                name: name.map(Sym::from),
                fields,
                note: None,
            }
        }
    })
}

/// The ops that have no effect by the rules of 2.5, or that no text can show.
fn may_refuse(d: &orbit_core::diag::Diag, op: &Op) -> bool {
    match op {
        // Into itself, or a name that something else would mean from then on.
        Op::Move { .. } => ["itself", "cannot stand there", "cannot be named from there"]
            .iter()
            .any(|w| d.message.contains(w)),
        Op::SetName { .. } => d.code == codes::E_RENAME_CAPTURE,
        _ => false,
    }
}

/// The lines of a text that another one does not have, in order.
fn missing<'a>(of: &'a str, from: &str) -> Vec<&'a str> {
    let (a, b): (Vec<&str>, Vec<&str>) = (of.lines().collect(), from.lines().collect());
    let mut best = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            best[i][j] = match a[i] == b[j] {
                true => best[i + 1][j + 1] + 1,
                false => best[i + 1][j].max(best[i][j + 1]),
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() {
        if j < b.len() && a[i] == b[j] {
            (i, j) = (i + 1, j + 1);
        } else if j < b.len() && best[i][j + 1] >= best[i + 1][j] {
            j += 1;
        } else {
            out.push(a[i]);
            i += 1;
        }
    }
    out
}

fn on_a_model(name: &str, d: &Draft) -> Result<(), TestCaseError> {
    let text = model(name);
    let b = bare(&text);
    let Some(op) = op(&b.doc, d) else {
        return Ok(());
    };
    let ops = std::slice::from_ref(&op);
    let new = match patch_all(&text, &b.doc, &b.map, ops, catalog()) {
        Ok(new) => new,
        Err(e) => {
            prop_assert!(may_refuse(&e, &op), "{name} {op:?}\n{e:?}");
            return Ok(());
        }
    };
    let (got, want) = (shape(&bare(&new).doc), shape(&after(&b.doc, ops)));
    prop_assert_eq!(got, want, "{:?}\n{}", op, new);
    // Lines that go are those of the statement, or name it.
    if let Op::SetField { id, .. } | Op::SetNote { id, .. } | Op::Delete { id } = &op {
        let at = &b.map.statements[id];
        let own = &text[at.start as usize..at.end as usize];
        for line in missing(&text, &new).iter().filter(|l| !l.trim().is_empty()) {
            let theirs = own.contains(line.trim()) || line.contains(own.lines().next().unwrap());
            prop_assert!(theirs, "{:?} took {:?}\n{}", op, line, new);
        }
    }
    // One line may open a body that was not there.
    if let Op::Insert { .. } = &op {
        let gone = missing(&text, &new);
        prop_assert!(gone.len() <= 1, "{:?} took {:?}", op, gone);
    }
    if let Op::Move { .. } = &op {
        let lines = |t: &str| {
            let mut all: Vec<String> = t.lines().map(|l| l.trim().to_string()).collect();
            all.retain(|l| !l.is_empty());
            all.sort();
            all.join("\n")
        };
        let (a, b) = (lines(&text), lines(&new));
        let gone = missing(&a, &b);
        prop_assert!(gone.len() <= 1, "{:?} took {:?}", op, gone);
    }
    Ok(())
}

/// One edit after another, each on the text that the one before it left, as long as every name in it means something.
fn session(name: &str, all: &[Draft]) -> Result<(), TestCaseError> {
    let mut text = model(name);
    for d in all {
        let b = bare(&text);
        if b.diags.iter().any(|d| d.code.starts_with('E')) {
            return Ok(());
        }
        let Some(op) = op(&b.doc, d) else { continue };
        let ops = std::slice::from_ref(&op);
        match patch_all(&text, &b.doc, &b.map, ops, catalog()) {
            Ok(new) => {
                let (got, want) = (shape(&bare(&new).doc), shape(&after(&b.doc, ops)));
                prop_assert_eq!(got, want, "{:?}\n{}\n---\n{}", op, text, new);
                text = new;
            }
            Err(e) => prop_assert!(may_refuse(&e, &op), "{name} {op:?}\n{e:?}"),
        }
    }
    Ok(())
}

/// An op of the import tests, whose insertions have ids that the document does not have.
fn any_op() -> impl Strategy<Value = Op> {
    let id = || (1..=13u128).prop_map(RecordId);
    let place = || {
        (
            prop::option::weighted(0.6, id()),
            prop::option::weighted(0.8, id()),
        )
    };
    prop_oneof![
        4 => insertion(RecordId(0x1000)),
        4 => (id(), key(), prop::option::weighted(0.8, value())).prop_map(|(id, field, v)| {
            Op::SetField { id, field, value: v.map(|v| ExprSrc(v.into())) }
        }),
        2 => (id(), name()).prop_map(|(id, name)| Op::SetName { id, name }),
        2 => (id(), note()).prop_map(|(id, note)| Op::SetNote { id, note }),
        3 => (id(), place()).prop_map(|(id, (parent, after))| Op::Move { id, parent, after }),
        2 => id().prop_map(|id| Op::Delete { id }),
    ]
}

/// The ops with the ids that the document of a text has in the place of 1, 2, 3 and so on.
fn aimed(doc: &Document, ops: &[Op]) -> Vec<Op> {
    let ids: Vec<RecordId> = doc.records.keys().copied().collect();
    let id = |id: RecordId| match ids.is_empty() || id.0 >= 0x1000 {
        true => id,
        false => ids[id.0 as usize % ids.len()],
    };
    let text = |v: &ExprSrc| {
        let mut out = v.0.to_string();
        for n in 1..=13 {
            out = out.replace(&RecordId(n).spelled(), &id(RecordId(n)).spelled());
        }
        ExprSrc(out.into())
    };
    let defined = |d: RecordId| {
        let define = |id: &RecordId| {
            doc.records
                .get(id)
                .is_some_and(|r| r.kind == RecordKind::Define)
        };
        match Some(id(d))
            .filter(define)
            .or(ids.iter().copied().find(define))
        {
            Some(id) => KindRef::Defined(id),
            None => KindRef::Builtin("a".into()),
        }
    };
    let kind = |k: &RecordKind| match k {
        RecordKind::Block(KindRef::Defined(d)) => RecordKind::Block(defined(*d)),
        RecordKind::Defaults(KindRef::Defined(d)) => RecordKind::Defaults(defined(*d)),
        k => k.clone(),
    };
    let one = |op: &Op| match op.clone() {
        Op::Insert {
            id: new,
            parent,
            after,
            kind: k,
            name,
            fields,
            note,
        } => Op::Insert {
            id: new,
            parent: parent.map(id),
            after: after.map(id),
            kind: kind(&k),
            name,
            fields: fields.iter().map(|(k, v)| (k.clone(), text(v))).collect(),
            note,
        },
        Op::SetField {
            id: r,
            field,
            value,
        } => Op::SetField {
            id: id(r),
            field,
            value: value.as_ref().map(text),
        },
        Op::SetName { id: r, name } => Op::SetName { id: id(r), name },
        Op::SetNote { id: r, note } => Op::SetNote { id: id(r), note },
        Op::Move {
            id: r,
            parent,
            after,
        } => Op::Move {
            id: id(r),
            parent: parent.map(id),
            after: after.map(id),
        },
        Op::Delete { id: r } => Op::Delete { id: id(r) },
        op => op,
    };
    let all: Vec<Op> = ops.iter().map(one).collect();
    // The name of a statement that the same edit deletes is nowhere to be seen.
    let gone = |r: &RecordId| all.contains(&Op::Delete { id: *r });
    let shown = |op: &&Op| !matches!(op, Op::SetName { id, .. } if gone(id));
    all.iter().filter(shown).cloned().collect()
}

/// Whatever the document and the op, a patch that is made says what the op says.
fn on_any(doc: &Shown, ops: &[Op]) -> Result<Option<String>, TestCaseError> {
    let text = exported(&doc.0).text;
    // Without the header, which says that the text is an export.
    let text = text.split_once('\n').map_or("", |(_, t)| t);
    let b = bare(text);
    let ops = &aimed(&b.doc, ops)[..];
    match patch_all(text, &b.doc, &b.map, ops, catalog()) {
        Ok(new) => {
            let (got, want) = (shape(&bare(&new).doc), shape(&after(&b.doc, ops)));
            // A word that named nothing may have found what it was written for, and what the edit adds may name by its id
            // what the edit deletes.
            let gone = after(&b.doc, ops);
            let gone: Vec<(String, String)> = gone
                .records
                .values()
                .filter(|r| !gone.is_live(r.id))
                .filter_map(|r| Some((r.id.spelled(), r.name.as_ref()?.to_string())))
                .collect();
            let forms = |s: Vec<Line>| -> Vec<_> {
                let named = |kind: &str| {
                    let kind = gone
                        .iter()
                        .fold(kind.to_string(), |k, (id, name)| k.replace(id, name));
                    let n = kind.split('#').nth(1).and_then(|n| n.parse::<usize>().ok());
                    let name = n.and_then(|n| s[n].name.clone());
                    name.map_or(kind.to_string(), |name| {
                        kind.replace(&format!("#{}#", n.unwrap()), &name)
                    })
                };
                let keys = |l: &Line| l.fields.keys().map(|k| named(k)).collect::<BTreeSet<_>>();
                let one = |l: &Line| (l.depth, named(&l.kind), l.name.clone(), keys(l));
                s.iter().map(one).collect()
            };
            prop_assert_eq!(forms(got), forms(want), "{}\n---\n{}", text, new);
            Ok(None)
        }
        Err(d) => Ok(Some(format!("{}: {}\n{text}{ops:?}\n", d.code, d.message))),
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn starter_patched_reads_as_applied(d in draft()) {
        on_a_model(MODELS[0], &d)?;
    }

    #[test]
    fn tudor_patched_reads_as_applied(d in draft()) {
        on_a_model(MODELS[1], &d)?;
    }

    #[test]
    fn fallingwater_patched_reads_as_applied(d in draft()) {
        on_a_model(MODELS[2], &d)?;
    }

    #[test]
    fn any_document_patched_reads_as_applied(doc in document(), op in any_op()) {
        on_any(&doc, &[op])?;
    }

    #[test]
    fn a_session_of_edits(m in 0..3usize, all in prop::collection::vec(draft(), 2..6)) {
        session(MODELS[m], &all)?;
    }

    #[test]
    fn several_ops_at_once(doc in document(), ops in prop::collection::vec(any_op(), 2..4)) {
        on_any(&doc, &ops)?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 5000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    #[ignore]
    fn models_patched_read_as_applied_at_length(m in 0..3usize, d in draft()) {
        on_a_model(MODELS[m], &d)?;
    }

    #[test]
    #[ignore]
    fn sessions_at_length(m in 0..3usize, all in prop::collection::vec(draft(), 2..12)) {
        session(MODELS[m], &all)?;
    }

    #[test]
    #[ignore]
    fn any_document_at_length(doc in document(), ops in prop::collection::vec(any_op(), 1..4)) {
        if let (Some(why), Ok(_)) = (on_any(&doc, &ops)?, std::env::var("SHOW_REFUSED")) {
            println!("REFUSED {why}");
        }
    }
}
