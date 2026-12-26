//! Work package: foundation. The canonical text of expressions (2.4, 9.1): how tokens are spelled and spaced, where the
//! references of an expression stand among its tokens, and how a tree that came from no text is written.
//!
//! The stored form of a field keeps the author's tokens, parentheses included, and changes only white space, the spelling
//! of marks (`12'-6 1/2"`) and names. So a `Loc`, which counts tokens, means the same in the author's file, in the stored
//! form and in the printed text.

use std::collections::BTreeMap;

use crate::expr::{BinOp, Callee, Expr, Node, RefPath, RefRoot, Step, UnOp};
use crate::ids::RecordId;
use crate::lang::expr::lexer::{lex_value, ByteSpan, Tok, P};
use crate::lang::expr::parse::{parse_expr, Marks, INDEX_METHOD};
use crate::value::{Spelling, TextPart, Value};

pub use crate::units::length_text;

/// A record id as the text spells it: `@` and 26 characters of Crockford base 32 (9.1).
pub fn spell_id(id: RecordId) -> String {
    id.spelled()
}

/// Reads what `spell_id` writes.
pub fn read_id(text: &str) -> Option<RecordId> {
    RecordId::parse_spelled(text)
}

/// A string literal. A line end cannot stand in one, and becomes a space.
pub(crate) fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The `invalid("…")` that holds a text which cannot be read, a string for each of its lines (2.4). Nothing of it is lost.
pub(crate) fn quote_lines(text: &str) -> String {
    let line = |l: &str| format!("\"{}\"", l.replace('\\', "\\\\").replace('"', "\\\""));
    let lines: Vec<String> = text.split('\n').map(line).collect();
    format!("invalid({})", lines.join(", "))
}

/// The shortest decimal of `x` that `back` turns into the value it stands for.
fn shortest(x: f64, back: impl Fn(f64) -> bool) -> String {
    (0..17)
        .map(|digits| format!("{x:.digits$}"))
        .find(|t| t.parse().is_ok_and(&back))
        .unwrap_or_else(|| format!("{x}"))
}

/// A decimal number that reads back as a `Number` and not as an `Int`.
fn number(x: f64) -> String {
    let text = format!("{x}");
    if text.contains('.') || !x.is_finite() {
        text
    } else {
        format!("{text}.0")
    }
}

fn color(c: [u8; 4]) -> String {
    let [r, g, b, a] = c;
    let alpha = if a == 255 {
        String::new()
    } else {
        format!("{a:02X}")
    };
    format!("#{r:02X}{g:02X}{b:02X}{alpha}")
}

fn punct(p: P) -> &'static str {
    match p {
        P::LParen => "(",
        P::RParen => ")",
        P::LBracket => "[",
        P::RBracket => "]",
        P::LBrace => "{",
        P::RBrace => "}",
        P::Comma => ",",
        P::Colon => ":",
        P::Dot => ".",
        P::DotDot => "..",
        P::Plus => "+",
        P::Minus => "-",
        P::Star => "*",
        P::Slash => "/",
        P::Amp => "&",
        P::Pipe => "|",
        P::Assign => "=",
        P::EqEq => "==",
        P::NotEq => "!=",
        P::Lt => "<",
        P::Le => "<=",
        P::Gt => ">",
        P::Ge => ">=",
    }
}

fn angle(x: f64) -> String {
    shortest(x.to_degrees(), |d| d.to_radians() == x) + "deg"
}

fn percent(x: f64) -> String {
    shortest(x * 100.0, |p| p / 100.0 == x) + "%"
}

/// One token of the canonical form.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Piece {
    pub tok: Tok,
    pub text: String,
}

impl Piece {
    fn new(tok: Tok, raw: &str) -> Piece {
        let lexed = lex_value(raw);
        let same = lexed.problems.is_empty()
            && matches!(lexed.tokens.as_slice(), [t] if t.tok == tok && t.span.of(raw) == raw);
        let kept = || raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = match &tok {
            Tok::Len(l) if l.spelling == Spelling::Marks || !same => {
                let text = length_text(l);
                // `3.3"` is kept as it is: a fraction of an inch that is no power of two.
                if same && text.contains('.') {
                    kept()
                } else {
                    text
                }
            }
            Tok::Str(s) => quote(s),
            _ if same => kept(),
            Tok::Ident(w) => w.to_string(),
            Tok::Id(id) => spell_id(*id),
            Tok::Int(n) => n.to_string(),
            Tok::Number(x) => number(*x),
            Tok::Len(l) => length_text(l),
            Tok::Angle(x) => angle(*x),
            Tok::Percent(x) => percent(*x),
            Tok::Ratio(a, b) => format!("{a}:{b}"),
            Tok::Color(c) => color(*c),
            Tok::Punct(p) => punct(*p).into(),
            Tok::Bad => kept(),
        };
        Piece { tok, text }
    }

    fn mark(p: P) -> Piece {
        Piece {
            tok: Tok::Punct(p),
            text: punct(p).into(),
        }
    }
}

/// The tokens of a stored text.
pub(crate) fn pieces(text: &str) -> Vec<Piece> {
    let lexed = lex_value(text);
    let tokens = lexed.tokens.into_iter();
    tokens.map(|t| Piece::new(t.tok, t.span.of(text))).collect()
}

/// The tokens of a value in a file. Those of `marks` are written although the text has another in their place, or none.
pub(crate) fn pieces_at(text: &str, spans: &[ByteSpan], marks: &Marks) -> Vec<Piece> {
    let mut out = Vec::with_capacity(spans.len());
    for (i, span) in spans.iter().enumerate() {
        if let Some(p) = marks.get(&i) {
            out.push(Piece::mark(*p));
            continue;
        }
        let raw = span.of(text);
        let tok = lex_value(raw).tokens.into_iter().next();
        out.push(Piece::new(tok.map_or(Tok::Bad, |t| t.tok), raw));
    }
    out
}

/// A word of the expression grammar that ends no value.
fn keyword(tok: &Tok) -> bool {
    matches!(tok, Tok::Ident(w) if matches!(&**w, "and" | "or" | "not" | "if" | "then" | "else" | "in" | "for"))
}

/// Puts tokens together with canonical white space, and says where each stands. `types` for the `type` production, whose
/// `<` and `>` are brackets.
pub(crate) fn join(pieces: &[Piece], types: bool) -> (String, Vec<ByteSpan>) {
    let mut out = String::new();
    let mut spans = Vec::with_capacity(pieces.len());
    let mut before: Option<(&Tok, bool)> = None;
    for piece in pieces {
        let tok = &piece.tok;
        let ends = |t: &Tok| match t {
            Tok::Punct(p) => matches!(p, P::RParen | P::RBracket | P::RBrace),
            t => !keyword(t),
        };
        let unary = *tok == Tok::Punct(P::Minus) && !before.is_some_and(|(t, _)| ends(t));
        if before.is_some_and(|(prev, sign)| !sign && gap(prev, tok, types)) {
            out.push(' ');
        }
        let start = out.len();
        out.push_str(&piece.text);
        spans.push(ByteSpan::new(start, out.len()));
        before = Some((tok, unary));
    }
    (out, spans)
}

/// White space stands between two tokens.
fn gap(a: &Tok, b: &Tok, types: bool) -> bool {
    let value = |t: &Tok| matches!(t, Tok::Ident(_) | Tok::Id(_)) && !keyword(t);
    match (a, b) {
        (Tok::Punct(P::LParen | P::LBracket | P::Dot | P::DotDot), _) => false,
        (_, Tok::Punct(P::RParen | P::RBracket | P::Comma | P::Colon | P::Dot | P::DotDot)) => {
            false
        }
        (Tok::Punct(P::LBrace), Tok::Punct(P::RBrace)) => false,
        (Tok::Punct(P::Lt), _) | (_, Tok::Punct(P::Lt | P::Gt)) if types => false,
        (a, Tok::Punct(P::LParen)) => !value(a),
        (a, Tok::Punct(P::LBracket)) => {
            !(value(a) || matches!(a, Tok::Punct(P::RParen | P::RBracket)))
        }
        _ => true,
    }
}

/// The canonical form of a text whose tokens can all be read. Names stay as they are.
pub fn canonical(text: &str) -> String {
    join(&pieces(text), false).0
}

/// What a token that names a record stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// the first word of a reference
    Root,
    /// a `let` function that is called
    Callee,
    /// a member that is a record
    Child,
}

/// Every token of an expression that stands for a record, in no particular order: its index, the record, and its role.
pub(crate) fn ref_tokens(e: &Expr, pieces: &[Piece]) -> Vec<(usize, RecordId, Role)> {
    let mut out = Vec::new();
    collect(e, pieces, &mut out);
    out
}

fn is_mark(pieces: &[Piece], i: usize, p: P) -> bool {
    pieces.get(i).is_some_and(|t| t.tok == Tok::Punct(p))
}

/// The first token of an expression behind its parentheses.
fn first_word(e: &Expr, pieces: &[Piece]) -> usize {
    let mut i = e.tokens.0 as usize;
    while is_mark(pieces, i, P::LParen) {
        i += 1;
    }
    i
}

/// Where the words of a reference stand: its root, and each step. That of an index is its last bracket.
fn words_of(e: &Expr, path: &RefPath, pieces: &[Piece]) -> (usize, Vec<usize>) {
    let root = first_word(e, pieces);
    let mut last = root;
    let steps = path.steps.iter().map(|step| {
        let mut i = last + 1;
        while is_mark(pieces, i, P::RParen) {
            i += 1;
        }
        last = match step {
            Step::Member(_) | Step::Child(_) => i + 1,
            Step::Index(index) => index.tokens.1 as usize,
        };
        last
    });
    (root, steps.collect())
}

fn collect(e: &Expr, pieces: &[Piece], out: &mut Vec<(usize, RecordId, Role)>) {
    match &e.node {
        Node::Ref(path) => {
            let (root, words) = words_of(e, path, pieces);
            if let RefRoot::Record(id) = path.root {
                out.push((root, id, Role::Root));
            }
            for (step, word) in path.steps.iter().zip(words) {
                match step {
                    Step::Member(_) => {}
                    Step::Child(id) => out.push((word, *id, Role::Child)),
                    Step::Index(index) => collect(index, pieces, out),
                }
            }
        }
        Node::Call { callee, args } => {
            if let Callee::Let(id) = callee {
                out.push((first_word(e, pieces), *id, Role::Callee));
            }
            args.iter().for_each(|(_, a)| collect(a, pieces, out));
        }
        _ => children(e)
            .into_iter()
            .for_each(|c| collect(c, pieces, out)),
    }
}

/// A path that the stored form has as one id. "Every reference to something the author declared is an id" (2.4), and what
/// stands in a group is a record like any other: `g.w` is only how a text says `@w` where the bare name does not reach.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fold {
    /// Its tokens.
    pub from: usize,
    pub to: usize,
    pub id: RecordId,
}

/// How many steps of a reference lead through groups to the record it means, and that record. An index ends the way: which
/// instance of the group is meant cannot be said of its member.
fn through_groups(path: &RefPath, group: &dyn Fn(RecordId) -> bool) -> Option<(usize, RecordId)> {
    let RefRoot::Record(mut at) = path.root else {
        return None;
    };
    let mut count = 0;
    for step in &path.steps {
        match step {
            Step::Child(id) if group(at) => at = *id,
            _ => break,
        }
        count += 1;
    }
    (count > 0).then_some((count, at))
}

/// The paths of an expression that are stored as one id, in the order of its tokens. `group` tells a group by its id.
pub(crate) fn folds(e: &Expr, pieces: &[Piece], group: &dyn Fn(RecordId) -> bool) -> Vec<Fold> {
    let mut out = Vec::new();
    fold(e, pieces, group, &mut out);
    out.sort_by_key(|f| f.from);
    out
}

fn fold(e: &Expr, pieces: &[Piece], group: &dyn Fn(RecordId) -> bool, out: &mut Vec<Fold>) {
    if let Node::Ref(path) = &e.node {
        let found = through_groups(path, group);
        let (root, words) = words_of(e, path, pieces);
        let last = found.and_then(|(n, id)| Some((*words.get(n - 1)?, id)));
        if let Some((last, id)) = last {
            // `(g).w`: the parentheses that close inside the path open before it.
            let closed = (root..last).filter(|i| is_mark(pieces, *i, P::RParen));
            out.push(Fold {
                from: root.saturating_sub(closed.count()),
                to: last + 1,
                id,
            });
        }
    }
    children(e)
        .into_iter()
        .for_each(|c| fold(c, pieces, group, out));
}

/// The place in the stored form of a token of the text, when `folds` have been made.
pub(crate) fn folded(folds: &[Fold], i: usize) -> usize {
    let mut gone = 0;
    for f in folds.iter().take_while(|f| f.from < i) {
        gone += i.min(f.to - 1) - f.from;
    }
    i - gone
}

/// The tree with every path in the form it is stored in.
pub(crate) fn settled(e: &Expr, group: &dyn Fn(RecordId) -> bool) -> Expr {
    let one = |e: &Expr| settled(e, group);
    let boxed = |e: &Expr| Box::new(settled(e, group));
    let all = |v: &[Expr]| v.iter().map(one).collect();
    let args = |v: &[(Option<crate::ids::Sym>, Expr)]| {
        v.iter().map(|(l, a)| (l.clone(), one(a))).collect()
    };
    let node = match &e.node {
        Node::Lit(_) | Node::Len(_) | Node::Invalid(_) => e.node.clone(),
        Node::Ref(path) => {
            let (skip, root) = match through_groups(path, group) {
                Some((n, id)) => (n, RefRoot::Record(id)),
                None => (0, path.root.clone()),
            };
            let step = |s: &Step| match s {
                Step::Index(i) => Step::Index(boxed(i)),
                s => s.clone(),
            };
            let steps = path.steps.iter().skip(skip).map(step).collect();
            Node::Ref(RefPath { root, steps })
        }
        Node::Unary(op, a) => Node::Unary(*op, boxed(a)),
        Node::Binary(op, a, b) => Node::Binary(*op, boxed(a), boxed(b)),
        Node::Range(a, b) => Node::Range(boxed(a), boxed(b)),
        Node::Call { callee, args: a } => Node::Call {
            callee: callee.clone(),
            args: args(a),
        },
        Node::Method {
            recv,
            name,
            args: a,
        } => Node::Method {
            recv: boxed(recv),
            name: name.clone(),
            args: args(a),
        },
        Node::If(a, b, c) => Node::If(boxed(a), boxed(b), boxed(c)),
        Node::Tuple(v) => Node::Tuple(all(v)),
        Node::List(v) => Node::List(all(v)),
        Node::Record(v) => Node::Record(v.iter().map(|(k, a)| (k.clone(), one(a))).collect()),
        Node::Comp {
            body,
            var,
            over,
            filter,
        } => Node::Comp {
            body: boxed(body),
            var: var.clone(),
            over: boxed(over),
            filter: filter.as_ref().map(|f| boxed(f)),
        },
    };
    Expr {
        node,
        tokens: e.tokens,
    }
}

/// The expressions directly inside one, those in the indices of a reference included.
pub(crate) fn children(e: &Expr) -> Vec<&Expr> {
    match &e.node {
        Node::Lit(_) | Node::Len(_) | Node::Invalid(_) => Vec::new(),
        Node::Ref(path) => {
            let index = |s: &'_ Step| matches!(s, Step::Index(_));
            path.steps
                .iter()
                .filter(|s| index(s))
                .filter_map(|s| match s {
                    Step::Index(e) => Some(&**e),
                    _ => None,
                })
                .collect()
        }
        Node::Unary(_, a) => vec![a],
        Node::Binary(_, a, b) | Node::Range(a, b) => vec![a, b],
        Node::Call { args, .. } => args.iter().map(|(_, a)| a).collect(),
        Node::Method { recv, args, .. } => std::iter::once(&**recv)
            .chain(args.iter().map(|(_, a)| a))
            .collect(),
        Node::If(a, b, c) => vec![a, b, c],
        Node::Tuple(v) | Node::List(v) => v.iter().collect(),
        Node::Record(v) => v.iter().map(|(_, a)| a).collect(),
        Node::Comp {
            body, over, filter, ..
        } => [body, over]
            .into_iter()
            .chain(filter)
            .map(|b| &**b)
            .collect(),
    }
}

/// The text again with some of its tokens written differently.
pub(crate) fn spell(pieces: &[Piece], with: &BTreeMap<usize, String>, types: bool) -> String {
    respell(pieces, with, types).0
}

/// The stored text of tokens of which `refs` name records.
pub(crate) fn stored(
    pieces: &[Piece],
    refs: &[(usize, RecordId)],
    folds: &[Fold],
    types: bool,
) -> String {
    let mut all = pieces.to_vec();
    for (i, id) in refs {
        if let Some(p) = all.get_mut(*i) {
            p.text = spell_id(*id);
        }
    }
    for f in folds.iter().rev() {
        if f.from >= f.to || f.to > all.len() {
            continue;
        }
        let one = Piece {
            tok: Tok::Id(f.id),
            text: spell_id(f.id),
        };
        all.splice(f.from..f.to, [one]);
    }
    join(&all, types).0
}

pub(crate) fn respell(
    pieces: &[Piece],
    with: &BTreeMap<usize, String>,
    types: bool,
) -> (String, Vec<ByteSpan>) {
    let mut pieces = pieces.to_vec();
    for (i, text) in with {
        if let Some(p) = pieces.get_mut(*i) {
            p.text.clone_from(text);
        }
    }
    join(&pieces, types)
}

/// The text with the tokens `from..to` replaced, when the result still is an expression.
pub(crate) fn splice(text: &str, from: usize, to: usize, new: &str) -> Option<String> {
    let mut all = pieces(text);
    if from > to || to > all.len() {
        return None;
    }
    all.splice(from..to, pieces(new));
    let text = join(&all, false).0;
    parse_expr(&text).1.is_empty().then_some(text)
}

// ---- Trees ----

/// The canonical text of a tree, with only the parentheses it needs: for expressions that were built and not read.
/// Section 2.4.
pub fn expr_text(e: &Expr) -> String {
    write(e, 0)
}

fn level(op: BinOp) -> (u8, &'static str) {
    match op {
        BinOp::Or => (1, "or"),
        BinOp::And => (2, "and"),
        BinOp::Eq => (4, "=="),
        BinOp::Ne => (4, "!="),
        BinOp::Lt => (4, "<"),
        BinOp::Le => (4, "<="),
        BinOp::Gt => (4, ">"),
        BinOp::Ge => (4, ">="),
        BinOp::Add => (6, "+"),
        BinOp::Sub => (6, "-"),
        BinOp::Inter => (6, "&"),
        BinOp::Mul => (7, "*"),
        BinOp::Div => (7, "/"),
    }
}

/// How tightly 9.2 binds the forms that are no operator.
const RANGE: u8 = 5;
const UNARY: u8 = 8;
const POSTFIX: u8 = 9;

/// The text of `e` where a form that binds at least as tightly as `min` is expected.
fn write(e: &Expr, min: u8) -> String {
    let list = |v: &[Expr]| v.iter().map(expr_text).collect::<Vec<_>>().join(", ");
    let args = |v: &[(Option<crate::ids::Sym>, Expr)]| {
        let one = |(label, a): &(Option<crate::ids::Sym>, Expr)| match label {
            Some(l) => format!("{l}: {}", expr_text(a)),
            None => expr_text(a),
        };
        v.iter().map(one).collect::<Vec<_>>().join(", ")
    };
    let (own, text) = match &e.node {
        Node::Lit(v) => literal(v),
        Node::Len(l) => {
            let sign = if l.num < 0 { UNARY } else { u8::MAX };
            (sign, length_text(l))
        }
        Node::Ref(path) => {
            let mut text = match &path.root {
                RefRoot::Record(id) => spell_id(*id),
                RefRoot::Local(n) | RefRoot::Missing(n) => n.to_string(),
                RefRoot::SelfBlock => "self".into(),
                RefRoot::Host => "host".into(),
                RefRoot::Parent => "parent".into(),
                RefRoot::View => "view".into(),
            };
            for step in &path.steps {
                text += &match step {
                    Step::Member(n) => format!(".{n}"),
                    Step::Child(id) => format!(".{}", spell_id(*id)),
                    Step::Index(i) => format!("[{}]", expr_text(i)),
                };
            }
            (u8::MAX, text)
        }
        Node::Unary(UnOp::Neg, a) => (UNARY, format!("-{}", write(a, POSTFIX))),
        Node::Unary(UnOp::Not, a) => (3, format!("not {}", write(a, 4))),
        Node::Binary(op, a, b) => {
            let (own, sign) = level(*op);
            // Comparisons do not chain; the others lean to the left.
            let left = if own == 4 { 5 } else { own };
            let text = format!("{} {sign} {}", write(a, left), write(b, own + 1));
            (own, text)
        }
        Node::Range(a, b) => {
            let (a, b) = (write(a, RANGE + 1), write(b, RANGE + 1));
            (RANGE, format!("{a}..{b}"))
        }
        Node::Call { callee, args: a } => {
            let name = match callee {
                Callee::Builtin(n) => n.to_string(),
                Callee::Let(id) => spell_id(*id),
            };
            (u8::MAX, format!("{name}({})", args(a)))
        }
        Node::Method {
            recv,
            name,
            args: a,
        } => {
            let recv_text = write(recv, POSTFIX);
            let text = match a.as_slice() {
                [(None, index)] if &**name == INDEX_METHOD => {
                    format!("{recv_text}[{}]", expr_text(index))
                }
                // On a reference the parentheses tell a method from a member.
                [] if !matches!(recv.node, Node::Ref(_))
                    && !matches!(&**name, "reversed" | "closed") =>
                {
                    format!("{recv_text}.{name}")
                }
                _ => format!("{recv_text}.{name}({})", args(a)),
            };
            (POSTFIX, text)
        }
        Node::If(c, a, b) => {
            let (c, a, b) = (expr_text(c), expr_text(a), expr_text(b));
            (0, format!("if {c} then {a} else {b}"))
        }
        Node::Tuple(v) => (u8::MAX, format!("({})", list(v))),
        Node::List(v) => (u8::MAX, format!("[{}]", list(v))),
        Node::Record(v) => {
            let one = |(k, a): &(crate::ids::Sym, Expr)| format!("{k}: {}", expr_text(a));
            let items: Vec<String> = v.iter().map(one).collect();
            (u8::MAX, format!("{{ {} }}", items.join(", ")))
        }
        Node::Comp {
            body,
            var,
            over,
            filter,
        } => {
            let filter = filter.as_ref().map(|f| format!(" if {}", expr_text(f)));
            let filter = filter.unwrap_or_default();
            let (body, over) = (expr_text(body), expr_text(over));
            (u8::MAX, format!("[{body} for {var} in {over}{filter}]"))
        }
        Node::Invalid(text) => (0, text.to_string()),
    };
    if own < min {
        format!("({text})")
    } else {
        text
    }
}

fn literal(v: &Value) -> (u8, String) {
    let signed = |negative: bool, text: String| (if negative { UNARY } else { u8::MAX }, text);
    match v {
        Value::Int(n) => signed(*n < 0, n.to_string()),
        Value::Number(x) => signed(*x < 0.0, number(*x)),
        Value::Angle(x) => signed(*x < 0.0, angle(*x)),
        Value::Percent(x) => signed(*x < 0.0, percent(*x)),
        Value::Bool(b) => (u8::MAX, b.to_string()),
        Value::Ratio(a, b) => (u8::MAX, format!("{a}:{b}")),
        Value::Color(c) => (u8::MAX, color(*c)),
        Value::Word(w) => (u8::MAX, w.to_string()),
        Value::Text(parts) => {
            let one = |p: &TextPart| match p {
                TextPart::Lit(s) => s.clone(),
                _ => String::new(),
            };
            (u8::MAX, quote(&parts.iter().map(one).collect::<String>()))
        }
        // The parser makes no literal of any other value, and neither does the builder.
        other => (u8::MAX, quote(&format!("{other:?}"))),
    }
}
