//! Work package: foundation. The base crate of 15.1: numbers, ids, units, the class table, the rule registry,
//! the drawing IR and the proof bundle types (2.1, 2.2, 2.3, 7.2, 12.1, 13.1, 13.9).
//!
//! Everything the checker needs without the core lives here. The crate depends on `serde` and nothing else, and it
//! holds no value, type or parameter types: those are the core's (2.1).
#![forbid(unsafe_code)]
// The no-panic lints of section 14 (`unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `todo`) are switched on
// when the `todo!` stubs are gone.
#![allow(dead_code, unused_variables)]

pub mod bundle;
pub mod class;
pub mod draw;
pub mod ids;
pub mod num;
pub mod rules;
pub mod units;

pub use bundle::*;
pub use class::*;
pub use draw::*;
pub use ids::*;
pub use num::*;
pub use rules::*;
pub use units::*;
