//! Work package: foundation; the `define` cases are the Definitions package's (15.3). Implements the types and dimensions
//! of 2.2 over expressions.
//!
//! Checking goes both ways: `check` reads an expression against the type its place wants, which gives words, bare zeros,
//! tuples and ratios their meaning, and `infer` finds the type of one by itself. A type that cannot be known, because a
//! name has no target or something inside was reported already, is None, and nothing more is said about it.

use crate::diag::{codes, Diag, Fix};
use crate::doc::{keys, Document, RecordKind};
use crate::expr::{BinOp, Callee, Expr, KindRef, Node, RefPath, RefRoot, UnOp};
use crate::ids::{Loc, RecordId, Sym};
use crate::kinds::{AnchorClass, Catalog};
use crate::lang::expr::checker::{quoted, set_field, At, Checker, Cx};
use crate::lang::expr::funcs::{self, ArgSpec, Signature, FRAME_POINT};
use crate::lang::expr::names::{arguments, constant, is_function, nearest, text_of, MATERIALS};
use crate::lang::expr::parse::INDEX_METHOD;
use crate::lang::expr::resolve::{plain, words_of, Words};
use crate::lang::expr::schema::{list, words, OPEN};
use crate::lang::expr::text::{expr_text, pieces, spell};
use crate::types::Type;
use crate::value::Value;

/// Checks the types and dimensions of a resolved expression against the type its field expects, and returns the type it
/// has. `at` is the record and field that hold it: where the diagnostics point, and what their fixes set. `expected` is
/// None where the grammar states no type, as for the value of a `let`. "Every field of every record is checked against its schema", whether or not it is ever
/// evaluated. Sections 2.2 and 3.1.
///
/// A type that cannot be known (a name without a target, a mistake inside) is `expected`, and without one the empty tuple,
/// which no expression has.
pub fn typecheck(
    expr: &Expr,
    doc: &Document,
    at: &Loc,
    expected: Option<&Type>,
    catalog: &Catalog,
) -> (Type, Vec<Diag>) {
    let (ty, diags) = Checker::new(doc, catalog).typecheck(expr, at, expected);
    let unknown = || expected.cloned().unwrap_or(Type::Tuple(Vec::new()));
    (ty.unwrap_or_else(unknown), diags)
}

const FACE: Type = Type::Anchor(AnchorClass::Face);

/// A bare `0`, which is a length wherever one is expected (2.2).
fn zero(e: &Expr) -> bool {
    match &e.node {
        Node::Lit(Value::Int(0)) => true,
        Node::Lit(Value::Number(x)) => *x == 0.0,
        Node::Unary(UnOp::Neg, a) => zero(a),
        _ => false,
    }
}

/// The types a bare zero can stand for.
fn takes_zero(t: &Type) -> bool {
    use Type::*;
    matches!(
        t,
        Number | Int | Length | Height | Elev | Pos | Angle | Area | Percent
    )
}

fn number(t: &Type) -> bool {
    matches!(t, Type::Number | Type::Int)
}

/// "Any one dimension": what `min`, `abs` and the comparisons take.
fn dimension(t: &Type) -> bool {
    use Type::*;
    matches!(
        t,
        Number | Int | Length | Area | Elev | Angle | Percent | Slope | Scale
    )
}

/// The type a value has in arithmetic.
fn worth(t: Type) -> Type {
    match t {
        Type::Level | Type::Height => Type::Elev,
        Type::Anchor(_) => Type::Point,
        Type::Or(t, _) => worth(*t),
        t => t,
    }
}

impl<'d> Checker<'d> {
    /// Checks one resolved expression; see [`typecheck`]. None for a type that cannot be known.
    pub fn typecheck(
        &self,
        e: &Expr,
        at: &Loc,
        expected: Option<&Type>,
    ) -> (Option<Type>, Vec<Diag>) {
        let key = at.field.as_deref().unwrap_or("");
        let mut cx = self.cx(at.record, key, true);
        cx.at = Loc {
            tokens: None,
            ..at.clone()
        };
        let ty = match expected {
            Some(want) => {
                self.check(&mut cx, e, want);
                self.peek(&mut cx, e)
            }
            None => self.infer(&mut cx, e),
        };
        self.settle_fixes(&mut cx.diags);
        (ty, cx.diags)
    }

    // ---- Against a type ----

    /// Checks that an expression can stand where `want` is expected.
    pub(crate) fn check(&self, cx: &mut Cx, e: &Expr, want: &Type) {
        self.deeper(|| self.check_node(cx, e, want));
    }

    fn check_node(&self, cx: &mut Cx, e: &Expr, want: &Type) {
        let inner = plain(want);
        match (&e.node, inner) {
            (Node::If(c, a, b), _) => {
                self.check(cx, c, &Type::Bool);
                self.check(cx, a, want);
                self.check(cx, b, want);
                return;
            }
            (Node::Lit(Value::Word(w)), _) => {
                let ok = match words_of(want) {
                    Words::Open => true,
                    Words::Closed(list) => list.contains(w),
                    Words::None => false,
                };
                let named = match inner {
                    Type::Material => MATERIALS.contains(&&**w),
                    Type::Selector => &**w == "all",
                    _ => false,
                };
                if !ok && !named {
                    self.wrong_word(cx, e, w, want);
                }
                return;
            }
            (Node::Lit(Value::Text(_)), _) if self.quoted_word(cx, e, want) => return,
            _ if zero(e) && takes_zero(inner) => return,
            (Node::List(v), Type::List(t)) => {
                v.iter().for_each(|a| self.check(cx, a, t));
                return;
            }
            (
                Node::Comp {
                    body,
                    var,
                    over,
                    filter,
                },
                Type::List(t),
            ) => {
                self.comprehension(cx, var, over, filter.as_deref(), |c, cx| {
                    c.check(cx, body, t);
                });
                return;
            }
            (Node::Tuple(v), Type::Tuple(t)) if v.len() == t.len() => {
                v.iter().zip(t).for_each(|(a, t)| self.check(cx, a, t));
                return;
            }
            (Node::Tuple(v), Type::Tuple(t)) => {
                let (n, want) = (v.len(), t.len());
                let message = format!("this takes a tuple of {want}, and here are {n}");
                cx.report(codes::E_TYPE, e, message, None);
                return;
            }
            (Node::Tuple(v), Type::Vec | Type::Point) if v.len() <= 3 => {
                v.iter().for_each(|a| self.check(cx, a, &Type::Length));
                return;
            }
            (Node::Tuple(v), Type::Pos) if v.len() == 2 => {
                let [u, h] = v.as_slice() else { return };
                self.check(cx, u, &Type::Pos);
                match self.infer(cx, h) {
                    Some(t) if !zero(h) && t != Type::Percent => {
                        self.accept(cx, h, &t, &Type::Length)
                    }
                    _ => {}
                }
                return;
            }
            (Node::Record(v), Type::Record(fields)) => {
                self.record(cx, e, v, fields);
                return;
            }
            // `center + 1.2m`, and `2m + 10cm` where a position is expected.
            (Node::Binary(BinOp::Add | BinOp::Sub, a, b), Type::Pos)
                if matches!(&a.node, Node::Lit(Value::Word(_))) =>
            {
                self.check(cx, a, inner);
                self.check(cx, b, &Type::Length);
                return;
            }
            _ => {}
        }
        if let Some(have) = self.infer(cx, e) {
            self.accept(cx, e, &have, want);
        }
    }

    /// The fields of a record in braces.
    fn record(&self, cx: &mut Cx, e: &Expr, v: &[(Sym, Expr)], fields: &[(Sym, Type)]) {
        for (k, a) in v {
            let known = self.entry_type(cx, fields, k);
            if known.is_none() && !fields.is_empty() {
                let names: Vec<Sym> = fields.iter().map(|(k, _)| k.clone()).collect();
                let message = format!(
                    "`{}` has no entry `{k}`; it has {}",
                    cx.key(),
                    quoted(&names)
                );
                let near = nearest(k, names.iter().map(|n| &**n));
                let fixes: Vec<Fix> = near
                    .iter()
                    .filter_map(|n| self.name_fix(cx, e, k, n, format!("write `{n}`")))
                    .collect();
                cx.report(codes::W_PARAM_UNKNOWN, a, message, fixes);
            }
            let was = std::mem::replace(&mut cx.open, fields.is_empty());
            match known {
                Some(t) => self.check(cx, a, &t),
                None => {
                    self.infer(cx, a);
                }
            }
            cx.open = was;
        }
    }

    /// The type of the entry `key` of a record: a declared one, or in `edges: { north: { top: … } }` that of the kind's
    /// own parameter, which the entry replaces along one edge (6.2, 8.2).
    pub(crate) fn entry_type(&self, cx: &Cx, fields: &[(Sym, Type)], key: &str) -> Option<Type> {
        if let Some((_, t)) = fields.iter().find(|(k, _)| &**k == key) {
            return Some(t.clone());
        }
        if !cx.open || cx.key() != "edges" {
            return None;
        }
        let kind = self.kind_of(self.names.get(cx.at.record)?)?;
        let own = self.param_names(&kind).iter().any(|p| &**p == key);
        self.param(&kind, key).filter(|_| own)
    }

    fn comprehension(
        &self,
        cx: &mut Cx,
        var: &Sym,
        over: &Expr,
        filter: Option<&Expr>,
        body: impl FnOnce(&Checker<'d>, &mut Cx),
    ) {
        let item = match self.infer(cx, over) {
            Some(Type::Range) => Some(Type::Int),
            Some(Type::List(t)) => Some(*t),
            Some(t) => {
                let message = format!(
                    "`for … in` runs over a range or a list, and this is {}",
                    self.say(&t)
                );
                cx.report(codes::E_TYPE, over, message, None);
                None
            }
            None => None,
        };
        cx.locals.push((var.clone(), item));
        if let Some(f) = filter {
            self.check(cx, f, &Type::Bool);
        }
        body(self, cx);
        cx.locals.pop();
    }

    /// `shape: "gable"`. False when no word is wanted here.
    fn quoted_word(&self, cx: &mut Cx, e: &Expr, want: &Type) -> bool {
        let Node::Lit(v) = &e.node else {
            return false;
        };
        let text = plain_text(v);
        let words = match words_of(want) {
            Words::None => return false,
            Words::Open => Vec::new(),
            // `Text | none` takes the text.
            Words::Closed(_) if *plain(want) == Type::Text => return false,
            Words::Closed(w) => w,
        };
        let fits = words.is_empty() || words.iter().any(|w| **w == *text);
        let near = nearest(&text, words.iter().map(|w| &**w));
        let word = if fits {
            Some(text.clone())
        } else {
            near.into_iter().next()
        };
        let fix = word.and_then(|w| self.rewrite(cx, e, &w, format!("write `{w}`")));
        let message = if words.is_empty() {
            format!("a word is written without quotes: `{text}`")
        } else {
            format!(
                "\"{text}\" is a text, and this takes a word without quotes: {}",
                quoted(&words)
            )
        };
        cx.report(codes::E_ENUM_QUOTED, e, message, fix);
        true
    }

    /// A word where it means nothing.
    fn wrong_word(&self, cx: &mut Cx, e: &Expr, word: &str, want: &Type) {
        let id = cx.at.record;
        // `through: none` (9.5): the word belongs to another parameter.
        if word == "none" && matches!(cx.key(), "through" | "under") && self.whole_field(cx, e) {
            let (key, other) = if cx.key() == "through" {
                ("through", "under")
            } else {
                ("under", "through")
            };
            let r = self.names.get(id);
            let kind = r.and_then(|r| self.kind_of(r));
            let free = r.is_some_and(|r| text_of(r, "automatic").is_none());
            let takes = kind.is_some_and(|k| self.param(&k, "automatic").is_some());
            let fix = (free && takes).then(|| Fix {
                title: format!("write `automatic: {other}`"),
                ops: vec![
                    set_field(id, key, None),
                    set_field(id, "automatic", Some(other.into())),
                ],
            });
            let message = format!(
                "`{key}` lists blocks and does not take `none`; what a block does by itself is said by `automatic`"
            );
            cx.report(codes::E_TYPE, e, message, fix);
            return;
        }
        let message = match words_of(want) {
            Words::Closed(w) if !w.is_empty() => {
                format!("`{word}` is none of {}", quoted(&w))
            }
            _ => format!(
                "this takes {}, and `{word}` is a word that means nothing here",
                self.say(want)
            ),
        };
        cx.report(codes::E_TYPE, e, message, None);
    }

    /// The expression is all of its field.
    fn whole_field(&self, cx: &Cx, e: &Expr) -> bool {
        let count = self.source(cx).map_or(0, |s| pieces(s).len());
        cx.peeking == 0 && e.tokens.0 == 0 && count > 0 && e.tokens.1 as usize == count
    }

    /// Reports `have` where it does not fit `want`.
    fn accept(&self, cx: &mut Cx, e: &Expr, have: &Type, want: &Type) {
        if self.fits(cx, e, have, want) {
            return;
        }
        self.mismatch(cx, e, have, want);
    }

    /// The conversions of 2.2, and the widenings of the parameter tables.
    fn fits(&self, cx: &Cx, e: &Expr, have: &Type, want: &Type) -> bool {
        use Type::*;
        if have == want {
            return true;
        }
        let same = |a: &Type, b: &Type| self.fits(cx, e, a, b);
        match (have, want) {
            (Or(t, w), Or(u, x)) => same(t, u) && w.iter().all(|w| x.contains(w)),
            (Enum(w), Or(t, x)) => w.iter().all(|w| x.contains(w)) || same(have, t),
            (_, Or(t, _)) => same(have, t),
            (Or(t, w), _) => same(t, want) && w.is_empty(),
            (Enum(w), Enum(x)) => w.iter().all(|w| x.contains(w)),
            (Int, Number) => true,
            (Length | Elev | Level | Height, Height) => true,
            (Level | Height, Elev) => true,
            (Ratio | Angle, Slope) | (Ratio, Scale) => true,
            (Vec | Anchor(_), Point) => true,
            (Angle, Dir) => cx.key() != "facing",
            (Length | Vec, Pos) => true,
            (Text, Asset) => true,
            (Block(_) | Level | Material, Block(None)) => true,
            (Anchor(AnchorClass::Face), Block(None)) => cx.key() == "on",
            (Block(None), Block(_)) => true,
            (Level, Block(Some(KindRef::Builtin(k)))) => &**k == "level",
            (Material, Block(Some(KindRef::Builtin(k)))) => &**k == "material",
            (Block(_) | Level, Selector) => true,
            (Block(_), Anchor(AnchorClass::Face)) => self.one_face(e) || (cx.key() == "in" && self.is_floor(e)),
            (List(t), List(u)) => same(t, u),
            (t, List(u)) if matches!(**u, Block(_)) => same(t, u),
            (Tuple(v), Tuple(w)) => v.len() == w.len() && v.iter().zip(w).all(|(a, b)| same(a, b)),
            (Vec, Tuple(w)) => matches!(w.len(), 2 | 3) && w.iter().all(|t| *t == Length),
            (Tuple(v), Pos) => {
                matches!(v.as_slice(), [u, h] if same(u, &Pos) && matches!(h, Length | Percent))
            }
            (Record(_), Record(w)) if w.is_empty() => true,
            (Record(v), Record(w)) => v.iter().all(|(k, t)| {
                let found = w.iter().find(|(n, _)| n == k);
                found.is_some_and(|(_, u)| same(t, u))
            }),
            _ => false,
        }
    }

    /// `in partition`: a block of one segment stands for its face (4.3). What is not known here is left to the engine.
    fn one_face(&self, e: &Expr) -> bool {
        let Some(id) = target(e) else {
            return true;
        };
        let known = self.edges_of(id, 0);
        let kind = self.names.get(id).and_then(|r| self.kind_of(r));
        match known {
            Some(edges) => edges.count == 1,
            None => kind.is_some_and(|k| matches!(k, KindRef::Builtin(k) if self.has_edges(&k))),
        }
    }

    /// "`opening in deck at (…)`" (8.3): a floor stands for its top.
    fn is_floor(&self, e: &Expr) -> bool {
        let kind = target(e).and_then(|id| self.kind_of(self.names.get(id)?));
        kind.and_then(|k| self.class_of(&k)).is_some_and(|c| &*c == "floor")
    }

    fn has_edges(&self, kind: &str) -> bool {
        use crate::kinds::AnchorName::PerEdge;
        let schema = self.schema(kind);
        schema.is_some_and(|s| s.anchors.iter().any(|a| a.name == PerEdge))
    }

    fn mismatch(&self, cx: &mut Cx, e: &Expr, have: &Type, want: &Type) {
        use Type::*;
        // A block in a loop, named from outside it.
        if let (Node::Ref(p), List(item)) = (&e.node, have) {
            let mut quiet = self.cx(cx.at.record, cx.key(), true);
            quiet.locals.clone_from(&cx.locals);
            let at = self.path(&mut quiet, e, p).1;
            if at.given < at.need && self.fits(cx, e, innermost(item), want) {
                self.too_few(cx, e, &at);
                return;
            }
        }
        let inner = plain(want);
        let takes = |cx: &Cx| format!("`{}` takes {}", cx.key(), self.say(want));
        match (have, inner) {
            (Number | Int, Length | Height | Elev | Pos | Point | Angle | Area) => {
                self.unit_missing(cx, e, inner);
            }
            (Elev | Height | Level, Length | Pos) => {
                let height = cx.key() == "height" && self.whole_field(cx, e);
                let kind = self.names.get(cx.at.record).and_then(|r| self.kind_of(r));
                let top = kind.is_some_and(|k| self.param(&k, "top").is_some());
                let own = self.names.get(cx.at.record);
                let top = top && own.is_some_and(|r| text_of(r, "top").is_none());
                let text = self.source(cx).filter(|_| height && top);
                let fix = text.map(|t| Fix {
                    title: "write it as `top`".into(),
                    ops: vec![
                        set_field(cx.at.record, "height", None),
                        set_field(cx.at.record, "top", Some(t.into())),
                    ],
                });
                let what = self.name_of(e);
                let message = format!(
                    "this takes a length, and {what} is an elevation; the difference of two elevations is a length"
                );
                cx.report(codes::E_TYPE_ELEV, e, message, fix);
            }
            (Number, Slope | Scale) | (Int, Slope | Scale) => {
                let ratio = match &e.node {
                    Node::Binary(BinOp::Div, a, b) => match (count(a), count(b)) {
                        (Some(a), Some(b)) => Some(format!("{a}:{b}")),
                        _ => None,
                    },
                    _ => None,
                };
                let fix = ratio.and_then(|r| self.rewrite(cx, e, &r, format!("write `{r}`")));
                let example = if *inner == Slope { "9:12" } else { "1:50" };
                let message = format!(
                    "this takes {}, which is written as a ratio: `{example}`",
                    self.say(inner)
                );
                cx.report(codes::E_TYPE, e, message, fix);
            }
            (Angle, Dir) => {
                let id = cx.at.record;
                let r = self.names.get(id);
                let kind = r.and_then(|r| self.kind_of(r));
                let takes = kind.is_some_and(|k| self.param(&k, "rotated").is_some());
                let free = r.is_some_and(|r| text_of(r, "rotated").is_none());
                let whole = self.source(cx).filter(|_| self.whole_field(cx, e));
                let whole = whole.filter(|_| takes && free);
                let fix = whole.map(|t| Fix {
                    title: format!("write `rotated {t}`"),
                    ops: vec![
                        set_field(id, "facing", None),
                        set_field(id, "rotated", Some(t.into())),
                    ],
                });
                let hint = if takes {
                    "; an angle is given with `rotated`"
                } else {
                    ""
                };
                let message =
                    format!("`facing` takes a direction, such as `north` or `toward(p)`{hint}");
                cx.report(codes::E_TYPE, e, message, fix);
            }
            (Block(_), Anchor(AnchorClass::Face)) => self.which_face(cx, e),
            _ => {
                let message = format!("{}, and this is {}", takes(cx), self.say(have));
                cx.report(codes::E_TYPE, e, message, None);
            }
        }
    }

    /// `door in partition`, where the wall has more faces than one.
    fn which_face(&self, cx: &mut Cx, e: &Expr) {
        let edges = target(e).and_then(|id| self.edges_of(id, 0));
        let names = edges.map(|e| e.names()).unwrap_or_default();
        let what = self.name_of(e);
        let title = |n: &Sym| format!("write `{what}.{n}`").replace('`', "");
        let fixes: Vec<Fix> = names
            .iter()
            .take(8)
            .filter_map(|n| {
                let new = format!("{}.{n}", self.source_of(cx, e)?);
                self.rewrite(cx, e, &new, title(n))
            })
            .collect();
        let message = if names.is_empty() {
            format!("this takes a face, and {what} is a block: name one of its faces")
        } else {
            format!(
                "this takes one face, and {what} has {}: {}",
                names.len(),
                quoted(&names)
            )
        };
        cx.report(codes::E_ANCHOR, e, message, fixes);
    }

    /// The stored text of an expression.
    fn source_of(&self, cx: &Cx, e: &Expr) -> Option<String> {
        let all = pieces(self.source(cx)?);
        let own = all.get(e.tokens.0 as usize..e.tokens.1 as usize)?;
        Some(spell(own, &Default::default(), false))
    }

    /// What a message calls an expression: the name in it, when it is one.
    fn name_of(&self, e: &Expr) -> String {
        let name = target(e).and_then(|id| self.names.get(id)?.name.clone());
        name.map_or_else(|| "this".into(), |n| format!("`{n}`"))
    }

    /// "A bare `3.5` where a length is expected is error `E-UNIT-MISSING`" (2.2).
    fn unit_missing(&self, cx: &mut Cx, e: &Expr, want: &Type) {
        let unit = match want {
            Type::Angle => "deg",
            Type::Area => "",
            _ => self.unit(),
        };
        let bare = match &e.node {
            Node::Unary(UnOp::Neg, a) => a,
            _ => e,
        };
        let literal = matches!(bare.node, Node::Lit(Value::Int(_) | Value::Number(_)));
        let text = self
            .source_of(cx, bare)
            .filter(|_| literal && !unit.is_empty());
        let new = text.map(|t| format!("{t}{unit}"));
        let fix = new
            .as_ref()
            .and_then(|n| self.rewrite(cx, bare, n, format!("write `{n}`")));
        let hint = match &new {
            Some(n) => format!(": `{n}`"),
            None => String::new(),
        };
        let what = match want {
            Type::Angle => "an angle has a unit",
            Type::Area => "an area is the product of two lengths",
            _ => "a length has a unit",
        };
        let message = format!("this is a bare number, and {what}{hint}");
        cx.report(codes::E_UNIT_MISSING, e, message, fix);
    }

    /// The unit of the document, for fixes.
    fn unit(&self) -> &'static str {
        let document = |k: &RecordKind| matches!(k, RecordKind::Block(KindRef::Builtin(k)) if &**k == "document");
        let mut found = self.names.children(None).filter(|r| document(&r.kind));
        match found.next().and_then(|r| text_of(r, "units")) {
            Some("imperial") => "ft",
            _ => "m",
        }
    }

    // ---- By itself ----

    /// The type of an expression. None when it cannot be known.
    pub(crate) fn infer(&self, cx: &mut Cx, e: &Expr) -> Option<Type> {
        self.deeper(|| self.infer_node(cx, e)).flatten()
    }

    fn infer_node(&self, cx: &mut Cx, e: &Expr) -> Option<Type> {
        match &e.node {
            // Among parameters that are not known a word can be anything.
            Node::Lit(Value::Word(w)) if cx.open && !constant(w) => None,
            Node::Lit(v) => literal(v),
            Node::Len(_) => Some(Type::Length),
            Node::Invalid(_) => {
                let message = "this text is no expression of the language";
                cx.report(codes::E_EXPR_STORED, e, message.into(), None);
                None
            }
            Node::Ref(p) => self.infer_ref(cx, e, p),
            Node::Unary(UnOp::Not, a) => {
                self.logic(cx, a);
                match self.peek(cx, a) {
                    Some(Type::Selector) => Some(Type::Selector),
                    _ => Some(Type::Bool),
                }
            }
            Node::Unary(UnOp::Neg, a) => {
                let t = worth(self.infer(cx, a)?);
                match t {
                    Type::Elev => {
                        let message = "an elevation has no negative: only a length has";
                        cx.report(codes::E_TYPE_ELEV, a, message.into(), None);
                        None
                    }
                    Type::Ratio => self.ambiguous(cx, a),
                    t if dimension(&t) || t == Type::Vec => Some(t),
                    t => {
                        let message = format!(
                            "`-` takes a number or a quantity, and this is {}",
                            self.say(&t)
                        );
                        cx.report(codes::E_TYPE, a, message, None);
                        None
                    }
                }
            }
            Node::Binary(op, a, b) => self.binary(cx, e, *op, a, b),
            Node::Range(a, b) => {
                self.check(cx, a, &Type::Int);
                self.check(cx, b, &Type::Int);
                Some(Type::Range)
            }
            Node::Call { callee, args } => match callee {
                Callee::Builtin(name) => self.call(cx, e, name, args),
                Callee::Let(id) => self.call_let(cx, e, *id, args),
            },
            Node::Method { recv, name, args } => self.method(cx, e, recv, name, args),
            Node::If(c, a, b) => {
                self.check(cx, c, &Type::Bool);
                let (t, u) = (self.infer(cx, a), self.infer(cx, b));
                self.common(cx, &[(a, t?), (b, u?)], "the two arms of an `if`")
            }
            Node::Tuple(v) => {
                let types: Vec<Option<Type>> = v.iter().map(|a| self.infer(cx, a)).collect();
                let long = |(a, t): (&Expr, &Option<Type>)| *t == Some(Type::Length) || zero(a);
                if v.len() <= 3 && v.iter().zip(&types).all(long) {
                    return Some(Type::Vec);
                }
                types.into_iter().collect::<Option<_>>().map(Type::Tuple)
            }
            Node::List(v) => {
                let types: Vec<Option<Type>> = v.iter().map(|a| self.infer(cx, a)).collect();
                let types: Option<Vec<Type>> = types.into_iter().collect();
                let items: Vec<(&Expr, Type)> = v.iter().zip(types?).collect();
                if items.is_empty() {
                    return None;
                }
                self.common(cx, &items, "the items of a list").map(list)
            }
            Node::Record(v) if cx.open => {
                self.record(cx, e, v, &[]);
                Some(OPEN)
            }
            Node::Record(v) => {
                let mut out = Vec::with_capacity(v.len());
                let was = std::mem::replace(&mut cx.open, true);
                for (k, a) in v {
                    out.push(self.infer(cx, a).map(|t| (k.clone(), t)));
                }
                cx.open = was;
                Some(Type::Record(
                    out.into_iter().collect::<Option<_>>().unwrap_or_default(),
                ))
            }
            Node::Comp {
                body,
                var,
                over,
                filter,
            } => {
                let mut item = None;
                self.comprehension(cx, var, over, filter.as_deref(), |c, cx| {
                    item = c.infer(cx, body);
                });
                item.map(list)
            }
        }
    }

    fn infer_ref(&self, cx: &mut Cx, e: &Expr, p: &RefPath) -> Option<Type> {
        let at = self.path(cx, e, p).1;
        if let (RefRoot::Record(id), []) = (&p.root, p.steps.as_slice()) {
            let r = self.names.get(*id)?;
            let name = r.name.as_deref().unwrap_or("this");
            let message = match &r.kind {
                RecordKind::Define => {
                    format!("`{name}` is a definition: a block is made of it, and it has no value")
                }
                RecordKind::Let if is_function(r) => {
                    let args: Vec<String> = arguments(r).iter().map(|a| a.to_string()).collect();
                    format!(
                        "`{name}` is a function: write `{name}({})`",
                        args.join(", ")
                    )
                }
                _ => return at.whole(),
            };
            cx.report(codes::E_TYPE, e, message, None);
            return None;
        }
        at.whole()
    }

    /// One type for several expressions. A bare zero takes the type of the others.
    fn common(&self, cx: &mut Cx, items: &[(&Expr, Type)], what: &str) -> Option<Type> {
        let mut out: Option<Type> = None;
        for (e, t) in items {
            let Some(was) = &out else {
                out = Some(t.clone());
                continue;
            };
            let first = items.first().map_or(*e, |(f, _)| *f);
            if zero(e) && takes_zero(was) || self.fits(cx, e, t, was) {
                continue;
            }
            let zeros = || items.iter().take_while(|(x, _)| !std::ptr::eq(*x, *e));
            if self.fits(cx, first, was, t) || takes_zero(t) && zeros().all(|(x, _)| zero(x)) {
                out = Some(t.clone());
                continue;
            }
            out = match (was, t) {
                (Type::Enum(a), Type::Enum(b)) => {
                    let mut all = a.clone();
                    all.extend(b.iter().filter(|w| !a.contains(w)).cloned());
                    Some(Type::Enum(all))
                }
                (Type::Enum(w), t) | (t, Type::Enum(w)) => {
                    Some(Type::Or(Box::new(t.clone()), w.clone()))
                }
                (Type::Block(_), Type::Block(_)) => Some(Type::Block(None)),
                (Type::Anchor(_) | Type::Point | Type::Vec, Type::Anchor(_) | Type::Point) => {
                    Some(Type::Point)
                }
                (Type::Record(_), Type::Record(_)) => Some(OPEN),
                (Type::Length, Type::Pos) | (Type::Pos, Type::Length) => Some(Type::Pos),
                _ => {
                    let (a, b) = (self.say(was), self.say(t));
                    let message = format!("{what} have one type, and here are {a} and {b}");
                    self.unlike(cx, e, was, t, message);
                    return None;
                }
            };
        }
        out
    }

    /// Reports two types that should be the same.
    fn unlike(&self, cx: &mut Cx, e: &Expr, a: &Type, b: &Type, message: String) {
        use Type::*;
        let quantity = |t: &Type| matches!(t, Length | Elev | Area | Angle);
        let (a, b) = (&worth(a.clone()), &worth(b.clone()));
        let code = match (a, b) {
            (Ratio, _) | (_, Ratio) => codes::E_TYPE_AMBIGUOUS,
            (Length, Elev) | (Elev, Length) => codes::E_TYPE_ELEV,
            (a, b) if number(a) && quantity(b) || quantity(a) && number(b) => codes::E_UNIT_MISSING,
            _ => codes::E_TYPE,
        };
        cx.report(code, e, message, None);
    }

    fn ambiguous(&self, cx: &mut Cx, e: &Expr) -> Option<Type> {
        let message = "a ratio in arithmetic could be a slope or a number: write `angle(…)` of it, or a number";
        cx.report(codes::E_TYPE_AMBIGUOUS, e, message.into(), None);
        None
    }

    // ---- Operators ----

    /// An operand of `and`, `or` or `not`: a condition, or a selector.
    fn logic(&self, cx: &mut Cx, e: &Expr) {
        if let Some(t) = self.infer(cx, e) {
            if !matches!(t, Type::Bool | Type::Selector) {
                let message = format!("this takes true or false, and this is {}", self.say(&t));
                cx.report(codes::E_TYPE, e, message, None);
            }
        }
    }

    fn binary(&self, cx: &mut Cx, e: &Expr, op: BinOp, a: &Expr, b: &Expr) -> Option<Type> {
        use BinOp::*;
        if matches!(op, And | Or) {
            self.logic(cx, a);
            self.logic(cx, b);
            let selector = |t: Option<Type>| t == Some(Type::Selector);
            let selects = selector(self.peek(cx, a)) || selector(self.peek(cx, b));
            return Some(if selects { Type::Selector } else { Type::Bool });
        }
        if matches!(op, Eq | Ne | Lt | Le | Gt | Ge) {
            let (t, u) = (self.infer(cx, a), self.infer(cx, b));
            if let (Some(t), Some(u)) = (t, u) {
                self.compare(cx, op, (a, worth(t)), (b, worth(u)));
            }
            return Some(Type::Bool);
        }
        // A long sum leans to the left: it is walked here and not by recursion.
        let mut spine = vec![(e, op, a, b)];
        let mut first = a;
        while let Node::Binary(op @ (Add | Sub | Mul | Div | Inter), a, b) = &first.node {
            spine.push((first, *op, a, b));
            first = a;
        }
        let mut ty = self.infer(cx, first);
        for (e, op, a, b) in spine.into_iter().rev() {
            let u = self.infer(cx, b);
            ty = match (ty, u) {
                (Some(t), Some(u)) => self.arithmetic(cx, e, op, (a, worth(t)), (b, worth(u))),
                _ => None,
            };
        }
        ty
    }

    fn arithmetic(
        &self,
        cx: &mut Cx,
        e: &Expr,
        op: BinOp,
        (a, t): (&Expr, Type),
        (b, u): (&Expr, Type),
    ) -> Option<Type> {
        use BinOp::*;
        // A bare zero beside a quantity has its dimension.
        let (t, u) = match (t, u) {
            (_, u) if zero(a) && !number(&u) && takes_zero(&u) && matches!(op, Add | Sub) => {
                let t = if u == Type::Elev {
                    Type::Length
                } else {
                    u.clone()
                };
                (t, u)
            }
            (t, _) if zero(b) && !number(&t) && takes_zero(&t) && matches!(op, Add | Sub) => {
                let u = if matches!(t, Type::Elev | Type::Pos) {
                    Type::Length
                } else {
                    t.clone()
                };
                (t, u)
            }
            other => other,
        };
        if t == Type::Ratio {
            return self.ambiguous(cx, a);
        }
        if u == Type::Ratio {
            return self.ambiguous(cx, b);
        }
        let out = match op {
            Add | Sub => sum_type(op, &t, &u),
            Mul => product(&t, &u),
            Div => quotient(&t, &u),
            _ => match (&t, &u) {
                (Type::Shape, Type::Shape) => Some(Type::Shape),
                _ => None,
            },
        };
        if out.is_none() {
            self.bad_operands(cx, e, op, (a, &t), (b, &u));
        }
        out
    }

    fn bad_operands(
        &self,
        cx: &mut Cx,
        e: &Expr,
        op: BinOp,
        (a, t): (&Expr, &Type),
        (b, u): (&Expr, &Type),
    ) {
        use Type::*;
        let sign = match op {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            _ => "&",
        };
        let sum = matches!(op, BinOp::Add | BinOp::Sub);
        let long = |t: &Type| matches!(t, Length | Elev | Pos);
        if sum && number(t) && long(u) {
            return self.unit_missing(cx, a, &Length);
        }
        if sum && long(t) && number(u) {
            return self.unit_missing(cx, b, &Length);
        }
        let (x, y) = (self.say(t), self.say(u));
        if *t == Elev || *u == Elev {
            let message = if *t == Elev && *u == Elev && op == BinOp::Add {
                "two elevations cannot be added: their difference is a length".into()
            } else {
                format!("`{sign}` between {x} and {y} means nothing; an elevation takes a length added or taken away")
            };
            cx.report(codes::E_TYPE_ELEV, e, message, None);
            return;
        }
        let exponent = |t: &Type| match t {
            Number | Int | Percent | Slope => Some(0),
            Length => Some(1),
            Area => Some(2),
            _ => None,
        };
        let message = match (op, exponent(t), exponent(u)) {
            (BinOp::Mul, Some(m), Some(n)) if m + n > 2 => {
                format!("{x} times {y} is neither a length nor an area")
            }
            (BinOp::Div, Some(_), Some(_)) => {
                format!("{x} divided by {y} is neither a number, a length nor an area")
            }
            _ => format!("`{sign}` between {x} and {y} means nothing"),
        };
        cx.report(codes::E_TYPE, e, message, None);
    }

    /// "Comparison requires equal dimensions" (2.2).
    fn compare(&self, cx: &mut Cx, op: BinOp, (a, t): (&Expr, Type), (b, u): (&Expr, Type)) {
        use Type::*;
        // `self.style == "cased"`.
        for (e, text, other) in [(a, &t, &u), (b, &u, &t)] {
            let words = matches!(other, Enum(_) | Dir | Label);
            if *text == Text && words && matches!(e.node, Node::Lit(Value::Text(_))) {
                self.quoted_word(cx, e, other);
                return;
            }
        }
        if matches!(op, BinOp::Eq | BinOp::Ne) {
            let zeros = zero(a) && takes_zero(&u) || zero(b) && takes_zero(&t);
            let words = |t: &Type| matches!(t, Enum(_));
            let block = |t: &Type| matches!(t, Block(_));
            if zeros || words(&t) && words(&u) || block(&t) && block(&u) {
                return;
            }
            // Neither side comes first: what one can be read as, the other can.
            let fits = self.fits(cx, a, &t, &u) || self.fits(cx, b, &u, &t);
            if fits && similar(&t, &u) {
                return;
            }
        } else {
            let zeros = zero(a) && takes_zero(&u) || zero(b) && takes_zero(&t);
            let both = dimension(&t) && (t == u || number(&t) && number(&u));
            if both || zeros {
                return;
            }
        }
        if number(&t) && matches!(u, Length | Elev | Angle | Area) {
            return self.unit_missing(cx, a, if u == Angle || u == Area { &u } else { &Length });
        }
        if number(&u) && matches!(t, Length | Elev | Angle | Area) {
            return self.unit_missing(cx, b, if t == Angle || t == Area { &t } else { &Length });
        }
        let same = t == u;
        let (x, y) = (self.say(&t), self.say(&u));
        let message = if same {
            format!("{x} has no order: it is equal or not")
        } else {
            format!("{x} and {y} cannot be compared")
        };
        self.unlike(cx, b, &t, &u, message);
    }

    // ---- Calls ----

    fn call(
        &self,
        cx: &mut Cx,
        e: &Expr,
        name: &str,
        args: &[(Option<Sym>, Expr)],
    ) -> Option<Type> {
        match funcs::signature(name)? {
            Signature::Fixed(specs, out) => {
                self.arguments(cx, e, name, specs, args);
                Some(out.ty())
            }
            Signature::Special => self.special(cx, e, name, args),
        }
    }

    /// Checks arguments against a signature.
    fn arguments(
        &self,
        cx: &mut Cx,
        e: &Expr,
        name: &str,
        specs: &'static [ArgSpec],
        args: &[(Option<Sym>, Expr)],
    ) {
        let mut place = 0;
        let mut seen: Vec<&Sym> = Vec::new();
        for (label, a) in args {
            let spec = funcs::argument(specs, label.as_deref(), place);
            place += usize::from(label.is_none());
            if let Some(l) = label {
                if seen.contains(&l) {
                    let message = format!("`{l}` is given twice");
                    cx.report(codes::E_TYPE, a, message, None);
                }
                seen.push(l);
            }
            let Some(spec) = spec else {
                let takes: Vec<Sym> = specs
                    .iter()
                    .filter_map(|s| s.label)
                    .map(Sym::from)
                    .collect();
                let message = match label {
                    Some(l) if takes.is_empty() => {
                        format!("`{name}` has no argument `{l}`: its arguments have no labels")
                    }
                    Some(l) => format!("`{name}` has no argument `{l}`; it has {}", quoted(&takes)),
                    None => {
                        let most = specs.iter().filter(|s| s.label.is_none()).count();
                        format!("`{name}` takes {most} arguments without a label at most")
                    }
                };
                cx.report(codes::E_TYPE, a, message, None);
                self.infer(cx, a);
                continue;
            };
            match spec.types {
                [one] => self.check(cx, a, &one.ty()),
                several => self.one_of(cx, a, several),
            }
        }
        let needed = |s: &&ArgSpec| s.label.is_none() && !s.optional;
        let least = specs.iter().filter(needed).count();
        if place < least {
            let message = format!("`{name}` takes {least} arguments, and here are {place}");
            cx.report(codes::E_TYPE, e, message, None);
        }
    }

    fn one_of(&self, cx: &mut Cx, e: &Expr, types: &[funcs::T]) {
        if let Node::Lit(Value::Word(w)) = &e.node {
            let word =
                |t: &funcs::T| matches!(words_of(&t.ty()), Words::Closed(l) if l.contains(w));
            if types.iter().any(word) {
                return;
            }
        }
        let Some(have) = self.infer(cx, e) else {
            return;
        };
        if types.iter().any(|t| self.fits(cx, e, &have, &t.ty())) {
            return;
        }
        let names: Vec<String> = types.iter().map(|t| self.say(&t.ty())).collect();
        let message = format!(
            "this takes {}, and this is {}",
            names.join(" or "),
            self.say(&have)
        );
        cx.report(codes::E_TYPE, e, message, None);
    }

    /// The functions whose type depends on their arguments (9.3).
    fn special(
        &self,
        cx: &mut Cx,
        e: &Expr,
        name: &str,
        args: &[(Option<Sym>, Expr)],
    ) -> Option<Type> {
        let paths = matches!(name, "poly" | "polyline");
        if let Some((Some(l), a)) = args.iter().find(|(l, _)| l.is_some() && !paths) {
            let message = format!("`{name}` has no argument `{l}`: its arguments have no labels");
            cx.report(codes::E_TYPE, a, message, None);
        }
        let given: Vec<&Expr> = args.iter().map(|(_, a)| a).collect();
        let (least, most) = match name {
            "min" | "max" | "poly" | "polyline" => (1, usize::MAX),
            "floor" | "ceil" | "round" => (1, 2),
            "clamp" | "lerp" => (3, 3),
            "mod" | "atan2" => (2, 2),
            _ => (1, 1),
        };
        if given.len() < least || given.len() > most {
            let takes = match (least, most) {
                (1, 1) => "one argument".to_string(),
                (1, 2) => "one argument or two".to_string(),
                (a, usize::MAX) => format!("at least {a}"),
                (a, _) => format!("{a} arguments"),
            };
            let message = format!("`{name}` takes {takes}, and here are {}", given.len());
            cx.report(codes::E_TYPE, e, message, None);
            given.iter().for_each(|a| {
                self.infer(cx, a);
            });
            return None;
        }
        match (name, given.as_slice()) {
            ("poly" | "polyline", [one]) => {
                match self.infer(cx, one) {
                    Some(Type::List(_)) => self.check(cx, one, &list(Type::Point)),
                    None => {}
                    Some(t) => {
                        let message = format!(
                            "`{name}` takes its points, or one list of them, and this is {}",
                            self.say(&t)
                        );
                        cx.report(codes::E_TYPE, one, message, None);
                    }
                }
                Some(Type::Path)
            }
            ("poly" | "polyline", _) => {
                given.iter().for_each(|a| self.check(cx, a, &Type::Point));
                Some(Type::Path)
            }
            ("min" | "max" | "abs" | "mod" | "clamp", v) => self.one_dimension(cx, name, v),
            ("lerp", [a, b, t]) => {
                if let Some(t_) = self.infer(cx, t) {
                    if !number(&t_) && t_ != Type::Percent {
                        self.mismatch_number(cx, t, &t_);
                    }
                }
                let ty = self.one_dimension(cx, name, &[a, b])?;
                Some(if ty == Type::Int { Type::Number } else { ty })
            }
            ("sum", [a]) => match self.infer(cx, a)? {
                Type::List(t) if *t == Type::Elev || *t == Type::Level => {
                    let message = "elevations cannot be added: their difference is a length";
                    cx.report(codes::E_TYPE_ELEV, a, message.into(), None);
                    None
                }
                Type::List(t) if dimension(&t) => Some(*t),
                t => {
                    let message = format!(
                        "`sum` takes a list of numbers or of one quantity, and this is {}",
                        self.say(&t)
                    );
                    cx.report(codes::E_TYPE, a, message, None);
                    None
                }
            },
            ("sqrt", [a]) => match self.infer(cx, a)? {
                t if number(&t) => Some(Type::Number),
                Type::Area => Some(Type::Length),
                t => {
                    let message = format!(
                        "`sqrt` takes a number or an area, and this is {}",
                        self.say(&t)
                    );
                    cx.report(codes::E_TYPE, a, message, None);
                    None
                }
            },
            ("floor" | "ceil" | "round", [a]) => {
                if let Some(t) = self.infer(cx, a).filter(|t| !number(t)) {
                    self.whole_number(cx, name, a, &t);
                }
                Some(Type::Int)
            }
            ("floor" | "ceil" | "round", v) => self.one_dimension(cx, name, v),
            ("atan2", v) => {
                self.one_dimension(cx, name, v);
                Some(Type::Angle)
            }
            ("len", [a]) => {
                if let Some(t) = self.infer(cx, a) {
                    if !matches!(t, Type::List(_)) {
                        let message = format!("`len` counts a list, and this is {}", self.say(&t));
                        cx.report(codes::E_TYPE, a, message, None);
                    }
                }
                Some(Type::Int)
            }
            ("index", [a]) => {
                let variable = match &a.node {
                    Node::Ref(p) if p.steps.is_empty() => match &p.root {
                        RefRoot::Local(_) | RefRoot::Missing(_) => true,
                        RefRoot::Record(id) => {
                            let r = self.names.get(*id);
                            r.is_none_or(|r| r.kind == RecordKind::For)
                        }
                        _ => false,
                    },
                    _ => false,
                };
                if !variable {
                    let message = "`index` takes the variable of a loop that stands round it";
                    cx.report(codes::E_TYPE, a, message.into(), None);
                }
                Some(Type::Int)
            }
            ("text", [a]) => {
                self.infer(cx, a);
                Some(Type::Text)
            }
            // The resolver has looked at the name.
            _ => Some(Type::Selector),
        }
    }

    fn mismatch_number(&self, cx: &mut Cx, e: &Expr, have: &Type) {
        let message = format!("this takes a number, and this is {}", self.say(have));
        cx.report(codes::E_TYPE, e, message, None);
    }

    /// `floor(run / 1.2)`: the length was meant to be divided by a length (9.5).
    fn whole_number(&self, cx: &mut Cx, name: &str, a: &Expr, t: &Type) {
        let divisor = match &a.node {
            Node::Binary(BinOp::Div, _, d) if *t == Type::Length => {
                let bare = matches!(d.node, Node::Lit(Value::Int(_) | Value::Number(_)));
                bare.then_some(&**d)
            }
            _ => None,
        };
        let new = divisor.and_then(|d| Some((d, self.source_of(cx, d)? + self.unit())));
        let fix = new
            .as_ref()
            .and_then(|(d, n)| self.rewrite(cx, d, n, format!("divide by `{n}`")));
        let message = match (divisor, t) {
            (Some(_), _) => format!(
                "a length divided by a number is a length, and `{name}` takes a number: divide by a length"
            ),
            (None, Type::Ratio) => {
                self.ambiguous(cx, a);
                return;
            },
            _ => format!(
                "`{name}` of {} would depend on its unit: give a step, as in `{name}(x, 1cm)`",
                self.say(t)
            ),
        };
        cx.report(codes::E_TYPE, a, message, fix);
    }

    /// Arguments that all have one dimension, which is the result's.
    fn one_dimension(&self, cx: &mut Cx, name: &str, args: &[&Expr]) -> Option<Type> {
        let mut items = Vec::with_capacity(args.len());
        let mut known = true;
        for a in args {
            let Some(t) = self.infer(cx, a).map(worth) else {
                known = false;
                continue;
            };
            if t == Type::Ratio {
                known = false;
                self.ambiguous(cx, a);
            } else if dimension(&t) {
                items.push((*a, t));
            } else {
                known = false;
                let message = format!(
                    "`{name}` takes numbers or quantities, and this is {}",
                    self.say(&t)
                );
                cx.report(codes::E_TYPE, a, message, None);
            }
        }
        if !known {
            return None;
        }
        // A bare number among lengths is a length without its unit.
        let long = items
            .iter()
            .any(|(_, t)| matches!(t, Type::Length | Type::Elev));
        let bare = items.iter().find(|(a, t)| long && number(t) && !zero(a));
        if let Some((a, _)) = bare {
            self.unit_missing(cx, a, &Type::Length);
            return None;
        }
        self.common(cx, &items, &format!("the arguments of `{name}`"))
    }

    /// The call of a `let` function. What its body makes of these arguments is reported at the call.
    fn call_let(
        &self,
        cx: &mut Cx,
        e: &Expr,
        id: RecordId,
        args: &[(Option<Sym>, Expr)],
    ) -> Option<Type> {
        let types: Vec<Option<Type>> = args.iter().map(|(_, a)| self.infer(cx, a)).collect();
        let r = self.names.get(id)?;
        let name = r.name.as_deref().unwrap_or("this");
        if !is_function(r) {
            let message = format!("`{name}` is no function, and only functions are called");
            cx.report(codes::E_TYPE, e, message, None);
            return None;
        }
        let names = arguments(r);
        if let Some((Some(l), a)) = args.iter().find(|(l, _)| l.is_some()) {
            let message = format!("the arguments of `{name}` have no labels; this one has `{l}`");
            cx.report(codes::E_TYPE, a, message, None);
        }
        if names.len() != args.len() {
            let message = format!(
                "`{name}` takes {} arguments ({}), and here are {}",
                names.len(),
                quoted(&names),
                args.len()
            );
            cx.report(codes::E_TYPE, e, message, None);
            return None;
        }
        let body = self.field_expr(id, keys::VALUE)?;
        let with = |types: &[Option<Type>]| {
            let mut inside = self.cx(id, keys::VALUE, true);
            inside.locals = names.iter().cloned().zip(types.iter().cloned()).collect();
            inside.peeking = cx.peeking;
            let ty = self.infer(&mut inside, &body);
            (ty, inside.diags)
        };
        let (ty, bad) = self.called(id, types, |types| {
            let (ty, diags) = with(types);
            if diags.is_empty() {
                return (ty, None);
            }
            let alone = with(&vec![None; names.len()]).1;
            (ty, diags.into_iter().find(|d| !alone.contains(d)))
        })?;
        if let Some(d) = bad {
            let message = format!("in `{name}`, with these arguments: {}", d.message);
            cx.report(d.code, e, message, None);
        }
        ty
    }

    fn method(
        &self,
        cx: &mut Cx,
        e: &Expr,
        recv: &Expr,
        name: &str,
        args: &[(Option<Sym>, Expr)],
    ) -> Option<Type> {
        let have = self.infer(cx, recv);
        if name == INDEX_METHOD {
            args.iter().for_each(|(_, a)| self.check(cx, a, &Type::Int));
            return match have? {
                Type::List(t) => Some(*t),
                t => {
                    let message = format!("{} is no list, and has no index", self.say(&t));
                    cx.report(codes::E_TYPE, recv, message, None);
                    None
                }
            };
        }
        let quiet = |cx: &mut Cx| {
            args.iter().for_each(|(_, a)| {
                self.infer(cx, a);
            });
        };
        match have {
            None => {
                quiet(cx);
                None
            }
            Some(Type::Path) if name == "edges" => {
                args.iter()
                    .for_each(|(_, a)| self.check(cx, a, &Type::Label));
                if args.is_empty() {
                    let message = "`edges` takes the labels of the edges to keep";
                    cx.report(codes::E_TYPE, e, message.into(), None);
                }
                Some(Type::Path)
            }
            Some(Type::Path) if funcs::method(name).is_some() => {
                let (specs, out) = funcs::method(name)?;
                self.arguments(cx, e, name, specs, args);
                Some(out.ty())
            }
            Some(Type::Block(_) | Type::Level) if name == "at" => {
                self.arguments(cx, e, name, FRAME_POINT, args);
                Some(Type::Point)
            }
            Some(t) if args.is_empty() => {
                let at = At {
                    block: target(recv),
                    ..At::of(t)
                };
                self.member(cx, e, at, name).0.whole()
            }
            Some(Type::List(t)) if matches!(*t, Type::Block(_)) => {
                quiet(cx);
                self.mismatch(cx, recv, &Type::List(t), &Type::Block(None));
                None
            }
            Some(t) => {
                quiet(cx);
                let message = format!("{} has no method `{name}`", self.say(&t));
                cx.report(codes::E_TYPE, e, message, None);
                None
            }
        }
    }

    // ---- Words for people ----

    /// `a wall`, `an elevation`.
    pub(crate) fn kind_said(&self, k: &KindRef) -> String {
        let name = self.kind_name(k);
        let vowel = name.starts_with(['a', 'e', 'i', 'o', 'u']);
        format!("{} {name}", if vowel { "an" } else { "a" })
    }

    /// A type in a message.
    pub(crate) fn say(&self, t: &Type) -> String {
        use Type::*;
        let plain = match t {
            Number => "a number",
            Int => "a whole number",
            Bool => "true or false",
            Text => "a text",
            Color => "a colour",
            Percent => "a percentage",
            Ratio => "a ratio",
            Length => "a length",
            Area => "an area",
            Elev => "an elevation",
            Height => "a height (an elevation, or a length up from the base)",
            Angle => "an angle",
            Slope => "a slope",
            Scale => "a scale",
            Dir => "a direction",
            Vec => "an offset",
            Point => "a point",
            Path => "a path",
            Plane => "a plane",
            Shape => "a shape",
            Pos => "a position on a face",
            Asset => "an asset",
            Label => "an edge label",
            Level => "a level",
            Block(None) => "a block",
            Anchor(AnchorClass::Point) => "a point of a block",
            Anchor(AnchorClass::Edge) => "an edge of a block",
            Anchor(AnchorClass::Face) => "a face",
            Material => "a material",
            Selector => "a selection of blocks",
            Range => "a range",
            Record(_) => "a record `{ … }`",
            Enum(w) => {
                return match w.as_slice() {
                    [one] => format!("the word `{one}`"),
                    _ => format!("one of the words {}", quoted(w)),
                }
            }
            Block(Some(k)) => {
                return self.kind_said(k);
            }
            List(t) => return format!("a list, each item {}", self.say(t)),
            Tuple(v) => {
                let items: std::vec::Vec<String> = v.iter().map(|t| self.say(t)).collect();
                return format!("a tuple ({})", items.join(", "));
            }
            Or(t, w) => return format!("{} or {}", self.say(t), self.say(&words_type(w))),
        };
        plain.into()
    }
}

fn words_type(w: &[Sym]) -> Type {
    words(&w.iter().map(|w| &**w).collect::<Vec<_>>())
}

fn innermost(t: &Type) -> &Type {
    match t {
        Type::List(t) => innermost(t),
        t => t,
    }
}

/// The record that a bare reference names.
fn target(e: &Expr) -> Option<RecordId> {
    match &e.node {
        Node::Ref(p) if p.steps.is_empty() => match p.root {
            RefRoot::Record(id) => Some(id),
            _ => None,
        },
        _ => None,
    }
}

/// A plain number, as it is written.
fn count(e: &Expr) -> Option<String> {
    matches!(e.node, Node::Lit(Value::Int(_) | Value::Number(_))).then(|| expr_text(e))
}

fn plain_text(v: &Value) -> String {
    match v {
        Value::Text(parts) => parts
            .iter()
            .map(|p| match p {
                crate::value::TextPart::Lit(s) => s.as_str(),
                _ => "",
            })
            .collect(),
        _ => String::new(),
    }
}

/// "Comparison requires equal dimensions" (2.2). `fits` also reads an angle as a slope or a direction and a length as a
/// position, for the places that take one; two values of those types are not alike.
fn similar(t: &Type, u: &Type) -> bool {
    let apart = |t: &Type, u: &Type| {
        matches!(
            (t, u),
            (Type::Angle, Type::Slope | Type::Dir) | (Type::Length, Type::Pos)
        )
    };
    !apart(t, u) && !apart(u, t)
}

fn literal(v: &Value) -> Option<Type> {
    Some(match v {
        Value::Int(_) => Type::Int,
        Value::Number(_) => Type::Number,
        Value::Bool(_) => Type::Bool,
        Value::Color(_) => Type::Color,
        Value::Text(_) => Type::Text,
        Value::Percent(_) => Type::Percent,
        Value::Ratio(..) => Type::Ratio,
        Value::Angle(_) => Type::Angle,
        Value::Word(w) => match &**w {
            "center" => Type::Pos,
            "all" => Type::Selector,
            w if MATERIALS.contains(&w) => Type::Material,
            _ => Type::Enum(vec![w.clone()]),
        },
        _ => return None,
    })
}

/// `a + b` and `a - b` (2.2, 9.3).
fn sum_type(op: BinOp, a: &Type, b: &Type) -> Option<Type> {
    use Type::*;
    let plus = op == BinOp::Add;
    Some(match (a, b) {
        (Int, Int) => Int,
        (a, b) if number(a) && number(b) => Number,
        (Length, Length) => Length,
        (Area, Area) => Area,
        (Angle, Angle) => Angle,
        (Percent, Percent) => Percent,
        (Slope, Slope) => Slope,
        (Elev, Length) => Elev,
        (Length, Elev) if plus => Elev,
        (Elev, Elev) if !plus => Length,
        (Point, Vec) => Point,
        (Point, Point) if !plus => Vec,
        (Vec, Vec) => Vec,
        (Pos, Length) => Pos,
        (Shape, Shape) => Shape,
        (Path, Path) if plus => Path,
        (Text, Text) if plus => Text,
        _ => return None,
    })
}

fn scaled(t: &Type) -> bool {
    use Type::*;
    matches!(t, Length | Area | Angle | Percent | Slope | Vec)
}

fn product(a: &Type, b: &Type) -> Option<Type> {
    use Type::*;
    Some(match (a, b) {
        (Int, Int) => Int,
        (a, b) if number(a) && number(b) => Number,
        (Slope, Length) | (Length, Slope) => Length,
        (Length, Length) => Area,
        // "`Percent * T` is a `T`" (2.2), so half of a number is a number.
        (Percent, n) | (n, Percent) if number(n) => Number,
        (n, t) | (t, n) if number(n) && scaled(t) => t.clone(),
        (Percent, t) | (t, Percent) if scaled(t) => t.clone(),
        _ => return None,
    })
}

fn quotient(a: &Type, b: &Type) -> Option<Type> {
    use Type::*;
    Some(match (a, b) {
        (a, b) if number(a) && number(b) => Number,
        (t, n) if number(n) && scaled(t) => t.clone(),
        (a, b) if a == b && scaled(a) && *a != Vec => Number,
        (Area, Length) => Length,
        // The run of a rise.
        (Length, Slope) => Length,
        (t, Percent) if scaled(t) => t.clone(),
        (n, Percent) if number(n) => Number,
        _ => return None,
    })
}
