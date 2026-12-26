//! Work package: Language. Implements bare-mode documents (10.1) and the three-way import merge (10.4).
//!
//! Three readings of the document meet here, all in the ids of its records: the base, which is the text as it was when its
//! author got it; the edited text; and the document as it is now, printed and read again, so that all three have the same
//! canonical form. What differs between the first two is the author's edit and becomes ops. What differs between the first
//! and the third is what others did since, and is left alone or, where both touched one thing, reported.

use std::collections::{BTreeMap, BTreeSet};

use crate::diag::{codes, Diag};
use crate::doc::{Adjustment, Change, Document, Op, RecordKind, SlotName, APPLY_REV, OP_FORMAT};
use crate::expr::ExprSrc;
use crate::ids::{ChangeId, IdSource, Loc, RecordId, ReplicaId, Sym};
use crate::kinds::{Catalog, CATALOG_VERSION};
use crate::lang::bare::{read_as, Reading};
use crate::lang::bare_with;
use crate::lang::expr::checker::diag;
use crate::lang::expr::text::read_id;
use crate::lang::matching::{in_order, Matching, Node, Tree};
use crate::lang::printer::{made_up_name, print_with};
use crate::lang::sourcemap::SourceMap;

/// The base row of one text file path: "the text last exported to or imported from that path, its id map (the record id
/// of every node in it), and the confirmed sequence number the document had when the row was written" (10.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextBase {
    pub path: String,
    pub text: String,
    /// The record id of every node of `text`, in source order, a node before its children. The nil id stands for a
    /// statement that does not parse.
    pub idmap: Vec<RecordId>,
    pub seq: u64,
}

/// Builds the document of a bare `.oil` file, whose ids are "a pure function of its text"; the root is the hash of the
/// file's name. [`bare_with`] also gives the source map and the diagnostics. Section 10.1.
pub fn bare(name: &str, text: &str) -> Document {
    let catalog = Catalog::builtin(CATALOG_VERSION);
    bare_with(name, text, &catalog).doc
}

/// What an import yields: the edit, for `Replica::edit_based(label, ops, base_seq)`, which stamps the rest of the
/// `Change` (its id, `prev` and the log hash at `base_seq`), and the row to store with it (10.4).
///
/// In the two lists a `Loc` without a field stands for the name, the note or the place of its record, or for the record
/// itself, as in the notices of 10.6.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Imported {
    pub label: String,
    /// In the order of 10.4 step 5. Empty when the text says what the base says.
    pub ops: Vec<Op>,
    /// The sequence number of the base the text was edited from: what its author had seen.
    pub base_seq: u64,
    /// The new base row: the edited text and its id map. Its `seq` is that of the document when the text now says all that
    /// the document does, and otherwise still that of the old row: the author has not seen what the text does not show.
    pub base: TextBase,
    /// Fields where base, document and text hold three different values, each with the change that wrote the value the
    /// text's edit replaces. So are the other things an edit of the text meets that its author had not seen: a record that
    /// was deleted, a name that was taken, what stands in a block the text no longer has.
    pub both_changed: Vec<(Loc, ChangeId)>,
    /// Fields where the text still holds the base value while the document has moved on: left alone. Records that were
    /// added since are not listed.
    pub left_alone: Vec<Loc>,
}

/// Imports edited text: "a three-way merge that produces the ops a direct edit would have produced, never a comparison of
/// the text with the current document". `base` is the path's stored row (`Store::text_base`), for `--base` what `rebase`
/// returns, and for `--replace` a fresh export (`print_mapped`). `ids` gives new records their ids, in the order of the
/// text. A syntax error imports nothing, unless the base text has the same one in the same line: a document can hold what
/// the grammar refuses. Section 10.4.
///
/// The records in the diagnostics are places in the text, as in those of [`parse`](crate::lang::parse), whose source map
/// locates them.
pub fn import(
    doc: &Document,
    base: &TextBase,
    text: &str,
    ids: &mut dyn IdSource,
) -> Result<Imported, Vec<Diag>> {
    import_with(doc, base, text, ids, &Catalog::builtin(CATALOG_VERSION))
}

/// The document as text that is read again, with the ids of its records.
pub(super) fn as_text(doc: &Document, path: &str, catalog: &Catalog) -> (TextBase, Reading) {
    let base = print_with(doc, path, catalog).base;
    let read = read_as(&base.text, catalog, &base.idmap);
    (base, read)
}

pub(super) fn refused(message: String, place: usize) -> Diag {
    let mut d = diag(codes::E_IMPORT_BASE, message);
    let record = RecordId(place as u128);
    d.at = Some(Loc {
        record,
        field: None,
        tokens: None,
    });
    d
}

/// The mistakes of syntax in a text that the base text does not have.
pub(super) fn new_mistakes(was: &Reading, was_text: &str, now: &Reading, text: &str) -> Vec<Diag> {
    let line = |map: &SourceMap, text: &str, d: &Diag| {
        let at = d.at.as_ref().and_then(|l| map.locate(l));
        let n = at.map_or(0, |s| s.line as usize);
        let line = n.checked_sub(1).and_then(|n| text.lines().nth(n));
        (
            d.code,
            d.message.clone(),
            line.unwrap_or("").trim().to_string(),
        )
    };
    let mut known: BTreeMap<_, usize> = BTreeMap::new();
    for d in &was.syntax {
        *known.entry(line(&was.map, was_text, d)).or_default() += 1;
    }
    let new = |d: &&Diag| match known.get_mut(&line(&now.map, text, d)) {
        Some(n) if *n > 0 => {
            *n -= 1;
            false
        }
        _ => true,
    };
    now.syntax.iter().filter(new).cloned().collect()
}

fn loc(record: RecordId, field: Option<&Sym>) -> Loc {
    Loc {
        record,
        field: field.cloned(),
        tokens: None,
    }
}

/// The nodes of `to` that `from` has at another place: under another record, or in another order among those that stayed.
/// `heavy` ones stay in the order when either could.
pub(super) fn moved(
    from: &Tree,
    to: &Tree,
    heavy: &dyn Fn(RecordId) -> bool,
) -> BTreeSet<RecordId> {
    let mut out = BTreeSet::new();
    let mut bodies = vec![to.roots.as_slice()];
    bodies.extend(to.nodes.iter().map(|n| n.children.as_slice()));
    for body in bodies {
        let mut stayed: Vec<(RecordId, (usize, u64))> = Vec::new();
        for n in body {
            let Some(node) = to.nodes.get(*n) else {
                continue;
            };
            let Some(before) = from.at.get(&node.id) else {
                continue;
            };
            if from.parent_of(node.id) == Some(to.id_of(node.parent)) {
                let weight = if heavy(node.id) { 1 << 20 } else { 1 };
                stayed.push((node.id, (*before, weight)));
            } else {
                out.insert(node.id);
            }
        }
        let places: Vec<(usize, u64)> = stayed.iter().map(|(_, p)| *p).collect();
        let kept = in_order(&places);
        let gone = stayed.iter().zip(kept).filter(|(_, kept)| !kept);
        out.extend(gone.map(|((id, _), _)| *id));
    }
    out
}

/// What the text changes in one record.
#[derive(Default)]
struct Edit {
    name: Option<Option<Sym>>,
    fields: Vec<(Sym, Option<String>)>,
    note: Option<Option<String>>,
}

impl Edit {
    fn is_empty(&self) -> bool {
        self.name.is_none() && self.fields.is_empty() && self.note.is_none()
    }
}

/// The ops made so far, and the document that they lead to.
struct Script<'d> {
    doc: &'d Document,
    now: Document,
    ops: Vec<Op>,
    met: Vec<(Loc, ChangeId)>,
}

/// The id of the change that `Script` tries its ops as.
const TRIAL: ChangeId = ChangeId(u128::MAX);

impl Script<'_> {
    /// Notes that the edit meets something its author had not seen.
    fn meet(&mut self, at: Loc, by: ChangeId) {
        if !self.met.iter().any(|(l, _)| *l == at) {
            self.met.push((at, by));
        }
    }

    /// The change that last touched a slot.
    fn toucher(&self, id: RecordId, slot: &SlotName) -> ChangeId {
        let record = self.doc.records.get(&id);
        record.map_or(ChangeId::NIL, |r| r.slot(slot).touched)
    }

    /// The change that deleted a record or something above it. What this edit deletes itself does not count.
    fn deleter(&self, id: RecordId) -> Option<ChangeId> {
        let own = self.now.records.get(&id).into_iter();
        let mut over = own.chain(self.now.ancestors(id)).filter(|r| r.deleted);
        let by = over.next().map(|r| r.by.live.touched)?;
        (by != TRIAL).then_some(by)
    }

    fn add(&mut self, op: Op) -> Vec<Adjustment> {
        let change = Change {
            id: TRIAL,
            replica: ReplicaId(0),
            prev: ChangeId::NIL,
            base_seq: 0,
            base_hash: [0; 32],
            format: OP_FORMAT,
            apply_rev: APPLY_REV,
            label: String::new(),
            ops: vec![op],
        };
        let applied = self.now.apply(&change);
        self.ops.extend(change.ops);
        applied.adjusted.into_iter().map(|(_, how)| how).collect()
    }

    /// Where the node `n` of the text goes in the document: behind the nearest node before it that is in its place. Two
    /// arms of an `if` that the text shows as one (2.6) are one body here.
    fn spot(
        &self,
        text: &Tree,
        n: usize,
        waiting: &BTreeSet<RecordId>,
    ) -> (Option<RecordId>, Option<RecordId>) {
        let parent = text.nodes.get(n).and_then(|n| n.parent);
        let under = text.id_of(parent);
        let siblings = text.below(parent);
        // The nodes stand in source order.
        let place = siblings.partition_point(|s| *s < n);
        let before = siblings.iter().take(place).rev();
        let arm_of = |id: Option<RecordId>| {
            let r = id.and_then(|id| self.now.records.get(&id));
            r.filter(|r| r.kind == RecordKind::Else).map(|r| r.parent)
        };
        for id in before.filter_map(|s| text.id_of(Some(*s))) {
            let above = self.now.records.get(&id).filter(|_| !waiting.contains(&id));
            let Some(above) = above.map(|r| r.parent) else {
                continue;
            };
            let arms = arm_of(above).is_some() && arm_of(above) == arm_of(under);
            if above == under || arms {
                return (above, Some(id));
            }
        }
        (under, None)
    }
}

/// [`import`] with the kinds of a catalogue.
pub fn import_with(
    doc: &Document,
    base: &TextBase,
    text: &str,
    ids: &mut dyn IdSource,
    catalog: &Catalog,
) -> Result<Imported, Vec<Diag>> {
    let was = read_as(&base.text, catalog, &base.idmap);
    let old = Tree::of(&was);
    let kind_is = |n: &Node| doc.records.get(&n.id).is_none_or(|r| r.kind == n.kind);
    if was.ids != base.idmap || !old.nodes.iter().all(kind_is) {
        let message = "the text that was stored for this file does not fit the document any more: import it with `--replace`, which makes the document equal the text";
        return Err(vec![refused(message.into(), 0)]);
    }
    let first = read_as(text, catalog, &[]);
    let other = first
        .header
        .filter(|h| *h != doc.id && was.header != Some(*h));
    if let Some(other) = other.filter(|_| !old.nodes.is_empty()) {
        let message = format!(
            "this text was exported from another document, {:032x}: without its first line it is imported into this one",
            other.0
        );
        return Err(vec![refused(message, 0)]);
    }
    let mistakes = new_mistakes(&was, &base.text, &first, text);
    if !mistakes.is_empty() {
        return Err(mistakes);
    }

    // Which statement is which record.
    let edited = Tree::of(&first);
    let same = if text == base.text {
        Matching::same(&old, &edited)
    } else {
        Matching::new(&old, &edited)
    };
    let mut known = vec![RecordId::NIL; first.ids.len()];
    let mut used: BTreeSet<RecordId> = BTreeSet::new();
    let given: BTreeSet<RecordId> = first.nameless.values().copied().collect();
    for (n, node) in edited.nodes.iter().enumerate() {
        let own = same.from.get(n).copied().flatten();
        let own = old.id_of(own).or_else(|| {
            // A record that was written with an id that is still free takes it.
            let id = first.nameless.get(&node.id).filter(|id| **id == node.id)?;
            let free = !doc.records.contains_key(id) && !old.at.contains_key(id);
            free.then_some(*id)
        });
        let id = own.unwrap_or_else(|| loop {
            let id = RecordId(ids.next());
            let free = !doc.records.contains_key(&id) && !old.at.contains_key(&id);
            if id != RecordId::NIL && free && !used.contains(&id) && !given.contains(&id) {
                break id;
            }
        });
        used.insert(id);
        if let Some(k) = known.get_mut(node.place) {
            *k = id;
        }
    }
    let new = Tree::of(&read_as(text, catalog, &known));
    let (_, current) = as_text(doc, &base.path, catalog);
    let current = Tree::of(&current);
    Ok(Merge {
        doc,
        base,
        old: &old,
        new: &new,
        current: &current,
    }
    .run(text, known))
}

struct Merge<'a> {
    doc: &'a Document,
    base: &'a TextBase,
    old: &'a Tree,
    new: &'a Tree,
    current: &'a Tree,
}

impl Merge<'_> {
    /// The record has been in the document. One that has not stands in a base whose import was undone before it was sent.
    fn exists(&self, id: RecordId) -> bool {
        self.doc.records.contains_key(&id)
    }

    /// The name that the base has for a record, unless the printer had to make one up.
    fn old_name(&self, node: &Node) -> Option<Sym> {
        let name = node.name.clone()?;
        let record = self.doc.records.get(&node.id);
        let still = self.current.get(node.id);
        let still = still.is_some_and(|c| c.name.as_ref() == Some(&name));
        // Since then someone may have taken a real name away, for which the printer made up the same.
        let still = still && self.doc.seq == self.base.seq;
        let made_up = record.is_some_and(|r| {
            // Nobody has touched the name since the record was made, so nobody took one away.
            let first = r.by.name.touched;
            let fresh = first == r.by.live.touched && first == r.by.note.touched;
            r.name.is_none() && (still || fresh && made_up_name(self.doc, r, &name))
        });
        (!made_up).then_some(name)
    }

    /// The record has another name in the document than the base says.
    fn renamed(&self, node: &Node) -> bool {
        let record = self.doc.records.get(&node.id);
        let Some((record, current)) = record.zip(self.current.get(node.id)) else {
            return false;
        };
        match (node.nameless(), current.nameless()) {
            // The text shows a name where there is none, and for a loop none where there may be one.
            (false, false) => {
                let name = current.name.as_ref().filter(|_| record.name.is_some());
                name != self.old_name(node).as_ref()
            }
            (true, false) => record.name.is_some() && current.name.is_some(),
            // One that cannot be written, or none where there has to be one.
            (false, true) => record.name != self.old_name(node),
            (true, true) => false,
        }
    }

    fn edit(&self, old: &Node, new: &Node) -> Edit {
        let mut out = Edit::default();
        // An id in the place of the name does not say that there is none: it can be one that cannot be written there (2.4).
        if !new.nameless() && new.name != self.old_name(old) {
            out.name = Some(new.name.clone());
        }
        if new.note != old.note {
            out.note = Some(new.note.clone());
        }
        let keys: BTreeSet<&Sym> = old.fields.keys().chain(new.fields.keys()).collect();
        for key in keys {
            let (was, now) = (old.fields.get(key), new.fields.get(key));
            // A name in it may mean another record than it did although nobody touched the field itself.
            let written = old.written.get(key) != new.written.get(key);
            if was != now && (written || !self.field_moved(old, key)) {
                out.fields.push((key.clone(), now.cloned()));
            }
        }
        out
    }

    /// The document has another value than the base says, or the record is no longer there.
    fn field_moved(&self, old: &Node, key: &Sym) -> bool {
        let current = self.current.get(old.id);
        current.is_some_and(|c| c.fields.get(key) != old.fields.get(key))
    }

    fn run(&self, text: &str, known: Vec<RecordId>) -> Imported {
        let (old, new) = (self.old, self.new);
        let mut edits: BTreeMap<RecordId, Edit> = BTreeMap::new();
        for node in &new.nodes {
            if let Some(was) = old.get(node.id) {
                edits.insert(node.id, self.edit(was, node));
            }
        }
        let mut moves = moved(old, new, &|_| false);
        moves.extend(self.caught());
        // Where one of two neighbours has moved, it is the one whose place was written.
        let stayed = |id: RecordId| {
            let by = self.doc.records.get(&id).map(|r| r.by);
            by.is_some_and(|by| by.place.touched == by.live.touched)
        };
        let foreign = moved(old, self.current, &stayed);
        let fresh = self.fresh(&edits, &moves);

        let mut script = Script {
            doc: self.doc,
            now: self.doc.clone(),
            ops: Vec::new(),
            met: Vec::new(),
        };
        self.delete(&mut script, &foreign);
        let mut names = self.free_names(&mut script, &edits, &moves, &fresh);
        let mut waiting: BTreeSet<RecordId> = moves.difference(&fresh).copied().collect();
        for (n, node) in new.nodes.iter().enumerate() {
            if fresh.contains(&node.id) {
                self.insert(&mut script, n, &waiting);
            }
        }
        for (n, node) in new.nodes.iter().enumerate() {
            if waiting.remove(&node.id) {
                self.relocate(&mut script, n, &waiting, &foreign);
            }
        }
        let kept = |id: &RecordId| self.exists(*id) && !fresh.contains(id);
        for node in &new.nodes {
            let Some(edit) = edits.get(&node.id).filter(|_| kept(&node.id)) else {
                continue;
            };
            let name = edit.name.clone().or(names.remove(&node.id));
            if let Some(name) = name {
                self.name(&mut script, node, name);
            }
        }
        for node in &new.nodes {
            let Some(edit) = edits.get(&node.id).filter(|_| kept(&node.id)) else {
                continue;
            };
            for (key, value) in &edit.fields {
                self.field(&mut script, node.id, key, value.as_ref());
            }
        }
        for node in &new.nodes {
            let edit = edits.get(&node.id).filter(|_| kept(&node.id));
            if let Some(note) = edit.and_then(|e| e.note.clone()) {
                self.note(&mut script, node.id, note);
            }
        }

        let left_alone = self.left_alone(&edits, &moves, &foreign, &fresh);
        let unseen = |n: &Node| !old.at.contains_key(&n.id);
        let behind = !left_alone.is_empty()
            || !script.met.is_empty()
            || self.current.nodes.iter().any(unseen);
        let file = self.base.path.rsplit(['/', '\\']).next().unwrap_or("");
        Imported {
            label: format!("import {file}").trim_end().to_string(),
            ops: script.ops,
            base_seq: self.base.seq,
            base: TextBase {
                path: self.base.path.clone(),
                text: text.into(),
                idmap: known,
                seq: if behind { self.base.seq } else { self.doc.seq },
            },
            both_changed: script.met,
            left_alone,
        }
    }

    /// The records of the text that others have put into something that the text deletes. They go back to where the text has
    /// them, for nobody has deleted them.
    fn caught(&self) -> Vec<RecordId> {
        let goes = |id: RecordId| self.old.at.contains_key(&id) && !self.new.at.contains_key(&id);
        let stays = self.new.nodes.iter().filter(|n| self.doc.is_live(n.id));
        let into = |n: &&Node| self.doc.ancestors(n.id).any(|r| goes(r.id));
        let out = |n: &&Node| {
            // Only the outermost: the rest is in it still, or moves by itself.
            let above = self.doc.records.get(&n.id).and_then(|r| r.parent);
            above.is_none_or(|p| !self.new.at.contains_key(&p))
        };
        stays.filter(into).filter(out).map(|n| n.id).collect()
    }

    /// The nodes that need an `Insert`: those that are new, and those that the document has lost altogether and the edit
    /// needs again.
    fn fresh(
        &self,
        edits: &BTreeMap<RecordId, Edit>,
        moves: &BTreeSet<RecordId>,
    ) -> BTreeSet<RecordId> {
        let known = |n: &&Node| self.old.at.contains_key(&n.id);
        let new = self.new.nodes.iter().filter(|n| !known(n)).map(|n| n.id);
        let mut out: BTreeSet<RecordId> = new.collect();
        let lost = self
            .new
            .nodes
            .iter()
            .filter(|n| known(n) && !self.exists(n.id));
        let lost: Vec<&Node> = lost.collect();
        let touched =
            |id: &RecordId| moves.contains(id) || edits.get(id).is_some_and(|e| !e.is_empty());
        out.extend(lost.iter().map(|n| n.id).filter(touched));
        let mut more = !lost.is_empty();
        while more {
            let mut wanted: BTreeSet<RecordId> = BTreeSet::new();
            for node in &self.new.nodes {
                let edit = edits.get(&node.id);
                if out.contains(&node.id) || moves.contains(&node.id) {
                    wanted.extend(self.new.id_of(node.parent));
                }
                if out.contains(&node.id) {
                    node.fields
                        .iter()
                        .for_each(|(k, v)| wanted.extend(ids_in(k).chain(ids_in(v))));
                    wanted.extend(definition(&node.kind));
                } else if let Some(e) = edit {
                    let set = e.fields.iter().filter_map(|(_, v)| v.as_ref());
                    set.for_each(|v| wanted.extend(ids_in(v)));
                }
            }
            let next = lost.iter().map(|n| n.id).filter(|id| wanted.contains(id));
            let before = out.len();
            out.extend(next);
            more = out.len() > before;
        }
        out
    }

    /// "`Delete` for removed nodes": it hides what stands in the record, which has no op of its own.
    fn delete(&self, script: &mut Script, foreign: &BTreeSet<RecordId>) {
        for node in &self.old.nodes {
            let id = node.id;
            if self.new.at.contains_key(&id) || !self.exists(id) {
                continue;
            }
            let above = self.old.id_of(node.parent);
            let above = above.filter(|p| !self.new.at.contains_key(p) && self.exists(*p));
            if above.is_some() {
                if !script.now.is_live(id) {
                    continue;
                }
                if foreign.contains(&id) {
                    // Someone has taken it out of what the text deletes.
                    script.meet(loc(id, None), script.toucher(id, &SlotName::Place));
                    continue;
                }
            }
            if script.deleter(id).is_none() {
                self.lose(script, id, foreign, false);
            }
            script.add(Op::Delete { id });
        }
    }

    /// Reports what a `Delete` of a record hides, or its `Move` `into` one that is deleted, although the author of the text
    /// had not seen it.
    fn lose(&self, script: &mut Script, from: RecordId, foreign: &BTreeSet<RecordId>, into: bool) {
        let mut open = vec![from];
        while let Some(id) = open.pop() {
            let Some(record) = self.doc.records.get(&id).filter(|r| !r.deleted) else {
                continue;
            };
            // What the text still has moves out with all that is in it.
            if id != from && !into && self.new.at.contains_key(&id) {
                continue;
            }
            open.extend(self.doc.children(Some(id)).iter().rev());
            match self.old.get(id) {
                Some(node) => {
                    if foreign.contains(&id) || self.unshown(id) {
                        script.meet(loc(id, None), record.by.place.touched);
                    }
                    self.changes(script, node);
                }
                // The text shows two arms of an `if` as one (2.6), and of the second it says nothing.
                None if record.kind == RecordKind::Else && self.unshown(id) => {}
                None => script.meet(loc(id, None), record.by.place.touched),
            }
        }
    }

    /// Reports every slot of a record that the document has another value in than the base.
    fn changes(&self, script: &mut Script, node: &Node) {
        let Some(current) = self.current.get(node.id) else {
            return;
        };
        let keys = node.fields.keys().chain(current.fields.keys());
        for key in keys.collect::<BTreeSet<_>>() {
            if self.field_moved(node, key) {
                let slot = SlotName::Field(key.clone());
                script.meet(loc(node.id, Some(key)), script.toucher(node.id, &slot));
            }
        }
        if self.renamed(node) {
            script.meet(loc(node.id, None), script.toucher(node.id, &SlotName::Name));
        }
        if current.note != node.note {
            script.meet(loc(node.id, None), script.toucher(node.id, &SlotName::Note));
        }
    }

    /// Takes the names away from records that give them up, where another record of the text has the name in the same
    /// scope: the order of 10.4 would give it a suffix. What each is to be called is returned.
    fn free_names(
        &self,
        script: &mut Script,
        edits: &BTreeMap<RecordId, Edit>,
        moves: &BTreeSet<RecordId>,
        fresh: &BTreeSet<RecordId>,
    ) -> BTreeMap<RecordId, Option<Sym>> {
        let changes =
            |id: &RecordId| moves.contains(id) || edits.get(id).is_some_and(|e| e.name.is_some());
        let mut taken: BTreeMap<(Option<RecordId>, &Sym), Vec<RecordId>> = BTreeMap::new();
        for (n, node) in self.new.nodes.iter().enumerate() {
            let comes = fresh.contains(&node.id) || changes(&node.id) || self.shifts(n);
            if let Some(name) = node.name.as_ref().filter(|_| comes) {
                let scope = self.new.scope_of(n);
                taken.entry((scope, name)).or_default().push(node.id);
            }
        }
        let mut out = BTreeMap::new();
        for (n, node) in self.new.nodes.iter().enumerate() {
            let own = edits.get(&node.id).is_some_and(|e| e.name.is_some());
            let leaves = own || self.shifts(n);
            if !leaves || fresh.contains(&node.id) || !self.doc.is_live(node.id) {
                continue;
            }
            let name = self.doc.records.get(&node.id).and_then(|r| r.name.as_ref());
            let Some(name) = name else {
                continue;
            };
            let place = (self.doc.scope_of(node.id), name);
            let others = taken.get(&place).into_iter().flatten();
            if others.clone().any(|id| *id != node.id) {
                script.add(Op::SetName {
                    id: node.id,
                    name: None,
                });
                let own = edits.get(&node.id).and_then(|e| e.name.clone());
                out.insert(node.id, own.unwrap_or_else(|| Some(name.clone())));
            }
        }
        out
    }

    /// The name of the node lives in another scope than before, because something round it has moved.
    fn shifts(&self, n: usize) -> bool {
        let id = self.new.id_of(Some(n));
        let before = id.and_then(|id| self.old.at.get(&id));
        before.is_some_and(|m| self.old.scope_of(*m) != self.new.scope_of(n))
    }

    /// Reports an op on a record that is deleted, or in one that is.
    fn met_deleted(&self, script: &mut Script, id: RecordId, at: Loc) {
        if let Some(by) = script.deleter(id) {
            script.meet(at, by);
        }
    }

    /// Others have put the record where no text can show it.
    fn unshown(&self, id: RecordId) -> bool {
        self.doc.is_live(id) && !self.current.at.contains_key(&id)
    }

    /// Reports an op on a record of which the text as it would be now says nothing.
    fn met_unshown(&self, script: &mut Script, id: RecordId) {
        if self.unshown(id) {
            script.meet(loc(id, None), script.toucher(id, &SlotName::Place));
        }
    }

    fn insert(&self, script: &mut Script, n: usize, waiting: &BTreeSet<RecordId>) {
        let Some(node) = self.new.nodes.get(n) else {
            return;
        };
        let (parent, after) = script.spot(self.new, n, waiting);
        if let Some(parent) = parent {
            self.met_deleted(script, parent, loc(node.id, None));
        }
        if self.old.at.contains_key(&node.id) {
            script.meet(loc(node.id, None), ChangeId::NIL);
        }
        let fields = node.fields.iter();
        let how = script.add(Op::Insert {
            id: node.id,
            parent,
            after,
            kind: node.kind.clone(),
            name: node.name.clone(),
            fields: fields
                .map(|(k, v)| (k.clone(), ExprSrc(v.as_str().into())))
                .collect(),
            note: node.note.clone(),
        });
        self.met_names(script, how);
    }

    fn relocate(
        &self,
        script: &mut Script,
        n: usize,
        waiting: &BTreeSet<RecordId>,
        foreign: &BTreeSet<RecordId>,
    ) {
        let Some(id) = self.new.id_of(Some(n)) else {
            return;
        };
        let (parent, after) = script.spot(self.new, n, waiting);
        self.met_deleted(script, id, loc(id, None));
        self.met_unshown(script, id);
        if parent.is_some_and(|p| !script.now.is_live(p)) && self.doc.is_live(id) {
            self.lose(script, id, foreign, true);
        }
        if let Some(parent) = parent {
            self.met_deleted(script, parent, loc(id, None));
        }
        let there = self
            .current
            .at
            .get(&id)
            .and_then(|n| self.current.before(*n));
        let same = self.current.parent_of(id) == Some(parent) && there == self.new.before(n);
        if foreign.contains(&id) && !same {
            script.meet(loc(id, None), script.toucher(id, &SlotName::Place));
        }
        let how = script.add(Op::Move { id, parent, after });
        if how.iter().any(Adjustment::is_no_op) {
            // Others have put the new parent into this record.
            let above = script.now.ancestors(parent.unwrap_or(id));
            let above: Vec<RecordId> = parent.into_iter().chain(above.map(|r| r.id)).collect();
            let moved = above.iter().find(|a| {
                let base = self.old.parent_of(**a);
                base.is_some() && base != self.current.parent_of(**a)
            });
            let by = script.toucher(*moved.unwrap_or(&id), &SlotName::Place);
            script.meet(loc(id, None), by);
        }
        self.met_names(script, how);
    }

    /// Reports the names that had to give way to one that the text does not know of.
    fn met_names(&self, script: &mut Script, how: Vec<Adjustment>) {
        for how in how {
            let Adjustment::Renamed(id, _) = how else {
                continue;
            };
            let Some(name) = self.new.get(id).and_then(|n| n.name.clone()) else {
                // Its name is one that the text does not show.
                script.meet(loc(id, None), script.toucher(id, &SlotName::Name));
                continue;
            };
            let scope = script.now.scope_of(id);
            let holds = |r: &&crate::doc::Record| {
                r.id != id
                    && r.name.as_ref() == Some(&name)
                    && script.now.scope_of(r.id) == scope
                    && script.now.is_live(r.id)
            };
            let holder = script.now.records.values().find(holds).map(|r| r.id);
            // A name that the text itself gives twice is its author's own mistake.
            let own = holder.and_then(|h| self.new.get(h));
            if own.is_none_or(|n| n.name.as_ref() != Some(&name)) {
                let by = script.toucher(holder.unwrap_or(id), &SlotName::Name);
                script.meet(loc(id, None), by);
            }
        }
    }

    fn name(&self, script: &mut Script, node: &Node, name: Option<Sym>) {
        let id = node.id;
        self.met_deleted(script, id, loc(id, None));
        self.met_unshown(script, id);
        let there = self.doc.records.get(&id).and_then(|r| r.name.clone());
        // Also a name that the base text could not show, which its author has not seen therefore.
        let seen = self.old.get(id).and_then(|n| self.old_name(n));
        if there != seen && there != name {
            script.meet(loc(id, None), script.toucher(id, &SlotName::Name));
        }
        let how = script.add(Op::SetName { id, name });
        self.met_names(script, how);
    }

    fn field(&self, script: &mut Script, id: RecordId, key: &Sym, value: Option<&String>) {
        self.met_deleted(script, id, loc(id, Some(key)));
        self.met_unshown(script, id);
        let there = self.current.get(id).map(|n| n.fields.get(key));
        if self.old.get(id).is_some_and(|n| self.field_moved(n, key)) && there != Some(value) {
            let slot = SlotName::Field(key.clone());
            script.meet(loc(id, Some(key)), script.toucher(id, &slot));
        }
        script.add(Op::SetField {
            id,
            field: key.clone(),
            value: value.map(|v| ExprSrc(v.as_str().into())),
        });
        // A parameter of a definition can be stored under its bare name too, which would now say something else.
        let param = read_id(key).and_then(|p| self.doc.records.get(&p)?.name.clone());
        let record = self.doc.records.get(&id);
        let twin = param.filter(|p| {
            let field = record.and_then(|r| r.fields.get(p));
            field.is_some_and(|f| f.value.is_some())
        });
        if let Some(field) = twin {
            script.add(Op::SetField {
                id,
                field,
                value: None,
            });
        }
    }

    fn note(&self, script: &mut Script, id: RecordId, note: Option<String>) {
        self.met_deleted(script, id, loc(id, None));
        self.met_unshown(script, id);
        let (was, now) = (self.old.get(id), self.current.get(id));
        if let (Some(was), Some(now)) = (was, now) {
            if now.note != was.note && now.note != note {
                script.meet(loc(id, None), script.toucher(id, &SlotName::Note));
            }
        }
        script.add(Op::SetNote { id, note });
    }

    /// What the document has changed since the base and the text has not.
    fn left_alone(
        &self,
        edits: &BTreeMap<RecordId, Edit>,
        moves: &BTreeSet<RecordId>,
        foreign: &BTreeSet<RecordId>,
        fresh: &BTreeSet<RecordId>,
    ) -> Vec<Loc> {
        let mut out = Vec::new();
        let none = Edit::default();
        for node in &self.new.nodes {
            let id = node.id;
            let Some(was) = self.old.get(id).filter(|_| !fresh.contains(&id)) else {
                continue;
            };
            let edit = edits.get(&id).unwrap_or(&none);
            let Some(now) = self.current.get(id) else {
                // Of what is gone the outermost record says it.
                let above = self.new.id_of(node.parent);
                let first = above.is_none_or(|p| self.current.at.contains_key(&p));
                if first && edit.is_empty() && !moves.contains(&id) {
                    out.push(loc(id, None));
                }
                continue;
            };
            let keys = was.fields.keys().chain(now.fields.keys());
            for key in keys.collect::<BTreeSet<_>>() {
                let set = edit.fields.iter().any(|(k, _)| k == key);
                if !set && self.field_moved(was, key) {
                    out.push(loc(id, Some(key)));
                }
            }
            // Not when the printer makes up the name that was taken away.
            let name = edit.name.is_none() && self.renamed(was) && now.name != was.name;
            let note = edit.note.is_none() && now.note != was.note;
            let place = !moves.contains(&id) && foreign.contains(&id);
            if name || note || place {
                out.push(loc(id, None));
            }
        }
        out
    }
}

/// The ids in a stored text.
pub(super) fn ids_in(text: &str) -> impl Iterator<Item = RecordId> + '_ {
    text.match_indices('@')
        .filter_map(|(at, _)| read_id(text.get(at..at + 27)?))
}

/// The definition that a kind is.
pub(super) fn definition(kind: &RecordKind) -> Option<RecordId> {
    match kind {
        RecordKind::Block(crate::expr::KindRef::Defined(id))
        | RecordKind::Defaults(crate::expr::KindRef::Defined(id)) => Some(*id),
        _ => None,
    }
}
