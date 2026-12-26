//! From the drafts of a [`Builder`] to a document: what the reader of a text does with its tree (9.9, 10.1).

use std::collections::{BTreeMap, BTreeSet};

use super::{Arg, Builder, Draft};
use crate::diag::{codes, Diag, Severity};
use crate::doc::{is_name, Document, Op, RecordKind};
use crate::expr::ExprSrc;
use crate::ids::{Loc, RecordId, Sym};
use crate::kinds::{Catalog, CATALOG_VERSION};
use crate::lang::bare::{doc_id, resolve_written, unwritten};
use crate::lang::check;
use crate::lang::expr::names::{writable, writable_block};
use crate::lang::expr::parse::error;
use crate::lang::expr::text::expr_text;

fn at(code: &'static str, record: RecordId, field: Option<Sym>, message: String) -> Diag {
    let mut d = error(code, message);
    d.at = Some(Loc {
        record,
        field,
        tokens: None,
    });
    d
}

impl Arg {
    /// The value as OIL source; a block is named by its id.
    fn source(&self) -> String {
        match self {
            Arg::Expr(e) => expr_text(e),
            Arg::Source(text) => text.to_string(),
        }
    }
}

/// The statements of the language that hold statements (9.2).
fn holds(kind: &RecordKind) -> bool {
    use RecordKind::*;
    matches!(kind, Group | Define | For | If | Else | Section(_))
}

/// What the grammar would not have let through. The drafts may stand in the records of `doc`.
fn misplaced(drafts: &[Draft], doc: &Document) -> Vec<Diag> {
    let there = doc.records.values().filter(|r| doc.is_live(r.id));
    let mut kinds: BTreeMap<RecordId, &RecordKind> = there.map(|r| (r.id, &r.kind)).collect();
    kinds.extend(drafts.iter().map(|d| (d.id, &d.kind)));
    let mut taken: BTreeSet<RecordId> = doc.records.keys().copied().collect();
    taken.insert(RecordId::NIL);
    let mut arms: BTreeSet<Option<RecordId>> = BTreeSet::new();
    let mut out = Vec::new();
    for d in drafts {
        if !taken.insert(d.id) {
            let message = "the id of this statement is that of another record: `with_ids` takes a source of new ones";
            out.push(at(codes::E_PATCH, d.id, None, message.into()));
        }
        let above = d.parent.map(|p| kinds.get(&p).copied());
        let fits = match above {
            None => d.kind.may_stand_under(None),
            Some(Some(k)) => holds(k) && d.kind.may_stand_under(Some(k)),
            Some(None) => false,
        };
        if !fits {
            let message = "a statement of this kind cannot stand there: only the file, a `group`, a `define`, a `for` \
                           and an `if` hold statements, a section stands in a `define` and an `else` in an `if`";
            out.push(at(codes::E_NEST, d.id, None, message.into()));
        }
        if d.kind == RecordKind::Else && !arms.insert(d.parent) {
            let message = "an `if` has one `else`".to_string();
            out.push(at(codes::E_PARSE, d.id, None, message));
        }
        let block = matches!(d.kind, RecordKind::Block(_) | RecordKind::Group);
        let good = |n: &str| {
            is_name(n)
                && if block {
                    writable_block(n)
                } else {
                    writable(n)
                }
        };
        if let Some(name) = d.name.as_ref().filter(|n| !good(n)) {
            let message = format!("`{name}` cannot be a name: a name is 1 to 64 letters, digits and `_`, does not begin with a digit, and is no word of the language");
            out.push(at(codes::E_PARSE, d.id, None, message));
        }
        let mut seen: BTreeSet<&Sym> = BTreeSet::new();
        for (key, _) in &d.fields {
            if !seen.insert(key) {
                let message = format!("`{key}` is given twice");
                out.push(at(codes::E_PARAM_BOTH, d.id, Some(key.clone()), message));
            }
        }
    }
    out
}

impl Builder {
    /// The document, after "the same static checks as a text import". Its records have the ids that
    /// [`BlockBuilder::id`](super::BlockBuilder::id) gave out, and are otherwise those that a bare file of the same
    /// statements has. Section 9.9.
    ///
    /// An error in any statement refuses the whole; warnings do not, and `lang::check` gives them again.
    pub fn finish(self) -> Result<Document, Vec<Diag>> {
        self.finish_with(&Catalog::builtin(CATALOG_VERSION))
    }

    /// [`finish`](Builder::finish) with the kinds of a catalogue.
    pub fn finish_with(self, catalog: &Catalog) -> Result<Document, Vec<Diag>> {
        let id = self.doc.unwrap_or_else(|| doc_id("model"));
        self.draw_up(catalog, &Document::new(id), None)
    }

    /// "The same edit operations as the text importer": the insertions that make the blocks in `doc`, in the record
    /// `parent` or at the top for None, each behind the one before it. The first goes behind `after`, or before all others
    /// for None, as in [`Op::Insert`]. [`Builder::body`] of a record of `doc` adds to the end of its body. Section 9.9.
    ///
    /// The blocks are read where they will stand: they can name what has a name there, and mention any record by its id.
    /// They are checked there too, and an error that they bring to a record of `doc` refuses them as well. `doc` has blocks,
    /// so the ids come from a source of its own, see [`Builder::with_ids`].
    pub fn ops_with(
        mut self,
        catalog: &Catalog,
        doc: &Document,
        parent: Option<RecordId>,
        after: Option<RecordId>,
    ) -> Result<Vec<Op>, Vec<Diag>> {
        for d in self.drafts.iter_mut().filter(|d| d.parent.is_none()) {
            d.parent = parent;
        }
        let ids: Vec<RecordId> = self.drafts.iter().map(|d| d.id).collect();
        let whole = self.draw_up(catalog, doc, Some((parent, after)))?;
        // They were made in this order: what holds others before those, and each behind its sibling.
        let insertion = |id: &RecordId| {
            let r = whole.records.get(id)?;
            let siblings = whole.children(r.parent);
            let place = siblings.iter().position(|s| s == id)?;
            let set = |(k, f): (&Sym, &crate::doc::Field)| {
                let value: ExprSrc = f.value.clone()?;
                Some((k.clone(), value))
            };
            Some(Op::Insert {
                id: *id,
                parent: r.parent,
                after: place.checked_sub(1).and_then(|p| siblings.get(p)).copied(),
                kind: r.kind.clone(),
                name: r.name.clone(),
                fields: r.fields.iter().filter_map(set).collect(),
                note: r.note.clone(),
            })
        };
        Ok(ids.iter().filter_map(insertion).collect())
    }

    /// The document `doc` with the drafts in it, read and checked. Those that stand directly in `place.0` begin behind
    /// `place.1`; others go to the end of what they stand in.
    fn draw_up(
        self,
        catalog: &Catalog,
        doc: &Document,
        place: Option<(Option<RecordId>, Option<RecordId>)>,
    ) -> Result<Document, Vec<Diag>> {
        let mut found = misplaced(&self.drafts, doc);
        // A tree with a hole in it cannot be walked, nor one with two records of one id.
        let holes = [codes::E_NEST, codes::E_PATCH];
        if found.iter().any(|d| holes.contains(&d.code)) {
            return Err(found);
        }
        let mut written = doc.clone();
        let mut new: BTreeSet<RecordId> = BTreeSet::new();
        let mut last = place.and_then(|(_, after)| after);
        for d in self.drafts {
            let siblings = written.order.entry(d.parent).or_default();
            let at = match place {
                Some((parent, _)) if parent == d.parent => match last.replace(d.id) {
                    None => Some(0),
                    Some(after) => siblings.iter().position(|s| *s == after).map(|n| n + 1),
                },
                _ => None,
            };
            siblings.insert(at.unwrap_or(siblings.len()), d.id);
            let fields = d.fields.iter().map(|(k, v)| (k.clone(), v.source()));
            let record = unwritten(d.id, d.parent, d.kind, d.name, fields.collect(), d.note);
            new.insert(d.id);
            written.records.insert(d.id, record);
        }
        let (mut out, wrong) = resolve_written(written, catalog);
        // What was there is as it was.
        for r in doc.records.values() {
            out.records.insert(r.id, r.clone());
        }
        let mut told: BTreeSet<(RecordId, Option<Sym>)> = BTreeSet::new();
        for (record, field, problems) in wrong.into_iter().filter(|(id, ..)| new.contains(id)) {
            for mut d in problems {
                let tokens = d.at.and_then(|at| at.tokens);
                let field = Some(field.clone());
                d.at = Some(Loc {
                    record,
                    field,
                    tokens,
                });
                // Its fixes are for a record that has no id yet.
                d.fixes.clear();
                found.push(d);
            }
            told.insert((record, Some(field)));
        }
        let place = |d: &Diag| d.at.as_ref().map(|at| (at.record, at.field.clone()));
        let before: BTreeSet<_> = match doc.records.is_empty() {
            true => BTreeSet::new(),
            false => {
                let all = check(doc, catalog).into_iter();
                all.map(|d| (d.code, place(&d), d.message)).collect()
            }
        };
        let more = check(&out, catalog).into_iter().filter(|d| {
            let at = place(d);
            let own = at.as_ref().is_some_and(|(id, _)| new.contains(id));
            let known = !own && before.contains(&(d.code, at.clone(), d.message.clone()));
            !known && !at.is_some_and(|p| told.contains(&p))
        });
        found.extend(more);
        match found.iter().any(|d| d.severity == Severity::Error) {
            true => Err(found),
            false => Ok(out),
        }
    }
}
