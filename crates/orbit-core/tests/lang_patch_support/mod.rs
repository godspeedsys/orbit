//! What the patch, fix and builder tests share: a document as a tree without ids, so that one read from a text can be
//! compared with one that ops have made.
#![allow(dead_code)]

use std::collections::BTreeMap;

use orbit_core::doc::*;
use orbit_core::ids::*;
use orbit_core::lang::{bare_with, patch_all, Bare};

use crate::lang_common::catalog::catalog;
use crate::lang_import_support::change;

/// A record: how deep it stands, its kind, its name, its fields and its note.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub depth: usize,
    pub kind: String,
    pub name: Option<String>,
    pub fields: BTreeMap<String, String>,
    pub note: Option<String>,
}

pub fn bare(text: &str) -> Bare {
    bare_with("model", text, catalog())
}

/// The live records in document order. A record is named by its place among them; one that is gone by the name it had,
/// for that is what stands in a text.
pub fn shape(doc: &Document) -> Vec<Line> {
    fn walk(doc: &Document, of: Option<RecordId>, depth: usize, out: &mut Vec<(usize, RecordId)>) {
        for arm in [false, true] {
            for id in doc.children(of) {
                let r = &doc.records[id];
                if !r.deleted && (r.kind == RecordKind::Else) == arm {
                    out.push((depth, *id));
                    walk(doc, Some(*id), depth + 1, out);
                }
            }
        }
    }
    let mut order = Vec::new();
    walk(doc, None, 0, &mut order);
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for r in doc.records.values() {
        let var = r.fields.get("var").and_then(|f| f.value.as_ref());
        let name = match r.kind {
            RecordKind::For => var.map(|v| v.0.to_string()),
            _ => r.name.as_ref().map(|n| n.to_string()),
        };
        if let Some(name) = name {
            names.insert(r.id.spelled(), name);
        }
    }
    for (n, (_, id)) in order.iter().enumerate() {
        names.insert(id.spelled(), format!("#{n}#"));
    }
    let say = |text: &str| {
        let mut text = text.to_string();
        for (id, name) in &names {
            text = text.replace(id.as_str(), name);
        }
        text
    };
    let line = |(depth, id): &(usize, RecordId)| {
        let r = &doc.records[id];
        let fields = r.fields.iter();
        let fields = fields.filter_map(|(k, f)| Some((say(k), say(&f.value.as_ref()?.0))));
        Line {
            depth: *depth,
            kind: say(&r.kind.to_text()),
            name: r.name.as_ref().map(|n| n.to_string()),
            fields: fields.collect(),
            note: r.note.clone(),
        }
    };
    order.iter().map(line).collect()
}

pub fn after(doc: &Document, ops: &[Op]) -> Document {
    let mut out = doc.clone();
    out.apply(&change(0xc0de, ops.to_vec()));
    out
}

/// Patches a text; the result reads as the edited document.
pub fn patched(text: &str, ops: &[Op]) -> String {
    let b = bare(text);
    let new = patch_all(text, &b.doc, &b.map, ops, catalog());
    let new = new.unwrap_or_else(|d| panic!("{text}\n{ops:?}\n{d:?}"));
    let (got, want) = (shape(&bare(&new).doc), shape(&after(&b.doc, ops)));
    assert_eq!(got, want, "{text}\n---\n{new}");
    new
}

/// Why a text refuses an edit.
pub fn refused(text: &str, ops: &[Op]) -> (&'static str, String) {
    let b = bare(text);
    let d = patch_all(text, &b.doc, &b.map, ops, catalog()).expect_err(text);
    (d.code, d.message)
}
