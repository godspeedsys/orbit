//! What the document tests share: short spellings of ops, a log that checks itself at every fold, a one-line picture of
//! a document, and the JSON conformance vectors of 10.7.
#![allow(dead_code)]

pub mod pairs;

use std::collections::BTreeMap;
use std::path::PathBuf;

use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use orbit_core::expr::{ExprSrc, KindRef};
use orbit_core::ids::*;
use serde_json::{json, Value};

pub const DOC: DocId = DocId(0xd0c);

pub fn r(n: u128) -> RecordId {
    RecordId(n)
}

/// The id of the change that `Log::commit` makes as the `n`th.
pub fn c(n: u128) -> ChangeId {
    ChangeId(0xc000 + n)
}

pub fn src(text: &str) -> ExprSrc {
    ExprSrc(text.into())
}

pub fn wall() -> RecordKind {
    RecordKind::Block(KindRef::Builtin("wall".into()))
}

pub fn insert_kind(id: u128, parent: Option<u128>, after: Option<u128>, kind: RecordKind, name: &str) -> Op {
    Op::Insert {
        id: r(id),
        parent: parent.map(r),
        after: after.map(r),
        kind,
        name: (!name.is_empty()).then(|| name.into()),
        fields: BTreeMap::new(),
        note: None,
    }
}

/// A wall.
pub fn insert(id: u128, parent: Option<u128>, after: Option<u128>, name: &str) -> Op {
    insert_kind(id, parent, after, wall(), name)
}

pub fn group(id: u128, parent: Option<u128>, after: Option<u128>, name: &str) -> Op {
    insert_kind(id, parent, after, RecordKind::Group, name)
}

pub fn with_fields(op: Op, new: &[(&str, &str)]) -> Op {
    match op {
        Op::Insert { id, parent, after, kind, name, note, .. } => {
            let fields = new.iter().map(|(key, value)| ((*key).into(), src(value))).collect();
            Op::Insert { id, parent, after, kind, name, fields, note }
        }
        other => other,
    }
}

pub fn set(id: u128, field: &str, value: &str) -> Op {
    Op::SetField { id: r(id), field: field.into(), value: Some(src(value)) }
}

pub fn reset(id: u128, field: &str) -> Op {
    Op::SetField { id: r(id), field: field.into(), value: None }
}

pub fn name(id: u128, name: &str) -> Op {
    Op::SetName { id: r(id), name: Some(name.into()) }
}

pub fn unname(id: u128) -> Op {
    Op::SetName { id: r(id), name: None }
}

pub fn note(id: u128, note: &str) -> Op {
    Op::SetNote { id: r(id), note: Some(note.into()) }
}

pub fn mv(id: u128, parent: Option<u128>, after: Option<u128>) -> Op {
    Op::Move { id: r(id), parent: parent.map(r), after: after.map(r) }
}

pub fn del(id: u128) -> Op {
    Op::Delete { id: r(id) }
}

pub fn restore(id: u128) -> Op {
    Op::Restore { id: r(id) }
}

pub fn guard(expect: ChangeId, op: Op, stamp: ChangeId) -> Op {
    Op::Guarded { expect, op: Box::new(op), stamp }
}

/// A document in one line, in document order: each record is its name, or `#id` without one, a `-` before it when its own
/// flag is set, its fields in braces, its note in quotes and its children in brackets.
pub fn outline(doc: &Document) -> String {
    fn siblings(doc: &Document, parent: Option<RecordId>) -> String {
        let one = |id: &RecordId| {
            let record = &doc.records[id];
            let mut text = String::new();
            if record.deleted {
                text.push('-');
            }
            match &record.name {
                Some(name) => text.push_str(name),
                None => text.push_str(&format!("#{}", id.0)),
            }
            let fields: Vec<String> = record
                .fields
                .iter()
                .filter_map(|(key, field)| Some(format!("{key}={}", field.value.as_ref()?.0)))
                .collect();
            if !fields.is_empty() {
                text.push_str(&format!("{{{}}}", fields.join(",")));
            }
            if let Some(note) = &record.note {
                text.push_str(&format!("{note:?}"));
            }
            if !doc.children(Some(*id)).is_empty() {
                text.push_str(&format!("[{}]", siblings(doc, Some(*id))));
            }
            text
        };
        doc.children(parent).iter().map(one).collect::<Vec<_>>().join(" ")
    }
    siblings(doc, None)
}

/// The document without its history of touches: what an undo and its redo restore exactly (10.3). A field that was never
/// written and one whose writes were all undone look the same.
pub fn untouched(doc: &Document) -> Document {
    let mut doc = doc.clone();
    doc.seq = 0;
    for record in doc.records.values_mut() {
        let by = &mut record.by;
        for slot in [&mut by.name, &mut by.place, &mut by.live, &mut by.note] {
            slot.touched = ChangeId::NIL;
        }
        for field in record.fields.values_mut() {
            field.slot.touched = ChangeId::NIL;
        }
        record.fields.retain(|_, field| field.value.is_some() || field.slot.by != ChangeId::NIL);
    }
    doc
}

/// `untouched`, without the tombstones of records that `before` does not have: what an undo alone restores.
pub fn undone_to(doc: &Document, before: &Document) -> Document {
    let mut doc = untouched(doc);
    doc.records.retain(|id, record| {
        let known = before.records.contains_key(id);
        assert!(known || record.deleted, "the undo of an insert leaves a tombstone");
        known
    });
    for siblings in doc.order.values_mut() {
        siblings.retain(|id| before.records.contains_key(id));
    }
    doc.order.retain(|_, siblings| !siblings.is_empty());
    doc
}

/// A confirmed log and its fold. Every fold is checked: the document's invariants, the running digest against one computed
/// from nothing, `apply` against `apply_tracked`, and the change against its own encoding.
#[derive(Clone)]
pub struct Log {
    pub doc: Document,
    pub digest: StateDigest,
    pub hashes: Vec<[u8; 32]>,
    pub changes: Vec<Change>,
    pub folded: Vec<Tracked>,
}

impl Log {
    pub fn new() -> Log {
        Log {
            doc: Document::new(DOC),
            digest: StateDigest::default(),
            hashes: vec![log_hash_start(DOC)],
            changes: Vec::new(),
            folded: Vec::new(),
        }
    }

    pub fn of(changes: Vec<Vec<Op>>) -> Log {
        let mut log = Log::new();
        for ops in changes {
            log.commit(ops);
        }
        log
    }

    pub fn head(&self) -> u64 {
        self.changes.len() as u64
    }

    /// A change by someone who has seen the log up to `base_seq`.
    pub fn change(&self, id: ChangeId, base_seq: u64, ops: Vec<Op>) -> Change {
        Change {
            id,
            replica: ReplicaId(0xa),
            prev: self.changes[..base_seq as usize].last().map_or(ChangeId::NIL, |change| change.id),
            base_seq,
            base_hash: self.hashes[base_seq as usize],
            format: OP_FORMAT,
            apply_rev: APPLY_REV,
            label: String::new(),
            ops,
        }
    }

    /// Folds a change by an author who has seen everything, with the next id of `c`.
    pub fn commit(&mut self, ops: Vec<Op>) -> &Applied {
        let change = self.change(c(self.head() as u128 + 1), self.head(), ops);
        &self.fold(change).applied
    }

    pub fn fold(&mut self, change: Change) -> &Tracked {
        let before = self.doc.clone();
        let tracked = fold(&mut self.doc, &mut self.digest, &mut self.hashes, &change);

        self.doc.check().unwrap();
        assert_eq!(self.digest.bytes(), state_digest(&self.doc), "the running digest");
        let changed: Vec<RecordId> = self
            .doc
            .records
            .iter()
            .filter(|(id, record)| {
                before.records.get(id) != Some(record)
                    || before.previous_sibling(**id) != self.doc.previous_sibling(**id)
            })
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(tracked.records, changed, "the records to rewrite");
        let read = decode_change(&encode_change(&change)).unwrap();
        assert_eq!(encode_change(&read), encode_change(&change), "one encoding");
        if tracked.applied.adjusted != [(0, Adjustment::BaseMismatch)] {
            for change in [&change, &read] {
                let mut plain = before.clone();
                assert_eq!(plain.apply(change), tracked.applied);
                assert_eq!(plain, self.doc);
            }
        }

        self.changes.push(change);
        self.folded.push(tracked);
        self.folded.last().unwrap()
    }

    pub fn last(&self) -> &Applied {
        &self.folded.last().unwrap().applied
    }

    pub fn adjusted(&self) -> Vec<Adjustment> {
        self.last().adjusted.iter().map(|(_, how)| how.clone()).collect()
    }
}

/// One conformance vector: a log, and what folding it gives at every step.
pub fn vector(name: &str, spec: &str, log: &Log) -> Value {
    let text = |bytes: Vec<u8>| serde_json::from_slice::<Value>(&bytes).unwrap();
    let steps: Vec<Value> = log
        .changes
        .iter()
        .zip(&log.folded)
        .zip(log.hashes.iter().skip(1))
        .map(|((change, tracked), hash)| {
            json!({
                "change": text(encode_change(change)),
                "adjusted": text(encode_adjusted(&tracked.applied.adjusted)),
                "inverse": text(encode_ops(&tracked.applied.inverse)),
                "log_hash": hex(hash),
            })
        })
        .collect();
    json!({
        "name": name,
        "spec": spec,
        "steps": steps,
        "document": text(encode_document(&log.doc)),
        "state_digest": hex(&log.digest.bytes()),
        "state_hash": hex(&state_hash(&log.doc)),
    })
}

pub fn vector_path(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors").join(file)
}

/// Compares the vectors with the file that is checked in, or writes the file when `ORBIT_BLESS` is set. The file is an
/// array of objects with one member, and one step of a log, to a line.
pub fn check_vectors(file: &str, vectors: Vec<Value>) {
    let mut text = String::from("[");
    for (at, vector) in vectors.iter().enumerate() {
        text.push_str(if at > 0 { ",\n{" } else { "\n{" });
        for (at, (key, value)) in vector.as_object().unwrap().iter().enumerate() {
            text.push_str(if at > 0 { ",\n " } else { "\n " });
            match value {
                Value::Array(items) => {
                    let items: Vec<String> = items.iter().map(|item| format!("\n  {item}")).collect();
                    text.push_str(&format!("{key:?}: [{}]", items.join(",")));
                }
                _ => text.push_str(&format!("{key:?}: {value}")),
            }
        }
        text.push_str("\n}");
    }
    text.push_str("\n]\n");
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), Value::Array(vectors));

    let path = vector_path(file);
    if std::env::var_os("ORBIT_BLESS").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    let stored = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(stored == text, "{} is out of date: run the document tests once with ORBIT_BLESS=1", path.display());
}
