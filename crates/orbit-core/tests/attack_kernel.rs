//! Adversarial tests of the geometry kernel (section 5 of docs/ARCHITECTURE.md), written by a reviewer who did not write
//! the kernel. Every expected value is worked out by hand or from first principles in the local frame of the test, never
//! by asking the code under test.
#![allow(clippy::all)]
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use orbit_core::kernel::tol::*;
use orbit_core::kernel::{
    check, contact, separate, settle, skin, Cell, ConvexRegion, EdgeClass, Loop2, PathError,
    Region2, Separation, Skin, Solid,
};
use orbit_core::num::{Frame, P3i, Plane, V2, V3};
use orbit_core::value::{Path2, ShapeExpr};

// ---------------------------------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------------------------------

/// splitmix64: the same cases on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Rz(yaw) · Rx(pitch) · Ry(roll), at `origin`.
fn rot(origin: V3, yaw: f64, pitch: f64, roll: f64) -> Frame {
    let (cy, sy) = (yaw.cos(), yaw.sin());
    let (cp, sp) = (pitch.cos(), pitch.sin());
    let (cr, sr) = (roll.cos(), roll.sin());
    let rz = |v: V3| V3::new(cy * v.x - sy * v.y, sy * v.x + cy * v.y, v.z);
    let rx = |v: V3| V3::new(v.x, cp * v.y - sp * v.z, sp * v.y + cp * v.z);
    let ry = |v: V3| V3::new(cr * v.x + sr * v.z, v.y, -sr * v.x + cr * v.z);
    let m = |v: V3| rz(rx(ry(v)));
    Frame {
        origin,
        x: m(V3::X),
        y: m(V3::Y),
        z: m(V3::Z),
    }
}

fn oblique() -> Frame {
    rot(
        V3::new(-812.3, 433.7, 61.9),
        2f64.sqrt(),
        0.3 * 3f64.sqrt(),
        1.0 / std::f64::consts::PI,
    )
}

fn frames() -> Vec<(&'static str, Frame)> {
    let o = oblique();
    vec![
        ("world", Frame::WORLD),
        (
            "off the lattice",
            Frame {
                origin: V3::new(0.1, 0.2, 0.3),
                ..Frame::WORLD
            },
        ),
        ("30 degrees", rot(V3::new(3.7, -2.1, 0.45), 30f64.to_radians(), 0.0, 0.0)),
        ("oblique", o),
        ("mirrored", Frame { x: -o.x, ..o }),
        ("17 degrees far out", rot(V3::new(7000.3, -6500.7, 100.1), 17f64.to_radians(), 0.0, 0.0)),
    ]
}

fn random_frame(rng: &mut Rng) -> Frame {
    let origin = V3::new(rng.range(-50.0, 50.0), rng.range(-50.0, 50.0), rng.range(-5.0, 5.0));
    match rng.below(4) {
        0 => Frame { origin, ..Frame::WORLD },
        1 => rot(origin, rng.range(-3.0, 3.0), 0.0, 0.0),
        _ => rot(origin, rng.range(-3.0, 3.0), rng.range(-1.5, 1.5), rng.range(-1.5, 1.5)),
    }
}

fn closed(pts: &[(f64, f64)]) -> Path2 {
    Path2 {
        pts: pts.iter().map(|&(x, y)| V2::new(x, y)).collect(),
        closed: true,
        ..Path2::default()
    }
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Path2 {
    closed(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
}

/// The box from `lo` to `hi` of a frame, as a solid of one cell.
fn block(f: &Frame, lo: [f64; 3], hi: [f64; 3]) -> Solid {
    Solid::prism_in(f, &rect(lo[0], lo[1], hi[0], hi[1]), lo[2], hi[2], None).expect("a box is a prism")
}

fn bx(f: &Frame, lo: [f64; 3], hi: [f64; 3]) -> Cell {
    let mut s = block(f, lo, hi);
    assert_eq!(s.cells.len(), 1, "a box is one cell");
    s.cells.remove(0)
}

/// The plane `n·x = d` of a frame's own coordinates, in the world.
fn plane_in(f: &Frame, n: [f64; 3], d: f64) -> Plane {
    let v = V3::new(n[0], n[1], n[2]);
    let l = v.length();
    let (n, d) = (v / l, d / l);
    let world_n = f.vector(n);
    Plane { n: world_n, d: world_n.dot(f.point(n * d)) }
}

fn box_region(f: &Frame, lo: [f64; 3], hi: [f64; 3]) -> ConvexRegion {
    ConvexRegion {
        planes: vec![
            plane_in(f, [-1.0, 0.0, 0.0], -lo[0]),
            plane_in(f, [1.0, 0.0, 0.0], hi[0]),
            plane_in(f, [0.0, -1.0, 0.0], -lo[1]),
            plane_in(f, [0.0, 1.0, 0.0], hi[1]),
            plane_in(f, [0.0, 0.0, -1.0], -lo[2]),
            plane_in(f, [0.0, 0.0, 1.0], hi[2]),
        ],
    }
}

fn loop_area(l: &Loop2) -> f64 {
    let n = l.pts.len();
    (0..n).map(|i| l.pts[i].cross(l.pts[(i + 1) % n])).sum::<f64>() / 2.0
}

fn loops_area(l: &[Loop2]) -> f64 {
    l.iter().map(loop_area).sum()
}

fn skin_point(s: &Skin, v: u32) -> V3 {
    s.verts[v as usize].to_v3()
}

/// The area of all pieces of a skin, each measured about its own normal.
fn skin_area(s: &Skin) -> f64 {
    s.pieces
        .iter()
        .map(|p| {
            let o = skin_point(s, p.ring[0]);
            let mut sum = V3::ZERO;
            for i in 0..p.ring.len() {
                let a = skin_point(s, p.ring[i]) - o;
                let b = skin_point(s, p.ring[(i + 1) % p.ring.len()]) - o;
                sum += a.cross(b);
            }
            sum.dot(p.normal) / 2.0
        })
        .sum()
}

/// The length of all drawn edges.
fn drawn_length(s: &Skin) -> f64 {
    s.edges
        .iter()
        .map(|e| (skin_point(s, e.a) - skin_point(s, e.b)).length())
        .sum()
}

/// K3 by my own count: every directed edge is matched by its reverse as often.
fn closed_skin(s: &Skin) -> Result<(), String> {
    let mut net: BTreeMap<(u32, u32), i64> = BTreeMap::new();
    for p in &s.pieces {
        if p.ring.len() < 3 {
            return Err(format!("a piece of {} vertices", p.ring.len()));
        }
        for i in 0..p.ring.len() {
            let (a, b) = (p.ring[i], p.ring[(i + 1) % p.ring.len()]);
            if a == b {
                return Err("an edge from a vertex to itself".into());
            }
            *net.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    match net.iter().find(|(_, n)| **n != 0) {
        Some((e, n)) => Err(format!("edge {e:?} is unbalanced by {n}")),
        None => Ok(()),
    }
}

fn volume_of(cells: &[Cell]) -> f64 {
    cells.iter().map(Cell::volume).sum()
}

fn sound_cells(cells: &[Cell], what: &str) {
    for (i, c) in cells.iter().enumerate() {
        if let Err(e) = check::k1(c) {
            panic!("{what}: cell {i}: {e}");
        }
    }
    if let Err(e) = check::k2(cells) {
        panic!("{what}: {e}");
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.3 separate / 5.2 rule 4: "a 0.5 mm gap between two blocks is a gap, and a 0.5 mm overlap is a collision"
// ---------------------------------------------------------------------------------------------------------------------

/// What the certificate of a separation says must hold, checked with arithmetic of my own.
fn check_separation(a: &Cell, b: &Cell, s: &Separation) -> Result<(), String> {
    match s {
        Separation::Apart(p) => {
            if (p.n.length() - 1.0).abs() > 1e-9 {
                return Err("the separating plane has no unit normal".into());
            }
            let a_max = a.verts.iter().map(|v| p.n.dot(v.to_v3())).fold(f64::MIN, f64::max);
            let b_min = b.verts.iter().map(|v| p.n.dot(v.to_v3())).fold(f64::MAX, f64::min);
            if a_max - b_min > TOL {
                return Err(format!("apart, but they overlap by {} RES along the plane", (a_max - b_min) / RES));
            }
            Ok(())
        }
        Separation::Overlap { centre, radius } => {
            if *radius < T_SEP / 2.0 {
                return Err(format!("a witness ball of {} RES", radius / RES));
            }
            for p in a.planes.iter().chain(&b.planes) {
                if p.n.dot(*centre) + radius > p.d + 1e-12 {
                    return Err("the witness ball leaves a cell".into());
                }
            }
            Ok(())
        }
        Separation::Undecided => Ok(()),
    }
}

#[test]
fn attack_separate_boxes_of_known_overlap() {
    let mut rng = Rng(11);
    let depths = [
        -0.01,
        -0.0005,
        -100.0 * RES,
        -1.0 * RES,
        0.0,
        10.0 * RES,
        30.0 * RES,
        TOL - 6.0 * RES,
        T_SEP + 6.0 * RES,
        0.0005,
        0.001,
        0.01,
    ];
    let mut bad: Vec<String> = Vec::new();
    for case in 0..1500 {
        let f = random_frame(&mut rng);
        let size_a = [rng.range(0.05, 3.0), rng.range(0.05, 3.0), rng.range(0.05, 3.0)];
        let size_b = [rng.range(0.05, 3.0), rng.range(0.05, 3.0), rng.range(0.05, 3.0)];
        let special = rng.below(3);
        let mut lo_b = [0.0; 3];
        let mut least = f64::MAX;
        for i in 0..3 {
            let most = size_a[i].min(size_b[i]);
            let ov = if i == special || rng.below(4) == 0 {
                depths[rng.below(depths.len())]
            } else {
                rng.range(0.02, most)
            };
            // B beyond the far end of A, or before its near end.
            lo_b[i] = if rng.below(2) == 0 { size_a[i] - ov } else { ov - size_b[i] };
            let hi_b = lo_b[i] + size_b[i];
            let shared = size_a[i].min(hi_b) - lo_b[i].max(0.0);
            least = least.min(shared);
        }
        let hi_b = [lo_b[0] + size_b[0], lo_b[1] + size_b[1], lo_b[2] + size_b[2]];
        let (a, b) = (bx(&f, [0.0; 3], size_a), bx(&f, lo_b, hi_b));
        for (x, y, which) in [(&a, &b, "a,b"), (&b, &a, "b,a")] {
            let s = separate(x, y);
            if let Err(e) = check_separation(x, y, &s) {
                bad.push(format!("case {case} ({which}): {e}"));
            }
            // The snapping of the vertices moves each face by less than a step.
            if least <= TOL - 4.0 * RES && !matches!(s, Separation::Apart(_)) {
                bad.push(format!("case {case} ({which}): {} RES of overlap is contact, got {s:?}", least / RES));
            }
            if least >= T_SEP + 4.0 * RES && !matches!(s, Separation::Overlap { .. }) {
                bad.push(format!("case {case} ({which}): {} RES of overlap is a collision, got {s:?}", least / RES));
            }
        }
    }
    assert!(bad.is_empty(), "{} failures, the first: {:#?}", bad.len(), &bad[..bad.len().min(5)]);
}

/// 5.2 rule 4: "a 0.5 mm overlap is a collision". A cube standing on its corner, and one lying on an edge, pushed 0.5 mm
/// into the top of a block. The largest ball in the dipped corner has radius h·√3/(3+√3) = 0.366 h = 0.183 mm, and in the
/// dipped edge h·(√2−1) = 0.207 mm; both are above T_SEP/2 = 0.122 mm.
#[test]
fn attack_half_a_millimetre_of_a_corner_or_an_edge_is_a_collision() {
    let h = 0.0005;
    for (name, f) in frames() {
        let a = bx(&f, [0.0; 3], [1.0, 1.0, 1.0]);
        // A frame whose three axes all rise at the same angle: its unit cube stands on the corner at its origin.
        let (r2, r3, r6) = (2f64.sqrt(), 3f64.sqrt(), 6f64.sqrt());
        let on_corner = |depth: f64| Frame {
            origin: f.point(V3::new(0.5, 0.5, 1.0 - depth)),
            x: f.vector(V3::new(r2 / r3, 0.0, 1.0 / r3)),
            y: f.vector(V3::new(-1.0 / r6, 1.0 / r2, 1.0 / r3)),
            z: f.vector(V3::new(-1.0 / r6, -1.0 / r2, 1.0 / r3)),
        };
        let on_edge = |depth: f64| Frame {
            origin: f.point(V3::new(0.1, 0.5, 1.0 - depth)),
            x: f.vector(V3::X),
            y: f.vector(V3::new(0.0, 1.0 / r2, 1.0 / r2)),
            z: f.vector(V3::new(0.0, -1.0 / r2, 1.0 / r2)),
        };
        for (what, g) in [("corner", on_corner(h)), ("edge", on_edge(h))] {
            let b = bx(&g, [0.0; 3], [0.8, 0.8, 0.8]);
            for (x, y) in [(&a, &b), (&b, &a)] {
                let s = separate(x, y);
                assert_eq!(check_separation(x, y, &s), Ok(()), "{name} {what}");
                assert!(
                    matches!(s, Separation::Overlap { .. }),
                    "{name}: a {what} 0.5 mm deep in a block is a collision, got {s:?}"
                );
            }
        }
        // And the same resting on the block, or 0.5 mm above it, is apart.
        for depth in [0.0, -h, 20.0 * RES] {
            for (what, g) in [("corner", on_corner(depth)), ("edge", on_edge(depth))] {
                let b = bx(&g, [0.0; 3], [0.8, 0.8, 0.8]);
                let s = separate(&a, &b);
                assert_eq!(check_separation(&a, &b, &s), Ok(()), "{name} {what}");
                assert!(matches!(s, Separation::Apart(_)), "{name}: a {what} at depth {depth}: {s:?}");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.3 contact
// ---------------------------------------------------------------------------------------------------------------------

#[test]
fn attack_contact_of_boxes_by_hand() {
    let mut rng = Rng(5);
    let mut bad: Vec<String> = Vec::new();
    for case in 0..600 {
        let f = random_frame(&mut rng);
        let a_size = [rng.range(0.1, 3.0), rng.range(0.1, 3.0), rng.range(0.1, 3.0)];
        // B stands on A, shifted in plan; the shared rectangle is known.
        let lo = [rng.range(-1.0, a_size[0] - 0.05), rng.range(-1.0, a_size[1] - 0.05)];
        let size = [rng.range(0.06, 3.0), rng.range(0.06, 3.0), rng.range(0.1, 2.0)];
        let gap = [0.0, 0.0, 20.0 * RES, -20.0 * RES, 50.0 * RES, 80.0 * RES, 0.001][rng.below(7)];
        let b_lo = [lo[0], lo[1], a_size[2] + gap];
        let b_hi = [lo[0] + size[0], lo[1] + size[1], a_size[2] + gap + size[2]];
        let shared = [
            a_size[0].min(b_hi[0]) - lo[0].max(0.0),
            a_size[1].min(b_hi[1]) - lo[1].max(0.0),
        ];
        if shared[0] < 0.01 || shared[1] < 0.01 {
            continue;
        }
        let (a, b) = (bx(&f, [0.0; 3], a_size), bx(&f, b_lo, b_hi));
        let expected = shared[0] * shared[1];
        let up = f.vector(V3::Z);
        for (x, y, n, which) in [(&a, &b, up, "a,b"), (&b, &a, -up, "b,a")] {
            let c = contact(x, y);
            if gap.abs() <= TOL - 4.0 * RES {
                let Some(c) = c else {
                    bad.push(format!("case {case} ({which}): no contact at a gap of {} RES", gap / RES));
                    continue;
                };
                let room = 2.0 * (shared[0] + shared[1]) * 4.0 * RES + 1e-9;
                if (c.area - expected).abs() > room {
                    bad.push(format!("case {case} ({which}): area {} for {expected}", c.area));
                }
                if (c.plane.n - n).length() > 1e-6 {
                    bad.push(format!("case {case} ({which}): the normal does not point from the first into the second"));
                }
                // Counter-clockwise about the plane's normal, with the area it states.
                let ring: Vec<V3> = c.ring.iter().map(|v| v.to_v3()).collect();
                let mut sum = V3::ZERO;
                for i in 0..ring.len() {
                    sum += (ring[i] - ring[0]).cross(ring[(i + 1) % ring.len()] - ring[0]);
                }
                if (sum.dot(c.plane.n) / 2.0 - c.area).abs() > 1e-9 {
                    bad.push(format!("case {case} ({which}): the ring does not have the stated area"));
                }
                for v in &ring {
                    let local = f.local_point(*v);
                    if (local.z - a_size[2]).abs() > TOL
                        || local.x < lo[0].max(0.0) - T_IN
                        || local.x > a_size[0].min(b_hi[0]) + T_IN
                        || local.y < lo[1].max(0.0) - T_IN
                        || local.y > a_size[1].min(b_hi[1]) + T_IN
                    {
                        bad.push(format!("case {case} ({which}): a vertex of the contact is outside the shared rectangle"));
                    }
                }
            } else if gap.abs() >= TOL + 4.0 * RES && c.is_some() {
                bad.push(format!("case {case} ({which}): contact across {} RES", gap / RES));
            }
        }
    }
    assert!(bad.is_empty(), "{} failures, the first: {:#?}", bad.len(), &bad[..bad.len().min(5)]);
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.4 skin, 5.3 Skin::cut, on bodies of boxes of many sizes: T-junctions everywhere
// ---------------------------------------------------------------------------------------------------------------------

type Ext = ([f64; 3], [f64; 3]);

fn kd(rng: &mut Rng, lo: [i64; 3], hi: [i64; 3], depth: u32, out: &mut Vec<Ext>) {
    // In whole centimetres, so that faces of different branches lie in one plane and equal numbers are equal bit for bit.
    let m = |v: [i64; 3]| [v[0] as f64 / 100.0, v[1] as f64 / 100.0, v[2] as f64 / 100.0];
    let axis = rng.below(3);
    let room = hi[axis] - lo[axis];
    if depth == 0 || room < 20 || rng.below(6) == 0 {
        out.push((m(lo), m(hi)));
        return;
    }
    let at = lo[axis] + 5 + rng.below((room - 9) as usize) as i64;
    let (mut mid_hi, mut mid_lo) = (hi, lo);
    mid_hi[axis] = at;
    mid_lo[axis] = at;
    kd(rng, lo, mid_hi, depth - 1, out);
    kd(rng, mid_lo, hi, depth - 1, out);
}

/// The area two boxes share on a face: they touch on an axis and overlap on the other two.
fn shared_face(a: &Ext, b: &Ext) -> f64 {
    for axis in 0..3 {
        if a.1[axis] == b.0[axis] || b.1[axis] == a.0[axis] {
            let mut area = 1.0;
            for other in (0..3).filter(|o| *o != axis) {
                area *= (a.1[other].min(b.1[other]) - a.0[other].max(b.0[other])).max(0.0);
            }
            return area;
        }
    }
    0.0
}

fn box_area(e: &Ext) -> f64 {
    let d = [e.1[0] - e.0[0], e.1[1] - e.0[1], e.1[2] - e.0[2]];
    2.0 * (d[0] * d[1] + d[1] * d[2] + d[2] * d[0])
}

fn box_volume(e: &Ext) -> f64 {
    (e.1[0] - e.0[0]) * (e.1[1] - e.0[1]) * (e.1[2] - e.0[2])
}

fn skin_cases() -> usize {
    std::env::var("ATTACK_CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(250)
}

#[test]
fn attack_skin_of_boxes_of_many_sizes() {
    let mut rng = Rng(2024);
    let mut bad: Vec<String> = Vec::new();
    for case in 0..skin_cases() {
        let f = random_frame(&mut rng);
        let mut leaves = Vec::new();
        kd(&mut rng, [0; 3], [200, 160, 120], 4, &mut leaves);
        let whole = case % 5 == 0;
        let kept: Vec<Ext> = leaves
            .into_iter()
            .filter(|_| whole || rng.below(4) != 0)
            .collect();
        if kept.is_empty() {
            continue;
        }
        let cells: Vec<Cell> = kept.iter().map(|(lo, hi)| bx(&f, *lo, *hi)).collect();
        let s = match skin(&cells) {
            Ok(s) => s,
            Err(e) => {
                bad.push(format!("case {case}: no skin: {e}"));
                continue;
            }
        };
        if let Err(e) = closed_skin(&s) {
            bad.push(format!("case {case}: K3: {e}"));
        }
        if let Err(e) = check::k4(&cells, &s) {
            bad.push(format!("case {case}: K4: {e}"));
        }
        let volume: f64 = kept.iter().map(box_volume).sum();
        if (s.volume() - volume).abs() > 1e-4 {
            bad.push(format!("case {case}: the skin holds {} m³ of {volume}", s.volume()));
        }
        let mut area: f64 = kept.iter().map(box_area).sum();
        for (i, a) in kept.iter().enumerate() {
            for b in &kept[i + 1..] {
                area -= 2.0 * shared_face(a, b);
            }
        }
        if (skin_area(&s) - area).abs() > 5e-4 {
            bad.push(format!("case {case}: the skin has {} m² and the body {area}", skin_area(&s)));
        }
        if whole {
            // One box, whatever it was cut into: six faces and twelve edges, and no line across a face.
            let edges = 4.0 * (2.0 + 1.6 + 1.2);
            if s.faces().len() != 6 {
                bad.push(format!("case {case}: a box in {} cells has {} faces", cells.len(), s.faces().len()));
            }
            if (drawn_length(&s) - edges).abs() > 1e-3 {
                bad.push(format!("case {case}: a box in {} cells has {} m of drawn edges for {edges}", cells.len(), drawn_length(&s)));
            }
            if s.edges.iter().any(|e| e.class != EdgeClass::Crease) {
                bad.push(format!("case {case}: a smooth edge on a box"));
            }
        }
        // Cuts at heights that are faces of cells and at heights that are not.
        let mut heights: Vec<f64> = kept.iter().flat_map(|(lo, hi)| [lo[2], hi[2]]).collect();
        heights.extend([0.333, 0.777, 1.111]);
        heights.sort_by(f64::total_cmp);
        heights.dedup();
        for h in heights {
            // Half-open: a cell shows when it extends above the plane.
            let expected: f64 = kept
                .iter()
                .filter(|(lo, hi)| lo[2] <= h && h < hi[2])
                .map(|(lo, hi)| (hi[0] - lo[0]) * (hi[1] - lo[1]))
                .sum();
            let loops = s.cut(&plane_in(&f, [0.0, 0.0, 1.0], h));
            let got = loops_area(&loops);
            if (got - expected).abs() > 2e-4 {
                bad.push(format!("case {case}: the cut at {h} encloses {got} m² and the body has {expected}"));
            }
        }
        // Cuts by upright planes on the faces of cells and between them: what extends beyond the plane shows.
        let mut across: Vec<f64> = kept.iter().flat_map(|(lo, hi)| [lo[0], hi[0]]).collect();
        across.extend([0.123, 1.017]);
        across.sort_by(f64::total_cmp);
        across.dedup();
        for x in across {
            let expected: f64 = kept
                .iter()
                .filter(|(lo, hi)| lo[0] <= x && x < hi[0])
                .map(|(lo, hi)| (hi[1] - lo[1]) * (hi[2] - lo[2]))
                .sum();
            let p = plane_in(&f, [1.0, 0.0, 0.0], x);
            let got = loops_area(&s.cut(&p));
            if (got - expected).abs() > 2e-4 {
                bad.push(format!("case {case}: the cut at x = {x} encloses {got} m² and the body has {expected}"));
            }
            let by_cells = Solid { cells: cells.clone() }.section(&p).area();
            if (by_cells - expected).abs() > 2e-4 {
                bad.push(format!("case {case}: the section at x = {x} has {by_cells} m² and the body has {expected}"));
            }
        }
        // And by planes at odd angles, where the area is the sum of what the plane cuts from each box.
        for _ in 0..3 {
            let n = [rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)];
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if l < 0.3 {
                continue;
            }
            let n = [n[0] / l, n[1] / l, n[2] / l];
            let d = n[0] * rng.range(0.2, 1.8) + n[1] * rng.range(0.2, 1.4) + n[2] * rng.range(0.2, 1.0);
            let expected: f64 = kept.iter().map(|e| box_section(e, n, d)).sum();
            let p = plane_in(&f, n, d);
            let got = loops_area(&s.cut(&p));
            if (got - expected).abs() > 3e-4 {
                bad.push(format!("case {case}: the cut by {n:?} at {d} encloses {got} m² and the body has {expected}"));
            }
            let by_cells = Solid { cells: cells.clone() }.section(&p).area();
            if (by_cells - expected).abs() > 3e-4 {
                bad.push(format!("case {case}: the section by {n:?} at {d} has {by_cells} m² and the body has {expected}"));
            }
        }
        if bad.len() > 30 {
            break;
        }
    }
    assert!(bad.is_empty(), "{} failures, the first: {:#?}", bad.len(), &bad[..bad.len().min(8)]);
}

/// The area of the polygon in which the plane `n·x = d` (unit `n`) cuts a box: the crossings of its twelve edges, put in
/// order round their middle.
fn box_section(e: &Ext, n: [f64; 3], d: f64) -> f64 {
    let corner = |i: usize| {
        V3::new(
            if i & 1 == 0 { e.0[0] } else { e.1[0] },
            if i & 2 == 0 { e.0[1] } else { e.1[1] },
            if i & 4 == 0 { e.0[2] } else { e.1[2] },
        )
    };
    let nv = V3::new(n[0], n[1], n[2]);
    let mut pts: Vec<V3> = Vec::new();
    for i in 0..8 {
        for bit in [1, 2, 4] {
            if i & bit == 0 {
                let (a, b) = (corner(i), corner(i | bit));
                let (sa, sb) = (nv.dot(a) - d, nv.dot(b) - d);
                if (sa < 0.0) != (sb < 0.0) {
                    pts.push(a + (b - a) * (sa / (sa - sb)));
                }
            }
        }
    }
    if pts.len() < 3 {
        return 0.0;
    }
    let mid = pts.iter().fold(V3::ZERO, |s, p| s + *p) / pts.len() as f64;
    let u = (pts[0] - mid) / (pts[0] - mid).length();
    let v = nv.cross(u);
    pts.sort_by(|a, b| {
        let (pa, pb) = (*a - mid, *b - mid);
        pa.dot(v).atan2(pa.dot(u)).total_cmp(&pb.dot(v).atan2(pb.dot(u)))
    });
    let mut sum = V3::ZERO;
    for i in 0..pts.len() {
        sum += (pts[i] - mid).cross(pts[(i + 1) % pts.len()] - mid);
    }
    sum.length() / 2.0
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.2 rule 2: "every cell that makes a vertex from the same three planes gets the same lattice point, in whatever order
// its operations ran"
// ---------------------------------------------------------------------------------------------------------------------

#[test]
fn attack_from_planes_does_not_depend_on_the_order_of_the_planes() {
    let mut rng = Rng(77);
    let mut differing = 0;
    let mut first = String::new();
    let cases = 300;
    for case in 0..cases {
        let centre = V3::new(rng.range(-100.0, 100.0), rng.range(-100.0, 100.0), rng.range(-10.0, 10.0));
        let mut planes: Vec<Plane> = Vec::new();
        // The six sides of a box turned at random, then oblique cuts across its corners.
        let f = rot(centre, rng.range(-3.0, 3.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0));
        planes.extend(box_region(&f, [-1.0; 3], [1.0; 3]).planes);
        for _ in 0..rng.below(7) {
            let n = V3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0));
            if n.length() < 0.2 {
                continue;
            }
            let n = n / n.length();
            planes.push(Plane { n, d: n.dot(centre) + rng.range(0.7, 1.6) });
        }
        let Some(one) = Cell::from_planes(&planes) else {
            panic!("case {case}: a box with its corners cut is a cell");
        };
        let mut shuffled = planes.clone();
        for i in (1..shuffled.len()).rev() {
            shuffled.swap(i, rng.below(i + 1));
        }
        let Some(two) = Cell::from_planes(&shuffled) else {
            panic!("case {case}: the same planes in another order are a cell");
        };
        let (va, vb): (BTreeSet<P3i>, BTreeSet<P3i>) =
            (one.verts.iter().copied().collect(), two.verts.iter().copied().collect());
        if va != vb {
            differing += 1;
            if first.is_empty() {
                let only_a: Vec<_> = va.difference(&vb).collect();
                let only_b: Vec<_> = vb.difference(&va).collect();
                first = format!("case {case}: {only_a:?} against {only_b:?}");
            }
        }
        assert!((one.volume() - two.volume()).abs() <= one.surface_area() * T_ON, "case {case}");
    }
    assert_eq!(differing, 0, "{differing} of {cases} cells have other vertices when their planes come in another order; {first}");
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.3 "Every operation is total: it returns a valid result or a typed error, never panics, and preserves the invariants"
// ---------------------------------------------------------------------------------------------------------------------

/// Runs `f` and tells whether it panicked (a debug assertion of an invariant counts: it is the invariant that failed).
fn panics<T>(f: impl FnOnce() -> T + std::panic::UnwindSafe) -> Result<T, String> {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let r = std::panic::catch_unwind(f);
    std::panic::set_hook(hook);
    r.map_err(|e| {
        e.downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_else(|| "a panic".into())
    })
}

fn polygon_area(pts: &[(f64, f64)]) -> f64 {
    let n = pts.len();
    (0..n)
        .map(|i| pts[i].0 * pts[(i + 1) % n].1 - pts[(i + 1) % n].0 * pts[i].1)
        .sum::<f64>()
        / 2.0
}

/// A square plate with a square hole whose side is a few lattice steps to a millimetre from the plate's edge: the path is
/// simple, the hole is inside the contour, and no edge is short, so 5.3 gives a solid (whose thin part `prism` may flag).
#[test]
fn attack_prism_with_a_hole_close_to_the_contour() {
    let mut bad: Vec<String> = Vec::new();
    for (name, f) in frames() {
        for gap in [4.0 * RES, 5.0 * RES, 8.0 * RES, 17.0 * RES, 33.0 * RES, 100.0 * RES, 500.0 * RES, 0.002] {
            let mut p = rect(0.0, 0.0, 4.0, 3.0);
            // Clockwise, as a hole is written.
            p.holes = vec![vec![
                V2::new(gap, 1.0),
                V2::new(gap, 2.0),
                V2::new(1.0, 2.0),
                V2::new(1.0, 1.0),
            ]];
            let expected = (12.0 - (1.0 - gap)) * 0.5;
            let f2 = f;
            let p2 = p.clone();
            match panics(move || Solid::prism_in(&f2, &p2, 0.0, 0.5, None)) {
                Err(e) => bad.push(format!("{name}, gap {} RES: panic: {}", gap / RES, e.lines().next().unwrap_or(""))),
                Ok(Err(e)) => bad.push(format!("{name}, gap {} RES: refused: {e}", gap / RES)),
                Ok(Ok(s)) => {
                    for (i, c) in s.cells.iter().enumerate() {
                        if let Err(e) = check::k1(c) {
                            bad.push(format!("{name}, gap {} RES: cell {i}: {e}", gap / RES));
                        }
                    }
                    if let Err(e) = check::k2(&s.cells) {
                        bad.push(format!("{name}, gap {} RES: {e}", gap / RES));
                    }
                    if (s.volume() - expected).abs() > 1e-4 {
                        bad.push(format!("{name}, gap {} RES: {} m³ for {expected}", gap / RES, s.volume()));
                    }
                    // And the whole way to a body: settle, skin.
                    let cells = s.cells.clone();
                    match panics(move || {
                        let settled = settle(cells);
                        let sk = skin(&settled.cells);
                        (settled, sk)
                    }) {
                        Err(e) => bad.push(format!("{name}, gap {} RES: settle or skin panics: {}", gap / RES, e.lines().next().unwrap_or(""))),
                        Ok((settled, sk)) => {
                            let all = volume_of(&settled.cells) + volume_of(&settled.dropped);
                            if (all - expected).abs() > 1e-4 {
                                bad.push(format!("{name}, gap {} RES: settled to {all} m³ of {expected}", gap / RES));
                            }
                            if let Err(e) = check::k5(&settled.cells) {
                                bad.push(format!("{name}, gap {} RES: after settle: {e}", gap / RES));
                            }
                            match sk {
                                Err(e) => bad.push(format!("{name}, gap {} RES: no skin: {e}", gap / RES)),
                                Ok(sk) => {
                                    if let Err(e) = closed_skin(&sk) {
                                        bad.push(format!("{name}, gap {} RES: K3: {e}", gap / RES));
                                    }
                                    if let Err(e) = check::k4(&settled.cells, &sk) {
                                        bad.push(format!("{name}, gap {} RES: K4: {e}", gap / RES));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} failures: {:#?}", bad.len(), &bad[..bad.len().min(12)]);
}

/// Simple polygons that are awkward to cut into convex pieces: combs, stairs, spirals and stars with points on straight
/// sides that a label keeps. The volume of the prism is the polygon's area times its height.
#[test]
fn attack_prism_of_awkward_polygons() {
    let mut shapes: Vec<(String, Vec<(f64, f64)>, Vec<usize>)> = Vec::new();
    // A comb with teeth of 1 mm and gaps of 1 mm, 2 mm, 5 mm.
    for (tooth, gap) in [(0.001, 0.001), (0.002, 0.005), (0.05, 0.001), (0.3, 0.2)] {
        let mut pts = vec![(0.0, 0.0)];
        let mut x = 0.0;
        for _ in 0..12 {
            pts.push((x, 1.0));
            pts.push((x + tooth, 1.0));
            pts.push((x + tooth, 0.5));
            x += tooth + gap;
            pts.push((x, 0.5));
        }
        pts.push((x, 1.0));
        pts.push((x + tooth, 1.0));
        pts.push((x + tooth, 0.0));
        shapes.push((format!("comb {tooth} {gap}"), pts, vec![]));
    }
    // Stairs: every tread and riser a labelled-free corner, many collinear points on the back.
    let mut stairs = vec![(0.0, 0.0)];
    for i in 0..20 {
        stairs.push(((i + 1) as f64 * 0.25, i as f64 * 0.17));
        stairs.push(((i + 1) as f64 * 0.25, (i + 1) as f64 * 0.17));
    }
    stairs.push((0.0, 20.0 * 0.17));
    let labelled: Vec<usize> = vec![];
    shapes.push(("stairs".into(), stairs.clone(), labelled));
    // The same with points along the straight back that labels keep.
    let mut back = stairs.clone();
    for k in 1..8 {
        back.push((0.0, 20.0 * 0.17 * (1.0 - k as f64 / 8.0)));
    }
    let n = back.len();
    shapes.push(("stairs with a labelled back".into(), back, (n - 8..n).collect()));
    // A spiral corridor.
    let mut out = Vec::new();
    let mut inn = Vec::new();
    for i in 0..40 {
        let a = i as f64 * 0.45;
        let r = 1.0 + 0.12 * i as f64;
        out.push(((r + 0.4) * a.cos(), (r + 0.4) * a.sin()));
        inn.push((r * a.cos(), r * a.sin()));
    }
    inn.reverse();
    out.extend(inn);
    shapes.push(("spiral".into(), out, vec![]));
    // A star with long thin points.
    let mut star = Vec::new();
    for i in 0..14 {
        let a = i as f64 * std::f64::consts::PI / 7.0;
        let r = if i % 2 == 0 { 5.0 } else { 0.2 };
        star.push((r * a.cos(), r * a.sin()));
    }
    shapes.push(("star".into(), star, vec![]));
    // A triangle with a labelled point in the middle of each side, and a notch that makes it not convex.
    shapes.push((
        "triangle with points on its sides".into(),
        vec![(0.0, 0.0), (2.0, 0.0), (4.0, 0.0), (3.0, 2.0), (2.0, 4.0), (2.0, 1.0), (1.0, 2.0)],
        vec![0, 1, 2, 3],
    ));

    let mut bad: Vec<String> = Vec::new();
    for (what, pts, labels) in &shapes {
        let area = polygon_area(pts).abs();
        for (name, f) in frames() {
            let mut p = closed(pts);
            p.labels = (0..pts.len())
                .map(|i| labels.contains(&i).then(|| orbit_core::Sym::from(format!("e{i}").as_str())))
                .collect();
            let p2 = p.clone();
            match panics(move || Solid::prism_in(&f, &p2, 0.25, 0.75, None)) {
                Err(e) => bad.push(format!("{what}, {name}: panic: {}", e.lines().next().unwrap_or(""))),
                Ok(Err(e)) => bad.push(format!("{what}, {name}: refused: {e}")),
                Ok(Ok(s)) => {
                    for (i, c) in s.cells.iter().enumerate() {
                        if let Err(e) = check::k1(c) {
                            bad.push(format!("{what}, {name}: cell {i}: {e}"));
                        }
                    }
                    if let Err(e) = check::k2(&s.cells) {
                        bad.push(format!("{what}, {name}: {e}"));
                    }
                    if (s.volume() - area * 0.5).abs() > 1e-5 * area.max(1.0) {
                        bad.push(format!("{what}, {name}: {} m³ for {}", s.volume(), area * 0.5));
                    }
                    // Every labelled edge has a side face of its own.
                    let n = p.normalise().map(|q| q.pts.len()).unwrap_or(0);
                    let features: BTreeSet<u32> = s
                        .cells
                        .iter()
                        .flat_map(|c| c.faces.iter().map(|f| f.origin.feature))
                        .collect();
                    for e in 0..n as u32 {
                        if !features.contains(&e) {
                            bad.push(format!("{what}, {name}: edge {e} of the path has no face"));
                        }
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} failures: {:#?}", bad.len(), &bad[..bad.len().min(12)]);
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.3 Region2: union, subtract, intersect, outline, area, contains, clip, components against a grid count
// ---------------------------------------------------------------------------------------------------------------------

const GRID: usize = 12;
/// One grid square is a quarter of a metre: exactly on the lattice.
const SQ: f64 = 0.25;

type Grid = [[bool; GRID]; GRID];

fn grid_rect(rng: &mut Rng) -> (usize, usize, usize, usize) {
    let x0 = rng.below(GRID - 1);
    let y0 = rng.below(GRID - 1);
    let x1 = x0 + 1 + rng.below(GRID - x0 - 1).min(5);
    let y1 = y0 + 1 + rng.below(GRID - y0 - 1).min(5);
    (x0, y0, x1.min(GRID), y1.min(GRID))
}

fn grid_region(r: (usize, usize, usize, usize)) -> Region2 {
    let (x0, y0, x1, y1) = r;
    Region2::from_path(&rect(x0 as f64 * SQ, y0 as f64 * SQ, x1 as f64 * SQ, y1 as f64 * SQ)).expect("a rectangle")
}

fn fill(g: &mut Grid, r: (usize, usize, usize, usize), to: bool) {
    for x in r.0..r.2 {
        for y in r.1..r.3 {
            g[x][y] = to;
        }
    }
}

fn count(g: &Grid) -> usize {
    g.iter().flatten().filter(|c| **c).count()
}

/// The parts of a grid that hang together by whole sides, each as its squares.
fn grid_parts(g: &Grid) -> Vec<Vec<(usize, usize)>> {
    let mut seen = [[false; GRID]; GRID];
    let mut out = Vec::new();
    for x in 0..GRID {
        for y in 0..GRID {
            if !g[x][y] || seen[x][y] {
                continue;
            }
            let mut part = Vec::new();
            let mut open = vec![(x, y)];
            seen[x][y] = true;
            while let Some((i, j)) = open.pop() {
                part.push((i, j));
                let mut go = |a: usize, b: usize| {
                    if g[a][b] && !seen[a][b] {
                        seen[a][b] = true;
                        open.push((a, b));
                    }
                };
                if i > 0 { go(i - 1, j) }
                if j > 0 { go(i, j - 1) }
                if i + 1 < GRID { go(i + 1, j) }
                if j + 1 < GRID { go(i, j + 1) }
            }
            out.push(part);
        }
    }
    out
}

fn is_rectangle(part: &[(usize, usize)]) -> bool {
    let (x0, x1) = (part.iter().map(|p| p.0).min().unwrap(), part.iter().map(|p| p.0).max().unwrap());
    let (y0, y1) = (part.iter().map(|p| p.1).min().unwrap(), part.iter().map(|p| p.1).max().unwrap());
    part.len() == (x1 - x0 + 1) * (y1 - y0 + 1)
}

fn path_area(p: &Path2) -> f64 {
    let ring = |r: &[V2]| {
        let n = r.len();
        (0..n).map(|i| r[i].cross(r[(i + 1) % n])).sum::<f64>() / 2.0
    };
    ring(&p.pts) + p.holes.iter().map(|h| ring(h)).sum::<f64>()
}

fn check_region(r: &Region2, g: &Grid, what: &str, bad: &mut Vec<String>) {
    let expected = count(g) as f64 * SQ * SQ;
    if (r.area() - expected).abs() > 1e-9 {
        bad.push(format!("{what}: area {} for {expected}", r.area()));
        return;
    }
    // Each piece convex and counter-clockwise, by exact arithmetic on its lattice points.
    for piece in &r.pieces {
        let n = piece.len();
        for i in 0..n {
            let (a, b, c) = (piece[i], piece[(i + 1) % n], piece[(i + 2) % n]);
            let turn = (b[0] - a[0]) as i128 * (c[1] - b[1]) as i128 - (b[1] - a[1]) as i128 * (c[0] - b[0]) as i128;
            if turn < 0 {
                bad.push(format!("{what}: a piece is not convex and counter-clockwise: {piece:?}"));
            }
        }
    }
    for x in 0..GRID {
        for y in 0..GRID {
            let centre = V2::new((x as f64 + 0.5) * SQ, (y as f64 + 0.5) * SQ);
            if r.contains(centre) != g[x][y] {
                bad.push(format!("{what}: contains({x}, {y}) is {}", !g[x][y]));
                return;
            }
        }
    }
    let parts = grid_parts(g);
    let comps = r.components();
    if comps.len() != parts.len() {
        bad.push(format!("{what}: {} components for {}", comps.len(), parts.len()));
        return;
    }
    // Match the components to the grid's parts by a square of each.
    for part in &parts {
        let (x, y) = part[0];
        let centre = V2::new((x as f64 + 0.5) * SQ, (y as f64 + 0.5) * SQ);
        let Some((comp, convex)) = comps.iter().find(|(c, _)| c.contains(centre)) else {
            bad.push(format!("{what}: no component holds square ({x}, {y})"));
            continue;
        };
        if (comp.area() - part.len() as f64 * SQ * SQ).abs() > 1e-9 {
            bad.push(format!("{what}: a component of {} m² for {} squares", comp.area(), part.len()));
        }
        if *convex != is_rectangle(part) {
            bad.push(format!("{what}: a component of {} squares is said to be convex: {convex}", part.len()));
        }
    }
    let outline = r.outline();
    if outline.len() != parts.len() {
        bad.push(format!("{what}: {} outlines for {} parts", outline.len(), parts.len()));
    }
    let enclosed: f64 = outline.iter().map(path_area).sum();
    if (enclosed - expected).abs() > 1e-6 {
        bad.push(format!("{what}: the outlines enclose {enclosed} m² of {expected}"));
    }
    for p in &outline {
        if path_area(&Path2 { holes: vec![], ..p.clone() }) <= 0.0 {
            bad.push(format!("{what}: a contour runs clockwise"));
        }
        if p.holes.iter().any(|h| path_area(&Path2 { pts: h.clone(), holes: vec![], ..p.clone() }) >= 0.0) {
            bad.push(format!("{what}: a hole runs counter-clockwise"));
        }
        // No vertex in the middle of a straight run: the outline does not show how the region is divided.
        let n = p.pts.len();
        for i in 0..n {
            let (a, b, c) = (p.pts[i], p.pts[(i + 1) % n], p.pts[(i + 2) % n]);
            if (b - a).cross(c - b).abs() < 1e-9 && (b - a).dot(c - b) > 0.0 {
                bad.push(format!("{what}: a contour has a vertex in a straight run"));
            }
        }
    }
}

#[test]
fn attack_region_operations_against_a_grid() {
    let mut rng = Rng(31);
    let mut bad: Vec<String> = Vec::new();
    for case in 0..400 {
        let mut ga: Grid = [[false; GRID]; GRID];
        let mut gb: Grid = [[false; GRID]; GRID];
        let mut a = Region2::default();
        let mut b = Region2::default();
        for _ in 0..1 + rng.below(4) {
            let r = grid_rect(&mut rng);
            if rng.below(4) == 0 {
                a = a.subtract(&grid_region(r));
                fill(&mut ga, r, false);
            } else {
                a = a.union(&grid_region(r));
                fill(&mut ga, r, true);
            }
        }
        for _ in 0..1 + rng.below(3) {
            let r = grid_rect(&mut rng);
            b = b.union(&grid_region(r));
            fill(&mut gb, r, true);
        }
        check_region(&a, &ga, &format!("case {case}: a"), &mut bad);
        check_region(&b, &gb, &format!("case {case}: b"), &mut bad);
        let mut g: Grid = [[false; GRID]; GRID];
        for x in 0..GRID {
            for y in 0..GRID {
                g[x][y] = ga[x][y] || gb[x][y];
            }
        }
        check_region(&a.union(&b), &g, &format!("case {case}: a ∪ b"), &mut bad);
        for x in 0..GRID {
            for y in 0..GRID {
                g[x][y] = ga[x][y] && gb[x][y];
            }
        }
        check_region(&a.intersect(&b), &g, &format!("case {case}: a ∩ b"), &mut bad);
        for x in 0..GRID {
            for y in 0..GRID {
                g[x][y] = ga[x][y] && !gb[x][y];
            }
        }
        check_region(&a.subtract(&b), &g, &format!("case {case}: a − b"), &mut bad);
        // The left of a line that runs up the grid at x = k: what is west of it.
        let k = 1 + rng.below(GRID - 1);
        for x in 0..GRID {
            for y in 0..GRID {
                g[x][y] = ga[x][y] && x < k;
            }
        }
        let line = k as f64 * SQ;
        check_region(&a.clip(V2::new(line, 0.0), V2::new(line, 1.0)), &g, &format!("case {case}: a west of {k}"), &mut bad);
        if bad.len() > 20 {
            break;
        }
    }
    assert!(bad.is_empty(), "{} failures, the first: {:#?}", bad.len(), &bad[..bad.len().min(10)]);
}

// ---------------------------------------------------------------------------------------------------------------------
// The whole way: a shape tree, the sliver rule, the skin and its cut, against numbers worked out by hand
// ---------------------------------------------------------------------------------------------------------------------

fn placed(x: f64, y: f64, z: f64, turn: f64, of: ShapeExpr) -> Arc<ShapeExpr> {
    Arc::new(ShapeExpr::Placed(rot(V3::new(x, y, z), turn, 0.0, 0.0), Arc::new(of)))
}

/// A slab of 4 m x 3 m x 0.3 m with round and square holes through it, none touching another or the edge.
#[test]
fn attack_a_slab_with_holes_through_it() {
    let mut rng = Rng(8);
    let mut bad: Vec<String> = Vec::new();
    for case in 0..120 {
        let f = random_frame(&mut rng);
        let slab = Arc::new(ShapeExpr::Box { size: V3::new(4.0, 3.0, 0.3) });
        // Up to three holes, each in a third of the slab's length.
        let mut holes: Vec<Arc<ShapeExpr>> = Vec::new();
        let (mut area, mut rim, mut smooth, mut facets_all) = (0.0, 0.0, 0.0, 0usize);
        let mut round = 0;
        for k in 0..1 + rng.below(3) {
            let (cx, cy) = (0.67 + 1.33 * k as f64 + rng.range(-0.1, 0.1), 1.5 + rng.range(-0.5, 0.5));
            let r = rng.range(0.1, 0.5);
            let turn = rng.range(-3.0, 3.0);
            if rng.below(2) == 0 {
                let n = 3 + rng.below(30) as u32;
                holes.push(placed(cx, cy, -1.0, turn, ShapeExpr::Cylinder { r, h: 2.0, facets: n }));
                let nf = f64::from(n);
                area += 0.5 * nf * r * r * (std::f64::consts::TAU / nf).sin();
                rim += 2.0 * nf * r * (std::f64::consts::PI / nf).sin();
                smooth += nf * 0.3;
                facets_all += n as usize;
                round += 1;
            } else {
                // A square of side s about the centre, turned.
                let s = r * 2f64.sqrt();
                let corner = V2::new(cx, cy) - (V2::new(turn.cos(), turn.sin()) + V2::new(-turn.sin(), turn.cos())) * (s / 2.0);
                holes.push(placed(corner.x, corner.y, -1.0, turn, ShapeExpr::Box { size: V3::new(s, s, 2.0) }));
                area += s * s;
                rim += 4.0 * s;
                facets_all += 4;
            }
        }
        let order_a: Vec<Arc<ShapeExpr>> = holes.clone();
        let tree = order_a.iter().fold(slab.clone(), |t, h| Arc::new(ShapeExpr::Diff(t, h.clone())));
        let ff = f;
        let tree2 = tree.clone();
        let settled = match panics(move || Solid::from_shape_settled(&tree2, &ff)) {
            Err(e) => {
                bad.push(format!("case {case}: panic: {}", e.lines().next().unwrap_or("")));
                continue;
            }
            Ok(Err(e)) => {
                bad.push(format!("case {case}: refused: {e}"));
                continue;
            }
            Ok(Ok(s)) => s,
        };
        if !settled.dropped.is_empty() {
            bad.push(format!("case {case}: {} m³ dropped from a slab with clean holes", settled.dropped_volume()));
        }
        let cells = settled.cells;
        let volume = (12.0 - area) * 0.3;
        if (volume_of(&cells) - volume).abs() > 2e-5 {
            bad.push(format!("case {case}: {} m³ for {volume}", volume_of(&cells)));
        }
        if let Err(e) = check::k5(&cells) {
            bad.push(format!("case {case}: {e}"));
        }
        for (i, c) in cells.iter().enumerate() {
            if let Err(e) = check::k1(c) {
                bad.push(format!("case {case}: cell {i}: {e}"));
            }
        }
        if let Err(e) = check::k2(&cells) {
            bad.push(format!("case {case}: {e}"));
        }
        let cells2 = cells.clone();
        let s = match panics(move || skin(&cells2)) {
            Err(e) => {
                bad.push(format!("case {case}: skin panics: {}", e.lines().next().unwrap_or("")));
                continue;
            }
            Ok(Err(e)) => {
                bad.push(format!("case {case}: no skin: {e}"));
                continue;
            }
            Ok(Ok(s)) => s,
        };
        if let Err(e) = closed_skin(&s) {
            bad.push(format!("case {case}: K3: {e}"));
        }
        if let Err(e) = check::k4(&cells, &s) {
            bad.push(format!("case {case}: K4: {e}"));
        }
        let surface = 2.0 * (12.0 - area) + 14.0 * 0.3 + rim * 0.3;
        if (skin_area(&s) - surface).abs() > 3e-4 {
            bad.push(format!("case {case}: the skin has {} m² for {surface}", skin_area(&s)));
        }
        let length = |class: EdgeClass| -> f64 {
            s.edges
                .iter()
                .filter(|e| e.class == class)
                .map(|e| (skin_point(&s, e.a) - skin_point(&s, e.b)).length())
                .sum()
        };
        let creases = 2.0 * 14.0 + 4.0 * 0.3 + 2.0 * rim;
        // The corners of a square hole are creases; the facets of a round one meet in smooth edges.
        let square_corners = (facets_all as f64 * 0.3) - smooth;
        if (length(EdgeClass::Smooth) - smooth).abs() > 1e-3 {
            bad.push(format!("case {case}: {} m of smooth edges for {smooth} ({round} round holes)", length(EdgeClass::Smooth)));
        }
        if (length(EdgeClass::Crease) - creases - square_corners).abs() > 1e-3 {
            bad.push(format!("case {case}: {} m of creases for {}", length(EdgeClass::Crease), creases + square_corners));
        }
        if s.faces().len() != 6 + facets_all {
            bad.push(format!("case {case}: {} faces for {}", s.faces().len(), 6 + facets_all));
        }
        // Cut through the middle: one contour of 12 m² and a clockwise hole for each.
        let loops = s.cut(&plane_in(&f, [0.0, 0.0, 1.0], 0.15));
        if loops.len() != 1 + holes.len() {
            bad.push(format!("case {case}: the cut has {} loops for {} holes", loops.len(), holes.len()));
        }
        if (loops_area(&loops) - (12.0 - area)).abs() > 1e-4 {
            bad.push(format!("case {case}: the cut encloses {} m² for {}", loops_area(&loops), 12.0 - area));
        }
        if loops.iter().filter(|l| loop_area(l) > 0.0).count() != 1 {
            bad.push(format!("case {case}: the cut has not one contour"));
        }
        // And the section by cells agrees.
        let section = Solid { cells: cells.clone() }.section(&plane_in(&f, [0.0, 0.0, 1.0], 0.15));
        if (section.area() - (12.0 - area)).abs() > 1e-4 {
            bad.push(format!("case {case}: the section has {} m² for {}", section.area(), 12.0 - area));
        }
        if bad.len() > 30 {
            break;
        }
    }
    assert!(bad.is_empty(), "{} failures, the first: {:#?}", bad.len(), &bad[..bad.len().min(10)]);
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.3 slivers: "the wall keeps a true 0.125 mm step in its face; nothing is deleted", and "the union of a body's final
// cells does not depend on the order of the claims on it"
// ---------------------------------------------------------------------------------------------------------------------

fn clip_box(a: &Ext, b: &Ext) -> Option<Ext> {
    let lo = [a.0[0].max(b.0[0]), a.0[1].max(b.0[1]), a.0[2].max(b.0[2])];
    let hi = [a.1[0].min(b.1[0]), a.1[1].min(b.1[1]), a.1[2].min(b.1[2])];
    (lo[0] < hi[0] && lo[1] < hi[1] && lo[2] < hi[2]).then_some((lo, hi))
}

/// The volume of the union of boxes, by inclusion and exclusion.
fn union_volume(boxes: &[Ext]) -> f64 {
    let mut total = 0.0;
    for mask in 1u32..(1 << boxes.len()) {
        let mut common: Option<Ext> = None;
        let mut empty = false;
        for (i, b) in boxes.iter().enumerate() {
            if mask >> i & 1 == 1 {
                common = match common {
                    None => Some(*b),
                    Some(c) => match clip_box(&c, b) {
                        Some(c) => Some(c),
                        None => {
                            empty = true;
                            break;
                        }
                    },
                };
            }
        }
        if let (false, Some(c)) = (empty, common) {
            let sign = if mask.count_ones() % 2 == 1 { 1.0 } else { -1.0 };
            total += sign * box_volume(&c);
        }
    }
    total
}

/// The claims on a wall of 3 m x 0.2 m x 2.4 m: a door, a window over it with jambs nearly in line with the door's, and a
/// niche whose sides are nearly in line with the window's. `slip` picks the small offsets.
fn wall_claims(rng: &mut Rng) -> Vec<Ext> {
    let slips = [0.0, 0.000125, -0.000125, 0.0005, -0.0005, 5.0 * RES, -5.0 * RES, 40.0 * RES, -40.0 * RES, 0.01];
    let mut slip = || slips[rng.below(slips.len())];
    let door = ([1.0, -0.1, -0.5], [1.9, 0.3, 2.0]);
    // Over the door, lapping into its head so that nothing thin is left between the two.
    let window = ([1.0 + slip(), -0.1, 1.9], [1.9 + slip(), 0.3, 2.2 ]);
    // Beside them, halfway through the wall, its top nearly in line with the window's top and its bottom with the
    // door's head.
    let niche = ([2.2, -0.1, 2.0 + slip()], [2.6, 0.1, 2.2 + slip()]);
    // And one that passes through, its sides nearly in line with the niche's.
    let slot = ([2.2 + slip(), -0.1, 0.5], [2.6 + slip(), 0.3, 1.0]);
    vec![door, window, niche, slot]
}

fn permutations(n: usize) -> Vec<Vec<usize>> {
    if n == 1 {
        return vec![vec![0]];
    }
    let mut out = Vec::new();
    for p in permutations(n - 1) {
        for at in 0..n {
            let mut q = p.clone();
            q.insert(at, n - 1);
            out.push(q);
        }
    }
    out
}

#[test]
fn attack_near_aligned_claims_on_a_wall_in_every_order() {
    let mut rng = Rng(404);
    let wall: Ext = ([0.0; 3], [3.0, 0.2, 2.4]);
    let mut bad: Vec<String> = Vec::new();
    let cases: usize = std::env::var("ATTACK_CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(40);
    for case in 0..cases {
        let f = random_frame(&mut rng);
        let claims = wall_claims(&mut rng);
        let inside: Vec<Ext> = claims.iter().filter_map(|c| clip_box(c, &wall)).collect();
        let expected = box_volume(&wall) - union_volume(&inside);
        let shell = block(&f, wall.0, wall.1);
        let mut volumes: Vec<f64> = Vec::new();
        for order in permutations(claims.len()) {
            let what = format!("case {case}, order {order:?}");
            let shell2 = shell.clone();
            let regions: Vec<ConvexRegion> = order.iter().map(|i| box_region(&f, claims[*i].0, claims[*i].1)).collect();
            let run = panics(move || {
                let mut kept = shell2;
                let mut removed: Vec<Cell> = Vec::new();
                for r in &regions {
                    let (k, gone) = kept.subtract_region(r);
                    kept = k;
                    removed.extend(gone.cells);
                }
                (settle(kept.cells), removed)
            });
            let (settled, removed) = match run {
                Err(e) => {
                    bad.push(format!("{what}: panic: {}", e.lines().next().unwrap_or("")));
                    continue;
                }
                Ok(r) => r,
            };
            let got = volume_of(&settled.cells);
            volumes.push(got);
            // Nothing thin stands free, so nothing is dropped in any order.
            if !settled.dropped.is_empty() {
                bad.push(format!(
                    "{what}: {} m³ dropped in {} pieces, though nothing thin stands free; claims {claims:?}",
                    settled.dropped_volume(),
                    settled.dropped.len()
                ));
            }
            if (got - expected).abs() > 2e-5 {
                bad.push(format!("{what}: {got} m³ is left and {expected} m³ should be; claims {claims:?}"));
            }
            if let Err(e) = check::k5(&settled.cells) {
                bad.push(format!("{what}: {e}"));
            }
            for (i, c) in settled.cells.iter().enumerate() {
                if let Err(e) = check::k1(c) {
                    bad.push(format!("{what}: cell {i}: {e}"));
                }
            }
            if let Err(e) = check::k2(&settled.cells) {
                bad.push(format!("{what}: {e}"));
            }
            // K6: the final, removed and dropped cells tile the shell cell.
            let mut children = settled.cells.clone();
            children.extend(removed);
            children.extend(settled.dropped.clone());
            if let Err(e) = check::k6(&shell.cells, &children) {
                bad.push(format!("{what}: {e}"));
            }
            let cells = settled.cells.clone();
            match panics(move || skin(&cells)) {
                Err(e) => bad.push(format!("{what}: skin panics: {}", e.lines().next().unwrap_or(""))),
                Ok(Err(e)) => bad.push(format!("{what}: no skin: {e}; claims {claims:?}")),
                Ok(Ok(s)) => {
                    if let Err(e) = closed_skin(&s) {
                        bad.push(format!("{what}: K3: {e}"));
                    }
                    if let Err(e) = check::k4(&settled.cells, &s) {
                        bad.push(format!("{what}: K4: {e}; claims {claims:?}"));
                    }
                    if (s.volume() - expected).abs() > 1e-4 {
                        bad.push(format!("{what}: the skin holds {} m³ of {expected}", s.volume()));
                    }
                }
            }
        }
        let (lo, hi) = volumes.iter().fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
        if hi - lo > 2e-5 {
            bad.push(format!("case {case}: the volume left depends on the order of the claims: {lo} to {hi}"));
        }
        if bad.len() > 4000 {
            break;
        }
    }
    let kinds: BTreeMap<String, usize> = bad.iter().fold(BTreeMap::new(), |mut m, b| {
        let key: String = b.split(": ").nth(1).unwrap_or("").chars().filter(|c| !c.is_ascii_digit()).take(60).collect();
        *m.entry(key).or_default() += 1;
        m
    });
    assert!(bad.is_empty(), "{} failures {kinds:#?}, the first: {:#?}", bad.len(), &bad[..bad.len().min(3)]);
}

fn local_extent(f: &Frame, c: &Cell) -> Ext {
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    for v in &c.verts {
        let p = f.local_point(v.to_v3());
        for (i, x) in [p.x, p.y, p.z].into_iter().enumerate() {
            lo[i] = lo[i].min(x);
            hi[i] = hi[i].max(x);
        }
    }
    (lo, hi)
}

/// A wall with a door, a window over it, a niche and a slot, whose faces are a little out of line in two directions at
/// once (a soft unit conversion on two parameters). Where the two small steps meet there is a rod of wall, thin both ways,
/// that lies against thick cells of the same shell cell on two sides. Step 2 of the sliver rule (5.3) lets a neighbour take
/// it; step 3 does not list it among what is dropped; "nothing is deleted". And "the union of a body's final cells does
/// not depend on the order of the claims on it".
#[test]
fn attack_a_rod_thin_two_ways_is_dropped_in_no_order_of_the_claims() {
    let wall: Ext = ([0.0; 3], [3.0, 0.2, 2.4]);
    let mut bad: Vec<String> = Vec::new();
    for k in [40.0 * RES, 0.000125, 0.0005] {
        let all: Vec<(&str, Ext)> = vec![
            ("door", ([1.0, -0.1, -0.5], [1.9, 0.3, 2.0])),
            ("window", ([1.0, -0.1, 1.9], [1.9 - k, 0.3, 2.2])),
            ("niche", ([2.2, -0.1, 2.0 - k], [2.6, 0.1, 2.2 + k])),
            ("slot", ([2.2 - k, -0.1, 0.5], [2.6005, 0.3, 1.0])),
        ];
        let inside: Vec<Ext> = all.iter().filter_map(|(_, c)| clip_box(c, &wall)).collect();
        let expected = box_volume(&wall) - union_volume(&inside);
        for (name, f) in [("world", Frame::WORLD), ("oblique", oblique())] {
            let shell = block(&f, wall.0, wall.1);
            let mut dropped_in: BTreeMap<usize, usize> = BTreeMap::new();
            for order in permutations(all.len()) {
                let names: Vec<&str> = order.iter().map(|i| all[*i].0).collect();
                let mut kept = shell.clone();
                for i in &order {
                    kept = kept.subtract_region(&box_region(&f, all[*i].1 .0, all[*i].1 .1)).0;
                }
                let settled = settle(kept.cells);
                *dropped_in.entry(settled.dropped.len()).or_default() += 1;
                if !settled.dropped.is_empty() && bad.len() < 6 {
                    let d: Vec<String> = settled
                        .dropped
                        .iter()
                        .map(|d| {
                            let (lo, hi) = local_extent(&f, d);
                            format!("{:.6?}..{:.6?}", lo, hi)
                        })
                        .collect();
                    bad.push(format!("{name}, offsets of {} mm, claims in the order {names:?}: dropped {d:?}", k * 1000.0));
                }
                let got = volume_of(&settled.cells) + settled.dropped_volume();
                assert!((got - expected).abs() < 2e-5, "{name}: {got} m³ for {expected}");
            }
            if dropped_in.len() > 1 {
                bad.push(format!(
                    "{name}, offsets of {} mm: the number of dropped pieces depends on the order of the claims (pieces: orders) {dropped_in:?}",
                    k * 1000.0
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{} failures: {:#?}", bad.len(), bad);
}

// ---------------------------------------------------------------------------------------------------------------------
// More of 5.3 separate: cells of many sides
// ---------------------------------------------------------------------------------------------------------------------

fn prism_of(f: &Frame, n: u32, r: f64, h: f64) -> Cell {
    let shape = ShapeExpr::Cylinder { r, h, facets: n };
    let mut s = Solid::from_shape(&shape, f).expect("a cylinder");
    assert_eq!(s.cells.len(), 1);
    s.cells.remove(0)
}

/// A prism of n sides and a box pushed into one of its facets, or onto one of its edges, by a known depth. The ball in the
/// overlap has a radius of nearly half the depth: the overlap is a slab under a facet 2·r·tan(π/n) wide, or a wedge with
/// an opening of π − 2π/n.
#[test]
fn attack_separate_a_box_from_a_prism_of_many_sides() {
    let mut rng = Rng(99);
    let mut bad: Vec<String> = Vec::new();
    for case in 0..500 {
        let f = random_frame(&mut rng);
        let n = [3u32, 4, 5, 6, 8, 12, 16, 24, 32, 48, 64, 96, 128, 200][rng.below(14)];
        let r = rng.range(0.3, 2.0);
        let h = rng.range(0.1, 3.0);
        let prism = prism_of(&f, n, r, h);
        let step = std::f64::consts::TAU / f64::from(n);
        let k = rng.below(n as usize) as f64;
        let on_facet = rng.below(2) == 0;
        // The direction the box comes from: square to facet k, or through vertex k.
        let (angle, reach) = if on_facet {
            (step * (k + 0.5), r * (step / 2.0).cos())
        } else {
            (step * k, r)
        };
        let depth = [-0.001, 0.0, 20.0 * RES, TOL - 6.0 * RES, 0.0005, 0.001, 0.003][rng.below(7)];
        // A box in a frame turned to face the prism: its near face at `reach - depth` from the axis.
        let g = Frame {
            origin: f.point(V3::new(angle.cos() * (reach - depth), angle.sin() * (reach - depth), rng.range(-0.5, h - 0.1))),
            x: f.vector(V3::new(angle.cos(), angle.sin(), 0.0)),
            y: f.vector(V3::new(-angle.sin(), angle.cos(), 0.0)),
            z: f.vector(V3::Z),
        };
        let b = bx(&g, [0.0, -1.5, 0.0], [1.0, 1.5, 2.0]);
        // The radius of the largest ball: in the slab, half the depth as long as the facet is wide enough; in the wedge,
        // depth / (1 + 1/sin(half the opening)).
        let ball = if on_facet {
            let width = 2.0 * r * (step / 2.0).tan();
            (depth / 2.0).min(width / 4.0)
        } else {
            depth / (1.0 + 1.0 / (std::f64::consts::FRAC_PI_2 - step / 2.0).sin())
        };
        for (x, y, which) in [(&prism, &b, "prism, box"), (&b, &prism, "box, prism")] {
            let s = separate(x, y);
            if let Err(e) = check_separation(x, y, &s) {
                bad.push(format!("case {case} ({which}): {e}"));
            }
            if depth <= TOL - 5.0 * RES && !matches!(s, Separation::Apart(_)) {
                bad.push(format!("case {case} ({which}), {n} sides: {} RES deep is contact, got {s:?}", depth / RES));
            }
            if depth > 0.0 && ball >= T_SEP / 2.0 + 6.0 * RES && h > 0.01 && !matches!(s, Separation::Overlap { .. }) {
                bad.push(format!(
                    "case {case} ({which}), {n} sides, on a {}: a ball of {} RES fits, got {s:?}",
                    if on_facet { "facet" } else { "vertex" },
                    ball / RES
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{} failures, the first: {:#?}", bad.len(), &bad[..bad.len().min(6)]);
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.3 from_shape: two squares at 45 degrees, where every number is known
// ---------------------------------------------------------------------------------------------------------------------

/// A square of side s and the same square turned 45 degrees about its middle. They share a regular octagon of area
/// 2(√2−1)s². The union is a star of 16 sides, each (1−√2/2)s long; what is left of one without the other is four
/// right-angled corners with legs of that length.
#[test]
fn attack_two_squares_at_45_degrees() {
    let (s, h) = (1.0f64, 0.4f64);
    let leg = (1.0 - 2f64.sqrt() / 2.0) * s;
    let octagon = 2.0 * (2f64.sqrt() - 1.0) * s * s;
    let square = |turn: f64| {
        // The corner of a square about the origin, turned.
        let c = V2::new(turn.cos(), turn.sin());
        let d = V2::new(-turn.sin(), turn.cos());
        let corner = (c + d) * (-s / 2.0);
        placed(corner.x, corner.y, 0.0, turn, ShapeExpr::Box { size: V3::new(s, s, h) })
    };
    let mut bad: Vec<String> = Vec::new();
    for (name, f) in frames() {
        for base in [0.0, 0.3] {
            let (a, b) = (square(base), square(base + std::f64::consts::FRAC_PI_4));
            let cases: Vec<(&str, ShapeExpr, f64, f64, usize, usize)> = vec![
                // name, tree, plan area, plan perimeter, corners in plan, parts
                ("union", ShapeExpr::Union(vec![a.clone(), b.clone()]), 2.0 * s * s - octagon, 16.0 * leg, 16, 1),
                ("intersection", ShapeExpr::Inter(vec![a.clone(), b.clone()]), octagon, 8.0 * (2f64.sqrt() - 1.0) * s, 8, 1),
                ("difference", ShapeExpr::Diff(a.clone(), b.clone()), s * s - octagon, 4.0 * (2.0 * leg + leg * 2f64.sqrt()), 12, 4),
            ];
            for (what, tree, area, perimeter, corners, parts) in cases {
                let what = format!("{name}, turned {base}, {what}");
                let ff = f;
                let settled = match panics(move || Solid::from_shape_settled(&tree, &ff)) {
                    Err(e) => {
                        bad.push(format!("{what}: panic: {}", e.lines().next().unwrap_or("")));
                        continue;
                    }
                    Ok(Err(e)) => {
                        bad.push(format!("{what}: refused: {e}"));
                        continue;
                    }
                    Ok(Ok(s)) => s,
                };
                if !settled.dropped.is_empty() {
                    bad.push(format!("{what}: {} m³ dropped", settled.dropped_volume()));
                }
                let cells = settled.cells;
                if (volume_of(&cells) - area * h).abs() > 1e-5 {
                    bad.push(format!("{what}: {} m³ for {}", volume_of(&cells), area * h));
                }
                if let Err(e) = check::k2(&cells) {
                    bad.push(format!("{what}: {e}"));
                }
                if let Err(e) = check::k5(&cells) {
                    bad.push(format!("{what}: {e}"));
                }
                let cells2 = cells.clone();
                let sk = match panics(move || skin(&cells2)) {
                    Err(e) => {
                        bad.push(format!("{what}: skin panics: {}", e.lines().next().unwrap_or("")));
                        continue;
                    }
                    Ok(Err(e)) => {
                        bad.push(format!("{what}: no skin: {e}"));
                        continue;
                    }
                    Ok(Ok(s)) => s,
                };
                if let Err(e) = closed_skin(&sk) {
                    bad.push(format!("{what}: K3: {e}"));
                }
                if let Err(e) = check::k4(&cells, &sk) {
                    bad.push(format!("{what}: K4: {e}"));
                }
                let surface = 2.0 * area + perimeter * h;
                if (skin_area(&sk) - surface).abs() > 1e-4 {
                    bad.push(format!("{what}: the skin has {} m² for {surface}", skin_area(&sk)));
                }
                // Drawn: the outline top and bottom, and an upright edge at every corner.
                let drawn = 2.0 * perimeter + corners as f64 * h;
                if (drawn_length(&sk) - drawn).abs() > 1e-3 {
                    bad.push(format!("{what}: {} m of edges are drawn for {drawn}", drawn_length(&sk)));
                }
                let faces = corners + 2 * parts;
                if sk.faces().len() != faces {
                    bad.push(format!("{what}: {} faces for {faces}", sk.faces().len()));
                }
                let loops = sk.cut(&plane_in(&f, [0.0, 0.0, 1.0], h / 2.0));
                if loops.len() != parts || (loops_area(&loops) - area).abs() > 1e-4 {
                    bad.push(format!("{what}: the cut has {} loops of {} m² for {parts} of {area}", loops.len(), loops_area(&loops)));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} failures: {:#?}", bad.len(), &bad[..bad.len().min(12)]);
}

/// A column of more sides than one cell may have (rings are indexed by u16 and cut at 256): still one smooth surface,
/// with no line across its top.
#[test]
fn attack_a_column_of_many_facets() {
    let mut bad: Vec<String> = Vec::new();
    for (name, f) in frames() {
        for n in [255u32, 256, 257, 600] {
            let (r, h) = (2.0, 1.0);
            let shape = ShapeExpr::Cylinder { r, h, facets: n };
            let ff = f;
            let solid = match panics(move || Solid::from_shape(&shape, &ff)) {
                Err(e) => {
                    bad.push(format!("{name}, {n} facets: panic: {}", e.lines().next().unwrap_or("")));
                    continue;
                }
                Ok(Err(e)) => {
                    bad.push(format!("{name}, {n} facets: refused: {e}"));
                    continue;
                }
                Ok(Ok(s)) => s,
            };
            let nf = f64::from(n);
            let area = 0.5 * nf * r * r * (std::f64::consts::TAU / nf).sin();
            let chord = 2.0 * r * (std::f64::consts::PI / nf).sin();
            if (solid.volume() - area * h).abs() > 1e-4 {
                bad.push(format!("{name}, {n} facets: {} m³ for {}", solid.volume(), area * h));
            }
            for (i, c) in solid.cells.iter().enumerate() {
                if let Err(e) = check::k1(c) {
                    bad.push(format!("{name}, {n} facets: cell {i}: {e}"));
                }
            }
            let cells = solid.cells.clone();
            let sk = match panics(move || skin(&cells)) {
                Ok(Ok(s)) => s,
                other => {
                    bad.push(format!("{name}, {n} facets: no skin: {:?}", other.map(|r| r.map(|_| ()))));
                    continue;
                }
            };
            if let Err(e) = closed_skin(&sk) {
                bad.push(format!("{name}, {n} facets: K3: {e}"));
            }
            let length = |class: EdgeClass| -> f64 {
                sk.edges
                    .iter()
                    .filter(|e| e.class == class)
                    .map(|e| (skin_point(&sk, e.a) - skin_point(&sk, e.b)).length())
                    .sum()
            };
            if (length(EdgeClass::Smooth) - nf * h).abs() > 1e-3 {
                bad.push(format!("{name}, {n} facets: {} m of smooth edges for {}", length(EdgeClass::Smooth), nf * h));
            }
            if (length(EdgeClass::Crease) - 2.0 * nf * chord).abs() > 1e-3 {
                bad.push(format!("{name}, {n} facets: {} m of creases for {}", length(EdgeClass::Crease), 2.0 * nf * chord));
            }
            if sk.faces().len() != n as usize + 2 {
                bad.push(format!("{name}, {n} facets: {} faces for {}", sk.faces().len(), n + 2));
            }
        }
    }
    assert!(bad.is_empty(), "{} failures: {:#?}", bad.len(), &bad[..bad.len().min(12)]);
}

// ---------------------------------------------------------------------------------------------------------------------
// Low slopes: a slab whose top falls at a degree or two (a flat roof to falls, a ramp), with holes through it
// ---------------------------------------------------------------------------------------------------------------------

/// The part of a convex polygon where `a·x + b·y + c <= 0`.
fn clip2(poly: &[(f64, f64)], a: f64, b: f64, c: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for i in 0..poly.len() {
        let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
        let (sp, sq) = (a * p.0 + b * p.1 + c, a * q.0 + b * q.1 + c);
        if sp <= 0.0 {
            out.push(p);
        }
        if (sp < 0.0 && sq > 0.0) || (sp > 0.0 && sq < 0.0) {
            let t = sp / (sp - sq);
            out.push((p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t));
        }
    }
    out
}

/// The area of a convex polygon and the integral of `a·x + b·y + c` over it.
fn integral(poly: &[(f64, f64)], a: f64, b: f64, c: f64) -> (f64, f64) {
    if poly.len() < 3 {
        return (0.0, 0.0);
    }
    let (mut area, mut sum) = (0.0, 0.0);
    let o = poly[0];
    for i in 1..poly.len() - 1 {
        let (p, q) = (poly[i], poly[i + 1]);
        let t = ((p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0)) / 2.0;
        let (cx, cy) = ((o.0 + p.0 + q.0) / 3.0, (o.1 + p.1 + q.1) / 3.0);
        area += t;
        sum += t * (a * cx + b * cy + c);
    }
    (area, sum)
}

/// The volume and the top-view area of a slab of thickness `t` over the rectangle `size`, less upright holes, below the
/// plane `z = a·x + b·y + c`; and the area the plane `z = level` cuts from it.
fn sloped_slab(size: (f64, f64), t: f64, holes: &[(f64, f64, f64, f64)], (a, b, c): (f64, f64, f64), level: f64) -> (f64, f64) {
    let mut xs = vec![0.0, size.0];
    let mut ys = vec![0.0, size.1];
    for h in holes {
        xs.extend([h.0.clamp(0.0, size.0), h.2.clamp(0.0, size.0)]);
        ys.extend([h.1.clamp(0.0, size.1), h.3.clamp(0.0, size.1)]);
    }
    xs.sort_by(f64::total_cmp);
    ys.sort_by(f64::total_cmp);
    xs.dedup();
    ys.dedup();
    let (mut volume, mut cut) = (0.0, 0.0);
    for i in 0..xs.len() - 1 {
        for j in 0..ys.len() - 1 {
            let (mx, my) = ((xs[i] + xs[i + 1]) / 2.0, (ys[j] + ys[j + 1]) / 2.0);
            if holes.iter().any(|h| h.0 < mx && mx < h.2 && h.1 < my && my < h.3) {
                continue;
            }
            let r = vec![(xs[i], ys[j]), (xs[i + 1], ys[j]), (xs[i + 1], ys[j + 1]), (xs[i], ys[j + 1])];
            // Where the plane is above the slab's own top, the slab is whole.
            let full = clip2(&r, -a, -b, t - c);
            volume += integral(&full, 0.0, 0.0, t).1;
            // Elsewhere it reaches up to the plane, where that is above the bottom.
            let under = clip2(&clip2(&r, a, b, c - t), -a, -b, -c);
            volume += integral(&under, a, b, c).1;
            // At `level` the body is there where both the slab's top and the plane are above it.
            if level < t {
                cut += integral(&clip2(&r, -a, -b, level - c), 0.0, 0.0, 1.0).1;
            }
        }
    }
    (volume, cut)
}

#[test]
fn attack_a_slab_to_falls_with_holes() {
    let mut rng = Rng(1234);
    let mut bad: Vec<String> = Vec::new();
    let cases: usize = std::env::var("ATTACK_CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(60);
    let (size, t) = ((4.0, 3.0), 0.3);
    for case in 0..cases {
        let f = random_frame(&mut rng);
        let slope = [0.2f64, 0.5, 1.0, 1.4321, 2.0, 3.0, 5.0][rng.below(7)].to_radians();
        let turn = if rng.below(3) == 0 { [0.0, 1.5707963267948966, 0.7853981633974483][rng.below(3)] } else { rng.range(-3.1, 3.1) };
        // z = a·x + b·y + c, at the slab's top somewhere over its middle.
        let (a, b) = (slope.tan() * turn.cos(), slope.tan() * turn.sin());
        let through = (rng.range(1.0, 3.0), rng.range(0.8, 2.2));
        let c = t - a * through.0 - b * through.1;
        let n = V3::new(-a, -b, 1.0);
        let n = n / n.length();
        let top = plane_in(&f, [n.x, n.y, n.z], n.z * c);
        let mut holes: Vec<(f64, f64, f64, f64)> = Vec::new();
        for k in 0..rng.below(4) {
            // In thirds of the length, so that they do not meet; some with a side through the point where the fall
            // begins, some reaching out of the slab.
            let x0 = 0.2 + 1.3 * k as f64 + rng.range(0.0, 0.3);
            let y0 = if rng.below(3) == 0 { through.1 } else { rng.range(-0.3, 2.0) };
            holes.push((x0, y0, x0 + rng.range(0.2, 0.8), y0 + rng.range(0.2, 0.9)));
        }
        let level = [0.05, 0.15, 0.25, 0.29][rng.below(4)];
        let (volume, cut_area) = sloped_slab(size, t, &holes, (a, b, c), level);
        let slab = block(&f, [0.0; 3], [size.0, size.1, t]);
        let regions: Vec<ConvexRegion> = holes.iter().map(|h| box_region(&f, [h.0, h.1, -1.0], [h.2, h.3, 1.0])).collect();
        for order in 0..3 {
            let what = format!("case {case} (slope {:.2}°, turned {turn:.3}, order {order})", slope.to_degrees());
            let (slab2, regions2) = (slab.clone(), regions.clone());
            let run = panics(move || {
                let cap = ConvexRegion { planes: vec![top] };
                let mut body = slab2;
                if order == 0 {
                    body = body.clip(&cap);
                }
                for (i, r) in regions2.iter().enumerate() {
                    body = body.subtract_region(r).0;
                    if order == 1 && i == 0 {
                        body = body.clip(&cap);
                    }
                }
                if order == 2 || (order == 1 && regions2.is_empty()) {
                    body = body.clip(&cap);
                }
                let settled = settle(body.cells);
                let sk = skin(&settled.cells);
                (settled, sk)
            });
            let (settled, sk) = match run {
                Err(e) => {
                    bad.push(format!("{what}: panic: {}", e.lines().next().unwrap_or("")));
                    continue;
                }
                Ok(r) => r,
            };
            let got = volume_of(&settled.cells) + settled.dropped_volume();
            if (got - volume).abs() > 3e-5 {
                bad.push(format!("{what}: {got} m³ for {volume}"));
            }
            for (i, c) in settled.cells.iter().enumerate() {
                if let Err(e) = check::k1(c) {
                    bad.push(format!("{what}: cell {i}: {e}"));
                }
            }
            if let Err(e) = check::k2(&settled.cells) {
                bad.push(format!("{what}: {e}"));
            }
            if let Err(e) = check::k5(&settled.cells) {
                bad.push(format!("{what}: {e}"));
            }
            match sk {
                Err(e) => bad.push(format!("{what}: no skin: {e}")),
                Ok(sk) => {
                    if let Err(e) = closed_skin(&sk) {
                        bad.push(format!("{what}: K3: {e}"));
                    }
                    if let Err(e) = check::k4(&settled.cells, &sk) {
                        bad.push(format!("{what}: K4: {e}"));
                    }
                    if (sk.volume() - volume_of(&settled.cells)).abs() > 1e-4 {
                        bad.push(format!("{what}: the skin holds {} m³ of {}", sk.volume(), volume_of(&settled.cells)));
                    }
                    let p = plane_in(&f, [0.0, 0.0, 1.0], level);
                    let got = loops_area(&sk.cut(&p));
                    let lost = settled.dropped_volume() / 0.0009;
                    if (got - cut_area).abs() > 3e-4 + lost {
                        bad.push(format!("{what}: the cut at {level} encloses {got} m² for {cut_area}"));
                    }
                    let by_cells = Solid { cells: settled.cells.clone() }.section(&p).area();
                    if (by_cells - cut_area).abs() > 3e-4 + lost {
                        bad.push(format!("{what}: the section at {level} has {by_cells} m² for {cut_area}"));
                    }
                }
            }
        }
        if bad.len() > 60 {
            break;
        }
    }
    let kinds: BTreeMap<String, usize> = bad.iter().fold(BTreeMap::new(), |mut m, b| {
        let key: String = b.split("): ").nth(1).unwrap_or("").chars().filter(|c| !c.is_ascii_digit()).take(50).collect();
        *m.entry(key).or_default() += 1;
        m
    });
    assert!(bad.is_empty(), "{} failures {kinds:#?}, the first: {:#?}", bad.len(), &bad[..bad.len().min(6)]);
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.3 Path2::normalise
// ---------------------------------------------------------------------------------------------------------------------

fn off_ring(p: V2, ring: &[V2]) -> f64 {
    let mut least = f64::MAX;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        let along = b - a;
        let t = ((p - a).dot(along) / along.dot(along)).clamp(0.0, 1.0);
        least = least.min((p - a - along * t).length());
    }
    least
}

/// "Merges two collinear edges": the points of a gentle arc are each within `T_ON` of the line between their neighbours,
/// but the arc is not a straight line, and the path that comes back must still pass through every point given, to within
/// the tolerance that made them collinear. A wall on an arc of 100 m radius, faceted every 5 mm.
#[test]
fn attack_normalise_keeps_the_shape_of_a_gentle_arc() {
    let mut worst_of_all: f64 = 0.0;
    let mut report = Vec::new();
    for (radius, step) in [(100.0f64, 0.005f64), (100.0, 0.002), (400.0, 0.01), (30.0, 0.004), (10.0, 0.001), (1000.0, 0.02), (1000.0, 0.001)] {
        // A plate 2 m long and 1 m deep whose far side is an arc that bulges outward.
        let n = (2.0 / step) as usize;
        let mut pts = vec![(0.0, 0.0), (2.0, 0.0)];
        let mut arc = Vec::new();
        for i in 0..=n {
            let x = 2.0 - step * i as f64;
            let y = 1.0 + (radius * radius - (x - 1.0) * (x - 1.0)).sqrt() - (radius * radius - 1.0).sqrt();
            arc.push((x, y));
        }
        pts.extend(&arc);
        let p = closed(&pts);
        let q = match p.normalise() {
            Ok(q) => q,
            Err(e) => panic!("an arc of radius {radius} in steps of {step} is refused: {e}"),
        };
        let worst = arc
            .iter()
            .map(|&(x, y)| off_ring(V2::new(x, y), &q.pts))
            .fold(0.0, f64::max);
        report.push(format!(
            "radius {radius} m, facets of {} mm: {} points became {}, and a point given is {:.1} RES ({:.3} mm) off the path",
            step * 1000.0,
            pts.len(),
            q.pts.len(),
            worst / RES,
            worst * 1000.0
        ));
        worst_of_all = worst_of_all.max(worst);
    }
    // T_VTX is the widest a vertex may be off anything it lies on before a proof obligation fails (G1); T_ON is what the
    // spec's "collinear" can mean.
    assert!(
        worst_of_all <= T_VTX,
        "normalise moved the outline by more than T_VTX = 16 RES:\n{}",
        report.join("\n")
    );
}

/// "A self-intersection, a hole outside the contour or an edge shorter than MIN_FEATURE is E-PATH with the offending
/// vertex." An error in a hole must say which hole, or the vertex it names is read as one of the contour's.
#[test]
fn attack_normalise_names_the_hole_of_an_offending_vertex() {
    let mut p = rect(0.0, 0.0, 10.0, 10.0);
    // The contour has four vertices; hole 1 has a short edge that starts at its vertex 2.
    p.holes = vec![
        vec![V2::new(1.0, 1.0), V2::new(1.0, 2.0), V2::new(2.0, 2.0), V2::new(2.0, 1.0)],
        vec![
            V2::new(5.0, 5.0),
            V2::new(5.0, 6.0),
            V2::new(6.0, 6.0),
            V2::new(6.0004, 5.9996),
            V2::new(6.0004, 5.0),
        ],
    ];
    let e = p.normalise().expect_err("an edge of half a millimetre");
    let text = format!("{e:?}");
    assert!(matches!(e, PathError::ShortEdge { .. }), "{text}");
    assert!(
        text.contains("hole"),
        "the error {text} does not say that vertex 2 is a vertex of hole 1, and reads as vertex 2 of the contour"
    );
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.3 "Every operation is total: it returns a valid result or a typed error, never panics"
// ---------------------------------------------------------------------------------------------------------------------

/// What a shape tree can hold that is not a shape: each must come back as a typed error or a sound solid, in a debug
/// build too.
#[test]
fn attack_from_shape_is_total() {
    let unit = Arc::new(ShapeExpr::Box { size: V3::new(1.0, 1.0, 1.0) });
    let nan = f64::NAN;
    let inf = f64::INFINITY;
    let nowhere = Frame { origin: V3::new(nan, 0.0, 0.0), ..Frame::WORLD };
    let far = Frame { origin: V3::new(9000.0, 0.0, 0.0), ..Frame::WORLD };
    let cases: Vec<(&str, ShapeExpr, Frame)> = vec![
        ("a box of NaN", ShapeExpr::Box { size: V3::new(nan, 1.0, 1.0) }, Frame::WORLD),
        ("a box without end", ShapeExpr::Box { size: V3::new(inf, 1.0, 1.0) }, Frame::WORLD),
        ("a box larger than the world", ShapeExpr::Box { size: V3::new(1.0e6, 1.0, 1.0) }, Frame::WORLD),
        ("a negative box", ShapeExpr::Box { size: V3::new(-1.0, 1.0, 1.0) }, Frame::WORLD),
        ("a cylinder of no facets", ShapeExpr::Cylinder { r: 1.0, h: 1.0, facets: 0 }, Frame::WORLD),
        ("a cylinder of NaN", ShapeExpr::Cylinder { r: nan, h: 1.0, facets: 12 }, Frame::WORLD),
        ("a cylinder without end", ShapeExpr::Cylinder { r: inf, h: 1.0, facets: 12 }, Frame::WORLD),
        ("a cylinder of negative radius", ShapeExpr::Cylinder { r: -1.0, h: 1.0, facets: 12 }, Frame::WORLD),
        ("an empty union", ShapeExpr::Union(vec![]), Frame::WORLD),
        ("an empty intersection", ShapeExpr::Inter(vec![]), Frame::WORLD),
        ("a box less itself", ShapeExpr::Diff(unit.clone(), unit.clone()), Frame::WORLD),
        ("a box nowhere", ShapeExpr::Box { size: V3::new(1.0, 1.0, 1.0) }, nowhere),
        ("a box out of the world", ShapeExpr::Box { size: V3::new(1.0, 1.0, 1.0) }, far),
        ("a prism over an open path", ShapeExpr::Prism { path: Arc::new(Path2 { closed: false, ..rect(0.0, 0.0, 1.0, 1.0) }), h: 1.0 }, Frame::WORLD),
        ("a prism over no path", ShapeExpr::Prism { path: Arc::new(Path2 { closed: true, ..Path2::default() }), h: 1.0 }, Frame::WORLD),
        ("a prism over a bow tie", ShapeExpr::Prism { path: Arc::new(closed(&[(0.0, 0.0), (1.0, 1.0), (1.0, 0.0), (0.0, 1.0)])), h: 1.0 }, Frame::WORLD),
        ("a prism of NaN height", ShapeExpr::Prism { path: Arc::new(rect(0.0, 0.0, 1.0, 1.0)), h: nan }, Frame::WORLD),
        ("a prism with a NaN point", ShapeExpr::Prism { path: Arc::new(closed(&[(0.0, 0.0), (1.0, nan), (1.0, 1.0)])), h: 1.0 }, Frame::WORLD),
    ];
    let mut bad: Vec<String> = Vec::new();
    for (what, shape, frame) in cases {
        match panics(move || Solid::from_shape(&shape, &frame)) {
            Err(e) => bad.push(format!("{what}: panic: {}", e.lines().next().unwrap_or(""))),
            Ok(Err(_)) => {}
            Ok(Ok(s)) => {
                // A solid that comes back must be one.
                for (i, c) in s.cells.iter().enumerate() {
                    if let Err(e) = check::k1(c) {
                        bad.push(format!("{what}: accepted, and cell {i} is no cell: {e}"));
                    }
                }
                if let Err(e) = check::k5(&s.cells) {
                    bad.push(format!("{what}: accepted, and {e}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} failures: {:#?}", bad.len(), bad);
}

/// A `Frame` is orthonormal by its contract, but its fields are public and `Placed` takes any. One that is skewed or
/// scaled must be refused, or its box must still be a cell: not a panic in a debug build and a solid that fails K1 in a
/// release build.
#[test]
fn attack_from_shape_in_a_frame_that_is_not_orthonormal() {
    let unit = Arc::new(ShapeExpr::Box { size: V3::new(1.0, 1.0, 1.0) });
    let skew = Frame { origin: V3::ZERO, x: V3::new(1.0, 0.0, 0.0), y: V3::new(0.5, 1.0, 0.0), z: V3::Z };
    let scaled = Frame { origin: V3::ZERO, x: V3::X * 2.0, y: V3::Y * 2.0, z: V3::Z * 2.0 };
    let flat = Frame { origin: V3::ZERO, x: V3::X, y: V3::X, z: V3::Z };
    let cases: Vec<(&str, ShapeExpr, Frame)> = vec![
        ("a box in a skewed frame", ShapeExpr::Box { size: V3::new(1.0, 1.0, 1.0) }, skew),
        ("a box in a scaled frame", ShapeExpr::Box { size: V3::new(1.0, 1.0, 1.0) }, scaled),
        ("a box in a flat frame", ShapeExpr::Box { size: V3::new(1.0, 1.0, 1.0) }, flat),
        ("a box placed in a skewed frame", ShapeExpr::Placed(skew, unit.clone()), Frame::WORLD),
        ("a box placed in a scaled frame", ShapeExpr::Placed(scaled, unit.clone()), Frame::WORLD),
    ];
    let mut bad: Vec<String> = Vec::new();
    for (what, shape, frame) in cases {
        match panics(move || Solid::from_shape(&shape, &frame)) {
            Err(e) => bad.push(format!("{what}: panic: {}", e.lines().next().unwrap_or(""))),
            Ok(Err(_)) => {}
            Ok(Ok(s)) => {
                for (i, c) in s.cells.iter().enumerate() {
                    if let Err(e) = check::k1(c) {
                        bad.push(format!("{what}: accepted, and cell {i} is no cell: {e}"));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} failures: {:#?}", bad.len(), bad);
}

/// `Cut` keeps what is below a plane. A plane that is no plane (a normal that is not a unit vector) cannot be obeyed, and
/// "a valid result or a typed error" does not allow for the cut to be left out without a word.
#[test]
fn attack_a_cut_by_no_plane_is_not_passed_over_in_silence() {
    let unit = Arc::new(ShapeExpr::Box { size: V3::new(1.0, 1.0, 1.0) });
    // z <= 0.5, written with a normal of length 2: n·x = d is 2z = 1.
    let cut = ShapeExpr::Cut(unit.clone(), Plane { n: V3::new(0.0, 0.0, 2.0), d: 1.0 });
    match panics(move || Solid::from_shape(&cut, &Frame::WORLD)) {
        Err(e) => panic!("a panic: {e}"),
        Ok(Err(_)) => {}
        Ok(Ok(s)) => assert!(
            (s.volume() - 0.5).abs() < 1e-6,
            "a box cut at half its height by a plane with a normal of length 2 has {} m³: the cut was left out, and no error says so",
            s.volume()
        ),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.3 contact and separate, turned and thin
// ---------------------------------------------------------------------------------------------------------------------

/// A box standing on another, turned in plan: the contact is what the two rectangles share, worked out by clipping one by
/// the four sides of the other.
#[test]
fn attack_contact_of_turned_boxes() {
    let mut rng = Rng(606);
    let mut bad: Vec<String> = Vec::new();
    for case in 0..400 {
        let f = random_frame(&mut rng);
        let (ax, ay, az) = (rng.range(0.5, 3.0), rng.range(0.5, 3.0), rng.range(0.2, 1.0));
        let turn = rng.range(-3.1, 3.1);
        let at = (rng.range(0.0, ax), rng.range(0.0, ay));
        let (bw, bd) = (rng.range(0.3, 2.0), rng.range(0.3, 2.0));
        let g = Frame {
            origin: f.point(V3::new(at.0, at.1, az)),
            x: f.vector(V3::new(turn.cos(), turn.sin(), 0.0)),
            y: f.vector(V3::new(-turn.sin(), turn.cos(), 0.0)),
            z: f.vector(V3::Z),
        };
        let (a, b) = (bx(&f, [0.0; 3], [ax, ay, az]), bx(&g, [0.0; 3], [bw, bd, 0.7]));
        // B's rectangle in A's plan, clipped by A's.
        let corner = |u: f64, v: f64| (at.0 + u * turn.cos() - v * turn.sin(), at.1 + u * turn.sin() + v * turn.cos());
        let mut poly = vec![corner(0.0, 0.0), corner(bw, 0.0), corner(bw, bd), corner(0.0, bd)];
        poly = clip2(&poly, -1.0, 0.0, 0.0);
        poly = clip2(&poly, 1.0, 0.0, -ax);
        poly = clip2(&poly, 0.0, -1.0, 0.0);
        poly = clip2(&poly, 0.0, 1.0, -ay);
        let (expected, _) = integral(&poly, 0.0, 0.0, 1.0);
        let perimeter: f64 = (0..poly.len())
            .map(|i| {
                let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
                ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt()
            })
            .sum();
        if expected < 0.01 {
            continue;
        }
        for (x, y, which) in [(&a, &b, "a,b"), (&b, &a, "b,a")] {
            match contact(x, y) {
                None => bad.push(format!("case {case} ({which}): no contact where {expected} m² are shared")),
                Some(c) => {
                    if (c.area - expected).abs() > perimeter * 4.0 * RES + 1e-9 {
                        bad.push(format!("case {case} ({which}): {} m² for {expected}", c.area));
                    }
                }
            }
            let s = separate(x, y);
            if !matches!(s, Separation::Apart(_)) {
                bad.push(format!("case {case} ({which}): boxes in contact are {s:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{} failures, the first: {:#?}", bad.len(), &bad[..bad.len().min(6)]);
}

/// Two laths a millimetre square, crossing: where one is let into the other by a third of a millimetre or more there is
/// a collision, and the ball in it is half that deep.
#[test]
fn attack_separate_crossing_laths() {
    let mut rng = Rng(42);
    let mut bad: Vec<String> = Vec::new();
    for case in 0..300 {
        let f = random_frame(&mut rng);
        let turn = rng.range(0.3, 2.8);
        let depth = [0.0, 20.0 * RES, 0.0003, 0.0005, 0.001][rng.below(5)];
        let a = bx(&f, [-1.0, -0.0005, 0.0], [1.0, 0.0005, 0.001]);
        let g = Frame {
            origin: f.point(V3::new(rng.range(-0.5, 0.5), 0.0, 0.001 - depth)),
            x: f.vector(V3::new(turn.cos(), turn.sin(), 0.0)),
            y: f.vector(V3::new(-turn.sin(), turn.cos(), 0.0)),
            z: f.vector(V3::Z),
        };
        let b = bx(&g, [-1.0, -0.0005, 0.0], [1.0, 0.0005, 0.001]);
        for (x, y, which) in [(&a, &b, "a,b"), (&b, &a, "b,a")] {
            let s = separate(x, y);
            if let Err(e) = check_separation(x, y, &s) {
                bad.push(format!("case {case} ({which}): {e}"));
            }
            if depth <= 20.0 * RES && !matches!(s, Separation::Apart(_)) {
                bad.push(format!("case {case} ({which}): laths that touch are {s:?}"));
            }
            // The overlap is a rhombic prism 1 mm wide each way and `depth` high.
            if depth >= 0.0003 && !matches!(s, Separation::Overlap { .. }) {
                bad.push(format!("case {case} ({which}): laths let in by {} mm at {turn:.2} rad are {s:?}", depth * 1000.0));
            }
        }
    }
    assert!(bad.is_empty(), "{} failures, the first: {:#?}", bad.len(), &bad[..bad.len().min(6)]);
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.2 rule 2 again, where it matters: a floor or a roof to falls, a ramp meeting a landing
// ---------------------------------------------------------------------------------------------------------------------

/// Two cells side by side under the same planes: a level top and a plane that falls away from it at 0.3 to 3 degrees.
/// Their shared face has the same outline, made of the same triples of planes, so "every cell that makes a vertex from
/// the same three planes gets the same lattice point, in whatever order its operations ran" (5.2 rule 2), and what can
/// still differ, for cells that reach a vertex through *different* planes, is "a lattice step or two".
#[test]
fn attack_neighbours_under_a_low_slope_make_the_same_vertices() {
    let mut rng = Rng(4242);
    let (mut differing, mut wide, mut worst, mut open) = (0, 0, 0.0f64, 0);
    let mut first = String::new();
    let cases = 600;
    for case in 0..cases {
        let f = random_frame(&mut rng);
        let slope = rng.range(0.3f64, 3.0).to_radians();
        // The fall runs along the shared face, give or take half a radian.
        let turn = rng.range(-0.5, 0.5) + if rng.below(2) == 0 { 1.5707963 } else { -1.5707963 };
        let (a, b) = (slope.tan() * turn.cos(), slope.tan() * turn.sin());
        let through = (1.0, rng.range(0.2, 0.8));
        let c = 1.0 - a * through.0 - b * through.1;
        let n = V3::new(-a, -b, 1.0);
        let n = n / n.length();
        let fall = plane_in(&f, [n.x, n.y, n.z], n.z * c);
        let mut left = box_region(&f, [0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).planes;
        let mut right = box_region(&f, [1.0, 0.0, 0.0], [2.0, 1.0, 1.0]).planes;
        left.push(fall);
        right.push(fall);
        for v in [&mut left, &mut right] {
            for i in (1..v.len()).rev() {
                v.swap(i, rng.below(i + 1));
            }
        }
        let (Some(l), Some(r)) = (Cell::from_planes(&left), Cell::from_planes(&right)) else {
            panic!("case {case}: a box under a fall is a cell");
        };
        let shared = plane_in(&f, [1.0, 0.0, 0.0], 1.0);
        let on = |c: &Cell| -> BTreeSet<P3i> {
            c.verts.iter().copied().filter(|v| shared.distance(v.to_v3()).abs() <= T_ON).collect()
        };
        let (vl, vr) = (on(&l), on(&r));
        assert_eq!(vl.len(), 5, "case {case}: the shared face has five corners");
        assert_eq!(vr.len(), 5, "case {case}: the shared face has five corners");
        if vl == vr {
            continue;
        }
        differing += 1;
        let mut apart: f64 = 0.0;
        for v in vl.symmetric_difference(&vr) {
            let other = if vl.contains(v) { &vr } else { &vl };
            let d = other.iter().map(|w| (w.to_v3() - v.to_v3()).length()).fold(f64::MAX, f64::min);
            apart = apart.max(d);
        }
        if apart > T_VTX {
            wide += 1;
        }
        if apart > worst {
            worst = apart;
            first = format!(
                "case {case}, a fall of {:.2}°: {:?} in one cell and {:?} in its neighbour",
                slope.to_degrees(),
                vl.difference(&vr).collect::<Vec<_>>(),
                vr.difference(&vl).collect::<Vec<_>>()
            );
        }
        // The weld does make one skin of them: that is not what fails here.
        let cells = vec![l, r];
        if skin(&cells).map_or(true, |sk| closed_skin(&sk).is_err() || check::k4(&cells, &sk).is_err()) {
            open += 1;
        }
    }
    assert_eq!(
        differing, 0,
        "{differing} of {cases} pairs of neighbours have other vertices on the face they share; in {wide} of them more than \
         T_VTX apart, the worst {:.1} RES ({first}); {open} of their skins are not sound",
        worst / RES
    );
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.3 Path2::offset
// ---------------------------------------------------------------------------------------------------------------------

/// The area of a polygon moved inward by `t` with mitred corners, while no edge vanishes and nothing collides:
/// `A − P·t + t²·Σ tan(θ/2)` over the turning angles θ of its corners (negative at a re-entrant one).
fn inset_area(pts: &[(f64, f64)], t: f64) -> (f64, f64) {
    let n = pts.len();
    let (mut perimeter, mut corners) = (0.0, 0.0);
    // The shortest edge after the move: an edge shrinks by t·(tan(θa/2) + tan(θb/2)).
    let mut shortest = f64::MAX;
    let turn = |i: usize| -> f64 {
        let (p, c, q) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
        let (u, v) = ((c.0 - p.0, c.1 - p.1), (q.0 - c.0, q.1 - c.1));
        (u.0 * v.1 - u.1 * v.0).atan2(u.0 * v.0 + u.1 * v.1)
    };
    for i in 0..n {
        let (c, q) = (pts[i], pts[(i + 1) % n]);
        let len = ((q.0 - c.0).powi(2) + (q.1 - c.1).powi(2)).sqrt();
        perimeter += len;
        corners += (turn(i) / 2.0).tan();
        shortest = shortest.min(len - t * ((turn(i) / 2.0).tan() + (turn((i + 1) % n) / 2.0).tan()));
    }
    (polygon_area(pts) - perimeter * t + t * t * corners, shortest)
}

#[test]
fn attack_offset_of_polygons_by_the_area_formula() {
    let mut rng = Rng(808);
    let mut bad: Vec<String> = Vec::new();
    let mut tried = 0;
    for case in 0..2000 {
        // Corners on two circles in turn: a convex polygon when the radii are equal, a star when they are not.
        let n = 3 + rng.below(9);
        let star = rng.below(2) == 0 && n % 2 == 0 && n >= 6;
        let (r0, r1) = (rng.range(1.0, 5.0), rng.range(0.55, 0.9));
        let start = rng.range(0.0, 6.28);
        let centre = (rng.range(-50.0, 50.0), rng.range(-50.0, 50.0));
        let mut pts: Vec<(f64, f64)> = Vec::new();
        for i in 0..n {
            let a = start + std::f64::consts::TAU * (i as f64 + if star { 0.0 } else { rng.range(-0.25, 0.25) }) / n as f64;
            let r = if star && i % 2 == 1 { r0 * r1 } else { r0 };
            pts.push((centre.0 + r * a.cos(), centre.1 + r * a.sin()));
        }
        let t = rng.range(0.01, 0.25) * if rng.below(2) == 0 { 1.0 } else { -1.0 };
        let (expected, shortest) = inset_area(&pts, t);
        // Leave alone the cases near where an edge vanishes; a star moved outward keeps its shape, and one moved inward
        // does while its edges last (its points are far apart).
        if shortest < 0.01 {
            continue;
        }
        tried += 1;
        // Given clockwise too: "inset(d) on a closed path is offset(d)" whichever way it was drawn.
        let mut given = pts.clone();
        if rng.below(2) == 0 {
            given.reverse();
        }
        let p = closed(&given);
        match panics(move || p.offset(t)) {
            Err(e) => bad.push(format!("case {case}: panic: {}", e.lines().next().unwrap_or(""))),
            Ok(Err(e)) => bad.push(format!("case {case}: {n} corners moved by {t}: refused: {e:?}")),
            Ok(Ok(q)) => {
                let got = path_area(&q);
                if (got - expected).abs() > 1e-6 {
                    bad.push(format!("case {case}: {n} corners moved by {t}: {got} m² for {expected}"));
                }
                if q.pts.len() != n {
                    bad.push(format!("case {case}: {} corners for {n}", q.pts.len()));
                }
            }
        }
    }
    assert!(tried > 1000, "{tried}");
    assert!(bad.is_empty(), "{} failures of {tried}, the first: {:#?}", bad.len(), &bad[..bad.len().min(6)]);
}

/// A U whose arms are 0.4 m apart: moved outward by 0.25 m the arms run into each other, although no edge turns round and
/// no neighbours cross. "E-PATH if the result self-intersects".
#[test]
fn attack_offset_that_collides_far_from_any_corner() {
    let u = closed(&[(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (1.7, 3.0), (1.7, 1.0), (1.3, 1.0), (1.3, 3.0), (0.0, 3.0)]);
    assert!(u.offset(-0.15).is_ok(), "{:?}", u.offset(-0.15));
    let got = u.offset(-0.25);
    assert!(got.is_err(), "the arms of the U overlap by 0.1 m and the path is accepted: {got:?}");
    // And a hole that the contour closes in on: a 2 m square with a 1 m hole, the ring 0.5 m wide, moved in by 0.3 m.
    let mut ring = rect(0.0, 0.0, 2.0, 2.0);
    ring.holes = vec![vec![V2::new(0.5, 0.5), V2::new(0.5, 1.5), V2::new(1.5, 1.5), V2::new(1.5, 0.5)]];
    assert!(ring.offset(0.2).is_ok(), "{:?}", ring.offset(0.2));
    let got = ring.offset(0.3);
    assert!(got.is_err(), "a ring 0.5 m wide moved in by 0.3 m from both sides is accepted: {got:?}");
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.3 booleans of two solids that are nearly the same solid
// ---------------------------------------------------------------------------------------------------------------------

/// The same shape twice, the second moved by a few lattice steps and turned by next to nothing: every plane of one is
/// nearly a plane of the other. Whatever comes back must be a solid, without a panic, and the three results must add up:
/// `vol(A) = vol(A − B) + vol(A ∩ B)` and `vol(A ∪ B) = vol(A) + vol(B) − vol(A ∩ B)`, each to within a film `TOL` thick
/// over the surface.
#[test]
fn attack_booleans_of_two_solids_that_are_nearly_one() {
    let mut rng = Rng(2718);
    let mut bad: Vec<String> = Vec::new();
    let cases: usize = std::env::var("ATTACK_CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(40);
    for case in 0..cases {
        let f = random_frame(&mut rng);
        let shape = match rng.below(4) {
            0 => ShapeExpr::Box { size: V3::new(rng.range(0.2, 3.0), rng.range(0.2, 3.0), rng.range(0.2, 3.0)) },
            1 => ShapeExpr::Cylinder { r: rng.range(0.2, 1.5), h: rng.range(0.2, 2.0), facets: [3u32, 6, 8, 16, 24][rng.below(5)] },
            2 => ShapeExpr::Prism {
                path: Arc::new(closed(&[(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0), (1.0, 2.0), (0.0, 2.0)])),
                h: rng.range(0.2, 2.0),
            },
            _ => {
                let mut p = rect(0.0, 0.0, 2.0, 2.0);
                p.holes = vec![vec![V2::new(0.5, 0.5), V2::new(0.5, 1.5), V2::new(1.5, 1.5), V2::new(1.5, 0.5)]];
                ShapeExpr::Prism { path: Arc::new(p), h: rng.range(0.2, 2.0) }
            }
        };
        // Moved by 0 to 40 steps each way and turned by up to a thousandth of a radian.
        let step = |rng: &mut Rng| -> f64 { (rng.below(81) as f64 - 40.0) * RES * if rng.below(3) == 0 { 0.0 } else { 1.0 } };
        let angle = |rng: &mut Rng| -> f64 { [0.0, 0.0, 1e-9, 1e-7, 1e-6, 1e-5, 1e-4, 1e-3][rng.below(8)] * if rng.below(2) == 0 { 1.0 } else { -1.0 } };
        let nudge = rot(V3::new(step(&mut rng), step(&mut rng), step(&mut rng)), angle(&mut rng), angle(&mut rng), angle(&mut rng));
        let g = f.compose(&nudge);
        let what = format!("case {case}");
        let (sa, sb) = (shape.clone(), shape.clone());
        let run = panics(move || {
            let a = Solid::from_shape(&sa, &f).expect("a shape");
            let b = Solid::from_shape(&sb, &g).expect("the same shape, nudged");
            let (kept, removed) = a.subtract(&b);
            let both = Solid::intersect(&a, &b);
            let either = Solid::union(&a, &b);
            (a, b, kept, removed, both, either)
        });
        let (a, b, kept, removed, both, either) = match run {
            Err(e) => {
                bad.push(format!("{what}: panic: {}", e.lines().next().unwrap_or("")));
                continue;
            }
            Ok(r) => r,
        };
        let surface: f64 = a.cells.iter().map(|c| c.surface_area()).sum();
        let film = surface * TOL;
        if (a.volume() - kept.volume() - both.volume()).abs() > film {
            bad.push(format!("{what}: vol(A) {} is not vol(A − B) {} + vol(A ∩ B) {}", a.volume(), kept.volume(), both.volume()));
        }
        if (removed.volume() - both.volume()).abs() > film {
            bad.push(format!("{what}: removed {} is not the intersection {}", removed.volume(), both.volume()));
        }
        if (either.volume() - a.volume() - b.volume() + both.volume()).abs() > 2.0 * film {
            bad.push(format!("{what}: vol(A ∪ B) {} is not {} + {} − {}", either.volume(), a.volume(), b.volume(), both.volume()));
        }
        // B is A moved by at most 70 steps and turned by at most 2e-3 rad over 4 m: nearly all of A is in both.
        if both.volume() < a.volume() - surface * 0.01 {
            bad.push(format!("{what}: the intersection has {} of {} m³", both.volume(), a.volume()));
        }
        for (name, s) in [("A − B", &kept), ("A ∩ B", &both), ("A ∪ B", &either)] {
            for (i, c) in s.cells.iter().enumerate() {
                if let Err(e) = check::k1(c) {
                    bad.push(format!("{what}: {name}: cell {i}: {e}"));
                }
            }
            if let Err(e) = check::k2(&s.cells) {
                bad.push(format!("{what}: {name}: {e}"));
            }
            let cells = s.cells.clone();
            match panics(move || {
                let settled = settle(cells);
                let sk = skin(&settled.cells);
                (settled, sk)
            }) {
                Err(e) => bad.push(format!("{what}: {name}: settling or skinning panics: {}", e.lines().next().unwrap_or(""))),
                Ok((settled, sk)) => {
                    if let Err(e) = check::k5(&settled.cells) {
                        bad.push(format!("{what}: {name}: after settling: {e}"));
                    }
                    match sk {
                        Err(e) => bad.push(format!("{what}: {name}: no skin: {e}")),
                        Ok(sk) => {
                            if let Err(e) = closed_skin(&sk) {
                                bad.push(format!("{what}: {name}: K3: {e}"));
                            }
                            if (sk.volume() - volume_of(&settled.cells)).abs() > 2.0 * film {
                                bad.push(format!("{what}: {name}: the skin holds {} m³ of {}", sk.volume(), volume_of(&settled.cells)));
                            }
                        }
                    }
                }
            }
        }
        if bad.len() > 200 {
            break;
        }
    }
    let kinds: BTreeMap<String, usize> = bad.iter().fold(BTreeMap::new(), |mut m, b| {
        let key: String = b.splitn(2, ": ").nth(1).unwrap_or("").chars().filter(|c| !c.is_ascii_digit()).take(60).collect();
        *m.entry(key).or_default() += 1;
        m
    });
    assert!(bad.is_empty(), "{} failures {kinds:#?}, the first: {:#?}", bad.len(), &bad[..bad.len().min(8)]);
}

// ---------------------------------------------------------------------------------------------------------------------
// 5.3 the half-open rule of Solid::section and Skin::cut
// ---------------------------------------------------------------------------------------------------------------------

/// A floor 4 by 3 by 0.3 and a wall 4 by 0.2 standing on it. "A cut exactly at a floor's top shows what stands on the
/// floor, once": the wall and not the floor, from above; the floor and not the wall when the plane looks the other way;
/// and the same two or three lattice steps either side, which is the same plane.
#[test]
fn attack_a_cut_at_the_top_of_a_floor() {
    let mut bad: Vec<String> = Vec::new();
    for (name, f) in frames() {
        let floor = block(&f, [0.0, 0.0, 0.0], [4.0, 3.0, 0.3]);
        let wall = block(&f, [0.0, 0.0, 0.3], [4.0, 0.2, 2.7]);
        let (floor_skin, wall_skin) = (skin(&floor.cells).expect("a box"), skin(&wall.cells).expect("a box"));
        for off in [0.0, 2.0 * RES, -2.0 * RES] {
            for up in [true, false] {
                let p = plane_in(&f, [0.0, 0.0, 1.0], 0.3 + off);
                let p = if up { p } else { p.flipped() };
                let (of_floor, of_wall) = if up { (0.0, 0.8) } else { (12.0, 0.0) };
                let what = format!("{name}, {} steps off, looking {}", off / RES, if up { "up" } else { "down" });
                for (body, solid, sk, expected) in [("floor", &floor, &floor_skin, of_floor), ("wall", &wall, &wall_skin, of_wall)] {
                    let section = solid.section(&p).area();
                    if (section - expected).abs() > 1e-4 {
                        bad.push(format!("{what}: the section of the {body} has {section} m² for {expected}"));
                    }
                    let loops = sk.cut(&p);
                    let cut = loops_area(&loops);
                    if (cut - expected).abs() > 1e-4 || loops.len() != usize::from(expected > 0.0) {
                        bad.push(format!("{what}: the cut of the {body} has {} loops of {cut} m² for {expected}", loops.len()));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} failures: {:#?}", bad.len(), bad);
}
