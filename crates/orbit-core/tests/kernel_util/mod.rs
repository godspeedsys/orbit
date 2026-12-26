//! What the kernel tests share: frames at awkward angles, shapes in them, and the checks every operation is put through.
#![allow(dead_code)]

use std::sync::Arc;

use orbit_core::kernel::tol::{RES, T_VTX};
use orbit_core::kernel::{check, Cell, Region2, Solid};
use orbit_core::num::{Frame, Plane, V2, V3};
use orbit_core::value::{Path2, ShapeExpr};

/// The frame turned by `yaw` about z, then `pitch` about its own x, then `roll` about its own y.
pub fn turned(origin: V3, yaw: f64, pitch: f64, roll: f64) -> Frame {
    let about_z = Frame {
        origin,
        x: V3::new(yaw.cos(), yaw.sin(), 0.0),
        y: V3::new(-yaw.sin(), yaw.cos(), 0.0),
        z: V3::Z,
    };
    let about_x = Frame {
        origin: V3::ZERO,
        x: V3::X,
        y: V3::new(0.0, pitch.cos(), pitch.sin()),
        z: V3::new(0.0, -pitch.sin(), pitch.cos()),
    };
    let about_y = Frame {
        origin: V3::ZERO,
        x: V3::new(roll.cos(), 0.0, -roll.sin()),
        y: V3::Y,
        z: V3::new(roll.sin(), 0.0, roll.cos()),
    };
    about_z.compose(&about_x).compose(&about_y)
}

/// The frames every operation is tested in: the world, off the lattice, turned 30 degrees in plan, turned by irrational
/// angles about all three axes far from the origin, and mirrored.
pub fn frames() -> Vec<(&'static str, Frame)> {
    let oblique = turned(
        V3::new(-812.3, 433.7, 61.9),
        2f64.sqrt(),
        0.3 * 3f64.sqrt(),
        1.0 / std::f64::consts::PI,
    );
    vec![
        ("world", Frame::WORLD),
        (
            "off the lattice",
            Frame {
                origin: V3::new(0.1, 0.2, 0.3),
                ..Frame::WORLD
            },
        ),
        (
            "30 degrees",
            turned(V3::new(3.7, -2.1, 0.45), 30f64.to_radians(), 0.0, 0.0),
        ),
        ("oblique", oblique),
        (
            "mirrored",
            Frame {
                x: -oblique.x,
                ..oblique
            },
        ),
    ]
}

pub fn boxed(w: f64, d: f64, h: f64) -> Arc<ShapeExpr> {
    Arc::new(ShapeExpr::Box {
        size: V3::new(w, d, h),
    })
}

pub fn at(x: f64, y: f64, z: f64, of: Arc<ShapeExpr>) -> Arc<ShapeExpr> {
    Arc::new(ShapeExpr::Placed(
        Frame {
            origin: V3::new(x, y, z),
            ..Frame::WORLD
        },
        of,
    ))
}

/// A box in a frame, from `lo` to `hi`.
pub fn block(frame: &Frame, lo: [f64; 3], hi: [f64; 3]) -> Solid {
    let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let shape = at(lo[0], lo[1], lo[2], boxed(size[0], size[1], size[2]));
    Solid::from_shape(&shape, frame).expect("a box is a solid")
}

pub fn cell(frame: &Frame, lo: [f64; 3], hi: [f64; 3]) -> Cell {
    block(frame, lo, hi).cells.remove(0)
}

/// The plane `n·x = d` of a frame, in the world.
pub fn plane(frame: &Frame, n: [f64; 3], d: f64) -> Plane {
    let v = V3::new(n[0], n[1], n[2]);
    let (n, d) = (v / v.length(), d / v.length());
    Plane::through(frame.point(n * d), frame.vector(n))
}

pub fn path(pts: &[(f64, f64)]) -> Path2 {
    Path2 {
        pts: pts.iter().map(|&(x, y)| V2::new(x, y)).collect(),
        closed: true,
        ..Path2::default()
    }
}

/// A volume is right when it differs by no more than one lattice step over the whole surface.
#[track_caller]
pub fn assert_volume(s: &Solid, expected: f64, what: &str) {
    let room = s.cells.iter().map(Cell::surface_area).sum::<f64>().max(1.0) * RES;
    let got = s.volume();
    assert!(
        (got - expected).abs() <= room,
        "{what}: the volume is {got} and should be {expected} (within {room})"
    );
}

#[track_caller]
pub fn assert_area(r: &Region2, expected: f64, what: &str) {
    let got = r.area();
    assert!(
        (got - expected).abs() <= 40.0 * RES * expected.max(1.0),
        "{what}: the area is {got} and should be {expected}"
    );
}

/// K1 for each cell and K2 for all of them.
#[track_caller]
pub fn assert_sound(s: &Solid, what: &str) {
    for (i, c) in s.cells.iter().enumerate() {
        if let Err(f) = check::k1(c) {
            panic!("{what}: cell {i}: {f}");
        }
    }
    if let Err(f) = check::k2(&s.cells) {
        panic!("{what}: {f}");
    }
}

/// K1, K2 and K6 for a solid in two parts, `kept` and `removed`, that were cut from `from`; the cells' parents need not
/// be set.
#[track_caller]
pub fn assert_tiles(from: &Solid, parts: &[&Solid], what: &str) {
    let mut all = Solid::default();
    for p in parts {
        all.cells.extend(p.cells.iter().cloned());
    }
    assert_sound(&all, what);
    let (whole, sum) = (from.volume(), all.volume());
    let room = from.cells.iter().map(Cell::surface_area).sum::<f64>() * T_VTX;
    assert!(
        (whole - sum).abs() <= room,
        "{what}: {whole} m³ became {sum} m³"
    );
}
