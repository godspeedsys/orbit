//! "Required test: every built-in kind, placed in a mirrored group, yields cells equal to the reflection of the unmirrored
//! cells, and passes G4" (4.2), for columns, chimneys, beams and the ground. Floors have theirs in `floor_slab`.

mod structure_util;

use orbit_core::ids::InstId;
use orbit_core::kernel::Cell;
use orbit_core::kinds::site::{Ground, SiteMass};
use orbit_core::kinds::structure::{Beam, BeamEnd, Chimney, Column, Section};
use orbit_core::num::{Frame, Plane, V3};
use orbit_core::units::UnitSystem::Metric;
use structure_util::*;

/// The planes of a cell, reflected in x = 0 of the world when asked, in an order of their own.
fn planes(c: &Cell, reflected: bool) -> Vec<Plane> {
    let flip = if reflected { -1.0 } else { 1.0 };
    let turned = |p: &Plane| Plane {
        n: V3::new(p.n.x * flip, p.n.y, p.n.z),
        d: p.d,
    };
    c.planes.iter().map(turned).collect()
}

fn same(a: &Plane, b: &Plane) -> bool {
    (a.n - b.n).length() < 1e-6 && (a.d - b.d).abs() < 1e-5
}

/// That the cells of a block built in the mirrored frame are, one by one, the images of those built in the plain one.
#[track_caller]
fn is_image(what: &str, build: impl Fn(&Frame) -> Vec<Cell>) {
    for by in [0.0, 0.4] {
        // The image of a frame turned by `by` in the world's x = 0.
        let plain = frame(3.0, 2.0, by, false);
        let mirrored = Frame {
            origin: V3::new(-plain.origin.x, plain.origin.y, plain.origin.z),
            x: V3::new(-plain.x.x, plain.x.y, 0.0),
            y: V3::new(-plain.y.x, plain.y.y, 0.0),
            z: V3::Z,
        };
        assert!(mirrored.is_reflection());
        let (one, other) = (build(&plain), build(&mirrored));
        sound(&other);
        assert_eq!(one.len(), other.len(), "{what}");
        let mut left: Vec<Vec<Plane>> = other.iter().map(|c| planes(c, true)).collect();
        for c in &one {
            let own = planes(c, false);
            let found = left.iter().position(|o| {
                o.len() == own.len() && own.iter().all(|p| o.iter().any(|q| same(p, q)))
            });
            assert!(found.is_some(), "{what}: no image of {own:?} in {left:?}");
            left.remove(found.unwrap());
        }
    }
}

#[test]
fn columns_under_a_slope() {
    for section in [
        Section::Rect(0.3, 0.5),
        Section::Round {
            diameter: 0.4,
            facets: 8,
        },
    ] {
        is_image("column", |f| {
            let outline = rect(-2.0, -2.0, 4.0, 4.0);
            let mut slab = upright(f, &outline, 2.7, 4.0);
            let lid = slope(f, 3.0, 0.4, 0.1).flipped();
            slab = slab
                .iter()
                .map(|c| {
                    let planes: Vec<Plane> = c.planes.iter().copied().chain([lid]).collect();
                    Cell::from_planes(&planes).unwrap()
                })
                .collect();
            let cover = orbit_core::kinds::structure::Cover::of_cells(InstId(10), &slab);
            let c = Column {
                inst: InstId(1),
                frame: *f,
                section,
                base: 0.0,
                top: None,
            };
            c.raise(&[cover], Metric).unwrap().cells
        });
    }
}

#[test]
fn chimneys() {
    for (flue, cap) in [(0.0, 0.0), (0.2, 0.0), (0.2, 0.15)] {
        is_image("chimney", |f| {
            let c = Chimney {
                inst: InstId(1),
                frame: *f,
                width: 1.2,
                depth: 0.7,
                base: 0.0,
                top: 5.0,
                flue,
                cap,
            };
            c.shell().unwrap()
        });
    }
}

#[test]
fn beams_with_an_oblique_end() {
    is_image("beam", |f| {
        let n = f.vector(V3::new(-1.0, -0.4, 0.0));
        let face = Plane::through(f.point(V3::new(4.0, 1.0, 0.0)), n / n.length());
        let b = Beam {
            inst: InstId(1),
            from: BeamEnd::point(at(f, 0.0, 0.0)),
            to: BeamEnd {
                at: at(f, 4.0, 1.0),
                face: Some((InstId(20), face)),
            },
            section: (0.1, 0.2),
            base: 2.0,
            bear: 0.1,
            mirrored: f.is_reflection(),
        };
        b.shell().unwrap()
    });
}

#[test]
fn the_ground() {
    is_image("terrain", |f| {
        let outline = path(&[(0.0, 0.0), (6.0, 0.5), (5.0, 4.0), (1.0, 5.0)]);
        let m = SiteMass::new(InstId(1), Ground::Terrain, *f, &outline, (-2.0, 0.3)).unwrap();
        m.shell().unwrap()
    });
}
