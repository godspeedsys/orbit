//! Work package: Language. The static checks of a document: what the query `Check(record)` finds in one record (3.1), and
//! what only the records together show.

use std::collections::{BTreeMap, BTreeSet};

use crate::diag::{codes, Diag, Fix};
use crate::doc::{keys, Document, Op, Record, RecordKind};
use crate::expr::{Callee, Expr, KindRef, Node};
use crate::ids::{Loc, RecordId, Sym};
use crate::kinds::Catalog;
use crate::lang::ast::TypeExpr;
use crate::lang::bare::derived;
use crate::lang::expr::checker::{diag, quoted, set_field, Checker, Cx};
use crate::lang::expr::names::{builtin, is_function, nearest, text_of, writable};
use crate::lang::expr::parse::{parse_expr, relation};
use crate::lang::expr::schema::Expected;
use crate::lang::expr::text::{children, join, pieces, read_id, spell_id};
use crate::lang::parser::parse_type;
use crate::types::Type;

/// The words a definition may be hosted by (9.2).
const HOSTS: &[&str] = &["wall", "roof", "floor"];

/// The standard members of 4.3 and the values the engine gives every definition (9.4). `width`, `depth` and `height` are
/// not among them: a definition may declare those.
const STANDARD: &[&str] = &[
    "front",
    "back",
    "left",
    "right",
    "top_face",
    "bottom_face",
    "sw",
    "se",
    "ne",
    "nw",
    "center",
    "top",
    "base",
    "bounds",
    "mirrored",
    "rough_width",
    "rough_height",
];

/// Checks every live record of a document, in document order: names, kinds, and every field against its schema, "whether
/// or not it is ever evaluated". Section 3.1.
pub fn check(doc: &Document, catalog: &Catalog) -> Vec<Diag> {
    let checker = Checker::new(doc, catalog);
    let ids = live(doc);
    let mut out = Vec::new();
    for id in &ids {
        out.extend(checker.check_record(*id));
    }
    out.extend(checker.recursion(&ids));
    one_per_target(out)
}

/// The live records in document order, a record before its children.
pub(crate) fn live(doc: &Document) -> Vec<RecordId> {
    let mut out = Vec::with_capacity(doc.records.len());
    let mut seen = BTreeSet::new();
    let mut open: Vec<RecordId> = Vec::new();
    let below = |of: Option<RecordId>, open: &mut Vec<RecordId>| {
        open.extend(doc.order.get(&of).into_iter().flatten().rev());
    };
    below(None, &mut open);
    while let Some(id) = open.pop() {
        let Some(r) = doc.records.get(&id).filter(|r| !r.deleted) else {
            continue;
        };
        if seen.insert(r.id) {
            out.push(id);
            below(Some(id), &mut open);
        }
    }
    out
}

/// "One `E-REF-DANGLING` per missing target, … with every referrer as a note" (3.5).
fn one_per_target(diags: Vec<Diag>) -> Vec<Diag> {
    let mut out: Vec<Diag> = Vec::with_capacity(diags.len());
    let mut first: BTreeMap<String, usize> = BTreeMap::new();
    for d in diags {
        if d.code != codes::E_REF_DANGLING {
            out.push(d);
            continue;
        }
        let known = first.get(&d.message).copied();
        match known.and_then(|i| out.get_mut(i)) {
            Some(was) => was.notes.push((d.at, "it is named here too".into())),
            None => {
                first.insert(d.message.clone(), out.len());
                out.push(d);
            }
        }
    }
    out
}

/// What a check of one record says of a field that does not parse.
fn unreadable(at: Loc, problems: &[Diag]) -> Diag {
    let why = problems.first().map_or("", |d| d.message.as_str());
    let message = format!("the stored text of this field cannot be read: {why}");
    Diag {
        at: Some(at),
        ..diag(codes::E_EXPR_STORED, message)
    }
}

impl<'d> Checker<'d> {
    /// Checks one record: the query `Check(record)` of 3.1.
    pub fn check_record(&self, id: RecordId) -> Vec<Diag> {
        let Some(r) = self.names.get(id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        self.check_name(r, &mut out);
        self.check_kind(r, &mut out);
        for (key, field) in &r.fields {
            if let Some(value) = &field.value {
                self.check_field(r, key, &value.0, &mut out);
            }
        }
        self.check_pairs(r, &mut out);
        self.settle_fixes(&mut out);
        out
    }

    fn at(r: &Record, key: Option<&str>) -> Loc {
        Loc {
            record: r.id,
            field: key.map(Sym::from),
            tokens: None,
        }
    }

    // ---- Names ----

    fn check_name(&self, r: &Record, out: &mut Vec<Diag>) {
        let Some(name) = &r.name else {
            return;
        };
        let mut report = |code, message: String, rename: bool| {
            let mut d = diag(code, message);
            d.at = Some(Self::at(r, None));
            if rename {
                let new = self.free_name(r, name);
                d.fixes.push(Fix {
                    title: format!("rename it to `{new}`"),
                    ops: vec![Op::SetName {
                        id: r.id,
                        name: Some(new),
                    }],
                });
            }
            out.push(d);
        };
        if !writable(name) {
            let message =
                format!("`{name}` cannot be written as a name; the text refers to this by its id");
            report(codes::W_NAME_RESERVED, message, true);
        }
        let section = matches!(r.kind, RecordKind::Section(_));
        if !section && self.declared_before(r, name) {
            let message =
                format!("`{name}` is declared twice in this scope; references mean the first");
            report(codes::E_NAME_DUP, message, true);
        }
        let define = r.kind == RecordKind::Define;
        let kind = define
            && (self.cat.kinds.contains_key(name)
                || self
                    .cat
                    .prelude
                    .iter()
                    .any(|p| p.name.as_ref() == Some(name)));
        if !section && (builtin(name) || kind) {
            let what = if kind { "kind" } else { "name" };
            let message = format!(
                "`{name}` is a built-in {what}, which this declaration hides where it can be seen"
            );
            report(codes::W_SHADOW_BUILTIN, message, true);
        }
        let Some(def) = self.definition_of(r) else {
            return;
        };
        let standard = STANDARD.contains(&&**name);
        let class = self.class_of(&KindRef::Defined(def));
        let contract = class.as_ref().and_then(|c| self.cat.class_params.get(c));
        let contract = contract.is_some_and(|c| c.params.iter().any(|p| p.name == *name));
        if standard {
            let message = format!(
                "`{name}` is a member that every definition has: nothing in one may take the name"
            );
            report(codes::E_NAME_CLASS, message, true);
        } else if contract && r.kind != RecordKind::Param {
            let message = format!(
                "`{name}` is a parameter of every {}: only a `param` may have the name",
                class.as_deref().unwrap_or("kind of the class")
            );
            report(codes::E_NAME_CLASS, message, true);
        } else if section && self.names.member(def, name) != Some(r.id) {
            let message = format!("`{name}` is declared twice in this definition");
            report(codes::E_NAME_DUP, message, true);
        }
    }

    /// The definition that has the record as a member.
    fn definition_of(&self, r: &Record) -> Option<RecordId> {
        let own = matches!(r.kind, RecordKind::Section(_));
        let holder = self.names.body_of(r.parent)?;
        let define = self.names.get(holder)?.kind == RecordKind::Define;
        // A `let` under a `for` or an `if` is no member.
        let inner = matches!(r.kind, RecordKind::Let | RecordKind::Param);
        (define && (r.parent == Some(holder) || !inner && !own)).then_some(holder)
    }

    /// An earlier declaration has the name.
    fn declared_before(&self, r: &Record, name: &str) -> bool {
        let scope = match r.kind {
            RecordKind::Let | RecordKind::Param => self.names.scopes(r.parent).first().copied(),
            _ => Some(self.names.body_of(r.parent)),
        };
        let table = self.names.table(scope.flatten());
        let first = table.get(name).and_then(|ids| ids.first());
        first.is_some_and(|id| *id != r.id)
    }

    /// `name_2` or the next such name that nothing round the record has.
    fn free_name(&self, r: &Record, name: &str) -> Sym {
        let visible = self.names.visible(r.parent);
        let inside = self.names.body_of(r.parent).map(|b| self.names.members(b));
        let taken: BTreeSet<Sym> = visible
            .into_iter()
            .chain(inside.into_iter().flatten())
            .map(|(n, _)| n)
            .collect();
        let base: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let base = if base.starts_with(|c: char| c.is_ascii_digit()) || base.is_empty() {
            format!("_{base}")
        } else {
            base
        };
        (2..)
            .map(|n: u32| Sym::from(format!("{base}_{n}")))
            .find(|n| !taken.contains(n))
            .unwrap_or_else(|| base.as_str().into())
    }

    // ---- Kinds ----

    fn check_kind(&self, r: &Record, out: &mut Vec<Diag>) {
        let (RecordKind::Block(kind) | RecordKind::Defaults(kind)) = &r.kind else {
            return;
        };
        let word = match kind {
            KindRef::Defined(def) => {
                if self.names.live(*def) {
                    return;
                }
                let (message, restore) = self.deleted(*def);
                let mut d = diag(codes::E_REF_DANGLING, message);
                d.at = Some(Self::at(r, None));
                d.fixes.extend(restore);
                out.push(d);
                return;
            }
            KindRef::Builtin(word) => word,
        };
        if self.cat.kinds.contains_key(word) || &**word == "group" {
            return;
        }
        let known = self.kind_words(r.parent);
        let near = nearest(word, known.iter().map(|k| &**k));
        let hint = match near.first() {
            Some(n) => format!("; did you mean `{n}`?"),
            None => String::new(),
        };
        let mut d = diag(
            codes::E_KIND_UNKNOWN,
            format!("there is no kind `{word}`{hint}"),
        );
        d.at = Some(Self::at(r, None));
        d.fixes = near
            .iter()
            .map(|n| Fix {
                title: format!("write `{n}`"),
                ops: self.change_kind(r, n),
            })
            .collect();
        out.push(d);
    }

    /// The edit that gives a record another kind. No op changes a kind (10.2), so a new record takes its place, and what
    /// named the old one names it. The old one goes first: two live records of one scope cannot share a name, and the new
    /// one would be given another.
    fn change_kind(&self, r: &Record, word: &str) -> Vec<Op> {
        let defined = self.names.definition(r.parent, word);
        let kind = defined.map_or_else(|| KindRef::Builtin(word.into()), KindRef::Defined);
        let new = derived(&[b"kind", &r.id.0.to_be_bytes(), word.as_bytes()]);
        let fields = r.fields.iter();
        let insert = Op::Insert {
            id: new,
            parent: r.parent,
            after: Some(r.id),
            kind: match r.kind {
                RecordKind::Defaults(_) => RecordKind::Defaults(kind),
                _ if word == "group" => RecordKind::Group,
                _ => RecordKind::Block(kind),
            },
            name: r.name.clone(),
            fields: fields
                .filter_map(|(k, f)| Some((k.clone(), f.value.clone()?)))
                .collect(),
            note: r.note.clone(),
        };
        let mut ops = vec![Op::Delete { id: r.id }, insert];
        let mut after = None;
        for c in self.names.children(Some(r.id)) {
            ops.push(Op::Move {
                id: c.id,
                parent: Some(new),
                after,
            });
            after = Some(c.id);
        }
        let (old, id) = (spell_id(r.id), spell_id(new));
        for (other, rec) in &self.names.doc.records {
            for (key, f) in &rec.fields {
                let text = f.value.as_ref().map_or("", |v| &*v.0);
                if text.contains(&old) {
                    let target = if *other == r.id { new } else { *other };
                    ops.push(set_field(target, key, Some(text.replace(&old, &id))));
                }
            }
        }
        ops
    }

    // ---- Fields ----

    fn check_field(&self, r: &Record, key: &Sym, text: &str, out: &mut Vec<Diag>) {
        let at = Self::at(r, Some(key));
        let expected = self.expected(r, key);
        match (&r.kind, &**key) {
            (RecordKind::Param, keys::TYPE) => return self.check_type(r, text, out),
            (RecordKind::Define, keys::HOST | keys::CLASS) => {
                return self.check_word(r, key, text, out)
            }
            _ if expected == Expected::Syntax => return,
            _ => {}
        }
        if expected == Expected::NoParam {
            self.no_param(r, key, text, out);
        }
        let (e, problems) = parse_expr(text);
        if !problems.is_empty() || matches!(e.node, Node::Invalid(_)) {
            out.push(unreadable(at, &problems));
            return;
        }
        let want = match &expected {
            Expected::Is(t) => Some(t),
            _ => None,
        };
        // Where nothing is known of the field, a word in it may be one.
        let open = matches!(expected, Expected::Unknown | Expected::NoParam);
        let mut cx = self.cx(r.id, key, false);
        cx.open = open;
        let e = self.res(&mut cx, &e, want);
        cx.typing = true;
        match (&expected, want) {
            (_, Some(want)) => self.check(&mut cx, &e, want),
            (Expected::Sequence, _) => {
                let t = self.infer(&mut cx, &e);
                if let Some(t) = t.filter(|t| !matches!(t, Type::Range | Type::List(_))) {
                    let message = format!(
                        "a `for` runs over a range or a list, and this is {}",
                        self.say(&t)
                    );
                    cx.report(codes::E_TYPE, &e, message, None);
                }
            }
            _ => {
                self.infer(&mut cx, &e);
            }
        }
        out.append(&mut cx.diags);
    }

    /// A field that the kind does not have.
    fn no_param(&self, r: &Record, key: &Sym, text: &str, out: &mut Vec<Diag>) {
        let kind = self.kind_of(r);
        let rename = |to: &str| {
            vec![
                set_field(r.id, key, None),
                set_field(r.id, to, Some(text.into())),
            ]
        };
        let mut d = match &kind {
            Some(kind) if relation(key).is_some() => {
                let hosted = self.traits(kind).is_some_and(|t| t.hosted);
                let name = self.kind_said(kind);
                let other = if hosted { "in" } else { "on" };
                let message = match (hosted, &**key) {
                    (true, "on") => format!("{name} is placed `in` a face, not `on` something"),
                    (false, "in") => format!("{name} is placed `on` something, not `in` a face"),
                    _ => format!("{name} does not take `{key}`"),
                };
                let mut d = diag(codes::E_RELATION, message);
                let takes = self.param(kind, other).is_some();
                if matches!(&**key, "on" | "in") && takes && text_of(r, other).is_none() {
                    d.fixes.push(Fix {
                        title: format!("write `{other}`"),
                        ops: rename(other),
                    });
                }
                d
            }
            _ => {
                let known = kind
                    .as_ref()
                    .map(|k| self.param_names(k))
                    .unwrap_or_default();
                let what = match (&kind, &r.kind) {
                    (Some(k), _) => self.kind_said(k),
                    (_, RecordKind::Section(w)) => format!("the section `{w}`"),
                    _ => "this statement".into(),
                };
                let shown = match read_id(key) {
                    Some(id) => {
                        let name = self.names.get(id).and_then(|r| r.name.clone());
                        name.unwrap_or_else(|| key.clone())
                    }
                    None => key.clone(),
                };
                let near = nearest(&shown, known.iter().map(|k| &**k));
                let hint = near.first().map(|n| format!("; did you mean `{n}`?"));
                let message = format!(
                    "{what} has no parameter `{shown}`{}",
                    hint.unwrap_or_default()
                );
                let mut d = diag(codes::W_PARAM_UNKNOWN, message);
                let free = near.iter().filter(|n| text_of(r, n).is_none());
                d.fixes = free
                    .map(|n| {
                        let id = match &kind {
                            Some(KindRef::Defined(def)) => self.defined_param(*def, n),
                            _ => None,
                        };
                        Fix {
                            title: format!("write `{n}`"),
                            ops: rename(&id.map_or_else(|| n.clone(), spell_id)),
                        }
                    })
                    .collect();
                d
            }
        };
        d.at = Some(Self::at(r, Some(key)));
        out.push(d);
    }

    /// The `in` and `as` of a definition.
    fn check_word(&self, r: &Record, key: &Sym, word: &str, out: &mut Vec<Diag>) {
        let classes: Vec<Sym> = self.cat.classes.keys().cloned().collect();
        let hosts: Vec<Sym> = HOSTS.iter().map(|h| Sym::from(*h)).collect();
        let known = if &**key == keys::HOST { hosts } else { classes };
        if known.iter().any(|k| &**k == word) {
            return;
        }
        let what = if &**key == keys::HOST {
            "host"
        } else {
            "class"
        };
        let message = format!("there is no {what} `{word}`; there are {}", quoted(&known));
        let mut d = diag(codes::E_NAME_UNKNOWN, message);
        d.at = Some(Self::at(r, Some(key)));
        d.fixes = nearest(word, known.iter().map(|k| &**k))
            .into_iter()
            .map(|n| Fix {
                title: format!("write `{n}`"),
                ops: vec![set_field(r.id, key, Some(n))],
            })
            .collect();
        out.push(d);
    }

    fn check_type(&self, r: &Record, text: &str, out: &mut Vec<Diag>) {
        let at = Self::at(r, Some(keys::TYPE));
        let (source, problems) = parse_type(text);
        if !problems.is_empty() {
            out.push(unreadable(at, &problems));
            return;
        }
        let mut cx = self.cx(r.id, keys::TYPE, false);
        let ty = self.res_type(&mut cx, &source.ty);
        if let Err((code, message)) = self.read_type(&ty, r.id) {
            // An unknown kind has been reported by the resolver, with its fixes.
            if code != codes::E_KIND_UNKNOWN || cx.diags.is_empty() {
                cx.diags.push(Diag {
                    at: Some(at),
                    ..diag(code, message)
                });
            }
        }
        cx.typing = true;
        self.check_bounds(&mut cx, &ty);
        out.append(&mut cx.diags);
    }

    /// Resolves the names in the bounds of a type.
    pub(crate) fn res_type(&self, cx: &mut Cx, ty: &TypeExpr) -> TypeExpr {
        let mut all = |v: &[TypeExpr]| v.iter().map(|t| self.res_type(cx, t)).collect();
        match ty {
            TypeExpr::Name(name, Some((a, b))) if &**name == "Block" && b.is_none() => {
                TypeExpr::Name(name.clone(), Some((self.res_kind(cx, a, "kind"), None)))
            }
            TypeExpr::Name(name, Some((a, b))) => {
                let want = self.bound_type(name);
                let a = self.res(cx, a, want.as_ref());
                let b = b.as_ref().map(|b| self.res(cx, b, want.as_ref()));
                TypeExpr::Name(name.clone(), Some((a, b)))
            }
            TypeExpr::List(t) => TypeExpr::List(Box::new(self.res_type(cx, t))),
            TypeExpr::Tuple(v) => TypeExpr::Tuple(all(v)),
            TypeExpr::Either(v) => TypeExpr::Either(all(v)),
            TypeExpr::Name(_, None) | TypeExpr::Invalid(_) => ty.clone(),
        }
    }

    fn bound_type(&self, name: &Sym) -> Option<Type> {
        let plain = TypeExpr::Name(name.clone(), None);
        let ty = self.read_type(&plain, RecordId::NIL).ok()?;
        (!matches!(ty, Type::Enum(_) | Type::Block(_))).then_some(ty)
    }

    fn check_bounds(&self, cx: &mut Cx, ty: &TypeExpr) {
        match ty {
            TypeExpr::Name(name, Some((a, b))) if &**name != "Block" => {
                let Some(want) = self.bound_type(name) else {
                    return;
                };
                if b.is_none() {
                    let message = format!("a hard range has two bounds: `{name}(a..b)`");
                    cx.report(codes::E_TYPE, a, message, None);
                }
                for e in std::iter::once(a).chain(b) {
                    self.check(cx, e, &want);
                }
            }
            TypeExpr::List(t) => self.check_bounds(cx, t),
            TypeExpr::Tuple(v) | TypeExpr::Either(v) => {
                v.iter().for_each(|t| self.check_bounds(cx, t));
            }
            _ => {}
        }
    }

    // ---- Fields that say the same thing ----

    /// `E-PARAM-BOTH`: two fields that give one quantity (2.2, 4.2, 9.5).
    fn check_pairs(&self, r: &Record, out: &mut Vec<Diag>) {
        let Some(kind) = self.kind_of(r) else {
            return;
        };
        let has = |k: &str| text_of(r, k).is_some() && self.param(&kind, k).is_some();
        for (a, b, what) in [
            ("height", "top", "the height"),
            ("height", "head", "the height"),
            ("facing", "rotated", "the direction"),
        ] {
            if !has(a) || !has(b) {
                continue;
            }
            let mut d = diag(
                codes::E_PARAM_BOTH,
                format!("`{a}` and `{b}` both give {what}: keep one"),
            );
            d.at = Some(Self::at(r, Some(b)));
            d.notes
                .push((Some(Self::at(r, Some(a))), format!("`{a}` is given here")));
            d.fixes = [a, b]
                .map(|k| Fix {
                    title: format!("remove `{k}`"),
                    ops: vec![set_field(r.id, k, None)],
                })
                .into();
            out.push(d);
        }
        if !has("sill") || self.want(r.id, "at") != Some(Type::Pos) {
            return;
        }
        let Some(text) = text_of(r, "at") else {
            return;
        };
        let (e, problems) = parse_expr(text);
        let Node::Tuple(v) = &e.node else {
            return;
        };
        let ([u, _], []) = (v.as_slice(), problems.as_slice()) else {
            return;
        };
        let all = pieces(text);
        let range = u.tokens.0 as usize..u.tokens.1 as usize;
        let along = all.get(range).map(|p| join(p, false).0);
        let mut d = diag(
            codes::E_PARAM_BOTH,
            "the second part of `at` and `sill` both give the height of the unit: keep one".into(),
        );
        d.at = Some(Self::at(r, Some("at")));
        let note = "`sill` is given here".to_string();
        d.notes.push((Some(Self::at(r, Some("sill"))), note));
        d.fixes.extend(along.map(|t| Fix {
            title: format!("write `at {t}`"),
            ops: vec![set_field(r.id, "at", Some(t))],
        }));
        out.push(d);
    }

    // ---- Recursion ----

    /// Definitions and functions that use themselves (3.3).
    fn recursion(&self, ids: &[RecordId]) -> Vec<Diag> {
        let mut uses: BTreeMap<RecordId, Vec<RecordId>> = BTreeMap::new();
        for id in ids {
            let Some(r) = self.names.get(*id) else {
                continue;
            };
            if let RecordKind::Block(KindRef::Defined(def)) = r.kind {
                for d in self.names.outward(r.parent) {
                    if d.kind == RecordKind::Define {
                        uses.entry(d.id).or_default().push(def);
                    }
                }
            }
            if is_function(r) {
                if let Some(e) = self.field_expr(*id, keys::VALUE) {
                    let mut calls = Vec::new();
                    callees(&e, &mut calls);
                    uses.entry(*id).or_default().extend(calls);
                }
            }
        }
        let mut out = Vec::new();
        let mut told = BTreeSet::new();
        for id in ids.iter().filter(|id| uses.contains_key(id)) {
            let Some(ring) = ring(*id, &uses).filter(|r| r.iter().all(|x| !told.contains(x)))
            else {
                continue;
            };
            told.extend(ring.iter().copied());
            let Some(r) = self.names.get(*id) else {
                continue;
            };
            let name = |id: &RecordId| {
                let name = self.names.get(*id).and_then(|r| r.name.clone());
                format!("`{}`", name.unwrap_or_else(|| spell_id(*id).into()))
            };
            let mut names: Vec<String> = ring.iter().map(name).collect();
            names.push(name(id));
            let names = names.join(" → ");
            let mut d = if r.kind == RecordKind::Define {
                diag(
                    codes::E_DEFINE_RECURSIVE,
                    format!("a definition cannot contain itself: {names}"),
                )
            } else {
                diag(
                    codes::E_CYCLE,
                    format!("a function cannot call itself: {names}"),
                )
            };
            d.at = Some(Self::at(r, None));
            out.push(d);
        }
        out
    }
}

/// The functions an expression calls.
fn callees(e: &Expr, out: &mut Vec<RecordId>) {
    if let Node::Call {
        callee: Callee::Let(id),
        ..
    } = &e.node
    {
        out.push(*id);
    }
    children(e).into_iter().for_each(|c| callees(c, out));
}

/// The shortest way from a record back to itself.
fn ring(from: RecordId, uses: &BTreeMap<RecordId, Vec<RecordId>>) -> Option<Vec<RecordId>> {
    let mut before: BTreeMap<RecordId, RecordId> = BTreeMap::new();
    let mut queue = std::collections::VecDeque::from([from]);
    while let Some(id) = queue.pop_front() {
        for next in uses.get(&id).into_iter().flatten() {
            if *next == from {
                let back = std::iter::successors(Some(id), |x| before.get(x).copied());
                let mut ring: Vec<RecordId> = back.collect();
                ring.reverse();
                return Some(ring);
            }
            if !before.contains_key(next) {
                before.insert(*next, id);
                queue.push_back(*next);
            }
        }
    }
    None
}
