//! Work package: Roof. Implements `roof` (section 6, 8.2).

mod align;
pub mod assembly;
pub mod cells;
mod columns;
pub mod dormer;
pub mod layout;
pub mod part;
pub mod pieces;
mod plan2;
mod profile;
pub mod shapes;
pub mod skylight;
pub mod text;

use crate::kinds::Catalog;

/// Adds what this directory defines to the catalogue (15.2): the kinds of this file, then those of its other files.
pub fn register(cat: &mut Catalog) {
    part::register(cat);
    shapes::register(cat);
    pieces::register(cat);
    layout::register(cat);
    assembly::register(cat);
    dormer::register(cat);
    skylight::register(cat);
}
