//! Work package: Verification. Implements G5: the tiling of shell cells, the bound of every void by its role, and
//! the fill test (12.3).

use orbit_base::bundle::*;
use orbit_base::num::{FP_BOUND, TOL, T_IN, T_VTX, V2};

use crate::bounds::{bound, Fail};
use crate::cells::mm;
use crate::clip::{surface_area, uncovered, volume, Convex};
use crate::index::{same_tag, Index};
use crate::planes::{below, inside, reach, within};
use crate::sweep::{pairs, Pair};

/// The most a body may lose to slivers: 1 cm³ (12.3).
const MOST_DROPPED: f64 = 1.0e-6;

/// How deep the strip is in which a guest must fill its void (12.3).
const STRIP: f64 = 0.010;

/// Every child of every shell cell of a body, by address: final, dropped, and removed by a claim.
pub fn children(ix: &Index, body: usize) -> Vec<(CellAddr, u32)> {
    let mut out = Vec::new();
    let b = body as u32;
    if let Some(row) = ix.bundle.bodies.get(body) {
        for (k, c) in row.cells.iter().enumerate() {
            out.push((CellAddr::Body(b, k as u32), c.parent));
        }
        for (k, c) in row.dropped.iter().enumerate() {
            out.push((CellAddr::Dropped(b, k as u32), c.parent));
        }
    }
    out.extend(ix.taken_from(body));
    out
}

/// The tiling of a body's shell cells, but for the disjointness of the children: they lie in their parent, carry its tag,
/// and add up to it.
pub fn balanced(ix: &Index, body: usize, children: &[(CellAddr, u32)]) -> Result<(), String> {
    let Some(row) = ix.bundle.bodies.get(body) else {
        return Err("no such body".into());
    };
    let mut sums = vec![0.0; row.shell.len()];
    for (at, parent) in children {
        let s = *parent as usize;
        let (Some(child), Some(cell), Some(shell), Some(sum)) =
            (ix.row(*at), ix.cell(*at), row.shell.get(s), sums.get_mut(s))
        else {
            return Err(format!("{at:?} or its shell cell does not exist"));
        };
        if !same_tag(shell, child) {
            return Err(format!(
                "{at:?} is not a piece of the block that built shell cell {s}"
            ));
        }
        for (i, p) in shell.planes.iter().enumerate() {
            if !below(p, &cell.pts, T_VTX) {
                return Err(format!(
                    "{at:?} reaches {} outside plane {i} of its shell cell {s}",
                    mm(reach(p.n, &cell.pts) - p.d)
                ));
            }
        }
        *sum += volume(child);
    }
    for (s, (shell, sum)) in row.shell.iter().zip(sums).enumerate() {
        let whole = volume(shell);
        // `FP_BOUND` is a length, so the margin is a layer of that depth and not a volume: a cube of 3 mm has less than
        // 1e-9 m³ to spare. The volumes are exact sums on the lattice.
        let slack = surface_area(shell) * (T_VTX - FP_BOUND);
        // Not `>`: a number that is no number must fail.
        if !((sum - whole).abs() <= slack) {
            return Err(format!(
                "shell cell {s} of {} has {whole:.6} m³ and its pieces have {sum:.6} m³",
                ix.name(shell.inst)
            ));
        }
    }
    let dropped: f64 = row.dropped.iter().map(volume).sum();
    if dropped > MOST_DROPPED {
        return Err(format!(
            "{:.3} cm³ was dropped as slivers, more than 1 cm³",
            dropped * 1.0e6
        ));
    }
    Ok(())
}

/// The pairs of children of one shell cell whose boxes overlap and that G2 does not already cover: the ones G5 owes a
/// separation for.
pub fn sibling_pairs(ix: &Index, children: &[(CellAddr, u32)]) -> Vec<(CellAddr, CellAddr, bool)> {
    let boxes: Vec<_> = children
        .iter()
        .filter_map(|(at, _)| ix.cell(*at).map(|c| c.bounds))
        .collect();
    let mut out = Vec::new();
    for Pair { a, b, axis } in pairs(&boxes) {
        if let (Some((x, p)), Some((y, q))) = (children.get(a), children.get(b)) {
            let both_final = matches!((x, y), (CellAddr::Body(..), CellAddr::Body(..)));
            if p == q && !both_final {
                out.push((*x, *y, axis));
            }
        }
    }
    out
}

/// G5 for one claim: every removed cell was cut from the target, lies in the region the claim states, and lies in the
/// bound its role gives it.
pub fn claim_is_local(ix: &Index, index: usize, claim: &ClaimRow) -> Result<String, Fail> {
    let bounds = bound(ix, claim)?;
    let cells = ix.removed.get(index).map_or(&[][..], |v| v);
    for (k, cell) in cells.iter().enumerate() {
        if ix.removed_from(index, k).is_none() {
            return Err(Fail::Refuted(format!(
                "removed cell {k} is not a piece of a shell cell of {}",
                ix.name(claim.target)
            )));
        }
        let held = |set: &Vec<_>| !set.is_empty() && inside(set, &cell.pts, T_IN);
        if !claim.region.iter().any(held) {
            return Err(Fail::Refuted(format!(
                "removed cell {k} reaches outside the region of its claim"
            )));
        }
        if let Some(sets) = &bounds {
            if !sets.iter().any(held) {
                return Err(Fail::Refuted(format!(
                    "removed cell {k} reaches outside what a void of role {:?} may take",
                    claim.role
                )));
            }
        }
    }
    let volume: f64 = claim.removed.iter().map(volume).sum();
    Ok(match bounds {
        Some(_) => format!("{:?} of {volume:.4} m³ within its bound", claim.role),
        None => format!(
            "{:?} of {volume:.4} m³ within its region; bounded by H1",
            claim.role
        ),
    })
}

/// The polygons of a claim's region on its host face, in the face's own coordinates (x to the right, y up).
pub fn profile(claim: &ClaimRow, face: &FaceRow) -> Result<Vec<Convex>, Fail> {
    let f = &face.frame;
    let far = 4.0 * orbit_base::num::WORLD_MAX;
    let mut out = Vec::new();
    for piece in &claim.region {
        let mut shape = Convex::rect(-far, far, -far, far);
        for p in piece {
            let n = V2::new(p.n.dot(f.x), p.n.dot(f.y));
            let size = n.length();
            // The planes of the two faces themselves, and none other, are parallel to the face.
            if size > 1.0e-6 {
                shape = shape.clip(n / size, -p.distance(f.origin) / size);
            }
        }
        if shape
            .corners()
            .iter()
            .any(|c| c.x.abs() >= far || c.y.abs() >= far)
        {
            return Err(Fail::Refuted("the claim's region is not bounded".into()));
        }
        out.push(shape);
    }
    Ok(out)
}

/// The fill test, for a guest whose class has one: inside each edge of the void that needs a margin, the strip from `fill`
/// to `fill` + 10 mm deep is covered by the guest's cells, projected on the host face.
///
/// The strip is taken from the void drawn in by `fill` on every side, so that the gap the guest is allowed along one edge
/// is not held against it at the end of the next. An edge along another convex piece of the same void is no edge of it.
pub fn guest_fills(ix: &Index, claim: &ClaimRow) -> Result<(), Fail> {
    let Some(face) = &claim.face else {
        return Ok(());
    };
    let Some(spec) = ix.class_spec(claim.claimant) else {
        return Ok(());
    };
    let fill = spec.fill.metres();
    if fill <= 0.0 {
        return Ok(());
    }
    let [left, right, bottom, top] = spec.margins.map(|m| m.metres());
    let f = &face.frame;
    let covers: Vec<Convex> = ix
        .cells_of(claim.claimant)
        .iter()
        .map(|(_, _, c)| {
            Convex::hull(c.pts.iter().map(|p| {
                let q = f.local_point(*p);
                V2::new(q.x, q.y)
            }))
        })
        .collect();
    let shapes = profile(claim, face)?;
    for (i, shape) in shapes.iter().enumerate() {
        let inner = shape
            .sides()
            .fold(shape.clone(), |rest, s| rest.clip(s.n, s.d - fill));
        for s in shape.sides() {
            let (margin, side) = if s.n.x.abs() >= s.n.y.abs() {
                if s.n.x < 0.0 {
                    (left, "left")
                } else {
                    (right, "right")
                }
            } else if s.n.y < 0.0 {
                (bottom, "bottom")
            } else {
                (top, "top")
            };
            if margin <= 0.0 {
                continue;
            }
            let along = s.n.perp();
            let mut strips = vec![inner.clip(-s.n, -(s.d - fill - STRIP))];
            for (_, other) in shapes.iter().enumerate().filter(|(j, _)| *j != i) {
                // Where the next piece begins just beyond this edge, the void goes on.
                let beyond = other.clip(-s.n, -(s.d - T_IN)).clip(s.n, s.d + 0.001);
                if beyond.is_flat() || !beyond.corners().iter().any(|p| s.n.dot(*p) <= s.d + TOL) {
                    continue;
                }
                let (lo, hi) = beyond
                    .corners()
                    .iter()
                    .map(|p| along.dot(*p))
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| {
                        (a.min(t), b.max(t))
                    });
                strips = strips
                    .iter()
                    .flat_map(|p| [p.clip(along, lo), p.clip(-along, -hi)])
                    .filter(|p| !p.is_flat())
                    .collect();
            }
            for strip in strips.iter().filter(|p| !p.is_flat()) {
                let open = uncovered(strip, &covers);
                if !within(open, strip.perimeter() * T_IN) {
                    return Err(Fail::Refuted(format!(
                        "{} does not fill its void: {:.1} cm² along the {side} edge is open, deeper than {}",
                        ix.name(claim.claimant),
                        open * 1.0e4,
                        mm(fill)
                    )));
                }
            }
        }
    }
    Ok(())
}
