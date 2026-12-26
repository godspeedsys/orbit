//! Work package: Language. Implements bare-mode documents (10.1): a document built from text alone, whose ids are a pure
//! function of the text.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use crate::diag::{codes, Diag};
use crate::doc::{keys, Document, Field, Op, Record, RecordKind, Slot, Writers};
use crate::expr::{Expr, ExprSrc, KindRef, Node};
use crate::ids::{ChangeId, DocId, Loc, RecordId, Sym};
use crate::kinds::Catalog;
use crate::lang::ast::{Ast, Body, Else, Item, Name, Stmt, Trivia, TypeExpr};
use crate::lang::check;
use crate::lang::expr::checker::{Checker, Cx};
use crate::lang::expr::lexer::{ByteSpan, Comment};
use crate::lang::expr::names::Names;
use crate::lang::expr::parse::{parse_expr, relation_word, Source};
use crate::lang::expr::schema::Expected;
use crate::lang::expr::text::{
    folded, folds, pieces, pieces_at, read_id, ref_tokens, spell_id, stored, Fold, Piece, Role,
};
use crate::lang::parser::parse;
use crate::lang::sourcemap::{Lines, SourceMap, Span};

/// What a bare file says.
#[derive(Clone, Debug)]
pub struct Bare {
    pub doc: Document,
    /// Where the records stand in the text, by their ids, with every token that names one.
    pub map: SourceMap,
    /// The mistakes in the text and those the static checks of 3.1 find, in the order of the text.
    pub diags: Vec<Diag>,
    /// The record of every node of the text in source order, as in `TextBase.idmap`. The nil id stands for a statement
    /// that does not parse: it has a diagnostic and no record.
    pub ids: Vec<RecordId>,
}

/// The first 128 bits of a hash over parts that cannot run into each other.
fn hash(domain: &str, parts: &[&[u8]]) -> u128 {
    let mut h = Sha256::new();
    for part in std::iter::once(&domain.as_bytes()).chain(parts) {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part);
    }
    let digest = h.finalize();
    digest
        .iter()
        .take(16)
        .fold(0, |n, b| (n << 8) | u128::from(*b))
}

/// The id of a record as a function of what `parts` say of it.
pub(crate) fn derived(parts: &[&[u8]]) -> RecordId {
    RecordId(hash("orbit record", parts))
}

pub(crate) fn doc_id(name: &str) -> DocId {
    DocId(hash("orbit file", &[name.as_bytes()]))
}

/// The resolved value of a field.
enum Val {
    Expr(Expr),
    Type(TypeExpr),
    /// Another production, or a word, as it is written.
    Plain(String),
}

struct Draft<'a> {
    id: RecordId,
    parent: Option<RecordId>,
    kind: RecordKind,
    /// The word that names the kind.
    word: Option<&'a Name>,
    name: Option<Sym>,
    /// The id that stands in the place of the name.
    given: Option<RecordId>,
    fields: Vec<(Sym, Raw<'a>)>,
    note: Vec<String>,
}

/// The value of a field as it is written.
enum Raw<'a> {
    Expr(&'a Source),
    Type(&'a crate::lang::ast::TypeSource),
    Plain(String),
}

struct Walk<'a> {
    /// The drafts by their place in the text; None for a statement that does not parse.
    drafts: Vec<Option<Draft<'a>>>,
    /// The ids the records are known to have, by their place. The nil id is none.
    known: &'a [RecordId],
    /// The ids given so far.
    taken: BTreeSet<RecordId>,
}

/// The id a record has until its own can be computed. It is a hash, so that no id written in the text is the same.
fn temporary(n: usize) -> RecordId {
    RecordId(hash("orbit place", &[&(n as u64).to_be_bytes()]))
}

/// The line of a note that a comment is.
fn line(c: &Comment) -> String {
    let text = c.text.strip_prefix(' ').unwrap_or(&c.text);
    text.trim_end().to_string()
}

/// The comments of a statement in the order of the text. An empty line stands between those that stand free above it and
/// those that are its own.
fn comments(t: &Trivia, bodies: &[&Body]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let own = t.leading.len() - t.attached().len();
    for (i, c) in t.leading.iter().enumerate() {
        if i > 0 && (c.blank > 0 || i == own) {
            out.push(String::new());
        }
        out.push(line(c));
    }
    if own > 0 && own == t.leading.len() {
        out.push(String::new());
    }
    out.extend(t.inner.iter().map(line));
    for body in bodies {
        out.extend(body.open.iter().map(line));
        for f in body.fields() {
            let t = &f.trivia;
            let all = t.leading.iter().chain(&t.inner).chain(&t.trailing);
            out.extend(all.map(line));
        }
        out.extend(body.end.iter().map(line));
    }
    out.extend(t.trailing.iter().map(line));
    out
}

impl<'a> Walk<'a> {
    fn body(&mut self, parent: Option<RecordId>, body: &'a Body) {
        // The comments of a statement that has no record go to the next one.
        let mut free: Vec<String> = Vec::new();
        let mut last = None;
        for item in body.items() {
            let at = self.drafts.len();
            let mut note = std::mem::take(&mut free);
            self.item(parent, item);
            match self.drafts.get_mut(at).and_then(Option::as_mut) {
                Some(d) => {
                    note.append(&mut d.note);
                    d.note = note;
                    last = Some(at);
                }
                None => {
                    note.extend(comments(&item.trivia, &[]));
                    free = note;
                }
            }
        }
        if let Some(d) = last.and_then(|i| self.drafts.get_mut(i)?.as_mut()) {
            d.note.append(&mut free);
        }
    }

    fn item(&mut self, parent: Option<RecordId>, item: &'a Item) {
        let id = self.known();
        let mut d = Draft {
            id,
            parent,
            kind: RecordKind::Let,
            word: None,
            name: None,
            given: None,
            fields: Vec::new(),
            note: Vec::new(),
        };
        if let Some(name) = item.stmt.name() {
            d.given = name.id;
            d.name = name.id.is_none().then(|| name.text.clone());
        }
        if let Some(given) = d.given.filter(|_| id == temporary(self.drafts.len())) {
            if given != RecordId::NIL && self.taken.insert(given) {
                d.id = given;
            }
        }
        let id = d.id;
        let mut set = |key: &str, value: Raw<'a>| d.fields.push((key.into(), value));
        let fields = |body: &'a Body, set: &mut dyn FnMut(&str, Raw<'a>)| {
            for f in body.fields() {
                set(&f.key.text, Raw::Expr(&f.value));
            }
        };
        let own: Vec<&Body>;
        d.kind = match &item.stmt {
            Stmt::Let { args, value, .. } => {
                if let Some(args) = args {
                    let names: Vec<&str> = args.names.iter().map(|a| &*a.text).collect();
                    set(keys::ARGS, Raw::Plain(names.join(", ")));
                }
                set(keys::VALUE, Raw::Expr(value));
                own = Vec::new();
                RecordKind::Let
            }
            Stmt::Param {
                ty, default, body, ..
            } => {
                set(keys::TYPE, Raw::Type(ty));
                if let Some(v) = default {
                    set(keys::DEFAULT, Raw::Expr(v));
                }
                own = body.iter().collect();
                own.iter().for_each(|b| fields(b, &mut set));
                RecordKind::Param
            }
            Stmt::Define {
                host, class, body, ..
            } => {
                for (key, word) in [(keys::HOST, host), (keys::CLASS, class)] {
                    if let Some(w) = word {
                        set(key, Raw::Plain(w.text.to_string()));
                    }
                }
                fields(body, &mut set);
                own = vec![body];
                RecordKind::Define
            }
            Stmt::For { var, over, body } => {
                set(keys::VAR, Raw::Plain(var.text.to_string()));
                set(keys::IN, Raw::Expr(over));
                own = vec![body];
                RecordKind::For
            }
            Stmt::If { cond, then, .. } => {
                set(keys::COND, Raw::Expr(cond));
                own = vec![then];
                RecordKind::If
            }
            Stmt::Require { cond, message } => {
                set(keys::COND, Raw::Expr(cond));
                if let Some(m) = message {
                    set(keys::MESSAGE, Raw::Expr(m));
                }
                own = Vec::new();
                RecordKind::Require
            }
            Stmt::Defaults { kind, body } => {
                fields(body, &mut set);
                own = vec![body];
                d.word = Some(kind);
                RecordKind::Defaults(KindRef::Builtin(kind.text.clone()))
            }
            Stmt::Block {
                kind,
                clauses,
                body,
                ..
            } => {
                for c in clauses {
                    set(relation_word(c.word), Raw::Expr(&c.value));
                }
                own = body.iter().collect();
                own.iter().for_each(|b| fields(b, &mut set));
                d.word = Some(kind);
                if &*kind.text == "group" {
                    RecordKind::Group
                } else {
                    RecordKind::Block(KindRef::Builtin(kind.text.clone()))
                }
            }
            Stmt::Section { word, body, .. } => {
                fields(body, &mut set);
                own = vec![body];
                RecordKind::Section(word.clone())
            }
            Stmt::Invalid(_) => {
                self.drafts.push(None);
                return;
            }
        };
        d.note = comments(&item.trivia, &own);
        self.drafts.push(Some(d));
        for body in own {
            self.body(Some(id), body);
        }
        if let Stmt::If {
            otherwise: Some(e), ..
        } = &item.stmt
        {
            self.other(id, e);
        }
    }

    /// The `else` of an `if`: a child of its record. The comments of an `else if` are those of the `else`.
    fn other(&mut self, parent: RecordId, e: &'a Else) {
        let at = self.drafts.len();
        let id = self.known();
        self.drafts.push(Some(Draft {
            id,
            parent: Some(parent),
            kind: RecordKind::Else,
            word: None,
            name: None,
            given: None,
            fields: Vec::new(),
            note: comments(&e.trivia, &[&e.body]),
        }));
        self.body(Some(id), &e.body);
        if e.chained {
            let inner = self.drafts.get_mut(at + 1).and_then(Option::as_mut);
            let note = inner.map(|d| std::mem::take(&mut d.note));
            if let Some(d) = self.drafts.get_mut(at).and_then(Option::as_mut) {
                d.note.extend(note.into_iter().flatten());
            }
        }
    }

    /// The id of the next record: the one it is known to have, or one that stands for its place.
    fn known(&mut self) -> RecordId {
        let n = self.drafts.len();
        let known = self.known.get(n).copied();
        known
            .filter(|id| *id != RecordId::NIL && self.taken.insert(*id))
            .unwrap_or_else(|| temporary(n))
    }
}

const NEVER: Slot = Slot {
    by: ChangeId::NIL,
    touched: ChangeId::NIL,
};

/// A document of drafts whose fields hold `text`.
fn assemble<'a>(
    id: DocId,
    drafts: impl Iterator<Item = (&'a Draft<'a>, RecordId, Option<RecordId>, RecordKind)>,
    text: &dyn Fn(RecordId) -> BTreeMap<Sym, Field>,
) -> Document {
    let mut doc = Document::new(id);
    for (d, id, parent, kind) in drafts {
        let note = d.note.join("\n");
        let record = Record {
            id,
            parent,
            kind,
            name: d.name.clone(),
            fields: text(d.id),
            note: (!d.note.is_empty()).then_some(note),
            deleted: false,
            by: Writers {
                name: NEVER,
                place: NEVER,
                live: NEVER,
                note: NEVER,
            },
        };
        doc.records.insert(id, record);
        doc.order.entry(parent).or_default().push(id);
    }
    doc
}

fn field(text: String) -> Field {
    Field {
        value: Some(ExprSrc(text.into())),
        slot: NEVER,
    }
}

/// The text of a value whose references are ids.
fn text_of(value: &Val, pieces: &[Piece], refs: &[(usize, RecordId)], folds: &[Fold]) -> String {
    match value {
        Val::Plain(t) => t.clone(),
        Val::Type(TypeExpr::Invalid(t)) => t.to_string(),
        Val::Expr(Expr {
            node: Node::Invalid(t),
            ..
        }) => t.to_string(),
        Val::Type(_) => stored(pieces, refs, folds, true),
        Val::Expr(_) => stored(pieces, refs, folds, false),
    }
}

/// The expressions in a type: the bounds of its ranges, and the kinds.
fn bounds(t: &TypeExpr) -> Vec<&Expr> {
    match t {
        TypeExpr::Name(_, Some((a, b))) => std::iter::once(a).chain(b).collect(),
        TypeExpr::List(t) => bounds(t),
        TypeExpr::Tuple(v) | TypeExpr::Either(v) => v.iter().flat_map(bounds).collect(),
        TypeExpr::Name(_, None) | TypeExpr::Invalid(_) => Vec::new(),
    }
}

/// The tokens of a type that name records.
pub(crate) fn type_refs(t: &TypeExpr, pieces: &[Piece]) -> Vec<(usize, RecordId, Role)> {
    let all = bounds(t).into_iter();
    all.flat_map(|e| ref_tokens(e, pieces)).collect()
}

/// The text with other ids in it.
pub(crate) fn relabel(text: &str, ids: &BTreeMap<RecordId, RecordId>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('@') {
        let (before, tail) = rest.split_at(at);
        out.push_str(before);
        let id = tail.get(..27).and_then(read_id);
        match id.and_then(|id| Some((ids.get(&id)?, tail.get(27..)?))) {
            Some((new, after)) => {
                out.push_str(&spell_id(*new));
                rest = after;
            }
            None => {
                out.push('@');
                rest = tail.get(1..).unwrap_or("");
            }
        }
    }
    out + rest
}

pub(crate) fn relabel_kind(kind: &RecordKind, ids: &BTreeMap<RecordId, RecordId>) -> RecordKind {
    let new = |k: &KindRef| match k {
        KindRef::Defined(id) => KindRef::Defined(ids.get(id).copied().unwrap_or(*id)),
        k => k.clone(),
    };
    match kind {
        RecordKind::Block(k) => RecordKind::Block(new(k)),
        RecordKind::Defaults(k) => RecordKind::Defaults(new(k)),
        k => k.clone(),
    }
}

/// The kind of a record as one word, for the hashes of 10.1.
pub(crate) fn kind_word(kind: &RecordKind) -> String {
    let of = |k: &KindRef| match k {
        KindRef::Builtin(w) => w.to_string(),
        KindRef::Defined(id) => spell_id(*id),
    };
    match kind {
        RecordKind::Block(k) => format!("block:{}", of(k)),
        RecordKind::Defaults(k) => format!("defaults:{}", of(k)),
        RecordKind::Section(w) => format!("section:{w}"),
        RecordKind::Group => "group".into(),
        RecordKind::Let => "let".into(),
        RecordKind::Param => "param".into(),
        RecordKind::Define => "define".into(),
        RecordKind::For => "for".into(),
        RecordKind::If => "if".into(),
        RecordKind::Else => "else".into(),
        RecordKind::Require => "require".into(),
    }
}

/// A resolved field: its key and text with temporary ids, and its tokens that name records.
struct Done {
    written: Sym,
    key: Sym,
    text: String,
    /// By the tokens of the file, as the paths below are.
    refs: Vec<(usize, RecordId)>,
    folds: Vec<Fold>,
}

/// What a text says, with its names resolved, before anything in it is checked.
struct Resolved<'a> {
    drafts: Vec<Option<Draft<'a>>>,
    done: BTreeMap<RecordId, Vec<Done>>,
    /// The records with their fields as they are written, by their temporary ids.
    written: Document,
    /// The ids by the temporary ones. One that is not here is no temporary one.
    ids: BTreeMap<RecordId, RecordId>,
    doc: Document,
    /// `Bare.ids`.
    order: Vec<RecordId>,
}

/// Reads the statements of a tree and resolves their names. The records take the ids of 10.1, or those of `known`, by
/// their place, where the text is one of a document; there a record that has none keeps an id that stands for its place.
fn resolve_text<'a>(
    name: &str,
    text: &str,
    ast: &'a Ast,
    catalog: &Catalog,
    known: Option<&'a [RecordId]>,
) -> Resolved<'a> {
    let root = header(ast).unwrap_or_else(|| doc_id(name));
    let mut walk = Walk {
        drafts: Vec::new(),
        known: known.unwrap_or(&[]),
        taken: BTreeSet::new(),
    };
    walk.body(None, &ast.body);
    let mut drafts = walk.drafts;
    if let Some(d) = drafts
        .iter_mut()
        .flatten()
        .filter(|d| d.parent.is_none())
        .last()
    {
        d.note.extend(ast.body.end.iter().map(line));
    }

    // The kinds: a definition of the file comes before a built-in kind of its name (9.4).
    let none = |_: RecordId| BTreeMap::new();
    let shapes = |drafts: &[Option<Draft>], text: &dyn Fn(RecordId) -> BTreeMap<Sym, Field>| {
        let all = drafts.iter().flatten();
        let all = all.map(|d| (d, d.id, d.parent, d.kind.clone()));
        assemble(root, all, text)
    };
    let skeleton = shapes(&drafts, &none);
    let names = Names::new(&skeleton);
    for d in drafts.iter_mut().flatten() {
        let Some(word) = d.word else {
            continue;
        };
        let id = word.id.or_else(|| names.definition(d.parent, &word.text));
        let (Some(id), true) = (id, d.kind != RecordKind::Group) else {
            continue;
        };
        d.kind = match d.kind {
            RecordKind::Defaults(_) => RecordKind::Defaults(KindRef::Defined(id)),
            _ => RecordKind::Block(KindRef::Defined(id)),
        };
    }
    // The keys: a parameter of a definition is named by its id (2.6). Of a field given twice the first one counts.
    let mut fields: Vec<Vec<(Sym, Sym, Vec<Piece>)>> = Vec::with_capacity(drafts.len());
    let typed = shapes(&drafts, &none);
    let keyer = Checker::fresh(&typed, catalog);
    for d in &mut drafts {
        let mut out: Vec<(Sym, Sym, Vec<Piece>)> = Vec::new();
        if let Some(d) = d {
            let own = std::mem::take(&mut d.fields);
            for (written, raw) in own {
                let id = match &d.kind {
                    RecordKind::Block(KindRef::Defined(def))
                    | RecordKind::Defaults(KindRef::Defined(def)) => {
                        keyer.defined_param(*def, &written)
                    }
                    _ => None,
                };
                let key: Sym = id.map_or_else(|| written.clone(), |id| spell_id(id).into());
                if out.iter().any(|(_, k, _)| *k == key) {
                    continue;
                }
                let pieces = match &raw {
                    Raw::Expr(s) => pieces_at(text, &s.tokens, &s.marks),
                    Raw::Type(s) => pieces_at(text, &s.tokens, &s.marks),
                    Raw::Plain(_) => Vec::new(),
                };
                out.push((written, key.clone(), pieces));
                d.fields.push((key, raw));
            }
        }
        fields.push(out);
    }
    drop(keyer);

    // The names, read in a document that holds the fields as they are written.
    let written = {
        let mut all: BTreeMap<RecordId, BTreeMap<Sym, Field>> = BTreeMap::new();
        for (d, f) in drafts.iter().zip(&fields) {
            let Some(d) = d else {
                continue;
            };
            let own = d.fields.iter().zip(f).map(|((key, raw), (_, _, pieces))| {
                let value = match raw {
                    Raw::Expr(s) => Val::Expr(s.expr.clone()),
                    Raw::Type(s) => Val::Type(s.ty.clone()),
                    Raw::Plain(t) => Val::Plain(t.clone()),
                };
                (key.clone(), field(text_of(&value, pieces, &[], &[])))
            });
            all.insert(d.id, own.collect());
        }
        shapes(&drafts, &|id| all.get(&id).cloned().unwrap_or_default())
    };
    let checker = Checker::fresh(&written, catalog);
    let mut done: BTreeMap<RecordId, Vec<Done>> = BTreeMap::new();
    for (d, f) in drafts.iter().zip(&fields) {
        let Some(d) = d else {
            continue;
        };
        let mut out = Vec::with_capacity(f.len());
        for ((key, raw), (name, _, pieces)) in d.fields.iter().zip(f) {
            let mut cx = checker.cx(d.id, key, false);
            let value = match raw {
                Raw::Expr(s) => Val::Expr(checker.res_field(&mut cx, &s.expr)),
                Raw::Type(s) => Val::Type(checker.res_type(&mut cx, &s.ty)),
                Raw::Plain(t) => Val::Plain(t.clone()),
            };
            let parts = match &value {
                Val::Expr(e) => vec![e],
                Val::Type(t) => bounds(t),
                Val::Plain(_) => Vec::new(),
            };
            let (refs, folds) = checker.names_in(&parts, pieces);
            out.push(Done {
                written: name.clone(),
                key: key.clone(),
                text: text_of(&value, pieces, &refs, &folds),
                refs,
                folds,
            });
        }
        done.insert(d.id, out);
    }

    // The ids and the document.
    let ids = match known {
        Some(_) => BTreeMap::new(),
        None => identify(root, &drafts, &done, &Names::new(&written)),
    };
    let place = |id: &RecordId| ids.get(id).copied().unwrap_or(*id);
    let texts = |id: RecordId| -> BTreeMap<Sym, Field> {
        let own = done.get(&id).into_iter().flatten();
        own.map(|f| (relabel(&f.key, &ids).into(), field(relabel(&f.text, &ids))))
            .collect()
    };
    let all = drafts.iter().flatten().map(|d| {
        let kind = relabel_kind(&d.kind, &ids);
        (d, place(&d.id), d.parent.as_ref().map(place), kind)
    });
    let doc = assemble(root, all, &texts);
    let order: Vec<RecordId> = drafts
        .iter()
        .map(|d| d.as_ref().map_or(RecordId::NIL, |d| place(&d.id)))
        .collect();

    Resolved {
        drafts,
        done,
        written,
        ids,
        doc,
        order,
    }
}

/// A text of a document read with the ids of its records, for the import of 10.4.
pub(crate) struct Reading {
    /// The records of the text and their fields in the stored form.
    pub doc: Document,
    /// The record of every node in source order, as in `TextBase.idmap`.
    pub ids: Vec<RecordId>,
    /// The same records with the names in their fields as they are written.
    pub written: Document,
    /// The records whose statements have an id in the place of the name, with that id. It is another than their own when a
    /// statement before it has it.
    pub nameless: BTreeMap<RecordId, RecordId>,
    /// The document that the first line names.
    pub header: Option<DocId>,
    pub map: SourceMap,
    /// The mistakes of syntax. Their records are places, as `parse` gives them.
    pub syntax: Vec<Diag>,
}

/// Reads a text whose records have the ids `known`, by their place. One without an id gets one that no record has, unless
/// the text gives it one. The id that a statement is written with means that statement in the whole text, whatever its own
/// is.
pub(crate) fn read_as(text: &str, catalog: &Catalog, known: &[RecordId]) -> Reading {
    let (ast, map, syntax) = parse(text);
    let r = resolve_text("", text, &ast, catalog, Some(known));
    let nameless: Vec<(RecordId, RecordId)> = r
        .drafts
        .iter()
        .flatten()
        .filter_map(|d| Some((d.id, d.given?)))
        .collect();
    let used: BTreeSet<&RecordId> = r.order.iter().collect();
    let mut means: BTreeMap<RecordId, RecordId> = BTreeMap::new();
    for (own, given) in nameless.iter().filter(|(_, g)| !used.contains(g)) {
        means.entry(*given).or_insert(*own);
    }
    let mut doc = r.doc;
    for record in doc.records.values_mut().filter(|_| !means.is_empty()) {
        record.kind = relabel_kind(&record.kind, &means);
        let fields = std::mem::take(&mut record.fields).into_iter();
        let new = |(key, mut f): (Sym, Field)| {
            let value = f.value.map(|v| ExprSrc(relabel(&v.0, &means).into()));
            f.value = value;
            (Sym::from(relabel(&key, &means)), f)
        };
        record.fields = fields.map(new).collect();
    }
    Reading {
        nameless: nameless.into_iter().collect(),
        header: header(&ast),
        doc,
        ids: r.order,
        written: r.written,
        map,
        syntax,
    }
}

/// The document id of the first line of an exported text.
fn header(ast: &Ast) -> Option<DocId> {
    let digits = ast.doc_id().filter(|t| t.len() == 32)?;
    let id = u128::from_str_radix(digits, 16).ok()?;
    (id != 0).then_some(DocId(id))
}

/// Builds the document of a bare `.oil` file, whose ids are "a pure function of its text"; the root is the hash of the
/// file's name, or the document id of the first line of an exported text. Section 10.1.
pub fn bare_with(name: &str, text: &str, catalog: &Catalog) -> Bare {
    let (ast, map, syntax) = parse(text);
    let Resolved {
        drafts,
        done,
        ids,
        doc,
        order,
        ..
    } = resolve_text(name, text, &ast, catalog, None);
    let place = |id: &RecordId| ids.get(id).copied().unwrap_or(*id);

    let map = finish_map(name, text, &map, &order, &drafts, &done, &place);
    // A path that is stored as one id moves the tokens behind it, and with them what the parser said of them.
    let mut paths: BTreeMap<(RecordId, Sym), &[Fold]> = BTreeMap::new();
    for (id, fields) in &done {
        for f in fields.iter().filter(|f| !f.folds.is_empty()) {
            let key = relabel(&f.key, &ids).into();
            paths.insert((place(id), key), &f.folds);
        }
    }
    // The fields whose text does not parse, unless it is the printer's `invalid("…")`: the parser has said so.
    let mut told: BTreeSet<(RecordId, Sym)> = BTreeSet::new();
    for d in drafts.iter().flatten() {
        for (key, raw) in &d.fields {
            let (bad, span) = match raw {
                Raw::Expr(s) => (matches!(s.expr.node, Node::Invalid(_)), s.span),
                Raw::Type(s) => (matches!(s.ty, TypeExpr::Invalid(_)), s.span),
                Raw::Plain(_) => continue,
            };
            if bad && !span.of(text).starts_with("invalid(") {
                told.insert((place(&d.id), relabel(key, &ids).into()));
            }
        }
    }
    let diags = diagnostics(&doc, catalog, syntax, told, &order, &map, &paths);
    Bare {
        doc,
        map,
        diags,
        ids: order,
    }
}

/// The ids of 10.1, by the temporary ones. A record that is written with an id keeps it, and none of the others may come
/// to the same one: the id that a text writes for a nameless statement is often the one that the next statement like it
/// would have by its place.
fn identify(
    root: DocId,
    drafts: &[Option<Draft>],
    done: &BTreeMap<RecordId, Vec<Done>>,
    names: &Names,
) -> BTreeMap<RecordId, RecordId> {
    let all: Vec<&Draft> = drafts.iter().flatten().collect();
    let parents: BTreeSet<RecordId> = all.iter().filter_map(|d| d.parent).collect();
    // The kind says which records are named by their place, whether or not anything stands in them yet. Another record
    // has children only by mistake (E-NEST), and theirs need its id.
    let holds = |d: &Draft| {
        use RecordKind::*;
        matches!(d.kind, For | If | Else | Group | Define | Section(_)) || parents.contains(&d.id)
    };
    let mut ids: BTreeMap<RecordId, RecordId> = BTreeMap::new();
    let written = all.iter().filter(|d| d.given == Some(d.id));
    let mut taken: BTreeSet<RecordId> = written.map(|d| d.id).collect();
    let above = |ids: &BTreeMap<RecordId, RecordId>, d: &Draft| match d.parent {
        None => root.0,
        Some(p) => ids.get(&p).unwrap_or(&p).0,
    };
    // Earlier declarations by (parent, name), and unnamed siblings by (parent, kind).
    let mut same: BTreeMap<(Option<RecordId>, String), u64> = BTreeMap::new();
    let mut used: BTreeSet<(Option<RecordId>, Sym, u64)> = BTreeSet::new();
    let mut later: Vec<&Draft> = Vec::new();
    for d in &all {
        if d.given == Some(d.id) {
            ids.insert(d.id, d.id);
            continue;
        }
        let parent = above(&ids, d).to_be_bytes();
        if let Some(name) = &d.name {
            let scope = match d.kind {
                RecordKind::Let | RecordKind::Param => names.scopes(d.parent).first().copied(),
                _ => Some(names.body_of(d.parent)),
            };
            let table = names.table(scope.flatten());
            let known = table.get(&**name).map_or(&[][..], Vec::as_slice);
            let earlier = known.iter().take_while(|id| **id != d.id);
            let own = known.contains(&d.id);
            let elsewhere = earlier.filter(|id| {
                let r = names.get(**id);
                own && r.is_some_and(|r| r.parent != d.parent)
            });
            let elsewhere = elsewhere.count() as u64;
            let here = same.entry((d.parent, format!("name {name}"))).or_default();
            let mut n = *here + elsewhere;
            *here += 1;
            // A `let` and a block of one name can have one parent and stand in two scopes, that of a `for` and that of
            // the body round it.
            let id = loop {
                let parts: [&[u8]; 4] = [b"name", &parent, name.as_bytes(), &n.to_be_bytes()];
                let id = derived(&parts);
                if used.insert((d.parent, name.clone(), n)) && taken.insert(id) {
                    break id;
                }
                n += 1;
            };
            ids.insert(d.id, id);
            continue;
        }
        let kind = kind_word(&relabel_kind(&d.kind, &ids));
        let n = same.entry((d.parent, format!("kind {kind}"))).or_default();
        if holds(d) {
            let id = loop {
                let parts: [&[u8]; 4] = [b"body", &parent, kind.as_bytes(), &n.to_be_bytes()];
                let id = derived(&parts);
                *n += 1;
                if taken.insert(id) {
                    break id;
                }
            };
            ids.insert(d.id, id);
        } else {
            *n += 1;
            later.push(d);
        }
    }
    // What has no name and holds nothing is named by nothing, so these need the ids above and none of each other's.
    let mut seen: BTreeMap<(u128, String, u128), u64> = BTreeMap::new();
    for d in later {
        let parent = above(&ids, d);
        let kind = kind_word(&relabel_kind(&d.kind, &ids));
        let mut own: Vec<(String, String)> = done
            .get(&d.id)
            .into_iter()
            .flatten()
            .map(|f| (relabel(&f.key, &ids), relabel(&f.text, &ids)))
            .collect();
        own.sort();
        let parts: Vec<&[u8]> = own
            .iter()
            .flat_map(|(k, t)| [k.as_bytes(), t.as_bytes()])
            .collect();
        let content = hash("orbit content", &parts);
        let n = seen.entry((parent, kind.clone(), content)).or_default();
        let id = loop {
            let parts: [&[u8]; 5] = [
                b"content",
                &parent.to_be_bytes(),
                kind.as_bytes(),
                &content.to_be_bytes(),
                &n.to_be_bytes(),
            ];
            let id = derived(&parts);
            *n += 1;
            if taken.insert(id) {
                break id;
            }
        };
        ids.insert(d.id, id);
    }
    ids
}

/// The map of the text by the records' ids, with the tokens that name them.
fn finish_map(
    name: &str,
    text: &str,
    map: &SourceMap,
    order: &[RecordId],
    drafts: &[Option<Draft>],
    done: &BTreeMap<RecordId, Vec<Done>>,
    place: &dyn Fn(&RecordId) -> RecordId,
) -> SourceMap {
    let mut out = map.rekey(name, &|id| real(order, id));
    let lines = Lines::new(text);
    let file: Sym = name.into();
    let span = |s: ByteSpan| Span {
        file: file.clone(),
        ..lines.span(s)
    };
    let mut refs: BTreeMap<RecordId, Vec<Span>> = BTreeMap::new();
    for d in drafts.iter().flatten() {
        let id = place(&d.id);
        if let (
            Some(word),
            RecordKind::Block(KindRef::Defined(def)) | RecordKind::Defaults(KindRef::Defined(def)),
        ) = (d.word, &d.kind)
        {
            refs.entry(place(def)).or_default().push(span(word.span));
        }
        for f in done.get(&d.id).into_iter().flatten() {
            let key: Sym = f.key.clone();
            let real_key = match read_id(&key) {
                Some(param) => Sym::from(spell_id(place(&param))),
                None => key,
            };
            let Some(mut entry) = out.fields.remove(&(id, f.written.clone())) else {
                continue;
            };
            if let Some(param) = read_id(&real_key) {
                // The key of `hand: right` names the parameter.
                let at = entry.0.start as usize;
                let key = ByteSpan::new(at, at + f.written.len());
                refs.entry(param).or_default().push(span(key));
            }
            for (i, target) in &f.refs {
                if let Some(s) = entry.1.get(*i) {
                    refs.entry(place(target)).or_default().push(s.clone());
                }
            }
            for fold in f.folds.iter().rev() {
                let ends = (entry.1.get(fold.from), entry.1.get(fold.to - 1));
                if let (Some(a), Some(b)) = ends {
                    let whole = ByteSpan::new(a.start as usize, b.end as usize);
                    entry.1.splice(fold.from..fold.to, [span(whole)]);
                    out.ends.extend(lines.odd_end(whole));
                }
            }
            out.fields.insert((id, real_key), entry);
        }
    }
    for v in refs.values_mut() {
        v.sort_by_key(|s| (s.start, s.end));
        v.dedup();
    }
    out.refs = refs;
    out
}

/// The record of the n-th node. The nil id is the file.
fn real(order: &[RecordId], id: RecordId) -> Option<RecordId> {
    if id == RecordId::NIL {
        return Some(id);
    }
    let n = usize::try_from(id.0).ok()?.checked_sub(1)?;
    order.get(n).copied().filter(|id| *id != RecordId::NIL)
}

/// The diagnostics of the text and of the checks, by their places.
fn diagnostics(
    doc: &Document,
    catalog: &Catalog,
    syntax: Vec<Diag>,
    mut told: BTreeSet<(RecordId, Sym)>,
    order: &[RecordId],
    map: &SourceMap,
    paths: &BTreeMap<(RecordId, Sym), &[Fold]>,
) -> Vec<Diag> {
    let checker = Checker::fresh(doc, catalog);
    let mut out: Vec<Diag> = Vec::new();
    let loc = |at: Loc| -> Loc {
        // A statement that has no record is reported at the file.
        let record = real(order, at.record).unwrap_or(RecordId::NIL);
        let field = at.field.map(|f| stored_key(doc, &checker, record, &f));
        let known = record != RecordId::NIL || at.record == RecordId::NIL;
        let own = field.clone().and_then(|f| paths.get(&(record, f)));
        let moved = |(a, b): (u32, u32)| {
            let Some(folds) = own else {
                return (a, b);
            };
            let new = |i: u32| u32::try_from(folded(folds, i as usize)).unwrap_or(u32::MAX);
            let end = if b > a { new(b - 1) + 1 } else { new(a) };
            (new(a), end)
        };
        Loc {
            record,
            field: field.filter(|_| known),
            tokens: at.tokens.filter(|_| known).map(moved),
        }
    };
    for mut d in syntax {
        d.at = d.at.map(loc);
        if let Some(Loc {
            record,
            field: Some(f),
            ..
        }) = &d.at
        {
            told.insert((*record, f.clone()));
        }
        for fix in &mut d.fixes {
            let ops = std::mem::take(&mut fix.ops).into_iter();
            fix.ops = ops
                .filter_map(|op| stored_op(doc, &checker, order, op))
                .collect();
        }
        d.fixes.retain(|f| !f.ops.is_empty());
        if d.code == codes::E_NEST {
            nested(doc, &checker, &mut d);
        }
        out.push(d);
    }
    let checks = check(doc, catalog).into_iter().filter(|d| {
        let at =
            d.at.as_ref()
                .and_then(|l| Some((l.record, l.field.clone()?)));
        // `hung a` in the body of a wall is read as a field that lacks its colon: one mistake.
        let twice = matches!(d.code, codes::E_EXPR_STORED | codes::W_PARAM_UNKNOWN);
        !twice || !at.is_some_and(|at| told.contains(&at))
    });
    out.extend(checks);
    let start = |d: &Diag| {
        let at = d.at.as_ref().and_then(|l| map.locate(l));
        at.map_or(0, |s| s.start)
    };
    out.sort_by_key(start);
    out
}

/// A document whose fields and kinds are as an author writes them, with names or with ids, in the form that is stored: the
/// second half of reading a text, for what comes from no text (9.9). With it come the mistakes of syntax, by record and
/// field; the field keeps its text.
pub(crate) fn resolve_written(
    mut written: Document,
    catalog: &Catalog,
) -> (Document, Vec<(RecordId, Sym, Vec<Diag>)>) {
    // The word of a kind means a definition where there is one of that name in scope.
    let names = Names::new(&written);
    let find = |r: &Record| {
        let word = match &r.kind {
            RecordKind::Block(KindRef::Builtin(w)) | RecordKind::Defaults(KindRef::Builtin(w)) => w,
            _ => return None,
        };
        let id = read_id(word).or_else(|| names.definition(r.parent, word))?;
        Some((r.id, KindRef::Defined(id)))
    };
    let defined: Vec<(RecordId, KindRef)> = written.records.values().filter_map(find).collect();
    drop(names);
    for (id, new) in defined {
        if let Some(r) = written.records.get_mut(&id) {
            match &mut r.kind {
                RecordKind::Block(k) | RecordKind::Defaults(k) => *k = new,
                _ => {}
            }
        }
    }

    let checker = Checker::fresh(&written, catalog);
    let mut out = written.clone();
    let mut wrong = Vec::new();
    for r in written.records.values() {
        let mut fields = BTreeMap::new();
        for (word, f) in &r.fields {
            let key = stored_key(&written, &checker, r.id, word);
            let text = f.value.as_ref().map_or("", |v| &*v.0);
            let ty = r.kind == RecordKind::Param && &**word == keys::TYPE;
            let mut new = checker.stored_form(r.id, word, text);
            if new.is_none() && (ty || checker.expected(r, word) != Expected::Syntax) {
                let problems = match ty {
                    true => crate::lang::parser::parse_type(text).1,
                    false => parse_expr(text).1,
                };
                wrong.push((r.id, key.clone(), problems));
            }
            fields.insert(key, field(new.take().unwrap_or_else(|| text.to_string())));
        }
        if let Some(own) = out.records.get_mut(&r.id) {
            own.fields = fields;
        }
    }
    (out, wrong)
}

/// A record that no change has written, as a bare file has them.
pub(crate) fn unwritten(
    id: RecordId,
    parent: Option<RecordId>,
    kind: RecordKind,
    name: Option<Sym>,
    fields: BTreeMap<Sym, String>,
    note: Option<String>,
) -> Record {
    Record {
        id,
        parent,
        kind,
        name,
        fields: fields.into_iter().map(|(k, v)| (k, field(v))).collect(),
        note,
        deleted: false,
        by: Writers {
            name: NEVER,
            place: NEVER,
            live: NEVER,
            note: NEVER,
        },
    }
}

/// The key of a field as the document has it.
fn stored_key(doc: &Document, checker: &Checker, record: RecordId, key: &Sym) -> Sym {
    let kind = doc.records.get(&record).map(|r| &r.kind);
    let Some(
        RecordKind::Block(KindRef::Defined(def)) | RecordKind::Defaults(KindRef::Defined(def)),
    ) = kind
    else {
        return key.clone();
    };
    let param = checker.defined_param(*def, key);
    param.map_or_else(|| key.clone(), |id| spell_id(id).into())
}

/// An op of a fix of the parser, whose records are places and whose texts have names, as one of the document.
fn stored_op(doc: &Document, checker: &Checker, order: &[RecordId], op: Op) -> Option<Op> {
    let known = |id: RecordId| real(order, id).filter(|id| *id != RecordId::NIL);
    Some(match op {
        Op::SetField { id, field, value } => {
            let id = known(id)?;
            let field = stored_key(doc, checker, id, &field);
            let value = value.map(|v| {
                let text = checker.stored_text(id, &field, &v.0);
                text.map_or(v, |(t, _)| ExprSrc(t.into()))
            });
            Op::SetField { id, field, value }
        }
        Op::SetNote { id, note } => Op::SetNote {
            id: known(id)?,
            note,
        },
        Op::Move { id, parent, after } => Op::Move {
            id: known(id)?,
            parent: match parent {
                Some(p) => Some(known(p)?),
                None => None,
            },
            after: after.and_then(known),
        },
        other => other,
    })
}

/// The fix of `E-NEST` gives the statement `in` or `on` the block it stood in: which one, the catalogue says.
fn nested(doc: &Document, checker: &Checker, d: &mut Diag) {
    let record = d.at.as_ref().and_then(|l| doc.records.get(&l.record));
    let owner = record.and_then(|r| doc.records.get(&r.parent?));
    let (Some(r), Some(owner)) = (record, owner) else {
        return;
    };
    let traits = checker.kind_of(r).and_then(|k| checker.traits(&k));
    let Some(traits) = traits else {
        return;
    };
    let word = if traits.hosted { "in" } else { "on" };
    for fix in &mut d.fixes {
        for op in &mut fix.ops {
            if let Op::SetField { field, value, .. } = op {
                *field = word.into();
                *value = Some(ExprSrc(spell_id(owner.id).into()));
                let name = owner.name.as_deref().unwrap_or("");
                fix.title = format!("move it out and write `{word} {name}`");
            }
        }
    }
}

impl<'d> Checker<'d> {
    /// Resolves the value of a field of the record of `cx`, against the type its key gives.
    pub(crate) fn res_field(&self, cx: &mut Cx, e: &Expr) -> Expr {
        let key = cx.key().to_string();
        let expected = self.names.get(cx.at.record).map(|r| self.expected(r, &key));
        cx.open = matches!(expected, Some(Expected::Unknown | Expected::NoParam));
        let want = match expected {
            Some(Expected::Is(t)) => Some(t),
            _ => None,
        };
        self.res(cx, e, want.as_ref())
    }

    pub(crate) fn is_group(&self, id: RecordId) -> bool {
        let r = self.names.get(id);
        r.is_some_and(|r| r.kind == RecordKind::Group)
    }

    /// The tokens of some resolved expressions that name records, and the paths that are stored as one id.
    fn names_in(&self, parts: &[&Expr], pieces: &[Piece]) -> (Vec<(usize, RecordId)>, Vec<Fold>) {
        let refs = parts.iter().flat_map(|e| ref_tokens(e, pieces));
        let refs = refs.map(|(i, id, _)| (i, id)).collect();
        let group = |id| self.is_group(id);
        let mut all: Vec<Fold> = parts
            .iter()
            .flat_map(|e| folds(e, pieces, &group))
            .collect();
        all.sort_by_key(|f| f.from);
        (refs, all)
    }

    /// The form in which a text of a field is stored, and whether a path in it became one id. None for one that does not
    /// parse.
    pub(crate) fn stored_text(
        &self,
        id: RecordId,
        key: &str,
        text: &str,
    ) -> Option<(String, bool)> {
        let (e, problems) = parse_expr(text);
        if !problems.is_empty() {
            return None;
        }
        let mut cx = self.cx(id, key, false);
        let e = self.res_field(&mut cx, &e);
        let pieces = pieces(text);
        let (refs, folds) = self.names_in(&[&e], &pieces);
        let text = text_of(&Val::Expr(e), &pieces, &refs, &folds);
        Some((text, !folds.is_empty()))
    }

    /// The form in which the text of any field is stored, for a comparison: `None` for one that does not parse, and for the
    /// productions that name nothing.
    pub(crate) fn stored_form(&self, id: RecordId, key: &str, text: &str) -> Option<String> {
        let r = self.names.get(id)?;
        if r.kind == RecordKind::Param && key == keys::TYPE {
            let (source, problems) = crate::lang::parser::parse_type(text);
            if !problems.is_empty() {
                return None;
            }
            let mut cx = self.cx(id, key, false);
            let ty = self.res_type(&mut cx, &source.ty);
            let pieces = pieces(text);
            let (refs, folds) = self.names_in(&bounds(&ty), &pieces);
            return Some(text_of(&Val::Type(ty), &pieces, &refs, &folds));
        }
        if self.expected(r, key) == Expected::Syntax {
            return None;
        }
        self.stored_text(id, key, text).map(|(t, _)| t)
    }

    /// A fix that writes a name into a path writes it as an author would: `g.w`. What it sets is what an import of that
    /// would store.
    pub(crate) fn settle_fixes(&self, diags: &mut [Diag]) {
        let fixes = diags.iter_mut().flat_map(|d| &mut d.fixes);
        for op in fixes.flat_map(|f| &mut f.ops) {
            let Op::SetField {
                id,
                field,
                value: Some(v),
            } = op
            else {
                continue;
            };
            let r = self.names.get(*id);
            if r.is_none_or(|r| self.expected(r, field) == Expected::Syntax) {
                continue;
            }
            if let Some((text, true)) = self.stored_text(*id, field, &v.0) {
                *v = ExprSrc(text.into());
            }
        }
    }
}
