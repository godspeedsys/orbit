//! The assembly functions of 6.5 and the outputs of 6.9: what stage 3 builds on, on fixed and on random assemblies.

#[path = "roof_model.rs"]
mod roof_model;
use roof_model::*;

use proptest::prelude::*;

use orbit_core::diag::codes;
use orbit_core::kernel::ConvexRegion;
use orbit_core::kinds::roof::assembly::{
    combine, outline as outline_of, seams, tiles, top_region, trimmed_top, trimmed_under,
    under_region,
};
use orbit_core::kinds::roof::dormer::{dormer_layout, DormerSpec};
use orbit_core::kinds::roof::layout::{assemble, sloped_area, RoofMember};
use orbit_core::kinds::roof::part::{shell_at, steepness};
use orbit_core::kinds::roof::shapes::{OutlineEdge, RoofShape, RoofSpec};
use orbit_core::kinds::roof::skylight::{place_skylight, FaceRect, InTheWay, MARGIN};
use orbit_core::kinds::{EdgeKind, RoofFace, RoofPart};
use orbit_core::{InstId, V2, V3};

fn member(id: u128, o: Vec<OutlineEdge>, s: RoofSpec) -> RoofMember {
    RoofMember::new(InstId(id), format!("r{id}"), o, s)
}

fn north(s: RoofSpec) -> RoofSpec {
    RoofSpec {
        ridge_dir: Some(v(0.0, 1.0)),
        ..s
    }
}

// ---- The regions stage 3 cuts with ----

fn holds(r: &ConvexRegion, p: V3) -> bool {
    r.planes.iter().all(|h| h.n.dot(p) <= h.d)
}

/// Runs the recipe at the top of `assembly.rs` on points instead of cells: every point of the shell belongs to the net
/// cells of exactly one part, and every other point to none.
#[track_caller]
fn the_recipe_gives_the_shell(parts: &[RoofPart]) {
    let regions: Vec<Vec<(ConvexRegion, ConvexRegion)>> = parts
        .iter()
        .map(|p| {
            tiles(p)
                .iter()
                .map(|t| (top_region(p, t), under_region(p, t)))
                .collect()
        })
        .collect();
    let sides: Vec<Vec<V2>> = parts.iter().flat_map(tiles).collect();
    let all: Vec<V2> = sides.iter().flatten().copied().collect();
    let mut shell_points = 0;
    for q in samples(&all, 0.2, 22) {
        // The side planes themselves belong to both of their tiles.
        if sides.iter().any(|t| to_boundary(t, q) < 1e-6) {
            continue;
        }
        let shell = shell_at(parts, q);
        for step in 0..60 {
            let z = 2.0 + 0.153 * f64::from(step);
            let p = q.with_z(z);
            if shell.is_some_and(|(u, t)| (z - u).abs() < 1e-6 || (z - t).abs() < 1e-6) {
                continue;
            }
            let top: Vec<bool> = regions
                .iter()
                .map(|r| r.iter().any(|t| holds(&t.0, p)))
                .collect();
            let under: Vec<bool> = regions
                .iter()
                .map(|r| r.iter().any(|t| holds(&t.1, p)))
                .collect();
            let net = (0..parts.len())
                .filter(|k| top[*k] && !under[*k])
                .filter(|k| !under[k + 1..].contains(&true) && !top[..*k].contains(&true))
                .count();
            let want = shell.is_some_and(|(u, t)| u < z && z < t);
            assert_eq!(net, usize::from(want), "{p:?}");
            shell_points += net;
        }
    }
    assert!(shell_points > 50, "{shell_points}");
}

/// The tiles of a part are disjoint and make up its extended footprint.
#[track_caller]
fn tiles_divide(p: &RoofPart) {
    let t = tiles(p);
    for q in samples(&t.concat(), 0.1, 40) {
        if t.iter().any(|t| to_boundary(t, q) < 1e-6) {
            continue;
        }
        let on = t.iter().filter(|t| in_polygon(t, q)).count();
        assert_eq!(on, usize::from(p.covers(q)), "{q:?}");
    }
}

#[test]
fn roof_6_5_the_recipe_of_stage_3_on_points() {
    for w in [
        MODEL_B,
        Wing {
            pitch: 0.5,
            ..MODEL_B
        },
        Wing {
            pitch: 10.0 / 12.0,
            thickness: 0.5,
            ..MODEL_B
        },
    ] {
        let a = cross_gable(&w);
        the_recipe_gives_the_shell(&a.layout.parts);
        a.layout.parts.iter().for_each(tiles_divide);
    }
    for shape in [RoofShape::Gable, RoofShape::Hip] {
        let a = built(&[member(1, outline(&L, 3.0), spec(shape, 0.75))]);
        the_recipe_gives_the_shell(&a.layout.parts);
        a.layout.parts.iter().for_each(tiles_divide);
    }
}

#[test]
fn a_part_that_reaches_a_corner_of_another_has_disjoint_tiles() {
    // A gable end against a longer wall: ring, run-out and footprint all meet at one corner.
    let a = built(&[
        member(1, rect(12.0, 6.0, 3.0), spec(RoofShape::Hip, 0.5)),
        RoofMember {
            joins: Some(InstId(1)),
            ..member(
                2,
                {
                    let mut o = outline(&[(2.0, 0.0), (2.0, -3.0), (5.0, -3.0), (5.0, 0.0)], 3.0);
                    o[3].set.kind = Some(EdgeKind::Open);
                    o
                },
                north(spec(RoofShape::Gable, 0.7)),
            )
        },
    ]);
    a.layout.parts.iter().for_each(tiles_divide);
    the_recipe_gives_the_shell(&a.layout.parts);
    creased(&a.layout.parts);
    consistent(&a.layout);
}

// ---- Outputs (6.9) ----

#[test]
fn roof_6_9_outputs_of_one_part() {
    let (w, d, k, t, o) = (10.0, 8.0, 0.75, 0.25, 0.3);
    let over = (w + 2.0 * o) * (d + 2.0 * o);
    for shape in [RoofShape::Gable, RoofShape::Hip] {
        let l = built(&[member(1, rect(w, d, 3.0), spec(shape, k))]).layout;
        close(l.plate, 3.0);
        close(l.ridge, 3.0 + k * d / 2.0 + t * steepness(k));
        close(l.eave, 3.0 - k * o + t * steepness(k));
        within(sloped_area(&l), over * steepness(k), 1e-9);
        assert_eq!(l.outline.pts, [v(0.0, 0.0), v(w, 0.0), v(w, d), v(0.0, d)]);
        assert_eq!(
            (l.main, l.members.as_slice(), l.attic.is_none()),
            (InstId(1), &[InstId(1)][..], true)
        );
        assert_eq!(l.faces.len(), if shape == RoofShape::Hip { 4 } else { 2 });
        consistent(&l);
    }
    // A shed: the ridge is its high edge, overhang and all.
    let shed = RoofSpec {
        low: Some("south".into()),
        ..spec(RoofShape::Shed, 0.25)
    };
    let l = built(&[member(1, rect(w, d, 3.0), shed)]).layout;
    close(l.ridge, 3.0 + 0.25 * (d + o) + t * steepness(0.25));
    close(l.eave, 3.0 - 0.25 * o + t * steepness(0.25));
    within(sloped_area(&l), over * steepness(0.25), 1e-9);
    consistent(&l);
    // A flat roof: ridge and eave are its top.
    let l = built(&[member(1, rect(w, d, 3.0), spec(RoofShape::Flat, 0.0))]).layout;
    close(l.ridge, l.eave);
    close(l.ridge - l.plate, t);
    consistent(&l);
    // Two pitches: each of the four planes is there, and the areas add up to more than the lower pitch gives.
    for (shape, faces) in [(RoofShape::Gambrel, 4), (RoofShape::Mansard, 8)] {
        let l = built(&[member(1, rect(w, d, 3.0), RoofSpec::new(shape))]).layout;
        assert_eq!(l.faces.len(), faces);
        consistent(&l);
    }
}

#[test]
fn roof_6_9_the_outline_goes_round_a_courtyard() {
    // Four flat roofs, one along each side, overlapping at the corners.
    let flat = |id: u128, p: (f64, f64), q: (f64, f64)| RoofMember {
        joins: (id > 1).then_some(InstId(1)),
        ..member(
            id,
            outline(&[p, (q.0, p.1), q, (p.0, q.1)], 3.0),
            spec(RoofShape::Flat, 0.0),
        )
    };
    let mut roofs = vec![
        flat(1, (0.0, 0.0), (10.0, 2.0)),
        flat(2, (8.0, 0.0), (10.0, 9.0)),
        flat(3, (0.0, 7.0), (10.0, 9.0)),
        flat(4, (0.0, 0.0), (2.0, 9.0)),
    ];
    roofs[2].joins = Some(InstId(2));
    let l = built(&roofs).layout;
    assert_eq!((l.outline.pts.len(), l.outline.holes.len()), (4, 1));
    close(area(&l.outline.pts), 90.0);
    close(area(&l.outline.holes[0]), -6.0 * 5.0);
    // The top is one level surface, each place of it once.
    let o = 0.3;
    within(
        sloped_area(&l),
        (10.0 + 2.0 * o) * (9.0 + 2.0 * o) - (6.0 - 2.0 * o) * (5.0 - 2.0 * o),
        1e-9,
    );
    creased(&l.parts);
}

#[test]
fn a_vertex_in_the_middle_of_a_wall_does_not_cost_a_face() {
    // Found by the random test: the planes of the two halves of a wall are equal but for the last bits.
    let p = [
        (0.0, 0.0),
        (3.0, 0.0),
        (7.0, 0.0),
        (7.0, 5.0),
        (3.0, 5.0),
        (0.0, 5.0),
    ];
    for pitch in [1.2726395637133625, 0.1, 0.7, 10.0 / 12.0, 1.1] {
        let l = built(&[member(1, outline(&p, 3.0), spec(RoofShape::Hip, pitch))]).layout;
        assert_eq!(l.faces.len(), 4);
        // 6.1: an overhang nobody wrote is less on a pitch steeper than 12:12.
        let o = 0.3f64.min(0.3 / pitch);
        let plan = (7.0 + 2.0 * o) * (5.0 + 2.0 * o);
        within(sloped_area(&l), plan * steepness(pitch), 1e-9);
        consistent(&l);
    }
}

#[test]
fn of_equal_heights_the_earlier_part_has_the_surface() {
    // Two flat roofs crossing: the first is whole, the second is what lies beside it.
    let flat = |id, p: &[(f64, f64)]| {
        let s = RoofSpec {
            overhang: Some(0.0),
            ..spec(RoofShape::Flat, 0.0)
        };
        member(id, outline(p, 3.0), s)
    };
    let bar = flat(1, &[(0.0, 0.0), (9.0, 0.0), (9.0, 2.0), (0.0, 2.0)]);
    let post = RoofMember {
        joins: Some(InstId(1)),
        ..flat(2, &[(4.0, -3.0), (5.0, -3.0), (5.0, 5.0), (4.0, 5.0)])
    };
    let l = built(&[bar, post]).layout;
    for trims in [trimmed_top(&l.parts), trimmed_under(&l.parts)] {
        let of = |k: usize| -> f64 {
            let own = trims.iter().filter(|t| t.part == k);
            own.flat_map(|t| &t.plan).map(|p| area(p)).sum()
        };
        within(of(0), 18.0, 1e-9);
        within(of(1), 6.0, 1e-9);
    }
}

#[test]
fn an_outline_joins_what_is_one_wall() {
    // The west wall of the L is the rake of the bar and an eave of the stem. With labels they stay apart.
    let one = built(&[member(1, outline(&L, 3.0), spec(RoofShape::Gable, 0.75))]);
    assert_eq!(one.layout.outline.pts.len(), 6);
    assert_eq!(outline_of(&one.layout.parts).unwrap()[0].len(), 7);
}

// ---- Steps (6.5) ----

/// The bar and the stem of the L as two roofs, the stem's plate higher by `up`.
fn uneven(up: f64) -> Vec<RoofMember> {
    vec![
        member(
            1,
            outline(&[(0.0, 0.0), (12.0, 0.0), (12.0, 5.0), (0.0, 5.0)], 3.0),
            spec(RoofShape::Gable, 0.75),
        ),
        RoofMember {
            joins: Some(InstId(1)),
            ..member(
                2,
                outline(
                    &[(0.0, 3.0), (4.0, 3.0), (4.0, 10.0), (0.0, 10.0)],
                    3.0 + up,
                ),
                north(spec(RoofShape::Gable, 0.75)),
            )
        },
    ]
}

#[test]
fn roof_6_5_a_step_within_the_shell_is_a_note() {
    let a = built(&uneven(0.1));
    let steps: Vec<_> = a
        .notes
        .iter()
        .filter(|n| n.code == codes::N_ROOF_STEP)
        .collect();
    assert!(!steps.is_empty());
    for s in &steps {
        assert!(
            s.message.contains("`r2`") && s.message.contains("`r1`"),
            "{}",
            s.message
        );
        // On either side of it the shells differ in height and still overlap.
        let m = (s.at.0 + s.at.1) * 0.5;
        let n = (s.at.1 - s.at.0).perp() * (1e-4 / (s.at.1 - s.at.0).length());
        let two = [m + n, m - n].map(|q| shell_at(&a.layout.parts, q).unwrap());
        assert!((two[0].1 - two[1].1).abs() > 1e-3, "{two:?}");
        assert!(two[0].0 < two[1].1 && two[1].0 < two[0].1, "{two:?}");
    }
    consistent(&a.layout);
    the_recipe_gives_the_shell(&a.layout.parts);
    // Level they crease; higher by more than the shell is thick there is a way in.
    creased(&built(&uneven(0.0)).layout.parts);
    refused_as(&uneven(1.0), codes::E_ROOF_CLIFF);
}

/// Cliffs found by the exact check against cliffs found by looking: at points beside every line of every piece.
#[track_caller]
fn cliffs_are_where_they_are_seen(parts: &[RoofPart]) {
    let found = seams(parts);
    let near = |list: &[orbit_core::kinds::roof::assembly::Seam], q: V2| {
        list.iter().any(|s| {
            let d = s.b - s.a;
            let k = (d.dot(q - s.a) / d.dot(d)).clamp(0.0, 1.0);
            (s.a + d * k - q).length() < 2e-3
        })
    };
    let inside = |q: V2| parts.iter().any(|p| in_polygon(&p.footprint, q));
    let mut looked = 0;
    for poly in parts
        .iter()
        .flat_map(|p| std::iter::once(&p.footprint).chain(p.beyond()))
    {
        for (a, b) in pairs(poly) {
            let n = (*b - *a).perp() * (1e-4 / (*b - *a).length());
            for i in 0..40 {
                let q = *a + (*b - *a) * ((f64::from(i) + 0.5) / 40.0);
                if !(inside(q + n) && inside(q - n)) {
                    continue;
                }
                let [Some(l), Some(r)] = [q + n, q - n].map(|q| shell_at(parts, q)) else {
                    panic!("no roof beside {q:?}");
                };
                let open = (l.0 - r.1).max(r.0 - l.1);
                looked += 1;
                if open > 2e-3 {
                    assert!(
                        near(&found.cliffs, q),
                        "a cliff of {open} at {q:?} is not found"
                    );
                }
                if open < -2e-3 {
                    let ends = |s: &orbit_core::kinds::roof::assembly::Seam| {
                        (s.a - q).length() < 2e-2 || (s.b - q).length() < 2e-2
                    };
                    let on: Vec<_> = found
                        .cliffs
                        .iter()
                        .filter(|s| near(std::slice::from_ref(*s), q))
                        .collect();
                    assert!(
                        on.iter().all(|s| ends(s)),
                        "no cliff at {q:?}: {open}, {on:?}"
                    );
                }
            }
        }
    }
    assert!(looked > 0);
}

#[test]
fn roof_6_5_the_cliff_check_against_points() {
    for up in [0.0, 0.05, 0.2, 0.4, 0.7, 1.0, 2.0, -0.2, -1.0] {
        let parts: Vec<RoofPart> = uneven(up)
            .into_iter()
            .flat_map(|m| built(&[RoofMember { joins: None, ..m }]).layout.parts)
            .collect();
        let parts = combine(parts);
        cliffs_are_where_they_are_seen(&parts);
        assert_eq!(
            seams(&parts).cliffs.is_empty(),
            assemble(&uneven(up)).is_ok(),
            "{up}"
        );
    }
}

#[test]
fn a_part_alone_has_no_seams() {
    let a = built(&[member(1, rect(9.0, 7.0, 3.0), spec(RoofShape::Hip, 0.5))]);
    let s = seams(&a.layout.parts);
    assert!(s.cliffs.is_empty() && s.steps.is_empty());
    assert_eq!(combine(a.layout.parts.clone()), a.layout.parts);
    assert!(assemble(&[]).is_err());
}

#[test]
fn an_outline_with_many_inside_corners_is_quick_enough() {
    // Comb-shaped, eight teeth: the bound is generous, against something quadratic turning into something worse.
    let mut p = vec![(0.0, 0.0), (31.0, 0.0)];
    for i in (0..5).rev() {
        let x = f64::from(i) * 7.0;
        p.extend([(x + 3.0, 8.0), (x, 8.0)]);
        if i > 0 {
            p.extend([(x, 4.0), (x - 4.0, 4.0)]);
        }
    }
    let start = std::time::Instant::now();
    let a = built(&[member(1, outline(&p, 3.0), spec(RoofShape::Hip, 0.5))]);
    creased(&a.layout.parts);
    assert!(
        start.elapsed().as_secs() < 20,
        "{:?} for {} parts",
        start.elapsed(),
        a.layout.parts.len()
    );
}

// ---- Random assemblies ----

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
    prop::collection::vec((2u8..5, 0u8..3, 5u8..8), 2..4).prop_map(|cols| {
        let (mut below, mut above, mut x) = (Vec::new(), Vec::new(), 0.0);
        for (width, lo, hi) in cols {
            let next = x + f64::from(width);
            for (chain, y) in [(&mut below, f64::from(lo)), (&mut above, f64::from(hi))] {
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

proptest! {
    #![proptest_config(ProptestConfig { cases: 60, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn roof_6_4_random_wings_die_into_the_main_roof(w in wings()) {
        let a = match assemble(&[big(), front(&w)]) {
            Ok(a) => a,
            Err(e) => {
                // The one thing that can be wrong with a wing across the main eave at the main plate is its height. The
                // main ridge is 13 ft from the wall line.
                prop_assert_eq!(e.code, codes::E_ROOF_JOIN_HIGHER, "{}", e);
                let k = 10.0 / 12.0;
                let under = w.pitch * w.width / 2.0 - 13.0 * k;
                let top = under + w.thickness * steepness(w.pitch) - k * steepness(k);
                prop_assert!(under.max(top) > -1e-6, "{e}");
                return Ok(());
            }
        };
        let k = 10.0 / 12.0;
        let half = w.pitch * w.width / 2.0;
        let by_top = (half + w.thickness * steepness(w.pitch) - k * steepness(k)) / k;
        prop_assert!((extension_ft(&a.layout) - (half / k).max(by_top)).abs() < 1e-6);
        let s = seams(&a.layout.parts);
        prop_assert!(s.cliffs.is_empty(), "{:?}", s.cliffs);
        cliffs_are_where_they_are_seen(&a.layout.parts);
        consistent(&a.layout);
    }

    #[test]
    fn roof_6_5_random_hips_have_no_seams(poly in columns(), pitch in 0.2f64..1.5) {
        let o: Vec<OutlineEdge> = poly.iter().map(|p| OutlineEdge::new(None, *p, 3.0)).collect();
        let a = match assemble(&[member(1, o, spec(RoofShape::Hip, pitch))]) {
            Ok(a) => a,
            Err(e) => return Err(TestCaseError::fail(format!("{e}"))),
        };
        creased(&a.layout.parts);
        consistent(&a.layout);
        // With one pitch the area is that of the plan over the cosine, however the planes share it.
        let plan: f64 = a.layout.faces.iter().flat_map(|f| &f.plan).map(|p| area(p)).sum();
        prop_assert!((sloped_area(&a.layout) - plan * steepness(pitch)).abs() < 1e-7);
        for trims in [trimmed_top(&a.layout.parts), trimmed_under(&a.layout.parts)] {
            let sum: f64 = trims.iter().flat_map(|t| &t.plan).map(|p| area(p)).sum();
            prop_assert!((sum - plan).abs() < 1e-6, "{sum} against {plan}");
        }
        // The outline comes back as it was, but for the vertices in the middle of a side.
        prop_assert!((area(&a.layout.outline.pts) - area(&poly)).abs() < 1e-9);
        prop_assert!((perimeter(&a.layout.outline.pts) - perimeter(&poly)).abs() < 1e-9);
    }

    #[test]
    fn roof_6_7_random_dormers_fit_or_say_why(
        pitch in 0.3f64..1.5,
        at in 0.0f64..12.0,
        (width, setback, face) in (0.8f64..3.0, 0.0f64..4.0, 0.3f64..2.0),
        own in prop::option::of(0.2f64..1.5),
    ) {
        let host = built(&[member(1, rect(12.0, 9.0, 3.0), spec(RoofShape::Hip, pitch))]).layout;
        let f = host.faces.iter().find(|f| f.frame.x.x > 0.9).unwrap();
        let s = DormerSpec { width, setback, face, pitch: own, ..DormerSpec::new(InstId(9), "d", at) };
        // By hand: the ridge meets the plane of the host where this has risen as high, on either surface.
        let k = own.unwrap_or(pitch);
        let rise = face + k * width / 2.0;
        let end = setback + (rise.max(0.0) + (s.thickness * steepness(k)).max(0.0)) / pitch;
        let under = setback + (rise + 0.25 * steepness(pitch)) / pitch;
        let reach = end.max(under);
        let fits = reach < 4.5
            && at - width / 2.0 > reach
            && 12.0 - at - width / 2.0 > reach;
        match dormer_layout(&host, f, &s) {
            Ok(d) => {
                prop_assert!(fits, "{d:?}");
                prop_assert!((d.dies - end).abs() < 1e-9 && (d.attic_ends - under).abs() < 1e-9);
                prop_assert!((d.roof.plate - d.root - face).abs() < 1e-12);
            }
            Err(e) => {
                prop_assert!(!fits, "{e}");
                prop_assert!([codes::E_DORMER_ABOVE_RIDGE, codes::E_DORMER_OFF_FACE].contains(&e.code), "{e}");
                // In the middle of the roof only the height can be wrong.
                if reach >= 4.5 && at - width / 2.0 > 4.6 && 12.0 - at - width / 2.0 > 4.6 {
                    prop_assert_eq!(e.code, codes::E_DORMER_ABOVE_RIDGE, "{}", e);
                }
            }
        }
    }

    #[test]
    fn roof_6_8_random_skylights_against_their_corners(
        pitch in 0.2f64..1.5,
        (u, up) in (-0.5f64..12.0, -0.4f64..5.0),
        (width, height) in (0.3f64..2.0, 0.3f64..2.0),
    ) {
        let l = built(&[member(1, rect(12.0, 9.0, 3.0), spec(RoofShape::Hip, pitch))]).layout;
        let f: &RoofFace = l.faces.iter().find(|f| f.frame.x.x > 0.9).unwrap();
        // A plane of a hip roof is convex in plan, so the rectangle lies in it when its corners do. In the frame of the
        // face a corner is a point of the top surface; 0.25 along the normal below it is its place on the underside.
        let part = &l.parts[0];
        let s = part.surfaces();
        let mut least = f64::INFINITY;
        for (x, y) in [
            (u - MARGIN, up - MARGIN),
            (u + width + MARGIN, up - MARGIN),
            (u + width + MARGIN, up + height + MARGIN),
            (u - MARGIN, up + height + MARGIN),
        ] {
            let top = f.frame.point(V3::new(x, y, 0.0));
            let below = f.frame.point(V3::new(x, y, -0.25));
            for (p, z) in [(top, s.top(top.xy())), (below, s.under(below.xy()))] {
                // Another plane is lower there, or the roof has ended.
                let on = if part.covers(p.xy()) { z - p.z } else { -1.0 };
                least = least.min(on);
            }
        }
        let r = FaceRect { u, v: up, width, height };
        match place_skylight(&l, f, &r, &InTheWay::default()) {
            Ok(()) => prop_assert!(least > -1e-4, "{r:?} {least}"),
            Err(e) => {
                prop_assert_eq!(e.code, codes::E_SKYLIGHT_OFF_FACE);
                prop_assert!(least < -1e-9, "{e}");
            }
        }
    }
}

/// 6.5: a corner piece beside an `open` edge covers the eave strip of the part beyond it, and ends where that ends.
#[test]
fn roof_6_5_a_corner_piece_at_an_open_edge_stays_on_the_eaves() {
    // The outline of a 2 m wall that leans out by 2 mm per metre: one of its pieces is a wedge with its tip at (2, 0).
    let l = [
        (0.0, 0.0),
        (2.0, 0.0),
        (2.002, 1.0),
        (6.0, 1.0),
        (6.0, 6.0),
        (2.0, 6.0),
        (2.0, 5.0),
        (0.0, 5.0),
    ];
    let hip = RoofSpec {
        overhang: Some(0.3),
        ..spec(RoofShape::Hip, 0.75)
    };
    let alone = parts(&outline(&l, 3.0), &hip);
    let furthest = |parts: &[RoofPart]| {
        let plan: Vec<V2> = l.iter().map(|p| v(p.0, p.1)).collect();
        parts
            .iter()
            .flat_map(|p| p.beyond().flatten().copied().collect::<Vec<_>>())
            .filter(|q| !in_polygon(&plan, *q))
            .map(|q| to_boundary(&plan, q))
            .fold(0.0, f64::max)
    };
    assert!(furthest(&alone) > 100.0, "the tip of the wedge by itself");
    let together = combine(alone);
    within(furthest(&together), 0.3 * 2f64.sqrt(), 0.001);
    // The corner of the eaves by the tip is there.
    assert!(shell_at(&together, v(2.29, -0.29)).is_some());
}
