//! Work package: Language. Implements in-place patching of a bare file (2.8).
//!
//! The ops are applied to the document first, and what then differs from the document of the text is what the text must
//! say differently. Each difference is an edit of the smallest piece of text that shows it: a value, a clause, a line of a
//! body, a name with every token that means it, a statement. Everything else stays byte for byte.
//!
//! A patch proves its own output, as the printer does: the new text is read again and compared with the edited document.
//! Where moving a statement has changed what a name means at some place, the field there is written again; where it cannot
//! be, and for a rename always, the patch is refused.

use std::collections::{BTreeMap, BTreeSet};

use crate::diag::{codes, Diag};
use crate::doc::{
    is_name, keys, Adjustment, Change, Document, Op, Record, RecordKind, APPLY_REV, OP_FORMAT,
};
use crate::expr::KindRef;
use crate::ids::{ChangeId, Loc, RecordId, ReplicaId, Sym};
use crate::kinds::{Catalog, CATALOG_VERSION};
use crate::lang::ast::{Body, Else, Entry, Field, Item, Name, Stmt, Trivia};
use crate::lang::bare::{read_as, relabel, relabel_kind};
use crate::lang::check::check;
use crate::lang::expr::checker::{diag, Checker};
use crate::lang::expr::lexer::{ByteSpan, Comment};
use crate::lang::expr::names::{text_of, writable, writable_block};
use crate::lang::expr::parse::{parse_expr, relation, relation_word};
use crate::lang::expr::text::{canonical, expr_text, pieces, read_id, spell_id};
use crate::lang::matching::{in_order, texts, Tree};
use crate::lang::parser::{parse, problems};
use crate::lang::printer::{fits_before_body, lists, reads, Scribe};
use crate::lang::SourceMap;

/// Applies one op to the text of a bare file in place: it "replaces one field's span or one statement's span, or inserts
/// a printed statement, and nothing else in the file is touched". A `SetName` patches the declaration and every token
/// that resolves to the record, and is refused with `E-RENAME-CAPTURE` when the new name would be captured. Section 2.8.
///
/// `doc` and `map` are those of the text ([`bare_with`](crate::lang::bare_with), or `print_mapped` for the text of an
/// export). An op that has no effect on the document, or whose effect no text can show, is refused with `E-PATCH`; the
/// place in the diagnostic is one of `doc`.
///
/// A comment that a blank line parts from the statement below it belongs to no statement's span, and stays where it is
/// when that statement is deleted or moved.
pub fn patch(text: &str, doc: &Document, map: &SourceMap, op: &Op) -> Result<String, Diag> {
    let catalog = Catalog::builtin(CATALOG_VERSION);
    patch_with(text, doc, map, op, &catalog)
}

/// [`patch`] with the kinds of a catalogue.
pub fn patch_with(
    text: &str,
    doc: &Document,
    map: &SourceMap,
    op: &Op,
    catalog: &Catalog,
) -> Result<String, Diag> {
    patch_all(text, doc, map, std::slice::from_ref(op), catalog)
}

/// Applies the ops of one edit together, as a fix has them. All of them take effect, or none.
pub fn patch_all(
    text: &str,
    doc: &Document,
    map: &SourceMap,
    ops: &[Op],
    catalog: &Catalog,
) -> Result<String, Diag> {
    let after = applied(doc, ops)?;
    let (ast, _, _) = parse(text);
    let nodes = nodes(text, &ast.body);
    let ids = identify(text, &nodes, doc, map)?;
    let plan = Plan::new(text, doc, &after, &ast.body, nodes, ids, ops)?;
    let renames = plan.renamed().next().is_some();

    // Clauses first; where they are not read back as such, fields of the body.
    let mut refused = None;
    for clauses in [true, false] {
        let mut again: BTreeSet<(RecordId, Sym)> = BTreeSet::new();
        for _ in 0..3 {
            let new = match plan.write(map, catalog, clauses, &again) {
                Ok(new) => new,
                Err(d) => {
                    refused.get_or_insert(d);
                    break;
                }
            };
            let wrong = match plan.read_back(&new, catalog) {
                Ok(wrong) => wrong,
                Err(d) => {
                    refused.get_or_insert(d);
                    break;
                }
            };
            let Some((at, what)) = wrong.first() else {
                return Ok(new);
            };
            let fields = wrong.iter().filter_map(|((id, key), _)| {
                let key = key.clone()?;
                Some((*id, key))
            });
            let more: BTreeSet<(RecordId, Sym)> = fields.collect();
            let healed = !renames && !more.is_subset(&again);
            again.extend(more);
            let code = match renames {
                true => codes::E_RENAME_CAPTURE,
                false => codes::E_PATCH,
            };
            refused = Some(refusal(code, Some(at.0), at.1.clone(), what.clone()));
            if !healed {
                break;
            }
        }
    }
    Err(refused.unwrap_or_else(|| refusal(codes::E_PATCH, None, None, "nothing fits".into())))
}

fn refusal(code: &'static str, id: Option<RecordId>, field: Option<Sym>, message: String) -> Diag {
    let mut d = diag(code, message);
    d.at = id.map(|record| Loc {
        record,
        field,
        tokens: None,
    });
    d
}

fn target(op: &Op) -> Option<RecordId> {
    match op {
        Op::Insert { id, .. }
        | Op::SetField { id, .. }
        | Op::SetName { id, .. }
        | Op::SetNote { id, .. }
        | Op::Move { id, .. }
        | Op::Delete { id }
        | Op::Restore { id } => Some(*id),
        Op::Guarded { op, .. } => target(op),
        Op::Undecodable(_) => None,
    }
}

fn bare_op(op: &Op) -> &Op {
    match op {
        Op::Guarded { op, .. } => bare_op(op),
        op => op,
    }
}

/// The document after the ops, each of which must have its effect.
fn applied(doc: &Document, ops: &[Op]) -> Result<Document, Diag> {
    let mut after = doc.clone();
    let change = Change {
        id: ChangeId(u128::MAX),
        replica: ReplicaId(0),
        prev: ChangeId::NIL,
        base_seq: 0,
        base_hash: [0; 32],
        format: OP_FORMAT,
        apply_rev: APPLY_REV,
        label: String::new(),
        ops: ops.to_vec(),
    };
    let done = after.apply(&change);
    for (i, how) in &done.adjusted {
        let op = ops.get(*i);
        let id = op.and_then(target);
        let named = matches!(op.map(bare_op), Some(Op::SetName { .. }));
        let why = match how {
            Adjustment::NoSuchRecord => "there is no such statement",
            Adjustment::Exists => "the statement to add is there already",
            Adjustment::BadParent => "a statement of this kind cannot stand there",
            Adjustment::Cycle => "a statement cannot stand inside itself",
            Adjustment::GuardFailed => {
                "something else has been written there since, and that is kept"
            }
            Adjustment::Undecodable | Adjustment::BaseMismatch => {
                "the edit was made by another version of the program and cannot be read"
            }
            Adjustment::BadName if named => {
                "a name is 1 to 64 letters, digits and `_`, and does not begin with a digit"
            }
            Adjustment::Renamed(id, _) if named => {
                let name = match op.map(bare_op) {
                    Some(Op::SetName { name: Some(n), .. }) => n.clone(),
                    _ => "".into(),
                };
                let message = format!("`{name}` is the name of another statement in this scope");
                let at = Some(*id).filter(|id| doc.records.contains_key(id));
                return Err(refusal(codes::E_RENAME_CAPTURE, at, None, message));
            }
            _ => continue,
        };
        let at = id.filter(|id| doc.records.contains_key(id));
        return Err(refusal(codes::E_PATCH, at, None, why.into()));
    }
    Ok(after)
}

// ---- The text ----

#[derive(Clone, Copy)]
enum What<'a> {
    Item(&'a Item),
    Else(&'a Else),
}

/// A statement of the text, or the `else` of one.
struct Node<'a> {
    what: What<'a>,
    parent: Option<usize>,
    /// Without its comments.
    span: ByteSpan,
    /// With the comments that belong to it: "the whole statement, comment included" (2.8).
    whole: ByteSpan,
}

impl<'a> Node<'a> {
    fn trivia(&self) -> &'a Trivia {
        match self.what {
            What::Item(i) => &i.trivia,
            What::Else(e) => &e.trivia,
        }
    }

    fn stmt(&self) -> Option<&'a Stmt> {
        match self.what {
            What::Item(i) => Some(&i.stmt),
            What::Else(_) => None,
        }
    }

    /// The body of its own; that of an `else` is a node's of its own.
    fn body(&self) -> Option<&'a Body> {
        match self.what {
            What::Else(e) => Some(&e.body),
            What::Item(i) => match &i.stmt {
                Stmt::If { then, .. } => Some(then),
                stmt => stmt.bodies().into_iter().next(),
            },
        }
    }

    fn chained(&self) -> bool {
        matches!(self.what, What::Else(e) if e.chained)
    }
}

/// The statement with the comments that belong to it.
fn whole(span: ByteSpan, t: &Trivia) -> ByteSpan {
    let own = t.attached().iter().chain(&t.inner).chain(&t.trailing);
    own.fold(span, |s, c| s.to(c.span))
}

/// Every statement in source order, one before those in it.
fn nodes<'a>(text: &str, body: &'a Body) -> Vec<Node<'a>> {
    fn walk<'a>(body: &'a Body, parent: Option<usize>, out: &mut Vec<Node<'a>>) {
        for item in body.items() {
            let at = out.len();
            out.push(Node {
                what: What::Item(item),
                parent,
                span: item.span,
                whole: whole(item.span, &item.trivia),
            });
            if let Some(own) = out.get(at).and_then(Node::body) {
                walk(own, Some(at), out);
            }
            if let Stmt::If {
                otherwise: Some(e), ..
            } = &item.stmt
            {
                let arm = out.len();
                out.push(Node {
                    what: What::Else(e),
                    parent: Some(at),
                    span: e.span,
                    whole: whole(e.span, &e.trivia),
                });
                walk(&e.body, Some(arm), out);
            }
        }
    }
    let mut out = Vec::new();
    walk(body, None, &mut out);
    // A block comment is several comments, and its last `*/` is part of none.
    for n in &mut out {
        let rest = ByteSpan::new(n.whole.end as usize, text.len()).of(text);
        let blanks = rest.len() - rest.trim_start().len();
        if n.whole.end > n.span.end && rest.trim_start().starts_with("*/") {
            n.whole.end += blanks as u32 + 2;
        }
    }
    out
}

/// The record of each node. The nodes of the text and the statements of the map stand in one order; a node that the map
/// does not have does not parse.
fn identify(
    text: &str,
    nodes: &[Node],
    doc: &Document,
    map: &SourceMap,
) -> Result<Vec<Option<RecordId>>, Diag> {
    let unfit = || {
        let message = "the text is not the one that the document and its source map were made from";
        refusal(codes::E_PATCH, None, None, message.into())
    };
    let known = map
        .statements
        .iter()
        .filter(|(id, _)| **id != RecordId::NIL);
    let mut known: Vec<(u32, std::cmp::Reverse<u32>, usize, RecordId)> = known
        .map(|(id, s)| {
            let depth = doc.ancestors(*id).count();
            (s.start, std::cmp::Reverse(s.end), depth, *id)
        })
        .collect();
    known.sort();
    let mut known = known.into_iter().peekable();
    let mut out = Vec::with_capacity(nodes.len());
    for n in nodes {
        let own = known.next_if(|(_, end, _, id)| {
            let word = match n.what {
                What::Else(_) => RecordKind::Else,
                What::Item(_) => RecordKind::If,
            };
            let kind = doc.records.get(id).map(|r| &r.kind);
            let arm = (kind == Some(&RecordKind::Else)) == (word == RecordKind::Else);
            let ends = [n.whole.end, n.span.end];
            arm && ends.contains(&end.0) && !matches!(n.stmt(), Some(Stmt::Invalid(_)))
        });
        out.push(own.map(|(.., id)| id));
    }
    let whole = map.statements.get(&RecordId::NIL);
    let fits = whole.is_none_or(|s| s.end as usize == text.len());
    if known.next().is_some() || !fits {
        return Err(unfit());
    }
    // Each stands where the document has it.
    for (n, id) in nodes.iter().zip(&out) {
        let Some(r) = id.and_then(|id| doc.records.get(&id)) else {
            if id.is_some() || !matches!(n.stmt(), Some(Stmt::Invalid(_))) {
                return Err(unfit());
            }
            continue;
        };
        let above = n.parent.and_then(|p| out.get(p).copied().flatten());
        if r.parent != above {
            return Err(unfit());
        }
    }
    Ok(out)
}

/// The line a byte stands on: where it starts, and the white space it starts with.
fn line_of(text: &str, at: usize) -> (usize, &str) {
    let before = text.get(..at).unwrap_or("");
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    let start = if start == 0 && text.starts_with('\u{feff}') {
        3.min(at)
    } else {
        start
    };
    let line = text.get(start..).unwrap_or("");
    let blank = line.len() - line.trim_start_matches([' ', '\t']).len();
    (start, line.get(..blank).unwrap_or(""))
}

/// The rest of the line behind a byte, without the line end.
fn rest_of(text: &str, at: usize) -> &str {
    let rest = text.get(at..).unwrap_or("");
    rest.split('\n').next().unwrap_or("").trim_end_matches('\r')
}

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// Puts a statement at another depth.
fn indent(text: &str, by: &str, nl: &str) -> String {
    let line = |l: &str| {
        if blank(l) {
            String::new()
        } else {
            format!("{by}{l}")
        }
    };
    let lines = text.split('\n').map(|l| l.trim_end_matches('\r'));
    lines.map(line).collect::<Vec<_>>().join(nl)
}

// ---- What changes ----

/// Where a field of a statement stands.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    Clause,
    Body,
    /// The grammar gives it a place of its own.
    Own,
}

struct Place<'a> {
    key: Sym,
    form: Form,
    span: ByteSpan,
    value: ByteSpan,
    field: Option<&'a Field>,
}

enum New {
    Text(String),
    /// Statements that go in here, each on lines of its own with this white space before it. `before` and `behind` are
    /// what parts them from what stands there.
    Nodes {
        ids: Vec<RecordId>,
        by: String,
        before: String,
        behind: String,
    },
    /// A body that is laid out again.
    Body {
        node: usize,
        fields: Vec<String>,
    },
    /// The `else` of a statement.
    Other(RecordId),
    /// The statement leaves its place. All that is edited in it goes with it.
    Gone,
}

struct Edit {
    at: ByteSpan,
    new: New,
    /// The node whose statement this changes; None for the file.
    owner: Option<usize>,
}

struct Plan<'a> {
    text: &'a str,
    nl: &'a str,
    /// The white space of one level.
    unit: String,
    doc: &'a Document,
    after: &'a Document,
    file: &'a Body,
    nodes: Vec<Node<'a>>,
    /// The record of each node in `doc`, and the one it is afterwards; None for one that goes.
    was: Vec<Option<RecordId>>,
    now: Vec<Option<RecordId>>,
    /// The node of a record that `after` has.
    node_of: BTreeMap<RecordId, usize>,
    /// Records that have taken the place of another: the kind of a statement was changed (9.5).
    instead: BTreeMap<RecordId, RecordId>,
    /// The nodes that leave their place.
    leaves: BTreeSet<usize>,
    /// The fields and notes that an op writes, although the document may have had the same.
    written: BTreeSet<(RecordId, Sym)>,
    noted: BTreeSet<RecordId>,
    /// Where the parser finds mistakes.
    wrong: Vec<ByteSpan>,
}

struct Edits<'p, 'a> {
    plan: &'p Plan<'a>,
    scribe: std::cell::RefCell<Scribe<'p>>,
    list: Vec<Edit>,
    /// The node that the next edits are for.
    owner: Option<usize>,
    /// Body fields that go, by where they start.
    gone: BTreeSet<u32>,
    /// Fields to add to a body that is laid out again, and comments above a statement in one.
    laid_out: BTreeMap<usize, Vec<String>>,
    /// Notes of statements that have to be written with the statement.
    notes: BTreeMap<usize, String>,
}

/// Else records stand apart: an `if` has them behind its body.
fn is_else(doc: &Document, id: RecordId) -> bool {
    doc.records
        .get(&id)
        .is_some_and(|r| r.kind == RecordKind::Else)
}

/// The live children of a record: the statements of its body, and its `else`s.
fn children(doc: &Document, of: Option<RecordId>) -> (Vec<RecordId>, Vec<RecordId>) {
    let live = |id: &&RecordId| doc.records.get(id).is_some_and(|r| !r.deleted);
    let all = doc.children(of).iter().filter(live).copied();
    all.partition(|id| !is_else(doc, *id))
}

impl<'a> Plan<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        text: &'a str,
        doc: &'a Document,
        after: &'a Document,
        file: &'a Body,
        nodes: Vec<Node<'a>>,
        was: Vec<Option<RecordId>>,
        ops: &[Op],
    ) -> Result<Plan<'a>, Diag> {
        let mut plan = Plan {
            text,
            nl: if text.contains("\r\n") { "\r\n" } else { "\n" },
            unit: "  ".into(),
            doc,
            after,
            file,
            nodes,
            now: Vec::new(),
            was,
            node_of: BTreeMap::new(),
            instead: BTreeMap::new(),
            leaves: BTreeSet::new(),
            written: BTreeSet::new(),
            noted: BTreeSet::new(),
            wrong: problems(text).iter().map(|p| p.span).collect(),
        };
        let deeper = plan.nodes.iter().enumerate().find_map(|(i, n)| {
            let own = plan.own_line(n.whole.start as usize)?;
            let above = plan.nodes.get(n.parent?)?;
            let above = plan.own_line(above.whole.start as usize)?;
            let more = own.strip_prefix(above)?;
            (!more.is_empty() && !plan.nodes.get(i)?.chained()).then(|| more.to_string())
        });
        if let Some(unit) = deeper {
            plan.unit = unit;
        }
        for op in ops.iter().map(bare_op) {
            match op {
                Op::SetField { id, field, .. } => {
                    plan.written.insert((*id, field.clone()));
                }
                Op::SetNote { id, .. } => {
                    plan.noted.insert(*id);
                }
                Op::Insert {
                    id,
                    after: Some(old),
                    ..
                } if plan.replaces(*id, *old) => {
                    plan.instead.insert(*old, *id);
                }
                _ => {}
            }
        }
        for id in &plan.was {
            let id = id.map(|id| plan.instead.get(&id).copied().unwrap_or(id));
            plan.now.push(id.filter(|id| after.is_live(*id)));
        }
        for (n, id) in plan.now.iter().enumerate() {
            if let Some(id) = id {
                plan.node_of.insert(*id, n);
            }
        }
        let unshown = |r: &&Record| !plan.was.contains(&Some(r.id)) && doc.is_live(r.id);
        if let Some(r) = doc.records.values().find(unshown) {
            let message = "the text does not show the whole document";
            return Err(refusal(codes::E_PATCH, Some(r.id), None, message.into()));
        }
        let moved: BTreeSet<RecordId> = ops
            .iter()
            .filter(|op| matches!(bare_op(op), Op::Move { .. }))
            .filter_map(target)
            .collect();
        plan.find_moves(&moved);
        Ok(plan)
    }

    /// One record goes and another of the same name and content comes in its place.
    fn replaces(&self, new: RecordId, old: RecordId) -> bool {
        let gone = !self.after.is_live(old) && self.doc.is_live(old);
        let (Some(a), Some(b)) = (self.doc.records.get(&old), self.after.records.get(&new)) else {
            return false;
        };
        let form = |k: &RecordKind| match k {
            RecordKind::Block(_) | RecordKind::Group => 0,
            RecordKind::Defaults(_) => 1,
            _ => 2,
        };
        let same = a.parent == b.parent && a.name == b.name && a.note == b.note;
        let left = children(self.after, Some(old)).0;
        gone && same && form(&a.kind) == form(&b.kind) && form(&a.kind) < 2 && left.is_empty()
    }

    fn find_moves(&mut self, asked: &BTreeSet<RecordId>) {
        let mut parents: BTreeSet<Option<RecordId>> = BTreeSet::from([None]);
        parents.extend(self.now.iter().copied());
        let mut leaves = BTreeSet::new();
        for (n, id) in self.now.iter().enumerate() {
            let Some(id) = id else {
                // What cannot be read has no record, and stays.
                if self.was.get(n).copied().flatten().is_some() {
                    leaves.insert(n);
                }
                continue;
            };
            let above = self.nodes.get(n).and_then(|n| n.parent);
            let above = above.map(|p| self.now.get(p).copied().flatten());
            let now = self.after.records.get(id).and_then(|r| r.parent);
            // Under a record that goes, everything that stays has another place.
            if above.is_some_and(|a| a.is_none()) || above.flatten() != now {
                leaves.insert(n);
            }
        }
        for parent in parents.iter().filter(|p| {
            // What is only new has no order yet.
            p.is_none() || p.is_some_and(|p| self.node_of.contains_key(&p))
        }) {
            let here = children(self.after, *parent).0.into_iter();
            let here = here.filter_map(|id| Some((id, *self.node_of.get(&id)?)));
            let here: Vec<(RecordId, usize)> = here.filter(|(_, n)| !leaves.contains(n)).collect();
            let weight = |id: &RecordId| if asked.contains(id) { 1 } else { 1 << 20 };
            let places: Vec<(usize, u64)> = here.iter().map(|(id, n)| (*n, weight(id))).collect();
            let kept = in_order(&places);
            let out = here.iter().zip(kept).filter(|(_, kept)| !kept);
            leaves.extend(out.map(|((_, n), _)| *n));
        }
        self.leaves = leaves;
    }

    /// The white space a line starts with, when nothing else stands before this byte.
    fn own_line(&self, at: usize) -> Option<&'a str> {
        let (start, by) = line_of(self.text, at);
        (start + by.len() == at).then_some(by)
    }

    fn slice(&self, at: ByteSpan) -> &'a str {
        at.of(self.text)
    }

    /// The records that have another name in the text now, or have come back.
    fn renamed(&self) -> impl Iterator<Item = RecordId> + '_ {
        self.after.records.values().filter_map(|r| {
            let old = self.doc.records.get(&r.id)?;
            let var = |r: &Record| match r.kind {
                RecordKind::For => text_of(r, keys::VAR).map(Sym::from),
                _ => r.name.clone(),
            };
            let live = self.after.is_live(r.id);
            let back = live && !self.doc.is_live(r.id);
            (live && (var(r) != var(old) || back)).then_some(r.id)
        })
    }

    /// The fields of a node, with the keys the document has them under.
    fn places(&self, n: &Node<'a>, record: &Record) -> Vec<Place<'a>> {
        let mut out: Vec<Place<'a>> = Vec::new();
        let mut own = |key: &str, value: ByteSpan| {
            out.push(Place {
                key: key.into(),
                form: Form::Own,
                span: value,
                value,
                field: None,
            })
        };
        let mut clauses: &[crate::lang::ast::Clause] = &[];
        match n.stmt() {
            None => return out,
            Some(Stmt::Let { args, value, .. }) => {
                if let Some(a) = args {
                    let inside = ByteSpan::new(a.span.start as usize + 1, a.span.end as usize - 1);
                    own(keys::ARGS, inside);
                }
                own(keys::VALUE, value.span);
            }
            Some(Stmt::Param { ty, default, .. }) => {
                own(keys::TYPE, ty.span);
                if let Some(v) = default {
                    own(keys::DEFAULT, v.span);
                }
            }
            Some(Stmt::Define { host, class, .. }) => {
                for (key, word) in [(keys::HOST, host), (keys::CLASS, class)] {
                    if let Some(w) = word {
                        own(key, w.span);
                    }
                }
            }
            Some(Stmt::For { var, over, .. }) => {
                own(keys::VAR, var.span);
                own(keys::IN, over.span);
            }
            Some(Stmt::If { cond, .. }) => own(keys::COND, cond.span),
            Some(Stmt::Require { cond, message }) => {
                own(keys::COND, cond.span);
                if let Some(m) = message {
                    own(keys::MESSAGE, m.span);
                }
            }
            Some(Stmt::Block { clauses: c, .. }) => clauses = c,
            Some(Stmt::Defaults { .. } | Stmt::Section { .. } | Stmt::Invalid(_)) => {}
        }
        for c in clauses {
            out.push(Place {
                key: relation_word(c.word).into(),
                form: Form::Clause,
                span: c.span,
                value: c.value.span,
                field: None,
            });
        }
        let holds = !matches!(n.what, What::Else(_))
            && !matches!(n.stmt(), Some(Stmt::For { .. } | Stmt::If { .. }));
        for f in n.body().filter(|_| holds).iter().flat_map(|b| b.fields()) {
            out.push(Place {
                key: self.stored_key(record, &f.key),
                form: Form::Body,
                span: f.span,
                value: f.value.span,
                field: Some(f),
            });
        }
        out
    }

    /// The key a field has in the document: the id of the parameter that its name means.
    fn stored_key(&self, record: &Record, key: &Name) -> Sym {
        if let Some(id) = key.id {
            return spell_id(id).into();
        }
        let of = |k: &&Sym| {
            let param = read_id(k).and_then(|id| self.doc.records.get(&id));
            param.is_some_and(|p| p.name.as_ref() == Some(&key.text))
        };
        let known = record.fields.keys().find(of);
        known.unwrap_or(&key.text).clone()
    }

    /// Writes the new text. `again` are fields to write anew although nothing in them has changed.
    fn write(
        &self,
        map: &SourceMap,
        catalog: &Catalog,
        clauses: bool,
        again: &BTreeSet<(RecordId, Sym)>,
    ) -> Result<String, Diag> {
        let mut edits = Edits {
            plan: self,
            scribe: std::cell::RefCell::new(Scribe::new(self.after, catalog)),
            list: Vec::new(),
            owner: None,
            gone: BTreeSet::new(),
            laid_out: BTreeMap::new(),
            notes: BTreeMap::new(),
        };
        edits.names(map)?;
        for n in 0..self.nodes.len() {
            if let Some(id) = self.now.get(n).copied().flatten() {
                edits.owner = Some(n);
                edits.fields(n, id, clauses, again)?;
                edits.note(n, id)?;
            }
        }
        for n in &self.leaves {
            edits.owner = Some(*n);
            edits.remove(*n);
        }
        edits.bodies()?;
        edits.sort();
        let all = 0..self.nodes.len();
        let bare: Vec<(usize, u32)> = all.filter_map(|n| Some((n, edits.wordless(n)?))).collect();
        for (n, end) in bare {
            edits.owner = Some(n);
            edits.insert(end, " {}");
        }
        edits.sort();
        Ok(edits.render(ByteSpan::new(0, self.text.len()), None))
    }

    // ---- The proof ----

    /// Reads the new text and says where it differs from the document: the record, the field, and what is wrong. An error
    /// is a text that has other statements.
    #[allow(clippy::type_complexity)]
    fn read_back(
        &self,
        new: &str,
        catalog: &Catalog,
    ) -> Result<Vec<((RecordId, Option<Sym>), String)>, Diag> {
        let first = read_as(new, catalog, &[]);
        let tree = Tree::of(&first);
        // What cannot be read is no part of the document, and is lost by no edit but one of what it stands in.
        let bad = |n: &&Node| matches!(n.stmt(), Some(Stmt::Invalid(_)));
        let kept = self.nodes.iter().filter(bad).filter(|n| {
            let up = std::iter::successors(n.parent, |p| self.nodes.get(*p)?.parent);
            up.into_iter()
                .all(|n| self.now.get(n).copied().flatten().is_some())
        });
        let (ast, _, _) = parse(new);
        if nodes(new, &ast.body).iter().filter(bad).count() < kept.count() {
            let message = "a statement with a mistake in it stands in the way: correct it first";
            return Err(refusal(codes::E_PATCH, None, None, message.into()));
        }
        // The ids that the text gives its statements itself, and those that stand for a place in it.
        let own: BTreeSet<RecordId> = first.ids.iter().copied().collect();
        let mut ids: BTreeMap<RecordId, RecordId> = BTreeMap::new();
        let mut open: Vec<(Option<RecordId>, Option<usize>)> = vec![(None, None)];
        while let Some((id, n)) = open.pop() {
            let (mut want, arms) = children(self.after, id);
            if arms.len() > 1 {
                let message = "an `if` has one `else` in a text";
                let at = arms.last().copied();
                return Err(refusal(codes::E_PATCH, at, None, message.into()));
            }
            want.extend(arms);
            let found = tree.below(n);
            if want.len() != found.len() {
                let message = "the text cannot show this statement there";
                let at = want.get(found.len()).copied().or(id);
                return Err(refusal(codes::E_PATCH, at, None, message.into()));
            }
            for (id, n) in want.into_iter().zip(found) {
                if let Some(n) = tree.nodes.get(*n) {
                    ids.insert(n.id, id);
                }
                open.push((Some(id), Some(*n)));
            }
        }
        // A live record that the text calls by its id, although no statement of the text has that id.
        let lost = |text: &str| {
            let ids = pieces(text).into_iter().filter_map(|p| read_id(&p.text));
            let mut ids = ids.filter(|id| !own.contains(id) && self.after.is_live(*id));
            ids.next()
        };
        let unnamed = |id: RecordId| match self.name_of(id) {
            Some(name) => {
                format!("`{name}` cannot be named from there: it stands in another block")
            }
            None => "a statement without a name is named there".to_string(),
        };
        let checker = Checker::new(self.after, catalog);
        let mut open: Option<BTreeSet<(RecordId, Sym, String)>> = None;
        let mut out = Vec::new();
        for node in &tree.nodes {
            let want = ids.get(&node.id).and_then(|id| self.after.records.get(id));
            let Some(want) = want else {
                continue;
            };
            let kind = relabel_kind(&node.kind, &ids);
            let mut wrong =
                |key: Option<&Sym>, what: String| out.push(((want.id, key.cloned()), what));
            if let RecordKind::Block(KindRef::Defined(id))
            | RecordKind::Defaults(KindRef::Defined(id)) = &node.kind
            {
                if let Some(id) = lost(&spell_id(*id)) {
                    wrong(Some(&"".into()), unnamed(id));
                    continue;
                }
            }
            if !self.same_kind(&want.kind, &kind, catalog) {
                let message = "the word this statement begins with would mean another kind";
                wrong(Some(&"".into()), message.into());
                continue;
            }
            if want.name != node.name {
                wrong(None, "the text cannot show the name of this".into());
            }
            let gone = node
                .fields
                .iter()
                .find_map(|(k, v)| Some((k, lost(k).or_else(|| lost(v))?)));
            if let Some((key, id)) = gone {
                wrong(Some(&relabel(key, &ids).into()), unnamed(id));
                continue;
            }
            let fields = node.fields.iter();
            let fields = fields.map(|(k, v)| (relabel(k, &ids).into(), relabel(v, &ids)));
            let fields: BTreeMap<Sym, String> = fields.collect();
            let mine = self.noted.contains(&want.id) || !self.doc.records.contains_key(&want.id);
            if mine && lines_of(&want.note) != lines_of(&node.note) {
                wrong(
                    None,
                    "the text cannot show the comment of this statement".into(),
                );
            }
            let a = texts(want);
            let b = fields.into_iter().map(|(k, v)| (self.key_of(&a, &k), v));
            let b: BTreeMap<Sym, String> = b.collect();
            let all: BTreeSet<&Sym> = a.keys().chain(b.keys()).collect();
            for key in all {
                let named = read_id(key).and_then(|id| self.name_of(id));
                let name = named.as_ref().unwrap_or(key);
                let (Some(text), Some(read)) = (a.get(key), b.get(key)) else {
                    let message = format!("the text cannot show the field `{name}` there");
                    wrong(Some(key), message);
                    continue;
                };
                let form = |t: &str| self.form(&checker, want.id, key, t);
                let (text, mut read) = (form(text), form(read));
                if text != read {
                    let open = open.get_or_insert_with(|| self.open_names(catalog));
                    read = self.found(&text, &read, |name| {
                        open.contains(&(want.id, key.clone(), name.into()))
                    });
                }
                if text != read && self.with_names(&text) != self.with_names(&read) {
                    wrong(Some(key), format!("`{name}` would mean something else"));
                } else if text != read && self.taken(&text, &read) {
                    wrong(
                        Some(key),
                        format!("a name in `{name}` would mean something else"),
                    );
                }
            }
        }
        Ok(out)
    }

    /// A definition that is not there any more, or not yet, is named by the word that stands in the text.
    fn same_kind(&self, want: &RecordKind, read: &RecordKind, catalog: &Catalog) -> bool {
        let same = |a: &KindRef, b: &KindRef| match (a, b) {
            (KindRef::Defined(id), KindRef::Builtin(word)) => {
                !self.after.is_live(*id) && self.name_of(*id).as_ref() == Some(word)
            }
            (KindRef::Builtin(word), KindRef::Defined(id)) => {
                let known = catalog.kinds.contains_key(word);
                !known && self.name_of(*id).as_ref() == Some(word)
            }
            (a, b) => a == b,
        };
        match (want, read) {
            (RecordKind::Block(a), RecordKind::Block(b))
            | (RecordKind::Defaults(a), RecordKind::Defaults(b)) => same(a, b),
            (a, b) => a == b,
        }
    }

    fn name_of(&self, id: RecordId) -> Option<Sym> {
        let r = self.after.records.get(&id)?;
        match r.kind {
            RecordKind::For => text_of(r, keys::VAR).map(Sym::from),
            _ => r.name.clone(),
        }
    }

    /// The key in the document that a key read from the text stands for. The text has the name of a parameter that is gone,
    /// and a name that was the key of none may have found its parameter.
    fn key_of(&self, want: &BTreeMap<Sym, String>, read: &Sym) -> Sym {
        if want.contains_key(read) {
            return read.clone();
        }
        if let Some(name) = read_id(read).and_then(|id| self.name_of(id)) {
            return if want.contains_key(&name) {
                name
            } else {
                read.clone()
            };
        }
        let gone = |k: &&Sym| {
            let id = read_id(k).filter(|id| !self.after.is_live(*id));
            id.and_then(|id| self.name_of(id)).as_ref() == Some(read)
        };
        want.keys().find(gone).unwrap_or(read).clone()
    }

    /// The form in which two texts of a field are compared.
    fn form(&self, checker: &Checker, id: RecordId, key: &Sym, text: &str) -> String {
        let Some(mut out) = checker.stored_form(id, key, text) else {
            return canonical(text);
        };
        // A value that would take the body behind it for a record stands in parentheses.
        while let Some(inner) = out.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
            let (a, b) = (parse_expr(inner), parse_expr(&out));
            if !a.1.is_empty() || !b.1.is_empty() || expr_text(&a.0) != expr_text(&b.0) {
                break;
            }
            out = inner.to_string();
        }
        out
    }

    /// The names that mean nothing in the document, by the field they stand in.
    fn open_names(&self, catalog: &Catalog) -> BTreeSet<(RecordId, Sym, String)> {
        let of = |d: &Diag| {
            let at = d.at.as_ref()?;
            let field = at.field.clone()?;
            let f = self.after.records.get(&at.record)?.fields.get(&field)?;
            let all = pieces(&f.value.as_ref()?.0);
            let first = all.get(at.tokens?.0 as usize)?.text.clone();
            Some((at.record, field, first))
        };
        let all = check(self.after, catalog);
        let unknown = all.iter().filter(|d| d.code == codes::E_NAME_UNKNOWN);
        unknown.filter_map(of).collect()
    }

    /// A name that meant nothing, and that the statement or the name which is new now gives a meaning, has found what it
    /// was written for. The text says so by itself; the document has the name until it is read from the text again.
    fn found(&self, want: &str, read: &str, open: impl Fn(&str) -> bool) -> String {
        let (a, mut b) = (pieces(want), pieces(read));
        if a.len() != b.len() {
            return read.into();
        }
        for (a, b) in a.iter().zip(&mut b) {
            let name = read_id(&b.text).and_then(|id| self.name_of(id));
            if name.as_deref() == Some(&*a.text) && open(&a.text) {
                b.text = a.text.clone();
            }
        }
        let same = a.iter().zip(&b).all(|(a, b)| a.text == b.text);
        if same { want } else { read }.to_string()
    }

    /// With the names of the records that are gone in the place of their ids: so the text still has them.
    fn with_names(&self, text: &str) -> String {
        let mut all = pieces(text);
        for p in &mut all {
            let id = read_id(&p.text).filter(|id| !self.after.is_live(*id));
            if let Some(name) = id.and_then(|id| self.name_of(id)) {
                p.text = name.to_string();
            }
        }
        let all: Vec<String> = all.into_iter().map(|p| p.text).collect();
        all.join(" ")
    }

    /// Where the document has the id of a record that is gone, the text has the name of another: one that stands for none
    /// is as good as the id, and one that has found another target is not.
    fn taken(&self, want: &str, read: &str) -> bool {
        let (a, b) = (pieces(want), pieces(read));
        a.len() != b.len()
            || a.iter()
                .zip(&b)
                .any(|(a, b)| a.text != b.text && read_id(&b.text).is_some())
    }
}

/// A note as the text can show it.
fn lines_of(note: &Option<String>) -> Option<Vec<String>> {
    let line = |l: &str| l.replace('\r', " ").trim_end().to_string();
    note.as_ref().map(|n| n.split('\n').map(line).collect())
}

// ---- The edits ----

impl<'p, 'a> Edits<'p, 'a> {
    fn put(&mut self, at: ByteSpan, text: impl Into<String>) {
        self.push(at, New::Text(text.into()));
    }

    fn push(&mut self, at: ByteSpan, new: New) {
        let owner = self.owner;
        self.list.push(Edit { at, new, owner });
    }

    fn sort(&mut self) {
        self.list.sort_by_key(|e| {
            // A new statement goes behind all that is added to the one before it.
            let kind = match (e.at.start == e.at.end, &e.new) {
                (true, New::Nodes { .. }) => 1,
                (true, _) => 0,
                (false, _) => 2,
            };
            (e.at.start, kind, std::cmp::Reverse(e.at.end))
        });
    }

    fn insert(&mut self, at: u32, text: impl Into<String>) {
        self.put(ByteSpan { start: at, end: at }, text);
    }

    fn node(&self, n: usize) -> Option<&'p Node<'a>> {
        self.plan.nodes.get(n)
    }

    /// The byte behind the white space before `at`, on its line.
    fn back(&self, at: u32) -> u32 {
        let before = self.plan.text.get(..at as usize).unwrap_or("");
        before.trim_end_matches([' ', '\t']).len() as u32
    }

    fn ahead(&self, at: u32) -> u32 {
        let rest = self.plan.text.get(at as usize..).unwrap_or("");
        at + (rest.len() - rest.trim_start_matches([' ', '\t']).len()) as u32
    }

    /// The renamed declarations, and every token that means their records.
    fn names(&mut self, map: &SourceMap) -> Result<(), Diag> {
        let plan = self.plan;
        for id in plan.renamed() {
            let Some(r) = plan.after.records.get(&id) else {
                continue;
            };
            let block = matches!(r.kind, RecordKind::Block(_) | RecordKind::Group);
            let var = match r.kind {
                RecordKind::For => text_of(r, keys::VAR),
                _ => None,
            };
            let name = var.or(r.name.as_deref());
            let fits = |n: &str| match block {
                true => writable_block(n),
                false => writable(n),
            };
            if let Some(name) = name.filter(|n| !is_name(n) || !fits(n)) {
                let message = format!("`{name}` is a word of the language and cannot be a name");
                return Err(refusal(codes::E_PATCH, Some(id), None, message));
            }
            let spelled = match r.kind {
                RecordKind::For => var.map(String::from),
                _ => self.scribe.borrow().declared(id),
            };
            if r.kind != RecordKind::For {
                self.declare(id, map, spelled.clone());
            }
            let spelled = spelled.unwrap_or_else(|| spell_id(id));
            for s in map.refs.get(&id).into_iter().flatten() {
                let at = ByteSpan::new(s.start as usize, s.end as usize);
                if plan.slice(at) != spelled {
                    self.put(at, spelled.clone());
                }
            }
        }
        // One that is named by its id for the first time is declared by it.
        for (n, id) in plan.now.iter().enumerate() {
            let known = id.and_then(|id| Some((id, plan.after.records.get(&id)?)));
            let Some((id, _)) = known.filter(|(_, r)| r.name.is_none()) else {
                continue;
            };
            let unnamed = self.node(n).and_then(|n| n.stmt()?.name()).is_none();
            let holds = self.node(n).is_some_and(|n| {
                matches!(n.stmt(), Some(Stmt::Block { .. } | Stmt::Section { .. }))
            });
            let spelled = self.scribe.borrow().declared(id);
            if unnamed && holds && spelled.is_some() && plan.doc.records.contains_key(&id) {
                self.declare(id, map, spelled);
            }
        }
        Ok(())
    }

    fn declare(&mut self, id: RecordId, map: &SourceMap, spelled: Option<String>) {
        let known = |id: &RecordId| self.plan.instead.iter().find(|(_, new)| *new == id);
        let old = known(&id).map_or(id, |(old, _)| *old);
        let token = map.names.get(&old);
        let token = token.map(|s| ByteSpan::new(s.start as usize, s.end as usize));
        self.owner = self.plan.node_of.get(&id).copied();
        let node = self.owner.and_then(|n| self.node(n));
        match (token, spelled) {
            (Some(at), Some(name)) => {
                if self.plan.slice(at) != name {
                    self.put(at, name);
                }
            }
            (Some(at), None) => {
                let start = self.back(at.start);
                self.put(ByteSpan { start, ..at }, "");
            }
            (None, Some(name)) => {
                let end = match node.and_then(|n| n.stmt()) {
                    Some(Stmt::Block { kind, .. }) => kind.span.end,
                    Some(Stmt::Section { word, .. }) => {
                        node.map_or(0, |n| n.span.start) + word.len() as u32
                    }
                    _ => return,
                };
                self.insert(end, format!(" {name}"));
            }
            (None, None) => {}
        }
    }

    // ---- Fields ----

    fn fields(
        &mut self,
        n: usize,
        id: RecordId,
        clauses: bool,
        again: &BTreeSet<(RecordId, Sym)>,
    ) -> Result<(), Diag> {
        let plan = self.plan;
        let Some(node) = self.node(n) else {
            return Ok(());
        };
        let old = plan.was.get(n).copied().flatten();
        let Some(old) = old.and_then(|id| plan.doc.records.get(&id)) else {
            return Ok(());
        };
        let Some(new) = plan.after.records.get(&id) else {
            return Ok(());
        };
        if new.kind != old.kind || again.contains(&(id, "".into())) {
            if let Some(Stmt::Block { kind, .. } | Stmt::Defaults { kind, .. }) = node.stmt() {
                let word = match new.kind {
                    RecordKind::Group => Some("group".to_string()),
                    _ => self.scribe.borrow_mut().kind(id),
                };
                if let Some(word) = word.filter(|w| *w != plan.slice(kind.span)) {
                    self.put(kind.span, word);
                }
            }
        }
        let places = plan.places(node, old);
        let (was, now) = (texts(old), texts(new));
        let was: BTreeMap<Sym, String> = was
            .into_iter()
            .map(|(k, v)| (k, relabel(&v, &plan.instead)))
            .collect();
        let all: BTreeSet<&Sym> = was.keys().chain(now.keys()).collect();
        // `width = 3m` and `at (1m, 2m)` in a body are read as fields, and are not written like one.
        let colon = |f: &Field| {
            let end = f.value.span.start;
            let between = ByteSpan {
                start: f.key.span.end,
                end: end.max(f.key.span.end),
            };
            (between, plan.slice(between).trim() == ":")
        };
        let changed = |k: &&&Sym| {
            let key = (id, (**k).clone());
            let mut here = places.iter().filter(|p| p.key == ***k);
            // The document has `a and b` for `a && b`, and the text is still to be corrected.
            let odd = here
                .clone()
                .any(|p| plan.wrong.iter().any(|w| p.span.contains(*w)));
            let twice = here.nth(1).is_some() || odd;
            was.get(**k) != now.get(**k)
                || again.contains(&key)
                || twice && plan.written.contains(&key)
        };
        let keys: Vec<Sym> = all.iter().filter(changed).map(|k| (*k).clone()).collect();
        if keys.is_empty() {
            return Ok(());
        }

        let mut gone: Vec<&Place> = Vec::new();
        let mut added: Vec<Sym> = Vec::new();
        for key in &keys {
            let mut here = places.iter().filter(|p| p.key == *key);
            let first = here.next();
            // Of a field that is given twice one is left.
            gone.extend(here);
            match (first, now.contains_key(key)) {
                (Some(p), true) => {
                    let text = self.value(id, key, node, p.form == Form::Own)?;
                    let clause = p.form == Form::Clause;
                    if clause && !(clauses && self.reads_as_clause(key, &text)) {
                        gone.push(p);
                        added.push(key.clone());
                    } else {
                        self.keep_comments(n, p.value);
                        if let Some((between, false)) = p.field.map(colon) {
                            self.put(between, ": ");
                        }
                        let plain = clause && !plan.slice(p.value).starts_with('[');
                        let text = if plain {
                            self.unwrapped(key, text)
                        } else {
                            text
                        };
                        self.put(p.value, text);
                    }
                }
                (Some(p), false) => gone.push(p),
                (None, true) => added.push(key.clone()),
                (None, false) => {}
            }
        }
        // `from` and `to` are one clause.
        let pair = |k: &str| k == "from" || k == "to";
        let broken = gone.iter().any(|p| p.form == Form::Clause && pair(&p.key));
        if broken {
            let rest = places.iter().filter(|p| {
                p.form == Form::Clause && pair(&p.key) && !gone.iter().any(|g| g.span == p.span)
            });
            let rest: Vec<&Place> = rest.collect();
            for p in rest {
                gone.push(p);
                added.push(p.key.clone());
            }
        }
        // A field that takes the place of another stands where that one stood.
        if let ([p], [key]) = (gone.as_slice(), added.as_slice()) {
            let text = self.value(id, key, node, false)?;
            let word = relation(key).is_some();
            let fits = match p.form {
                Form::Clause => clauses && word && !pair(key) && self.reads_as_clause(key, &text),
                Form::Body => !(word && clauses) || node.body().is_some(),
                Form::Own => false,
            };
            if fits && p.key != *key {
                self.keep_comments(n, p.span);
                let key = self.scribe.borrow().key(id, key);
                let new = match p.form {
                    Form::Clause => format!("{key} {}", self.unwrapped(&key, text)),
                    _ => format!("{key}: {text}"),
                };
                self.put(p.span, new);
                return Ok(());
            }
        }
        self.take_out(n, id, &gone)?;
        self.add(n, id, node, &places, &gone, added, clauses)
    }

    /// The text of a value where it stands. `own` for a place of the grammar that a body may follow.
    fn value(&self, id: RecordId, key: &Sym, node: &Node, own: bool) -> Result<String, Diag> {
        let text = self.scribe.borrow_mut().field(id, key);
        let text = text.unwrap_or_default();
        let head = match node.stmt() {
            Some(Stmt::For { .. }) if &**key == keys::IN => Some("for i in"),
            Some(Stmt::If { .. }) => Some("if"),
            Some(Stmt::Param { .. }) if &**key == keys::DEFAULT => Some("param p: Length ="),
            _ => None,
        };
        let wrap = own && head.is_some_and(|h| !fits_before_body(h, &text));
        Ok(if wrap { format!("({text})") } else { text })
    }

    fn unwrapped(&self, key: &str, text: String) -> String {
        if key != "through" || !lists(&text) {
            return text;
        }
        let inner = text.strip_prefix('[').and_then(|t| t.strip_suffix(']'));
        inner.map(String::from).unwrap_or(text)
    }

    fn reads_as_clause(&self, key: &str, text: &str) -> bool {
        match key {
            "from" => reads(&format!("from {text} to 0"), 2),
            "to" => reads(&format!("from 0 to {text}"), 2),
            _ => reads(&format!("{key} {text}"), 1),
        }
    }

    /// The comments inside a text that is replaced stay, above the statement.
    fn keep_comments(&mut self, n: usize, at: ByteSpan) {
        let Some(node) = self.node(n) else {
            return;
        };
        let t = node.trivia();
        let fields = node.body().into_iter().flat_map(|b| b.fields());
        let inner = fields.flat_map(|f| &f.trivia.inner).chain(&t.inner);
        let lost: Vec<String> = inner
            .filter(|c| at.contains(c.span))
            .map(|c| format!("//{}", c.text))
            .collect();
        if !lost.is_empty() {
            self.above(n, &lost);
        }
    }

    /// Writes lines directly above a statement.
    fn above(&mut self, n: usize, lines: &[String]) {
        let (plan, nl) = (self.plan, self.plan.nl);
        let Some(node) = self.node(n) else {
            return;
        };
        let start = node.span.start;
        let by = line_of(plan.text, start as usize).1;
        let parts = lines.iter().map(|l| format!("{l}{nl}{by}"));
        let text: String = parts.collect();
        if plan.own_line(start as usize).is_some() {
            self.insert(start, text);
        } else {
            let from = self.back(start);
            self.put(
                ByteSpan {
                    start: from,
                    end: start,
                },
                format!("{nl}{by}{text}"),
            );
        }
    }

    /// Takes fields out of a statement.
    fn take_out(&mut self, n: usize, id: RecordId, gone: &[&Place]) -> Result<(), Diag> {
        let plan = self.plan;
        let Some(node) = self.node(n) else {
            return Ok(());
        };
        for p in gone {
            self.keep_comments(n, p.span);
            match (p.form, p.field) {
                (Form::Body, Some(f)) => self.drop_field(node, f),
                (Form::Clause, _) => {
                    let start = self.back(p.span.start);
                    // A clause that has a line of its own takes the line with it.
                    let before = plan.text.get(..start as usize).unwrap_or("");
                    let alone =
                        before.ends_with('\n') && blank(rest_of(plan.text, p.span.end as usize));
                    let start = match alone {
                        true => before.trim_end_matches(['\n', '\r']).len() as u32,
                        false if before.ends_with('\n') => p.span.start,
                        false => start,
                    };
                    let end = match before.ends_with('\n') && !alone {
                        true => self.ahead(p.span.end),
                        false => p.span.end,
                    };
                    self.put(ByteSpan { start, end }, "");
                }
                _ => {
                    let at = match (node.stmt(), &*p.key) {
                        (Some(Stmt::Let { name, .. }), keys::ARGS) => ByteSpan {
                            start: name.span.end,
                            end: p.span.end + 1,
                        },
                        (Some(Stmt::Param { ty, .. }), keys::DEFAULT) => ByteSpan {
                            start: ty.span.end,
                            end: p.span.end,
                        },
                        (Some(Stmt::Require { cond, .. }), keys::MESSAGE) => ByteSpan {
                            start: cond.span.end,
                            end: p.span.end,
                        },
                        (Some(Stmt::Define { name, .. }), keys::HOST) => ByteSpan {
                            start: name.span.end,
                            end: p.span.end,
                        },
                        (Some(Stmt::Define { name, host, .. }), keys::CLASS) => ByteSpan {
                            start: host.as_ref().map_or(name.span.end, |h| h.span.end),
                            end: p.span.end,
                        },
                        _ => {
                            let message = format!(
                                "a statement of this kind is not complete without its `{}`",
                                p.key
                            );
                            let key = Some(p.key.clone());
                            return Err(refusal(codes::E_PATCH, Some(id), key, message));
                        }
                    };
                    self.put(at, "");
                }
            }
        }
        Ok(())
    }

    /// Takes a field out of a body, with its line when it has one of its own. Its comments stay.
    fn drop_field(&mut self, node: &Node, f: &Field) {
        let text = self.plan.text;
        self.gone.insert(f.span.start);
        let own = self.plan.own_line(f.span.start as usize);
        let next = self.ahead(f.span.end);
        let comma = text
            .get(next as usize..)
            .is_some_and(|t| t.starts_with(','));
        let end = if comma { next + 1 } else { f.span.end };
        if own.is_some() {
            let rest = rest_of(text, end as usize);
            let (start, _) = line_of(text, f.span.start as usize);
            if blank(rest) {
                let line = end as usize
                    + text
                        .get(end as usize..)
                        .map_or(0, |t| t.find('\n').map_or(t.len(), |i| i + 1));
                self.put(ByteSpan::new(start, line), "");
            } else {
                // Something else of the body, or the comment, takes its place on the line.
                let end = self.ahead(end);
                self.put(
                    ByteSpan {
                        start: f.span.start,
                        end,
                    },
                    "",
                );
            }
            return;
        }
        let from = self.back(f.span.start);
        let before = text.get(..from as usize).unwrap_or("");
        let body = node.body();
        if comma {
            let end = self.ahead(end);
            self.put(
                ByteSpan {
                    start: f.span.start,
                    end,
                },
                "",
            );
        } else if before.ends_with(',') {
            self.put(
                ByteSpan {
                    start: from - 1,
                    end: f.span.end,
                },
                "",
            );
        } else if let Some(b) = body.filter(|b| self.sole(b, f) && !self.must(node)) {
            // `{ a: 1 }` with nothing left in it.
            let start = self.back(b.span.start);
            self.put(ByteSpan { start, ..b.span }, "");
        } else {
            self.put(
                ByteSpan {
                    start: from,
                    end: f.span.end,
                },
                "",
            );
        }
    }

    /// Nothing but the field stands in the body.
    fn sole(&self, body: &Body, f: &Field) -> bool {
        let t = &f.trivia;
        let free = body.open.is_none() && body.end.is_empty();
        let bare = t.leading.is_empty() && t.inner.is_empty() && t.trailing.is_none();
        body.entries.len() == 1 && free && bare
    }

    /// The statement has a body even when nothing stands in it.
    fn must(&self, node: &Node) -> bool {
        match node.stmt() {
            Some(Stmt::Block { kind, .. }) => &*kind.text == "group",
            Some(Stmt::Param { .. }) => false,
            _ => true,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        n: usize,
        id: RecordId,
        node: &Node,
        places: &[Place],
        gone: &[&Place],
        added: Vec<Sym>,
        clauses: bool,
    ) -> Result<(), Diag> {
        let left = |p: &&Place| !gone.iter().any(|g| g.span == p.span);
        let block = matches!(node.stmt(), Some(Stmt::Block { .. }));
        let both = added
            .iter()
            .filter(|k| matches!(&***k, "from" | "to"))
            .count()
            == 2
            && !gone
                .iter()
                .any(|p| p.form == Form::Clause && matches!(&*p.key, "from" | "to"));
        let mut fields: Vec<String> = Vec::new();
        let mut line = String::new();
        // `from` before `to`.
        for key in added {
            let text = self.value(id, &key, node, true)?;
            match (node.stmt(), &*key) {
                (Some(Stmt::Let { name, .. }), keys::ARGS) => {
                    self.insert(name.span.end, format!("({text})"));
                    continue;
                }
                (Some(Stmt::Param { ty, .. }), keys::DEFAULT) => {
                    self.insert(ty.span.end, format!(" = {text}"));
                    continue;
                }
                (Some(Stmt::Require { cond, .. }), keys::MESSAGE) => {
                    self.insert(cond.span.end, format!(", {text}"));
                    continue;
                }
                (Some(Stmt::Define { name, .. }), keys::HOST) => {
                    self.insert(name.span.end, format!(" in {text}"));
                    continue;
                }
                (Some(Stmt::Define { name, host, .. }), keys::CLASS) => {
                    let end = host.as_ref().map_or(name.span.end, |h| h.span.end);
                    self.insert(end, format!(" as {text}"));
                    continue;
                }
                (
                    Some(
                        Stmt::Block { .. }
                        | Stmt::Param { .. }
                        | Stmt::Define { .. }
                        | Stmt::Defaults { .. }
                        | Stmt::Section { .. },
                    ),
                    _,
                ) => {}
                _ => {
                    let message = format!("a statement of this kind has no place for `{key}`");
                    return Err(refusal(codes::E_PATCH, Some(id), Some(key), message));
                }
            }
            let pair = matches!(&*key, "from" | "to");
            let word = block && clauses && relation(&key).is_some() && (!pair || both);
            if word && self.reads_as_clause(&key, &text) {
                line += &format!(" {key} {}", self.unwrapped(&key, text));
            } else {
                let key = self.scribe.borrow().key(id, &key);
                fields.push(format!("{key}: {text}"));
            }
        }
        if !line.is_empty() {
            if let Some(Stmt::Block { kind, name, .. }) = node.stmt() {
                let clauses = places.iter().filter(|p| p.form == Form::Clause);
                let ends = clauses.map(|p| p.span.end);
                let head = name.as_ref().map_or(kind.span.end, |n| n.span.end);
                let mut end = ends.fold(head, u32::max);
                if node.stmt().and_then(Stmt::name).is_none() {
                    end = end.max(kind.span.end);
                }
                self.insert(end, line);
            }
        }
        if fields.is_empty() {
            return Ok(());
        }
        let Some(body) = node.body() else {
            self.laid_out.entry(n).or_default().extend(fields);
            return Ok(());
        };
        let stay = places.iter().filter(left).filter_map(|p| p.field);
        let Some(last) = stay.max_by_key(|f| f.span.end) else {
            self.first_fields(n, node, body, fields);
            return Ok(());
        };
        let (text, nl) = (self.plan.text, self.plan.nl);
        let mut end = last.span.end;
        let next = self.ahead(end);
        if text
            .get(next as usize..)
            .is_some_and(|t| t.starts_with(','))
        {
            end = next + 1;
        }
        let end = last
            .trivia
            .trailing
            .as_ref()
            .map_or(end, |c| end.max(c.span.end));
        let alone = blank(rest_of(text, end as usize));
        let own = self.plan.own_line(last.span.start as usize);
        match own.filter(|_| alone) {
            Some(by) => {
                let lines = fields.iter().map(|f| format!("{nl}{by}{f}"));
                let lines: String = lines.collect();
                self.insert(end, lines);
            }
            None => self.insert(last.span.end, format!(", {}", fields.join(", "))),
        }
        Ok(())
    }

    /// Fields for a body that has none.
    fn first_fields(&mut self, n: usize, node: &Node, body: &Body, fields: Vec<String>) {
        let nl = self.plan.nl;
        if !self.plan.slice(body.span).contains('\n') {
            if body.items().next().is_some() {
                self.laid_out.entry(n).or_default().extend(fields);
            } else {
                self.put(body.span, format!("{{ {} }}", fields.join(", ")));
            }
            return;
        }
        let at = body
            .open
            .as_ref()
            .map_or(body.span.start + 1, |c| c.span.end);
        let by = self.inside(node, body);
        let mut text: String = fields.iter().map(|f| format!("{nl}{by}{f}")).collect();
        if !blank(rest_of(self.plan.text, at as usize)) {
            text += &format!("{nl}{by}");
            let end = self.ahead(at);
            self.put(ByteSpan { start: at, end }, text);
            return;
        }
        self.insert(at, text);
    }

    /// The white space before what stands in a body.
    fn inside(&self, node: &Node, body: &Body) -> String {
        let starts = body.entries.iter().map(|e| match e {
            Entry::Field(f) => f.span.start,
            Entry::Item(i) => i.span.start,
        });
        let mut own = starts.filter_map(|s| self.plan.own_line(s as usize));
        own.next().map_or_else(
            || {
                let by = line_of(self.plan.text, node.span.start as usize).1;
                format!("{by}{}", self.plan.unit)
            },
            String::from,
        )
    }

    // ---- Notes ----

    fn note(&mut self, n: usize, id: RecordId) -> Result<(), Diag> {
        let plan = self.plan;
        let Some(node) = self.node(n) else {
            return Ok(());
        };
        let new = plan.after.records.get(&id).and_then(|r| r.note.as_ref());
        let old = plan.was.get(n).copied().flatten();
        let old = old.and_then(|id| plan.doc.records.get(&id));
        let same = old.and_then(|r| r.note.as_ref()) == new;
        if !plan.noted.contains(&id) && same {
            return Ok(());
        }
        let lines: Vec<String> = match new {
            Some(note) => note
                .split('\n')
                .map(|l| {
                    let l = l.replace('\r', " ");
                    let l = l.trim_end();
                    if l.is_empty() {
                        "//".into()
                    } else {
                        format!("// {l}")
                    }
                })
                .collect(),
            None => Vec::new(),
        };
        if node
            .parent
            .and_then(|p| self.node(p))
            .is_some_and(Node::chained)
        {
            // What stands above an `else if` belongs to the `else`.
            let text = lines.join(plan.nl);
            self.notes.insert(n, text);
            if let Some(p) = node.parent {
                self.laid_out.entry(p).or_default();
            }
            return Ok(());
        }

        let blocks: Vec<ByteSpan> = problems(plan.text)
            .into_iter()
            .filter(|p| p.code == codes::E_COMMENT && plan.slice(p.span).starts_with("/*"))
            .map(|p| p.span)
            .collect();
        let of = |c: &Comment| {
            let block = blocks.iter().find(|b| b.contains(c.span));
            block.copied().unwrap_or(c.span)
        };
        let t = node.trivia();
        // The comments with the empty lines between them, as the note of the document has them.
        let mut own: Vec<Option<&Comment>> = Vec::new();
        let detached = t.detached().len();
        for (i, c) in t.leading.iter().enumerate() {
            if i > 0 && (c.blank > 0 || i == detached) {
                own.push(None);
            }
            own.push(Some(c));
        }
        if detached > 0 && detached == t.leading.len() {
            own.push(None);
        }
        let above = own.len();
        own.extend(t.inner.iter().map(Some));
        if let Some(body) = node.body().filter(|_| !node.chained()) {
            own.extend(body.open.iter().map(Some));
            for f in body.fields() {
                let t = &f.trivia;
                own.extend(
                    t.leading
                        .iter()
                        .chain(&t.inner)
                        .chain(&t.trailing)
                        .map(Some),
                );
            }
            own.extend(body.end.iter().map(Some));
        }
        own.extend(t.trailing.iter().map(Some));
        let shown = |c: &Comment| {
            let line = c.text.strip_prefix(' ').unwrap_or(&c.text).trim_end();
            if line.is_empty() {
                "//".to_string()
            } else {
                format!("// {line}")
            }
        };
        let was: Vec<String> = own.iter().map(|c| c.map_or("//".into(), shown)).collect();

        // The same number of lines: each comment that differs is written where it stands.
        let gaps = own
            .iter()
            .zip(&lines)
            .all(|(c, l)| c.is_some() || l == "//");
        if own.len() == lines.len() && gaps {
            let mut done: BTreeSet<ByteSpan> = BTreeSet::new();
            for (c, line) in own.iter().zip(&lines) {
                let Some(c) = c else {
                    continue;
                };
                let at = of(c);
                if at == c.span {
                    let written = plan.slice(at);
                    if !written.starts_with("//") || shown(c) != *line {
                        self.put(at, line.clone());
                    }
                } else if done.insert(at) {
                    let all = own.iter().zip(&lines);
                    let all = all.filter(|(c, _)| c.is_some_and(|c| of(c) == at));
                    let all: Vec<&str> = all.map(|(_, l)| l.as_str()).collect();
                    let by = line_of(plan.text, at.start as usize).1;
                    let sep = format!("{}{by}", plan.nl);
                    let mut text = all.join(&sep);
                    if !blank(rest_of(plan.text, at.end as usize)) {
                        text += &sep;
                    }
                    self.put(at, text);
                }
            }
            return Ok(());
        }

        // What stands free above the statement stays when the note still begins with it, and what stands in the statement
        // and behind it when the note still ends with it.
        let free = own
            .iter()
            .take(above)
            .rposition(|c| c.is_none())
            .map_or(0, |i| i + 1);
        let head = if lines.starts_with(was.get(..free).unwrap_or(&[])) && free <= lines.len() {
            free
        } else {
            0
        };
        let tail = was.get(above..).unwrap_or(&[]);
        let rest = lines.get(head..).unwrap_or(&[]);
        let (rest, keep_tail) = match rest.strip_suffix(tail) {
            Some(rest) => (rest, true),
            None => (rest, false),
        };
        let mut done: BTreeSet<ByteSpan> = BTreeSet::new();
        for (i, c) in own.iter().enumerate() {
            let Some(c) = c else {
                continue;
            };
            let kept = i < head || i >= above && keep_tail;
            if !kept && done.insert(of(c)) {
                self.drop_comment(of(c));
            }
        }
        if !rest.is_empty() {
            self.above(n, rest);
        }
        Ok(())
    }

    fn drop_comment(&mut self, at: ByteSpan) {
        let text = self.plan.text;
        let alone = blank(rest_of(text, at.end as usize));
        if self.plan.own_line(at.start as usize).is_some() && alone {
            let (start, _) = line_of(text, at.start as usize);
            let rest = text.get(at.end as usize..).unwrap_or("");
            let end = rest
                .find('\n')
                .map_or(text.len(), |i| at.end as usize + i + 1);
            self.put(ByteSpan::new(start, end), "");
        } else {
            let start = self.back(at.start);
            self.put(ByteSpan { start, ..at }, "");
        }
    }

    // ---- Statements ----

    /// Takes a statement out of its place, with its lines when nothing else stands on them.
    fn remove(&mut self, n: usize) {
        let plan = self.plan;
        let text = plan.text;
        let Some(node) = self.node(n) else {
            return;
        };
        if let What::Else(_) = node.what {
            let then = node
                .parent
                .and_then(|p| self.node(p))
                .and_then(|n| n.body());
            if let Some(then) = then {
                let end = node.whole.end;
                self.push(
                    ByteSpan {
                        start: then.span.end,
                        end,
                    },
                    New::Gone,
                );
            }
            return;
        }
        let at = node.whole;
        if node
            .parent
            .and_then(|p| self.node(p))
            .is_some_and(Node::chained)
        {
            // The `else if` whose `if` goes.
            self.put(at, "{}");
            return;
        }
        let rest = rest_of(text, at.end as usize);
        if plan.own_line(at.start as usize).is_some() && blank(rest) {
            let (mut start, _) = line_of(text, at.start as usize);
            let next = |from: usize| {
                let rest = text.get(from..).unwrap_or("");
                rest.find('\n').map_or(text.len(), |i| from + i + 1)
            };
            let mut end = next(at.end as usize);
            // Of the empty lines on both sides one side is enough.
            let before = text.get(..start).unwrap_or("");
            let head = before.trim_end_matches([' ', '\t', '\n', '\r']);
            let gap = before.get(head.len()..).unwrap_or("").matches('\n').count() > 1;
            let open = head.is_empty() || head.ends_with('{');
            let mut below = end;
            while below < text.len() && blank(rest_of(text, below)) {
                below = next(below);
            }
            let after = text.get(below..).unwrap_or("").trim_start();
            if after.is_empty() || after.starts_with('}') {
                if gap && !head.is_empty() {
                    start = head.len()
                        + text
                            .get(head.len()..)
                            .and_then(|t| t.find('\n'))
                            .map_or(0, |i| i + 1);
                }
            } else if gap || open {
                end = below;
            }
            self.push(ByteSpan::new(start, end), New::Gone);
            return;
        }
        let next = self.ahead(at.end);
        let from = self.back(at.start);
        let comma = |i: u32| text.get(i as usize..).is_some_and(|t| t.starts_with(','));
        if comma(next) {
            let end = self.ahead(next + 1);
            self.push(
                ByteSpan {
                    start: at.start,
                    end,
                },
                New::Gone,
            );
        } else if from > 0 && comma(from - 1) {
            self.push(
                ByteSpan {
                    start: from - 1,
                    end: at.end,
                },
                New::Gone,
            );
        } else {
            self.push(
                ByteSpan {
                    start: from,
                    end: at.end,
                },
                New::Gone,
            );
        }
    }

    /// Puts new and moved statements where they belong.
    fn bodies(&mut self) -> Result<(), Diag> {
        let plan = self.plan;
        self.body(None)?;
        for n in 0..plan.nodes.len() {
            if plan.now.get(n).copied().flatten().is_some() {
                self.body(Some(n))?;
            }
        }
        Ok(())
    }

    /// The end of a statement that has neither a clause nor a body afterwards and stands in a block: among the fields
    /// there it is `floor deck {}`.
    fn wordless(&self, n: usize) -> Option<u32> {
        let records = &self.plan.after.records;
        let id = self.plan.now.get(n).copied().flatten()?;
        let above = records.get(&records.get(&id)?.parent?)?;
        if !matches!(above.kind, RecordKind::Block(_)) {
            return None;
        }
        let at = self.node(n)?.span;
        let (ast, _, _) = parse(&self.render(at, Some(n)));
        let first = ast.body.items().next()?;
        match &first.stmt {
            Stmt::Block {
                clauses,
                body: None,
                ..
            } => clauses.is_empty().then_some(at.end),
            _ => None,
        }
    }

    fn stays(&self, id: RecordId) -> Option<usize> {
        let n = self.plan.node_of.get(&id)?;
        (!self.plan.leaves.contains(n)).then_some(*n)
    }

    fn body(&mut self, of: Option<usize>) -> Result<(), Diag> {
        let plan = self.plan;
        self.owner = of;
        let id = of.and_then(|n| plan.now.get(n).copied().flatten());
        let (items, arms) = children(plan.after, id);
        // The statements that go in, each run with the one before it that stays.
        let mut runs: Vec<(Option<usize>, Vec<RecordId>)> = Vec::new();
        let mut before = None;
        for id in items {
            match self.stays(id) {
                Some(n) => before = Some(n),
                None => match runs.last_mut() {
                    Some((b, run)) if *b == before => run.push(id),
                    _ => runs.push((before, vec![id])),
                },
            }
        }
        let node = of.and_then(|n| self.node(n));
        let body = node.map_or(Some(plan.file), Node::body);
        if let Some((node, n)) = node.zip(of) {
            if let Some(arm) = arms.first().filter(|a| self.stays(**a).is_none()) {
                let end = body.map_or(node.span.end, |b| b.span.end);
                let at = ByteSpan { start: end, end };
                self.push(at, New::Other(*arm));
            }
            let line = body.is_none_or(|b| !plan.slice(b.span).contains('\n'));
            let again = self.laid_out.get(&n).cloned();
            if again.is_some() || !runs.is_empty() && (line || node.chained()) {
                let fields = again.unwrap_or_default();
                if body.is_none() && runs.is_empty() {
                    self.insert(node.span.end, format!(" {{ {} }}", fields.join(", ")));
                    return Ok(());
                }
                let at = match body {
                    Some(b) => b.span,
                    None => ByteSpan {
                        start: node.span.end,
                        end: node.span.end,
                    },
                };
                self.push(at, New::Body { node: n, fields });
                return Ok(());
            }
        }
        let Some(body) = body else {
            return Ok(());
        };
        for (before, ids) in runs {
            let nl = plan.nl.to_string();
            let by = match node {
                Some(node) => self.inside(node, body),
                None => String::new(),
            };
            let at = match before.and_then(|n| self.node(n)) {
                Some(b) => b.whole.end,
                None => self.top(node.is_none(), body),
            };
            let rest = rest_of(plan.text, at as usize);
            let new = if before.is_none() && node.is_none() && plan.own_line(at as usize).is_some()
            {
                let rest = plan.text.get(at as usize..).unwrap_or("");
                let behind = if blank(rest) && !rest.is_empty() {
                    ""
                } else {
                    &nl
                };
                New::Nodes {
                    ids,
                    by,
                    before: String::new(),
                    behind: behind.into(),
                }
            } else {
                let outer = node.map_or("", |n| line_of(plan.text, n.span.start as usize).1);
                let behind = if blank(rest) {
                    String::new()
                } else {
                    format!("{nl}{outer}")
                };
                New::Nodes {
                    ids,
                    by,
                    before: nl,
                    behind,
                }
            };
            self.push(ByteSpan { start: at, end: at }, new);
        }
        Ok(())
    }

    /// Where the first statement of a body goes: behind the fields that stand above the statements.
    fn top(&self, file: bool, body: &Body) -> u32 {
        let first = body
            .entries
            .iter()
            .take_while(|e| matches!(e, Entry::Field(_)));
        let last = first.last().and_then(|e| match e {
            Entry::Field(f) => Some(f),
            Entry::Item(_) => None,
        });
        if let Some(f) = last {
            let next = self.ahead(f.span.end);
            let comma = self
                .plan
                .text
                .get(next as usize..)
                .is_some_and(|t| t.starts_with(','));
            let end = if comma { next + 1 } else { f.span.end };
            return f
                .trivia
                .trailing
                .as_ref()
                .map_or(end, |c| end.max(c.span.end));
        }
        if file {
            let text = self.plan.text;
            let start = if text.starts_with('\u{feff}') { 3 } else { 0 };
            let header = text
                .get(start..)
                .is_some_and(|t| t.starts_with("//! orbit doc="));
            return if header {
                rest_of(text, start).len() as u32 + start as u32
            } else {
                start as u32
            };
        }
        body.open
            .as_ref()
            .map_or(body.span.start + 1, |c| c.span.end)
    }

    // ---- The new text ----

    /// The node is the other one or stands in it.
    fn within(&self, n: usize, outer: usize) -> bool {
        let up = std::iter::successors(Some(n), |n| self.node(*n)?.parent);
        up.into_iter().any(|n| n == outer)
    }

    /// A piece of the text with the edits in it: that of a node, or the whole of it.
    fn render(&self, at: ByteSpan, of: Option<usize>) -> String {
        let text = self.plan.text;
        let mine = |e: &Edit| match (of, e.owner) {
            (Some(of), Some(owner)) => self.within(owner, of),
            (of, _) => of.is_none(),
        };
        // What leaves the piece. A statement does not leave itself, nor what goes with it.
        let mut gone: BTreeSet<usize> = BTreeSet::new();
        for e in self.list.iter().filter(|e| matches!(e.new, New::Gone)) {
            gone.extend(e.owner.filter(|n| of != Some(*n) && mine(e)));
        }
        let leaves = |e: &Edit| {
            let up = std::iter::successors(e.owner, |n| self.node(*n)?.parent);
            up.into_iter().any(|n| gone.contains(&n))
        };
        let mut out = String::new();
        let mut from = at.start;
        let first = self.list.partition_point(|e| e.at.start < at.start);
        for e in self.list.iter().skip(first) {
            if e.at.start > at.end {
                break;
            }
            if e.at.end > at.end || !mine(e) {
                continue;
            }
            match e.new {
                New::Gone if !e.owner.is_some_and(|n| gone.contains(&n)) => continue,
                New::Gone => {}
                _ if leaves(e) => continue,
                _ => {}
            }
            // The body of an `else if` is the `if`, which is not laid out again within itself.
            let outer = |n: &usize| of != Some(*n) && self.node(*n).is_some_and(Node::chained);
            if e.at == at && matches!(&e.new, New::Body { node, .. } if outer(node)) {
                continue;
            }
            if e.at.start < from {
                // Two pieces that go may overlap in the empty lines between them.
                if e.at.end > from && matches!(e.new, New::Gone) {
                    from = e.at.end;
                }
                continue;
            }
            out.push_str(
                ByteSpan {
                    start: from,
                    end: e.at.start,
                }
                .of(text),
            );
            out.push_str(&self.new_text(&e.new));
            from = e.at.end;
        }
        out.push_str(
            ByteSpan {
                start: from,
                end: at.end.max(from),
            }
            .of(text),
        );
        out
    }

    fn new_text(&self, new: &New) -> String {
        let nl = self.plan.nl;
        match new {
            New::Text(t) => t.clone(),
            New::Gone => String::new(),
            New::Nodes {
                ids,
                by,
                before,
                behind,
            } => {
                let all = ids.iter().map(|id| indent(&self.statement(*id), by, nl));
                let all: Vec<String> = all.collect();
                // `//` would take what follows on the line with it.
                let last = all.last().and_then(|t| t.lines().last()).unwrap_or("");
                let open = behind.is_empty() && before.is_empty() && last.contains("//");
                let end = if open { nl } else { "" };
                format!("{before}{}{behind}{end}", all.join(nl))
            }
            New::Body { node, fields } => self.lay_out(*node, fields),
            New::Other(id) => {
                let r = self.plan.after.records.get(id);
                let parent = r
                    .and_then(|r| r.parent)
                    .and_then(|p| self.plan.node_of.get(&p));
                let above = parent.and_then(|n| self.node(*n));
                let by = above.map_or("", |n| line_of(self.plan.text, n.span.start as usize).1);
                let text = self.other(*id);
                let text = indent(&text, by, nl);
                if text.trim_start().starts_with("//") {
                    format!("{nl}{text}")
                } else {
                    format!(" {}", text.trim_start())
                }
            }
        }
    }

    /// The body of a statement with each entry on a line of its own.
    fn lay_out(&self, n: usize, fields: &[String]) -> String {
        let plan = self.plan;
        let nl = plan.nl;
        let Some(node) = self.node(n) else {
            return String::new();
        };
        let outer = line_of(plan.text, node.span.start as usize).1;
        let by = format!("{outer}{}", plan.unit);
        let mut lines: Vec<String> = Vec::new();
        if let Some(b) = node.body().filter(|_| !node.chained()) {
            let left = b.fields().filter(|f| !self.gone.contains(&f.span.start));
            lines.extend(left.map(|f| indent(&self.dedented(f.span, n), &by, nl)));
            // What cannot be read stays as it is.
            let bad = b.items().filter(|i| matches!(i.stmt, Stmt::Invalid(_)));
            lines.extend(bad.map(|i| indent(&self.dedented(i.span, n), &by, nl)));
        }
        lines.extend(fields.iter().map(|f| indent(f, &by, nl)));
        let id = plan.now.get(n).copied().flatten();
        for id in children(plan.after, id).0 {
            lines.push(indent(&self.statement(id), &by, nl));
        }
        let space = if node.body().is_none() { " " } else { "" };
        if lines.is_empty() {
            return format!("{space}{{}}");
        }
        format!("{space}{{{nl}{}{nl}{outer}}}", lines.join(nl))
    }

    /// A piece of the text without the white space that the lines of its statement start with.
    fn dedented(&self, at: ByteSpan, of: usize) -> String {
        let by = line_of(self.plan.text, at.start as usize).1;
        let text = self.render(at, Some(of));
        let mut lines = text.split('\n').map(|l| l.trim_end_matches('\r'));
        let first = lines.next().unwrap_or("").to_string();
        let rest = lines.map(|l| l.strip_prefix(by).unwrap_or(l.trim_start()).to_string());
        std::iter::once(first)
            .chain(rest)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// A statement as it is afterwards, at no depth: the text it has with the edits in it, or the printed form.
    fn statement(&self, id: RecordId) -> String {
        if let Some(n) = self.plan.node_of.get(&id) {
            if let Some(node) = self.node(*n) {
                if let Some(note) = self.notes.get(n) {
                    let text = self.dedented(node.span, *n);
                    return format!("{note}\n{text}").trim_start().to_string();
                }
                return self.dedented(node.whole, *n);
            }
        }
        // What stands in it and has a text already keeps it.
        let mut given = BTreeMap::new();
        let mut open = vec![id];
        while let Some(next) = open.pop() {
            let (items, arms) = children(self.plan.after, Some(next));
            for c in items.into_iter().chain(arms) {
                if self.plan.node_of.contains_key(&c) {
                    given.insert(c, self.statement(c));
                } else {
                    open.push(c);
                }
            }
        }
        self.scribe.borrow_mut().statement(id, given)
    }

    /// `else { … }`, with its comments above it.
    fn other(&self, id: RecordId) -> String {
        if let Some(n) = self.plan.node_of.get(&id) {
            let whole = self.node(*n).map(|n| n.whole);
            return whole.map_or(String::new(), |at| self.dedented(at, *n));
        }
        let r = self.plan.after.records.get(&id);
        let note = r.and_then(|r| r.note.as_ref());
        let lines = note.into_iter().flat_map(|n| n.split('\n'));
        let note: String = lines
            .map(|l| format!("// {l}").trim_end().to_string() + "\n")
            .collect();
        let items = children(self.plan.after, Some(id)).0;
        let items = items
            .iter()
            .map(|id| indent(&self.statement(*id), &self.plan.unit, "\n"));
        let items: Vec<String> = items.collect();
        if items.is_empty() {
            return format!("{note}else {{}}");
        }
        format!("{note}else {{\n{}\n}}", items.join("\n"))
    }
}
