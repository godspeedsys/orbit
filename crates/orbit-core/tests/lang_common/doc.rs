//! What the tests of names, types and the printer share.
#![allow(dead_code)]

use orbit_core::diag::{Diag, Fix};
use orbit_core::doc::{Change, Document, Op, Record, RecordKind, APPLY_REV, OP_FORMAT};
use orbit_core::expr::ExprSrc;
use orbit_core::ids::{ChangeId, RecordId, ReplicaId};
use orbit_core::lang::{bare_with, print_with, Bare, SourceMap};

use super::catalog::catalog;

pub fn read(text: &str) -> Bare {
    bare_with("test.oil", text, catalog())
}

pub fn printed(doc: &Document) -> String {
    print_with(doc, "test.oil", catalog()).base.text
}

/// The text without the header line and the empty line below it.
pub fn plain(text: &str) -> String {
    match text.strip_prefix("//! orbit doc=") {
        Some(rest) => {
            let rest = rest.split_once('\n').unwrap().1;
            rest.strip_prefix('\n').unwrap_or(rest).to_string()
        }
        None => text.to_string(),
    }
}

/// The canonical text of a source.
pub fn canon(text: &str) -> String {
    plain(&printed(&read(text).doc))
}

/// `line:col CODE` of each diagnostic.
pub fn codes(text: &str) -> Vec<String> {
    let b = read(text);
    b.diags.iter().map(|d| place(&b.map, d)).collect()
}

pub fn place(map: &SourceMap, d: &Diag) -> String {
    let at = map.locate(d.at.as_ref().unwrap());
    let at = at.unwrap_or_else(|| panic!("no place for {d:?}"));
    format!("{}:{} {}", at.line, at.col, d.code)
}

pub fn told(b: &Bare) -> String {
    let one = |d: &Diag| format!("{} {}", place(&b.map, d), d.message);
    b.diags.iter().map(one).collect::<Vec<_>>().join("\n")
}

/// Reads a source without a mistake.
pub fn good(text: &str) -> Bare {
    let b = read(text);
    assert!(b.diags.is_empty(), "{text}\n{}", told(&b));
    b
}

/// The only diagnostic of a source.
pub fn only(text: &str) -> (Bare, Diag) {
    let b = read(text);
    assert_eq!(b.diags.len(), 1, "{text}\n{}", told(&b));
    let d = b.diags[0].clone();
    (b, d)
}

/// The code of the only diagnostic of a source, with the text it points at.
pub fn fault(text: &str) -> (&'static str, String) {
    let (b, d) = only(text);
    let at = b.map.locate(d.at.as_ref().unwrap()).unwrap();
    (d.code, text[at.start as usize..at.end as usize].to_string())
}

/// Edits a document as a replica does, by a change that `Document::apply` folds (10.2). Every op must have its effect.
pub fn edit(doc: &mut Document, ops: Vec<Op>) {
    let next = u128::from(doc.seq) + 1;
    edit_as(doc, ChangeId(0xed17_0000 + next), ops);
}

/// [`edit`] by the change with this id.
pub fn edit_as(doc: &mut Document, id: ChangeId, ops: Vec<Op>) {
    let change = Change {
        id,
        replica: ReplicaId(1),
        prev: ChangeId::NIL,
        base_seq: doc.seq,
        base_hash: [0; 32],
        format: OP_FORMAT,
        apply_rev: APPLY_REV,
        label: String::new(),
        ops,
    };
    let done = doc.apply(&change);
    let idle = done.adjusted.iter().find(|(_, how)| how.is_no_op());
    assert_eq!(idle, None, "an op of {:?} does nothing", change.ops);
}

/// The document after the ops of a fix.
pub fn apply(doc: &Document, fix: &Fix) -> Document {
    let mut doc = doc.clone();
    edit(&mut doc, fix.ops.clone());
    doc
}

/// Sets the stored text of a field, as a change that did not come from text does.
pub fn set_field(doc: &mut Document, id: RecordId, key: &str, text: &str) {
    let (field, value) = (key.into(), Some(ExprSrc(text.into())));
    edit(doc, vec![Op::SetField { id, field, value }]);
}

pub fn set_name(doc: &mut Document, id: RecordId, name: Option<&str>) {
    let name = name.map(Into::into);
    edit(doc, vec![Op::SetName { id, name }]);
}

pub fn delete(doc: &mut Document, id: RecordId) {
    edit(doc, vec![Op::Delete { id }]);
}

/// The text that the first fix of the only diagnostic of a source gives, which has no mistake left.
pub fn fixed(text: &str) -> String {
    let (b, d) = only(text);
    let fix = d.fixes.first().unwrap_or_else(|| panic!("no fix: {d:?}"));
    let out = plain(&printed(&apply(&b.doc, fix)));
    good(&out);
    out
}

pub fn named<'a>(doc: &'a Document, name: &str) -> &'a Record {
    let live = doc.records.values().filter(|r| !r.deleted);
    let mut found = live.filter(|r| r.name.as_deref() == Some(name));
    let r = found.next().unwrap_or_else(|| panic!("no {name}"));
    assert!(found.next().is_none(), "two of {name}");
    r
}

pub fn of_kind<'a>(doc: &'a Document, kind: &RecordKind) -> Vec<&'a Record> {
    doc.records.values().filter(|r| r.kind == *kind).collect()
}

/// The stored text of a field.
pub fn stored<'a>(r: &'a Record, key: &str) -> &'a str {
    let f = r
        .fields
        .get(key)
        .unwrap_or_else(|| panic!("no {key} in {r:?}"));
    &f.value.as_ref().unwrap().0
}
