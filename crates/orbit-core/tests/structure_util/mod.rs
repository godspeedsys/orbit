//! What the tests of columns, beams, chimneys and the ground share: the poses every case is built in, blocks in them, and
//! the checks on bodies. Expected values are worked out in the tests from the numbers of a case.
#![allow(dead_code)]

use std::f64::consts::PI;

use orbit_core::ids::InstId;
use orbit_core::kernel::{check, contact, separate, skin, Cell, ConvexRegion, Separation, Solid};
use orbit_core::kinds::floor::{cut, written_outline, Cut};
use orbit_core::kinds::structure::Cover;
use orbit_core::num::{Frame, Plane, V2, V3};
use orbit_core::value::Path2;

pub fn v(x: f64, y: f64) -> V2 {
    V2::new(x, y)
}

/// A frame at (x, y) turned by `by`, its own x reversed first when mirrored.
pub fn frame(x: f64, y: f64, by: f64, mirrored: bool) -> Frame {
    let (s, c) = by.sin_cos();
    let flip = if mirrored { -1.0 } else { 1.0 };
    Frame {
        origin: V3::new(x, y, 0.0),
        x: V3::new(c, s, 0.0) * flip,
        y: V3::new(-s, c, 0.0),
        z: V3::Z,
    }
}

/// As drawn, off the lattice, turned 30 degrees, turned obliquely far away, and mirrored at 30 degrees.
pub fn poses() -> [Frame; 5] {
    [
        Frame::WORLD,
        frame(0.1234567, -7.7654321, 0.0, false),
        frame(3.7, -2.1, PI / 6.0, false),
        frame(-812.3, 433.7, 1.234, false),
        frame(3.7, -2.1, PI / 6.0, true),
    ]
}

/// The pose moved to a point of its own plan.
pub fn moved(f: &Frame, x: f64, y: f64) -> Frame {
    Frame {
        origin: f.point(V3::new(x, y, 0.0)),
        ..*f
    }
}

pub fn at(f: &Frame, x: f64, y: f64) -> V2 {
    f.point(V3::new(x, y, 0.0)).xy()
}

pub fn path(pts: &[(f64, f64)]) -> Path2 {
    Path2 {
        pts: pts.iter().map(|(x, y)| v(*x, *y)).collect(),
        closed: true,
        ..Path2::default()
    }
}

/// `rect(w, d, at: (x, y))`, labelled.
pub fn rect(x: f64, y: f64, w: f64, d: f64) -> Path2 {
    Path2 {
        labels: ["south", "east", "north", "west"]
            .map(|l| Some(l.into()))
            .to_vec(),
        ..path(&[(x, y), (x + w, y), (x + w, y + d), (x, y + d)])
    }
}

/// The shell of an upright block on an outline drawn in a pose; each cell its own parent.
pub fn upright(f: &Frame, outline: &Path2, z0: f64, z1: f64) -> Vec<Cell> {
    let outline = written_outline(f, outline, &[]).unwrap();
    let mut cells = Solid::prism(&outline, z0, z1).unwrap().cells;
    for (c, i) in cells.iter_mut().zip(0..) {
        c.parent = i;
    }
    cells
}

/// A box from (x0, y0, z0) to (x1, y1, z1) of a pose.
pub fn block(f: &Frame, x: (f64, f64), y: (f64, f64), z: (f64, f64)) -> Vec<Cell> {
    upright(f, &rect(x.0, y.0, x.1 - x.0, y.1 - y.0), z.0, z.1)
}

/// A floor from `x` and `y` over the ranges, `thickness` below its top, with the cover it gives.
pub fn slab(inst: u128, f: &Frame, outline: &Path2, z: (f64, f64)) -> (Vec<Cell>, Cover) {
    let cells = upright(f, outline, z.0, z.1);
    let cover = Cover::of_cells(InstId(inst), &cells);
    (cells, cover)
}

/// The plane that is `z0` high at the pose's origin and rises by `sx` and `sy` along its axes; its normal is up.
pub fn slope(f: &Frame, z0: f64, sx: f64, sy: f64) -> Plane {
    let n = f.vector(V3::new(-sx, -sy, 1.0));
    Plane::through(f.point(V3::Z * z0), n / n.length())
}

pub fn volume(cells: &[Cell]) -> f64 {
    cells.iter().map(Cell::volume).sum()
}

#[track_caller]
pub fn close(got: f64, want: f64) {
    within(got, want, 1e-4);
}

#[track_caller]
pub fn within(got: f64, want: f64, by: f64) {
    assert!((got - want).abs() <= by, "got {got}, want {want}");
}

/// K1 to K5 for a body as it is.
#[track_caller]
pub fn sound(cells: &[Cell]) {
    for c in cells {
        assert_eq!(check::k1(c), Ok(()));
    }
    assert_eq!(check::k2(cells), Ok(()));
    let skin = skin(cells).unwrap();
    assert_eq!(check::k3(&skin), Ok(()));
    assert_eq!(check::k4(cells, &skin), Ok(()));
    assert_eq!(check::k5(cells), Ok(()));
    assert!((skin.volume() - volume(cells)).abs() < 1e-3);
}

/// Cuts some regions out of a shell; the body that is left satisfies K1 to K6.
#[track_caller]
pub fn cut_soundly(shell: &[Cell], voids: &[ConvexRegion]) -> Cut {
    assert!(voids.iter().all(ConvexRegion::is_bounded));
    let cut = cut(shell.to_vec(), voids);
    sound(&cut.cells);
    let mut all = cut.cells.clone();
    all.extend(cut.dropped.iter().cloned());
    for r in &cut.removed {
        all.extend(r.cells.iter().cloned());
    }
    assert_eq!(check::k6(shell, &all), Ok(()));
    cut
}

pub fn removed(cut: &Cut) -> f64 {
    cut.removed.iter().map(Solid::volume).sum()
}

/// No two cells of the blocks share volume: a plane separates each pair.
#[track_caller]
pub fn apart(a: &[Cell], b: &[Cell]) {
    for c in a {
        for d in b {
            assert!(
                matches!(separate(c, d), Separation::Apart(_)),
                "{:?} and {:?} are not apart",
                c.tag.role,
                d.tag.role
            );
        }
    }
}

/// The faces of the first block that touch the second: each direction once, with the area of contact.
pub fn touching(a: &[Cell], b: &[Cell]) -> Vec<(V3, f64)> {
    let mut out: Vec<(V3, f64)> = Vec::new();
    for t in a
        .iter()
        .flat_map(|c| b.iter().filter_map(|d| contact(c, d)))
    {
        match out
            .iter_mut()
            .find(|(n, _)| (*n - t.plane.n).length() < 1e-6)
        {
            Some((_, area)) => *area += t.area,
            None => out.push((t.plane.n, t.area)),
        }
    }
    out
}

pub fn touch_area(a: &[Cell], b: &[Cell]) -> f64 {
    touching(a, b).iter().map(|t| t.1).sum()
}
