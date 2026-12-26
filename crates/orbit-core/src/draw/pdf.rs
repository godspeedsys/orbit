//! Work package: Drawings (after I3, 15.4). Implements the PDF writer of 13.8.

use orbit_base::draw::Sheet;

/// Writes a set as PDF 1.4: "one page per sheet at the sheet's size in points", built-in Helvetica, "objects in a fixed
/// order and no timestamps other than `document.date`, so the file is reproducible byte for byte". Section 13.8.
pub fn write(sheets: &[Sheet]) -> Vec<u8> {
    todo!("Drawings: pdf::write")
}
