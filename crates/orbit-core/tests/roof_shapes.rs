//! The shape table of 6.2, the edge kinds and the ring of 6.1, and per-edge overrides.

#[path = "roof_util.rs"]
mod roof_util;
use roof_util::*;

use std::collections::BTreeMap;
use std::sync::Arc;

use orbit_core::diag::codes;
use orbit_core::kinds::roof::part::{steepness, Remedy};
use orbit_core::kinds::roof::shapes::{override_edges, Break, EdgeSet, Pitch, RoofShape, RoofSpec};
use orbit_core::kinds::EdgeKind::{self, Abut, Eave, Gable, High, Open};
use orbit_core::{Frame, V2, V3};

fn kinds(p: &orbit_core::kinds::RoofPart) -> Vec<EdgeKind> {
    p.edges.iter().map(|e| e.kind).collect()
}

#[test]
fn roof_6_2_every_row_of_the_shape_table() {
    // shape, kinds on a 10 by 8 rectangle, height of the underside in the middle, planes
    let rows: [(RoofShape, [EdgeKind; 4], f64, usize); 6] = [
        (RoofShape::Flat, [Gable; 4], 0.0, 1),
        (
            RoofShape::Shed,
            [Eave, Gable, High, Gable],
            4.0 * 3.0 / 12.0,
            1,
        ),
        (
            RoofShape::Gable,
            [Eave, Gable, Eave, Gable],
            4.0 * 9.0 / 12.0,
            2,
        ),
        (RoofShape::Hip, [Eave; 4], 4.0 * 9.0 / 12.0, 4),
        (RoofShape::Gambrel, [Eave, Gable, Eave, Gable], 3.85, 4),
        (RoofShape::Mansard, [Eave; 4], 0.8 * 3.0 + 3.2 * 0.25, 8),
    ];
    for (shape, want, rise, planes) in rows {
        let p = part(&rect(10.0, 8.0, 3.0), &RoofSpec::new(shape));
        assert_eq!(kinds(&p), want, "{}", shape.name());
        let s = p.surfaces();
        close(s.under(v(5.0, 4.0)), 3.0 + rise);
        assert_eq!(s.slopes.len(), planes, "{}", shape.name());
    }
}

#[test]
fn roof_6_2_a_flat_roof_is_level_and_overhangs_on_all_sides() {
    for o in [L.to_vec(), PENTAGON.to_vec()] {
        let p = part(&outline(&o, 3.0), &RoofSpec::new(RoofShape::Flat));
        let s = p.surfaces();
        assert_eq!(s.slopes[0].edge, None);
        let poly: Vec<V2> = o.iter().map(|q| v(q.0, q.1)).collect();
        for q in samples(&poly, 0.5, 40) {
            assert_eq!((s.under(q), s.top(q)), (3.0, 3.25));
            if to_boundary(&poly, q) < 0.299 || in_polygon(&poly, q) {
                assert!(p.covers(q), "{q:?}");
            }
        }
        assert!(p.covers(v(-0.299, 1.0)) && !p.covers(v(-0.301, 1.0)));
    }
    // It stands on its lowest wall, and a face it abuts gives it no plate.
    let mut walls = rect(10.0, 8.0, 3.0);
    walls[1].plate = 2.8;
    walls[2].plate = 1.0;
    walls[2].set.kind = Some(Abut);
    let p = part(&walls, &RoofSpec::new(RoofShape::Flat));
    close(p.surfaces().under(v(5.0, 4.0)), 2.8);
    assert!(!p.covers(v(5.0, 8.01)) && p.covers(v(5.0, -0.29)));
}

#[test]
fn roof_6_2_the_low_edge_of_a_shed() {
    let shed = |low: Option<&str>| RoofSpec {
        low: low.map(Arc::from),
        ..RoofSpec::new(RoofShape::Shed)
    };
    // The longest edge, the first in path order on a tie.
    assert_eq!(
        kinds(&part(&rect(6.0, 4.0, 3.0), &shed(None))),
        [Eave, Gable, High, Gable]
    );
    assert_eq!(
        kinds(&part(&rect(4.0, 6.0, 3.0), &shed(None))),
        [Gable, Eave, Gable, High]
    );
    assert_eq!(
        kinds(&part(&rect(4.0, 4.0, 3.0), &shed(None))),
        [Eave, Gable, High, Gable]
    );
    let p = part(&rect(6.0, 4.0, 3.0), &shed(Some("west")));
    assert_eq!(kinds(&p), [Gable, High, Gable, Eave]);
    close(p.surfaces().under(v(6.0, 2.0)), 4.5);
    let e = build(&rect(6.0, 4.0, 3.0), &shed(Some("front"))).unwrap_err();
    assert_eq!(e.code, codes::E_ANCHOR);
    assert!(
        e.message.contains("`south`, `east`, `north`, `west`"),
        "{e}"
    );
}

#[test]
fn roof_6_2_high_edges_are_within_30_degrees_of_opposite() {
    // The north side turned by an angle: high up to 30 degrees, a gable beyond.
    for (degrees, want) in [
        (0.0f64, High),
        (29.9, High),
        (30.0, High),
        (30.1, Gable),
        (45.0, Gable),
    ] {
        let rise = 6.0 * degrees.to_radians().tan();
        let o = outline(
            &[(0.0, 0.0), (6.0, 0.0), (6.0, 2.0), (0.0, 2.0 + rise)],
            3.0,
        );
        let mut s = RoofSpec::new(RoofShape::Shed);
        let mut o = o;
        o[0].label = Some(Arc::from("south"));
        s.low = Some(Arc::from("south"));
        assert_eq!(part(&o, &s).edges[2].kind, want, "{degrees}");
    }
}

#[test]
fn roof_6_2_eaves_run_within_30_degrees_of_the_ridge() {
    for (degrees, eaves) in [
        (0.0f64, true),
        (29.9, true),
        (30.0, true),
        (30.1, false),
        (59.9, false),
    ] {
        for sign in [1.0, -1.0] {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let s = RoofSpec {
                ridge_dir: Some(v(sign * cos, sign * sin) * 3.0),
                ..RoofSpec::new(RoofShape::Gable)
            };
            // At 30 degrees and under the long sides are the eaves. From 60 on the short ones are. Between, none.
            match build(&rect(10.0, 8.0, 3.0), &s) {
                Ok(p) => {
                    assert!(eaves, "{degrees}");
                    assert_eq!(kinds(&p[0].part), [Eave, Gable, Eave, Gable]);
                }
                Err(e) => {
                    assert!(!eaves, "{degrees}");
                    assert_eq!(e.code, codes::E_ROOF_NO_EAVE);
                    assert_eq!(e.remedies, [Remedy::Hip]);
                }
            }
        }
    }
    let north = RoofSpec {
        ridge_dir: Some(v(0.0, 1.0)),
        ..RoofSpec::new(RoofShape::Gable)
    };
    assert_eq!(
        kinds(&part(&rect(10.0, 8.0, 3.0), &north)),
        [Gable, Eave, Gable, Eave]
    );
    let none = RoofSpec {
        ridge_dir: Some(V2::ZERO),
        ..north
    };
    assert_eq!(
        build(&rect(10.0, 8.0, 3.0), &none).unwrap_err().code,
        codes::E_RANGE
    );
}

#[test]
fn roof_6_2_the_ridge_runs_along_the_longer_side_and_along_x_on_a_square() {
    let gable = RoofSpec::new(RoofShape::Gable);
    assert_eq!(
        kinds(&part(&rect(8.0, 10.0, 3.0), &gable)),
        [Gable, Eave, Gable, Eave]
    );
    assert_eq!(
        kinds(&part(&rect(8.0, 8.0, 3.0), &gable)),
        [Eave, Gable, Eave, Gable]
    );
    // The longer side of a rectangle drawn at an angle is still its longer side.
    let (sin, cos) = 40f64.to_radians().sin_cos();
    let turned: Vec<(f64, f64)> = [(0.0, 0.0), (8.0, 0.0), (8.0, 10.0), (0.0, 10.0)]
        .iter()
        .map(|(x, y)| (x * cos - y * sin, x * sin + y * cos))
        .collect();
    assert_eq!(
        kinds(&part(&outline(&turned, 3.0), &gable)),
        [Gable, Eave, Gable, Eave]
    );
    // A long side drawn as two edges counts whole.
    let split = outline(
        &[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0), (10.0, 7.0), (0.0, 7.0)],
        3.0,
    );
    assert_eq!(
        kinds(&part(&split, &gable)),
        [Eave, Eave, Gable, Eave, Gable]
    );
}

#[test]
fn roof_6_2_a_gable_over_a_convex_outline_that_is_no_rectangle() {
    // Edges within 30 degrees of the ridge are eaves, whatever the plan.
    let o = [
        (0.0, 0.0),
        (10.0, 0.0),
        (12.0, 3.0),
        (10.0, 6.5),
        (0.0, 6.0),
    ];
    let p = part(&outline(&o, 3.0), &spec(RoofShape::Gable, 0.5));
    assert_eq!(kinds(&p), [Eave, Gable, Gable, Eave, Gable]);
}

#[test]
fn roof_6_1_the_default_overhang_is_less_on_a_steep_roof() {
    for (pitch, want) in [(0.25, 0.3), (1.0, 0.3), (1.5, 0.2), (3.0, 0.1)] {
        let p = part(&rect(10.0, 8.0, 3.0), &spec(RoofShape::Gable, pitch));
        close(edge(&p, "south").overhang, want);
        // A rake has no pitch of its own.
        close(edge(&p, "east").overhang, 0.3);
    }
    // 12 in, in an imperial document; and a stated overhang is taken as it is.
    let mut s = spec(RoofShape::Hip, 2.0);
    s.standard_overhang = 0.3048;
    close(
        edge(&part(&rect(10.0, 8.0, 3.0), &s), "east").overhang,
        0.1524,
    );
    s.overhang = Some(0.75);
    close(
        edge(&part(&rect(10.0, 8.0, 3.0), &s), "east").overhang,
        0.75,
    );
}

#[test]
fn roof_6_2_per_edge_overrides() {
    // The example of 6.2 on a gable with its ridge north to south.
    let mut walls = rect(8.0, 10.0, 3.0);
    let sets: BTreeMap<_, _> = [
        (
            Arc::from("north"),
            EdgeSet {
                kind: Some(Gable),
                ..EdgeSet::default()
            },
        ),
        (
            Arc::from("south"),
            EdgeSet {
                pitch: Some(0.5),
                overhang: Some(0.6),
                plate: Some(3.2),
                ..EdgeSet::default()
            },
        ),
    ]
    .into();
    override_edges(&mut walls, &sets).unwrap();
    let p = part(&walls, &spec(RoofShape::Hip, 0.75));
    assert_eq!(kinds(&p), [Eave, Eave, Gable, Eave]);
    let s = p.surfaces();
    close(s.under(v(4.0, -0.6)), 3.2 - 0.3);
    assert!(p.covers(v(4.0, -0.6)) && !p.covers(v(4.0, -0.61)));
    close(s.under(v(4.0, 10.0)), 3.0 + 0.75 * 4.0);

    let unknown: BTreeMap<_, _> = [(Arc::from("porch"), EdgeSet::default())].into();
    let e = override_edges(&mut walls, &unknown).unwrap_err();
    assert_eq!(e.code, codes::E_ANCHOR);
    // Only what an override says is changed.
    let more: BTreeMap<_, _> = [(
        Arc::from("south"),
        EdgeSet {
            pitch: Some(0.25),
            ..EdgeSet::default()
        },
    )]
    .into();
    override_edges(&mut walls, &more).unwrap();
    assert_eq!(
        (walls[0].set.pitch, walls[0].set.plate),
        (Some(0.25), Some(3.2))
    );
}

#[test]
fn roof_6_2_no_eave_is_refused() {
    let mut walls = rect(10.0, 8.0, 3.0);
    for e in &mut walls {
        e.set.kind = Some(Gable);
    }
    for shape in [
        RoofShape::Gable,
        RoofShape::Hip,
        RoofShape::Gambrel,
        RoofShape::Mansard,
        RoofShape::Shed,
    ] {
        let e = build(&walls, &RoofSpec::new(shape)).unwrap_err();
        assert_eq!(e.code, codes::E_ROOF_NO_EAVE, "{}", shape.name());
    }
    assert!(build(&walls, &RoofSpec::new(RoofShape::Flat)).is_ok());
}

#[test]
fn roof_6_2_values_no_roof_can_have_are_refused() {
    let hip = RoofSpec::new(RoofShape::Hip);
    let gambrel = RoofSpec::new(RoofShape::Gambrel);
    let slope = |s: f64| Some(Pitch::Slope(s));
    let cases = [
        (
            "a level hip",
            RoofSpec {
                pitch: slope(0.0),
                ..hip.clone()
            },
        ),
        (
            "a falling hip",
            RoofSpec {
                pitch: slope(-0.5),
                ..hip.clone()
            },
        ),
        (
            "no pitch",
            RoofSpec {
                pitch: slope(f64::NAN),
                ..hip.clone()
            },
        ),
        (
            "auto on a hip",
            RoofSpec {
                pitch: Some(Pitch::Auto),
                ..hip.clone()
            },
        ),
        (
            "auto on level walls",
            RoofSpec {
                pitch: Some(Pitch::Auto),
                ..RoofSpec::new(RoofShape::Shed)
            },
        ),
        (
            "no thickness",
            RoofSpec {
                thickness: 0.0,
                ..hip.clone()
            },
        ),
        (
            "overhang",
            RoofSpec {
                overhang: Some(-0.1),
                ..hip.clone()
            },
        ),
        (
            "a sliver of an overhang",
            RoofSpec {
                overhang: Some(0.0004),
                ..hip.clone()
            },
        ),
        (
            "upper as steep",
            RoofSpec {
                upper_pitch: Some(20.0 / 12.0),
                ..gambrel.clone()
            },
        ),
        (
            "falling upper",
            RoofSpec {
                upper_pitch: Some(-0.1),
                ..gambrel.clone()
            },
        ),
        (
            "break on the wall",
            RoofSpec {
                break_at: Some(Break::Length(0.0)),
                ..gambrel.clone()
            },
        ),
        (
            "negative break",
            RoofSpec {
                break_at: Some(Break::OfHalfSpan(-0.2)),
                ..gambrel
            },
        ),
    ];
    for (name, s) in cases {
        let e = build(&rect(10.0, 8.0, 3.0), &s).unwrap_err();
        assert_eq!(e.code, codes::E_RANGE, "{name}: {e}");
    }
    // An overhang where the roof stops against something, and a second eave on a roof of one plane.
    let mut walls = rect(10.0, 8.0, 3.0);
    walls[1].set = EdgeSet {
        kind: Some(Abut),
        overhang: Some(0.3),
        ..EdgeSet::default()
    };
    assert_eq!(build(&walls, &hip).unwrap_err().code, codes::E_RANGE);
    walls[1].set = EdgeSet {
        kind: Some(Eave),
        ..EdgeSet::default()
    };
    assert_eq!(
        build(&walls, &RoofSpec::new(RoofShape::Shed))
            .unwrap_err()
            .code,
        codes::E_RANGE
    );
}

#[test]
fn roof_6_2_a_break_given_as_a_length() {
    let s = RoofSpec {
        break_at: Some(Break::Length(1.0)),
        ..RoofSpec::new(RoofShape::Gambrel)
    };
    let p = part(&rect(10.0, 8.0, 3.0), &s);
    close(p.surfaces().under(v(5.0, 1.0)), 3.0 + 20.0 / 12.0);
    close(
        p.surfaces().under(v(5.0, 4.0)),
        3.0 + 20.0 / 12.0 + 3.0 * 7.0 / 12.0,
    );
}

#[test]
fn roof_6_1_each_edge_kind_has_its_plane_and_its_overhang() {
    // kind of the east edge, whether it bears a plane, whether the roof runs past it
    for (kind, plane, runs) in [
        (Eave, true, true),
        (Gable, false, true),
        (High, false, true),
        (Abut, false, false),
        (Open, false, false),
    ] {
        let mut walls = rect(10.0, 8.0, 3.0);
        walls[1].set.kind = Some(kind);
        let p = part(&walls, &spec(RoofShape::Hip, 0.5));
        assert_eq!(edge(&p, "east").bears_plane(), plane, "{kind:?}");
        assert_eq!(p.covers(v(10.2, 4.0)), runs, "{kind:?}");
        // Without a plane the profile is carried on to the edge and, along a rake, past it.
        let at_east = if plane { 3.05 } else { 3.0 + 0.5 * 4.0 };
        close(p.surfaces().under(v(9.9, 4.0)), at_east);
    }
}

#[test]
fn roof_6_1_the_ring_of_a_rectangle() {
    let p = part(&rect(10.0, 8.0, 3.0), &spec(RoofShape::Hip, 0.5));
    assert_eq!(p.ring.len(), 8);
    has_polygon(
        &p.ring,
        &[(0.0, 0.0), (0.0, -0.3), (10.0, -0.3), (10.0, 0.0)],
    );
    has_polygon(
        &p.ring,
        &[(10.0, 0.0), (10.0, -0.3), (10.3, -0.3), (10.3, 0.0)],
    );
    assert!(p.ring.iter().all(|r| area(r) > 0.0));
    close(extended(&p).iter().map(|r| area(r)).sum(), 10.6 * 8.6);
    // No overhang on one side: no strip there, and no corner piece beyond the square corner.
    let mut walls = rect(10.0, 8.0, 3.0);
    walls[1].set.overhang = Some(0.0);
    let p = part(&walls, &spec(RoofShape::Hip, 0.5));
    close(extended(&p).iter().map(|r| area(r)).sum(), 10.3 * 8.6);
}

#[test]
fn roof_6_1_the_ring_at_a_reflex_corner_adds_nothing() {
    let p = part(&outline(&L, 3.0), &RoofSpec::new(RoofShape::Flat));
    // Six strips, five convex corners.
    assert_eq!(p.ring.len(), 11);
}

#[test]
fn roof_6_1_the_corner_piece_of_an_obtuse_corner_with_very_unequal_overhangs() {
    // Interior angle 135 degrees at (10,0). The south overhang is 600 mm, the other 300 mm: the offset lines meet at
    // x = 10 + (0.3 − 0.6·cos 45°)/sin 45° = 9.824, behind the end of the south strip, where the four points of 6.1
    // would make a quadrilateral that crosses itself.
    let mut o = outline(
        &[
            (0.0, 0.0),
            (10.0, 0.0),
            (14.0, 4.0),
            (14.0, 9.0),
            (0.0, 9.0),
        ],
        3.0,
    );
    o[0].set.overhang = Some(0.6);
    let p = part(&o, &spec(RoofShape::Hip, 0.5));
    let r = 0.5f64.sqrt();
    has_polygon(
        &p.ring,
        &[(10.0, 0.0), (10.0, -0.3 / r), (10.0 + 0.3 * r, -0.3 * r)],
    );
    for piece in &p.ring {
        assert!(area(piece) > 0.0);
        let n = piece.len();
        for i in 0..n {
            let (a, b, c) = (piece[i], piece[(i + 1) % n], piece[(i + 2) % n]);
            assert!((b - a).cross(c - b) > 0.0, "{piece:?} is not convex");
        }
    }
    // There is no notch between the two strips.
    assert!(p.covers(v(10.05, -0.2)) && p.covers(v(10.0, -0.42)));
}

#[test]
fn roof_6_3_a_strip_beside_an_abutted_face_stops_in_its_plane() {
    // The tower's face runs from (10,0) at 45 degrees up and to the right, and on beyond the corner.
    let face = |q: V2| (q.x - 10.0 - q.y) * 0.5f64.sqrt();
    let mut o = outline(
        &[
            (0.0, 0.0),
            (10.0, 0.0),
            (14.0, 4.0),
            (14.0, 9.0),
            (0.0, 9.0),
        ],
        3.0,
    );
    o[1].set.kind = Some(Abut);
    let p = part(&o, &spec(RoofShape::Hip, 0.5));
    for poly in extended(&p) {
        assert!(
            poly.iter().all(|q| face(*q) <= 1e-9 || q.y > 4.0),
            "{poly:?}"
        );
    }
    assert!(p.covers(v(9.6, -0.29)) && !p.covers(v(9.9, -0.29)));
    // At an acute corner the eave runs on until it dies into the face.
    let mut o = outline(&[(0.0, 0.0), (10.0, 0.0), (6.0, 4.0), (0.0, 4.0)], 3.0);
    o[1].set.kind = Some(Abut);
    let p = part(&o, &spec(RoofShape::Hip, 0.5));
    assert!(p.covers(v(10.2, -0.25)) && !p.covers(v(10.2, -0.15)));
}

#[test]
fn roof_6_1_planes_and_heights_agree() {
    let p = part(&rect(10.0, 8.0, 3.0), &RoofSpec::new(RoofShape::Mansard));
    for s in &p.surfaces().slopes {
        for (plane, z) in [
            (s.under_plane(), &(|q| s.under(q)) as &dyn Fn(V2) -> f64),
            (s.top_plane(), &(|q| s.top(q))),
        ] {
            close(plane.n.length(), 1.0);
            assert!(plane.n.z > 0.0);
            for q in [v(0.0, 0.0), v(3.0, 5.0), v(-0.2, 9.0)] {
                close(plane.distance(q.with_z(z(q))), 0.0);
            }
        }
        // The two planes are the thickness apart, measured square to the slope.
        close(s.top_plane().d - s.under_plane().d, 0.25);
        close(s.rise, 0.25 * steepness(s.pitch));
    }
}

#[test]
fn roof_4_2_a_mirrored_part_keeps_its_winding_and_its_heights() {
    let mut o = outline(&L, 3.0);
    o[0].set.overhang = Some(0.6);
    let own = part(&o, &spec(RoofShape::Shed, 0.25));
    let mirror = Frame {
        origin: V3::new(5.0, 1.0, 0.0),
        x: V3::new(-1.0, 0.0, 0.0),
        y: V3::Y,
        z: V3::Z,
    };
    let p = own.placed(&mirror);
    close(area(&p.footprint), area(&own.footprint));
    assert!(p.ring.iter().all(|r| area(r) > 0.0));
    for (e, f) in pairs(&p.edges) {
        assert_eq!(e.b, f.a);
    }
    let poly = points(&o);
    for q in samples(&poly, 0.7, 40) {
        let w = v(5.0 - q.x, 1.0 + q.y);
        assert_eq!(own.covers(q), p.covers(w));
        close(own.surfaces().under(q), p.surfaces().under(w));
        close(own.surfaces().top(q), p.surfaces().top(w));
    }
    assert_eq!(own.placed(&Frame::WORLD), own);
}
