//! Walls a little out of line (5.2 rule 4, 5.3; 12.3 G5): what the layout says of them, planes that are nearly one, and
//! roofs that are sound over them. And roofs at the edge of the world (5.5 K5).

#[path = "roof_solid.rs"]
mod roof_solid;
use roof_solid::*;

use orbit_core::diag::{codes, Severity};
use orbit_core::kinds::roof::cells;
use orbit_core::kinds::roof::layout::{assemble, Assembled, RoofMember};
use orbit_core::kinds::roof::shapes::{RoofShape, RoofSpec};
use orbit_core::kinds::roof::text::METRIC;
use orbit_core::kinds::RoofLayout;
use orbit_core::num::{MIN_FEATURE, T_IN, WORLD_MAX};
use orbit_core::units::{LengthFormat, UnitPolicy, UnitSystem};

// ---- What the layout says ----

/// A 9 × 6 m plan whose long south wall is two, the second of them out by `by` at its far end.
fn bent(by: f64) -> Vec<(f64, f64)> {
    vec![(0.0, 0.0), (5.0, 0.0), (9.0, -by), (9.0, 6.0), (0.0, 6.0)]
}

fn hip(points: &[(f64, f64)]) -> RoofMember {
    RoofMember::new(MAIN, "r", outline(points, 3.0), spec(RoofShape::Hip, 0.75))
}

fn hairs(a: &Assembled) -> Vec<&str> {
    let all = a.notes.iter().filter(|n| n.code == codes::W_NEAR_ALIGNED);
    all.map(|n| n.message.as_str()).collect()
}

#[test]
fn walls_a_hair_out_of_line_are_told_of() {
    let a = built(&[hip(&bent(3e-4))]);
    let said = hairs(&a);
    assert_eq!(said.len(), 1, "{:?}", a.notes);
    // Both edges, the longer first, how far, and what to do.
    let order = said[0].find("`e0`").unwrap() < said[0].find("`e1`").unwrap();
    assert!(
        order && said[0].contains("`r`") && said[0].contains("0.000300 m"),
        "{}",
        said[0]
    );
    assert!(said[0].contains("draw them in line"));
    let note = a
        .notes
        .iter()
        .find(|n| n.code == codes::W_NEAR_ALIGNED)
        .unwrap();
    assert_eq!(note.at, (v(5.0, 0.0), v(9.0, -3e-4)));
    assert_eq!(note.diag(MAIN).severity, Severity::Warning);
    // The roof is built as drawn.
    assert!(a
        .layout
        .outline
        .pts
        .iter()
        .any(|q| (*q - v(9.0, -3e-4)).length() < 1e-9));
}

#[test]
fn between_which_offsets_they_are_told_of() {
    for (by, told) in [
        (0.0, false),
        (1e-7, false),
        (0.9 * T_IN, false),
        (1.1 * T_IN, true),
        (0.9 * MIN_FEATURE, true),
        (1.1 * MIN_FEATURE, false),
        (0.1, false),
    ] {
        for by in [by, -by] {
            let a = built(&[hip(&bent(by))]);
            assert_eq!(hairs(&a).len(), usize::from(told), "{by}: {:?}", a.notes);
        }
    }
}

#[test]
fn walls_that_do_not_touch_may_be_out_of_line_too() {
    // The two arms of a U end 0.4 mm apart, and that is one plane twice.
    let u = [
        (0.0, 0.0),
        (14.0, 0.0),
        (14.0, 9.0),
        (10.0, 9.0),
        (10.0, 5.0),
        (4.0, 5.0),
        (4.0, 9.0004),
        (0.0, 9.0004),
    ];
    let a = built(&[hip(&u)]);
    assert_eq!(hairs(&a).len(), 1, "{:?}", a.notes);
    assert!(hairs(&a)[0].contains("`e2`") && hairs(&a)[0].contains("`e6`"));
    sound(&assembly_cells(&a.layout.parts));
    // Not where they look opposite ways: the walls of a wing as wide as nothing are no pair.
    let l = [
        (0.0, 0.0),
        (9.0, 0.0),
        (9.0, 5.0),
        (4.0, 5.0),
        (4.0, 8.0),
        (0.0, 8.0),
    ];
    assert!(hairs(&built(&[hip(&l)])).is_empty());
}

#[test]
fn walls_with_different_roofs_are_no_pair() {
    let mut m = hip(&bent(3e-4));
    // A plate a metre up parts the planes by a metre, so nothing here is nearly one.
    m.outline[1].set.plate = Some(4.0);
    if let Ok(a) = assemble(&[m]) {
        assert!(hairs(&a).is_empty(), "{:?}", a.notes);
    }
}

#[test]
fn the_offset_in_a_document_in_feet() {
    let feet = UnitPolicy {
        primary: LengthFormat {
            system: UnitSystem::Imperial,
            ..METRIC.primary
        },
        ..METRIC
    };
    let mut m = hip(&bent(9e-4));
    m.spec.units = feet;
    let a = built(&[m]);
    // 0.9 mm is 0.57 of a sixteenth, which rounds to one; 0.3 mm is less than half of one and is told in metres.
    assert!(hairs(&a)[0].contains("1/16\""), "{:?}", hairs(&a));
    let mut m = hip(&bent(3e-4));
    m.spec.units = feet;
    assert!(hairs(&built(&[m]))[0].contains("0.000300 m"));
}

/// Out of line by no more than two solids that touch may miss one another: one wall, one plane, one crease.
#[test]
fn walls_within_the_contact_tolerance_are_one() {
    for by in [1e-6, 1e-5, 0.9 * T_IN] {
        let a = built(&[hip(&bent(by))]);
        let ys: Vec<f64> = a
            .layout
            .outline
            .pts
            .iter()
            .map(|q| q.y)
            .filter(|y| *y < 1.0)
            .collect();
        assert!(ys.iter().all(|y| y.abs() < 1e-9), "{by}: {ys:?}");
        let b = body(&a.layout);
        // A hip over a rectangle: two trapezes, two triangles.
        assert_eq!(b.cells.len(), 4, "{by}");
    }
}

// ---- The roofs themselves ----

/// Found by the first sweep: K4 failed on the nearly equal planes of the two ends of a wing 0.9 µm out of line.
#[test]
fn an_l_with_two_ends_a_micrometre_out_of_line() {
    let o = [
        (0.0, 3.0),
        (1.0, 3.0),
        (2.0, 2.9990798548893984),
        (3.0, 3.0),
        (3.0, 6.0),
        (2.0, 6.0),
        (2.0, 5.0),
        (1.0, 5.0),
        (0.0, 5.0),
    ];
    let s = RoofSpec {
        overhang: Some(1.0),
        ..spec(RoofShape::Hip, 1.4518619)
    };
    let a = built(&[RoofMember::new(MAIN, "r", outline(&o, 3.0), s)]);
    assert_eq!(verdict(&a.layout), Ok(()));
}

#[test]
fn a_wall_under_walls_out_of_line_is_capped_whole() {
    for by in [0.0, 1e-5, 1e-4, 3e-4, 9e-4, 3e-3] {
        let l = built(&[hip(&bent(by))]).layout;
        // Along the south wall, under both of its planes and the hips at its ends.
        let wall = block(0.0, 0.0, 9.0, 0.2);
        let c = capped(&wall, 0.0, 9.0, &l.parts);
        assert_eq!(c.beyond, 0.0);
        // 3 m, and 0.75 of the way in from the wall: 0.1 on the average. At each end the hip is lower: over the triangle
        // from the corner, 0.2 on both sides, by 0.75 · 0.2 / 3 on the average.
        let hips = 2.0 * (0.2 * 0.2 / 2.0) * (0.75 * 0.2 / 3.0);
        let want = 9.0 * 0.2 * (3.0 + 0.75 * 0.1) - hips;
        within(total(&c.shell.cells), want, 9.0 * 0.2 * 0.75 * by + 1e-5);
        // The same for one who has the block as cells.
        let same = cells::cap_under(&prism(&wall, 0.0, 12.0), &prism(&wall, 0.0, 9.0), &l.parts);
        assert_eq!((same.beyond, same.shell.dropped.len()), (0.0, 0));
        within(total(&same.shell.cells), total(&c.shell.cells), 1e-6);
    }
}

/// splitmix64, so that every sweep is the same each time.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
    fn coin(&mut self) -> bool {
        self.unit() < 0.5
    }
}

/// What the checker would refuse a body for (5.5; 12.3 G5: at most 1 cm³ dropped), or a step inside the outline.
fn verdict(l: &RoofLayout) -> Result<(), String> {
    let b = assembly_cells(&l.parts);
    let s = faults(&b.cells)?;
    if b.dropped_volume() > 1e-6 {
        return Err(format!("{:.1} cm3 dropped", b.dropped_volume() * 1e6));
    }
    let (got, want) = (total(&b.cells), volume_of(&l.parts));
    if (got - want).abs() > 1e-4 * want {
        return Err(format!("volume {got}, not {want}"));
    }
    match steps(&s, l).as_slice() {
        [] => Ok(()),
        up => Err(format!("upright inside the outline: {up:?}")),
    }
}

/// Rectilinear plans, turned anyhow, with every corner moved both ways by a length out of the band, small ones as often as
/// large ones. Returns what was wrong with which.
fn sweep(band: (f64, f64), n: usize) -> Vec<String> {
    let mut rng = Rng(7);
    let plans = rectilinear();
    let (mut built, mut bad) = (0, Vec::new());
    while built < n {
        let (name, pts) = &plans[(rng.unit() * plans.len() as f64) as usize];
        let (sin, cos) = rng.range(0.0, 6.3).sin_cos();
        let mut off = || {
            let size = rng.range(band.0.ln(), band.1.ln()).exp();
            if rng.coin() {
                size
            } else {
                -size
            }
        };
        let moved: Vec<(f64, f64)> = pts
            .iter()
            .map(|p| (p.0 + off(), p.1 + off()))
            .map(|(x, y)| (x * cos - y * sin, x * sin + y * cos))
            .collect();
        let s = if rng.coin() {
            spec(RoofShape::Hip, rng.range(0.2, 1.5))
        } else {
            RoofSpec::new(RoofShape::Mansard)
        };
        let shape = s.shape;
        let Ok(a) = assemble(&[RoofMember::new(MAIN, "r", outline(&moved, 3.0), s)]) else {
            continue;
        };
        built += 1;
        if let Err(e) = verdict(&a.layout) {
            bad.push(format!("{name} {shape:?} {moved:?}: {e}"));
        }
    }
    bad
}

/// From under every tolerance to a visible bend.
const BANDS: [(f64, f64); 8] = [
    (1e-9, 1e-7),
    (1e-7, 1e-6),
    (1e-6, 1e-5),
    (1e-5, 1e-4),
    (1e-4, 1e-3),
    (1e-3, 1e-2),
    (1e-2, 0.1),
    (0.1, 0.3),
];

#[test]
fn plans_with_every_corner_out_of_line() {
    for band in BANDS {
        let bad = sweep(band, 25);
        assert!(bad.is_empty(), "{band:?}: {bad:#?}");
    }
}

/// What is known to be left: with **every** corner out by between 10 micrometres and a millimetre, about one plan in a
/// hundred has a body the checker would refuse, or two faces back to back inside it that did not cancel. Outside that band
/// none has.
#[test]
#[ignore = "heavy: run in release"]
fn many_plans_with_every_corner_out_of_line() {
    for band in BANDS {
        let n = 1500;
        let bad = sweep(band, n);
        let allowed = if band.0 >= 1e-5 && band.1 <= 1e-3 {
            n / 75
        } else {
            0
        };
        println!("{band:?}: {} of {n}", bad.len());
        assert!(
            bad.len() <= allowed,
            "{band:?}: {} of {n}: {:#?}",
            bad.len(),
            bad.first()
        );
    }
}

// ---- The edge of the world ----

fn at_the_edge(
    east: f64,
    plate: f64,
) -> Result<Assembled, orbit_core::kinds::roof::part::RoofError> {
    let o = [
        (east - 9.0, 0.0),
        (east, 0.0),
        (east, 6.0),
        (east - 9.0, 6.0),
    ];
    assemble(&[RoofMember::new(
        MAIN,
        "r",
        outline(&o, plate),
        RoofSpec {
            overhang: Some(0.3),
            ..spec(RoofShape::Hip, 0.75)
        },
    )])
}

#[test]
fn a_roof_that_leaves_the_world_is_refused() {
    // The ridge is 0.75 · 3 above the plate, and the top 0.25 · 1.25 above that: 2.5625.
    for (east, plate) in [
        (WORLD_MAX - 0.31, 3.0),
        (8000.0, WORLD_MAX - 2.57),
        (8000.0, WORLD_MAX - 8.0),
        // The underside at the eave is 0.75 · 0.3 below the plate.
        (8000.0, -WORLD_MAX + 0.23),
    ] {
        let l = at_the_edge(east, plate).unwrap_or_else(|e| panic!("{east} {plate}: {e}"));
        let b = assembly_cells(&l.layout.parts);
        let want = volume_of(&l.layout.parts);
        within(total(&b.cells) + b.dropped_volume(), want, 1e-3);
    }
    for (east, plate) in [
        (WORLD_MAX - 0.29, 3.0),
        (8000.0, WORLD_MAX - 2.55),
        (8000.0, -WORLD_MAX + 0.22),
    ] {
        let e = at_the_edge(east, plate).unwrap_err();
        assert_eq!(
            (e.code, e.message.as_str()),
            (codes::E_PATH, "the roof leaves the world")
        );
    }
}

/// No layout has such parts, and a caller that makes some hears of it.
#[test]
fn cells_of_parts_outside_the_world_are_an_error() {
    let inside = built(&[hip(&bent(0.0))]).layout.parts;
    for (dx, dz) in [
        (WORLD_MAX - 5.0, 0.0),
        (0.0, WORLD_MAX - 4.0),
        (0.0, -WORLD_MAX - 3.5),
    ] {
        let mut parts = inside.clone();
        for p in &mut parts {
            p.footprint.iter_mut().for_each(|q| q.x += dx);
            p.ring
                .iter_mut()
                .chain(&mut p.runout)
                .flatten()
                .for_each(|q| q.x += dx);
            for e in &mut p.edges {
                (e.a.x, e.b.x, e.plate) = (e.a.x + dx, e.b.x + dx, e.plate + dz);
            }
        }
        assert_eq!(
            cells::assembly_cells(&parts).unwrap_err().code,
            codes::E_PATH,
            "{dx} {dz}"
        );
    }
    assert!(cells::assembly_cells(&inside).is_ok());
}
