//! Work package: Stair. Implements `stair` (section 7, 8.2).

pub mod flight;
pub mod plan;
pub mod present;
pub mod rail;
pub mod rail_solids;
pub mod solids;
pub mod solve;
pub mod spiral;
pub mod zones;

use crate::kinds::Catalog;

/// Adds what this directory defines to the catalogue (15.2): the kinds of this file, then those of its other files.
pub fn register(cat: &mut Catalog) {
    solve::register(cat);
    flight::register(cat);
    spiral::register(cat);
    zones::register(cat);
    rail::register(cat);
}
