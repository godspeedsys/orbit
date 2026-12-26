//! What the import tests share: documents made by `Document::apply` alone, random ones among them, and an import that is
//! applied as a replica would apply it.
#![allow(dead_code)]

use std::collections::BTreeMap;

use orbit_core::doc::*;
use orbit_core::expr::{ExprSrc, KindRef};
use orbit_core::ids::*;
use orbit_core::lang::{import_with, print_with, Imported, TextBase};
use proptest::prelude::*;
use proptest::sample::select;

use crate::lang_common::catalog::catalog;

/// Counts up.
pub struct Ids(pub u128);

impl IdSource for Ids {
    fn next(&mut self) -> u128 {
        self.0 += 1;
        self.0 - 1
    }
}

/// The first id of a record that an import makes.
pub const FRESH: u128 = 0xf000;

pub fn change(id: u128, ops: Vec<Op>) -> Change {
    Change {
        id: ChangeId(id),
        replica: ReplicaId(1),
        prev: ChangeId::NIL,
        base_seq: 0,
        base_hash: [0; 32],
        format: OP_FORMAT,
        apply_rev: APPLY_REV,
        label: String::new(),
        ops,
    }
}

/// Applies a change whose id says how many came before it.
pub fn edit(doc: &mut Document, ops: Vec<Op>) -> Applied {
    let applied = doc.apply(&change(0xc000 + u128::from(doc.seq) + 1, ops));
    doc.check().unwrap();
    applied
}

pub fn exported(doc: &Document) -> TextBase {
    print_with(doc, "model.oil", catalog()).base
}

pub fn try_import(
    doc: &Document,
    base: &TextBase,
    text: &str,
) -> Result<Imported, Vec<orbit_core::diag::Diag>> {
    let first = FRESH + 0x100 * u128::from(doc.seq);
    import_with(doc, base, text, &mut Ids(first), catalog())
}

pub fn imported(doc: &Document, base: &TextBase, text: &str) -> Imported {
    try_import(doc, base, text).unwrap_or_else(|d| panic!("{text}\n{d:#?}"))
}

// ---- Random documents ----

/// The ids that ops use, so that they meet.
pub const COUNT: u128 = 12;

fn id() -> impl Strategy<Value = RecordId> {
    (1..=COUNT).prop_map(RecordId)
}

fn spelled() -> impl Strategy<Value = String> {
    (1..=COUNT + 1).prop_map(|n| RecordId(n).spelled())
}

/// Stored texts, good and bad ones, with references to records that may be deleted or never have been.
pub fn value() -> impl Strategy<Value = String> {
    let fixed = select(vec![
        "1m",
        "2m",
        "1  +  2",
        "auto",
        "gable",
        "center",
        "a",
        "b.top",
        "a * 2",
        "3m +",
        "",
        "x y",
        "a\"b",
        "p\nq",
        "12'6\"",
        "(1m)",
        "{ a: 1, b: c }",
        "0 == { a: 1 }",
        "\"text\"",
        "in",
    ]);
    prop_oneof![
        6 => fixed.prop_map(String::from),
        2 => spelled(),
        2 => spelled().prop_map(|a| format!("{a}.south")),
        1 => (spelled(), spelled()).prop_map(|(a, b)| format!("{a}.{b}")),
        1 => (spelled(), spelled()).prop_map(|(a, b)| format!("[{a}, {b} + 1m]")),
        1 => (spelled(), spelled()).prop_map(|(a, b)| format!("{a}({b})")),
        1 => (spelled(), spelled()).prop_map(|(a, b)| format!("[{a} * c for c in {b}]")),
        1 => spelled().prop_map(|a| format!("{a}[0].top")),
    ]
}

/// The keys that a kind of record has, and some that it has not.
pub fn key() -> impl Strategy<Value = Sym> {
    let known = vec![
        "on", "in", "at", "from", "to", "through", "height", "size", "material", "odd", "value",
        "args", "type", "default", "doc", "class", "host", "var", "cond", "message", "if",
    ];
    prop_oneof![
        8 => select(known).prop_map(Sym::from),
        1 => spelled().prop_map(Sym::from),
    ]
}

pub fn name() -> impl Strategy<Value = Option<Sym>> {
    let names = vec![
        "a", "b", "c", "center", "gable", "if", "in", "box_1", "wall_1", "wall",
    ];
    prop::option::weighted(0.75, select(names).prop_map(Sym::from))
}

pub fn note() -> impl Strategy<Value = Option<String>> {
    let notes = vec!["n", "n\n\nm", "  x", "", "a // b", "trailing  ", "r\rs"];
    prop::option::weighted(0.2, select(notes).prop_map(String::from))
}

pub fn kind() -> impl Strategy<Value = RecordKind> {
    let of = |word: &str| RecordKind::Block(KindRef::Builtin(word.into()));
    prop_oneof![
        3 => Just(of("wall")),
        3 => Just(of("box")),
        1 => Just(of("let")),
        1 => Just(of("a")),
        1 => id().prop_map(|d| RecordKind::Block(KindRef::Defined(d))),
        3 => Just(RecordKind::Group),
        3 => Just(RecordKind::Let),
        1 => Just(RecordKind::Param),
        2 => Just(RecordKind::Define),
        2 => Just(RecordKind::For),
        2 => Just(RecordKind::If),
        2 => Just(RecordKind::Else),
        1 => Just(RecordKind::Require),
        1 => Just(RecordKind::Defaults(KindRef::Builtin("wall".into()))),
        1 => id().prop_map(|d| RecordKind::Defaults(KindRef::Defined(d))),
        1 => Just(RecordKind::Section("void".into())),
        1 => Just(RecordKind::Section("wall".into())),
    ]
}

/// The fields a statement of the kind has, whatever they hold.
fn fields(kind: &RecordKind) -> BoxedStrategy<BTreeMap<Sym, ExprSrc>> {
    let own: Vec<&'static str> = match kind {
        RecordKind::Let => vec!["value"],
        RecordKind::For => vec!["var", "in"],
        RecordKind::If | RecordKind::Require => vec!["cond"],
        RecordKind::Param => vec!["type"],
        _ => vec![],
    };
    let own = own
        .into_iter()
        .map(|k| {
            (
                Just(Sym::from(k)),
                if k == "var" {
                    "[ij]".boxed()
                } else {
                    value().boxed()
                },
            )
        })
        .collect::<Vec<_>>();
    let more = prop::collection::vec((key(), value()), 0..3);
    (own, more)
        .prop_map(|(own, more)| {
            let all = more.into_iter().chain(own);
            all.map(|(k, v)| (k, ExprSrc(v.into()))).collect()
        })
        .boxed()
}

fn place() -> impl Strategy<Value = (Option<RecordId>, Option<RecordId>)> {
    (
        prop::option::weighted(0.6, id()),
        prop::option::weighted(0.8, id()),
    )
}

/// A record under a new id.
pub fn insertion(id: RecordId) -> impl Strategy<Value = Op> {
    let rest = kind().prop_flat_map(|k| (Just(k.clone()), fields(&k)));
    (place(), rest, name(), note()).prop_map(
        move |((parent, after), (kind, fields), name, note)| Op::Insert {
            id,
            parent,
            after,
            kind,
            name,
            fields,
            note,
        },
    )
}

pub fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => id().prop_flat_map(insertion),
        4 => (id(), key(), prop::option::weighted(0.8, value())).prop_map(|(id, field, v)| {
            Op::SetField { id, field, value: v.map(|v| ExprSrc(v.into())) }
        }),
        2 => (id(), name()).prop_map(|(id, name)| Op::SetName { id, name }),
        1 => (id(), note()).prop_map(|(id, note)| Op::SetNote { id, note }),
        3 => (id(), place()).prop_map(|(id, (parent, after))| Op::Move { id, parent, after }),
        2 => id().prop_map(|id| Op::Delete { id }),
        1 => id().prop_map(|id| Op::Restore { id }),
    ]
}

pub fn ops(count: std::ops::Range<usize>) -> impl Strategy<Value = Vec<Op>> {
    prop::collection::vec(op(), count)
}

/// A document that a failure shows as its text.
#[derive(Clone)]
pub struct Shown(pub Document);

impl std::fmt::Debug for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let base = exported(&self.0);
        writeln!(f, "\n{}", base.text)?;
        let ids: Vec<String> = base.idmap.iter().map(|id| format!("{:x}", id.0)).collect();
        writeln!(f, "ids {}", ids.join(" "))?;
        for r in self.0.records.values() {
            let fields = r
                .fields
                .iter()
                .filter_map(|(k, v)| Some((k, &v.value.as_ref()?.0)));
            let fields: Vec<_> = fields.collect();
            let parent = r.parent.map(|p| p.0);
            writeln!(
                f,
                "{:x} in {parent:x?} {} {:?} {} {fields:?} {:?}",
                r.id.0,
                r.kind.to_text(),
                r.name,
                r.deleted,
                r.note
            )?;
        }
        Ok(())
    }
}

/// A document that a history of changes leads to.
pub fn document() -> impl Strategy<Value = Shown> {
    let first: Vec<_> = (1..COUNT).map(|n| insertion(RecordId(n))).collect();
    (first, ops(0..14)).prop_map(|(first, later)| {
        let mut doc = Document::new(DocId(0xd0c));
        // Parents stand above in half of the histories, for most ids are known by then.
        first.into_iter().chain(later).for_each(|op| {
            edit(&mut doc, vec![op]);
        });
        Shown(doc)
    })
}
