//! Work package: Verification. Implements D1: drawings agree with the model (13.10).
//!
//! Not written yet: the bundle carries the issued sheets, and any sheet leaves D1 undecided, so a set that is issued is
//! never accepted before it is checked. The formatter it will compare texts with is in `format.rs`.

use crate::bounds::Fail;
use crate::index::Index;

/// D1 for every issued sheet: each dimension, each mark, each cut and its completeness.
pub fn agree(ix: &Index) -> Result<String, Fail> {
    let n = ix.bundle.issued.len();
    if n == 0 {
        return Ok("nothing is issued".into());
    }
    Err(Fail::Undecided(format!(
        "{n} sheets are issued, and this checker has no procedure for D1 yet"
    )))
}
