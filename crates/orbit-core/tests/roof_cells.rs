//! The solids of roofs (6.5) and of the walls beneath them (6.6), by the closed forms of the cases of 6.11. What is cut
//! from them is in `roof_voids.rs`, random roofs are in `roof_cells_props.rs`.

#[path = "roof_solid.rs"]
mod roof_solid;
use roof_solid::*;

use orbit_core::kernel::{Cell, Settled};
use orbit_core::kinds::roof::assembly::combine;
use orbit_core::kinds::roof::cells::{
    cap_prism, cover, feature, member, soffit, SHELL,
};
use orbit_core::kinds::roof::layout::{extend_into, Beneath, RoofMember};
use orbit_core::kinds::roof::part::steepness;
use orbit_core::kinds::roof::shapes::{OutlineEdge, RoofShape, RoofSpec};
use orbit_core::kinds::{EdgeKind, RoofLayout, RoofPart};
use orbit_core::{Frame, InstId, V2, V3};

const S9: f64 = 0.75;

fn roof(o: Vec<OutlineEdge>, s: RoofSpec) -> RoofLayout {
    built(&[RoofMember::new(MAIN, "r", o, s)]).layout
}

fn overhanging(shape: RoofShape, pitch: f64, overhang: f64) -> RoofSpec {
    RoofSpec {
        overhang: Some(overhang),
        ..spec(shape, pitch)
    }
}

/// The body, and that nothing upright is left of it more than `T_IN` inside the outline.
#[track_caller]
fn creased_body(l: &RoofLayout) -> Settled {
    let b = body(l);
    let up = upright_inside(&sound(&b), &l.outline.pts);
    assert!(up.is_empty(), "{up:?}");
    b
}

/// A roof cell's interval over a point, against expected values.
#[track_caller]
fn is_over(b: &Settled, x: f64, y: f64, (u, t): (f64, f64)) {
    let got = over(&b.cells, x, y);
    within(got.0, u, 2e-6);
    within(got.1, t, 2e-6);
}

/// The one cell of a wall under one part.
#[track_caller]
fn only(c: &orbit_core::kinds::roof::cells::Capped) -> &Cell {
    assert_eq!(c.beyond, 0.0);
    assert_eq!(c.shell.cells.len(), 1, "one convex cell");
    &c.shell.cells[0]
}

#[test]
fn roof_6_11_case_01_gable() {
    let l = roof(rect(8.0, 6.0, 3.6), overhanging(RoofShape::Gable, S9, 0.45));
    let b = creased_body(&l);
    // 8.9 by 6.9 by a vertical thickness of 250 mm · 1.25.
    within(total(&b.cells), 8.9 * 6.9 * 0.3125, 1e-4);
    within(total(&b.cells), 19.1906, 1.5e-4);
    for x in [-0.449, 0.1, 4.0, 8.449] {
        is_over(&b, x, 3.0, (5.85, 6.1625));
        is_over(&b, x, -0.4499, (3.6 - S9 * 0.4499, 3.9125 - S9 * 0.4499));
        is_over(&b, x, 0.1, (3.675, 3.9875));
    }
    for (x, y) in [(-0.451, 3.0), (8.451, 3.0), (4.0, -0.451), (4.0, 6.451)] {
        assert!(column(&b.cells, v(x, y)).is_empty());
    }
    let low = b
        .cells
        .iter()
        .map(|c| c.aabb().min.z)
        .fold(f64::MAX, f64::min);
    within(low, 3.2625, 2e-6);
}

#[test]
fn roof_6_11_case_01_walls() {
    let l = roof(rect(8.0, 6.0, 3.6), overhanging(RoofShape::Gable, S9, 0.45));
    let b = body(&l);
    // The eave wall: 3.60 m at its outer face and 3.75 m at its inner face.
    let south = capped(&block(0.0, 0.0, 8.0, 0.2), 0.0, 3.6, &l.parts);
    let c = only(&south);
    assert_eq!((corners(c, V3::X), tops(c).len()), (4, 1));
    within(over(&[c.clone()], 4.0, 1e-9).1, 3.6, 2e-6);
    within(over(&[c.clone()], 4.0, 0.2 - 1e-9).1, 3.75, 2e-6);
    within(c.volume(), 8.0 * 0.2 * (3.6 + 3.75) / 2.0, 1e-5);
    // The gable wall is a pentagon, whatever top it was given.
    for top in [2.0, 3.6, 9.0] {
        let west = capped(&block(0.0, 0.0, 0.2, 6.0), 0.0, top, &l.parts);
        let c = only(&west);
        assert_eq!((corners(c, -V3::X), corners(c, V3::X)), (5, 5));
        within(c.volume(), 0.2 * (6.0 * 3.6 + 6.0 * 2.25 / 2.0), 1e-5);
        // F3: two contacts with the roof, one per slope, that cover its top.
        let t = touching(&west.shell.cells, &b.cells);
        assert_eq!(t.len(), 2, "{t:?}");
        for (n, area) in t {
            assert!(n.z > 0.0);
            within(area, 0.2 * 3.0 * steepness(S9), 1e-5);
        }
    }
}

#[test]
fn roof_6_11_case_02_hip() {
    let l = roof(rect(12.0, 8.0, 3.0), spec(RoofShape::Hip, 0.5));
    let b = creased_body(&l);
    let thick = 0.25 * steepness(0.5);
    // Equal pitches: the plan including the overhang, with its square corners, times the vertical thickness.
    within(total(&b.cells), 12.6 * 8.6 * thick, 1e-4);
    for x in [4.0, 6.0, 8.0] {
        is_over(&b, x, 4.0, (5.0, 5.0 + thick));
    }
    // The hips, on to the corners of the eaves.
    for k in [-0.2999, -0.1, 0.5, 3.9] {
        for (x, y) in [(k, k), (12.0 - k, k), (12.0 - k, 8.0 - k), (k, 8.0 - k)] {
            is_over(&b, x, y, (3.0 + 0.5 * k, 3.0 + 0.5 * k + thick));
        }
    }
    // Every wall of a hip roof is an eave wall.
    let c = capped(&block(0.0, 0.0, 12.0, 0.2), 0.0, 3.0, &l.parts);
    // Square ends lie under the end slopes: 0.1 m of plan at 45 degrees is lower there.
    assert_eq!(tops(only(&c)).len(), 3);
}

#[test]
fn roof_6_11_case_03_shed() {
    let l = roof(rect(6.0, 4.0, 2.4), spec(RoofShape::Shed, 0.25));
    let b = creased_body(&l);
    let thick = 0.25 * steepness(0.25);
    within(total(&b.cells), 6.6 * 4.6 * thick, 1e-4);
    is_over(&b, 3.0, 4.0, (3.4, 3.4 + thick));
    is_over(
        &b,
        3.0,
        -0.2999,
        (2.4 - 0.25 * 0.2999, 2.4 - 0.25 * 0.2999 + thick),
    );
    // The low wall is bevelled, the high wall follows the plane, the side walls are trapezoids.
    let wall = |x0: f64, y0: f64, x1: f64, y1: f64| {
        let c = capped(&block(x0, y0, x1, y1), 0.0, 2.4, &l.parts);
        only(&c).clone()
    };
    let (low, high) = (wall(0.0, 0.0, 6.0, 0.2), wall(0.0, 3.8, 6.0, 4.0));
    within(low.volume(), 6.0 * 0.2 * (2.4 + 2.45) / 2.0, 1e-5);
    within(high.volume(), 6.0 * 0.2 * (3.35 + 3.4) / 2.0, 1e-5);
    for x in [0.0, 5.8] {
        let side = wall(x, 0.0, x + 0.2, 4.0);
        assert_eq!((corners(&side, V3::X), side.faces.len()), (4, 6));
        within(side.volume(), 0.2 * 4.0 * (2.4 + 3.4) / 2.0, 1e-5);
        // The two upright edges of the trapezoid.
        within(over(&[side.clone()], x + 0.1, 1e-9).1, 2.4, 2e-6);
        within(over(&[side.clone()], x + 0.1, 4.0 - 1e-9).1, 3.4, 2e-6);
    }
}

#[test]
fn roof_6_11_case_03_shed_on_an_l_has_one_plane_over_both_arms() {
    let l = roof(outline(&L, 2.4), spec(RoofShape::Shed, 0.25));
    let b = creased_body(&l);
    let thick = 0.25 * steepness(0.25);
    for (x, y) in [
        (11.0, 4.0),
        (1.0, 9.0),
        (2.0, 2.0),
        (12.2, 1.0),
        (4.1, 10.1),
    ] {
        is_over(&b, x, y, (2.4 + 0.25 * y, 2.4 + 0.25 * y + thick));
    }
    assert!(column(&b.cells, v(5.0, 6.0)).is_empty());
    // The L (80 m²), a strip along its 44 m, and at each of five outside corners a square that the inside one gives back.
    within(
        total(&b.cells),
        (80.0 + 44.0 * 0.3 + (5.0 - 1.0) * 0.09) * thick,
        1e-4,
    );
}

#[test]
fn roof_6_11_case_04_gambrel() {
    let l = roof(rect(10.0, 8.0, 3.0), RoofSpec::new(RoofShape::Gambrel));
    let b = creased_body(&l);
    let (s1, s2) = (20.0f64 / 12.0, 7.0f64 / 12.0);
    let (t1, t2) = (0.25 * steepness(s1), 0.25 * steepness(s2));
    is_over(&b, 5.0, 4.0, (6.85, 6.85 + t2));
    let top_break = 1.4 - (t1 - t2) / (s1 - s2);
    is_over(&b, 5.0, 1.4, (3.0 + s1 * 1.4, 3.0 + s1 * 1.4 + t2));
    is_over(
        &b,
        5.0,
        top_break,
        (3.0 + s1 * top_break, 3.0 + s1 * top_break + t1),
    );
    // The gable wall is one convex cell under four planes, and rests on them with four contacts.
    let west = capped(&block(0.0, 0.0, 0.2, 8.0), 0.0, 3.0, &l.parts);
    let c = only(&west);
    assert_eq!((corners(c, V3::X), tops(c).len()), (7, 4));
    let section =
        2.0 * (1.4 * (3.0 + 5.333333333333333) / 2.0 + 2.6 * (5.333333333333333 + 6.85) / 2.0);
    within(c.volume(), 0.2 * section, 1e-5);
    let t = touching(&west.shell.cells, &b.cells);
    assert_eq!(t.len(), 4);
    let whole: f64 = t.iter().map(|t| t.1).sum();
    within(
        whole,
        0.4 * (1.4 * steepness(s1) + 2.6 * steepness(s2)),
        1e-5,
    );
    let most = t.iter().map(|t| t.1).fold(0.0, f64::max);
    within(most / whole, 0.2626, 1e-4);
}

#[test]
fn roof_6_11_case_05_mansard_with_a_flat_deck() {
    let l = roof(
        rect(10.0, 8.0, 3.0),
        RoofSpec {
            upper_pitch: Some(0.0),
            ..RoofSpec::new(RoofShape::Mansard)
        },
    );
    let b = creased_body(&l);
    for (x, y) in [(5.0, 4.0), (0.81, 0.81), (9.1, 7.1), (2.0, 6.0)] {
        is_over(&b, x, y, (5.4, 5.65));
    }
    // No gap where deck and slope meet: one stretch of roof on every line across the break.
    for k in 0..100 {
        over(&b.cells, 5.0, 0.4 + 0.006 * k as f64);
    }
    let s = sound(&b);
    let deck: f64 = s
        .pieces
        .iter()
        .filter(|p| p.normal == V3::Z)
        .map(|p| area_of(&s, p))
        .sum();
    // On top the deck begins nearer the eave than on the underside.
    let on_top = 0.8 - 0.25 * (steepness(3.0) - 1.0) / 3.0;
    within(deck, (10.0 - 2.0 * on_top) * (8.0 - 2.0 * on_top), 1e-3);
}

fn l_hip(x: f64, y: f64) -> f64 {
    S9 * x
        .min(y)
        .min(12.0 - x)
        .min(10.0 - y)
        .min((5.0 - y).max(4.0 - x))
}

#[test]
fn roof_6_11_case_06_l_hip() {
    let thick = 0.25 * steepness(S9);
    let (sin, cos) = (0.5, 3f64.sqrt() / 2.0);
    let turned = Frame {
        origin: V3::new(17.0, -6.0, 1.0),
        x: V3::new(cos, sin, 0.0),
        y: V3::new(-sin, cos, 0.0),
        z: V3::Z,
    };
    for frame in [Frame::WORLD, turned] {
        let m = RoofMember::new(MAIN, "r", outline(&L, 3.0), spec(RoofShape::Hip, S9));
        let l = built(&[RoofMember { frame, ..m }]).layout;
        let b = creased_body(&l);
        // Plates are elevations already, whatever the group's.
        let up = 3.0;
        let at = |x: f64, y: f64| frame.point(V3::new(x, y, 0.0)).xy();
        let points: Vec<V2> = L.iter().map(|p| v(p.0, p.1)).collect();
        for q in samples(&points, 0.0, 30) {
            if in_polygon(&points, q) {
                let (w, z) = (at(q.x, q.y), up + l_hip(q.x, q.y));
                is_over(&b, w.x, w.y, (z, z + thick));
            }
        }
        for (x, y, z) in [
            (0.15, 4.95, 0.1125),
            (4.29, 5.01, -0.0075),
            (-0.001, 5.299, -0.00075),
        ] {
            let w = at(x, y);
            within(over(&b.cells, w.x, w.y).0, up + z, 2e-6);
        }
        // Equal pitches: the L (80 m²), 44 m of strip, five squares and one given back.
        within(
            total(&b.cells),
            (80.0 + 44.0 * 0.3 + 4.0 * 0.09) * thick,
            2e-4,
        );
        // The west wall under both rectangles: its top at (0.15, 4.95) is the same plate + 0.1125 m.
        let wall = path(&[at(0.0, 0.0), at(0.2, 0.0), at(0.2, 10.0), at(0.0, 10.0)]);
        let c = capped(&wall, 0.0, up, &l.parts);
        assert_eq!(c.beyond, 0.0);
        let w = at(0.15, 4.95);
        within(over(&c.shell.cells, w.x, w.y).1, up + 0.1125, 2e-6);
    }
}

#[test]
fn roof_6_11_case_07_l_gable() {
    let l = roof(outline(&L, 3.0), spec(RoofShape::Gable, S9));
    let b = creased_body(&l);
    let thick = 0.25 * steepness(S9);
    for (x, y, z) in [
        (2.0, 3.0, 1.5),
        (2.0, 4.0, 1.5),
        (2.0, 2.9, S9 * 2.1),
        (0.1, 4.0, 0.75),
        (-0.2, 5.1, -0.075),
        (-0.1, 5.2, -0.075),
    ] {
        is_over(&b, x, y, (3.0 + z, 3.0 + z + thick));
    }
    // The main gable wall runs on under the wing, and its top over (0.1, 4.0) is the roof's.
    let c = capped(&block(0.0, 0.0, 0.2, 5.0), 0.0, 3.0, &l.parts);
    within(over(&c.shell.cells, 0.1, 4.0).1, 3.75, 2e-6);
}

#[test]
fn roof_6_11_case_08_cross_gable() {
    let l = cross_gable(&MODEL_B).layout;
    // No upright face on x = 6 ft or y = 0, or anywhere else inside.
    let b = creased_body(&l);
    let (tw, tm, k) = (
        10.0 / 12.0 * steepness(1.0),
        10.0 / 12.0 * steepness(10.0 / 12.0),
        10.0 / 12.0,
    );
    let ft = |x: f64, y: f64| {
        let (u, t) = over(&b.cells, x * FT, y * FT);
        (u / FT, t / FT)
    };
    let near = |got: f64, want: f64| within(got, want, 1e-5);
    near(ft(27.0, 13.0).1, 18.0 + 13.0 * k + tm);
    near(ft(13.0, -2.0).1, 18.0 + 7.0 + tw);
    // Over the main wall just inside the wing; the inside-corner overhang; across x = 6.
    near(ft(6.6, 0.1).0, 18.6);
    near(ft(5.5, -0.5).0, 18.0 - 0.5 * k);
    near(ft(5.999, 0.05).1, 18.0 - 0.001 + tw);
    near(ft(6.001, 0.05).1, 18.0 + 0.001 + tw);
    // The two eaves arrive at their own heights: 17.167 ft and 17.000 ft.
    near(ft(-0.5, -0.9999).0, 18.0 - 0.9999 * k);
    near(ft(5.0001, -3.0).0, 18.0 - 0.9999);

    // One body of two members, tagged each with its own.
    for (roof, parts) in [(MAIN, 1), (WING, 1)] {
        assert_eq!(l.parts.iter().filter(|p| p.roof == roof).count(), parts);
        let own = member(&b.cells, roof);
        assert!(!own.is_empty());
        for (i, c) in own.iter().enumerate() {
            assert_eq!((&*c.tag.role, c.tag.index), (SHELL, i as u32));
        }
    }
    assert_eq!(
        member(&b.cells, MAIN).len() + member(&b.cells, WING).len(),
        b.cells.len()
    );
    // What the wing's plane governs is the wing's cell, although the main part passes under it.
    let owner = |x: f64, y: f64| {
        let q = v(x * FT, y * FT);
        let c = b
            .cells
            .iter()
            .find(|c| !column(&[(*c).clone()], q).is_empty());
        c.unwrap().tag.inst
    };
    assert_eq!((owner(13.0, 2.0), owner(2.0, 5.0)), (WING, MAIN));

    // The wall between house and wing rises to the higher of the two undersides.
    let c = capped(
        &block(0.0, 0.0, 34.0 * FT, 8.0 / 12.0 * FT),
        0.0,
        18.0 * FT,
        &l.parts,
    );
    near(over(&c.shell.cells, 6.6 * FT, 0.1 * FT).1 / FT, 18.6);
    near(over(&c.shell.cells, 13.0 * FT, 0.3 * FT).1 / FT, 25.0);
    near(over(&c.shell.cells, 2.0 * FT, 0.3 * FT).1 / FT, 18.25);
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
    let l = roof(outline(&t, 3.0), spec(RoofShape::Gable, S9));
    let b = creased_body(&l);
    let thick = 0.25 * steepness(S9);
    for (x, y) in [(6.0, 3.0), (6.0, -4.0), (0.0, 3.0), (12.0, 3.0), (6.0, 1.0)] {
        is_over(&b, x, y, (5.25, 5.25 + thick));
    }
    // The valleys.
    for k in [0.5, 1.5, 2.5] {
        is_over(&b, 3.0 + k, k, (3.0 + S9 * k, 3.0 + S9 * k + thick));
        is_over(&b, 9.0 - k, k, (3.0 + S9 * k, 3.0 + S9 * k + thick));
    }
}

#[test]
fn roof_6_11_case_10_unequal_corner() {
    let mut walls = rect(12.0, 8.0, 3.0);
    walls[0].set.overhang = Some(0.6);
    walls[3].set.overhang = Some(0.3);
    let l = roof(walls, spec(RoofShape::Hip, S9));
    let b = creased_body(&l);
    let thick = 0.25 * steepness(S9);
    let e = 1e-4;
    is_over(
        &b,
        -0.3 + e,
        -0.6 + e,
        (2.55 + S9 * e, 2.55 + S9 * e + thick),
    );
    for k in [0.05, 0.15, 0.2999] {
        is_over(&b, -k, -k, (3.0 - S9 * k, 3.0 - S9 * k + thick));
    }
    assert!(column(&b.cells, v(-0.3001, -0.3)).is_empty());
    // 300 mm on the three other sides, 600 on this one.
    within(total(&b.cells), 12.6 * 8.9 * thick, 1e-4);
}

#[test]
fn roof_6_11_case_14_saltbox() {
    let mut walls = rect(10.0, 8.0, 5.4);
    walls[2].plate = 2.7;
    let l = roof(walls, spec(RoofShape::Gable, S9));
    let b = creased_body(&l);
    let thick = 0.25 * steepness(S9);
    is_over(&b, 5.0, 2.2, (5.4 + S9 * 2.2, 5.4 + S9 * 2.2 + thick));
    // Both walls are capped, each by the slope that rises from it.
    for (y0, y1, low) in [(0.0, 0.2, 5.4), (7.8, 8.0, 2.7)] {
        let c = capped(&block(0.0, y0, 10.0, y1), 0.0, low, &l.parts);
        within(only(&c).volume(), 2.0 * (low + 0.075), 2e-5);
    }
    // The gable wall is a pentagon with unequal eaves.
    let c = capped(&block(0.0, 0.0, 0.2, 8.0), 0.0, 5.4, &l.parts);
    assert_eq!(corners(only(&c), V3::X), 5);
    let ridge = 5.4 + S9 * 2.2;
    within(
        only(&c).volume(),
        0.2 * (2.2 * (5.4 + ridge) / 2.0 + 5.8 * (ridge + 2.7) / 2.0),
        1e-5,
    );
}

#[test]
fn roof_6_11_case_17_concave_pentagon_hip() {
    let l = roof(outline(&PENTAGON, 3.0), spec(RoofShape::Hip, 0.5));
    let b = creased_body(&l);
    let z = 3.0 + 0.5 / 1.36f64.sqrt();
    is_over(&b, 5.0, 2.0, (z, z + 0.25 * steepness(0.5)));
    for x in [4.999, 5.001] {
        within(over(&b.cells, x, 2.0).0, 3.4287, 1e-3);
    }
}

#[test]
fn roof_6_11_case_18_without_the_plate_rule_the_cells_show_the_cliff() {
    let alone = |m: RoofMember| {
        built(&[RoofMember { joins: None, ..m }])
            .layout
            .parts
            .remove(0)
    };
    let high = Wing {
        plate: 21.0,
        ..MODEL_B
    };
    let (main, wing) = (alone(big()), alone(front(&high)));
    let closing = wing.edges.iter().position(|e| e.kind == EdgeKind::Open);
    let extended = extend_into(&wing, closing.unwrap(), std::slice::from_ref(&main)).unwrap();
    let parts = combine(vec![main, extended.part]);
    let b = assembly_cells(&parts);
    let s = sound(&b);
    let (tw, tm, k) = (
        10.0 / 12.0 * steepness(1.0),
        10.0 / 12.0 * steepness(10.0 / 12.0),
        10.0 / 12.0,
    );
    let (open, level) = ((3.0 - tw - tm) / k, (3.0 - tm) / k);
    // The end of the wing's run-out at x = 6 − tw: upright, looking west, from the wall line inwards.
    let side = 6.0 - tw;
    let mut shown = 0.0;
    let mut foot = Vec::new();
    for p in s
        .pieces
        .iter()
        .filter(|p| (p.normal + V3::X).length() < 1e-6)
    {
        let at = points_of(&s, p);
        let ring: Vec<V2> = at.iter().map(|q| v(q.y / FT, q.z / FT)).collect();
        let x = at[0].x / FT;
        if (x - side).abs() > 1e-3 || ring.iter().all(|q| q.x < 1e-6) {
            continue;
        }
        // Looking west, y runs from right to left.
        shown += area(&within_y(&ring)).abs();
        foot.extend(ring);
    }
    // It joins the wing's top to its underside for the first 0.884 ft, then stands on the main top until 2.298 ft.
    within(shown, tw * open + tw * (level - open) / 2.0, 1e-3);
    let at_the_underside = |q: &&V2| (q.y - (21.0 - tw)).abs() < 1e-4 && q.x > 1e-6;
    let reach = foot
        .iter()
        .filter(at_the_underside)
        .map(|q| q.x)
        .fold(0.0, f64::max);
    within(reach, open, 1e-3);
    within(reach, 0.884, 1e-3);
    within(foot.iter().map(|q| q.x).fold(0.0, f64::max), level, 1e-3);
}

/// The part of a convex polygon where its first coordinate is not negative.
fn within_y(ring: &[V2]) -> Vec<V2> {
    let mut out = Vec::new();
    for (a, b) in pairs(ring) {
        if a.x >= 0.0 {
            out.push(*a);
        }
        if (a.x < 0.0) != (b.x < 0.0) {
            out.push(*a + (*b - *a) * (a.x / (a.x - b.x)));
        }
    }
    out
}

#[test]
fn roof_6_11_case_19_a_lower_roof_ends_against_the_wall() {
    let low = Wing {
        plate: 9.0,
        pitch: 0.5,
        ..MODEL_B
    };
    let mut m = RoofMember {
        joins: None,
        outline: bay(&low, EdgeKind::Abut),
        ..front(&low)
    };
    m.beneath = vec![Beneath {
        edge: 3,
        from: 0.0,
        to: 14.0 * FT,
        member: InstId(9),
        top: 18.0 * FT,
    }];
    let l = built(&[m]).layout;
    let b = body(&l);
    // The end of the roof lies in the plane of the wall: 16 ft wide with the eaves, as thick as the shell.
    let s = sound(&b);
    let end: f64 = s
        .pieces
        .iter()
        .filter(|p| p.normal.y > 0.999)
        .map(|p| area_of(&s, p))
        .sum();
    let shell = 16.0 * 10.0 / 12.0 * steepness(0.5) * FT * FT;
    within(end, shell, 1e-4);
    // The main wall covers it with its outer face.
    let house = built(&[big()]).layout;
    let wall = capped(
        &block(0.0, 0.0, 34.0 * FT, 8.0 / 12.0 * FT),
        0.0,
        18.0 * FT,
        &house.parts,
    );
    let t = touching(&b.cells, &wall.shell.cells);
    assert_eq!(t.len(), 1);
    within(t[0].1, shell, 1e-4);
    // The main eave passes over it.
    let highest = b.cells.iter().map(|c| c.aabb().max.z).fold(0.0, f64::max);
    let eave = body(&house);
    let lowest = eave
        .cells
        .iter()
        .map(|c| c.aabb().min.z)
        .fold(1e9, f64::min);
    within(highest / FT, 13.43, 0.005);
    within(lowest / FT, 17.167, 0.005);
}

#[test]
fn roof_6_11_case_21_shallower_wing() {
    let l = cross_gable(&Wing {
        pitch: 0.5,
        ..MODEL_B
    })
    .layout;
    let b = creased_body(&l);
    let (tw, tm, k) = (
        10.0 / 12.0 * steepness(0.5),
        10.0 / 12.0 * steepness(10.0 / 12.0),
        10.0 / 12.0,
    );
    // The valley of the top starts 0.184 ft outside the wall line, and the top is continuous across it.
    let top = |x: f64, y: f64| over(&b.cells, x * FT, y * FT).1 / FT;
    let start = (tm - tw) / k;
    within(top(6.0 + 1e-6, -start), 18.0 + tw, 1e-5);
    within(top(6.001, 1e-5), top(6.001, -1e-5), 1e-4);
    within(top(6.001, 1e-5), 18.0 + tm, 1e-4);
}

#[test]
fn roof_6_11_case_22_thinner_wing() {
    let k = 10.0 / 12.0;
    let l = cross_gable(&Wing {
        pitch: k,
        thickness: 0.5,
        ..MODEL_B
    })
    .layout;
    let b = creased_body(&l);
    let (tw, tm) = (0.5 * steepness(k), k * steepness(k));
    let top = |x: f64, y: f64| over(&b.cells, x * FT, y * FT).1 / FT;
    within(top(6.0 + 1e-6, -(tm - tw) / k), 18.0 + tw, 1e-5);
    within(top(6.001, 1e-5), top(6.001, -1e-5), 1e-4);
}

#[test]
fn every_shape_and_every_rectilinear_plan_is_a_sound_body() {
    for shape in [
        RoofShape::Flat,
        RoofShape::Shed,
        RoofShape::Gable,
        RoofShape::Hip,
        RoofShape::Gambrel,
        RoofShape::Mansard,
    ] {
        let l = roof(rect(8.0, 6.0, 3.6), RoofSpec::new(shape));
        creased_body(&l);
    }
    for (name, o) in rectilinear() {
        for shape in [RoofShape::Hip, RoofShape::Mansard] {
            let l = roof(outline(&o, 3.0), spec(shape, shape.default_pitch()));
            assert!(l.parts.len() > 1, "{name}");
            creased_body(&l);
        }
    }
}

#[test]
fn a_mirrored_assembly_is_the_mirrored_body() {
    let plain = body(&cross_gable(&MODEL_B).layout);
    let frame = Frame {
        origin: V3::new(-40.0, 12.0, 0.0),
        x: V3::new(0.8, 0.6, 0.0),
        y: V3::new(0.6, -0.8, 0.0),
        z: V3::Z,
    };
    let turned = [big(), front(&MODEL_B)].map(|m| RoofMember { frame, ..m });
    let l = built(&turned).layout;
    let b = creased_body(&l);
    within(total(&b.cells), total(&plain.cells), 1e-4);
    for roof in [MAIN, WING] {
        within(
            total(&member(&b.cells, roof)),
            total(&member(&plain.cells, roof)),
            1e-4,
        );
    }
}

#[test]
fn faces_say_what_they_are() {
    let b = body(&cross_gable(&MODEL_B).layout);
    for c in &b.cells {
        for (f, p) in c.sides() {
            let want = if p.n.z > 0.0 {
                feature::TOP
            } else if p.n.z < 0.0 {
                feature::UNDER
            } else {
                feature::SIDE
            };
            assert_eq!(f.origin.feature, want);
        }
    }
    // Every cell is its own shell cell: K6 is stated against them.
    for (i, c) in b.cells.iter().enumerate() {
        assert_eq!(c.parent as usize, i);
    }
}

#[test]
fn a_garden_wall_keeps_its_own_top_beyond_the_eaves() {
    let l = roof(rect(8.0, 6.0, 3.0), spec(RoofShape::Gable, S9));
    // From under the south slope out through the eave, 2 m high and nominally higher than the eave above it is not.
    for top in [2.0, 2.95] {
        let c = cap_prism(&block(4.0, -3.0, 4.2, 1.0), 0.0, top, &l.parts).unwrap();
        sound(&c.shell);
        within(c.beyond, 0.2 * 2.7 * top, 1e-5);
        within(over(&c.shell.cells, 4.1, -2.0).1, top, 2e-6);
        within(over(&c.shell.cells, 4.1, -0.301).1, top, 2e-6);
        within(over(&c.shell.cells, 4.1, -0.299).1, 3.0 - S9 * 0.299, 2e-6);
        within(over(&c.shell.cells, 4.1, 0.9).1, 3.0 + S9 * 0.9, 2e-6);
    }
    // One that never comes under the roof is as it was.
    let c = cap_prism(&block(20.0, 0.0, 20.2, 3.0), 0.0, 2.0, &l.parts).unwrap();
    assert_eq!(c.shell.cells.len(), 1);
    within(c.beyond, total(&c.shell.cells), 1e-12);
}

#[test]
fn a_partition_gets_a_sloped_head_and_a_cross_wall_a_ridge() {
    let l = roof(rect(8.0, 6.0, 3.0), spec(RoofShape::Gable, S9));
    let along = capped(&block(1.0, 1.0, 7.0, 1.1), 0.0, 2.5, &l.parts);
    within(only(&along).volume(), 0.6 * (3.0 + S9 * 1.05), 1e-5);
    let across = capped(&block(3.0, 1.0, 3.1, 5.0), 0.0, 2.5, &l.parts);
    assert_eq!(tops(only(&across)).len(), 2);
    // A block that begins above the roof is not under it.
    let c = cap_prism(&block(3.0, 1.0, 3.1, 1.2), 7.0, 8.0, &l.parts).unwrap();
    assert!(c.shell.cells.is_empty());
}

#[test]
fn the_cover_is_everything_beneath_the_underside() {
    let l = cross_gable(&MODEL_B).layout;
    let regions = cover(&l.parts);
    let holds = |p: V3| {
        regions
            .iter()
            .any(|r| r.planes.iter().all(|h| h.n.dot(p) <= h.d))
    };
    let mut seen = 0;
    for q in samples(&l.outline.pts, 0.5, 40) {
        if let Some((u, _)) = orbit_core::kinds::roof::part::shell_at(&l.parts, q) {
            let near = l
                .parts
                .iter()
                .flat_map(extended)
                .any(|p| to_boundary(&p, q) < 1e-3);
            if !near {
                assert!(holds(q.with_z(u - 1e-6)) && holds(q.with_z(-1e4)), "{q:?}");
                assert!(!holds(q.with_z(u + 1e-6)), "{q:?}");
                seen += 1;
            }
        }
    }
    assert!(seen > 800);
    for r in &regions {
        assert!(!r.is_bounded() && r.planes.iter().all(|p| p.n.z >= 0.0));
    }
}

#[test]
fn the_soffit_over_a_block() {
    let l = roof(rect(8.0, 6.0, 3.0), spec(RoofShape::Gable, S9));
    let of = |x0, y0, x1, y1| soffit(&l.parts, &block(x0, y0, x1, y1).pts);
    let s = of(1.0, 1.0, 2.0, 4.0).unwrap();
    // The ridge is inside: the highest point is on it and not at a corner.
    within(s.low, 3.75, 1e-9);
    within(s.high, 5.25, 1e-9);
    assert!(s.whole);
    let s = of(1.0, -1.0, 2.0, 1.0).unwrap();
    within(s.low, 3.0 - S9 * 0.3, 1e-9);
    assert!(!s.whole);
    assert_eq!(of(20.0, 0.0, 21.0, 1.0), None);
    assert_eq!(
        soffit(&[] as &[RoofPart], &block(0.0, 0.0, 1.0, 1.0).pts),
        None
    );
}

#[test]
fn an_empty_assembly_has_no_cells() {
    let b = assembly_cells(&[]);
    assert!(b.cells.is_empty() && b.dropped.is_empty());
    assert!(cover(&[]).is_empty());
}
