//! Work package: foundation. Lexical scopes (3.1 rules 1, 5 and 6): which record a name means at a place in the document.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::doc::{keys, Document, Record, RecordKind};
use crate::ids::{RecordId, Sym};
use crate::lang::expr::funcs;
use crate::lang::expr::parse::{relation, statement_word, RESERVED};

/// The constants of the language (4.3, 8.5).
pub(crate) const CONSTANTS: &[&str] = &["center", "all"];

/// The built-in materials of 8.1. They are catalogue names, and a `material` block of the same name comes first.
pub(crate) const MATERIALS: &[&str] = &[
    "concrete", "stone", "brick", "timber", "steel", "glass", "stucco", "plaster", "slate",
    "shingle", "metal", "earth", "grass", "water",
];

/// A name of the language that needs no declaration, other than a function.
pub(crate) fn constant(name: &str) -> bool {
    CONSTANTS.contains(&name) || MATERIALS.contains(&name)
}

/// The names declared in one scope, each with its records in document order.
type Table = BTreeMap<Sym, Vec<RecordId>>;

/// The scopes of a document. A scope has the id of the record that opens it; None is the file.
pub(crate) struct Names<'d> {
    pub doc: &'d Document,
    tables: RefCell<BTreeMap<Option<RecordId>, Rc<Table>>>,
}

/// The kinds of record that open a body scope; the file does too.
fn opens_body(kind: &RecordKind) -> bool {
    matches!(
        kind,
        RecordKind::Group | RecordKind::Define | RecordKind::Section(_)
    )
}

/// The kinds of record that open a control scope. The `then` arm of an `if` is the scope of the `If` record.
fn opens_control(kind: &RecordKind) -> bool {
    matches!(kind, RecordKind::For | RecordKind::If | RecordKind::Else)
}

impl<'d> Names<'d> {
    pub fn new(doc: &'d Document) -> Names<'d> {
        Names {
            doc,
            tables: RefCell::default(),
        }
    }

    pub fn get(&self, id: RecordId) -> Option<&'d Record> {
        self.doc.records.get(&id)
    }

    /// The live children of a record, or of the file, in order.
    pub fn children(&self, of: Option<RecordId>) -> impl Iterator<Item = &'d Record> + 'd {
        let doc = self.doc;
        let ids = doc.order.get(&of).map_or(&[][..], Vec::as_slice);
        ids.iter()
            .filter_map(move |id| doc.records.get(id))
            .filter(|r| !r.deleted)
    }

    /// The record and what stands round it, inmost first.
    pub fn outward(&self, from: Option<RecordId>) -> impl Iterator<Item = &'d Record> + 'd {
        let doc = self.doc;
        let start = from.and_then(|id| doc.records.get(&id));
        // A document that was not made by `apply` could hold a ring.
        std::iter::successors(start, move |r| r.parent.and_then(|p| doc.records.get(&p)))
            .take(doc.records.len())
    }

    /// "A record is live when its own flag and every ancestor's flag are clear" (10.2).
    pub fn live(&self, id: RecordId) -> bool {
        self.get(id).is_some() && self.outward(Some(id)).all(|r| !r.deleted)
    }

    /// The scope in which the fields of a record are read: that of the statement. The fields of a section stand in the
    /// body it opens; a group is placed, and sized, by what stands round it.
    pub fn scope_of(&self, record: RecordId) -> Option<RecordId> {
        let r = self.get(record)?;
        match r.kind {
            RecordKind::Section(_) => Some(record),
            _ => r.parent,
        }
    }

    /// The scopes from one outward. Blocks are no scopes, and the `then` arm is not round the `else` arm.
    pub fn scopes(&self, from: Option<RecordId>) -> Vec<Option<RecordId>> {
        let mut out = Vec::new();
        let mut from_else = false;
        for r in self.outward(from) {
            let skip = from_else && r.kind == RecordKind::If;
            from_else = r.kind == RecordKind::Else;
            if !skip && (opens_body(&r.kind) || opens_control(&r.kind)) {
                out.push(Some(r.id));
            }
        }
        out.push(None);
        out
    }

    /// The nearest body scope at or round a place.
    pub fn body_of(&self, from: Option<RecordId>) -> Option<RecordId> {
        self.outward(from)
            .find(|r| opens_body(&r.kind))
            .map(|r| r.id)
    }

    /// The names of one scope.
    pub fn table(&self, scope: Option<RecordId>) -> Rc<Table> {
        if let Some(t) = self.tables.borrow().get(&scope) {
            return t.clone();
        }
        let mut table = Table::new();
        let control = scope
            .and_then(|id| self.get(id))
            .filter(|r| opens_control(&r.kind));
        if let Some(r) = control.filter(|r| r.kind == RecordKind::For) {
            if let Some(var) = text_of(r, keys::VAR) {
                table.entry(var.into()).or_default().push(r.id);
            }
        }
        for r in self.children(scope) {
            let own = matches!(r.kind, RecordKind::Let | RecordKind::Param);
            if let Some(name) = r.name.as_ref().filter(|_| own) {
                table.entry(name.clone()).or_default().push(r.id);
            }
            if control.is_none() {
                self.blocks(r, &mut table, 0);
            }
        }
        let table = Rc::new(table);
        self.tables.borrow_mut().insert(scope, table.clone());
        table
    }

    /// The names a statement gives to the body scope it stands in: its own, and those of the blocks under a `for` or an
    /// `if`.
    fn blocks(&self, r: &'d Record, table: &mut Table, depth: u32) {
        let block = matches!(
            r.kind,
            RecordKind::Block(_) | RecordKind::Group | RecordKind::Define
        );
        if let Some(name) = r.name.as_ref().filter(|_| block) {
            table.entry(name.clone()).or_default().push(r.id);
        }
        // A statement in the body of a block is a mistake (E-NEST) that keeps its name.
        if !opens_body(&r.kind) && depth < 256 {
            self.children(Some(r.id))
                .for_each(|c| self.blocks(c, table, depth + 1));
        }
    }

    /// The first record of that name that `fits`, from a scope outward.
    pub fn find(
        &self,
        from: Option<RecordId>,
        name: &str,
        fits: impl Fn(&Record) -> bool,
    ) -> Option<RecordId> {
        self.scopes(from).into_iter().find_map(|scope| {
            let table = self.table(scope);
            let ids = table.get(name)?.iter();
            ids.copied().find(|id| self.get(*id).is_some_and(&fits))
        })
    }

    /// What a bare name means in a scope (rule 1).
    pub fn lookup(&self, from: Option<RecordId>, name: &str) -> Option<RecordId> {
        self.find(from, name, |_| true)
    }

    /// The function a call means: "`f(…)` resolves among the `let` functions in scope and the built-ins only" (rule 5).
    pub fn function(&self, from: Option<RecordId>, name: &str) -> Option<RecordId> {
        self.find(from, name, is_function)
    }

    pub fn definition(&self, from: Option<RecordId>, name: &str) -> Option<RecordId> {
        self.find(from, name, |r| r.kind == RecordKind::Define)
    }

    /// Every name that means something in a scope.
    pub fn visible(&self, from: Option<RecordId>) -> Vec<(Sym, RecordId)> {
        let mut seen = BTreeMap::new();
        for scope in self.scopes(from) {
            for (name, ids) in self.table(scope).iter() {
                if let Some(id) = ids.first() {
                    seen.entry(name.clone()).or_insert(*id);
                }
            }
        }
        seen.into_iter().collect()
    }

    /// A member of a group or a definition by its name: "`g.w` reaches the block named `w` inside the named group or
    /// defined instance `g`" (rule 1). A definition also shows its values and its sections (9.4).
    pub fn member(&self, of: RecordId, name: &str) -> Option<RecordId> {
        let owner = self.get(of)?;
        let values = owner.kind == RecordKind::Define;
        let block = |r: &Record| matches!(r.kind, RecordKind::Block(_) | RecordKind::Group);
        let fits = |r: &Record| {
            block(r) || values && matches!(r.kind, RecordKind::Let | RecordKind::Param)
        };
        let table = self.table(Some(of));
        let ids = table.get(name).map_or(&[][..], Vec::as_slice).iter();
        let found = ids.copied().find(|id| self.get(*id).is_some_and(fits));
        found.or_else(|| {
            let section = |r: &&Record| {
                matches!(r.kind, RecordKind::Section(_)) && r.name.as_deref() == Some(name)
            };
            self.children(Some(of))
                .find(|r| values && section(r))
                .map(|r| r.id)
        })
    }

    /// The names of the members of a group or a definition.
    pub fn members(&self, of: RecordId) -> Vec<(Sym, RecordId)> {
        let table = self.table(Some(of));
        let named = table.keys().cloned();
        let sections = self.children(Some(of));
        let sections = sections.filter(|r| matches!(r.kind, RecordKind::Section(_)));
        let all = named.chain(sections.filter_map(|r| r.name.clone()));
        all.filter_map(|n| Some((n.clone(), self.member(of, &n)?)))
            .collect()
    }

    /// The loops round a record inside its body scope, inmost first.
    pub fn loops(&self, id: RecordId) -> Vec<RecordId> {
        let parent = self.get(id).and_then(|r| r.parent);
        self.outward(parent)
            .take_while(|r| !opens_body(&r.kind))
            .filter(|r| r.kind == RecordKind::For)
            .map(|r| r.id)
            .collect()
    }
}

/// A `let` with arguments.
pub(crate) fn is_function(r: &Record) -> bool {
    r.kind == RecordKind::Let && text_of(r, keys::ARGS).is_some()
}

/// The text of a field that is set.
pub(crate) fn text_of<'r>(r: &'r Record, key: &str) -> Option<&'r str> {
    r.fields.get(key)?.value.as_ref().map(|v| &*v.0)
}

/// The names in the `args` of a function.
pub(crate) fn arguments(r: &Record) -> Vec<Sym> {
    let text = text_of(r, keys::ARGS).unwrap_or("");
    text.split(',').map(|a| a.trim().into()).collect()
}

/// A name of the language that a declaration takes away (rule 5).
pub(crate) fn builtin(name: &str) -> bool {
    funcs::is_function(name) || CONSTANTS.contains(&name)
}

fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    let first = bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_');
    first && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The name can be written where a value or a declaration stands (rule 6).
pub(crate) fn writable(name: &str) -> bool {
    identifier(name) && !RESERVED.contains(&name)
}

/// The name can be written behind the kind of a block, where a relation word begins a clause.
pub(crate) fn writable_block(name: &str) -> bool {
    writable(name) && relation(name).is_none()
}

/// The name can begin a statement as its kind.
pub(crate) fn writable_kind(name: &str) -> bool {
    let section = crate::lang::parser::SECTIONS.contains(&name);
    writable_block(name) && !statement_word(name) && !section && name != "group"
}

/// How many letters must change, or change places with the next, to make one word of another.
pub(crate) fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let at = |row: &[usize], j: usize| row.get(j).copied().unwrap_or(usize::MAX / 2);
    let mut above: Vec<usize> = Vec::new();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut next = vec![i + 1];
        for (j, y) in b.iter().enumerate() {
            let change = at(&row, j) + usize::from(x != y);
            let mut best = change.min(at(&row, j + 1) + 1).min(at(&next, j) + 1);
            let swapped = i > 0 && j > 0 && a.get(i - 1) == Some(y) && b.get(j - 1) == Some(x);
            if swapped {
                best = best.min(at(&above, j - 1) + 1);
            }
            next.push(best);
        }
        above = std::mem::replace(&mut row, next);
    }
    row.last().copied().unwrap_or(0)
}

/// The candidates that a misspelt name most likely meant, best first and at most three.
pub(crate) fn nearest<'a>(name: &str, among: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let lower = name.to_lowercase();
    let limit = (name.chars().count() / 3).max(1);
    let mut found: Vec<(usize, &str)> = among
        .into_iter()
        .filter(|c| *c != name)
        .map(|c| (distance(&lower, &c.to_lowercase()), c))
        .filter(|(d, _)| *d <= limit)
        .collect();
    found.sort();
    found.dedup();
    let names = found.into_iter().take(3);
    names.map(|(_, c)| c.to_string()).collect()
}
