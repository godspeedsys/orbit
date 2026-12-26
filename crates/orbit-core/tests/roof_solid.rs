//! What the tests of the roof's cells share: the kernel's invariants on a body, the body on vertical lines, and its skin
//! seen as what 6.5 and 6.10 speak of.
#![allow(dead_code)]

#[path = "roof_model.rs"]
pub mod roof_model;
pub use roof_model::*;

use orbit_core::kernel::{
    check, contact, settle, skin, Cell, ConvexRegion, Settled, Skin, SkinPiece, Solid,
};
use orbit_core::kinds::roof::cells::{self, cap_prism, yielded, Capped};
use orbit_core::kinds::roof::part::shell_at;
use orbit_core::kinds::{RoofLayout, RoofPart};
use orbit_core::num::{MIN_FEATURE, TOL, T_IN, T_VTX};
use orbit_core::value::Path2;
use orbit_core::{V2, V3};

/// The cells of an assembly that lies in the world.
#[track_caller]
pub fn assembly_cells(parts: &[RoofPart]) -> Settled {
    cells::assembly_cells(parts).unwrap_or_else(|e| panic!("{e}"))
}

/// K1 to K6 on the cells of a body, and nothing dropped. Returns the skin.
#[track_caller]
pub fn sound(body: &Settled) -> Skin {
    assert_eq!(body.dropped_volume(), 0.0, "{} dropped", body.dropped.len());
    invariants(&body.cells)
}

/// K1 to K5 on the cells of a body.
#[track_caller]
pub fn invariants(cells: &[Cell]) -> Skin {
    faults(cells).unwrap_or_else(|f| panic!("{f}"))
}

/// The same, with the first fault found as a value.
pub fn faults(cells: &[Cell]) -> Result<Skin, String> {
    if cells.is_empty() {
        return Err("a body without cells".into());
    }
    for (i, c) in cells.iter().enumerate() {
        check::k1(c).map_err(|f| format!("cell {i}: {f}"))?;
    }
    check::k2(cells).map_err(|f| f.to_string())?;
    check::k5(cells).map_err(|f| f.to_string())?;
    let s = skin(cells).map_err(|e| e.to_string())?;
    check::k3(&s).map_err(|f| f.to_string())?;
    check::k4(cells, &s).map_err(|f| f.to_string())?;
    Ok(s)
}

/// The stretches of the vertical line through `q` inside the cells, from their planes alone, joined where they meet. A line
/// in the face between two cells is in both; that cells do not overlap is K2's to say.
pub fn column(cells: &[Cell], q: V2) -> Vec<(f64, f64)> {
    let mut all: Vec<(f64, f64)> = cells
        .iter()
        .filter_map(|c| {
            let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
            for p in &c.planes {
                let room = p.d - p.n.x * q.x - p.n.y * q.y;
                if p.n.z.abs() < 1e-12 {
                    if room < 0.0 {
                        return None;
                    }
                } else if p.n.z > 0.0 {
                    hi = hi.min(room / p.n.z);
                } else {
                    lo = lo.max(room / p.n.z);
                }
            }
            (hi > lo).then_some((lo, hi))
        })
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (lo, hi) in all {
        match out.last_mut() {
            Some(last) if lo <= last.1 + 1e-6 => {
                last.1 = last.1.max(hi);
            }
            _ => out.push((lo, hi)),
        }
    }
    out
}

/// The one stretch of the vertical line through a plan point.
#[track_caller]
pub fn over(cells: &[Cell], x: f64, y: f64) -> (f64, f64) {
    let c = column(cells, v(x, y));
    assert_eq!(c.len(), 1, "over ({x}, {y}): {c:?}");
    c[0]
}

/// On vertical lines all over the plan and beyond it the cells fill exactly `[U, Tt]`, or nothing where there is no roof.
#[track_caller]
pub fn fills_the_layout(cells: &[Cell], parts: &[RoofPart], around: &[V2], n: usize) {
    let mut seen = 0;
    for q in samples(around, 1.0, n) {
        // Within the tolerance of the border of a piece there may be a roof and no cell.
        let border = parts
            .iter()
            .flat_map(|p| std::iter::once(&p.footprint).chain(p.beyond()))
            .any(|p| to_boundary(p, q) < 2.0 * T_IN);
        if border {
            continue;
        }
        let got = column(cells, q);
        match shell_at(parts, q) {
            None => assert!(got.is_empty(), "{got:?} over {q:?}, where no roof is"),
            Some((u, t)) => {
                assert_eq!(got.len(), 1, "over {q:?}: {got:?}, not {u} to {t}");
                within(got[0].0, u, 1e-6);
                within(got[0].1, t, 1e-6);
                seen += 1;
            }
        }
    }
    assert!(seen > n * n / 5, "{seen} samples");
}

/// The volume of `[U, Tt]` over the extended footprints: the trimmed planes integrated exactly.
pub fn volume_of(parts: &[RoofPart]) -> f64 {
    use orbit_core::kinds::roof::assembly::{trimmed_top, trimmed_under};
    let sum = |trims: Vec<orbit_core::kinds::roof::assembly::Trim>, top: bool| -> f64 {
        trims
            .iter()
            .flat_map(|t| {
                let s = parts[t.part].surfaces().slopes[t.slope];
                t.plan
                    .iter()
                    .map(move |p| integral(p, |q| if top { s.top(q) } else { s.under(q) }))
            })
            .sum()
    };
    sum(trimmed_top(parts), true) - sum(trimmed_under(parts), false)
}

pub fn total(cells: &[Cell]) -> f64 {
    cells.iter().map(Cell::volume).sum()
}

pub fn points_of(s: &Skin, p: &SkinPiece) -> Vec<V3> {
    p.ring
        .iter()
        .map(|i| s.verts[*i as usize].to_v3())
        .collect()
}

pub fn area_of(s: &Skin, p: &SkinPiece) -> f64 {
    let ring = points_of(s, p);
    let twice = pairs(&ring).fold(V3::ZERO, |sum, (a, b)| sum + a.cross(*b));
    twice.length() / 2.0
}

/// The upright skin pieces more than `T_IN` inside the outline, each as its lowest and highest elevation and its middle.
/// What is no higher than `TOL` is the rounding of two heights that are one.
pub fn upright_inside(s: &Skin, outline: &[V2]) -> Vec<(f64, f64, V3)> {
    upright(s, outline, |_| true)
}

/// The same, for roofs whose lines may run together anywhere. Two things are no fault of theirs:
///
/// - A strip narrower than `T_IN`: nothing can be told from its width (5.2).
/// - A slope of the layout that is less than `MIN_FEATURE` wide in plan. No cell can have it, so its neighbours meet
///   without it, and what it climbed becomes upright. Then every corner of the upright piece is as high as the surface of
///   the layout is somewhere within that distance in plan, or within that distance of it in space. The surface being
///   continuous, any other step has a corner that is neither, and is still found.
pub fn steps(s: &Skin, l: &RoofLayout) -> Vec<(f64, f64, V3)> {
    let near = |q: V2| {
        let ring = (0..48).map(move |k| {
            let (sin, cos) = (f64::from(k % 16) * std::f64::consts::FRAC_PI_8).sin_cos();
            q + v(cos, sin) * (f64::from(k / 16 + 1) / 3.0 * (MIN_FEATURE + 2.0 * T_VTX))
        });
        ring.chain([q])
            .filter_map(|q| Some((q, shell_at(&l.parts, q)?)))
    };
    let on = |q: &V3| {
        let is = |z: fn((f64, f64)) -> f64| {
            let all = || near(q.xy()).map(|(at, r)| at.with_z(z(r)));
            let (lo, hi) = all().fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p.z), h.max(p.z)));
            (lo - TOL..=hi + TOL).contains(&q.z) || all().any(|p| (p - *q).length() <= MIN_FEATURE)
        };
        is(|r| r.0) || is(|r| r.1)
    };
    upright(s, &l.outline.pts, |p| {
        let ring = points_of(s, p);
        let long = pairs(&ring)
            .map(|(a, b)| (*b - *a).length())
            .fold(0.0, f64::max);
        area_of(s, p) > T_IN * long && !ring.iter().all(on)
    })
}

fn upright(s: &Skin, outline: &[V2], which: impl Fn(&SkinPiece) -> bool) -> Vec<(f64, f64, V3)> {
    s.pieces
        .iter()
        .filter(|p| p.normal.z.abs() < 1e-9 && which(p))
        .filter_map(|p| {
            let ring = points_of(s, p);
            let mid = ring.iter().fold(V3::ZERO, |m, q| m + *q) / ring.len() as f64;
            let (lo, hi) = ring
                .iter()
                .fold((f64::MAX, f64::MIN), |(l, h), q| (l.min(q.z), h.max(q.z)));
            let inside = in_polygon(outline, mid.xy()) && to_boundary(outline, mid.xy()) > T_IN;
            (inside && hi - lo > TOL).then_some((lo, hi, mid))
        })
        .collect()
}

/// Everything a finished assembly's body has to satisfy.
#[track_caller]
pub fn body(l: &RoofLayout) -> Settled {
    let b = assembly_cells(&l.parts);
    sound(&b);
    fills_the_layout(&b.cells, &l.parts, &l.outline.pts, 40);
    let want = volume_of(&l.parts);
    within(total(&b.cells), want, 1e-5 * want);
    b
}

// ---- Blocks beside a roof, and claims on it ----

pub fn path(points: &[V2]) -> Path2 {
    Path2 {
        pts: points.to_vec(),
        closed: true,
        fixed: vec![false; points.len()],
        labels: vec![None; points.len()],
        holes: Vec::new(),
        ends: [None, None],
    }
}

/// The rectangle between two corners.
pub fn block(x0: f64, y0: f64, x1: f64, y1: f64) -> Path2 {
    path(&[v(x0, y0), v(x1, y0), v(x1, y1), v(x0, y1)])
}

pub fn prism(plan: &Path2, z0: f64, z1: f64) -> Solid {
    Solid::prism(plan, z0, z1).unwrap()
}

/// A wall capped by a roof: sound, touching the underside all over its top, nothing left with its own top.
#[track_caller]
pub fn capped(plan: &Path2, base: f64, top: f64, parts: &[RoofPart]) -> Capped {
    let c = cap_prism(plan, base, top, parts).unwrap();
    sound(&c.shell);
    if c.beyond == 0.0 {
        for q in samples(&plan.pts, 0.0, 12) {
            if in_polygon(&plan.pts, q) && to_boundary(&plan.pts, q) > 1e-4 {
                let (lo, hi) = over(&c.shell.cells, q.x, q.y);
                within(lo, base, 1e-6);
                within(
                    hi,
                    shell_at(parts, q).expect("a roof over the wall").0,
                    1e-6,
                );
            }
        }
    }
    c
}

/// A body after claims were cut from it, with K6 on what was kept, removed and dropped.
#[track_caller]
pub fn cut(shell: &[Cell], claims: &[ConvexRegion]) -> (Settled, Vec<Cell>) {
    let (kept, removed) = yielded(shell, claims);
    let kept = settle(kept.cells);
    let mut children = kept.cells.clone();
    children.extend(removed.cells.iter().cloned());
    children.extend(kept.dropped.iter().cloned());
    check::k6(shell, &children).unwrap_or_else(|f| panic!("{f}"));
    if !kept.cells.is_empty() {
        invariants(&kept.cells);
    }
    (kept, removed.cells)
}

/// The areas over which the cells of one body touch another's, one per plane of the first.
pub fn touching(a: &[Cell], b: &[Cell]) -> Vec<(V3, f64)> {
    let mut out: Vec<(V3, f64)> = Vec::new();
    for x in a {
        for c in b.iter().filter_map(|y| contact(x, y)) {
            match out
                .iter_mut()
                .find(|(n, _)| (*n - c.plane.n).length() < 1e-6)
            {
                Some((_, area)) => *area += c.area,
                None => out.push((c.plane.n, c.area)),
            }
        }
    }
    out
}

/// The number of vertices of the face of a cell that looks along `n`.
#[track_caller]
pub fn corners(c: &Cell, n: V3) -> usize {
    let (f, _) = c
        .sides()
        .find(|(_, p)| (p.n - n).length() < 1e-9)
        .expect("a face that looks that way");
    c.ring(f).count()
}

/// The planes of a cell that face up.
pub fn tops(c: &Cell) -> Vec<V3> {
    c.sides().map(|(_, p)| p.n).filter(|n| n.z > 1e-6).collect()
}
