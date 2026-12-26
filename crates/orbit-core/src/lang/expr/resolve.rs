//! Work package: foundation. Implements name resolution (3.1).

use crate::diag::{codes, Diag, Fix};
use crate::doc::{Document, Op, Record, RecordKind};
use crate::expr::{BinOp, Callee, Expr, Node, RefPath, RefRoot, Step, UnOp};
use crate::ids::{ChangeId, Loc, RecordId, Sym};
use crate::kinds::Catalog;
use crate::lang::expr::checker::{quoted, Checker, Cx};
use crate::lang::expr::funcs::{self, Signature};
use crate::lang::expr::names::{constant, nearest};
use crate::lang::expr::parse::INDEX_METHOD;
use crate::lang::expr::schema::COMPASS;
use crate::lang::expr::text::{settled, spell_id};
use crate::types::Type;
use crate::value::Value;

/// Resolves the names of an expression to ids, by the lexical rules of 3.1. `at` is the record and field that hold it:
/// where the diagnostics point, and what their fixes set (`Op::SetField`). `expected` is the type the field wants, because
/// "typed words win"; it is None where the grammar states no type, as for the value of a `let`. A path through a group (`g.w`) becomes the id of the block it
/// means, which is the one form a reference to it has. The engine calls it on stored expressions too: a `Missing` name "is
/// resolved at evaluation, by the lexical rule of 3.1 at the record that holds it, on every run". Sections 2.4 and 3.1.
pub fn resolve(
    expr: &Expr,
    doc: &Document,
    at: &Loc,
    expected: Option<&Type>,
    catalog: &Catalog,
) -> (Expr, Vec<Diag>) {
    Checker::new(doc, catalog).resolve(expr, at, expected)
}

/// The words a type admits where a bare identifier stands (2.2, "Words").
pub(crate) enum Words {
    None,
    /// These, and no others.
    Closed(Vec<Sym>),
    /// Every identifier is a label.
    Open,
}

pub(crate) fn words_of(t: &Type) -> Words {
    let compass = || COMPASS.iter().map(|w| Sym::from(*w)).collect();
    match t {
        Type::Enum(w) => Words::Closed(w.clone()),
        Type::Dir => Words::Closed(compass()),
        Type::Label => Words::Open,
        Type::Pos => Words::Closed(vec!["center".into()]),
        Type::Or(t, more) => match words_of(t) {
            Words::None => Words::Closed(more.clone()),
            Words::Closed(w) => Words::Closed(w.into_iter().chain(more.iter().cloned()).collect()),
            Words::Open => Words::Open,
        },
        _ => Words::None,
    }
}

/// The type without the words beside it.
pub(crate) fn plain(t: &Type) -> &Type {
    match t {
        Type::Or(t, _) => plain(t),
        t => t,
    }
}

impl<'d> Checker<'d> {
    /// Resolves the names of one expression; see [`resolve`].
    pub fn resolve(&self, e: &Expr, at: &Loc, expected: Option<&Type>) -> (Expr, Vec<Diag>) {
        let key = at.field.as_deref().unwrap_or("");
        let mut cx = self.cx(at.record, key, false);
        cx.at = Loc {
            tokens: None,
            ..at.clone()
        };
        let out = self.res(&mut cx, e, expected);
        self.settle_fixes(&mut cx.diags);
        (settled(&out, &|id| self.is_group(id)), cx.diags)
    }

    pub(crate) fn res(&self, cx: &mut Cx, e: &Expr, want: Option<&Type>) -> Expr {
        let node = self.deeper(|| self.res_node(cx, e, want));
        Expr {
            node: node.unwrap_or_else(|| e.node.clone()),
            tokens: e.tokens,
        }
    }

    fn boxed(&self, cx: &mut Cx, e: &Expr, want: Option<&Type>) -> Box<Expr> {
        Box::new(self.res(cx, e, want))
    }

    fn res_node(&self, cx: &mut Cx, e: &Expr, want: Option<&Type>) -> Node {
        let bool_ = Some(&Type::Bool);
        match &e.node {
            Node::Lit(_) | Node::Len(_) | Node::Invalid(_) => e.node.clone(),
            Node::Ref(path) => self.res_ref(cx, e, path, want),
            Node::Unary(UnOp::Neg, a) => Node::Unary(UnOp::Neg, self.boxed(cx, a, None)),
            Node::Unary(UnOp::Not, a) => Node::Unary(UnOp::Not, self.boxed(cx, a, bool_)),
            Node::Binary(op @ (BinOp::Eq | BinOp::Ne), a, b) => {
                let (a, b) = self.res_equal(cx, a, b);
                Node::Binary(*op, a, b)
            }
            Node::Binary(op, a, b) => self.res_chain(cx, (*op, a, b), want),
            Node::Range(a, b) => {
                let int = Some(&Type::Int);
                Node::Range(self.boxed(cx, a, int), self.boxed(cx, b, int))
            }
            Node::Call { callee, args } => self.res_call(cx, e, callee, args),
            Node::Method { recv, name, args } => {
                let recv = self.boxed(cx, recv, None);
                let mut place = 0;
                let args = args
                    .iter()
                    .map(|(label, a)| {
                        let ty = match &**name {
                            INDEX_METHOD => Some(Type::Int),
                            "edges" => Some(Type::Label),
                            _ => funcs::method(name)
                                .and_then(|(s, _)| funcs::argument(s, label.as_deref(), place))
                                .and_then(|a| a.types.first().map(|t| t.ty())),
                        };
                        place += usize::from(label.is_none());
                        (label.clone(), self.res(cx, a, ty.as_ref()))
                    })
                    .collect();
                Node::Method {
                    recv,
                    name: name.clone(),
                    args,
                }
            }
            Node::If(c, a, b) => Node::If(
                self.boxed(cx, c, bool_),
                self.boxed(cx, a, want),
                self.boxed(cx, b, want),
            ),
            Node::Tuple(v) => {
                let want = want.map(plain);
                let item = |i: usize| match want {
                    Some(Type::Tuple(t)) => t.get(i),
                    Some(Type::Pos) if i == 0 => want,
                    _ => None,
                };
                let items = v.iter().enumerate();
                Node::Tuple(items.map(|(i, a)| self.res(cx, a, item(i))).collect())
            }
            Node::List(v) => {
                let item = match want.map(plain) {
                    Some(Type::List(t)) => Some(&**t),
                    _ => None,
                };
                Node::List(v.iter().map(|a| self.res(cx, a, item)).collect())
            }
            Node::Record(v) => {
                let fields = match want.map(plain) {
                    Some(Type::Record(f)) => f.as_slice(),
                    _ => &[],
                };
                let mut out = Vec::with_capacity(v.len());
                for (k, a) in v {
                    let known = self.entry_type(cx, fields, k);
                    let was = std::mem::replace(&mut cx.open, fields.is_empty());
                    out.push((k.clone(), self.res(cx, a, known.as_ref())));
                    cx.open = was;
                }
                Node::Record(out)
            }
            Node::Comp {
                body,
                var,
                over,
                filter,
            } => {
                let item = match want.map(plain) {
                    Some(Type::List(t)) => Some(&**t),
                    _ => None,
                };
                let over = self.boxed(cx, over, None);
                let ty = self.items(cx, &over);
                cx.locals.push((var.clone(), ty));
                let body = self.boxed(cx, body, item);
                let filter = filter.as_ref().map(|f| self.boxed(cx, f, bool_));
                cx.locals.pop();
                Node::Comp {
                    body,
                    var: var.clone(),
                    over,
                    filter,
                }
            }
        }
    }

    /// `a + b + c`: a long chain leans to the left, and is walked here and not by recursion.
    fn res_chain(
        &self,
        cx: &mut Cx,
        (op, a, b): (BinOp, &Expr, &Expr),
        want: Option<&Type>,
    ) -> Node {
        let mut spine = vec![(op, a.tokens, b)];
        let mut first = a;
        while let Node::Binary(op, a, b) = &first.node {
            if matches!(op, BinOp::Eq | BinOp::Ne) {
                break;
            }
            spine.push((*op, a.tokens, b));
            first = a;
        }
        // `center + 1.2m` is a position where one is wanted.
        let sums = |(op, ..): &(BinOp, _, _)| matches!(op, BinOp::Add | BinOp::Sub);
        let pos = want.map(plain).filter(|t| **t == Type::Pos);
        let pos = pos.filter(|_| spine.iter().all(sums));
        let mut node = self.res(cx, first, pos).node;
        for (op, tokens, b) in spine.into_iter().rev() {
            let a = Box::new(Expr { node, tokens });
            node = Node::Binary(op, a, self.boxed(cx, b, None));
        }
        node
    }

    /// The type of the items of what a comprehension runs over, found without a diagnostic.
    pub(crate) fn items(&self, cx: &mut Cx, over: &Expr) -> Option<Type> {
        match self.peek(cx, over)? {
            Type::Range => Some(Type::Int),
            Type::List(t) => Some(*t),
            _ => None,
        }
    }

    /// The type of a resolved expression, without its diagnostics.
    pub(crate) fn peek(&self, cx: &mut Cx, e: &Expr) -> Option<Type> {
        if cx.peeking >= 3 {
            return None;
        }
        let (typing, count) = (cx.typing, cx.diags.len());
        cx.typing = true;
        cx.peeking += 1;
        let ty = self.infer(cx, e);
        cx.peeking -= 1;
        cx.typing = typing;
        cx.diags.truncate(count);
        ty
    }

    /// "The operand across `==` or `!=` from an enum-typed value is read as that enum" (rule 3).
    fn res_equal(&self, cx: &mut Cx, a: &Expr, b: &Expr) -> (Box<Expr>, Box<Expr>) {
        let across = |cx: &mut Cx, e: &Expr| {
            if cx.peeking >= 3 {
                return None;
            }
            let count = cx.diags.len();
            cx.peeking += 1;
            let e = self.res(cx, e, None);
            let ty = self.peek(cx, &e);
            cx.peeking -= 1;
            cx.diags.truncate(count);
            ty.filter(|t| !matches!(words_of(t), Words::None) && *t != Type::Pos)
        };
        let word = |e: &Expr| {
            let bare = |p: &RefPath| p.steps.is_empty() && matches!(p.root, RefRoot::Missing(_));
            matches!(&e.node, Node::Ref(p) if bare(p)) || matches!(e.node, Node::If(..))
        };
        // Only a bare word is read by the other side.
        let for_b = if word(b) { across(cx, a) } else { None };
        let for_a = if word(a) && for_b.is_none() {
            across(cx, b)
        } else {
            None
        };
        (
            self.boxed(cx, a, for_a.as_ref()),
            self.boxed(cx, b, for_b.as_ref()),
        )
    }

    // ---- Names ----

    fn res_ref(&self, cx: &mut Cx, e: &Expr, path: &RefPath, want: Option<&Type>) -> Node {
        if let (RefRoot::Missing(name), []) = (&path.root, path.steps.as_slice()) {
            return self.res_name(cx, e, name, want);
        }
        self.dangling(cx, e, path);
        Node::Ref(self.path(cx, e, path).0)
    }

    fn res_name(&self, cx: &mut Cx, e: &Expr, name: &Sym, want: Option<&Type>) -> Node {
        let word = || Node::Lit(Value::Word(name.clone()));
        let words = want.map_or(Words::None, words_of);
        let typed = match &words {
            Words::None => false,
            Words::Open => true,
            Words::Closed(w) => w.contains(name),
        };
        if typed {
            if want.map(plain) != Some(&Type::Pos) {
                self.shadow(cx, e, name);
            }
            return word();
        }
        if let Some(root) = self.meaning(cx, name) {
            if let RefRoot::Record(id) = root {
                self.late(cx, e, name, id);
            }
            return Node::Ref(RefPath {
                root,
                steps: Vec::new(),
            });
        }
        if constant(name) {
            return word();
        }
        // Nothing says what the words in an open record may be: the kind that reads it does (8.2, 8.3).
        if cx.open {
            return word();
        }
        match &words {
            Words::Closed(w) => self.unknown(cx, e, name, Some(w)),
            _ => self.unknown(cx, e, name, None),
        }
        e.node.clone()
    }

    /// "A `let`, `param` or block in scope with the same spelling raises `W-SHADOW`" (rule 3).
    fn shadow(&self, cx: &mut Cx, e: &Expr, name: &str) {
        let local = cx.locals.iter().any(|(n, _)| &**n == name);
        let Some(id) = self.names.lookup(cx.scope, name).filter(|_| !local) else {
            if local {
                let message = format!("`{name}` is read as a word here, not as the variable");
                cx.report(codes::W_SHADOW, e, message, None);
            }
            return;
        };
        let what = match self.names.get(id).map(|r| &r.kind) {
            Some(RecordKind::Let) => "`let`",
            Some(RecordKind::Param) => "`param`",
            Some(RecordKind::For) => "loop variable",
            _ => "block",
        };
        let message = format!(
            "`{name}` is read as a word here, because the place takes one; it does not mean the {what} of that name"
        );
        cx.report(codes::W_SHADOW, e, message, None);
    }

    /// The records a reference names that are deleted or were never there.
    fn dangling(&self, cx: &mut Cx, e: &Expr, path: &RefPath) {
        let root = match path.root {
            RefRoot::Record(id) => Some(id),
            _ => None,
        };
        let children = path.steps.iter().filter_map(|s| match s {
            Step::Child(id) => Some(*id),
            _ => None,
        });
        for id in root.into_iter().chain(children) {
            if !self.gone(cx, e, id) {
                break;
            }
        }
    }

    /// Reports a record that is not live; false when it did.
    fn gone(&self, cx: &mut Cx, e: &Expr, id: RecordId) -> bool {
        if self.names.live(id) {
            return true;
        }
        let (message, restore) = self.deleted(id);
        cx.report(codes::E_REF_DANGLING, e, message, restore);
        false
    }

    /// What is said of a record that is not live: its last name and the change that deleted it (3.5), with the fix that
    /// brings it back. No two records have the same message.
    pub(crate) fn deleted(&self, id: RecordId) -> (String, Option<Fix>) {
        let Some(r) = self.names.get(id) else {
            return (format!("there is no record {}", spell_id(id)), None);
        };
        let what = match &r.name {
            None => spell_id(id),
            Some(n) => {
                let all = self.names.doc.records.values();
                match all.filter(|r| r.name.as_ref() == Some(n)).count() {
                    1 => format!("`{n}`"),
                    _ => format!("`{n}` ({})", spell_id(id)),
                }
            }
        };
        // It is hidden by its own flag or by that of what it stands in.
        let deleted: Vec<&Record> = self.names.outward(Some(id)).filter(|r| r.deleted).collect();
        let change = deleted.first().map(|r| r.by.live.touched);
        let by = change
            .filter(|c| *c != ChangeId::NIL)
            .map_or_else(String::new, |c| {
                format!(
                    " by the change {}",
                    spell_id(RecordId(c.0)).trim_start_matches('@')
                )
            });
        let restore = (!deleted.is_empty()).then(|| Fix {
            title: "bring it back".into(),
            ops: deleted
                .iter()
                .rev()
                .map(|r| Op::Restore { id: r.id })
                .collect(),
        });
        (format!("{what} has been deleted{by}"), restore)
    }

    // ---- Calls ----

    fn res_call(
        &self,
        cx: &mut Cx,
        e: &Expr,
        callee: &Callee,
        args: &[(Option<Sym>, Expr)],
    ) -> Node {
        let callee = self.res_callee(cx, e, callee);
        let special = |name: &str| matches!(name, "kind" | "class");
        if let Callee::Builtin(name) = &callee {
            if special(name) {
                let args = args.iter();
                let args = args.map(|(l, a)| (l.clone(), self.res_kind(cx, a, name)));
                let args = args.collect();
                return Node::Call { callee, args };
            }
        }
        let signature = match &callee {
            Callee::Builtin(name) => match funcs::signature(name) {
                Some(Signature::Fixed(args, _)) => args,
                _ => &[],
            },
            Callee::Let(_) => &[],
        };
        let mut place = 0;
        let mut out = Vec::with_capacity(args.len());
        for (label, a) in args {
            let spec = funcs::argument(signature, label.as_deref(), place);
            place += usize::from(label.is_none());
            // Of several types the one that has words says how a word is read.
            let types = spec.map_or(&[][..], |s| s.types).iter().map(|t| t.ty());
            let ty = types.max_by_key(|t| !matches!(words_of(t), Words::None));
            out.push((label.clone(), self.res(cx, a, ty.as_ref())));
        }
        Node::Call { callee, args: out }
    }

    /// "Call syntax never means a block" (rule 5).
    fn res_callee(&self, cx: &mut Cx, e: &Expr, callee: &Callee) -> Callee {
        let name = match callee {
            Callee::Let(id) => {
                self.gone(cx, e, *id);
                return callee.clone();
            }
            Callee::Builtin(name) => name,
        };
        let builtin = funcs::is_function(name);
        if builtin && !self.fresh {
            return callee.clone();
        }
        if let Some(id) = self.names.function(cx.scope, name) {
            self.late(cx, e, name, id);
            return Callee::Let(id);
        }
        if builtin {
            return callee.clone();
        }
        let mut known: Vec<Sym> = funcs::names().map(Sym::from).collect();
        let visible = self.names.visible(cx.scope);
        let functions = visible.iter().filter(|(_, id)| {
            let r = self.names.get(*id).filter(|r| r.id != cx.at.record);
            r.is_some_and(crate::lang::expr::names::is_function)
        });
        known.extend(functions.map(|(n, _)| n.clone()));
        let near = nearest(name, known.iter().map(|n| &**n));
        let fixes: Vec<Fix> = near
            .iter()
            .filter_map(|n| self.name_fix(cx, e, name, n, format!("write `{n}`")))
            .collect();
        let hint = match near.first() {
            Some(n) => format!("; did you mean `{n}`?"),
            None if self.meaning(cx, name).is_some() => {
                "; what has that name here is no function, and only functions are called".into()
            }
            None => String::new(),
        };
        let message = format!("there is no function `{name}`{hint}");
        cx.report(codes::E_NAME_UNKNOWN, e, message, fixes);
        callee.clone()
    }

    /// The argument of `kind(k)` or `class(c)`: the name of a kind or of a class.
    pub(crate) fn res_kind(&self, cx: &mut Cx, e: &Expr, what: &str) -> Expr {
        let word = match &e.node {
            Node::Lit(Value::Word(w)) => w.clone(),
            Node::Ref(p) if p.steps.is_empty() => match &p.root {
                RefRoot::Missing(w) => w.clone(),
                RefRoot::Record(id) => {
                    self.gone(cx, e, *id);
                    return e.clone();
                }
                _ => return self.res(cx, e, None),
            },
            _ => return self.res(cx, e, None),
        };
        let with = |node: Node| Expr {
            node,
            tokens: e.tokens,
        };
        let built_in = match what {
            "class" => self.cat.classes.contains_key(&word),
            _ => &*word == "group" || self.cat.kinds.contains_key(&word),
        };
        let defined = self.names.definition(cx.scope, &word);
        let defined = defined.filter(|_| what == "kind" && (self.fresh || !built_in));
        if let Some(id) = defined {
            self.late(cx, e, &word, id);
            return with(Node::Ref(RefPath {
                root: RefRoot::Record(id),
                steps: Vec::new(),
            }));
        }
        if !built_in {
            let known: Vec<Sym> = match what {
                "class" => self.cat.classes.keys().cloned().collect(),
                _ => self.kind_words(cx.scope),
            };
            let near = nearest(&word, known.iter().map(|k| &**k));
            let fixes: Vec<Fix> = near
                .iter()
                .filter_map(|n| self.name_fix(cx, e, &word, n, format!("write `{n}`")))
                .collect();
            let hint = near.first().map(|n| format!("; did you mean `{n}`?"));
            let hint = hint.unwrap_or_default();
            let (code, message) = match what {
                "class" => (
                    codes::E_NAME_UNKNOWN,
                    format!(
                        "there is no class `{word}`; the classes are {}",
                        quoted(&known)
                    ),
                ),
                _ => (
                    codes::E_KIND_UNKNOWN,
                    format!("there is no kind `{word}`{hint}"),
                ),
            };
            cx.report(code, e, message, fixes);
            return e.clone();
        }
        with(Node::Lit(Value::Word(word)))
    }

    /// The names of the kinds that a statement in a scope may use.
    pub(crate) fn kind_words(&self, scope: Option<RecordId>) -> Vec<Sym> {
        let visible = self.names.visible(scope).into_iter();
        let defined = visible.filter(|(_, id)| {
            let r = self.names.get(*id);
            r.is_some_and(|r| r.kind == RecordKind::Define)
        });
        let built_in = self.cat.kinds.keys().cloned();
        built_in
            .chain(["group".into()])
            .chain(defined.map(|(n, _)| n))
            .collect()
    }
}
