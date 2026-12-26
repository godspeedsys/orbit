//! Work package: Verification. The prover (section 12): writes the bundle that `orbit-check` decides.
//!
//! Nothing here is trusted. The prover copies what the evaluator and the kernel produced into rows (`rows`), finds the
//! pairs of cells that come near each other (`pairs`), and shows for each pair a separating plane or a ball inside both
//! (`narrow`), for each pair that touches the polygon they share (`contacts`), and for each shell cell what became of it
//! (`tiling`). `hosting` shows what surrounds a void in its host, `support` what each component rests on, `roofs` what
//! covers, closes and carries a roof, and `stairs` has the rows, zones and facts of a stair. `obligations` files that
//! evidence under the names the checker looks for it by, which are listed at the top of `crates/orbit-check/src/index.rs`.
//! Where a model is unsound the prover says nothing of its own: it files the ball, or leaves the pair without a
//! certificate, and the checker refuses the bundle.

pub mod cells;
pub mod contacts;
pub mod hosting;
pub mod narrow;
pub mod obligations;
pub mod pairs;
pub mod roofs;
pub mod rows;
pub mod stairs;
pub mod support;
pub mod tiling;

use orbit_base::bundle::ProofBundle;
use orbit_base::draw::Sheet;

use crate::eval::Model;

impl Model {
    /// Writes the bundle: everything the checker needs to decide every obligation, the drawings being issued
    /// included. Section 12.1.
    pub fn prove(&self, issued: &[Sheet]) -> ProofBundle {
        let cells = cells::Cells::new(self);
        let mut bundle = rows::bundle(&cells, issued);
        let meetings = pairs::Meetings::of(&cells);
        let table = contacts::Table::of(&cells, &meetings);
        bundle.evidence = obligations::evidence(&cells, &meetings, &table, &bundle);
        bundle.contacts = table.rows;
        bundle
    }
}
