//! The masses of the ground (8.4): volumes, the base of a terrain, water on a bed, anchors, and what is no mass. Every case
//! is built in five poses, two of them turned 30 degrees.

mod structure_util;

use orbit_base::bundle::HostForm;
use orbit_core::diag::codes;
use orbit_core::ids::InstId;
use orbit_core::kernel::{Cell, PathError};
use orbit_core::kinds::site::{setback_line, terrain_base, Ground, SiteMass};
use orbit_core::kinds::AnchorClass;
use orbit_core::num::{Frame, V3};
use orbit_core::units::UnitSystem::{Imperial, Metric};
use orbit_core::value::Path2;
use structure_util::*;

const ROCK: InstId = InstId(5);

fn terrain(f: &Frame, outline: &Path2, z: (f64, f64)) -> SiteMass {
    SiteMass::new(ROCK, Ground::Terrain, *f, outline, z).unwrap()
}

fn shell(m: &SiteMass) -> Vec<Cell> {
    let cells = m.shell().unwrap();
    sound(&cells);
    for (i, c) in cells.iter().enumerate() {
        assert_eq!((c.tag.inst, &*c.tag.role), (m.inst, m.what.name()));
        assert_eq!(c.parent, i as u32);
    }
    cells
}

/// An outline as a ledge is drawn: a step on its south side, and a point cut out of its north.
fn ledge() -> (Path2, f64) {
    let p = path(&[
        (0.0, 0.0),
        (6.0, 0.0),
        (6.0, 2.0),
        (10.0, 2.0),
        (10.0, 8.0),
        (5.0, 6.0),
        (0.0, 8.0),
    ]);
    // 10 by 8, less 4 by 2 at the south, less a triangle 10 wide and 2 deep at the north.
    (p, 80.0 - 8.0 - 10.0)
}

#[test]
fn volumes_of_masses() {
    let (stepped, area) = ledge();
    for f in poses() {
        for (outline, area) in [(rect(0.0, 0.0, 20.0, 14.0), 280.0), (stepped.clone(), area)] {
            for (base, top) in [(-6.7, -0.4), (0.0, 4.3)] {
                let m = terrain(&f, &outline, (base, top));
                let cells = shell(&m);
                within(volume(&cells), area * (top - base), 2e-3);
                for c in &cells {
                    let (low, high) = c.extent(V3::Z);
                    within(low, base, 1e-6);
                    within(high, top, 1e-6);
                }
            }
        }
    }
}

#[test]
fn a_mass_with_a_hole() {
    // A pond's bank: a ring of ground.
    for f in poses() {
        let outline = Path2 {
            holes: vec![rect(2.0, 2.0, 4.0, 3.0).pts],
            ..rect(0.0, 0.0, 10.0, 8.0)
        };
        let cells = shell(&terrain(&f, &outline, (-2.0, 0.0)));
        within(volume(&cells), (80.0 - 12.0) * 2.0, 1e-3);
    }
}

#[test]
fn the_base_of_a_terrain() {
    // Model C: the tops are -0.4, 4.3, -4.7 and, for the water, -4.2.
    within(terrain_base([-0.4, 4.3, -4.7, -4.2], Metric), -6.7, 1e-12);
    // 6 ft is 1.8288 m.
    within(
        terrain_base([-0.4, 4.3, -4.7, -4.2], Imperial),
        -6.5288,
        1e-12,
    );
    within(terrain_base([3.0], Metric), 1.0, 1e-12);
}

#[test]
fn the_stream_lies_on_its_bed() {
    // `terrain bed { outline: rect(30m, 24m), top: stream - 50cm }` and `water run { rect(30m, 9m), top: stream, depth: 50cm }`.
    for f in poses() {
        let g = moved(&f, -8.0, -8.0);
        let bed = shell(&terrain(&g, &rect(0.0, 0.0, 30.0, 24.0), (-6.7, -4.7)));
        let run = SiteMass::new(
            InstId(6),
            Ground::Water,
            g,
            &rect(0.0, 0.0, 30.0, 9.0),
            (-4.7, -4.2),
        )
        .unwrap();
        let water = shell(&run);
        assert!(water.iter().all(|c| &*c.tag.role == "water"));
        within(volume(&water), 30.0 * 9.0 * 0.5, 1e-3);
        apart(&water, &bed);
        let t = touching(&water, &bed);
        assert_eq!(t.len(), 1);
        assert!((t[0].0 + V3::Z).length() < 1e-9);
        within(t[0].1, 270.0, 1e-3);
    }
}

#[test]
fn what_is_no_mass() {
    let f = Frame::WORLD;
    let square = rect(0.0, 0.0, 4.0, 4.0);
    for (what, z, ok) in [
        (Ground::Terrain, (-2.0, 0.0), true),
        (Ground::Terrain, (0.0, 0.0), false),
        (Ground::Terrain, (1.0, 0.0), false),
        (Ground::Water, (-0.5, 0.0), true),
        (Ground::Water, (0.5, 0.0), false),
        (Ground::Water, (f64::NAN, 0.0), false),
    ] {
        let m = SiteMass::new(ROCK, what, f, &square, z).unwrap();
        let d = m.problem("rock");
        assert_eq!(d.is_none(), ok, "{what:?} {z:?}");
        if let Some(d) = d {
            assert_eq!((d.code, d.subject), (codes::E_RANGE, Some(ROCK)));
            assert!(d.message.contains("`rock`"), "{}", d.message);
        }
    }
    let new = |outline: &Path2| SiteMass::new(ROCK, Ground::Terrain, f, outline, (-2.0, 0.0));
    let open = Path2 {
        closed: false,
        ..square.clone()
    };
    assert_eq!(new(&open), Err(PathError::Open));
    let bow = path(&[(0.0, 0.0), (4.0, 4.0), (4.0, 0.0), (0.0, 3.0)]);
    assert!(new(&bow).is_err());
    let flat = SiteMass::new(ROCK, Ground::Terrain, f, &square, (0.0, 0.0005)).unwrap();
    assert_eq!(flat.shell(), Err(PathError::Thin));
}

#[test]
fn the_anchors_of_a_mass() {
    // `cliff.west`, on which model C's trellis ends: the cliff is at (16, 6), 8 by 12, up to 4.3 m.
    for f in poses() {
        let m = terrain(
            &moved(&f, 16.0, 6.0),
            &rect(0.0, 0.0, 8.0, 12.0),
            (-6.7, 4.3),
        );
        for (name, n, out, wide) in [
            ("west", -V3::X, 0.0, 12.0),
            ("east", V3::X, 8.0, 12.0),
            ("south", -V3::Y, 0.0, 8.0),
            ("north", V3::Y, 12.0, 8.0),
        ] {
            let a = m.anchor(name).unwrap();
            assert_eq!((a.class, a.owner), (AnchorClass::Face, ROCK));
            assert!((a.frame.z - f.vector(n)).length() < 1e-9, "{name}");
            assert!(!a.frame.is_reflection());
            let from = a.frame.origin - f.point(V3::new(16.0, 6.0, -6.7));
            within(from.dot(a.frame.z), out, 1e-9);
            within(a.extent.x, wide, 1e-9);
            within(a.extent.y, 11.0, 1e-9);
            assert_eq!(a.host, HostForm::None);
        }
        let top = m.anchor("top_face").unwrap();
        assert_eq!(top.frame.origin.z, 4.3);
        assert!((top.frame.z - V3::Z).length() < 1e-9);
        assert_eq!(top.host, HostForm::None);
        for n in m.anchor_names() {
            assert!(m.anchor(&n).is_some(), "{n}");
        }
        assert!(m.anchor("summit").is_none());
    }
}

#[test]
fn the_setback_line_of_a_lot() {
    // 20 by 30 m, set back 3 m on every side.
    let line = setback_line(&rect(0.0, 0.0, 20.0, 30.0), 3.0).unwrap();
    assert_eq!(line.pts.len(), 4);
    for (x, y) in [(3.0, 3.0), (17.0, 3.0), (17.0, 27.0), (3.0, 27.0)] {
        assert!(line.pts.iter().any(|p| (*p - v(x, y)).length() < 1e-9));
    }
    assert!(setback_line(&rect(0.0, 0.0, 20.0, 30.0), 10.0).is_err());
}
