//! The cases of 6.11 that concern parts, shapes and pieces, by their closed forms. What they say of walls, cells and
//! joined parts belongs to the assembly.

#[path = "roof_util.rs"]
mod roof_util;
use roof_util::*;

use orbit_core::diag::codes;
use orbit_core::kinds::roof::part::{steepness, Remedy};
use orbit_core::kinds::roof::pieces::PieceRole;
use orbit_core::kinds::roof::shapes::{EdgeSet, OutlineEdge, Pitch, RoofShape, RoofSpec};
use orbit_core::kinds::EdgeKind;
use orbit_core::{Frame, V2, V3};

const S9: f64 = 9.0 / 12.0;

fn overhanging(mut s: RoofSpec, o: f64) -> RoofSpec {
    s.overhang = Some(o);
    s
}

#[test]
fn roof_6_11_case_01_gable() {
    let p = part(
        &rect(8.0, 6.0, 3.6),
        &overhanging(spec(RoofShape::Gable, S9), 0.45),
    );
    let s = p.surfaces();
    for x in [-0.45, 0.1, 4.0, 8.45] {
        close(s.under(v(x, 3.0)), 5.85);
        close(s.top(v(x, 3.0)), 6.1625);
        close(s.under(v(x, -0.45)), 3.2625);
        close(s.under(v(x, 6.45)), 3.2625);
        close(s.under(v(x, 0.0)), 3.6);
        close(s.under(v(x, 6.0)), 3.6);
    }
    // 6.6: the bevelled eave wall, 3.60 m at the outer face and 3.75 m at the inner face of a 200 mm wall.
    close(s.under(v(4.0, 0.2)), 3.75);
    assert!(p.covers(v(-0.45, -0.45)) && !p.covers(v(-0.46, 3.0)) && !p.covers(v(4.0, 6.46)));
    close(volume(&p), 8.9 * 6.9 * 0.3125);
    within(volume(&p), 19.1906, 5e-5);
    assert_eq!(edge(&p, "south").kind, EdgeKind::Eave);
    assert_eq!(edge(&p, "north").kind, EdgeKind::Eave);
    assert_eq!(edge(&p, "east").kind, EdgeKind::Gable);
    assert_eq!(edge(&p, "west").kind, EdgeKind::Gable);
}

#[test]
fn roof_6_11_case_02_hip() {
    let p = part(&rect(12.0, 8.0, 3.0), &spec(RoofShape::Hip, 0.5));
    let s = p.surfaces();
    // The ridge: 4 m long at plate + 2 m, and lower past both its ends.
    for x in [4.0, 6.0, 8.0] {
        close(s.under(v(x, 4.0)), 5.0);
    }
    assert!(s.under(v(3.99, 4.0)) < 5.0 && s.under(v(8.01, 4.0)) < 5.0);
    // Four hips at 45 degrees, each on to the corner of the eaves: two planes are equal along it, in u and in t.
    let o = 0.3;
    for (corner, d) in [
        (v(0.0, 0.0), v(1.0, 1.0)),
        (v(12.0, 0.0), v(-1.0, 1.0)),
        (v(12.0, 8.0), v(-1.0, -1.0)),
        (v(0.0, 8.0), v(1.0, -1.0)),
    ] {
        for k in [-o, -0.1, 0.0, 1.0, 4.0] {
            let q = corner + d * k;
            assert!(p.covers(q));
            close(s.under(q), 3.0 + 0.5 * k);
            close(s.top(q), 3.0 + 0.5 * k + 0.25 * steepness(0.5));
            let mut z: Vec<f64> = s.slopes.iter().map(|s| s.under(q)).collect();
            z.sort_by(f64::total_cmp);
            close(z[0], z[1]);
        }
    }
    // The plan of the planes: two trapezoids and two triangles.
    let regions = s.under_regions(&p.footprint);
    let areas: Vec<f64> = regions.iter().map(|(_, r)| area(r)).collect();
    assert_eq!(areas.len(), 4);
    for (got, want) in areas.iter().zip([32.0, 16.0, 32.0, 16.0]) {
        close(*got, want);
    }
}

#[test]
fn roof_6_11_case_03_shed() {
    let mut walls = rect(6.0, 4.0, 2.4);
    let p = part(&walls, &spec(RoofShape::Shed, 0.25));
    let s = p.surfaces();
    assert_eq!(s.slopes.len(), 1);
    close(s.under(v(3.0, 0.0)), 2.4);
    close(s.under(v(3.0, 4.0)), 3.4);
    // The side walls are trapezoids: they rise from the one height to the other.
    close(s.under(v(0.0, 1.0)), 2.65);
    close(s.under(v(6.0, 1.0)), 2.65);
    let kinds: Vec<EdgeKind> = p.edges.iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        [
            EdgeKind::Eave,
            EdgeKind::Gable,
            EdgeKind::High,
            EdgeKind::Gable
        ]
    );

    // `pitch: auto` from walls of 2.4 m and 3.4 m.
    walls[2].plate = 3.4;
    let auto = RoofSpec {
        pitch: Some(Pitch::Auto),
        ..RoofSpec::new(RoofShape::Shed)
    };
    close(edge(&part(&walls, &auto), "south").pitch, 0.25);
}

#[test]
fn roof_6_11_case_03_shed_on_an_l_has_one_plane_over_both_arms() {
    let p = part(&outline(&L, 2.4), &spec(RoofShape::Shed, 0.25));
    assert_eq!(p.footprint.len(), 6);
    let s = p.surfaces();
    assert_eq!(s.slopes.len(), 1);
    for (x, y) in [
        (11.0, 4.0),
        (1.0, 9.0),
        (2.0, 2.0),
        (12.2, 1.0),
        (4.1, 10.1),
    ] {
        assert!(p.covers(v(x, y)));
        close(s.under(v(x, y)), 2.4 + 0.25 * y);
    }
    assert!(!p.covers(v(5.0, 6.0)));
    // Both edges that face away from the low one are high.
    assert_eq!(edges_of(&p, EdgeKind::High).len(), 2);
}

#[test]
fn roof_6_11_case_04_gambrel() {
    let p = part(&rect(10.0, 8.0, 3.0), &RoofSpec::new(RoofShape::Gambrel));
    let s = p.surfaces();
    let (s1, s2, t) = (20.0f64 / 12.0, 7.0f64 / 12.0, 0.25);
    assert_eq!(s.slopes.len(), 4);
    within(s.under(v(5.0, 1.4)) - 3.0, 2.333, 5e-4);
    close(s.under(v(5.0, 1.4)) - 3.0, s1 * 1.4);
    close(s.under(v(5.0, 4.0)) - 3.0, 3.85);
    // The break: the lower pitch before it, the upper after it, on the underside at 1.4 m and on top nearer the eave.
    let nearer = t * (steepness(s1) - steepness(s2)) / (s1 - s2);
    let top_break = 1.4 - nearer;
    assert!(nearer > 0.18 && nearer < 0.182);
    let rise = |f: &dyn Fn(V2) -> f64, y: f64| (f(v(5.0, y + 1e-3)) - f(v(5.0, y))) / 1e-3;
    let (u, tt) = (|q| s.under(q), |q| s.top(q));
    within(rise(&u, 1.4 - 2e-3), s1, 1e-9);
    within(rise(&u, 1.4 + 1e-3), s2, 1e-9);
    within(rise(&tt, top_break - 2e-3), s1, 1e-9);
    within(rise(&tt, top_break + 1e-3), s2, 1e-9);
    // Below the break the lower plane stays the lower one, out over the eave.
    close(s.under(v(5.0, -0.18)), 3.0 - s1 * 0.18);
    // The top of a gable wall: four sloping faces, and none has half of it. The larger pair has 26.3% each, not the
    // "26% at most" of the case.
    let (low, high) = (1.4 * steepness(s1), 2.6 * steepness(s2));
    within(high / (2.0 * (low + high)), 0.2626, 1e-4);
}

#[test]
fn roof_6_11_case_05_mansard_with_a_flat_deck() {
    let p = part(
        &rect(10.0, 8.0, 3.0),
        &RoofSpec {
            upper_pitch: Some(0.0),
            ..RoofSpec::new(RoofShape::Mansard)
        },
    );
    let s = p.surfaces();
    // 20% of the shortest half-span, 4 m, at 36:12.
    let deck = 3.0 + 3.0 * 0.8;
    for (x, y) in [(5.0, 4.0), (0.8, 0.8), (9.2, 7.2), (2.0, 6.0)] {
        close(s.under(v(x, y)), deck);
        close(s.top(v(x, y)), deck + 0.25);
    }
    // Deck and slope meet: both surfaces are continuous, and the shell is never thinner than the deck.
    no_step(std::slice::from_ref(&p), &p.footprint, 3.0);
    for q in samples(&p.footprint, 0.0, 40) {
        assert!(s.top(q) - s.under(q) >= 0.25 - 1e-9);
    }
    let on_top = 0.8 - 0.25 * (steepness(3.0) - 1.0) / 3.0;
    close(s.top(v(5.0, on_top)), deck + 0.25);
    assert!(s.top(v(5.0, on_top - 0.01)) < deck + 0.25 - 0.02);
    // The eave of a steep roof hangs 100 mm out, not 300.
    assert!(p.edges.iter().all(|e| (e.overhang - 0.1).abs() < 1e-12));
}

/// The underside and the top of the L hip above the plate, from the statement of case 6.
fn l_hip(x: f64, y: f64) -> f64 {
    S9 * x
        .min(y)
        .min(12.0 - x)
        .min(10.0 - y)
        .min((5.0 - y).max(4.0 - x))
}

#[test]
fn roof_6_11_case_06_l_hip() {
    let plate = 3.0;
    let all = parts(&outline(&L, plate), &spec(RoofShape::Hip, S9));
    let footprints: Vec<Vec<V2>> = all.iter().map(|p| p.footprint.clone()).collect();
    assert_eq!(footprints.len(), 2);
    has_polygon(
        &footprints,
        &[(0.0, 0.0), (12.0, 0.0), (12.0, 5.0), (0.0, 5.0)],
    );
    has_polygon(
        &footprints,
        &[(0.0, 0.0), (4.0, 0.0), (4.0, 10.0), (0.0, 10.0)],
    );

    let thick = 0.25 * steepness(S9);
    let points: Vec<V2> = L.iter().map(|p| v(p.0, p.1)).collect();
    for q in samples(&points, 0.0, 80)
        .into_iter()
        .filter(|q| in_polygon(&points, *q))
    {
        close(top(&all, q.x, q.y), plate + l_hip(q.x, q.y) + thick);
        close(under(&all, q.x, q.y), plate + l_hip(q.x, q.y));
    }
    // The valley from (4,5) to (2,3): on it the roof is lower than on either side of it.
    for k in [0.5, 1.0, 1.5] {
        let at = |a: f64, b: f64| under(&all, 4.0 - k + a, 5.0 - k + b);
        close(at(0.0, 0.0), plate + S9 * k);
        assert!(at(0.1, -0.1) > at(0.0, 0.0) && at(-0.1, 0.1) > at(0.0, 0.0));
    }
    // Over the west wall, in the inside-corner overhang, and where the corner piece of one rectangle lies under the
    // strip of the other.
    close(under(&all, 0.15, 4.95), plate + 0.1125);
    close(under(&all, 4.29, 5.01), plate - 0.0075);
    close(under(&all, -0.001, 5.299), plate - 0.00075);
    no_step(&all, &points, S9);
}

#[test]
fn roof_6_11_case_06_l_hip_rotated_30_degrees() {
    let own = parts(&outline(&L, 3.0), &spec(RoofShape::Hip, S9));
    let (sin, cos) = (0.5, 3f64.sqrt() / 2.0);
    let frame = Frame {
        origin: V3::new(17.0, -6.0, 1.0),
        x: V3::new(cos, sin, 0.0),
        y: V3::new(-sin, cos, 0.0),
        z: V3::Z,
    };
    let turn = |x: f64, y: f64| frame.point(V3::new(x, y, 0.0)).xy();
    // Inside a rotated group the pieces are computed in the roof's own frame and then placed. An outline that is itself
    // drawn at 30 degrees has to come out the same.
    let placed: Vec<_> = own.iter().map(|p| p.placed(&frame)).collect();
    let mut oblique = outline(&L, 3.0);
    for e in &mut oblique {
        e.at = turn(e.at.x, e.at.y);
    }
    let drawn = parts(&oblique, &spec(RoofShape::Hip, S9));
    assert_eq!(drawn.len(), 2);
    for (p, d) in placed.iter().zip(&drawn) {
        assert!(same_polygon(&p.footprint, &d.footprint, 1e-9));
        assert_eq!(p.ring.len(), d.ring.len());
        assert_eq!(p.edges.len(), d.edges.len());
    }
    let mut seen = 0;
    for q in samples(
        &own.iter()
            .flat_map(|p| p.footprint.clone())
            .collect::<Vec<_>>(),
        0.4,
        70,
    ) {
        let w = turn(q.x, q.y);
        let want = orbit_core::kinds::roof::part::shell_at(&own, q);
        for roof in [&placed, &drawn] {
            match (want, orbit_core::kinds::roof::part::shell_at(roof, w)) {
                (Some(a), Some(b)) => {
                    close(b.0, a.0);
                    close(b.1, a.1);
                    seen += 1;
                }
                (a, b) => assert_eq!(a, b),
            }
        }
    }
    assert!(seen > 1000);
}

#[test]
fn roof_6_11_case_07_l_gable_decomposes_into_a_main_part_and_a_wing() {
    // The wing's extension is the assembly's; its plan and planes are decided here.
    let all = build(&outline(&L, 3.0), &spec(RoofShape::Gable, S9)).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].role, PieceRole::Main);
    assert_eq!(all[1].role, PieceRole::Wing { into: v(0.0, -1.0) });
    has_polygon(
        &[all[0].part.footprint.clone()],
        &[(0.0, 0.0), (12.0, 0.0), (12.0, 5.0), (0.0, 5.0)],
    );
    has_polygon(
        &[all[1].part.footprint.clone()],
        &[(0.0, 5.0), (4.0, 5.0), (4.0, 10.0), (0.0, 10.0)],
    );
    let main = std::slice::from_ref(&all[0].part);
    let wing = &all[1].part;
    // Over the main gable wall.
    close(under(main, 0.1, 4.0), 3.75);
    // The flush corner: the main slope, and the wing's eave.
    close(under(main, -0.2, 5.1), 3.0 - 0.075);
    close(under(std::slice::from_ref(wing), -0.1, 5.2), 3.0 - 0.075);
    let both = [all[0].part.clone(), wing.clone()];
    close(under(&both, -0.2, 5.1), 3.0 - 0.075);
    close(under(&both, -0.1, 5.2), 3.0 - 0.075);
    // The main eave beneath the wing is open and keeps its plane; the wing ends there without one.
    let open: Vec<_> = all[0]
        .part
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Open)
        .collect();
    assert_eq!(open.len(), 1);
    assert_eq!((open[0].a, open[0].b), (v(4.0, 5.0), v(0.0, 5.0)));
    assert!(open[0].bears_plane());
    let end: Vec<_> = wing
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Open)
        .collect();
    assert_eq!(
        (end.len(), end[0].bears_plane(), end[0].overhang),
        (1, false, 0.0)
    );
    close(wing.surfaces().under(v(2.0, 7.0)), 3.0 + S9 * 2.0);
}

#[test]
fn roof_6_11_case_10_unequal_corner() {
    let mut walls = rect(12.0, 8.0, 3.0);
    walls[0].set.overhang = Some(0.6);
    walls[3].set.overhang = Some(0.3);
    let p = part(&walls, &spec(RoofShape::Hip, S9));
    has_polygon(
        &p.ring,
        &[(0.0, 0.0), (-0.3, 0.0), (-0.3, -0.6), (0.0, -0.6)],
    );
    let s = p.surfaces();
    close(s.under(v(-0.3, -0.6)), 3.0 - 0.45);
    // The hip crosses the piece on y = x and leaves through its west side at (−0.3, −0.3).
    for k in [0.05, 0.15, 0.3] {
        close(s.under(v(-k, -k)), 3.0 - S9 * k);
        assert!(s.under(v(-k, -k - 0.01)) < s.under(v(-k, -k)) - 1e-3);
        close(s.under(v(-k, -k + 0.01)), s.under(v(-k, -k)));
    }
    assert!(p.covers(v(-0.3, -0.3)) && !p.covers(v(-0.301, -0.301)));
}

#[test]
fn roof_6_11_case_14_saltbox() {
    // The front wall 5.4 m, the back wall 2.7 m, 8 m apart: the ridge is where 5.4 + s·y = 2.7 + s·(8 − y).
    let mut walls = rect(10.0, 8.0, 5.4);
    walls[2].plate = 2.7;
    let p = part(&walls, &spec(RoofShape::Gable, S9));
    let s = p.surfaces();
    let ridge = (8.0 - 2.7 / S9) / 2.0;
    close(ridge, 2.2);
    close(s.under(v(5.0, ridge)), 5.4 + S9 * ridge);
    close(s.under(v(5.0, 0.0)), 5.4);
    close(s.under(v(5.0, 8.0)), 2.7);
    let slopes: Vec<usize> = [ridge - 0.01, ridge + 0.01]
        .iter()
        .map(|y| {
            let q = v(5.0, *y);
            s.slopes
                .iter()
                .position(|k| k.under(q) == s.under(q))
                .unwrap()
        })
        .collect();
    assert_ne!(slopes[0], slopes[1]);
    // Both walls are capped by the slope that rises from them.
    close(s.under(v(5.0, 0.2)), 5.4 + S9 * 0.2);
    close(s.under(v(5.0, 7.8)), 2.7 + S9 * 0.2);
    // The top ridge stands over the same line, since both planes have one vertical thickness.
    close(
        s.top(v(5.0, ridge)) - s.under(v(5.0, ridge)),
        0.25 * steepness(S9),
    );
}

#[track_caller]
fn refused(
    outline: &[OutlineEdge],
    s: &RoofSpec,
    code: &str,
) -> orbit_core::kinds::roof::part::RoofError {
    match build(outline, s) {
        Ok(p) => panic!("{} parts where {code} was expected", p.len()),
        Err(e) => {
            assert_eq!(e.code, code, "{e}");
            assert!(codes::ALL.contains(&e.code));
            e
        }
    }
}

#[test]
fn roof_6_11_case_16_gable_on_a_non_rectilinear_l() {
    let bent = [
        (0.0, 0.0),
        (12.0, 0.0),
        (12.0, 5.0),
        (5.0, 5.0),
        (2.0, 11.0),
        (-2.0, 9.0),
    ];
    let e = refused(
        &outline(&bent, 3.0),
        &spec(RoofShape::Gable, S9),
        codes::E_ROOF_GABLE_COMPLEX,
    );
    assert_eq!(e.remedies, [Remedy::Hip, Remedy::ExplicitParts]);
    // What it offers fits.
    assert!(build(&outline(&bent, 3.0), &spec(RoofShape::Hip, S9)).is_ok());
}

#[test]
fn roof_6_11_case_16_gable_on_a_plus() {
    let plus = &rectilinear()[5].1;
    let e = refused(
        &outline(plus, 3.0),
        &spec(RoofShape::Gable, S9),
        codes::E_ROOF_GABLE_COMPLEX,
    );
    assert!(e.message.contains("both sides"), "{e}");
    assert_eq!(e.piece.len(), 4);
}

#[test]
fn roof_6_11_case_16_remainder_off_a_gable_end() {
    let o = [
        (0.0, 0.0),
        (12.0, 0.0),
        (12.0, 4.0),
        (6.0, 4.0),
        (6.0, 5.0),
        (0.0, 5.0),
    ];
    let e = refused(
        &outline(&o, 3.0),
        &spec(RoofShape::Gable, S9),
        codes::E_ROOF_GABLE_COMPLEX,
    );
    assert!(e.message.contains("gable end"), "{e}");
    // A `ridge_dir` that turns the main part is a roof, and is offered.
    let Some(Remedy::RidgeDir(d)) = e.remedies.get(1) else {
        panic!("{:?}", e.remedies)
    };
    close(d.x.abs(), 0.0);
    let turned = RoofSpec {
        ridge_dir: Some(*d),
        ..spec(RoofShape::Gable, S9)
    };
    let all = build(&outline(&o, 3.0), &turned).unwrap();
    has_polygon(
        &[all[0].part.footprint.clone()],
        &[(0.0, 0.0), (6.0, 0.0), (6.0, 5.0), (0.0, 5.0)],
    );
    has_polygon(
        &[all[1].part.footprint.clone()],
        &[(6.0, 0.0), (12.0, 0.0), (12.0, 4.0), (6.0, 4.0)],
    );
    assert_eq!(all[1].role, PieceRole::Wing { into: v(-1.0, 0.0) });
}

#[test]
fn roof_6_11_case_16_wing_wider_than_its_host() {
    // The stem of the T, 9 m wide, is the larger rectangle, so what is left of the 5 m bar is two pieces.
    let t = [
        (1.0, 0.0),
        (10.0, 0.0),
        (10.0, 4.0),
        (12.0, 4.0),
        (12.0, 9.0),
        (0.0, 9.0),
        (0.0, 4.0),
        (1.0, 4.0),
    ];
    let e = refused(
        &outline(&t, 3.0),
        &spec(RoofShape::Gable, S9),
        codes::E_ROOF_GABLE_COMPLEX,
    );
    has_polygon(
        std::slice::from_ref(&e.piece),
        &[(0.0, 4.0), (12.0, 4.0), (12.0, 9.0), (0.0, 9.0)],
    );
}

#[test]
fn roof_6_11_case_16_collinear_edges_that_disagree() {
    // The south side of the T's bar lies on both sides of the stem: edges 2 and 6.
    let t = &rectilinear()[1].1;
    type Change = fn(&mut EdgeSet);
    let differ: [(&str, Change); 3] = [
        ("pitches", |s| s.pitch = Some(0.5)),
        ("kinds", |s| s.kind = Some(EdgeKind::Gable)),
        ("plates", |s| s.plate = Some(3.5)),
    ];
    for (what, change) in differ {
        for shape in [RoofShape::Hip, RoofShape::Gable] {
            let mut o = outline(t, 3.0);
            change(&mut o[2].set);
            let e = refused(&o, &spec(shape, S9), codes::E_ROOF_EDGE_CONFLICT);
            assert_eq!(e.edges, [2, 6]);
            assert!(e.message.contains(what), "{e}");
            // Both edges changed alike agree again.
            change(&mut o[6].set);
            if what != "kinds" {
                assert!(build(&o, &spec(shape, S9)).is_ok());
            }
        }
    }
}

#[test]
fn roof_6_11_case_17_concave_pentagon_hip() {
    let plate = 3.0;
    let all = parts(&outline(&PENTAGON, plate), &spec(RoofShape::Hip, 0.5));
    let footprints: Vec<Vec<V2>> = all.iter().map(|p| p.footprint.clone()).collect();
    assert_eq!(footprints.len(), 2);
    has_polygon(&footprints, &[(2.0, 0.0), (8.0, 0.0), (8.0, 6.0)]);
    has_polygon(
        &footprints,
        &[(0.0, 0.0), (8.0, 0.0), (8.0, 1.2), (0.0, 6.0)],
    );
    let at_5_2 = plate + 0.5 / 1.36f64.sqrt();
    close(under(&all, 5.0, 2.0), at_5_2);
    within(at_5_2 - plate, 0.4287, 5e-5);
    within(under(&all, 4.999, 2.0), at_5_2, 1e-3);
    within(under(&all, 5.001, 2.0), at_5_2, 1e-3);
    // The valley: both diagonal planes are equally high at y = 2 where (x − 4)/√2 = (4 − 0.6x)/√1.36.
    let x = (4.0 / 1.36f64.sqrt() + 4.0 / 2f64.sqrt()) / (1.0 / 2f64.sqrt() + 0.6 / 1.36f64.sqrt());
    within(x, 5.123, 5e-4);
    close(under(&all, x, 2.0), plate + 0.5 * (x - 4.0) / 2f64.sqrt());
    assert!(under(&all, x - 0.05, 2.0) > under(&all, x, 2.0));
    assert!(under(&all, x + 0.05, 2.0) > under(&all, x, 2.0));
    close(under(&all, 5.0, 3.0), plate);
    let points: Vec<V2> = PENTAGON.iter().map(|p| v(p.0, p.1)).collect();
    no_step(&all, &points, 0.5);
}
