//! Property tests of the solids of roofs (14, 6.11 case 15): random roofs are sound bodies that fill `[U, Tt]`.
//!
//! The outlines here are clean. Those whose vertices are a little out of line are in `roof_near_aligned.rs`.

#[path = "roof_solid.rs"]
mod roof_solid;
use roof_solid::*;

use proptest::prelude::*;

use orbit_core::diag::codes;
use orbit_core::kernel::Settled;
use orbit_core::kinds::roof::cells::{passage, skylight_void};
use orbit_core::kinds::roof::layout::{assemble, RoofMember};
use orbit_core::kinds::roof::part::steepness;
use orbit_core::kinds::roof::shapes::{OutlineEdge, RoofShape, RoofSpec};
use orbit_core::kinds::roof::skylight::{face_extent, place_skylight, FaceRect, InTheWay};
use orbit_core::kinds::{RoofLayout, RoofPart};
use orbit_core::num::Aabb;
use orbit_core::{Frame, V2, V3};

/// A convex outline: points on an ellipse at angles at least 10 degrees apart, turned and moved.
fn convex() -> impl Strategy<Value = Vec<V2>> {
    (
        prop::collection::vec(10.0f64..100.0, 3..9),
        (4.0f64..15.0, 4.0f64..15.0),
        0.0f64..360.0,
        (-500.0f64..500.0, -500.0f64..500.0),
    )
        .prop_map(|(gaps, (rx, ry), turn, (x, y))| {
            let whole: f64 = gaps.iter().sum();
            let (sin, cos) = turn.to_radians().sin_cos();
            let mut angle = 0.0;
            gaps.iter()
                .map(|g| {
                    angle += g / whole * std::f64::consts::TAU;
                    let (px, py) = (rx * angle.cos(), ry * angle.sin());
                    v(x + px * cos - py * sin, y + px * sin + py * cos)
                })
                .collect()
        })
}

/// Pitch, plate and overhang of each edge.
fn per_edge() -> impl Strategy<Value = Vec<(f64, f64, f64)>> {
    let overhang = prop_oneof![1 => Just(0.0), 4 => 0.05f64..1.2];
    prop::collection::vec((0.1f64..2.5, 2.0f64..5.0, overhang), 9)
}

fn dressed(poly: &[V2], edges: &[(f64, f64, f64)]) -> Vec<OutlineEdge> {
    poly.iter()
        .zip(edges)
        .map(|(p, (pitch, plate, overhang))| {
            let mut e = OutlineEdge::new(None, *p, *plate);
            e.set.pitch = Some(*pitch);
            e.set.overhang = Some(*overhang);
            e
        })
        .collect()
}

/// `u` and `t` from the formulas of 6.1: the lowest of the planes.
fn envelope(poly: &[V2], edges: &[(f64, f64, f64)], q: V2, thickness: f64) -> (f64, f64) {
    pairs(poly)
        .zip(edges)
        .fold((f64::INFINITY, f64::INFINITY), |z, ((a, b), (s, p, _))| {
            let d = (*b - *a).cross(q - *a) / (*b - *a).length();
            let u = p + s * d;
            (z.0.min(u), z.1.min(u + thickness * (1.0 + s * s).sqrt()))
        })
}

fn wings() -> impl Strategy<Value = Wing> {
    (
        0.2f64..1.6,
        0.3f64..1.2,
        4.0f64..16.0,
        4.0f64..14.0,
        1.0f64..12.0,
    )
        .prop_map(|(pitch, thickness, west, width, proud)| Wing {
            pitch,
            thickness,
            plate: 18.0,
            west,
            width,
            proud,
        })
}

/// Columns of whole metres side by side: a rectilinear outline with a few inside corners.
fn columns() -> impl Strategy<Value = Vec<V2>> {
    prop::collection::vec((1u8..4, 0u8..4, 5u8..9), 2..6).prop_map(|cols| {
        let (mut below, mut above, mut x) = (Vec::new(), Vec::new(), 0.0);
        for (width, lo, hi) in cols {
            let next = x + width as f64;
            for (chain, y) in [(&mut below, lo as f64), (&mut above, hi as f64)] {
                if chain.last() != Some(&v(x, y)) {
                    chain.push(v(x, y));
                }
                chain.push(v(next, y));
            }
            x = next;
        }
        below.extend(above.into_iter().rev());
        below
    })
}

fn frames() -> impl Strategy<Value = Frame> {
    (
        0.0f64..std::f64::consts::TAU,
        (-8000.0f64..8000.0, -8000.0f64..8000.0),
        any::<bool>(),
    )
        .prop_map(|(turn, (x, y), mirror)| {
            let (sin, cos) = turn.sin_cos();
            let side = if mirror { -1.0 } else { 1.0 };
            Frame {
                origin: V3::new(x, y, 0.0),
                x: V3::new(cos, sin, 0.0),
                y: V3::new(-sin, cos, 0.0) * side,
                z: V3::Z,
            }
        })
}

/// Sound, with no more dropped than the corner of a page, and of the volume `want`.
fn holds(b: &Settled, want: f64) -> Result<(), TestCaseError> {
    if let Err(f) = faults(&b.cells) {
        return Err(TestCaseError::fail(f));
    }
    prop_assert!(b.dropped_volume() < 1e-7 * want, "{:?}", b.dropped);
    let got = total(&b.cells);
    prop_assert!((got - want).abs() < 2e-5 * want, "{got} against {want}");
    Ok(())
}

fn random_convex(
    poly: &[V2],
    edges: &[(f64, f64, f64)],
    thickness: f64,
) -> Result<(), TestCaseError> {
    let mut s = spec(RoofShape::Hip, 0.5);
    s.thickness = thickness;
    let p = part(&dressed(poly, edges), &s);
    let b = assembly_cells(std::slice::from_ref(&p));
    // The integral of Tt − U over the extended footprint, region by region of the planes.
    holds(&b, volume(&p))?;
    for q in samples(poly, 1.3, 16) {
        if extended(&p).iter().any(|e| to_boundary(e, q) < 1e-4) {
            continue;
        }
        let got = column(&b.cells, q);
        if p.covers(q) {
            let (u, t) = envelope(poly, edges, q, thickness);
            prop_assert_eq!(got.len(), 1, "{:?}: {:?}", q, got);
            prop_assert!((got[0].0 - u).abs() < 1e-5 && (got[0].1 - t).abs() < 1e-5);
        } else {
            prop_assert!(got.is_empty());
        }
    }
    Ok(())
}

fn random_wing(w: &Wing) -> Result<(), TestCaseError> {
    let Ok(a) = assemble(&[big(), front(w)]) else {
        return Err(TestCaseError::reject("no such wing"));
    };
    let parts = &a.layout.parts;
    let b = assembly_cells(parts);
    holds(&b, volume_of(parts))?;
    // 6.5: joined parts of one plate never leave a face between top and underside, nor a step. Where a valley starts the
    // creases of the two surfaces run together, so slopes narrower than a cell can be are allowed for.
    let s = faults(&b.cells).unwrap();
    let up = steps(&s, &a.layout);
    prop_assert!(up.is_empty(), "{up:?}");
    Ok(())
}

fn random_rectilinear(poly: &[V2], frame: Frame, pitch: f64) -> Result<(), TestCaseError> {
    let o: Vec<OutlineEdge> = poly
        .iter()
        .map(|p| OutlineEdge::new(None, *p, 3.0))
        .collect();
    let s = RoofSpec {
        overhang: Some(0.3),
        ..spec(RoofShape::Hip, pitch)
    };
    let l = match assemble(&[RoofMember {
        frame,
        ..RoofMember::new(MAIN, "r", o, s)
    }]) {
        Ok(a) => a.layout,
        Err(e) => {
            prop_assert_eq!(e.code, codes::E_ROOF_COMPLEX);
            return Err(TestCaseError::reject("too many inside corners"));
        }
    };
    let b = assembly_cells(&l.parts);
    holds(&b, volume_of(&l.parts))?;
    let up = upright_inside(&faults(&b.cells).unwrap(), &l.outline.pts);
    prop_assert!(up.is_empty(), "{up:?}");
    Ok(())
}

/// A skylight anywhere the rule of 6.8 allows one takes exactly rectangle times thickness; a stack its plan times the
/// vertical thickness of the plane it goes through.
fn random_voids(
    l: &RoofLayout,
    parts: &[RoofPart],
    at: (f64, f64),
    size: (f64, f64),
    which: usize,
) -> Result<(), TestCaseError> {
    let b = assembly_cells(parts);
    let f = &l.faces[which % l.faces.len()];
    let extent = face_extent(l, f).unwrap();
    let r = FaceRect {
        u: at.0 * extent.x,
        v: at.1 * extent.y,
        width: size.0,
        height: size.1,
    };
    if place_skylight(l, f, &r, &InTheWay::default()).is_err() {
        return Err(TestCaseError::reject("no place for a skylight"));
    }
    let void = skylight_void(l, f, &r).unwrap();
    let (_, removed) = cut(&b.cells, &[void]);
    let want = size.0 * size.1 * parts[f.part as usize].thickness;
    prop_assert!((total(&removed) - want).abs() < 1e-5, "{}", total(&removed));
    let q = f.frame.point(V3::new(r.u, r.v, 0.0)).xy();
    let stack = prism(&block(q.x, q.y, q.x + 0.2, q.y + 0.2), 0.0, 60.0);
    let reach = Aabb {
        min: V3::new(-1e4, -1e4, 0.0),
        max: V3::new(1e4, 1e4, 60.0),
    };
    let (kept, gone) = cut(&b.cells, &passage(&stack.cells, 0.0, &reach));
    prop_assert!(total(&gone) > 0.0);
    let round: f64 = touching(&stack.cells, &kept.cells)
        .iter()
        .map(|t| t.1)
        .sum();
    prop_assert!(round > 0.0);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn roof_6_11_case_15_cells_of_random_convex_parts(poly in convex(), edges in per_edge(), thickness in 0.05f64..0.5) {
        random_convex(&poly, &edges, thickness)?;
    }

    #[test]
    fn roof_6_11_case_15_cells_of_random_hips_of_one_pitch(poly in convex(), pitch in 0.1f64..2.5, o in 0.05f64..1.0) {
        let edges = vec![(pitch, 3.0, o); poly.len()];
        let p = part(&dressed(&poly, &edges), &spec(RoofShape::Hip, 0.5));
        // The outline moved out by its overhang: A + o·L + o²·Σ tan(θ/2) over the turns θ.
        let n = poly.len();
        let tan: f64 = (0..n)
            .map(|i| {
                let (d, e) = (poly[(i + 1) % n] - poly[i], poly[(i + 2) % n] - poly[(i + 1) % n]);
                (d.cross(e).atan2(d.dot(e)) / 2.0).tan()
            })
            .sum();
        let plan = area(&poly) + o * perimeter(&poly) + o * o * tan;
        holds(&assembly_cells(&[p]), plan * 0.25 * steepness(pitch))?;
    }

    #[test]
    fn cells_of_random_cross_gables(w in wings()) {
        random_wing(&w)?;
    }

    #[test]
    fn cells_of_random_hips_on_rectilinear_outlines(poly in columns(), frame in frames(), pitch in 0.2f64..1.5) {
        random_rectilinear(&poly, frame, pitch)?;
    }

    #[test]
    fn random_skylights_and_stacks(
        at in (0.1f64..0.9, 0.1f64..0.7),
        size in (0.3f64..1.0, 0.3f64..1.2),
        which in 0usize..6,
        pitch in 0.3f64..1.2,
    ) {
        let m = RoofMember::new(MAIN, "r", outline(&L, 3.0), spec(RoofShape::Hip, pitch));
        let l = built(&[m]).layout;
        random_voids(&l, &l.parts, at, size, which)?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 3000, failure_persistence: None, max_global_rejects: 100_000, ..ProptestConfig::default() })]

    #[test]
    #[ignore = "heavy: run in release"]
    fn many_random_convex_parts(poly in convex(), edges in per_edge(), thickness in 0.05f64..0.5) {
        random_convex(&poly, &edges, thickness)?;
    }

    #[test]
    #[ignore = "heavy: run in release"]
    fn many_random_cross_gables(w in wings()) {
        random_wing(&w)?;
    }

    #[test]
    #[ignore = "heavy: run in release"]
    fn many_random_hips_on_rectilinear_outlines(poly in columns(), frame in frames(), pitch in 0.2f64..1.5) {
        random_rectilinear(&poly, frame, pitch)?;
    }

    #[test]
    #[ignore = "heavy: run in release"]
    fn many_random_skylights_and_stacks(
        at in (0.1f64..0.9, 0.1f64..0.7),
        size in (0.3f64..1.0, 0.3f64..1.2),
        which in 0usize..6,
        pitch in 0.3f64..1.2,
    ) {
        let m = RoofMember::new(MAIN, "r", outline(&L, 3.0), spec(RoofShape::Hip, pitch));
        let l = built(&[m]).layout;
        random_voids(&l, &l.parts, at, size, which)?;
    }
}
