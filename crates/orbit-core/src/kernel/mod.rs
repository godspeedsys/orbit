//! Work package: foundation. The geometry kernel of section 5: solids as sets of convex cells on a lattice, cut by planes.

pub mod cell;
mod chain;
pub mod check;
pub mod contact;
pub(crate) mod decompose;
pub mod path;
pub mod poly;
pub mod region2;
pub mod sep;
pub mod skin;
pub mod sliver;
pub mod solid;
pub mod split;
pub mod tol;
pub mod weld;

pub use cell::*;
pub use contact::*;
pub use path::*;
pub use region2::*;
pub use sep::*;
pub use skin::*;
pub use sliver::*;
pub use solid::*;
pub use split::*;
pub use weld::{weld, Welded};
