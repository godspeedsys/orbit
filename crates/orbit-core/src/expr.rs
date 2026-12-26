//! Work package: foundation. Implements 2.4: stored expressions, the expression tree and references by id. The parser,
//! resolver and type checker over these types are in `lang/expr/`.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use orbit_base::ids::KindRef;

use crate::ids::{RecordId, Sym};
use crate::value::{LenLit, Value};

/// stored form: canonical OIL text in which every reference to a record is written @<record id> (26 characters,
/// 9.1), never a name
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExprSrc(pub Arc<str>);

/// token range within its field
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Expr {
    pub node: Node,
    pub tokens: (u32, u32),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Node {
    Lit(Value),
    Len(LenLit),
    Ref(RefPath),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// one ordered list: positional and labelled arguments interleave
    Call {
        callee: Callee,
        args: Vec<(Option<Sym>, Expr)>,
    },
    Method {
        recv: Box<Expr>,
        name: Sym,
        args: Vec<(Option<Sym>, Expr)>,
    },
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Tuple(Vec<Expr>),
    List(Vec<Expr>),
    Record(Vec<(Sym, Expr)>),
    Comp {
        body: Box<Expr>,
        var: Sym,
        over: Box<Expr>,
        filter: Option<Box<Expr>>,
    },
    Range(Box<Expr>, Box<Expr>),
    /// stored text that does not parse; evaluates to Blocked (below)
    Invalid(Arc<str>),
}

/// a `let` function is called by id: `@id(args)`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Callee {
    Builtin(Sym),
    Let(RecordId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Inter,
    And,
    Or,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RefPath {
    pub root: RefRoot,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RefRoot {
    Record(RecordId),
    Local(Sym),
    SelfBlock,
    Host,
    Parent,
    View,
    Missing(Sym),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Step {
    /// a value or anchor of a built-in kind, a standard member, a generated child: shell.south
    Member(Sym),
    /// a record of a definition's body seen from outside: a param, a let, a block, a section
    Child(RecordId),
    /// post[2].top, up.tread[3]
    Index(Box<Expr>),
}
