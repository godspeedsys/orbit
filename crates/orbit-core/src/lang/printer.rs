//! Work package: Language. Implements the canonical printer (2.4, 9.2, 10.4).
//!
//! The text is made in two steps. First every field is spelled: each `@id` becomes the name of its record, and the text is
//! read again in place, as an import would read it. A name that does not come back as the same id is written another way.
//! Then the statements are laid out.

use std::collections::{BTreeMap, BTreeSet};

use crate::diag::{codes, Diag, Fix};
use crate::doc::{keys, Document, Op, Record, RecordKind};
use crate::expr::{Expr, KindRef, Node};
use crate::ids::{Loc, RecordId, Sym};
use crate::kinds::{Catalog, RelWord, CATALOG_VERSION};
use crate::lang::ast::{Body, Name, Stmt, TypeExpr};
use crate::lang::bare::type_refs;
use crate::lang::check::live;
use crate::lang::expr::checker::{diag, Checker};
use crate::lang::expr::lexer::{lex_value, ByteSpan, Tok, P};
use crate::lang::expr::names::{text_of, writable, writable_block, writable_kind, Names};
use crate::lang::expr::parse::{parse_expr, relation_word};
use crate::lang::expr::text::{
    join, pieces, quote_lines, read_id, ref_tokens, respell, spell_id, Piece,
};
use crate::lang::parser::{parse, parse_type, MAX_BODIES};
use crate::lang::sourcemap::Lines;
use crate::lang::{SourceMap, Span, TextBase};

/// The width a line keeps to where a body can be broken.
const WIDTH: usize = 100;
/// How deep statements are printed. No text can nest that deep, and no document that a text made does.
const MAX_DEPTH: usize = 128;

/// The order of the clauses of a block.
const CLAUSES: &[RelWord] = &[
    RelWord::Of,
    RelWord::On,
    RelWord::In,
    RelWord::From,
    RelWord::To,
    RelWord::Against,
    RelWord::Along,
    RelWord::At,
    RelWord::Within,
    RelWord::Facing,
    RelWord::Rotated,
    RelWord::Joins,
    RelWord::Under,
    RelWord::Through,
];

/// Prints a document as canonical text. "The printer proves its own output": before writing a name it checks that the
/// name, resolved at that site, yields the same id, and otherwise writes a qualified path or the literal `@id`.
/// The text is that of `print_mapped`. Section 2.4; 15.2 item 7.
pub fn print(doc: &Document) -> String {
    print_mapped(doc, "").0.text
}

/// Prints a document as `print` does, with what an export must keep: the base row of `path`, whose id map names the record
/// of every node printed and whose `seq` is the document's (10.4), and the source map, from which a diagnostic on an `.orb`
/// takes its line and column (2.8). `path` is also the `file` of every `Span`.
pub fn print_mapped(doc: &Document, path: &str) -> (TextBase, SourceMap) {
    let printed = print_with(doc, path, &Catalog::builtin(CATALOG_VERSION));
    (printed.base, printed.map)
}

/// A printed document.
#[derive(Clone, Debug)]
pub struct Printed {
    pub base: TextBase,
    pub map: SourceMap,
    /// `W-REF-OPAQUE` for each reference that could be written only as `@id` (2.4), and an error for each record that no
    /// text can hold: one that stands deeper than the parser goes (`E-DEPTH`), or whose kind no statement has
    /// (`E-KIND-UNKNOWN`). Such a record is left out of the text and of the id map with everything in it, so that the
    /// rest can be read back and an import leaves it as it is.
    pub diags: Vec<Diag>,
}

/// Prints a document with the kinds of a catalogue, which give the fields of a block their order and tell which words a
/// place reads as words.
pub fn print_with(doc: &Document, path: &str, catalog: &Catalog) -> Printed {
    let mut opaque: BTreeSet<RecordId> = BTreeSet::new();
    let mut unwritable: BTreeSet<RecordId> = BTreeSet::new();
    loop {
        let shown = present(doc, &opaque, &unwritable);
        let mut speller = Speller {
            stored: Checker::new(&shown, catalog),
            fresh: Checker::fresh(&shown, catalog),
            captured: BTreeSet::new(),
            diags: Vec::new(),
        };
        let mut spelled = BTreeMap::new();
        for id in live(&shown) {
            if let Some(r) = shown.records.get(&id) {
                spelled.insert(id, speller.statement(r));
            }
        }
        // A declaration that takes a word away from a stored use of a built-in name is written by its id itself, for
        // the use has no other spelling. Each round finds at least one more, so this ends.
        let more: Vec<RecordId> = speller.captured.difference(&opaque).copied().collect();
        if !more.is_empty() {
            opaque.extend(more);
            continue;
        }
        let mut diags = std::mem::take(&mut speller.diags);
        let mut out = Layout {
            names: Names::new(&shown),
            spelled: &spelled,
            text: String::new(),
            order: Vec::new(),
            parents: Vec::new(),
            above: None,
            statements: Vec::new(),
            fields: Vec::new(),
            name_spans: Vec::new(),
            refs: Vec::new(),
            blanks: Vec::new(),
            named: spelled.values().flat_map(Spelled::names).collect(),
            given: BTreeMap::new(),
        };
        if doc.id.0 != 0 {
            out.text = format!("//! orbit doc={:032x}\n", doc.id.0);
        }
        out.body(None, 0, false);
        out.space();
        let more = out.misread();
        if !more.is_empty() {
            unwritable.extend(more);
            continue;
        }
        diags.extend(unwritable.iter().map(|id| left_out(doc, *id)));
        let map = out.map(path);
        let base = TextBase {
            path: path.into(),
            text: out.text,
            idmap: out.order,
            seq: doc.seq,
        };
        return Printed { base, map, diags };
    }
}

/// Says that the text does not hold a record.
fn left_out(doc: &Document, id: RecordId) -> Diag {
    let record = doc.records.get(&id);
    let name = record.and_then(|r| r.name.clone());
    let what = name.map_or_else(|| "this record".into(), |n| format!("`{n}`"));
    let (code, why) = if doc.ancestors(id).count() >= MAX_BODIES as usize {
        let why = format!("statements nest at most {MAX_BODIES} deep in a text");
        (codes::E_DEPTH, why)
    } else {
        let kind = record.map(|r| r.kind.to_text()).unwrap_or_default();
        let why = format!("no statement here is read as a `{kind}`");
        (codes::E_KIND_UNKNOWN, why)
    };
    let mut d = diag(
        code,
        format!("the text leaves out {what} and everything in it: {why}"),
    );
    d.at = Some(Loc {
        record: id,
        field: None,
        tokens: None,
    });
    d
}

/// The document with the names the text will have. A name that cannot be written, and that of an `opaque` record, is left
/// out: such a record is declared and named by its id. A record that is referred to and has no name gets one. Those that
/// are `unwritable` are not there.
fn present(
    doc: &Document,
    opaque: &BTreeSet<RecordId>,
    unwritable: &BTreeSet<RecordId>,
) -> Document {
    let mut out = doc.clone();
    for id in unwritable {
        if let Some(r) = out.records.get_mut(id) {
            r.deleted = true;
        }
    }
    let mut named: BTreeSet<RecordId> = BTreeSet::new();
    let mut taken: BTreeSet<Sym> = BTreeSet::new();
    // The names of the records that the text leaves out are taken too.
    for r in live(doc).iter().filter_map(|id| doc.records.get(id)) {
        taken.extend(r.name.clone());
        taken.extend(text_of(r, keys::VAR).map(Sym::from));
    }
    let ids = live(&out);
    for r in ids.iter().filter_map(|id| doc.records.get(id)) {
        for f in r.fields.values().filter_map(|f| f.value.as_ref()) {
            for p in pieces(&f.0) {
                match p.tok {
                    Tok::Id(id) => {
                        named.insert(id);
                    }
                    // A new name must not catch a name that means nothing yet.
                    Tok::Ident(w) => {
                        taken.insert(w);
                    }
                    _ => {}
                }
            }
        }
    }
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    for id in ids {
        let Some(r) = out.records.get_mut(&id) else {
            continue;
        };
        let block = matches!(r.kind, RecordKind::Block(_) | RecordKind::Group);
        let fits = |n: &Sym| {
            if block {
                writable_block(n)
            } else {
                writable(n)
            }
        };
        if r.name.as_ref().is_some_and(|n| !fits(n)) || opaque.contains(&id) {
            r.name = None;
            continue;
        }
        let section = matches!(r.kind, RecordKind::Section(_));
        if r.name.is_some() || !(block || section) || !named.contains(&id) {
            continue;
        }
        let word = name_word(doc, r);
        let n = counts.entry(word.clone()).or_default();
        let name = loop {
            *n += 1;
            let name = Sym::from(format!("{word}_{n}"));
            if !taken.contains(&name) {
                break name;
            }
        };
        r.name = Some(name);
    }
    out
}

/// What the names begin with that a record without one gets where it is referred to.
fn name_word(doc: &Document, r: &Record) -> String {
    let word = match &r.kind {
        RecordKind::Block(KindRef::Builtin(k)) => k.to_string(),
        RecordKind::Block(KindRef::Defined(d)) => {
            let name = doc.records.get(d).and_then(|d| d.name.clone());
            name.map_or_else(|| "block".into(), |n| n.to_string())
        }
        RecordKind::Section(w) => w.to_string(),
        _ => "group".into(),
    };
    if writable(&word) {
        word
    } else {
        "block".into()
    }
}

/// Whether a name can be one that `present` made up for a record. The word before the number is not that of now when a
/// definition was renamed since, and any then counts.
pub(crate) fn made_up_name(doc: &Document, r: &Record, name: &str) -> bool {
    let Some((word, number)) = name.rsplit_once('_') else {
        return false;
    };
    let digits = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    let defined = matches!(r.kind, RecordKind::Block(KindRef::Defined(_)));
    digits && !number.starts_with('0') && (defined || word == name_word(doc, r))
}

/// A value as the text has it.
#[derive(Clone, Default)]
struct Shown {
    text: String,
    /// One span per token of the canonical form.
    tokens: Vec<ByteSpan>,
    /// The words that name records. A qualified path is one token and has several.
    refs: Vec<(ByteSpan, RecordId)>,
}

impl Shown {
    /// Text that is one token to the map.
    fn plain(text: &str) -> Shown {
        Shown {
            tokens: vec![ByteSpan::new(0, text.len())],
            text: text.into(),
            refs: Vec::new(),
        }
    }

    /// The words of another production: a class, the arguments of a function. Text that is none of the kind is written as
    /// `invalid("…")`, which is read back as the same text.
    fn words(key: &str, text: &str) -> Shown {
        let lexed = lex_value(text);
        let word = |t: &Tok| matches!(t, Tok::Ident(w) if writable(w));
        let mut tokens = lexed.tokens.iter().map(|t| &t.tok);
        let one = tokens.next().is_some_and(word);
        let rest: Vec<&Tok> = tokens.collect();
        let more = rest
            .chunks(2)
            .all(|p| matches!(p, [Tok::Punct(P::Comma), w] if word(w)));
        let fits = one && more && (rest.is_empty() || key == keys::ARGS);
        if !lexed.problems.is_empty() || !fits {
            return Shown::plain(&quote_lines(text));
        }
        let (text, tokens) = join(&pieces(text), false);
        Shown {
            text,
            tokens,
            refs: Vec::new(),
        }
    }

    /// In parentheses, which are tokens too.
    fn wrapped(mut self) -> Shown {
        self.text = format!("({})", self.text);
        let end = self.text.len();
        let refs = self.refs.iter_mut().map(|(s, _)| s);
        for t in self.tokens.iter_mut().chain(refs) {
            *t = ByteSpan::new(t.start as usize + 1, t.end as usize + 1);
        }
        self.tokens.insert(0, ByteSpan::new(0, 1));
        self.tokens.push(ByteSpan::new(end - 1, end));
        self
    }

    /// Without the brackets round it: `through a, b`.
    fn unwrapped(mut self) -> Shown {
        let end = self.text.len();
        let inner = self.text.get(1..end.saturating_sub(1)).unwrap_or("");
        self.text = inner.to_string();
        let last = self.text.len();
        let refs = self.refs.iter_mut().map(|(s, _)| s);
        for t in self.tokens.iter_mut().chain(refs) {
            let at = |x: u32| (x as usize).saturating_sub(1).min(last);
            *t = ByteSpan::new(at(t.start), at(t.end));
        }
        self
    }
}

/// A statement whose fields are spelled.
#[derive(Default)]
struct Spelled {
    /// The word of its kind, and the definition it names.
    kind: Option<(String, Option<RecordId>)>,
    /// The fields with a place of their own in the grammar.
    own: BTreeMap<Sym, Shown>,
    /// The clauses: their words, the fields they are, and their values.
    clauses: Vec<(Sym, Shown)>,
    /// The fields of the body: the key as the document has it, as it is written, the parameter it names, the value.
    fields: Vec<(Sym, String, Option<RecordId>, Shown)>,
}

impl Spelled {
    fn names(&self) -> impl Iterator<Item = RecordId> + '_ {
        let own = self.own.values();
        let own = own.chain(self.clauses.iter().map(|(_, v)| v));
        let all = own.chain(self.fields.iter().map(|(.., v)| v));
        all.flat_map(|v| v.refs.iter().map(|(_, id)| *id))
    }
}

/// Writes single fields and statements of a document, for the patches of 2.8. A record is written under the name it has: one
/// without a name that something refers to is declared by its id, for a text that is only patched cannot name it.
pub(crate) struct Scribe<'d> {
    doc: &'d Document,
    speller: Speller<'d>,
    named: BTreeSet<RecordId>,
}

impl<'d> Scribe<'d> {
    pub fn new(doc: &'d Document, catalog: &'d Catalog) -> Scribe<'d> {
        let mut named = BTreeSet::new();
        for r in live(doc).iter().filter_map(|id| doc.records.get(id)) {
            for f in r.fields.values().filter_map(|f| f.value.as_ref()) {
                named.extend(pieces(&f.0).iter().filter_map(|p| match p.tok {
                    Tok::Id(id) => Some(id),
                    _ => None,
                }));
            }
        }
        let speller = Speller {
            stored: Checker::new(doc, catalog),
            fresh: Checker::fresh(doc, catalog),
            captured: BTreeSet::new(),
            diags: Vec::new(),
        };
        Scribe {
            doc,
            speller,
            named,
        }
    }

    /// What a declaration has in the place of the name; None where a block needs nothing there.
    pub fn declared(&self, id: RecordId) -> Option<String> {
        let r = self.doc.records.get(&id)?;
        if let Some(name) = &r.name {
            return Some(name.to_string());
        }
        let must = matches!(
            r.kind,
            RecordKind::Let | RecordKind::Param | RecordKind::Define
        );
        (must || self.named.contains(&id)).then(|| spell_id(id))
    }

    /// The text of a field that is set.
    pub fn field(&mut self, id: RecordId, key: &Sym) -> Option<String> {
        let r = self.doc.records.get(&id)?;
        let text = r.fields.get(key)?.value.as_ref()?.0.clone();
        let words = match r.kind {
            RecordKind::Let => &**key == keys::ARGS,
            RecordKind::Define => matches!(&**key, keys::CLASS | keys::HOST),
            RecordKind::For => &**key == keys::VAR,
            _ => false,
        };
        let shown = if words {
            Shown::words(key, &text)
        } else {
            self.speller.value(r, key, &text)
        };
        Some(shown.text)
    }

    /// A key as the body of the record has it.
    pub fn key(&self, id: RecordId, key: &Sym) -> String {
        let kind = self
            .doc
            .records
            .get(&id)
            .and_then(|r| self.speller.fresh.kind_of(r));
        self.speller.key(&kind, key).0
    }

    /// The word a statement begins with, for a block and a `defaults`.
    pub fn kind(&mut self, id: RecordId) -> Option<String> {
        let r = self.doc.records.get(&id)?;
        self.speller.kind(r).map(|(word, _)| word)
    }

    /// The statement of a record with its note and with all that stands in it. `given` has the text of those statements in
    /// it that are written already.
    pub fn statement(&mut self, id: RecordId, given: BTreeMap<RecordId, String>) -> String {
        let Some(r) = self.doc.records.get(&id) else {
            return String::new();
        };
        let mut spelled = BTreeMap::new();
        for id in self.doc.visible_subtree(id) {
            if let Some(r) = self
                .doc
                .records
                .get(&id)
                .filter(|_| !given.contains_key(&id))
            {
                spelled.insert(id, self.speller.statement(r));
            }
        }
        let mut out = Layout {
            names: Names::new(self.doc),
            spelled: &spelled,
            text: String::new(),
            order: Vec::new(),
            parents: Vec::new(),
            above: None,
            statements: Vec::new(),
            fields: Vec::new(),
            name_spans: Vec::new(),
            refs: Vec::new(),
            blanks: Vec::new(),
            named: self.named.clone(),
            given,
        };
        out.list(&[r], 0, false);
        out.space();
        out.text.trim_end_matches('\n').to_string()
    }
}

/// Either production a field can hold.
enum Read {
    Expr(Expr),
    Type(TypeExpr),
}

struct Speller<'d> {
    /// Reads the text as it is stored.
    stored: Checker<'d>,
    /// Reads a text as an import does.
    fresh: Checker<'d>,
    /// The declarations that took a word away from a stored use of a built-in name.
    captured: BTreeSet<RecordId>,
    diags: Vec<Diag>,
}

impl<'d> Speller<'d> {
    fn name(&self, id: RecordId) -> Option<Sym> {
        let r = self.fresh.names.get(id)?;
        if !self.fresh.names.live(id) {
            return None;
        }
        match r.kind {
            RecordKind::For => text_of(r, keys::VAR).filter(|v| writable(v)).map(Sym::from),
            _ => r.name.clone(),
        }
    }

    fn statement(&mut self, r: &Record) -> Spelled {
        let mut out = Spelled {
            kind: self.kind(r),
            ..Spelled::default()
        };
        let kind = self.fresh.kind_of(r);
        let mut own: BTreeMap<Sym, Shown> = BTreeMap::new();
        for (key, f) in &r.fields {
            let Some(value) = &f.value else {
                continue;
            };
            let syntax = match &r.kind {
                RecordKind::Let => &**key == keys::ARGS,
                RecordKind::Define => matches!(&**key, keys::CLASS | keys::HOST),
                RecordKind::For => &**key == keys::VAR,
                _ => false,
            };
            let shown = if syntax {
                Shown::words(key, &value.0)
            } else {
                self.value(r, key, &value.0)
            };
            own.insert(key.clone(), shown);
        }
        // The fields that stand in the body, in the order of the kind's parameters and then of the alphabet.
        let body = |key: &str| match &r.kind {
            RecordKind::Let | RecordKind::For | RecordKind::If | RecordKind::Require => false,
            RecordKind::Else => false,
            RecordKind::Param => !matches!(key, keys::TYPE | keys::DEFAULT),
            RecordKind::Define => !matches!(key, keys::CLASS | keys::HOST),
            _ => true,
        };
        let order: Vec<Sym> = match (&r.kind, &kind) {
            (RecordKind::Param, _) => [
                keys::DOC,
                keys::STEP,
                keys::SOFT,
                keys::CHOICES,
                keys::ANY,
                keys::HANDED,
            ]
            .map(Sym::from)
            .into(),
            (_, Some(k)) => self.fresh.param_names(k),
            _ => Vec::new(),
        };
        let mut fields = Vec::new();
        let keys: Vec<Sym> = own.keys().filter(|k| body(k)).cloned().collect();
        for key in keys {
            let Some(shown) = own.remove(&key) else {
                continue;
            };
            let (written, param) = self.key(&kind, &key);
            let place = order.iter().position(|o| **o == *written);
            fields.push((place.unwrap_or(usize::MAX), key, written, param, shown));
        }
        fields.sort_by(|a, b| (a.0, &a.2).cmp(&(b.0, &b.2)));
        let mut fields: Vec<_> = fields
            .into_iter()
            .map(|(_, key, written, param, shown)| (key, written, param, shown))
            .collect();
        if matches!(r.kind, RecordKind::Block(_) | RecordKind::Group) {
            out.clauses = clauses(&mut fields);
        }
        out.own = own;
        out.fields = fields;
        out
    }

    /// The word a statement begins with.
    fn kind(&mut self, r: &Record) -> Option<(String, Option<RecordId>)> {
        let kind = match &r.kind {
            RecordKind::Block(k) | RecordKind::Defaults(k) => k,
            RecordKind::Group => return Some(("group".into(), None)),
            _ => return None,
        };
        match kind {
            KindRef::Builtin(word) => {
                self.captured
                    .extend(self.fresh.names.definition(r.parent, word));
                Some((word.to_string(), None))
            }
            KindRef::Defined(id) => {
                let name = self.name(*id).filter(|n| {
                    writable_kind(n) && self.fresh.names.definition(r.parent, n) == Some(*id)
                });
                if name.is_none() {
                    let at = Loc {
                        record: r.id,
                        field: None,
                        tokens: None,
                    };
                    self.opaque(*id, at);
                }
                let word = name.map_or_else(|| spell_id(*id), |n| n.to_string());
                Some((word, Some(*id)))
            }
        }
    }

    /// A key as it is written, and the parameter it names.
    fn key(&self, kind: &Option<KindRef>, key: &Sym) -> (String, Option<RecordId>) {
        let Some(id) = read_id(key) else {
            return (key.to_string(), None);
        };
        let name = self.name(id).filter(|n| match kind {
            Some(KindRef::Defined(def)) => self.fresh.defined_param(*def, n) == Some(id),
            _ => false,
        });
        let written = name.map_or_else(|| key.to_string(), |n| n.to_string());
        (written, Some(id))
    }

    fn read(&self, text: &str, types: bool) -> Option<Read> {
        if types {
            let (source, problems) = parse_type(text);
            let bad = !problems.is_empty() || matches!(source.ty, TypeExpr::Invalid(_));
            return (!bad).then_some(Read::Type(source.ty));
        }
        let (e, problems) = parse_expr(text);
        let bad = !problems.is_empty() || matches!(e.node, Node::Invalid(_));
        (!bad).then_some(Read::Expr(e))
    }

    /// The records that the tokens of a text name, by the rules that `with` reads by.
    fn refs(
        &self,
        with: &Checker<'d>,
        r: &Record,
        key: &str,
        read: &Read,
        pieces: &[Piece],
    ) -> BTreeMap<usize, RecordId> {
        let mut cx = with.cx(r.id, key, false);
        let refs = match read {
            Read::Expr(e) => ref_tokens(&with.res_field(&mut cx, e), pieces),
            Read::Type(t) => type_refs(&with.res_type(&mut cx, t), pieces),
        };
        refs.into_iter().map(|(i, id, _)| (i, id)).collect()
    }

    /// The text of a field with names for ids.
    fn value(&mut self, r: &Record, key: &Sym, text: &str) -> Shown {
        let types = r.kind == RecordKind::Param && &**key == keys::TYPE;
        let Some(read) = self.read(text, types) else {
            return Shown::plain(&quote_lines(text));
        };
        let pieces = pieces(text);
        let meant = self.refs(&self.stored, r, key, &read, &pieces);
        let ids: Vec<(usize, RecordId)> = pieces
            .iter()
            .enumerate()
            .filter_map(|(i, p)| match p.tok {
                Tok::Id(id) => Some((i, id)),
                _ => None,
            })
            .collect();
        let mut with: BTreeMap<usize, String> = ids
            .iter()
            .map(|(i, id)| {
                let name = self.name(*id);
                (*i, name.map_or_else(|| spell_id(*id), |n| n.to_string()))
            })
            .collect();
        let mut bad: BTreeSet<usize> = BTreeSet::new();
        // A name that is not read back changes, and with it perhaps what the places next to it take for a word.
        for _ in 0..4 {
            let (written, _) = respell(&pieces, &with, types);
            let found = self
                .read(&written, types)
                .map(|read| self.refs(&self.fresh, r, key, &read, &pieces));
            let before = bad.len();
            for (i, id) in &ids {
                let same = found.as_ref().is_some_and(|f| f.get(i) == Some(id));
                if !same && with.get(i).is_some_and(|t| !t.starts_with('@')) {
                    bad.insert(*i);
                    with.insert(*i, spell_id(*id));
                }
            }
            if bad.len() > before {
                continue;
            }
            for (i, id) in found.iter().flatten() {
                if !meant.contains_key(i) {
                    self.captured.insert(*id);
                }
            }
            break;
        }
        let mut chains: BTreeMap<usize, Vec<RecordId>> = BTreeMap::new();
        for i in &bad {
            let Some(id) = ids.iter().find(|(j, _)| j == i).map(|(_, id)| *id) else {
                continue;
            };
            if let Some((path, chain)) = self.qualified(r, key, types, &pieces, &with, *i, id) {
                with.insert(*i, path);
                chains.insert(*i, chain);
            }
        }
        for (i, id) in &ids {
            if with.get(i).is_some_and(|t| t.starts_with('@')) {
                let n = u32::try_from(*i).unwrap_or(u32::MAX);
                let at = Loc {
                    record: r.id,
                    field: Some(key.clone()),
                    tokens: Some((n, n.saturating_add(1))),
                };
                self.opaque(*id, at);
            }
        }
        let (text, tokens) = respell(&pieces, &with, types);
        let mut refs = Vec::new();
        for (i, id) in meant {
            let Some(whole) = tokens.get(i) else {
                continue;
            };
            let Some(chain) = chains.get(&i) else {
                refs.push((*whole, id));
                continue;
            };
            let mut at = whole.start as usize;
            for (word, id) in whole.of(&text).split('.').zip(chain) {
                refs.push((ByteSpan::new(at, at + word.len()), *id));
                at += word.len() + 1;
            }
        }
        Shown { text, tokens, refs }
    }

    /// `g.w`, for a block of a group whose own name means something else here (2.4), and the records it names. The text
    /// is read back as the id of `w` alone.
    #[allow(clippy::too_many_arguments)]
    fn qualified(
        &self,
        r: &Record,
        key: &str,
        types: bool,
        pieces: &[Piece],
        with: &BTreeMap<usize, String>,
        i: usize,
        id: RecordId,
    ) -> Option<(String, Vec<RecordId>)> {
        let previous = i.checked_sub(1).and_then(|j| pieces.get(j));
        if previous.is_some_and(|p| p.tok == Tok::Punct(P::Dot)) {
            return None;
        }
        let names = &self.fresh.names;
        let mut path = self.name(id)?.to_string();
        let mut chain = vec![id];
        let mut at = id;
        loop {
            let group = names.body_of(names.get(at)?.parent)?;
            if names.get(group)?.kind != RecordKind::Group {
                return None;
            }
            let word = self.name(group)?;
            if names.member(group, &self.name(at)?) != Some(at) {
                return None;
            }
            path = format!("{word}.{path}");
            chain.insert(0, group);
            let mut new = with.clone();
            new.insert(i, path.clone());
            let written = respell(pieces, &new, types).0;
            if let Some(read) = self.read(&written, types) {
                let all = crate::lang::expr::text::pieces(&written);
                let found = self.refs(&self.fresh, r, key, &read, &all);
                // The tokens of the path follow each other with a dot between them.
                let same = chain
                    .iter()
                    .enumerate()
                    .all(|(n, id)| found.get(&(self.shift(pieces, &new, i) + 2 * n)) == Some(id));
                if same {
                    return Some((path, chain));
                }
            }
            at = group;
        }
    }

    /// Where the `i`-th token begins when some before it are written as several.
    fn shift(&self, pieces: &[Piece], with: &BTreeMap<usize, String>, i: usize) -> usize {
        let longer = |(j, _): (usize, &Piece)| {
            let text = with.get(&j)?;
            Some(2 * text.matches('.').count())
        };
        let before = pieces.iter().enumerate().take(i).filter_map(longer);
        i + before.sum::<usize>()
    }

    /// `W-REF-OPAQUE`, with a rename as the fix.
    fn opaque(&mut self, id: RecordId, at: Loc) {
        // A target that is deleted or was never there has its own diagnostic, E-REF-DANGLING.
        if !self.fresh.names.live(id) {
            return;
        }
        let r = self.fresh.names.get(id);
        let name = r.and_then(|r| r.name.clone());
        let what = name.as_ref().map_or_else(
            || "this record has no name that can be written".to_string(),
            |n| format!("the name `{n}` means something else here"),
        );
        let word = name.unwrap_or_else(|| "item".into());
        let taken: BTreeSet<Sym> = {
            let records = self.fresh.names.doc.records.values();
            records.filter_map(|r| r.name.clone()).collect()
        };
        let new = (2..)
            .map(|n: u32| Sym::from(format!("{word}_{n}")))
            .find(|n| !taken.contains(n));
        let mut d = diag(
            codes::W_REF_OPAQUE,
            format!("this reference is written as an id: {what}"),
        );
        d.at = Some(at);
        let rename = matches!(r.map(|r| &r.kind), Some(k) if *k != RecordKind::For);
        d.fixes.extend(new.filter(|_| rename).map(|n| Fix {
            title: format!("rename it to `{n}`"),
            ops: vec![Op::SetName { id, name: Some(n) }],
        }));
        self.diags.push(d);
    }
}

type Fields = Vec<(Sym, String, Option<RecordId>, Shown)>;

/// Takes the fields that can be written as clauses, in the order of the clauses.
fn clauses(fields: &mut Fields) -> Vec<(Sym, Shown)> {
    let mut out: Vec<(Sym, Shown)> = Vec::new();
    // The clauses so far. Each is read behind those before it: in `on 2 in b` the `in` could be taken for inches.
    let mut line = String::new();
    let of = |fields: &Fields, word: &str| fields.iter().position(|(k, ..)| &**k == word);
    for rel in CLAUSES {
        let word = relation_word(*rel);
        let Some(i) = of(fields, word) else {
            continue;
        };
        let Some(mut shown) = fields.get(i).map(|f| f.3.clone()) else {
            continue;
        };
        if *rel == RelWord::Through && lists(&shown.text) {
            shown = shown.unwrapped();
        }
        // `from` and `to` are one clause.
        let fits = match rel {
            RelWord::From => {
                let to = of(fields, "to").and_then(|j| fields.get(j));
                let next = |t: &Shown| format!("{line} from {} to {}", shown.text, t.text);
                to.is_some_and(|t| reads(&next(&t.3), out.len() + 2))
            }
            RelWord::To => out.last().is_some_and(|(w, _)| &**w == "from"),
            _ => reads(&format!("{line} {word} {}", shown.text), out.len() + 1),
        };
        if fits {
            fields.remove(i);
            line = format!("{line} {word} {}", shown.text);
            out.push((word.into(), shown));
        }
    }
    out
}

/// A list of two or more.
pub(crate) fn lists(text: &str) -> bool {
    let e = parse_expr(text).0;
    // Not one in parentheses.
    text.starts_with('[') && matches!(e.node, Node::List(v) if v.len() > 1)
}

/// The text is read as that many clauses, and not as something else: a word in it may begin a clause of its own, and a
/// `{` the body.
pub(crate) fn reads(clauses: &str, count: usize) -> bool {
    let (ast, _, problems) = parse(&format!("x y {clauses}"));
    let mut items = ast.body.items();
    let one = matches!(
        items.next().map(|i| &i.stmt),
        Some(Stmt::Block { clauses, body: None, .. }) if clauses.len() == count
    );
    one && problems.is_empty() && items.next().is_none()
}

/// A value that stands before a body, in parentheses when it would take the body for a record.
fn before_body(statement: &str, value: &Shown) -> Shown {
    if fits_before_body(statement, &value.text) {
        value.clone()
    } else {
        value.clone().wrapped()
    }
}

/// The value ends where the body behind it begins.
pub(crate) fn fits_before_body(statement: &str, value: &str) -> bool {
    let (ast, _, problems) = parse(&format!("{statement} {value} {{\n}}"));
    problems.is_empty() && ast.body.entries.len() == 1
}

/// The nodes of a body in the order of their places, each with the node it stands in. An `else` has no statement.
fn statements<'a>(
    body: &'a Body,
    parent: Option<usize>,
    out: &mut Vec<(Option<usize>, Option<&'a Stmt>)>,
) {
    for item in body.items() {
        let at = out.len();
        out.push((parent, Some(&item.stmt)));
        let other = match &item.stmt {
            Stmt::If { otherwise, .. } => otherwise.as_deref(),
            _ => None,
        };
        let own = item.stmt.bodies().len() - usize::from(other.is_some());
        for body in item.stmt.bodies().into_iter().take(own) {
            statements(body, Some(at), out);
        }
        if let Some(e) = other {
            let arm = out.len();
            out.push((Some(at), None));
            statements(&e.body, Some(arm), out);
        }
    }
}

/// The statement declares a record of that kind and name.
fn is_statement_of(r: &Record, stmt: Option<&Stmt>) -> bool {
    let Some(stmt) = stmt else {
        return r.kind == RecordKind::Else;
    };
    let named = match (stmt.name(), &r.name) {
        (Some(word), Some(name)) => word.id.is_none() && word.text == *name,
        (Some(word), None) => word.id == Some(r.id),
        (None, name) => {
            name.is_none() || !matches!(r.kind, RecordKind::Block(_) | RecordKind::Group)
        }
    };
    let word = |kind: &KindRef, word: &Name| match kind {
        KindRef::Builtin(k) => word.id.is_none() && *k == word.text,
        KindRef::Defined(_) => true,
    };
    let kind = match (&r.kind, stmt) {
        (RecordKind::Let, Stmt::Let { .. })
        | (RecordKind::Param, Stmt::Param { .. })
        | (RecordKind::Define, Stmt::Define { .. })
        | (RecordKind::For, Stmt::For { .. })
        | (RecordKind::If, Stmt::If { .. })
        | (RecordKind::Require, Stmt::Require { .. }) => true,
        (RecordKind::Group, Stmt::Block { kind, .. }) => &*kind.text == "group",
        (RecordKind::Block(k), Stmt::Block { kind, .. }) => &*kind.text != "group" && word(k, kind),
        (RecordKind::Defaults(k), Stmt::Defaults { kind, .. }) => word(k, kind),
        (RecordKind::Section(k), Stmt::Section { word, .. }) => k == word,
        _ => false,
    };
    named && kind
}

/// Lays the statements out.
struct Layout<'d, 's> {
    names: Names<'d>,
    spelled: &'s BTreeMap<RecordId, Spelled>,
    text: String,
    /// The records of the nodes of the text, and the node each stands in.
    order: Vec<RecordId>,
    parents: Vec<Option<usize>>,
    /// The node whose body is being written.
    above: Option<usize>,
    statements: Vec<(RecordId, ByteSpan)>,
    fields: Vec<((RecordId, Sym), ByteSpan, Vec<ByteSpan>)>,
    name_spans: Vec<(RecordId, ByteSpan)>,
    refs: Vec<(RecordId, ByteSpan)>,
    /// Where an empty line goes in. They are put in at the end.
    blanks: Vec<usize>,
    /// The records that a reference names.
    named: BTreeSet<RecordId>,
    /// Statements whose text is known: they are written as they are, without what the map keeps of them.
    given: BTreeMap<RecordId, String>,
}

impl<'d> Layout<'d, '_> {
    fn indent(&mut self, depth: usize) {
        self.text.extend(std::iter::repeat_n("  ", depth));
    }

    /// The statements below a record. `inside` when something stands above them in the same braces.
    fn body(&mut self, of: Option<RecordId>, depth: usize, inside: bool) {
        if depth > MAX_DEPTH {
            return;
        }
        let items: Vec<&Record> = self
            .names
            .children(of)
            .filter(|r| r.kind != RecordKind::Else)
            .collect();
        self.list(&items, depth, inside);
    }

    fn list(&mut self, items: &[&'d Record], depth: usize, inside: bool) {
        // An empty line stands round what takes several lines, and above what has a note.
        let mut apart = inside;
        let mut first = !inside;
        for r in items {
            let from = self.text.len();
            let given = self.given.remove(&r.id);
            if given.is_none() {
                self.note(r, depth);
            }
            let own = self.text.len();
            match given {
                Some(text) => {
                    for line in text.split('\n') {
                        if !line.trim().is_empty() {
                            self.indent(depth);
                        }
                        self.text.push_str(line);
                        self.text.push('\n');
                    }
                }
                None => self.item(r, depth),
            }
            let long = self.text.get(own..).unwrap_or("").trim_end().contains('\n');
            let below = !first && (long || apart || r.note.is_some());
            // The header stands apart.
            if below || (first && from > 0 && depth == 0) {
                self.blanks.push(from);
            }
            apart = long;
            first = false;
        }
    }

    fn note(&mut self, r: &Record, depth: usize) {
        for line in r.note.iter().flat_map(|n| n.split('\n')) {
            self.indent(depth);
            self.text.push_str("//");
            let line = line.trim_end();
            if !line.is_empty() {
                self.text.push(' ');
                // A carriage return would end the line for some readers.
                self.text.push_str(&line.replace('\r', " "));
            }
            self.text.push('\n');
        }
    }

    /// A value, and what the map keeps of it. `from` is where the field begins.
    fn value(&mut self, r: RecordId, key: &str, from: usize, v: &Shown) {
        let at = self.text.len();
        self.text.push_str(&v.text);
        let moved = |s: &ByteSpan| ByteSpan::new(at + s.start as usize, at + s.end as usize);
        let tokens: Vec<ByteSpan> = v.tokens.iter().map(moved).collect();
        self.refs
            .extend(v.refs.iter().map(|(s, id)| (*id, moved(s))));
        let whole = ByteSpan::new(from, self.text.len());
        self.fields.push(((r, key.into()), whole, tokens));
    }

    /// The name of a declaration, or its id.
    fn declare(&mut self, r: &Record) {
        let from = self.text.len();
        let name = r.name.clone();
        let text = name.map_or_else(|| spell_id(r.id), |n| n.to_string());
        self.text.push_str(&text);
        self.name_spans
            .push((r.id, ByteSpan::new(from, self.text.len())));
    }

    /// Begins the node of a record. What follows stands in it, until `above` is what is returned here again.
    fn enter(&mut self, id: RecordId) -> Option<usize> {
        self.order.push(id);
        self.parents.push(self.above);
        self.above.replace(self.order.len() - 1)
    }

    fn item(&mut self, r: &'d Record, depth: usize) {
        let outer = self.enter(r.id);
        self.indent(depth);
        let noted = r.note.as_ref().map_or(0, |n| {
            let lines = n.split('\n').map(|l| match l.trim_end().len() {
                0 => 3 + 2 * depth,
                n => 4 + n + 2 * depth,
            });
            lines.sum()
        });
        let from = self.text.len();
        self.statement(r, depth, from.saturating_sub(noted));
        self.above = outer;
        self.text.push('\n');
    }

    fn statement(&mut self, r: &'d Record, depth: usize, from: usize) {
        let spelled = self.spelled;
        let Some(s) = spelled.get(&r.id) else {
            return;
        };
        let missing = Shown::plain("invalid(\"\")");
        let own = |key: &str| s.own.get(key).unwrap_or(&missing).clone();
        match &r.kind {
            RecordKind::Let => {
                self.text.push_str("let ");
                self.declare(r);
                if let Some(args) = s.own.get(keys::ARGS) {
                    self.text.push('(');
                    let at = self.text.len();
                    self.value(r.id, keys::ARGS, at, args);
                    self.text.push(')');
                }
                self.text.push_str(" = ");
                let at = self.text.len();
                self.value(r.id, keys::VALUE, at, &own(keys::VALUE));
            }
            RecordKind::Param => {
                self.text.push_str("param ");
                self.declare(r);
                self.text.push_str(": ");
                let at = self.text.len();
                self.value(r.id, keys::TYPE, at, &own(keys::TYPE));
                if let Some(v) = s.own.get(keys::DEFAULT) {
                    self.text.push_str(" = ");
                    let at = self.text.len();
                    let v = before_body("param p: Length =", v);
                    self.value(r.id, keys::DEFAULT, at, &v);
                }
                self.braces(r, s, depth, false);
            }
            RecordKind::Define => {
                self.text.push_str("define ");
                self.declare(r);
                for (word, key) in [(" in ", keys::HOST), (" as ", keys::CLASS)] {
                    if let Some(v) = s.own.get(key) {
                        self.text.push_str(word);
                        let at = self.text.len() + 1 - word.len();
                        self.value(r.id, key, at, v);
                    }
                }
                self.braces(r, s, depth, true);
            }
            RecordKind::For => {
                self.text.push_str("for ");
                let at = self.text.len();
                self.value(r.id, keys::VAR, at, &own(keys::VAR));
                self.text.push_str(" in ");
                let at = self.text.len();
                let v = before_body("for i in", &own(keys::IN));
                self.value(r.id, keys::IN, at, &v);
                self.braces(r, s, depth, true);
            }
            RecordKind::If => {
                self.text.push_str("if ");
                let at = self.text.len();
                let v = before_body("if", &own(keys::COND));
                self.value(r.id, keys::COND, at, &v);
                self.braces(r, s, depth, true);
                self.other(r, depth);
            }
            RecordKind::Require => {
                self.text.push_str("require ");
                let at = self.text.len();
                self.value(r.id, keys::COND, at, &own(keys::COND));
                if let Some(v) = s.own.get(keys::MESSAGE) {
                    self.text.push_str(", ");
                    let at = self.text.len();
                    self.value(r.id, keys::MESSAGE, at, v);
                }
            }
            RecordKind::Defaults(_) => {
                self.text.push_str("defaults ");
                self.kind(s);
                self.braces(r, s, depth, true);
            }
            RecordKind::Section(word) => {
                self.text.push_str(word);
                if r.name.is_some() || self.named.contains(&r.id) {
                    self.text.push(' ');
                    self.declare(r);
                }
                self.braces(r, s, depth, true);
            }
            RecordKind::Block(_) | RecordKind::Group => {
                self.kind(s);
                if r.name.is_some() || self.named.contains(&r.id) {
                    self.text.push(' ');
                    self.declare(r);
                }
                for (word, v) in &s.clauses {
                    self.text.push(' ');
                    let at = self.text.len();
                    self.text.push_str(word);
                    self.text.push(' ');
                    self.value(r.id, word, at, v);
                }
                // In the body of a block `wall w` would be a field that lacks its colon.
                let above = r.parent.and_then(|p| self.names.get(p));
                let inner = above.is_some_and(|p| matches!(p.kind, RecordKind::Block(_)));
                self.braces(r, s, depth, inner || r.kind == RecordKind::Group);
            }
            RecordKind::Else => {}
        }
        self.statements
            .push((r.id, ByteSpan::new(from, self.text.len())));
    }

    fn kind(&mut self, s: &Spelled) {
        let Some((word, def)) = &s.kind else {
            return;
        };
        let from = self.text.len();
        self.text.push_str(word);
        if let Some(def) = def {
            self.refs.push((*def, ByteSpan::new(from, self.text.len())));
        }
    }

    /// `else { … }` and `else if … { … }`. Several `else` records of one `if` read as one arm (2.6).
    fn other(&mut self, r: &'d Record, depth: usize) {
        let names = Names::new(self.names.doc);
        let arms: Vec<&'d Record> = names
            .children(Some(r.id))
            .filter(|c| c.kind == RecordKind::Else)
            .collect();
        let Some(first) = arms.first() else {
            return;
        };
        let outer = self.enter(first.id);
        let items: Vec<&'d Record> = arms
            .iter()
            .flat_map(|a| names.children(Some(a.id)))
            .filter(|c| c.kind != RecordKind::Else)
            .collect();
        let noted: Vec<&&Record> = arms.iter().filter(|a| a.note.is_some()).collect();
        let mut from = self.text.len() + 1;
        if noted.is_empty() {
            self.text.push(' ');
        } else {
            self.text.push('\n');
            from += 2 * depth;
            for a in noted {
                self.note(a, depth);
            }
            self.indent(depth);
        }
        self.text.push_str("else ");
        match items.as_slice() {
            [only]
                if only.kind == RecordKind::If
                    && only.note.is_none()
                    && depth < MAX_DEPTH
                    && !self.given.contains_key(&only.id) =>
            {
                self.enter(only.id);
                let at = self.text.len();
                self.statement(only, depth, at);
            }
            _ => {
                self.text.push('{');
                if !items.is_empty() && depth < MAX_DEPTH {
                    self.text.push('\n');
                    self.list(&items, depth + 1, false);
                    self.indent(depth);
                }
                self.text.push('}');
            }
        }
        self.above = outer;
        self.statements
            .push((first.id, ByteSpan::new(from, self.text.len())));
    }

    /// The body: on the line of its statement when it holds only fields and fits there.
    fn braces(&mut self, r: &'d Record, s: &Spelled, depth: usize, always: bool) {
        let nested = self
            .names
            .children(Some(r.id))
            .any(|c| c.kind != RecordKind::Else);
        if s.fields.is_empty() && !nested {
            if always {
                self.text.push_str(" {}");
            }
            return;
        }
        let start = self.text.rfind('\n').map_or(0, |i| i + 1);
        let used = self.text.get(start..).unwrap_or("").chars().count();
        let long: usize = s
            .fields
            .iter()
            .map(|(_, k, _, v)| k.chars().count() + v.text.chars().count() + 4)
            .sum();
        let line = !nested && used + long + 3 <= WIDTH;
        self.text.push_str(" {");
        self.text.push_str(if line { " " } else { "\n" });
        for (i, (key, written, param, v)) in s.fields.iter().enumerate() {
            if line && i > 0 {
                self.text.push_str(", ");
            }
            if !line {
                self.indent(depth + 1);
            }
            let from = self.text.len();
            self.text.push_str(written);
            if let Some(id) = param {
                self.refs.push((*id, ByteSpan::new(from, self.text.len())));
            }
            self.text.push_str(": ");
            self.value(r.id, key, from, v);
            if !line {
                self.text.push('\n');
            }
        }
        if nested {
            self.body(Some(r.id), depth + 1, !s.fields.is_empty());
        }
        if line {
            self.text.push(' ');
        } else {
            self.indent(depth);
        }
        self.text.push('}');
    }

    /// The records whose statements are not read back as what they are, the first of each body. "The printer proves its own
    /// output" (2.4): a text whose nodes were not its records could not be imported again.
    fn misread(&self) -> BTreeSet<RecordId> {
        let (ast, _, _) = parse(&self.text);
        let mut found = Vec::new();
        statements(&ast.body, None, &mut found);
        let below = |parents: &mut dyn Iterator<Item = Option<usize>>| {
            let mut lists: BTreeMap<Option<usize>, Vec<usize>> = BTreeMap::new();
            for (i, parent) in parents.enumerate() {
                lists.entry(parent).or_default().push(i);
            }
            lists
        };
        let written = below(&mut self.parents.iter().copied());
        let read = below(&mut found.iter().map(|(parent, _)| *parent));
        let mut out = BTreeSet::new();
        let mut open: Vec<(Option<usize>, Option<usize>)> = vec![(None, None)];
        while let Some((a, b)) = open.pop() {
            let mut there = read.get(&b).into_iter().flatten();
            for i in written.get(&a).into_iter().flatten() {
                let Some(id) = self.order.get(*i) else {
                    continue;
                };
                let next = there.next();
                let stmt = next.and_then(|j| found.get(*j)).map(|(_, stmt)| *stmt);
                let same = self
                    .names
                    .get(*id)
                    .zip(stmt)
                    .is_some_and(|(r, s)| is_statement_of(r, s));
                if !same {
                    out.insert(*id);
                    break;
                }
                open.push((Some(*i), next.copied()));
            }
        }
        out
    }

    /// Puts the empty lines in.
    fn space(&mut self) {
        self.blanks.sort_unstable();
        let mut text = String::with_capacity(self.text.len() + self.blanks.len());
        let mut at = 0;
        for b in &self.blanks {
            text.push_str(self.text.get(at..*b).unwrap_or(""));
            text.push('\n');
            at = *b;
        }
        text.push_str(self.text.get(at..).unwrap_or(""));
        let blanks = &self.blanks;
        let mv = |s: &mut ByteSpan| {
            let at = |x: u32, end: bool| {
                let x = x as usize;
                x + blanks.partition_point(|b| if end { *b < x } else { *b <= x })
            };
            *s = ByteSpan::new(at(s.start, false), at(s.end, s.end > s.start));
        };
        for (_, s, tokens) in &mut self.fields {
            mv(s);
            tokens.iter_mut().for_each(mv);
        }
        self.statements.iter_mut().for_each(|(_, s)| mv(s));
        self.name_spans.iter_mut().for_each(|(_, s)| mv(s));
        self.refs.iter_mut().for_each(|(_, s)| mv(s));
        self.text = text;
    }

    fn map(&self, path: &str) -> SourceMap {
        let lines = Lines::new(&self.text);
        let file: Sym = path.into();
        let span = |s: &ByteSpan| Span {
            file: file.clone(),
            ..lines.span(*s)
        };
        let mut out = SourceMap::default();
        out.statements
            .insert(RecordId::NIL, span(&ByteSpan::new(0, self.text.len())));
        for (id, s) in &self.statements {
            out.statements.insert(*id, span(s));
        }
        for (key, s, tokens) in &self.fields {
            out.ends
                .extend(tokens.iter().filter_map(|t| lines.odd_end(*t)));
            let tokens = tokens.iter().map(span).collect();
            out.fields.insert(key.clone(), (span(s), tokens));
        }
        for (id, s) in &self.name_spans {
            out.names.insert(*id, span(s));
        }
        for (id, s) in &self.refs {
            out.refs.entry(*id).or_default().push(span(s));
        }
        for v in out.refs.values_mut() {
            v.sort_by_key(|s| (s.start, s.end));
            v.dedup();
        }
        out
    }
}
