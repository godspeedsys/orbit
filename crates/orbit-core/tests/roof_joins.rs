//! The cases of 6.11 about joined parts: 7, 8, 9, 16 (the explicit wing), 18, 19, 21 and 22, and the refusals and rules of
//! 6.3 to 6.5 behind them. The numbers are the spec's, in the units it gives them in.

#[path = "roof_model.rs"]
mod roof_model;
use roof_model::*;

use orbit_core::diag::{codes, Severity};
use orbit_core::kinds::roof::assembly::{combine, seams};
use orbit_core::kinds::roof::layout::{
    assemble, extend_into, outline_edges, sloped_area, Beneath, RoofMember,
};
use orbit_core::kinds::roof::part::{steepness, Remedy};
use orbit_core::kinds::roof::shapes::{Pitch, RoofShape, RoofSpec};
use orbit_core::kinds::{EdgeKind, RoofPart};
use orbit_core::{Frame, InstId, V2, V3};

const S9: f64 = 0.75;

fn one(outline: &[(f64, f64)], shape: RoofShape, pitch: f64) -> RoofMember {
    RoofMember::new(
        MAIN,
        "r",
        roof_model::outline(outline, 3.0),
        spec(shape, pitch),
    )
}

#[test]
fn roof_6_11_case_07_l_gable() {
    let a = built(&[one(&L, RoofShape::Gable, S9)]);
    let l = &a.layout;
    assert_eq!(l.parts.len(), 2);
    // The wing is 4 by 5 and runs on to y = 3, where its ridge at x = 2 dies into the main slope.
    has_polygon(
        &footprints(&l.parts),
        &[(0.0, 3.0), (4.0, 3.0), (4.0, 10.0), (0.0, 10.0)],
    );
    let u = |x: f64, y: f64| under(&l.parts, x, y);
    close(u(2.0, 3.0), 3.0 + S9 * 2.0);
    close(u(2.0, 4.0), 3.0 + S9 * 2.0);
    close(u(2.0, 2.9), 3.0 + S9 * 2.1);
    // Over the main gable wall, and in the flush corner.
    close(u(0.1, 4.0), 3.75);
    close(u(-0.2, 5.1), 3.0 - 0.075);
    close(u(-0.1, 5.2), 3.0 - 0.075);
    // The valley runs out along y = 5 − x: on it the two planes are equal, and it is lower than either side.
    for k in [0.05, 0.15, 0.25] {
        close(u(-k, 5.0 + k), 3.0 - S9 * k);
        assert!(u(-k - 0.02, 5.0 + k - 0.02) > u(-k, 5.0 + k) - 1e-12);
        assert!(u(-k + 0.02, 5.0 + k + 0.02) > u(-k, 5.0 + k));
    }
    creased(&l.parts);
    consistent(l);
    assert!(a.notes.is_empty(), "{:?}", a.notes);
    let points: Vec<V2> = L.iter().map(|p| v(p.0, p.1)).collect();
    no_step(&l.parts, &points, S9);
    // The outline is the one given, from its first corner.
    assert_eq!(l.outline.pts, points);
    close(l.plate, 3.0);
    close(l.ridge, 3.0 + S9 * 2.5 + 0.25 * steepness(S9));
    close(l.eave, 3.0 - S9 * 0.3 + 0.25 * steepness(S9));
}

#[test]
fn roof_6_11_case_08_cross_gable() {
    let a = cross_gable(&MODEL_B);
    let p = &a.layout.parts;
    let near = |got: f64, want: f64| within(got, want, 0.0051);
    // Ridges, extension.
    near(a.layout.ridge / FT, 29.92);
    near(at_ft(p, 13.0, -2.0).1, 26.18);
    near(extension_ft(&a.layout), 8.51);
    close(a.layout.plate, 18.0 * FT);
    // Over the main wall just inside the wing, the wing's plane is the higher.
    close(at_ft(p, 6.6, 0.1).0, 18.6);
    // The inside-corner overhang: 17.583 of the main eave against 17.500 of the wing's.
    near(at_ft(p, 5.5, -0.5).0, 17.583);
    close(at_ft(p, 5.5, -0.5).0, 18.0 - 0.5 * 10.0 / 12.0);
    // The run-out: the top is continuous across x = 6.
    near(at_ft(p, 5.999, 0.05).1, 19.178);
    near(at_ft(p, 6.001, 0.05).1, 19.180);
    within(at_ft(p, 5.999999, 0.05).1, at_ft(p, 6.000001, 0.05).1, 1e-5);
    creased(p);
    consistent(&a.layout);
    let house: Vec<V2> = a.layout.outline.pts.clone();
    no_step(p, &house, 1.0);
    // On the underside two valleys run from the reflex corners to the end of the wing's ridge.
    let end = 7.0 / (10.0 / 12.0);
    for (corner, side) in [(6.0, 1.0), (20.0, -1.0)] {
        for k in [0.01, 0.3, 0.7, 0.99] {
            let (x, y) = (corner + side * 7.0 * k, end * k);
            close(at_ft(p, x, y).0, 18.0 + 7.0 * k);
            assert!(at_ft(p, x + side * 0.01, y).0 > at_ft(p, x, y).0);
            assert!(at_ft(p, x, y + 0.01).0 > at_ft(p, x, y).0);
        }
    }
}

#[test]
fn roof_6_11_case_08_the_top_valley_starts_outside_the_corner() {
    let a = cross_gable(&MODEL_B);
    let p = &a.layout.parts;
    // Vertical thicknesses 1.1785 and 1.0848 ft: the tops meet at x = 6 − 0.0937 on y = 0 and cross x = 6 at y = 0.1125.
    let (tw, tm) = (
        10.0 / 12.0 * steepness(1.0),
        10.0 / 12.0 * steepness(10.0 / 12.0),
    );
    within(tw, 1.1785, 5e-5);
    within(tm, 1.0848, 5e-5);
    within(6.0 - (tw - tm), 5.906, 5e-4);
    within((tw - tm) / (10.0 / 12.0), 0.1125, 1e-4);
    let governs = |x: f64, y: f64| {
        let q = v(x * FT, y * FT);
        let f = a
            .layout
            .faces
            .iter()
            .find(|f| f.plan.iter().any(|p| in_polygon(p, q)));
        a.layout.parts[f.expect("a face").part as usize].roof
    };
    assert_eq!((governs(5.900, 1e-4), governs(5.912, 1e-4)), (MAIN, WING));
    assert_eq!(
        (governs(6.0 + 1e-6, 0.1124), governs(6.0 + 1e-6, 0.1127)),
        (WING, MAIN)
    );
    close(at_ft(p, 6.0 - (tw - tm), 1e-9).1, 18.0 + tm);
}

#[test]
fn roof_6_11_case_08_the_eaves_arrive_at_two_heights() {
    let a = cross_gable(&MODEL_B);
    // Both inside corners; nothing else is worth a note.
    assert_eq!(a.notes.len(), 2, "{:?}", a.notes);
    for (n, x) in a.notes.iter().zip([6.0, 20.0]) {
        assert_eq!(n.code, codes::N_ROOF_EAVE_STEP);
        close(n.at.0.x, x * FT);
        close(n.at.0.y, 0.0);
        // 17.167 ft and 17.000 ft.
        for z in [18.0 - 10.0 / 12.0, 17.0] {
            assert!(
                n.message.contains(&format!("{:.3}", z * FT)),
                "{}",
                n.message
            );
        }
        let d = n.diag(MAIN);
        assert_eq!((d.severity, d.subject), (Severity::Note, Some(MAIN)));
    }
}

#[test]
fn roof_6_11_case_08_strips_and_edges() {
    let a = cross_gable(&MODEL_B);
    let (main, wing) = (&a.layout.parts[0], &a.layout.parts[1]);
    // The main eave is on the outline either side of the wing, and open beneath it, with its plane.
    let souths: Vec<(EdgeKind, f64, f64)> = main
        .edges
        .iter()
        .filter(|e| e.label.as_deref() == Some("south"))
        .map(|e| (e.kind, (e.a.x / FT).round(), (e.b.x / FT).round()))
        .collect();
    assert_eq!(
        souths,
        [
            (EdgeKind::Eave, 0.0, 6.0),
            (EdgeKind::Open, 6.0, 20.0),
            (EdgeKind::Eave, 20.0, 34.0)
        ]
    );
    assert!(main
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Open)
        .all(|e| e.bears_plane()));
    // No strip of the main eave hangs in the wing, but its run-out does: 1.0848 / 0.8333 ft deep.
    let depth = 10.0 / 12.0 * steepness(10.0 / 12.0) / (10.0 / 12.0);
    assert!(!main
        .ring
        .iter()
        .any(|r| in_polygon(r, v(13.0 * FT, -0.5 * FT))));
    has_polygon(
        &main.runout,
        &[
            (6.0 * FT, -depth * FT),
            (20.0 * FT, -depth * FT),
            (20.0 * FT, 0.0),
            (6.0 * FT, 0.0),
        ],
    );
    // The wing: eaves on the outline, open beyond the wall line, one end without a plane.
    let kinds = |label: &str| -> Vec<EdgeKind> {
        let of = wing
            .edges
            .iter()
            .filter(|e| e.label.as_deref() == Some(label));
        of.map(|e| e.kind).collect()
    };
    assert_eq!(kinds("near"), [EdgeKind::Eave, EdgeKind::Open]);
    assert_eq!(kinds("far"), [EdgeKind::Eave, EdgeKind::Open]);
    assert_eq!(wing.edges.iter().filter(|e| !e.bears_plane()).count(), 2);
    // Its run-outs lie beside it, 10/12·√2 ft wide, over the main footprint only.
    for r in &wing.runout {
        for q in r {
            assert!(q.y >= -1e-9);
            let out = (6.0 * FT - q.x).max(q.x - 20.0 * FT);
            assert!((-1e-9..=10.0 / 12.0 * steepness(1.0) * FT + 1e-9).contains(&out));
        }
    }
    // The outline is the wall line of both, eight corners, and it starts where the main one does.
    let want = [
        (0.0, 0.0),
        (6.0, 0.0),
        (6.0, -4.0),
        (20.0, -4.0),
        (20.0, 0.0),
        (34.0, 0.0),
        (34.0, 26.0),
        (0.0, 26.0),
    ];
    let o = &a.layout.outline;
    assert_eq!(o.pts.len(), want.len());
    for (q, w) in o.pts.iter().zip(want) {
        within(q.x, w.0 * FT, 1e-9);
        within(q.y, w.1 * FT, 1e-9);
    }
    let labels: Vec<&str> = o
        .labels
        .iter()
        .map(|l| l.as_deref().unwrap_or("-"))
        .collect();
    assert_eq!(
        labels,
        ["south", "near", "outer", "far", "south", "east", "north", "west"]
    );
    assert!(o.closed && o.holes.is_empty() && o.fixed.len() == o.pts.len());
}

#[test]
fn roof_6_11_case_08_faces_and_their_frames() {
    let a = cross_gable(&MODEL_B);
    let l = &a.layout;
    let labels: Vec<&str> = l
        .faces
        .iter()
        .map(|f| f.label.as_deref().unwrap_or("-"))
        .collect();
    assert_eq!(labels, ["south", "north", "near", "far"]);
    let face = |n: &str| {
        l.faces
            .iter()
            .find(|f| f.label.as_deref() == Some(n))
            .unwrap()
    };
    // Seen from the south the wall line starts at the west corner; seen from the west it starts at the north end of
    // what stands outside.
    let south = face("south");
    let top = (18.0 + 10.0 / 12.0 * steepness(10.0 / 12.0)) * FT;
    for (f, origin, x) in [
        (south, v(0.0, 0.0), v(1.0, 0.0)),
        (face("north"), v(34.0 * FT, 26.0 * FT), v(-1.0, 0.0)),
    ] {
        assert!((f.frame.origin - origin.with_z(top)).length() < 1e-9);
        assert!((f.frame.x.xy() - x).length() < 1e-12);
        // Up the slope, and square: x × y = z, the outward normal.
        assert!(f.frame.y.z > 0.0 && f.frame.z.z > 0.0);
        assert!((f.frame.x.cross(f.frame.y) - f.frame.z).length() < 1e-12);
        close(f.frame.y.z / f.frame.y.xy().length(), 10.0 / 12.0);
    }
    assert!((face("near").frame.origin.xy() - v(6.0 * FT, 0.0)).length() < 1e-9);
    assert!((face("near").frame.x.xy() - v(0.0, -1.0)).length() < 1e-12);
    assert!((face("far").frame.origin.xy() - v(20.0 * FT, -4.0 * FT)).length() < 1e-9);
    // The sloped area: the plan of each plane, over the cosine of its slope.
    let plan = |n: &str| face(n).plan.iter().map(|p| area(p)).sum::<f64>();
    let by_hand = (plan("south") + plan("north")) * steepness(10.0 / 12.0)
        + (plan("near") + plan("far")) * steepness(1.0);
    within(sloped_area(l), by_hand, 1e-9);
    // The north slope is untouched: 36 by 14 ft with the overhangs.
    within(plan("north"), 36.0 * 14.0 * FT * FT, 1e-9);
}

#[test]
fn roof_6_11_case_09_t_plan_with_level_ridges() {
    let t = [
        (0.0, 0.0),
        (3.0, 0.0),
        (3.0, -4.0),
        (9.0, -4.0),
        (9.0, 0.0),
        (12.0, 0.0),
        (12.0, 6.0),
        (0.0, 6.0),
    ];
    // The automatic rule takes the larger of the two rectangles 12 by 6 and 6 by 10 of equal span: the bar.
    let auto = built(&[one(&t, RoofShape::Gable, S9)]);
    // The same written with `joins`.
    let mut bay = outline(&[(3.0, 0.0), (3.0, -4.0), (9.0, -4.0), (9.0, 0.0)], 3.0);
    bay[3].set.kind = Some(EdgeKind::Open);
    let explicit = built(&[
        one(
            &[(0.0, 0.0), (12.0, 0.0), (12.0, 6.0), (0.0, 6.0)],
            RoofShape::Gable,
            S9,
        ),
        RoofMember {
            joins: Some(MAIN),
            ..RoofMember::new(
                WING,
                "wing",
                bay,
                RoofSpec {
                    ridge_dir: Some(v(0.0, 1.0)),
                    ..spec(RoofShape::Gable, S9)
                },
            )
        },
    ]);
    for a in [&auto, &explicit] {
        let p = &a.layout.parts;
        // L is 3 m: from the wall line to the main ridge.
        has_polygon(
            &footprints(p),
            &[(3.0, -4.0), (9.0, -4.0), (9.0, 3.0), (3.0, 3.0)],
        );
        // The ridges meet at a point, and two valleys come down from it.
        for q in [(6.0, 3.0), (6.0, -4.0), (0.0, 3.0), (12.0, 3.0), (6.0, 1.0)] {
            close(under(p, q.0, q.1), 3.0 + S9 * 3.0);
        }
        for k in [0.5, 1.5, 2.5] {
            for x in [3.0 + k, 9.0 - k] {
                close(under(p, x, k), 3.0 + S9 * k);
                assert!(under(p, x, k + 0.1) > under(p, x, k));
                assert!(under(p, x + if x < 6.0 { 0.1 } else { -0.1 }, k) > under(p, x, k));
            }
        }
        creased(p);
        consistent(&a.layout);
        assert!(a.notes.is_empty());
    }
    for q in samples(&auto.layout.outline.pts, 0.3, 50) {
        let two =
            [&auto, &explicit].map(|a| orbit_core::kinds::roof::part::shell_at(&a.layout.parts, q));
        match two {
            [Some(a), Some(b)] => {
                close(a.0, b.0);
                close(a.1, b.1);
            }
            [a, b] => assert_eq!(a, b),
        }
    }
}

#[test]
fn roof_6_11_case_16_a_wing_wider_than_its_host_with_joins() {
    // The host spans 26 ft; a wing of 30 ft at the same pitch has its ridge 1.67 ft above the main one.
    let wide = Wing {
        west: 2.0,
        width: 30.0,
        pitch: 10.0 / 12.0,
        ..MODEL_B
    };
    let e = refused_as(&[big(), front(&wide)], codes::E_ROOF_JOIN_HIGHER);
    let ridge = (18.0 + 15.0 * 10.0 / 12.0 + 10.0 / 12.0 * steepness(10.0 / 12.0)) * FT;
    assert!(
        e.message.contains(&format!("{ridge:.3}")) && e.message.contains("`front`"),
        "{e}"
    );
    assert!(e.remedies.contains(&Remedy::MainPart));
    // As wide as the host spans, the ridges are level and it is a roof.
    let level = Wing {
        west: 4.0,
        width: 26.0,
        pitch: 10.0 / 12.0,
        ..MODEL_B
    };
    let a = cross_gable(&level);
    within(extension_ft(&a.layout), 13.0, 1e-9);
    creased(&a.layout.parts);
}

/// Test 8 with a wing of these walls, built with the plate rule out of the way.
fn without_the_plate_rule(w: &Wing) -> Vec<RoofPart> {
    let alone = |m: RoofMember| {
        built(&[RoofMember { joins: None, ..m }])
            .layout
            .parts
            .remove(0)
    };
    let (main, wing) = (alone(big()), alone(front(w)));
    let closing = wing
        .edges
        .iter()
        .position(|e| e.kind == EdgeKind::Open)
        .unwrap();
    let extended = extend_into(&wing, closing, std::slice::from_ref(&main)).unwrap();
    combine(vec![main, extended.part])
}

#[test]
fn roof_6_11_case_18_wing_with_a_higher_plate() {
    let high = Wing {
        plate: 21.0,
        ..MODEL_B
    };
    let e = refused_as(&[big(), front(&high)], codes::E_ROOF_JOIN_PLATE);
    // 21.00 ft against 18.00 ft; a dormer or the main part.
    for z in [21.0, 18.0] {
        assert!(e.message.contains(&format!("{:.3}", z * FT)), "{e}");
    }
    assert_eq!(e.remedies, [Remedy::Dormer, Remedy::MainPart]);
    let d = e.diag(WING);
    assert_eq!((d.severity, d.notes.len()), (Severity::Error, 2));
}

#[test]
fn roof_6_11_case_18_without_the_plate_rule_there_is_a_cliff() {
    let parts = without_the_plate_rule(&Wing {
        plate: 21.0,
        ..MODEL_B
    });
    let s = seams(&parts);
    // The run-out carries the wing's eave down and out by its own thickness, so its underside ends 1.1785 ft below the
    // plate, at x = 4.82. That is above the main top (19.085 + 0.8333·y) for the first 0.884 ft. From there to 2.298 ft the
    // face at the end of the run-out is a step: it reaches from the wing's top to the main top, not to its underside.
    let (tw, tm, k) = (
        10.0 / 12.0 * steepness(1.0),
        10.0 / 12.0 * steepness(10.0 / 12.0),
        10.0 / 12.0,
    );
    let (closed, level) = ((3.0 - tw - tm) / k, (3.0 - tm) / k);
    within(closed, 0.884, 5e-4);
    within(level, 2.298, 5e-4);
    let sides = [6.0 - tw, 20.0 + tw];
    let on_side = |x: f64| sides.iter().any(|s| (s - x / FT).abs() < 1e-6);
    let reach = |list: &[orbit_core::kinds::roof::assembly::Seam]| -> Vec<(f64, f64)> {
        list.iter()
            .filter(|c| on_side(c.a.x))
            .map(|c| (c.a.y.min(c.b.y) / FT, c.a.y.max(c.b.y) / FT))
            .collect()
    };
    let cliffs = reach(&s.cliffs);
    assert_eq!(cliffs.len(), 2, "{:?}", s.cliffs);
    for (from, to) in cliffs {
        within(from, 0.0, 1e-3);
        within(to, closed, 1e-3);
    }
    for (from, to) in reach(&s.steps) {
        within(from, closed, 1e-3);
        within(to, level, 1e-3);
    }
    for c in s.cliffs.iter().filter(|c| on_side(c.a.x)) {
        assert_eq!((parts[c.upper].roof, parts[c.lower].roof), (WING, MAIN));
        within(c.gap / FT, 3.0 - tw - tm, 1e-3);
    }
}

#[test]
fn roof_6_11_case_19_wing_with_a_lower_plate() {
    let low = Wing {
        plate: 15.0,
        ..MODEL_B
    };
    // With `joins`.
    let e = refused_as(&[big(), front(&low)], codes::E_ROOF_JOIN_PLATE);
    // Its ridge rises past the main eave, so dropping `joins` alone is not the way.
    assert_eq!(
        e.remedies,
        [Remedy::RaisePlate(18.0 * FT), Remedy::LowerPitch]
    );
    // Lower still, it stays below that eave.
    let e = refused_as(
        &[
            big(),
            front(&Wing {
                plate: 9.0,
                pitch: 0.5,
                ..MODEL_B
            }),
        ],
        codes::E_ROOF_JOIN_PLATE,
    );
    assert_eq!(e.remedies, [Remedy::DropJoins]);

    // Without it the closing edge abuts the main wall, whose top is at 18 ft.
    let abutting = |w: &Wing| {
        let mut m = RoofMember {
            joins: None,
            outline: bay(w, EdgeKind::Abut),
            ..front(w)
        };
        m.beneath = vec![Beneath {
            edge: 3,
            from: 0.0,
            to: w.width * FT,
            member: InstId(9),
            top: 18.0 * FT,
        }];
        m
    };
    let e = refused_as(&[abutting(&low)], codes::E_ROOF_ABUT_LOW);
    for z in [15.0 + 7.0 + 10.0 / 12.0 * steepness(1.0), 18.0] {
        assert!(e.message.contains(&format!("{:.3}", z * FT)), "{e}");
    }
    within(15.0 + 7.0 + 10.0 / 12.0 * steepness(1.0), 23.18, 0.005);
    assert_eq!(e.edges, [3]);

    // 9 ft walls and 6:12: a roof, with its top ridge at 13.43 ft.
    let a = built(&[abutting(&Wing {
        plate: 9.0,
        pitch: 0.5,
        ..MODEL_B
    })]);
    within(a.layout.ridge / FT, 13.43, 0.005);
    let p = &a.layout.parts[0];
    let abut: Vec<_> = p
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Abut)
        .collect();
    assert_eq!(abut.len(), 1);
    assert_eq!(abut[0].over.len(), 1);
    assert_eq!(abut[0].over[0].2, InstId(9));
    within(abut[0].over[0].1, 14.0 * FT, 1e-9);
    // It stops in the plane of the wall: nothing of it lies beyond.
    assert!(!p.covers(v(13.0 * FT, 0.001)) && p.covers(v(13.0 * FT, -0.001)));
    assert!(!p.covers(v(5.5 * FT, 0.001)) && p.covers(v(5.5 * FT, -0.001)));
    consistent(&a.layout);
}

#[test]
fn roof_6_11_case_21_shallower_wing() {
    let shallow = Wing {
        pitch: 0.5,
        ..MODEL_B
    };
    let a = cross_gable(&shallow);
    let p = &a.layout.parts;
    let (tw, tm, k) = (
        10.0 / 12.0 * steepness(0.5),
        10.0 / 12.0 * steepness(10.0 / 12.0),
        10.0 / 12.0,
    );
    within(tw, 0.9317, 5e-5);
    // The top meets the host at 4.016 ft and the underside at 4.200 ft: L is the larger.
    let lone = |m: RoofMember| {
        built(&[RoofMember { joins: None, ..m }])
            .layout
            .parts
            .remove(0)
    };
    let (main, wing) = (lone(big()), lone(front(&shallow)));
    let closing = wing
        .edges
        .iter()
        .position(|e| e.kind == EdgeKind::Open)
        .unwrap();
    let e = extend_into(&wing, closing, std::slice::from_ref(&main)).unwrap();
    within(e.top / FT, 4.016, 5e-4);
    within(e.under / FT, 4.2, 1e-9);
    within(extension_ft(&a.layout), 4.2, 1e-9);
    // The valley of the top starts 0.184 ft outside the wall line, where the main run-out and the wing are level.
    let start = (tm - tw) / k;
    within(start, 0.184, 5e-4);
    close(at_ft(p, 6.0 + 1e-9, -start).1, 18.0 + tw);
    assert!(at_ft(p, 6.001, -start + 0.05).1 > at_ft(p, 6.001, -start).1);
    // Without the run-out the main top would stand 0.153 ft above the wing's on y = 0; with it the top is continuous.
    within(tm - tw, 0.153, 5e-4);
    within(at_ft(p, 6.001, 1e-7).1, at_ft(p, 6.001, -1e-7).1, 1e-6);
    let bare: Vec<RoofPart> = p
        .iter()
        .map(|q| RoofPart {
            runout: Vec::new(),
            ..q.clone()
        })
        .collect();
    within(
        at_ft(&bare, 6.001, 1e-3).1 - at_ft(&bare, 6.001, -1e-3).1,
        tm - tw,
        2e-3,
    );
    assert!(!seams(&bare).steps.is_empty());
    creased(p);
    consistent(&a.layout);
    no_step(p, &a.layout.outline.pts, 10.0 / 12.0);
}

#[test]
fn roof_6_11_case_22_thinner_wing() {
    let thin = Wing {
        pitch: 10.0 / 12.0,
        thickness: 0.5,
        ..MODEL_B
    };
    let a = cross_gable(&thin);
    let p = &a.layout.parts;
    // The underside governs: 7.000 ft. The top alone would give 6.479 ft.
    within(extension_ft(&a.layout), 7.0, 1e-9);
    let k = 10.0 / 12.0;
    let (tw, tm) = (0.5 * steepness(k), k * steepness(k));
    within((7.0 * k + tw - tm) / k, 6.479, 5e-4);
    // The valley starts 0.521 ft outside the wall line.
    let start = (tm - tw) / k;
    within(start, 0.521, 5e-4);
    close(at_ft(p, 6.0 + 1e-9, -start).1, 18.0 + tw);
    creased(p);
    consistent(&a.layout);
    no_step(p, &a.layout.outline.pts, k);
}

#[test]
fn a_joined_shed_has_to_be_less_steep_than_its_host() {
    // A porch 1 ft deep, its low edge outside: it rises towards the main slope.
    let porch = |pitch: f64| {
        let mut m = front(&Wing {
            proud: 1.0,
            ..MODEL_B
        });
        m.spec.shape = RoofShape::Shed;
        m.spec.pitch = Some(Pitch::Slope(pitch));
        m.spec.ridge_dir = None;
        m.spec.low = Some("outer".into());
        m
    };
    for pitch in [10.0 / 12.0, 1.0] {
        refused_as(&[big(), porch(pitch)], codes::E_ROOF_NEVER_MEETS);
    }
    let a = built(&[big(), porch(0.5)]);
    // 1 ft at 6:12 is 0.5 ft, made up at 4:12 in 1.5 ft on the underside.
    within(extension_ft(&a.layout), 1.5, 1e-9);
    // Falling towards the host it never dies into it either.
    let mut away = porch(0.5);
    away.outline[3].set.kind = None;
    away.spec.low = None;
    away.outline[1].set.kind = Some(EdgeKind::Gable);
    away.outline[3].set.kind = Some(EdgeKind::Open);
    away.spec.low = Some("near".into());
    refused_as(&[big(), away], codes::E_ROOF_NEVER_MEETS);
}

#[test]
fn a_part_leaves_its_host_across_an_eave() {
    // Off the west gable end of the main roof.
    let mut m = front(&MODEL_B);
    for (e, p) in m
        .outline
        .iter_mut()
        .zip([(0.0, 20.0), (-4.0, 20.0), (-4.0, 6.0), (0.0, 6.0)])
    {
        e.at = v(p.0 * FT, p.1 * FT);
    }
    m.spec.ridge_dir = Some(v(1.0, 0.0));
    refused_as(&[big(), m.clone()], codes::E_ROOF_JOIN_PLATE);
    // Past the end of the eave.
    refused_as(
        &[
            big(),
            front(&Wing {
                west: 25.0,
                ..MODEL_B
            }),
        ],
        codes::E_ROOF_JOIN_PLATE,
    );
    // Not touching it at all.
    for e in &mut m.outline {
        e.at = e.at - v(30.0, 0.0);
    }
    refused_as(&[big(), m], codes::E_ROOF_JOIN_PLATE);
}

#[test]
fn a_wing_with_four_walls_of_its_own_is_extended_too() {
    // Its outline closes by itself; the gable against the main eave is the side it is extended across.
    let mut m = front(&MODEL_B);
    m.outline[3].set.kind = None;
    let a = built(&[big(), m]);
    let b = cross_gable(&MODEL_B);
    assert_eq!(footprints(&a.layout.parts), footprints(&b.layout.parts));
    assert_eq!(a.layout.outline, b.layout.outline);
}

#[test]
fn the_wing_of_a_wing_joins_the_roof_it_stands_on() {
    // A second bay, 6 ft wide, on the west side of the first one, whose own ridge runs north.
    let long = Wing {
        proud: 16.0,
        ..MODEL_B
    };
    let mut o = outline(
        &[(6.0, -4.0), (3.0, -4.0), (3.0, -10.0), (6.0, -10.0)].map(|p| (p.0 * FT, p.1 * FT)),
        18.0 * FT,
    );
    o[3].set.kind = Some(EdgeKind::Open);
    let third = RoofMember {
        joins: Some(WING),
        ..RoofMember::new(
            InstId(3),
            "small",
            o,
            RoofSpec {
                ridge_dir: Some(v(1.0, 0.0)),
                ..front(&MODEL_B).spec
            },
        )
    };
    let a = built(&[big(), front(&long), third.clone()]);
    assert_eq!(a.layout.members, [MAIN, WING, InstId(3)]);
    // 3 ft of half-span at 12:12 against 12:12.
    let small = a.layout.parts.iter().find(|p| p.roof == InstId(3)).unwrap();
    within(
        small.footprint.iter().map(|q| q.x).fold(f64::MIN, f64::max),
        9.0 * FT,
        1e-9,
    );
    creased(&a.layout.parts);
    consistent(&a.layout);
    // Written before the roof it joins, it is built after it and has the lower priority of its place in the document.
    let b = built(&[big(), third.clone(), front(&long)]);
    let order: Vec<InstId> = b.layout.parts.iter().map(|p| p.roof).collect();
    assert_eq!(order, [MAIN, InstId(3), WING]);
    assert_eq!(a.layout.outline, b.layout.outline);
    // A circle of joins is refused.
    let mut round = [big(), front(&long)];
    round[0].joins = Some(WING);
    refused_as(&round, codes::E_CYCLE);
    refused_as(&[big(), third], codes::E_CYCLE);
}

#[test]
fn explicit_parts_that_overlap_combine_without_an_extension() {
    // The two rectangles of the L, each a roof of its own; the wing is drawn to y = 3 by hand.
    let g = |o: &[(f64, f64)]| one(o, RoofShape::Gable, S9);
    let wing = RoofMember {
        roof: WING,
        name: "wing".into(),
        joins: Some(MAIN),
        spec: RoofSpec {
            ridge_dir: Some(v(0.0, 1.0)),
            ..spec(RoofShape::Gable, S9)
        },
        ..g(&[(0.0, 3.0), (4.0, 3.0), (4.0, 10.0), (0.0, 10.0)])
    };
    let a = built(&[
        g(&[(0.0, 0.0), (12.0, 0.0), (12.0, 5.0), (0.0, 5.0)]),
        wing.clone(),
    ]);
    let auto = built(&[one(&L, RoofShape::Gable, S9)]);
    let points: Vec<V2> = L.iter().map(|p| v(p.0, p.1)).collect();
    for q in samples(&points, 0.29, 60) {
        let [x, y] =
            [&a, &auto].map(|a| orbit_core::kinds::roof::part::shell_at(&a.layout.parts, q));
        match (x, y) {
            (Some(x), Some(y)) => {
                close(x.0, y.0);
                close(x.1, y.1);
            }
            (x, y) => assert_eq!(x, y),
        }
    }
    // Too short by half, its gable stands open inside the main roof: a cliff, with what it lies between.
    let mut short = wing;
    short.outline[0].at.y = 4.5;
    short.outline[1].at.y = 4.5;
    let e = refused_as(
        &[
            g(&[(0.0, 0.0), (12.0, 0.0), (12.0, 5.0), (0.0, 5.0)]),
            short,
        ],
        codes::E_ROOF_CLIFF,
    );
    assert!(
        e.message.contains("`wing`") && e.message.contains("`r`"),
        "{e}"
    );
    assert!(e.remedies.contains(&Remedy::Dormer) && e.piece.len() == 2);
    assert!(
        e.piece.iter().all(|q| (q.y - 4.5).abs() < 1e-6),
        "{:?}",
        e.piece
    );
}

#[test]
fn an_assembly_in_a_turned_or_mirrored_group_is_the_same_roof() {
    let plain = cross_gable(&MODEL_B);
    let (sin, cos) = (0.5, 3f64.sqrt() / 2.0);
    for mirror in [1.0, -1.0] {
        let frame = Frame {
            origin: V3::new(17.0, -6.0, 1.0),
            x: V3::new(cos, sin, 0.0),
            y: V3::new(-sin, cos, 0.0) * mirror,
            z: V3::Z,
        };
        let a = built(&[big(), front(&MODEL_B)].map(|m| RoofMember { frame, ..m }));
        for (x, y) in [
            (a.layout.ridge, plain.layout.ridge),
            (a.layout.eave, plain.layout.eave),
        ] {
            close(x, y);
        }
        within(sloped_area(&a.layout), sloped_area(&plain.layout), 1e-7);
        assert_eq!((a.notes.len(), a.layout.faces.len()), (2, 4));
        creased(&a.layout.parts);
        consistent(&a.layout);
        for q in samples(&plain.layout.outline.pts, 0.2, 40) {
            let w = frame.point(q.with_z(0.0)).xy();
            let two = [(&plain, q), (&a, w)]
                .map(|(a, q)| orbit_core::kinds::roof::part::shell_at(&a.layout.parts, q));
            if let [Some(a), Some(b)] = two {
                close(a.0, b.0);
                close(a.1, b.1);
            } else {
                assert_eq!(two[0], two[1]);
            }
        }
    }
}

#[test]
fn what_stands_beneath_is_listed_per_edge() {
    let mut m = big();
    let w = InstId(40);
    m.beneath = vec![Beneath {
        edge: 0,
        from: 1.0,
        to: 34.0 * FT,
        member: w,
        top: 18.0 * FT,
    }];
    let a = built(&[m, front(&MODEL_B)]);
    let over: Vec<(f64, f64)> = a.layout.parts[0]
        .edges
        .iter()
        .filter(|e| e.label.as_deref() == Some("south"))
        .flat_map(|e| {
            e.over.iter().map(|(f, t, m)| {
                assert_eq!(*m, w);
                (*f, *t)
            })
        })
        .collect();
    // Split with the edge: 0 to 6, 6 to 20 and 20 to 34 ft, each from its own start.
    let want = [(1.0, 6.0 * FT), (0.0, 14.0 * FT), (0.0, 14.0 * FT)];
    assert_eq!(over.len(), 3);
    for (g, w) in over.iter().zip(want) {
        within(g.0, w.0, 1e-9);
        within(g.1, w.1, 1e-9);
    }
}

#[test]
fn an_outline_with_a_courtyard_is_refused() {
    let mut p = orbit_core::value::Path2 {
        pts: vec![v(0.0, 0.0), v(9.0, 0.0), v(9.0, 9.0), v(0.0, 9.0)],
        closed: true,
        ..Default::default()
    };
    let o = outline_edges(&p, 3.0).unwrap();
    assert_eq!(o.len(), 4);
    assert!(assemble(&[RoofMember::new(MAIN, "r", o, spec(RoofShape::Flat, 0.0))]).is_ok());
    p.holes = vec![vec![v(3.0, 3.0), v(3.0, 6.0), v(6.0, 6.0), v(6.0, 3.0)]];
    assert_eq!(
        outline_edges(&p, 3.0).unwrap_err().code,
        codes::E_ROOF_COMPLEX
    );
    p.closed = false;
    assert_eq!(outline_edges(&p, 3.0).unwrap_err().code, codes::E_ROOF_OPEN);
}
