//! Work package: Verification. Implements the certificates of the narrow phase (12.4).
//!
//! The kernel's `separate` finds the plane or the ball; both hold with the margin the checker asks for (12.2).

use orbit_base::bundle::{Certificate, Counterexample, Evidence};

use crate::kernel::{separate, Separation};
use crate::prove::cells::Cells;
use crate::prove::pairs::Pair;
use crate::prove::rows::unit;

/// The evidence that the cells of each pair have no volume in common.
///
/// - One pair with a ball inside both cells refutes the whole: the evidence is the largest such ball.
/// - Otherwise it is a plane for each pair, the first cell below it. A pair with neither plane nor ball is left out, so
///   that the checker names it and measures it; the band between `TOL` and `T_SEP` is undecided and fails (12.4).
pub fn apart(cells: &Cells, pairs: impl IntoIterator<Item = Pair>) -> Evidence {
    let mut planes = Vec::new();
    let mut undecided = false;
    let mut ball: Option<(f64, Counterexample)> = None;
    for (a, b) in pairs {
        let (Some(p), Some(q)) = (cells.get(a), cells.get(b)) else {
            continue;
        };
        match separate(p, q) {
            Separation::Apart(plane) => planes.push((a, b, unit(&plane))),
            Separation::Overlap { centre, radius } => {
                if ball.as_ref().is_none_or(|(most, _)| radius > *most) {
                    let found = Counterexample::Ball {
                        centre,
                        radius,
                        a,
                        b,
                    };
                    ball = Some((radius, found));
                }
            }
            Separation::Undecided => undecided = true,
        }
    }
    match ball {
        Some((_, found)) => Evidence::Counterexample(found),
        None if undecided && planes.is_empty() => Evidence::Nothing,
        None => Evidence::Certificates(vec![Certificate::Planes(planes)]),
    }
}
