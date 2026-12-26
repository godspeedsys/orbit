//! Work package: foundation. The document of 2.6 and its operations (10.2, 10.3).

pub mod apply;
pub mod encode;
pub mod fold;
pub mod op;
pub mod record;
pub mod undo;

pub use apply::{Edit, Overwritten, Tracked, APPLY_REV};
pub use encode::{hex, unhex, StateDigest};
pub use fold::{fold, fold_with, ApplyFn};
pub use op::*;
pub use record::*;
pub use undo::SlotName;
