//! Work package: foundation. Evaluation: the staged queries of section 3 over the kinds of section 2.7.

pub mod body;
mod cap;
mod check;
mod cover;
mod cut;
pub mod cx;
mod defined;
pub mod engine;
pub(crate) mod faces;
pub mod funcs;
pub mod host;
mod hull;
pub mod index;
mod memo;
mod model;
mod near;
mod nodes;
mod param;
pub mod place;
pub mod query;
mod run;
mod seat;
mod span;
mod split;
mod targets;
pub mod vertical;

pub use cover::written;
pub use cx::*;
pub use defined::Statement;
pub use engine::*;
pub use index::*;
pub use model::*;
pub use place::*;
pub use query::{Blocked, Eval, Fingerprint, QueryKey};
pub(crate) use query::Query;
