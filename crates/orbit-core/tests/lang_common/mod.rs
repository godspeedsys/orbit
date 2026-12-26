//! What the language tests share: the models, diagnostics as text, and trees as text.
#![allow(dead_code)]

pub mod catalog;
pub mod doc;

use std::path::PathBuf;

use orbit_core::diag::{Diag, Severity};
use orbit_core::doc::Op;
use orbit_core::expr::{BinOp, Callee, Expr, Node, RefRoot, Step, UnOp};
use orbit_core::lang::ast::{Body, Entry, Item, Stmt, TypeExpr};
use orbit_core::lang::{parse, parse_expr, Ast, SourceMap};
use orbit_core::value::{LenLit, TextPart, Value};

pub const MODELS: [&str; 3] = ["starter", "tudor", "fallingwater"];

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap()
}

pub fn model(name: &str) -> String {
    read(&format!("models/{name}.oil"))
}

/// `line:col: CODE message` of a diagnostic.
pub fn show(map: &SourceMap, d: &Diag) -> String {
    assert_eq!(d.severity, Severity::Error);
    let at = map.locate(d.at.as_ref().unwrap()).unwrap();
    format!("{}:{}: {} {}", at.line, at.col, d.code, d.message)
}

pub fn faults(text: &str) -> Vec<String> {
    let (_, map, diags) = parse(text);
    diags.iter().map(|d| show(&map, d)).collect()
}

/// The code and the text under each diagnostic.
pub fn marks(text: &str) -> Vec<(&'static str, String)> {
    let (_, map, diags) = parse(text);
    let under = |d: &Diag| {
        let at = map.locate(d.at.as_ref().unwrap()).unwrap();
        text[at.start as usize..at.end as usize].to_string()
    };
    diags.iter().map(|d| (d.code, under(d))).collect()
}

/// The tree of a text without a mistake.
pub fn clean(text: &str) -> Ast {
    let (ast, map, diags) = parse(text);
    let shown: Vec<String> = diags.iter().map(|d| show(&map, d)).collect();
    assert!(shown.is_empty(), "{text}\n{}", shown.join("\n"));
    ast
}

/// The only diagnostic of a text.
pub fn one(text: &str) -> Diag {
    let (_, map, diags) = parse(text);
    let shown: Vec<String> = diags.iter().map(|d| show(&map, d)).collect();
    assert_eq!(diags.len(), 1, "{text}\n{}", shown.join("\n"));
    diags[0].clone()
}

/// The first item of a file.
pub fn first(ast: &Ast) -> &Item {
    ast.body.items().next().unwrap()
}

/// The statement of a file that holds one and has no mistake.
pub fn stmt(text: &str) -> Stmt {
    let ast = clean(text);
    assert_eq!(ast.body.entries.len(), 1, "{text}");
    first(&ast).stmt.clone()
}

/// `field = value` of the `SetField` ops of a diagnostic's only fix.
pub fn set(d: &Diag) -> (String, String) {
    assert_eq!(d.fixes.len(), 1, "{d:?}");
    match &d.fixes[0].ops[..] {
        [Op::SetField {
            field,
            value: Some(v),
            ..
        }] => (field.to_string(), v.0.to_string()),
        ops => panic!("{ops:?}"),
    }
}

/// An expression without a mistake, as text with every operation in parentheses.
pub fn tree(text: &str) -> String {
    let (e, diags) = parse_expr(text);
    assert!(diags.is_empty(), "{text}: {diags:?}");
    sexp(&e)
}

pub fn sexp(e: &Expr) -> String {
    let many = |v: &[Expr]| v.iter().map(sexp).collect::<Vec<_>>().join(" ");
    let args = |v: &[(Option<std::sync::Arc<str>>, Expr)]| {
        v.iter()
            .map(|(l, e)| match l {
                Some(l) => format!(" {l}:{}", sexp(e)),
                None => format!(" {}", sexp(e)),
            })
            .collect::<String>()
    };
    match &e.node {
        Node::Lit(v) => value(v),
        Node::Len(l) => length(l),
        Node::Ref(r) => {
            let mut s = match &r.root {
                RefRoot::Record(id) => format!("#{:x}", id.0),
                RefRoot::Local(n) => format!("local({n})"),
                RefRoot::SelfBlock => "SELF".into(),
                RefRoot::Host => "HOST".into(),
                RefRoot::Parent => "PARENT".into(),
                RefRoot::View => "VIEW".into(),
                RefRoot::Missing(n) => n.to_string(),
            };
            for step in &r.steps {
                s += &match step {
                    Step::Member(n) => format!(".{n}"),
                    Step::Child(id) => format!(".#{:x}", id.0),
                    Step::Index(e) => format!("[{}]", sexp(e)),
                };
            }
            s
        }
        Node::Unary(UnOp::Neg, a) => format!("(neg {})", sexp(a)),
        Node::Unary(UnOp::Not, a) => format!("(not {})", sexp(a)),
        Node::Binary(op, a, b) => format!("({} {} {})", operator(*op), sexp(a), sexp(b)),
        Node::Range(a, b) => format!("(.. {} {})", sexp(a), sexp(b)),
        Node::Call { callee, args: a } => {
            let name = match callee {
                Callee::Builtin(n) => n.to_string(),
                Callee::Let(id) => format!("#{:x}", id.0),
            };
            format!("({name}!{})", args(a))
        }
        Node::Method {
            recv,
            name,
            args: a,
        } => format!("({}.{name}!{})", sexp(recv), args(a)),
        Node::If(c, a, b) => format!("(if {} {} {})", sexp(c), sexp(a), sexp(b)),
        Node::Tuple(v) => format!("(tuple {})", many(v)),
        Node::List(v) => format!("[{}]", many(v)),
        Node::Record(v) => {
            let v: Vec<String> = v.iter().map(|(k, e)| format!("{k}:{}", sexp(e))).collect();
            format!("{{{}}}", v.join(" "))
        }
        Node::Comp {
            body,
            var,
            over,
            filter,
        } => {
            let filter = filter.as_ref().map(|f| format!(" if {}", sexp(f)));
            format!(
                "[{} for {var} in {}{}]",
                sexp(body),
                sexp(over),
                filter.unwrap_or_default()
            )
        }
        Node::Invalid(t) => format!("INVALID<{t}>"),
    }
}

pub fn operator(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Inter => "&",
        BinOp::And => "and",
        BinOp::Or => "or",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
    }
}

/// `381/100Marks`: the exact metres and the spelling.
pub fn length(l: &LenLit) -> String {
    format!("{}/{}{:?}", l.num, l.den, l.spelling)
}

fn value(v: &Value) -> String {
    match v {
        Value::Int(n) => n.to_string(),
        Value::Number(x) => format!("{x:?}"),
        Value::Bool(b) => b.to_string(),
        Value::Angle(x) => format!("{}deg", (x.to_degrees() * 1e9).round() / 1e9),
        Value::Percent(x) => format!("{x}pct"),
        Value::Ratio(a, b) => format!("{a}:{b}"),
        Value::Color([r, g, b, a]) => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
        Value::Word(w) => format!("'{w}"),
        Value::Text(t) => match &t[..] {
            [TextPart::Lit(s)] => format!("{s:?}"),
            _ => panic!("a string literal is one literal part"),
        },
        _ => panic!("not a literal: {v:?}"),
    }
}

pub fn type_text(t: &TypeExpr) -> String {
    match t {
        TypeExpr::Name(n, None) => n.to_string(),
        TypeExpr::Name(n, Some((a, None))) => format!("{n}({})", sexp(a)),
        TypeExpr::Name(n, Some((a, Some(b)))) => format!("{n}({}..{})", sexp(a), sexp(b)),
        TypeExpr::List(t) => format!("List<{}>", type_text(t)),
        TypeExpr::Tuple(v) => format!(
            "({})",
            v.iter().map(type_text).collect::<Vec<_>>().join(", ")
        ),
        TypeExpr::Either(v) => v.iter().map(type_text).collect::<Vec<_>>().join(" | "),
        TypeExpr::Invalid(t) => format!("INVALID<{t}>"),
    }
}

/// The whole tree on one line for each entry, without its spans.
pub fn outline(body: &Body) -> String {
    let mut out = String::new();
    write(body, 0, &mut out);
    out
}

fn write(body: &Body, depth: usize, out: &mut String) {
    for e in &body.entries {
        out.push_str(&"  ".repeat(depth));
        match e {
            Entry::Field(f) => out.push_str(&format!("{}: {}\n", f.key.text, sexp(&f.value.expr))),
            Entry::Item(i) => {
                out.push_str(&head(&i.stmt));
                out.push('\n');
                if let Stmt::If {
                    then, otherwise, ..
                } = &i.stmt
                {
                    write(then, depth + 1, out);
                    if let Some(e) = otherwise {
                        out.push_str(&"  ".repeat(depth));
                        out.push_str("else\n");
                        write(&e.body, depth + 1, out);
                    }
                    continue;
                }
                for body in i.stmt.bodies() {
                    write(body, depth + 1, out);
                }
            }
        }
    }
}

fn head(s: &Stmt) -> String {
    let named = |n: &Option<orbit_core::lang::ast::Name>| {
        n.as_ref()
            .map(|n| format!(" {}", n.text))
            .unwrap_or_default()
    };
    match s {
        Stmt::Let { name, args, value } => {
            let args = args.as_ref().map(|a| {
                let a = &a.names;
                let names: Vec<&str> = a.iter().map(|n| &*n.text).collect();
                format!("({})", names.join(", "))
            });
            format!(
                "let {}{} = {}",
                name.text,
                args.unwrap_or_default(),
                sexp(&value.expr)
            )
        }
        Stmt::Param {
            name, ty, default, ..
        } => {
            let default = default.as_ref().map(|d| format!(" = {}", sexp(&d.expr)));
            format!(
                "param {}: {}{}",
                name.text,
                type_text(&ty.ty),
                default.unwrap_or_default()
            )
        }
        Stmt::Define {
            name, host, class, ..
        } => {
            let host = host
                .as_ref()
                .map(|h| format!(" in {}", h.text))
                .unwrap_or_default();
            let class = class
                .as_ref()
                .map(|c| format!(" as {}", c.text))
                .unwrap_or_default();
            format!("define {}{host}{class}", name.text)
        }
        Stmt::For { var, over, .. } => format!("for {} in {}", var.text, sexp(&over.expr)),
        Stmt::If { cond, .. } => format!("if {}", sexp(&cond.expr)),
        Stmt::Require { cond, message } => {
            let message = message.as_ref().map(|m| format!(", {}", sexp(&m.expr)));
            format!(
                "require {}{}",
                sexp(&cond.expr),
                message.unwrap_or_default()
            )
        }
        Stmt::Defaults { kind, .. } => format!("defaults {}", kind.text),
        Stmt::Block {
            kind,
            name,
            clauses,
            ..
        } => {
            let clauses: String = clauses
                .iter()
                .map(|c| format!(" <{:?} {}>", c.word, sexp(&c.value.expr)))
                .collect();
            format!("{}{}{clauses}", kind.text, named(name))
        }
        Stmt::Section { word, name, .. } => format!("section {word}{}", named(name)),
        Stmt::Invalid(t) => format!("INVALID<{t}>"),
    }
}
