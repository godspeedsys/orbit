//! Work package: Language, with `expr/` owned by the foundation. OIL 2 (section 9): text to document and back.

pub mod ast;
pub mod bare;
pub mod card;
pub mod check;
pub mod expr;
pub mod fixes;
pub mod import;
mod locate;
mod matching;
pub mod parser;
pub mod patch;
pub mod printer;
pub mod rebase;
pub mod sourcemap;

pub use bare::{bare_with, Bare};
pub use card::{card, card_in, card_of, type_text, value_text};
pub use check::check;
pub use expr::checker::Checker;
pub use expr::parse::parse_expr;
pub use expr::resolve::resolve;
pub use expr::typecheck::typecheck;
pub use fixes::{fix_text, repairs, Fixed, How, Repair};
pub use import::{bare, import, import_with, Imported, TextBase};
pub use parser::{parse, parse_type, Ast};
pub use patch::{patch, patch_all, patch_with};
pub use printer::{print, print_mapped, print_with, Printed};
pub use rebase::{rebase, rebase_with};
pub use sourcemap::{SourceMap, Span};
