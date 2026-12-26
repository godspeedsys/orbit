//! Work package: Definitions. Implements the sections of a definition: `void`, `symbol`, `data`, `anchor`,
//! `clearance`, `motion` (9.4).

use crate::kinds::Catalog;

/// Adds what this file defines to the catalogue (15.2). Nothing yet.
pub fn register(cat: &mut Catalog) {}

/// The sections of a definition, evaluated. Until this package fills it in, a definition has what one without sections has.
pub struct Parts;

impl crate::kinds::defined::Sections for Parts {}
