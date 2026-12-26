//! Work package: Verification. The checker of section 12: decides every obligation of a bundle from the bundle alone. It is
//! written from section 12 by someone who has not written the kernel, and shares no code with `orbit-core`.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::indexing_slicing,
        clippy::todo
    )
)]
// `!(a >= b)` is meant: a NaN fails every test.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use orbit_base::bundle::{ProofBundle, Report};

mod bounds;
mod cells;
mod clip;
mod contacts;
mod drawings;
mod format;
mod hosting;
mod hull;
mod index;
mod kinds_gen;
mod planes;
mod print;
mod report;
mod roofs;
mod rules;
mod skin;
mod stairs;
mod support;
mod sweep;
mod tiling;
mod validate;
mod zones;

pub use print::{json, text, Heading};

#[cfg(test)]
mod building_tests;
#[cfg(test)]
mod buildings;
#[cfg(test)]
mod fixture_tests;
#[cfg(test)]
mod testkit;

/// Decides a bundle. With [`text`] and [`json`], which print what it decided, this is the whole public surface. It
/// "validates before it reasons", derives the expected obligations itself, and ends each as proven, refuted or
/// undecided; a model is accepted when nothing is refuted or undecided. Section 12.1.
///
/// Every class is decided but D1: a bundle with issued sheets ends undecided until `drawings.rs` is written.
pub fn check(bundle: &ProofBundle) -> Report {
    report::decide(bundle, report::Scope::Full)
}
