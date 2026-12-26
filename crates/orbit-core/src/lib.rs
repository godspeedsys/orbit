//! Work package: foundation. The core crate of 15.1: the document, the language, the evaluation engine, the geometry
//! kernel, the kinds, the prover, the drawings and the sync state machine. No GPU and no SQLite.
//!
//! The types of `orbit-base` are re-exported here, so the crates above this one need name only `orbit_core`.
#![forbid(unsafe_code)]
// The no-panic lints of section 14 (`unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `todo`) are switched on
// when the `todo!` stubs are gone.
#![allow(dead_code, unused_variables)]

pub mod build;
pub mod diag;
pub mod doc;
pub mod draw;
pub mod eval;
pub mod expr;
pub mod kernel;
pub mod kinds;
pub mod lang;
pub mod pick;
pub mod prove;
pub mod scene;
pub mod sync;
pub mod types;
pub mod value;

pub use orbit_base;
pub use orbit_base::{bundle, class, ids, num, rules, units};

pub use orbit_base::ids::*;
pub use orbit_base::num::*;
