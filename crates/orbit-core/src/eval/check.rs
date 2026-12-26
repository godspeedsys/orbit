//! Work package: foundation. The query `Check(record)` of 3.1: the static checks of the language (`lang/check.rs`), run as
//! a query, so that it runs again only when something it looked at has changed.
//!
//! The checker reads the document where it likes and does not say what it read. What it can look at follows from the
//! source: the records that the fields of the record name, the fields of those that decide a type, and what these name in
//! turn. [`Run::check`] walks that closure first and reads every part of it as an input.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::diag::{codes, Diag, DiagId, Fix, Severity};
use crate::doc::{keys, Op, RecordKind};
use crate::eval::nodes::KindInput;
use crate::eval::run::{out, shared, Out, Run};
use crate::eval::{Eval, Query};
use crate::expr::{Callee, Expr, KindRef, Node};
use crate::ids::{Loc, RecordId, Sym};
use crate::kinds::AnchorClass;
use crate::lang::ast::TypeExpr;
use crate::lang::expr::checker::{diag, Checker, Cx as Scope};
use crate::lang::expr::names::{is_function, text_of};
use crate::lang::expr::parse::parse_expr;
use crate::lang::expr::schema::Expected;
use crate::lang::expr::text::{children, pieces, read_id};
use crate::lang::parse_type;
use crate::types::Type;

/// How many records the types of one may depend on for the shared checker to answer. It gives up on a question that leads
/// through more than 48 others, and on one that leads back to itself, and then keeps an answer that depends on which
/// record was looked at first. A record that could come to that is checked by a checker of its own.
const SHARED_MAX: usize = 40;

/// A check that looks at more records than this reads the whole document, and does not list what it looked at.
const LISTED_MAX: usize = 256;

/// What `Check` finds out about a record besides its mistakes.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub(crate) struct Checked {
    /// the fields that hold expressions, with their names resolved
    pub fields: BTreeMap<Sym, Expr>,
    /// the mistake that keeps a field from being evaluated; under None, the one that keeps the whole record from it
    pub mistakes: BTreeMap<Option<Sym>, u64>,
    /// the fields that place a block by a position in the world, and not by an offset or a face
    pub world: BTreeSet<Sym>,
    /// a `param`: its type and the bounds of its hard range
    pub ty: Option<Type>,
    pub bounds: Option<(Expr, Expr)>,
}

/// The fields of a record other than the checked one that decide the types of what refers to it: its path, for the names
/// of its edges, and what it stands in or on.
const TELLING: &[&str] = &["along", "outline", "profile", "from", "to", "on", "in", "against", "role"];

/// The fields that say where a block is or what shape it has.
const PLACING: &[&str] = &["at", "from", "to", "along", "facing", "outline", "profile", "holes", "shape"];

/// Whether the value of an expression depends on a position in the world: a point, an anchor of a block that is one, the path
/// of another block, or a position on a face that is measured from a point.
fn in_world(checker: &Checker, cx: &mut Scope, e: &Expr, seen: &mut BTreeSet<RecordId>) -> bool {
    match &e.node {
        Node::Ref(path) => {
            let ty = checker.peek(cx, e);
            if matches!(ty, Some(Type::Point | Type::Anchor(AnchorClass::Point | AnchorClass::Edge))) {
                return true;
            }
            let crate::expr::RefRoot::Record(id) = path.root else { return false };
            let value = checker.names.get(id).is_some_and(|r| matches!(r.kind, RecordKind::Let | RecordKind::Param));
            if !value {
                // The outline of another block; one of its faces is named, and not where it is.
                return ty == Some(Type::Path);
            }
            let key = if checker.names.get(id).is_some_and(|r| r.kind == RecordKind::Let) { keys::VALUE } else { keys::DEFAULT };
            // Each value once: one that names itself, or many that name each other, come to an end.
            if seen.len() >= SHARED_MAX || !seen.insert(id) {
                return false;
            }
            let Some(inner) = checker.field_expr(id, key) else { return false };
            in_world(checker, cx, &inner, seen)
        }
        Node::Call { callee: Callee::Builtin(f), .. } if &**f == "world" || &**f == "wing" => true,
        _ => {
            if matches!(checker.peek(cx, e), Some(Type::Point | Type::Anchor(AnchorClass::Point))) {
                return true;
            }
            children(e).into_iter().any(|c| in_world(checker, cx, c, seen))
        }
    }
}

/// The records that a check looks at, and which of them leads to which.
#[derive(Default)]
struct Closure {
    seen: BTreeSet<RecordId>,
    leads: BTreeMap<RecordId, BTreeSet<RecordId>>,
    /// there are more than are listed
    more: bool,
}

impl Run<'_> {
    pub fn check(&self, id: RecordId) -> Eval<Out> {
        let closure = self.closure(id)?;
        let own;
        let checker = if !closure.more && closure.seen.len() <= SHARED_MAX && !closure.has_ring() {
            &self.checker
        } else {
            own = Checker::new(self.doc, self.cat);
            &own
        };
        // Nothing is read of a record that is deleted, so nothing is said of it.
        let Some(r) = self.doc.records.get(&id).filter(|r| !r.deleted) else {
            return Ok(out(Checked::default()));
        };
        let mut found = checker.check_record(id);
        // Two messages search the whole document: what a renamed kind would touch, and which change deleted a target.
        if found.iter().any(|d| matches!(d.code, codes::E_KIND_UNKNOWN | codes::E_REF_DANGLING)) {
            self.read(Query::Document)?;
        }
        self.no_member_tilts(id, &mut found);
        let mut checked = Checked::default();
        for key in r.fields.keys() {
            let expected = checker.expected(r, key);
            if expected == Expected::Syntax {
                continue;
            }
            // Like `check_record`: where nothing is known of the field, a word in it may be one.
            let Some((e, problems)) = text_of(r, key).map(parse_expr) else { continue };
            if !problems.is_empty() || matches!(e.node, Node::Invalid(_)) {
                continue;
            }
            let mut cx = checker.cx(id, key, false);
            cx.open = matches!(expected, Expected::Unknown | Expected::NoParam);
            let want = match &expected {
                Expected::Is(t) => Some(t),
                _ => None,
            };
            let e = checker.res(&mut cx, &e, want);
            if PLACING.contains(&&**key) && in_world(checker, &mut cx, &e, &mut BTreeSet::new()) {
                checked.world.insert(key.clone());
            }
            checked.fields.insert(key.clone(), e);
        }
        if r.kind == RecordKind::Param {
            checked.ty = checker.param_type(id);
            let source = text_of(r, keys::TYPE).map(parse_type);
            if let Some((source, _)) = source.filter(|(_, problems)| problems.is_empty()) {
                let mut cx = checker.cx(id, keys::TYPE, false);
                checked.bounds = match checker.res_type(&mut cx, &source.ty) {
                    TypeExpr::Name(_, Some((a, Some(b)))) => Some((a, b)),
                    _ => None,
                };
            }
        }
        // "The graph of which definition uses which kind must be acyclic … `let` functions cannot recurse" (3.3).
        let uses = |x: RecordId| if r.kind == RecordKind::Define { self.uses(x) } else { self.calls(x) };
        if let Some(first) = recursive(id, &uses) {
            let d = self.recursion(first, &uses, r.kind == RecordKind::Define);
            let key = d.at.as_ref().and_then(|at| at.field.clone());
            // Reported where the ring begins; at the others it only blocks.
            checked.mistakes.insert(key, d.id().0);
            if first == id {
                found.push(d);
            }
        }
        if r.kind == RecordKind::Define {
            for mut d in self.definition(id)?.contract(self.cat) {
                d.at = d.at.or(Some(Loc { record: id, field: None, tokens: None }));
                found.push(d);
            }
        }
        if let RecordKind::Defaults(kind) = &r.kind {
            if *self.get::<bool>(Query::DefaultsReach(id))? {
                let kind = match kind {
                    KindRef::Builtin(k) => k.to_string(),
                    KindRef::Defined(d) => self.label(*d),
                };
                let message = format!(
                    "these reach nothing: every `{kind}` here stands in a definition, and what is written outside one does not \
                     change its blocks"
                );
                found.push(Diag { at: Some(Loc { record: id, field: None, tokens: None }), ..diag(codes::N_DEFAULTS_BOUNDARY, message) });
            }
        }
        for d in &found {
            let key = d.at.as_ref().filter(|at| at.record == id).and_then(|at| at.field.clone());
            let whole = key.is_none();
            let stops = d.severity == Severity::Error
                && (!whole || matches!(d.code, codes::E_KIND_UNKNOWN | codes::E_REF_DANGLING));
            if stops {
                checked.mistakes.entry(key).or_insert(d.id().0);
            }
            // Its place cannot be what the author asked for, so it has none.
            if d.code == codes::E_TILT_MEMBER {
                checked.mistakes.entry(None).or_insert(d.id().0);
            }
        }
        for mut d in found {
            // The checker calls a parameter of a definition by the key of its field, which is an id.
            d.message = self.with_names(&d.message);
            for f in &mut d.fixes {
                f.title = self.with_names(&f.title);
            }
            self.report(d);
        }
        Ok(out(checked))
    }

    /// A message with the names of records in place of their ids.
    fn with_names(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('@') {
            let (before, from) = rest.split_at(at);
            out.push_str(before);
            let end = from.char_indices().skip(1).find(|(_, c)| !c.is_ascii_alphanumeric()).map_or(from.len(), |(i, _)| i);
            let (word, after) = from.split_at(end);
            match read_id(word).filter(|id| self.doc.records.contains_key(id)) {
                Some(id) => out.push_str(&self.label(id)),
                None => out.push_str(word),
            }
            rest = after;
        }
        out + rest
    }

    /// A group or a defined instance does not take them in this version: `E-TILT-MEMBER` (4.2). To the checker `tilt` and
    /// `roll` are parameters that nobody knows; a definition that declares one of its own has it, and is left alone.
    fn no_member_tilts(&self, id: RecordId, found: &mut [Diag]) {
        let what = match self.doc.records.get(&id).map(|r| &r.kind) {
            Some(RecordKind::Group) => "a group",
            Some(RecordKind::Defaults(KindRef::Builtin(k))) if &**k == "group" => "a group",
            Some(RecordKind::Block(KindRef::Defined(_)) | RecordKind::Defaults(KindRef::Defined(_))) => {
                "a block of a defined kind"
            }
            _ => return,
        };
        for d in found.iter_mut().filter(|d| d.code == codes::W_PARAM_UNKNOWN) {
            let Some(at) = d.at.clone().filter(|at| at.record == id) else { continue };
            let Some(field) = at.field.clone().filter(|f| matches!(&**f, "tilt" | "roll")) else { continue };
            let message = format!("{what} has no `{field}`: it stands upright; tilt the solids in it one by one");
            *d = Diag { at: Some(at), ..diag(codes::E_TILT_MEMBER, message) };
            d.fixes.push(Fix {
                title: format!("remove `{field}`"),
                ops: vec![Op::SetField { id, field, value: None }],
            });
        }
    }

    /// Keeps a diagnostic of the checker as it is: it is about the record, not about an instance of it.
    fn report(&self, d: Diag) {
        self.emit(d);
    }

    /// The checked expression of a field; None when it is not set. A field with a mistake is blocked by it.
    pub fn source(&self, r: RecordId, key: &str) -> Eval<Out> {
        if self.field(r, key)?.is_none() {
            return Ok(out::<Option<Expr>>(None));
        }
        self.no_mistake(r, None)?;
        self.no_mistake(r, Some(key))?;
        let checked = self.checked(r)?;
        match checked.fields.get(key) {
            Some(e) => Ok(shared(std::sync::Arc::new(Some(e.clone())))),
            None => Ok(out::<Option<Expr>>(None)),
        }
    }

    /// Blocked when the record, or the field, has a mistake.
    pub fn no_mistake(&self, r: RecordId, key: Option<&str>) -> Eval<()> {
        let checked = self.checked(r)?;
        match checked.mistakes.get(&key.map(Sym::from)) {
            Some(cause) => Err(self.because(DiagId(*cause))),
            None => Ok(()),
        }
    }

    // ---- What a check looks at ----

    fn closure(&self, id: RecordId) -> Eval<Closure> {
        let mut closure = Closure::default();
        let mut open = vec![id];
        while let Some(next) = open.pop() {
            if !closure.seen.insert(next) {
                continue;
            }
            if closure.seen.len() > LISTED_MAX {
                self.read(Query::Document)?;
                closure.more = true;
                break;
            }
            let leads = self.look_at(next, next == id)?;
            open.extend(leads.iter().copied());
            closure.leads.insert(next, leads);
        }
        Ok(closure)
    }

    /// Reads what a check can look at in one record, and gives the records that decide its types.
    fn look_at(&self, id: RecordId, whole: bool) -> Eval<BTreeSet<RecordId>> {
        let mut leads = BTreeSet::new();
        self.get::<Option<Sym>>(Query::Name(id))?;
        // What stands round it: its scopes, and the hosts of the blocks round it.
        let mut around = Some(id);
        let mut steps = 0;
        self.read(Query::Scope(None))?;
        while let Some(r) = around.filter(|_| steps <= self.doc.records.len()) {
            steps += 1;
            let found = self.get::<Option<KindInput>>(Query::KindOf(r))?;
            let Some(k) = &*found else { break };
            self.read(Query::Scope(Some(r)))?;
            if r != id {
                self.field(r, keys::HOST)?;
                if self.field(r, "in")?.is_some() {
                    leads.insert(r);
                }
            }
            around = k.parent;
        }
        let Some(kind) = self.kind_input(id)? else {
            self.gone(id)?;
            return Ok(leads);
        };
        let keys: Vec<Sym> = match &kind {
            // The names of the fields that are set are an input too: which there are is read as whether each is.
            _ if whole => {
                let set = self.doc.records.get(&id).map(|r| r.fields.keys().cloned().collect());
                set.unwrap_or_default()
            }
            RecordKind::Let => vec![keys::VALUE.into(), keys::ARGS.into()],
            RecordKind::Param => vec![keys::TYPE.into()],
            RecordKind::For => vec![keys::IN.into(), keys::VAR.into()],
            RecordKind::Define => vec![keys::CLASS.into(), keys::HOST.into()],
            _ => TELLING.iter().map(|k| Sym::from(*k)).collect(),
        };
        if whole {
            self.read(Query::FieldNames(id))?;
        }
        let mut of_kind = Vec::new();
        if let RecordKind::Block(KindRef::Defined(def)) | RecordKind::Defaults(KindRef::Defined(def)) = &kind {
            leads.insert(*def);
            of_kind.push(*def);
        }
        if whole {
            // The unit of the document is in the fixes for a missing one.
            self.read(Query::Units)?;
        }
        for key in keys {
            if let (Some(def), true) = (of_kind.first(), whole) {
                self.member_of(*def, &key, &mut leads)?;
            }
            let Some(text) = self.field(id, &key)? else { continue };
            self.names_in(id, &text, &of_kind, &mut leads)?;
        }
        Ok(leads)
    }

    /// The records that a text names: by id, by a name that has a meaning there, or as a member of one of those.
    fn names_in(&self, at: RecordId, text: &str, kinds: &[RecordId], leads: &mut BTreeSet<RecordId>) -> Eval<()> {
        let mut words: BTreeSet<Sym> = BTreeSet::new();
        let mut open: Vec<RecordId> = kinds.to_vec();
        let names = &self.checker.names;
        for piece in &pieces(text) {
            let token = &*piece.text;
            match read_id(token) {
                Some(id) => open.push(id),
                None => {
                    // The scopes from here outward have been read as inputs.
                    open.extend(names.lookup(names.scope_of(at), token));
                    words.insert(token.into());
                }
            }
        }
        let mut seen = BTreeSet::new();
        while let Some(id) = open.pop() {
            if !seen.insert(id) {
                continue;
            }
            leads.insert(id);
            match self.kind_input(id)? {
                Some(RecordKind::Group | RecordKind::Define) => {
                    self.read(Query::Scope(Some(id)))?;
                    open.extend(words.iter().filter_map(|w| names.member(id, w)));
                }
                Some(RecordKind::Block(KindRef::Defined(def))) => open.push(def),
                None => self.gone(id)?,
                _ => {}
            }
        }
        Ok(())
    }

    /// The checker goes through a deleted record to what it was, and to what is in it, of which the inputs say nothing. Such a
    /// reference is a mistake and is seldom kept for long, so its check is done again at every change.
    fn gone(&self, id: RecordId) -> Eval<()> {
        if *self.get::<bool>(Query::Known(id))? {
            self.read(Query::Document)?;
        }
        Ok(())
    }

    fn member_of(&self, def: RecordId, key: &str, leads: &mut BTreeSet<RecordId>) -> Eval<()> {
        self.read(Query::Scope(Some(def)))?;
        leads.extend(read_id(key).or_else(|| self.checker.names.member(def, key)));
        Ok(())
    }

    // ---- Functions that call themselves (3.3) ----

    fn calls(&self, r: RecordId) -> Vec<RecordId> {
        fn callees(e: &Expr, out: &mut Vec<RecordId>) {
            if let Node::Call { callee: Callee::Let(id), .. } = &e.node {
                out.push(*id);
            }
            children(e).into_iter().for_each(|c| callees(c, out));
        }
        let mut out = Vec::new();
        let function = self.doc.records.get(&r).filter(|r| !r.deleted && is_function(r));
        if let Some(e) = function.and_then(|r| self.checker.field_expr(r.id, keys::VALUE)) {
            callees(&e, &mut out);
        }
        out
    }

    /// The definitions whose blocks stand in the body of a definition.
    fn uses(&self, def: RecordId) -> Vec<RecordId> {
        let Ok(inside) = self.get::<BTreeSet<KindRef>>(Query::Contains(def)) else { return Vec::new() };
        let defined = inside.iter().filter_map(|k| match k {
            KindRef::Defined(d) => Some(*d),
            KindRef::Builtin(_) => None,
        });
        defined.collect()
    }

    fn recursion(&self, first: RecordId, next: &dyn Fn(RecordId) -> Vec<RecordId>, define: bool) -> Diag {
        let ring = ring_from(first, next).unwrap_or_default();
        let name = |id: &RecordId| format!("`{}`", self.label(*id));
        let mut names: Vec<String> = ring.iter().map(name).collect();
        names.push(name(&first));
        let names = names.join(" → ");
        let (mut d, field) = if define {
            (diag(codes::E_DEFINE_RECURSIVE, format!("a definition cannot contain itself: {names}")), None)
        } else {
            (diag(codes::E_CYCLE, format!("a function cannot call itself: {names}")), Some(keys::VALUE.into()))
        };
        d.at = Some(Loc { record: first, field, tokens: None });
        d
    }
}

/// The records on a way from one back to itself, itself first.
fn ring_from(id: RecordId, next: &dyn Fn(RecordId) -> Vec<RecordId>) -> Option<Vec<RecordId>> {
    let mut before: BTreeMap<RecordId, RecordId> = BTreeMap::new();
    let mut queue = std::collections::VecDeque::from([id]);
    while let Some(at) = queue.pop_front() {
        for to in next(at) {
            if to == id {
                let mut ring: Vec<RecordId> =
                    std::iter::successors(Some(at), |x| before.get(x).copied()).collect();
                ring.reverse();
                return Some(ring);
            }
            if let std::collections::btree_map::Entry::Vacant(e) = before.entry(to) {
                e.insert(at);
                queue.push_back(to);
            }
        }
    }
    None
}

/// Where it is reported that a record leads back to itself, when it does: at the one of the smallest id that it leads to and
/// that leads to it.
fn recursive(id: RecordId, next: &dyn Fn(RecordId) -> Vec<RecordId>) -> Option<RecordId> {
    let mut into: BTreeMap<RecordId, Vec<RecordId>> = BTreeMap::new();
    for x in reached(id, next) {
        next(x).into_iter().for_each(|to| into.entry(to).or_default().push(x));
    }
    // Every record that leads to `id` in the end and that it leads to. The search goes only over what it leads to.
    let back = reached(id, |x| into.get(&x).cloned().unwrap_or_default());
    into.contains_key(&id).then(|| back.into_iter().min()).flatten()
}

/// A record and all that a relation leads to from it.
fn reached(from: RecordId, next: impl Fn(RecordId) -> Vec<RecordId>) -> BTreeSet<RecordId> {
    let mut seen = BTreeSet::from([from]);
    let mut open = vec![from];
    while let Some(id) = open.pop() {
        open.extend(next(id).into_iter().filter(|x| seen.insert(*x)));
    }
    seen
}

impl Closure {
    /// Takes away the records that lead nowhere until none is left, or only rings and what leads to them.
    fn has_ring(&self) -> bool {
        let mut into: BTreeMap<RecordId, Vec<RecordId>> = BTreeMap::new();
        let mut left: BTreeMap<RecordId, usize> = BTreeMap::new();
        for (from, leads) in &self.leads {
            left.insert(*from, leads.len());
            leads.iter().for_each(|to| into.entry(*to).or_default().push(*from));
        }
        let mut open: Vec<RecordId> = left.iter().filter(|(_, n)| **n == 0).map(|(id, _)| *id).collect();
        let mut taken = 0;
        while let Some(id) = open.pop() {
            taken += 1;
            for from in into.get(&id).into_iter().flatten() {
                if let Some(n) = left.get_mut(from) {
                    *n -= 1;
                    if *n == 0 {
                        open.push(*from);
                    }
                }
            }
        }
        taken < left.len()
    }
}
