//! Work package: foundation. The expression core (15.2): lexer, expression parser, resolver and type checker, which the
//! engine needs to evaluate stored expressions and expression defaults.

pub mod checker;
pub(crate) mod funcs;
pub mod lexer;
pub(crate) mod names;
pub mod parse;
pub mod resolve;
pub(crate) mod schema;
pub mod text;
pub mod typecheck;
