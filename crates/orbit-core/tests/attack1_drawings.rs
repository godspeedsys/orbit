//! Adversarial tests of the drawings track (section 13). Every expected value here is worked out from the sizes of the
//! solids, by code that shares nothing with `draw/`.

mod draw_util;

use std::collections::BTreeMap;

use draw_util::*;
use orbit_base::draw::{Drawing, Pen, Prim2};
use orbit_core::draw::source::{DrawMaterial, DrawModel};
use orbit_core::draw::view::{draw, ElevationSite, View, ViewDef, ViewKind};
use orbit_core::num::{Frame, V2, V3};
use orbit_core::{InstId, MaterialId};

// ---- Random numbers that are the same on every run ----

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    /// 0..n
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn unit(&mut self) -> f64 {
        self.next() as f64 / (1u64 << 31) as f64
    }
}

// ---- Boxes in contact ----

type B3 = ([f64; 3], [f64; 3]);

fn overlap(a: &B3, b: &B3) -> bool {
    (0..3).all(|k| a.0[k] < b.1[k] && b.0[k] < a.1[k])
}

/// Up to `n` boxes with corners on a grid of half a metre, none inside another, many in contact.
fn grid_boxes(rng: &mut Rng, n: usize) -> Vec<B3> {
    let mut out: Vec<B3> = Vec::new();
    for _ in 0..200 {
        if out.len() == n {
            break;
        }
        let lo = [rng.below(4), rng.below(4), rng.below(3)];
        let size = [1 + rng.below(3), 1 + rng.below(3), 1 + rng.below(2)];
        let b: B3 = (
            std::array::from_fn(|k| lo[k] as f64 * 0.5),
            std::array::from_fn(|k| (lo[k] + size[k]) as f64 * 0.5),
        );
        if out.iter().all(|o| !overlap(o, &b)) {
            out.push(b);
        }
    }
    out
}

/// The twelve edges of a box: its ends, the axis it runs along, and the outward normals of the two faces beside it.
fn box_edges(b: &B3) -> Vec<([f64; 3], [f64; 3], usize, [[f64; 3]; 2])> {
    let mut out = Vec::new();
    for along in 0..3 {
        let (s, t) = ((along + 1) % 3, (along + 2) % 3);
        for (hs, ht) in [(false, false), (false, true), (true, false), (true, true)] {
            let end = |high: bool| {
                let mut p = [0.0; 3];
                p[along] = if high { b.1[along] } else { b.0[along] };
                p[s] = if hs { b.1[s] } else { b.0[s] };
                p[t] = if ht { b.1[t] } else { b.0[t] };
                p
            };
            let mut n1 = [0.0; 3];
            n1[s] = if hs { 1.0 } else { -1.0 };
            let mut n2 = [0.0; 3];
            n2[t] = if ht { 1.0 } else { -1.0 };
            out.push((end(false), end(true), along, [n1, n2]));
        }
    }
    out
}

fn v3(p: [f64; 3]) -> V3 {
    V3::new(p[0], p[1], p[2])
}

fn arr(p: V3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// How far a point is from a segment, and where along it the nearest point is.
fn off(p: V2, a: V2, b: V2) -> (f64, f64) {
    let l = (b - a).dot(b - a);
    let t = if l > 0.0 {
        ((p - a).dot(b - a) / l).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((p - a - (b - a) * t).length(), t)
}

/// A scene of boxes, each a body of its own. `same` gives them all one material; otherwise each has its own.
fn scene(frame: Frame, boxes: &[B3], same: bool) -> Fixture {
    let mut f = Fixture::empty(frame);
    for (i, (lo, hi)) in boxes.iter().enumerate() {
        let solid = block(&f.frame, *lo, *hi);
        let material = MaterialId(if same { 100 } else { 100 + i as u128 });
        f.add(
            InstId(i as u128 + 1),
            "solid",
            "object",
            vec![(solid, material)],
        );
    }
    f
}

fn model_of(f: &Fixture) -> DrawModel<'_> {
    let mut m = f.model();
    m.materials = (0..40u128)
        .map(|i| {
            (
                MaterialId(100 + i),
                DrawMaterial {
                    name: format!("m{i}").into(),
                    hatch: orbit_base::draw::Hatch::None,
                    transparent: false,
                },
            )
        })
        .collect();
    m
}

fn lines(d: &Drawing) -> Vec<(Pen, InstId, V2, V2)> {
    d.prims
        .iter()
        .filter_map(|p| match p {
            Prim2::Line { a, b, pen, src } => Some((*pen, *src, *a, *b)),
            _ => None,
        })
        .collect()
}

// ---- Boxes in contact, seen square on: an elevation, or a roof plan ----

/// What is true of a point on the front face of a box, seen along an axis of the grid.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Seen {
    /// Nothing in front of it, on any side of it.
    Yes,
    /// Covered on every side of it.
    No,
    /// On the outline of what is in front.
    Perhaps,
}

struct Square<'a> {
    boxes: &'a [B3],
    /// The axis one looks along: 1 looking north (toward larger y), 2 looking down.
    axis: usize,
}

impl Square<'_> {
    fn across(&self) -> (usize, usize) {
        match self.axis {
            1 => (0, 2),
            _ => (0, 1),
        }
    }

    /// Whether a box has anything nearer to the viewer than a depth.
    fn in_front(&self, b: &B3, p: [f64; 3]) -> bool {
        match self.axis {
            1 => b.0[1] < p[1] - 1e-9,
            _ => b.1[2] > p[2] + 1e-9,
        }
    }

    /// The face of a box that looks at the viewer: the coordinate of its plane.
    fn front(&self, b: &B3) -> f64 {
        match self.axis {
            1 => b.0[1],
            _ => b.1[2],
        }
    }

    fn holds(&self, b: &B3, q: (f64, f64), grown: f64) -> bool {
        let (i, j) = self.across();
        b.0[i] - grown < q.0 && q.0 < b.1[i] + grown && b.0[j] - grown < q.1 && q.1 < b.1[j] + grown
    }

    fn quadrants(&self, p: [f64; 3]) -> [(f64, f64); 4] {
        let (i, j) = self.across();
        let e = 1.0e-3;
        [(-e, -e), (-e, e), (e, -e), (e, e)].map(|(a, b)| (p[i] + a, p[j] + b))
    }

    fn seen(&self, p: [f64; 3]) -> Seen {
        let covered = self.quadrants(p).into_iter().filter(|q| {
            self.boxes
                .iter()
                .any(|b| self.in_front(b, p) && self.holds(b, *q, 0.0))
        });
        match covered.count() {
            0 => Seen::Yes,
            4 => Seen::No,
            _ => Seen::Perhaps,
        }
    }

    /// Whether the front face of another box goes on in the same plane on every side of a point of the front face of
    /// box `own`: Some(true) a seam all round, Some(false) no seam, None in between.
    fn seam(&self, own: usize, p: [f64; 3]) -> Option<bool> {
        let level = self.front(&self.boxes[own]);
        let n = self
            .quadrants(p)
            .into_iter()
            .filter(|q| {
                self.boxes
                    .iter()
                    .any(|b| (self.front(b) - level).abs() < 1e-9 && self.holds(b, *q, 0.0))
            })
            .count();
        // Two of the four are in the box itself.
        match n {
            4 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }

    /// The four edges of the front face of each box, as (box, a, b).
    fn candidates(&self) -> Vec<(usize, [f64; 3], [f64; 3])> {
        let mut out = Vec::new();
        for (i, b) in self.boxes.iter().enumerate() {
            for (a, c, along, _) in box_edges(b) {
                let on_front = match self.axis {
                    1 => a[1] == b.0[1],
                    _ => a[2] == b.1[2],
                };
                if along != self.axis && on_front {
                    out.push((i, a, c));
                }
            }
        }
        out
    }
}

/// Checks a view square to the grid against the boxes. `turn` turns the model and the view together about z.
fn check_square(
    seed: u64,
    boxes: &[B3],
    axis: usize,
    turn: f64,
    same: bool,
) -> Result<[usize; 3], String> {
    let mut judged = [0usize; 3];
    let f = scene(turned(turn), boxes, same);
    let model = model_of(&f);
    let kind = match axis {
        1 => ViewKind::Elevation {
            facing: f.toward(0.0, 1.0),
            site: ElevationSite::Profile,
        },
        _ => ViewKind::RoofPlan,
    };
    let def = unbounded(ViewDef::new(VIEW, "v", kind));
    let view = View::resolve(&model, &def, &metric()).map_err(|e| e.to_string())?;
    let drawing = draw(&model, &def, &metric()).map_err(|e| e.to_string())?;
    let drawn = lines(&drawing);
    let sq = Square { boxes, axis };
    let flat = |p: [f64; 3]| view.project(f.frame.point(v3(p)));
    let what = format!("seed {seed} axis {axis} turn {turn} same {same} boxes {boxes:?}");
    let at = |a: [f64; 3], b: [f64; 3], t: f64| -> [f64; 3] {
        std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
    };
    let candidates = sq.candidates();

    // Whatever is seen of an edge is drawn.
    for (i, a, b) in &candidates {
        for k in 0..25 {
            let p = at(*a, *b, (f64::from(k) + 0.5) / 25.0);
            let must = sq.seen(p) == Seen::Yes && (!same || sq.seam(*i, p) == Some(false));
            judged[0] += usize::from(must);
            if must && !drawn.iter().any(|s| off(flat(p), s.2, s.3).0 < 3e-4) {
                return Err(format!(
                    "box {i}: the edge {a:?} to {b:?} is seen at {p:?} and not drawn; {what}"
                ));
            }
        }
    }
    // Whatever is drawn is an edge that is seen.
    for (pen, src, a, b) in &drawn {
        for k in 0..7 {
            let q = *a + (*b - *a) * ((f64::from(k) + 0.5) / 7.0);
            let is_of = |(i, c, d): &(usize, [f64; 3], [f64; 3])| {
                let (away, t) = off(q, flat(*c), flat(*d));
                let p = at(*c, *d, t);
                away < 3e-4 && sq.seen(p) != Seen::No && (!same || sq.seam(*i, p) != Some(true))
            };
            if !candidates.iter().any(is_of) {
                return Err(format!(
                    "{pen:?} of #{} from {a:?} to {b:?} is not an edge that is seen at {q:?}; {what}",
                    src.0
                ));
            }
        }
        // Outline just when one side of it is covered by nothing.
        let mid = (*a + *b) / 2.0;
        let length = (*b - *a).length();
        if length < 0.02 {
            continue;
        }
        let along = (*b - *a) / length;
        let all_edges = boxes.iter().flat_map(box_edges);
        let crowded = all_edges
            .map(|(c, d, _, _)| off(mid, flat(c), flat(d)).0)
            .any(|away| away > 5e-6 && away < 7e-3);
        if crowded {
            continue;
        }
        let p = &view.projection;
        let covered = |side: f64, grown: f64| {
            let q = mid + along.perp() * side;
            let local = arr(f.frame.local_point(p.origin + p.x * q.x + p.y * q.y));
            let (i, j) = sq.across();
            boxes.iter().any(|b| sq.holds(b, (local[i], local[j]), grown))
        };
        let sides = [0.004, -0.004].map(|s| (covered(s, -0.001), covered(s, 0.001)));
        let expected = if sides.iter().all(|(sure, _)| *sure) {
            Some(Pen::Medium)
        } else if sides.iter().any(|(_, perhaps)| !perhaps) {
            Some(Pen::Outline)
        } else {
            None
        };
        judged[1] += 1;
        judged[2] += usize::from(expected.is_some());
        if expected.is_some_and(|e| e != *pen) {
            return Err(format!(
                "the line from {a:?} to {b:?} of #{} is {pen:?} and should be {expected:?}; {what}",
                src.0
            ));
        }
    }
    Ok(judged)
}

fn sweep_square(axis: usize, turn: f64, same: bool, cases: u64) {
    let mut failures = Vec::new();
    let mut judged = [0usize; 3];
    for seed in 0..cases {
        let mut rng = Rng(seed * 7919 + 17);
        let n = 2 + rng.below(5) as usize;
        let boxes = grid_boxes(&mut rng, n);
        match check_square(seed, &boxes, axis, turn, same) {
            Ok(n) => (0..3).for_each(|k| judged[k] += n[k]),
            Err(e) => failures.push(e),
        }
    }
    println!("axis {axis} turn {turn} same {same}: judged {judged:?}");
    // The test has teeth only if it judges: points that must be drawn, lines drawn, and pens.
    assert!(judged.iter().all(|n| *n > 8 * cases as usize), "{judged:?}");
    assert!(
        failures.is_empty(),
        "{} of {cases} scenes are wrong; the first: {}",
        failures.len(),
        failures[0]
    );
}

#[test]
fn boxes_in_contact_of_different_materials_in_elevation() {
    sweep_square(1, 0.0, false, 150);
}

#[test]
fn boxes_in_contact_of_different_materials_in_elevation_turned() {
    sweep_square(1, 30.0, false, 150);
    sweep_square(1, 201.7, false, 60);
}

#[test]
fn boxes_in_contact_of_different_materials_from_above() {
    sweep_square(2, 0.0, false, 150);
    sweep_square(2, 30.0, false, 100);
}

#[test]
fn boxes_in_contact_of_one_material_in_elevation() {
    sweep_square(1, 0.0, true, 150);
    sweep_square(1, 30.0, true, 100);
}

#[test]
fn boxes_in_contact_of_one_material_from_above() {
    sweep_square(2, 0.0, true, 150);
    sweep_square(2, 30.0, true, 100);
}

// ---- Boxes in contact, seen at a slant ----

/// Whether the open ray from `p` along `w` passes through the inside of a box. `w` has no component near zero.
fn enters(b: &B3, p: [f64; 3], w: [f64; 3]) -> bool {
    let eps = 1.0e-7;
    let (mut from, mut to) = (0.0f64, f64::INFINITY);
    for k in 0..3 {
        let (l, h) = (b.0[k] + eps, b.1[k] - eps);
        let (s, t) = ((l - p[k]) / w[k], (h - p[k]) / w[k]);
        from = from.max(s.min(t));
        to = to.min(s.max(t));
    }
    to > from + 1.0e-6
}

/// Whether the whole line through `p` along `w` meets a box grown by `grown`.
fn line_meets(b: &B3, p: [f64; 3], w: [f64; 3], grown: f64) -> bool {
    let (mut from, mut to) = (f64::NEG_INFINITY, f64::INFINITY);
    for k in 0..3 {
        let (l, h) = (b.0[k] - grown, b.1[k] + grown);
        let (s, t) = ((l - p[k]) / w[k], (h - p[k]) / w[k]);
        from = from.max(s.min(t));
        to = to.min(s.max(t));
    }
    to > from
}

/// A frame turned about all three axes.
fn tumbled(angles: [f64; 3]) -> Frame {
    let rot = |v: V3, axis: usize, degrees: f64| {
        let (s, c) = degrees.to_radians().sin_cos();
        match axis {
            0 => V3::new(v.x, c * v.y - s * v.z, s * v.y + c * v.z),
            1 => V3::new(c * v.x + s * v.z, v.y, -s * v.x + c * v.z),
            _ => V3::new(c * v.x - s * v.y, s * v.x + c * v.y, v.z),
        }
    };
    let t = |v: V3| rot(rot(rot(v, 2, angles[0]), 1, angles[1]), 0, angles[2]);
    Frame {
        origin: V3::ZERO,
        x: t(V3::X),
        y: t(V3::Y),
        z: t(V3::Z),
    }
}

fn check_slant(seed: u64, boxes: &[B3], frame: Frame) -> Result<[usize; 3], String> {
    let mut judged = [0usize; 3];
    let f = scene(frame, boxes, false);
    let model = model_of(&f);
    let kind = ViewKind::Elevation {
        facing: V2::new(0.0, 1.0),
        site: ElevationSite::Profile,
    };
    let def = unbounded(ViewDef::new(VIEW, "v", kind));
    let view = View::resolve(&model, &def, &metric()).map_err(|e| e.to_string())?;
    let drawing = draw(&model, &def, &metric()).map_err(|e| e.to_string())?;
    let drawn = lines(&drawing);
    let w = arr(frame.local_vector(V3::new(0.0, -1.0, 0.0)));
    let flat = |p: [f64; 3]| view.project(frame.point(v3(p)));
    let what = format!("seed {seed} toward {w:?} boxes {boxes:?}");
    let at = |a: [f64; 3], b: [f64; 3], t: f64| -> [f64; 3] {
        std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
    };
    let hidden = |p: [f64; 3]| boxes.iter().any(|b| enters(b, p, w));
    // Some(seen) where it is the same 2 mm to either side along the edge.
    let seen = |a: [f64; 3], b: [f64; 3], t: f64| -> Option<bool> {
        let length = (v3(b) - v3(a)).length();
        let d = 0.002 / length;
        let here = hidden(at(a, b, t));
        let same = [t - d, t + d]
            .into_iter()
            .all(|u| (0.0..=1.0).contains(&u) && hidden(at(a, b, u)) == here);
        same.then_some(!here)
    };
    let edges: Vec<([f64; 3], [f64; 3])> = boxes
        .iter()
        .flat_map(box_edges)
        .filter(|(_, _, _, n)| n.iter().any(|n| dot(*n, w) > 0.0))
        .map(|(a, b, _, _)| (a, b))
        .collect();

    for (a, b) in &edges {
        for k in 0..25 {
            let t = (f64::from(k) + 0.5) / 25.0;
            let p = at(*a, *b, t);
            judged[0] += usize::from(seen(*a, *b, t) == Some(true));
            if seen(*a, *b, t) == Some(true)
                && !drawn.iter().any(|s| off(flat(p), s.2, s.3).0 < 3e-4)
            {
                return Err(format!(
                    "the edge {a:?} to {b:?} is seen at {p:?} and not drawn; {what}"
                ));
            }
        }
    }
    for (pen, src, a, b) in &drawn {
        for k in 0..7 {
            let q = *a + (*b - *a) * ((f64::from(k) + 0.5) / 7.0);
            let is_of = |(c, d): &([f64; 3], [f64; 3])| {
                let (away, t) = off(q, flat(*c), flat(*d));
                away < 3e-4 && seen(*c, *d, t) != Some(false)
            };
            if !edges.iter().any(is_of) {
                return Err(format!(
                    "{pen:?} of #{} from {a:?} to {b:?} is not an edge that is seen at {q:?}; {what}",
                    src.0
                ));
            }
        }
        let mid = (*a + *b) / 2.0;
        let length = (*b - *a).length();
        if length < 0.02 {
            continue;
        }
        let along = (*b - *a) / length;
        let all_edges = boxes.iter().flat_map(box_edges);
        let crowded = all_edges
            .map(|(c, d, _, _)| off(mid, flat(c), flat(d)).0)
            .any(|away| away > 5e-6 && away < 7e-3);
        if crowded {
            continue;
        }
        let p = &view.projection;
        let covered = |side: f64, grown: f64| {
            let q = mid + along.perp() * side;
            let local = arr(frame.local_point(p.origin + p.x * q.x + p.y * q.y));
            boxes.iter().any(|b| line_meets(b, local, w, grown))
        };
        let sides = [0.004, -0.004].map(|s| (covered(s, -0.001), covered(s, 0.001)));
        let expected = if sides.iter().all(|(sure, _)| *sure) {
            Some(Pen::Medium)
        } else if sides.iter().any(|(_, perhaps)| !perhaps) {
            Some(Pen::Outline)
        } else {
            None
        };
        judged[1] += 1;
        judged[2] += usize::from(expected.is_some());
        if expected.is_some_and(|e| e != *pen) {
            return Err(format!(
                "the line from {a:?} to {b:?} of #{} is {pen:?} and should be {expected:?}; {what}",
                src.0
            ));
        }
    }
    Ok(judged)
}

#[test]
fn boxes_in_contact_seen_at_a_slant() {
    let mut failures = Vec::new();
    let mut judged = [0usize; 3];
    let mut done = 0;
    for seed in 0..400u64 {
        let mut rng = Rng(seed * 104729 + 5);
        let angles = [0, 1, 2].map(|_| rng.unit() * 360.0 - 180.0);
        let frame = tumbled(angles);
        let w = arr(frame.local_vector(V3::new(0.0, -1.0, 0.0)));
        // No face is seen nearly edge on.
        if w.iter().any(|c| c.abs() < 0.15) {
            continue;
        }
        let n = 2 + rng.below(5) as usize;
        let boxes = grid_boxes(&mut rng, n);
        done += 1;
        match check_slant(seed, &boxes, frame) {
            Ok(n) => (0..3).for_each(|k| judged[k] += n[k]),
            Err(e) => failures.push(e),
        }
    }
    println!("slant: {done} scenes, judged {judged:?}");
    assert!(done > 100, "{done}");
    assert!(judged.iter().all(|n| *n > 8 * done), "{judged:?}");
    assert!(
        failures.is_empty(),
        "{} of {done} scenes are wrong; the first: {}",
        failures.len(),
        failures[0]
    );
}

// ---- Dimensions of random plans of walls (13.7, and what D1 asks of a Dim, 13.10) ----

use orbit_base::draw::Feature;
use orbit_base::units::{UnitPolicy, UnitSystem};
use orbit_core::draw::dims::{chains, close as close_run, Segment};
use orbit_core::draw::view::Measure;
use orbit_core::num::{T_IN, T_ON};

/// Exterior walls.
const T: f64 = 0.3;
/// Partitions.
const P: f64 = 0.1;

/// A rectangle of walls, with partitions from the south wall to the north wall and doors in any of them.
#[derive(Debug)]
struct House {
    w: f64,
    h: f64,
    /// the west faces of the partitions
    parts: Vec<f64>,
    /// (number, host, from, to) along the host: 1 south, 2 east, 3 north, 4 west, 10 and up the partitions
    holes: Vec<(u128, u128, f64, f64)>,
}

impl House {
    fn random(rng: &mut Rng, step: f64) -> House {
        let snap = |v: f64| (v / step).round() * step;
        let w = snap(6.0 + rng.unit() * 8.0);
        let h = snap(4.0 + rng.unit() * 5.0);
        let mut parts = Vec::new();
        let mut x = T;
        for _ in 0..rng.below(4) {
            x = snap(x + 1.2 + rng.unit() * 3.0);
            if x + P + 1.2 > w - T {
                break;
            }
            parts.push(x);
            x += P;
        }
        let mut holes = Vec::new();
        let mut n = 20;
        let mut bays = Vec::new();
        let mut left = T;
        for p in parts.iter().chain([&(w - T)]) {
            bays.push((left, *p));
            left = p + P;
        }
        for host in [1u128, 3] {
            for (l, r) in &bays {
                let room = r - l - 0.8;
                if rng.below(3) == 0 || room < 0.7 {
                    continue;
                }
                let width = snap(0.6 + rng.unit() * (room - 0.6).min(1.4));
                let a = snap(l + 0.4 + rng.unit() * (room - width));
                holes.push((n, host, a, a + width));
                n += 1;
            }
        }
        let hosts = [4u128, 2]
            .into_iter()
            .chain((0..parts.len()).map(|i| 10 + i as u128));
        for host in hosts {
            let (mut from, hi) = (T + 0.4, h - T - 0.4);
            for _ in 0..rng.below(3) {
                let width = snap(0.6 + rng.unit() * 0.9);
                let a = snap(from + rng.unit());
                if a + width > hi {
                    break;
                }
                holes.push((n, host, a, a + width));
                n += 1;
                from = a + width + 0.4;
            }
        }
        House { w, h, parts, holes }
    }

    fn fixture(&self, frame: Frame) -> Fixture {
        let (w, h) = (self.w, self.h);
        let mut ws = vec![
            (1u128, [0.0, 0.0, w, T]),
            (2, [w - T, T, w, h]),
            (3, [0.0, h - T, w - T, h]),
            (4, [0.0, T, T, h - T]),
        ];
        for (i, p) in self.parts.iter().enumerate() {
            ws.push((10 + i as u128, [*p, T, p + P, h - T]));
        }
        let holes: Vec<Hole> = self
            .holes
            .iter()
            .map(|(n, host, a, b)| match host {
                1 => hole(*n, 1, [*a, 0.0, *b, T], (0.0, 1.0)),
                2 => hole(*n, 2, [w - T, *a, w, *b], (-1.0, 0.0)),
                3 => hole(*n, 3, [*a, h - T, *b, h], (0.0, -1.0)),
                4 => hole(*n, 4, [0.0, *a, T, *b], (1.0, 0.0)),
                k => {
                    let p = self.parts[(*k - 10) as usize];
                    hole(*n, *k, [p, *a, p + P, *b], (1.0, 0.0))
                }
            })
            .collect();
        walls(frame, &ws, &holes)
    }

    /// Where a dimension through the holes of a host stops: at their jambs, or at their centres.
    fn stops(&self, host: u128, measure: Measure) -> Vec<f64> {
        let of = self.holes.iter().filter(|o| o.1 == host);
        let mut out: Vec<f64> = match measure {
            Measure::Edges => of.flat_map(|o| [o.2, o.3]).collect(),
            Measure::Centres => of.map(|o| (o.2 + o.3) / 2.0).collect(),
        };
        out.sort_by(f64::total_cmp);
        out
    }
}

/// One `Dim`, in the frame the house was built in.
#[derive(Clone, Debug)]
struct Read {
    /// 0 along x, 1 along y
    along: usize,
    /// where its line is, across
    line: f64,
    /// the two witness points: along, across
    ends: [(f64, f64); 2],
    quanta: i64,
    text: String,
    chain: Option<(u32, u32, Option<u32>)>,
    index: u32,
    features: (Feature, Feature),
}

struct Dimensioned {
    dims: Vec<Read>,
    unlocated: Vec<InstId>,
    scale: f64,
}

fn dimensioned(f: &Fixture, def: &ViewDef, units: &UnitPolicy) -> Result<Dimensioned, String> {
    let model = f.model();
    let drawn = draw(&model, def, units).map_err(|e| e.to_string())?;
    let view = View::resolve(&model, def, units).map_err(|e| e.to_string())?;
    let made = chains(&model, def, &view, &drawn, units);
    let (x, y, origin) = (f.frame.x.xy(), f.frame.y.xy(), f.frame.origin.xy());
    let mut dims = Vec::new();
    for (i, p) in made.prims.iter().enumerate() {
        let Prim2::Dim {
            a,
            b,
            ends,
            axis,
            line,
            values,
            chain,
            ..
        } = p
        else {
            continue;
        };
        let axis = axis.xy();
        let (along, u, v) = if axis.dot(x).abs() > 1.0 - 1e-6 {
            (0, x, y)
        } else if axis.dot(y).abs() > 1.0 - 1e-6 {
            (1, y, x)
        } else {
            return Err(format!("a dimension along {axis:?}, which no wall is"));
        };
        let left = axis.perp() * (line / 1000.0 / view.scale);
        let value = values.first().ok_or("a dimension without a value")?;
        if values.len() != 1 + usize::from(units.secondary.is_some()) {
            return Err(format!("{} values", values.len()));
        }
        dims.push(Read {
            along,
            line: v.dot(*a + left - origin),
            ends: [*a, *b].map(|p| (u.dot(p - origin), v.dot(p - origin))),
            quanta: value.quanta,
            text: value.text.clone(),
            chain: *chain,
            index: (drawn.prims.len() + i) as u32,
            features: ends.clone(),
        });
    }
    Ok(Dimensioned {
        dims,
        unlocated: made.unlocated,
        scale: view.scale,
    })
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// 13.9, written out again: whole millimetres, or feet, inches and a reduced fraction of sixteenths.
fn printed(n: i64, system: UnitSystem) -> String {
    if system == UnitSystem::Metric {
        return n.to_string();
    }
    let (feet, rest) = (n / 192, n % 192);
    let (inches, part) = (rest / 16, rest % 16);
    if part == 0 {
        format!("{feet}'-{inches}\"")
    } else {
        let g = gcd(part, 16);
        format!("{feet}'-{inches} {}/{}\"", part / g, 16 / g)
    }
}

fn quantum(system: UnitSystem) -> f64 {
    match system {
        UnitSystem::Metric => 0.001,
        UnitSystem::Imperial => 0.0254 / 16.0,
    }
}

/// 13.7: `N = floor((|L| + T_ON) / q + 1/2)`.
fn rounded(length: f64, system: UnitSystem) -> i64 {
    ((length.abs() + T_ON) / quantum(system) + 0.5).floor() as i64
}

/// 13.7 says two things of a run that has walls: "an opening's segment prints the `rough_width` its schedule row prints",
/// and "every printed segment is then within one quantum of the truth", which 13.10 has the checker hold every chain to. A
/// wall 5 m long with two doors 750 mm wide, 1 m from either end, in sixteenths of an inch (1.5875 mm): the walls are
/// 629.92, 944.88 and 629.92, the doors 472.44 each, the whole 3149.61. Alone they round to 630, 472, 945, 472, 630, which
/// is 3149 under 3150, so one segment has to grow. Every wall was rounded up already: one that grew would be 1.08 or 1.12
/// sixteenths off. So "no wall segment qualifies", and the later door gives: 473 is 0.56 off. It then prints a sixteenth
/// more than its schedule row and its twin.
#[test]
fn a_door_gives_where_every_wall_would_be_more_than_a_quantum_off() {
    let wall = |metres: f64| Segment {
        metres,
        opening: false,
    };
    let door = |metres: f64| Segment {
        metres,
        opening: true,
    };
    let by = imperial().primary;
    let run = [wall(1.0), door(0.75), wall(1.5), door(0.75), wall(1.0)];
    let total = rounded(5.0, UnitSystem::Imperial);
    assert_eq!(total, 3150);
    let off = |n: i64, s: &Segment| (n as f64 - s.metres / quantum(UnitSystem::Imperial)).abs();
    let alone: Vec<i64> = run.iter().map(|s| rounded(s.metres, UnitSystem::Imperial)).collect();
    assert_eq!(alone, [630, 472, 945, 472, 630]);
    for (n, s) in alone.iter().zip(&run).filter(|(_, s)| !s.opening) {
        assert!(off(n + 1, s) > 1.0, "a wall that could have grown");
    }
    let got = close_run(&run, total, &by);
    assert_eq!(got, [630, 472, 945, 473, 630]);
    assert!(got.iter().zip(&run).all(|(n, s)| off(*n, s) < 1.0));
}

/// The same on a plan: the south wall of a house 5 m long, read off the tier of its openings.
#[test]
fn two_equal_doors_may_differ_by_a_quantum_on_the_plan() {
    let house = House {
        w: 5.0,
        h: 4.0,
        parts: Vec::new(),
        holes: vec![(20, 1, 1.0, 1.75), (21, 1, 3.25, 4.0)],
    };
    let f = house.fixture(Frame::WORLD);
    let made = dimensioned(&f, &f.plan_at(1.2), &imperial()).unwrap();
    let mut doors: Vec<&Read> = made
        .dims
        .iter()
        .filter(|d| d.along == 0 && d.line < 0.0 && ((d.ends[1].0 - d.ends[0].0).abs() - 0.75).abs() < 1e-4)
        .collect();
    doors.sort_by(|a, b| a.ends[0].0.total_cmp(&b.ends[0].0));
    let texts: Vec<&str> = doors.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(texts, ["2'-5 1/2\"", "2'-5 9/16\""]);
}

/// The stations of a run, from one end to the other, and its members in that order.
fn run_of<'a>(dims: &'a [Read], id: u32, parent: Option<u32>) -> (Vec<f64>, Vec<&'a Read>) {
    let mut members: Vec<&Read> = dims
        .iter()
        .filter(|d| d.chain.is_some_and(|c| c.0 == id && c.2 == parent))
        .collect();
    members.sort_by_key(|d| d.chain.map(|c| c.1));
    let mut stations: Vec<f64> = members.first().map(|d| d.ends[0].0).into_iter().collect();
    stations.extend(members.iter().map(|d| d.ends[1].0));
    (stations, members)
}

fn same(a: &[f64], b: &[f64]) -> bool {
    let near = |(x, y): (&f64, &f64)| (x - y).abs() < 1.0e-4;
    let forward = a.len() == b.len() && a.iter().zip(b).all(near);
    forward || (a.len() == b.len() && a.iter().rev().zip(b).all(near))
}

fn check_house(house: &House, frame: Frame, units: &UnitPolicy, measure: Measure) -> Result<usize, String> {
    let f = house.fixture(frame);
    let mut def = f.plan_at(1.2);
    def.measure = Some(measure);
    let made = dimensioned(&f, &def, units)?;
    let system = units.primary.system;
    let q = quantum(system);
    let (w, h) = (house.w, house.h);

    // What a dimension may end on, along x and along y.
    let mut known = [vec![0.0, T, w - T, w], vec![0.0, T, h - T, h]];
    known[0].extend(house.parts.iter().flat_map(|p| [*p, p + P]));
    for (_, host, a, b) in &house.holes {
        let axis = usize::from(matches!(host, 2 | 4) || *host >= 10);
        known[axis].extend([*a, *b, (a + b) / 2.0]);
    }
    let snapped = |along: usize, s: f64| {
        let of = known[along].iter().copied();
        of.min_by(|a, b| (a - s).abs().total_cmp(&(b - s).abs()))
            .filter(|k| (k - s).abs() <= 3.0 * T_IN)
    };

    for d in &made.dims {
        if d.text != printed(d.quanta, system) {
            return Err(format!("{} quanta are printed as {}", d.quanta, d.text));
        }
        let (Some(from), Some(to)) = (snapped(d.along, d.ends[0].0), snapped(d.along, d.ends[1].0))
        else {
            return Err(format!("{d:?} ends where there is no face, jamb or centre"));
        };
        let off = (d.quanta as f64 * q - (to - from).abs()).abs();
        let allowed = match d.chain {
            // "Within one quantum for a member of a chain."
            Some(_) => q + T_IN,
            None => q / 2.0 + T_IN,
        };
        if off > allowed {
            return Err(format!("{} for {} m: {d:?}", d.text, (to - from).abs()));
        }
        // A wall that stands square to its dimension has a face there: nothing here needs a nominal point.
        for feature in [&d.features.0, &d.features.1] {
            let is_plain = |f: &Feature| matches!(f, Feature::Face(_) | Feature::Vertex(..));
            let ok = match feature {
                Feature::Mid(a, b) => measure == Measure::Centres && is_plain(a) && is_plain(b),
                other => is_plain(other),
            };
            if !ok {
                return Err(format!("{d:?} ends on {feature:?}"));
            }
        }
    }

    // Every run sums to its parent, or to its own length when it has none.
    let mut ids: Vec<(u32, Option<u32>)> = made
        .dims
        .iter()
        .filter_map(|d| d.chain.map(|c| (c.0, c.2)))
        .collect();
    ids.sort();
    ids.dedup();
    let mut runs: Vec<(usize, f64, Vec<f64>)> = Vec::new();
    for (id, parent) in &ids {
        let (stations, members) = run_of(&made.dims, *id, *parent);
        for pair in members.windows(2) {
            if (pair[0].ends[1].0 - pair[1].ends[0].0).abs() > 1.0e-6 {
                return Err(format!("a gap in chain {id}: {pair:?}"));
            }
            if (pair[0].line - pair[1].line).abs() > 1.0e-6 {
                return Err(format!("chain {id} is not one line: {pair:?}"));
            }
        }
        let sum: i64 = members.iter().map(|d| d.quanta).sum();
        let (first, last) = (stations[0], stations[stations.len() - 1]);
        match parent {
            Some(p) => {
                let Some(over) = made.dims.iter().find(|d| d.index == *p) else {
                    return Err(format!("chain {id} names {p}, which is no dimension"));
                };
                if sum != over.quanta {
                    return Err(format!("chain {id} sums to {sum} under {}", over.quanta));
                }
                if !same(&[first, last], &[over.ends[0].0, over.ends[1].0]) {
                    return Err(format!("chain {id} from {first} to {last} is under {over:?}"));
                }
            }
            None => {
                let (Some(a), Some(b)) = (snapped(members[0].along, first), snapped(members[0].along, last))
                else {
                    return Err("an end".into());
                };
                let whole = (sum as f64 * q - (b - a).abs()).abs();
                if whole > q / 2.0 + T_IN {
                    return Err(format!("chain {id} sums to {sum} quanta over {} m", (b - a).abs()));
                }
            }
        }
        runs.push((members[0].along, members[0].line, stations));
    }
    for d in made.dims.iter().filter(|d| d.chain.is_none()) {
        runs.push((d.along, d.line, vec![d.ends[0].0, d.ends[1].0]));
    }

    // The tiers of the four sides, from the building outward.
    let sides: [(&str, usize, u128, f64, f64); 4] = [
        ("south", 0, 1, 0.0, -1.0),
        ("north", 0, 3, h, 1.0),
        ("west", 1, 4, 0.0, -1.0),
        ("east", 1, 2, w, 1.0),
    ];
    let paper = |mm: f64| mm / 1000.0 / made.scale;
    for (name, along, host, edge, out) in sides {
        let mut tiers: Vec<&(usize, f64, Vec<f64>)> = runs
            .iter()
            .filter(|r| r.0 == along && (r.1 - edge) * out > 0.0)
            .collect();
        tiers.sort_by(|a, b| ((a.1 - edge) * out).total_cmp(&((b.1 - edge) * out)));
        let length = [w, h][along];
        let mut expected = vec![vec![0.0, length]];
        let stops = house.stops(host, measure);
        if !stops.is_empty() {
            let mut inner = vec![0.0];
            inner.extend(stops);
            inner.push(length);
            expected.insert(0, inner);
        }
        let got: Vec<&Vec<f64>> = tiers.iter().map(|t| &t.2).collect();
        let agree = got.len() == expected.len() && got.iter().zip(&expected).all(|(g, e)| same(g, e));
        if !agree {
            return Err(format!("the {name} side has {got:?} for {expected:?}"));
        }
        // "Tiers are 8 mm apart on paper, the first 12 mm from the outermost building geometry on that side."
        let first = (tiers[0].1 - edge) * out;
        // The doors of these houses have no symbols, so the walls are all there is.
        if (first - paper(12.0)).abs() > 1.0e-6 {
            return Err(format!("the first tier of the {name} side is {first} m out"));
        }
        for pair in tiers.windows(2) {
            let apart = (pair[1].1 - pair[0].1) * out;
            if (apart - paper(8.0)).abs() > 1.0e-6 {
                return Err(format!("two tiers of the {name} side are {apart} m apart"));
            }
        }
    }

    // Through the building: "from inside face to inside face of the exterior members, through both faces of everything
    // it crosses", and beside the walls it measures, not through their doors.
    if !house.parts.is_empty() {
        let mut expected = vec![T];
        expected.extend(house.parts.iter().flat_map(|p| [*p, p + P]));
        expected.push(w - T);
        let inside = |r: &&(usize, f64, Vec<f64>)| r.0 == 0 && r.1 > T && r.1 < h - T;
        let Some(across) = runs.iter().filter(inside).find(|r| same(&r.2, &expected)) else {
            let got: Vec<_> = runs.iter().filter(inside).collect();
            return Err(format!("no chain through {expected:?}: {got:?}"));
        };
        let _ = across;
    }
    // Along each partition with doors: "from its end faces through the jambs or centres of its openings".
    for (i, _) in house.parts.iter().enumerate() {
        let stops = house.stops(10 + i as u128, measure);
        if stops.is_empty() {
            continue;
        }
        let mut expected = vec![T];
        expected.extend(stops);
        expected.push(h - T);
        let inside = |r: &&(usize, f64, Vec<f64>)| r.0 == 1 && r.1 > T && r.1 < w - T;
        if !runs.iter().filter(inside).any(|r| same(&r.2, &expected)) {
            let got: Vec<_> = runs.iter().filter(inside).collect();
            return Err(format!("no chain along partition {i} through {expected:?}: {got:?}"));
        }
    }
    if !made.unlocated.is_empty() {
        return Err(format!("left unlocated: {:?}", made.unlocated));
    }
    Ok(made.dims.len())
}

fn placed(rng: &mut Rng) -> Frame {
    let degrees = match rng.below(4) {
        0 => 0.0,
        1 => 90.0,
        2 => 30.0,
        _ => rng.unit() * 88.0 - 44.0,
    };
    let (s, c) = degrees.to_radians().sin_cos();
    Frame {
        origin: V3::new(rng.unit() * 80.0 - 40.0, rng.unit() * 80.0 - 40.0, 0.0),
        x: V3::new(c, s, 0.0),
        y: V3::new(-s, c, 0.0),
        z: V3::Z,
    }
}

fn sweep_houses(measure: Measure, cases: u64) {
    let mut failures = Vec::new();
    let mut count = 0;
    for seed in 0..cases {
        let mut rng = Rng(seed * 2_654_435_761 + 99);
        let step = if rng.below(2) == 0 { 0.001 } else { 0.0254 / 32.0 };
        let house = House::random(&mut rng, step);
        let frame = placed(&mut rng);
        for units in [metric(), imperial()] {
            match check_house(&house, frame, &units, measure) {
                Ok(n) => count += n,
                Err(e) => failures.push(format!("seed {seed} {:?}: {e}\n  {house:?}\n  {frame:?}", units.primary.system)),
            }
        }
    }
    println!("{measure:?}: {count} dimensions checked");
    assert!(count > 10 * cases as usize, "{count}");
    assert!(
        failures.is_empty(),
        "{} of {} are wrong; the first:\n{}",
        failures.len(),
        2 * cases,
        failures[0]
    );
}

#[test]
fn random_houses_are_dimensioned_to_their_jambs() {
    sweep_houses(Measure::Edges, 200);
}

#[test]
fn random_houses_are_dimensioned_to_their_centres() {
    sweep_houses(Measure::Centres, 200);
}

// ---- Where the witness lines stand (13.10: "the two witness points are where the projection puts the two features") ----

use orbit_base::bundle::{CellAddr, FaceAddr};

/// How far a point of the plan is from a face of a final cell, seen from above.
fn off_face(model: &DrawModel, addr: &FaceAddr, p: V2) -> Option<f64> {
    let FaceAddr(CellAddr::Body(b, c), f) = addr else {
        return None;
    };
    let cell = model.bodies.get(*b as usize)?.cells.get(*c as usize)?;
    let (face, _) = cell.sides().nth(usize::from(*f))?;
    let ring: Vec<V2> = cell.ring(face).map(|v| v.to_v3().xy()).collect();
    let pairs = ring.iter().zip(ring.iter().cycle().skip(1));
    pairs.map(|(a, b)| off(p, *a, *b).0).min_by(f64::total_cmp)
}

/// Every end of every dimension of a plan that names a face, with how far its witness point is from that face.
fn witnesses(f: &Fixture, def: &ViewDef) -> Vec<(V2, FaceAddr, f64)> {
    let model = f.model();
    let drawn = draw(&model, def, &metric()).expect("a drawing");
    let view = View::resolve(&model, def, &metric()).expect("a view");
    let made = chains(&model, def, &view, &drawn, &metric());
    let mut out = Vec::new();
    for p in &made.prims {
        let Prim2::Dim { a, b, ends, .. } = p else {
            continue;
        };
        for (at, feature) in [(a, &ends.0), (b, &ends.1)] {
            if let Feature::Face(addr) = feature {
                let away = off_face(&model, addr, *at).expect("the face is in the model");
                out.push((*at, *addr, away));
            }
        }
    }
    out
}

/// Of every dimension of random houses: an end that names a face stands on that face, seen from above.
#[test]
fn witness_points_stand_on_the_faces_they_name() {
    let mut failures = Vec::new();
    let mut count = 0;
    for seed in 0..200u64 {
        let mut rng = Rng(seed * 2_654_435_761 + 99);
        let house = House::random(&mut rng, 0.001);
        let f = house.fixture(placed(&mut rng));
        let found = witnesses(&f, &f.plan_at(1.2));
        count += found.len();
        if let Some((at, addr, away)) = found.iter().find(|w| w.2 > 0.001) {
            let at = f.frame.local_point(at.with_z(0.0));
            failures.push(format!(
                "seed {seed}: the witness point at ({:.3}, {:.3}) is {away:.3} m from {addr:?}\n  {house:?}",
                at.x, at.y
            ));
        }
    }
    assert!(count > 2000, "{count}");
    assert!(
        failures.is_empty(),
        "{} of 200 houses have a witness point off its face; the first:\n{}",
        failures.len(),
        failures[0]
    );
}

/// 13.9 "Dual: primary, then secondary in brackets". Both numbers are printed under one another along a chain, so both
/// must close (13.7), each in its own quantum.
#[test]
fn both_values_of_a_dual_chain_close() {
    let mut dual = metric();
    dual.secondary = Some(imperial().primary);
    let mut failures = Vec::new();
    let mut runs = 0;
    for seed in 0..150u64 {
        let mut rng = Rng(seed * 2_654_435_761 + 99);
        let step = if rng.below(2) == 0 { 0.001 } else { 0.0254 / 32.0 };
        let house = House::random(&mut rng, step);
        let f = house.fixture(placed(&mut rng));
        let def = f.plan_at(1.2);
        let model = f.model();
        let drawn = draw(&model, &def, &dual).expect("a drawing");
        let view = View::resolve(&model, &def, &dual).expect("a view");
        let made = chains(&model, &def, &view, &drawn, &dual);
        let value = |p: &Prim2, k: usize| match p {
            Prim2::Dim { values, .. } => values.get(k).map(|v| (v.quanta, v.system, v.text.clone())),
            _ => None,
        };
        let mut sums: BTreeMap<(u32, u32), [i64; 2]> = BTreeMap::new();
        for p in &made.prims {
            let Prim2::Dim { chain, a, b, axis, .. } = p else {
                continue;
            };
            let length = axis.xy().dot(*b - *a).abs();
            for (k, system) in [(0, UnitSystem::Metric), (1, UnitSystem::Imperial)] {
                let Some((n, of, text)) = value(p, k) else {
                    failures.push(format!("seed {seed}: value {k} is missing"));
                    continue;
                };
                if of != system || text != printed(n, system) {
                    failures.push(format!("seed {seed}: value {k} is {n} {of:?} {text}"));
                }
                let allowed = if chain.is_some() { 1.0 } else { 0.5 } * quantum(system) + 2.0 * T_IN;
                if (n as f64 * quantum(system) - length).abs() > allowed {
                    failures.push(format!("seed {seed}: {text} for {length} m"));
                }
                if let Some((id, _, Some(parent))) = chain {
                    sums.entry((*id, *parent)).or_default()[k] += n;
                }
            }
        }
        for ((id, parent), sum) in sums {
            runs += 1;
            let over = made.prims.get(parent as usize - drawn.prims.len());
            for k in [0, 1] {
                let total = over.and_then(|p| value(p, k)).map(|v| v.0);
                if total != Some(sum[k]) {
                    failures.push(format!(
                        "seed {seed}: value {k} of chain {id} sums to {} under {total:?}\n  {house:?}",
                        sum[k]
                    ));
                }
            }
        }
    }
    assert!(runs > 150, "{runs}");
    assert!(
        failures.is_empty(),
        "{} are wrong; the first:\n{}",
        failures.len(),
        failures[0]
    );
}

/// A long building of many rooms: sixty partitions and a door in every bay. The work must not grow out of hand.
#[test]
fn a_long_building_is_dimensioned_in_reasonable_time() {
    let timed = |bays: usize| {
        let w = 3.0 * bays as f64 + 0.6;
        let parts: Vec<f64> = (1..bays).map(|i| 0.3 + 3.0 * i as f64 - 0.05).collect();
        let mut holes = Vec::new();
        for i in 0..bays {
            let a = 0.3 + 3.0 * i as f64 + 1.0;
            holes.push((100 + 2 * i as u128, 1u128, a, a + 0.9));
            holes.push((101 + 2 * i as u128, 3u128, a, a + 0.9));
        }
        for i in 0..parts.len() {
            holes.push((1000 + i as u128, 10 + i as u128, 2.0, 2.9));
        }
        let house = House { w, h: 6.0, parts, holes };
        let f = house.fixture(Frame::WORLD);
        let def = f.plan_at(1.2);
        let model = f.model();
        let drawn = draw(&model, &def, &metric()).expect("a drawing");
        let view = View::resolve(&model, &def, &metric()).expect("a view");
        let start = std::time::Instant::now();
        let made = chains(&model, &def, &view, &drawn, &metric());
        (start.elapsed().as_secs_f64(), made.prims.len(), made.unlocated.len())
    };
    let (small, n_small, left_small) = timed(15);
    let (large, n_large, left_large) = timed(60);
    println!("15 bays: {small:.3} s, {n_small} dims, {left_small} left; 60 bays: {large:.3} s, {n_large} dims, {left_large} left");
    assert_eq!((left_small, left_large), (0, 0));
    // Four times the building: sixteen times the work is quadratic, and a debug build is slow, so the bound is loose.
    assert!(large < 20.0, "{large} s for 60 bays");
    assert!(large < 40.0 * small.max(0.01), "{small} s for 15 bays and {large} s for 60");
}

// ---- Oblique sections through boxes in contact (13.3) ----

use std::collections::BTreeSet;

use orbit_core::draw::section::cut;

/// A rectangle of the section: from `t0` to `t1` along the section line and from `z0` to `z1` up.
#[derive(Clone, Copy, Debug)]
struct Slice {
    t: (f64, f64),
    z: (f64, f64),
    material: MaterialId,
    site: bool,
    body: InstId,
}

impl Slice {
    fn holds(&self, t: f64, z: f64) -> bool {
        self.t.0 < t && t < self.t.1 && self.z.0 < z && z < self.z.1
    }
}

/// The chord of the line `p + t d` in a rectangle of the plan, when it has some length.
fn chord(p: (f64, f64), d: (f64, f64), lo: [f64; 3], hi: [f64; 3]) -> Option<(f64, f64)> {
    let (mut from, mut to) = (f64::NEG_INFINITY, f64::INFINITY);
    for (at, dir, l, h) in [(p.0, d.0, lo[0], hi[0]), (p.1, d.1, lo[1], hi[1])] {
        if dir.abs() < 1e-12 {
            if at <= l || at >= h {
                return None;
            }
            continue;
        }
        let (s, t) = ((l - at) / dir, (h - at) / dir);
        from = from.max(s.min(t));
        to = to.min(s.max(t));
    }
    (to > from).then_some((from, to))
}

fn check_section(seed: u64, rng: &mut Rng) -> Result<Option<usize>, String> {
    let n = 3 + rng.below(6) as usize;
    let boxes = grid_boxes(rng, n);
    let kinds = [BRICK, CONCRETE, TIMBER];
    let turn = [0.0, 30.0, 201.7][rng.below(3) as usize];
    let mut f = Fixture::empty(turned(turn));
    let mut about = Vec::new();
    for (i, (lo, hi)) in boxes.iter().enumerate() {
        let material = kinds[rng.below(2) as usize];
        // Now and then a piece of ground, of the same brick as the walls.
        let site = rng.below(5) == 0;
        let solid = block(&f.frame, *lo, *hi);
        let id = InstId(i as u128 + 1);
        f.add(id, "solid", if site { "site" } else { "object" }, vec![(solid, material)]);
        about.push((id, material, site));
    }
    // A line through the model, in the frame the boxes are built in.
    let angle = rng.unit() * std::f64::consts::PI;
    let d = (angle.cos(), angle.sin());
    let through = (0.2 + rng.unit() * 2.6, 0.2 + rng.unit() * 2.6);
    let p = (through.0 - 10.0 * d.0, through.1 - 10.0 * d.1);
    let q = (through.0 + 10.0 * d.0, through.1 + 10.0 * d.1);
    // Not through a corner of a box, nor along a face.
    for (lo, hi) in &boxes {
        for (x, y) in [(lo[0], lo[1]), (lo[0], hi[1]), (hi[0], lo[1]), (hi[0], hi[1])] {
            let away = (x - p.0) * d.1 - (y - p.1) * d.0;
            if away.abs() < 0.01 {
                return Ok(None);
            }
        }
    }
    let def = unbounded(f.section(p, q, (-d.1, d.0)));
    let view = f.resolve(&def);
    let made = cut(&f.model(), &view, &BTreeSet::new()).map_err(|e| format!("{e:?}"))?;
    let slices: Vec<Slice> = boxes
        .iter()
        .zip(&about)
        .filter_map(|((lo, hi), (body, material, site))| {
            Some(Slice {
                t: chord(p, d, *lo, *hi)?,
                z: (lo[2], hi[2]),
                material: *material,
                site: *site,
                body: *body,
            })
        })
        .collect();
    let what = format!("seed {seed} turn {turn} from {p:?} along {d:?}\n  boxes {boxes:?}\n  {about:?}");
    let flat = |t: f64, z: f64| view.project(f.frame.point(V3::new(p.0 + t * d.0, p.1 + t * d.1, z)));

    // The poche of each body is its rectangle.
    for s in &slices {
        let of: Vec<_> = made.poche.iter().filter(|r| r.body == s.body).collect();
        let area: f64 = of.iter().map(|r| r.area()).sum();
        let expected = (s.t.1 - s.t.0) * (s.z.1 - s.z.0);
        if (area - expected).abs() > 1e-4 || of.iter().any(|r| r.material != s.material || r.site != s.site) {
            return Err(format!("{:?} is poched {area} for {expected}; {what}", s.body));
        }
        let corners = [flat(s.t.0, s.z.0), flat(s.t.1, s.z.1)];
        let (lo, hi) = (
            V2::new(corners[0].x.min(corners[1].x), corners[0].y.min(corners[1].y)),
            V2::new(corners[0].x.max(corners[1].x), corners[0].y.max(corners[1].y)),
        );
        for v in of.iter().flat_map(|r| &r.outer) {
            let inside = v.x > lo.x - 1e-4 && v.x < hi.x + 1e-4 && v.y > lo.y - 1e-4 && v.y < hi.y + 1e-4;
            if !inside {
                return Err(format!("{:?} is poched at {v:?}, outside {lo:?} to {hi:?}; {what}", s.body));
            }
        }
    }
    if made.poche.iter().any(|r| !slices.iter().any(|s| s.body == r.body)) {
        return Err(format!("something is poched that the plane does not cut; {what}"));
    }

    // The segments of the outlines, in (t, z).
    let mut drawn: Vec<(V2, V2)> = Vec::new();
    for o in &made.outlines {
        let n = o.pts.len();
        for i in 0..if o.closed { n } else { n.saturating_sub(1) } {
            drawn.push((o.pts[i], o.pts[(i + 1) % n]));
        }
    }
    let covering = |at: V2| drawn.iter().filter(|(a, b)| off(at, *a, *b).0 < 2e-4).count();
    let corners: Vec<(f64, f64)> = slices
        .iter()
        .flat_map(|s| [(s.t.0, s.z.0), (s.t.0, s.z.1), (s.t.1, s.z.0), (s.t.1, s.z.1)])
        .collect();
    let crowded = |t: f64, z: f64| corners.iter().any(|c| (c.0 - t).abs() < 0.004 && (c.1 - z).abs() < 0.004);
    let mut judged = 0;
    for s in &slices {
        // Each side: its two ends, and the way out of the rectangle.
        let sides = [
            ((s.t.0, s.z.0), (s.t.1, s.z.0), (0.0, -1.0)),
            ((s.t.0, s.z.1), (s.t.1, s.z.1), (0.0, 1.0)),
            ((s.t.0, s.z.0), (s.t.0, s.z.1), (-1.0, 0.0)),
            ((s.t.1, s.z.0), (s.t.1, s.z.1), (1.0, 0.0)),
        ];
        for (a, b, out) in sides {
            for k in 0..40 {
                let u = (f64::from(k) + 0.5) / 40.0;
                let (t, z) = (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
                if crowded(t, z) {
                    continue;
                }
                let beside = slices.iter().find(|o| o.holds(t + out.0 * 1e-4, z + out.1 * 1e-4));
                // "Except where two regions of the same material from different building bodies share an edge: there
                // no line is drawn." "Site bodies never merge with building bodies."
                let merged = beside.is_some_and(|o| o.material == s.material && !o.site && !s.site);
                let expected = usize::from(!merged);
                let got = covering(flat(t, z));
                judged += 1;
                if got != expected {
                    return Err(format!(
                        "{got} lines at t = {t:.3}, z = {z:.3} on the side of {s:?} toward {beside:?}, for {expected}; {what}"
                    ));
                }
            }
        }
    }
    // And nothing is drawn but the sides of the rectangles.
    for (a, b) in &drawn {
        let mid = (*a + *b) / 2.0;
        let on_side = slices.iter().any(|s| {
            let c = [flat(s.t.0, s.z.0), flat(s.t.1, s.z.0), flat(s.t.1, s.z.1), flat(s.t.0, s.z.1)];
            (0..4).any(|i| off(mid, c[i], c[(i + 1) % 4]).0 < 2e-4)
        });
        if !on_side {
            return Err(format!("a line from {a:?} to {b:?} that is no side of a cut; {what}"));
        }
    }
    Ok(Some(judged))
}

#[test]
fn oblique_sections_through_boxes_in_contact() {
    let mut failures = Vec::new();
    let (mut done, mut judged) = (0, 0);
    for seed in 0..500u64 {
        let mut rng = Rng(seed * 48_271 + 11);
        match check_section(seed, &mut rng) {
            Ok(Some(n)) => {
                done += 1;
                judged += n;
            }
            Ok(None) => {}
            Err(e) => failures.push(e),
        }
    }
    println!("{done} sections, {judged} points of their outlines judged");
    assert!(done > 200 && judged > 100 * done, "{done} {judged}");
    assert!(
        failures.is_empty(),
        "{} of {} sections are wrong; the first:\n{}",
        failures.len(),
        done + failures.len(),
        failures[0]
    );
}

// ---- Sets of sheets (13.8) ----

use orbit_base::draw::Sheet;
use orbit_core::draw::notes::paper_box;
use orbit_core::draw::schedule::default_schedules;
use orbit_core::draw::sheet::{issue, Entry, SetDef, SheetDef};
use orbit_core::draw::svg::{drawing_area, table_size_mm};
use orbit_core::draw::view::default_views;
use orbit_core::num::Rect2;

fn default_set(f: &Fixture) -> SetDef {
    let model = f.model();
    SetDef {
        views: default_views(&model, named),
        schedules: default_schedules(&model, named),
        sheets: Vec::new(),
        automatic: true,
    }
}

/// 8.5: "Unless `document.views` is `declared`, a default set is always generated ... any other declared view is added to
/// the set." 13.8: "The notes of an automatic set state what the set does not contain, so it is not mistaken for a permit
/// set: no foundation plan, ..." A document that declares one sheet of its own and leaves the rest automatic is still an
/// automatic set, and still no permit set.
#[test]
fn an_automatic_set_with_one_declared_sheet_still_says_what_it_lacks() {
    let h = home(0.0);
    let own = SheetDef {
        inst: InstId(201),
        name: "a001".into(),
        size: Some("A2".into()),
        size_alt: None,
        scale: None,
        entries: vec![Entry {
            of: named("plan_ground"),
            at: None,
        }],
        title: Some("Ground floor".into()),
    };
    let set = SetDef {
        sheets: vec![own],
        ..default_set(&h)
    };
    let made = issue(&h.model(), &set, &[], &metric());
    assert!(made.diags.is_empty(), "{:?}", made.diags);
    assert!(made.sheets.len() >= 2, "the declared sheet and automatic ones");
    let automatic: Vec<&Sheet> = made.sheets.iter().filter(|s| &*s.name != "a001").collect();
    assert!(!automatic.is_empty());
    let notes: Vec<&String> = made.sheets.iter().flat_map(|s| &s.title.notes).collect();
    for lacking in ["foundation plan", "keynotes", "connectivity only"] {
        assert!(
            notes.iter().any(|n| n.contains(lacking)),
            "no sheet of the set says that it has no {lacking}: {notes:?}"
        );
    }
}

fn layout_faults(s: &Sheet) -> Vec<String> {
    let area = drawing_area(s.size_mm);
    let mut all: Vec<(String, Rect2)> = Vec::new();
    for (d, at) in &s.placed {
        let b = paper_box(d);
        all.push((
            d.name.to_string(),
            Rect2 {
                min: b.min + *at,
                max: b.max + *at,
            },
        ));
    }
    for (t, at) in &s.tables {
        let Some(size) = table_size_mm(t) else {
            return vec![format!("the table {} has no size", t.name)];
        };
        all.push((
            t.name.to_string(),
            Rect2 {
                min: *at,
                max: *at + size,
            },
        ));
    }
    let mut out = Vec::new();
    let e = 1e-6;
    for (i, (name, b)) in all.iter().enumerate() {
        let is_in = b.min.x >= area.min.x - e
            && b.min.y >= area.min.y - e
            && b.max.x <= area.max.x + e
            && b.max.y <= area.max.y + e;
        if !is_in {
            out.push(format!("{name} at {b:?} is outside {area:?} of {}", s.name));
        }
        for (other, c) in &all[i + 1..] {
            let apart = b.max.x <= c.min.x + e
                || c.max.x <= b.min.x + e
                || b.max.y <= c.min.y + e
                || c.max.y <= b.min.y + e;
            if !apart {
                out.push(format!("{name} and {other} overlap on {}", s.name));
            }
        }
    }
    out
}

/// "A set is never issued with a plan silently missing": from a shed to an airport, every view and schedule of the
/// default set is on a sheet once, inside the border and clear of the rest, or is named by `E-SHEET-OVERFLOW`.
#[test]
fn every_view_is_on_a_sheet_or_refused_at_any_size() {
    let sizes = [
        (0.9, 0.9),
        (2.0, 1.2),
        (6.0, 4.0),
        (23.7, 3.0),
        (40.0, 38.0),
        (3.0, 80.0),
        (140.0, 9.0),
        (260.0, 180.0),
        (540.0, 20.0),
        (20.0, 410.0),
        (700.0, 500.0),
        (3000.0, 6.0),
    ];
    let mut dual = metric();
    dual.secondary = Some(imperial().primary);
    let mut failures = Vec::new();
    for (turn, (x, y)) in [0.0, 30.0].into_iter().flat_map(|t| sizes.map(|s| (t, s))) {
        let h = walls(
            turned(turn),
            &[
                (1, [0.0, 0.0, x, 0.3]),
                (2, [x - 0.3, 0.3, x, y]),
                (3, [0.0, y - 0.3, x - 0.3, y]),
                (4, [0.0, 0.3, 0.3, y - 0.3]),
            ],
            &[hole(11, 1, [0.3, 0.0, 0.3 + (x - 0.6).min(0.9), 0.3], (0.0, 1.0))],
        );
        let set = default_set(&h);
        for (system, units) in [("metric", metric()), ("imperial", imperial()), ("dual", dual)] {
            let what = format!("{x} by {y} turned {turn} in {system}");
            let made = issue(&h.model(), &set, &[], &units);
            let refused: Vec<InstId> = made
                .diags
                .iter()
                .filter(|d| d.code == "E-SHEET-OVERFLOW")
                .filter_map(|d| d.subject)
                .collect();
            let other: Vec<_> = made.diags.iter().filter(|d| d.code != "E-SHEET-OVERFLOW").collect();
            if !other.is_empty() {
                failures.push(format!("{what}: {other:?}"));
            }
            for v in &set.views {
                let on = made.sheets.iter().flat_map(|s| &s.placed);
                let times = on.filter(|(d, _)| d.view == v.inst).count();
                let expected = usize::from(!refused.contains(&v.inst));
                if times != expected {
                    failures.push(format!("{what}: {} is on the sheets {times} times, refused: {}", v.name, expected == 0));
                }
            }
            for t in &set.schedules {
                let on = made.sheets.iter().flat_map(|s| &s.tables);
                let times = on.filter(|(table, _)| table.schedule == t.inst).count();
                if times == 0 && !refused.contains(&t.inst) {
                    failures.push(format!("{what}: the schedule {} is missing", t.name));
                }
            }
            for s in &made.sheets {
                failures.extend(layout_faults(s).into_iter().map(|f| format!("{what}: {f}")));
                let allowed: &[f64] = match system {
                    "imperial" => &[48.0, 96.0, 240.0, 480.0],
                    _ => &[50.0, 100.0, 200.0, 500.0],
                };
                for (d, _) in &s.placed {
                    if !allowed.iter().any(|a| (1.0 / d.scale - a).abs() < 1e-6) {
                        failures.push(format!("{what}: {} is at 1:{}", d.name, 1.0 / d.scale));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} faults:\n{}",
        failures.len(),
        failures.iter().take(12).cloned().collect::<Vec<_>>().join("\n")
    );
}

// ---- Data that is wrong, strange or extreme: nothing may panic, and nothing may take for ever ----

use orbit_core::draw::notes::annotated;
use orbit_core::draw::schedule::marks;
use orbit_core::draw::source::{DrawLevel, DrawOpening, DrawRoof, DrawSpace, FloorOpening};

/// Everything a set of drawings calls, on one fixture changed in one way.
fn whole_set(h: &Fixture, change: &dyn Fn(&mut DrawModel, &mut SetDef), units: &UnitPolicy) -> usize {
    let mut model = h.model();
    let mut set = default_set(h);
    change(&mut model, &mut set);
    let of = marks(&model);
    let mut prims = 0;
    for def in &set.views {
        if let Ok(a) = annotated(&model, def, &set.views, &of.of, units) {
            prims += a.drawing.prims.len();
            let _ = paper_box(&a.drawing);
        }
    }
    let made = issue(&model, &set, &[], units);
    prims + made.sheets.len()
}

#[test]
fn strange_data_does_not_panic() {
    let nan = f64::NAN;
    let inf = f64::INFINITY;
    type Change = Box<dyn Fn(&mut DrawModel, &mut SetDef)>;
    let level = |elev: f64, cut: f64| DrawLevel {
        inst: InstId(777),
        name: "odd".into(),
        elev,
        cut,
        storey: true,
    };
    let mut cases: Vec<(&str, Change)> = vec![
        ("nothing changed", Box::new(|_, _| {})),
        ("no levels", Box::new(|m, _| m.levels.clear())),
        ("no materials", Box::new(|m, _| m.materials.clear())),
        ("no instances", Box::new(|m, _| m.insts.clear())),
        ("no cell materials", Box::new(|m, _| m.cell_materials.clear())),
        ("short cell materials", Box::new(|m, _| m.cell_materials.iter_mut().for_each(|r| r.truncate(1)))),
        ("no symbols", Box::new(|m, _| m.symbols = None)),
        ("north is no number", Box::new(move |m, _| m.document.north = nan)),
        ("north is infinite", Box::new(move |m, _| m.document.north = inf)),
        ("north is huge", Box::new(|m, _| m.document.north = 1.0e300)),
        ("a roof without heights", Box::new(move |m, _| m.roofs.push(DrawRoof { inst: ROOF, plate: nan, ridge: Some(inf) }))),
        ("a roof far up", Box::new(|m, _| m.roofs.push(DrawRoof { inst: ROOF, plate: 1.0e12, ridge: Some(-1.0e12) }))),
        ("a lot of no points", Box::new(|m, _| m.lots.push((InstId(700), Vec::new())))),
        ("a lot of one point", Box::new(|m, _| m.lots.push((InstId(700), vec![V2::new(1.0, 1.0)])))),
        ("a lot of two points", Box::new(|m, _| m.lots.push((InstId(700), vec![V2::new(1.0, 1.0), V2::new(5.0, 1.0)])))),
        ("a lot with no number in it", Box::new(move |m, _| m.lots.push((InstId(700), vec![V2::new(nan, 1.0), V2::new(5.0, inf), V2::new(0.0, 9.0)])))),
        ("a lot that crosses itself", Box::new(|m, _| m.lots.push((InstId(700), vec![V2::new(0.0, 0.0), V2::new(9.0, 9.0), V2::new(9.0, 0.0), V2::new(0.0, 9.0)])))),
        ("a floor opening of no points", Box::new(|m, _| m.floor_openings.push(FloorOpening { inst: InstId(701), host: FLOOR, outline: Vec::new() }))),
        ("a floor opening with no number in it", Box::new(move |m, _| m.floor_openings.push(FloorOpening { inst: InstId(701), host: FLOOR, outline: vec![V2::new(nan, nan), V2::new(1.0, inf), V2::new(2.0, 2.0)] }))),
        ("a space nowhere", Box::new(move |m, _| m.spaces.push(DrawSpace { inst: InstId(702), level: LEVEL, label: String::new(), at: V2::new(nan, inf), area: nan }))),
        ("a space far away", Box::new(|m, _| m.spaces.push(DrawSpace { inst: InstId(702), level: LEVEL, label: "x".repeat(5000), at: V2::new(1.0e9, -1.0e9), area: -4.0 }))),
        ("a space on no level", Box::new(|m, _| m.spaces.push(DrawSpace { inst: InstId(702), level: InstId(4242), label: "Lost".into(), at: V2::new(2.0, 2.0), area: 1.0e30 }))),
        ("rows of nothing", Box::new(|m, _| m.rows.iter_mut().for_each(|r| r.1.clear()))),
        ("rows of other things", Box::new(move |m, _| m.rows.iter_mut().for_each(|r| r.1.iter_mut().for_each(|c| c.1 = orbit_core::value::Value::Number(nan))))),
        ("a row for no instance", Box::new(|m, _| m.rows.push((InstId(31337), vec![("mark".into(), orbit_core::value::Value::Int(i64::MIN))])))),
        ("every row twice", Box::new(|m, _| { let again = m.rows.clone(); m.rows.extend(again); })),
        ("an instance that is its own parent", Box::new(|m, _| m.insts.values_mut().for_each(|i| i.parent = Some(SHELL)))),
        ("everything hidden", Box::new(|m, _| m.insts.values_mut().for_each(|i| i.hidden = true))),
        ("everything is site", Box::new(|m, _| m.insts.values_mut().for_each(|i| i.site = true))),
        ("everything is over the plan", Box::new(|m, _| m.insts.values_mut().for_each(|i| i.plan_above = true))),
        ("instances on no storey", Box::new(|m, _| m.insts.values_mut().for_each(|i| i.storeys.clear()))),
        ("the same view twice", Box::new(|_, s| { let again = s.views.clone(); s.views.extend(again); })),
        ("no views", Box::new(|_, s| s.views.clear())),
        ("a sheet of nothing", Box::new(|_, s| s.sheets.push(SheetDef { inst: InstId(800), name: "".into(), size: None, size_alt: None, scale: None, entries: Vec::new(), title: None }))),
        ("a sheet of what is not there", Box::new(|_, s| s.sheets.push(SheetDef { inst: InstId(800), name: "a101".into(), size: Some("A4".into()), size_alt: Some("ANSI A".into()), scale: Some(0.02), entries: vec![Entry { of: InstId(123_456), at: Some(V2::new(1.0e9, -1.0e9)) }], title: None }))),
        ("a sheet at no scale", Box::new(move |_, s| { let of = s.views[0].inst; s.sheets.push(SheetDef { inst: InstId(800), name: "x".into(), size: Some("A0".into()), size_alt: None, scale: Some(nan), entries: vec![Entry { of, at: Some(V2::new(nan, nan)) }], title: None }) })),
        ("a sheet at scale zero", Box::new(|_, s| { let of = s.views[0].inst; s.sheets.push(SheetDef { inst: InstId(800), name: "x".into(), size: Some("A0".into()), size_alt: None, scale: Some(0.0), entries: vec![Entry { of, at: None }], title: None }) })),
        ("a sheet with one view six times", Box::new(|_, s| { let of = s.views[0].inst; s.sheets.push(SheetDef { inst: InstId(800), name: "x".into(), size: Some("A1".into()), size_alt: None, scale: None, entries: vec![Entry { of, at: None }; 6], title: None }) })),
    ];
    for (name, elev, cut) in [
        ("a level at no height", nan, 1.2),
        ("a level infinitely high", inf, 1.2),
        ("a level cut at no height", 0.0, nan),
        ("a level cut infinitely high", 0.0, inf),
        ("a level cut below itself", 0.0, -5.0),
        ("a level far below", -1.0e9, 1.2),
        ("a level at the edge of the world", 8191.9, 1.2),
    ] {
        cases.push((name, Box::new(move |m, _| m.levels.push(level(elev, cut)))));
    }
    for (name, width, depth) in [
        ("an opening of no width", 0.0, 0.3),
        ("an opening of negative width", -2.0, 0.3),
        ("an opening of no number", nan, nan),
        ("an opening wider than the house", 500.0, 0.3),
        ("an opening of no depth", 0.9, 0.0),
    ] {
        cases.push((
            name,
            Box::new(move |m, _| {
                let frame = m.openings[0].frame;
                m.openings.push(DrawOpening { inst: InstId(703), host: SHELL, frame, width, depth });
            }),
        ));
    }
    cases.push((
        "an opening in no frame",
        Box::new(move |m, _| {
            let frame = Frame { origin: V3::new(nan, 0.0, 0.0), x: V3::ZERO, y: V3::ZERO, z: V3::ZERO };
            m.openings.push(DrawOpening { inst: InstId(703), host: InstId(55_555), frame, width: 1.0, depth: 0.3 });
        }),
    ));
    for (name, scale) in [
        ("views at scale zero", 0.0),
        ("views at a negative scale", -0.02),
        ("views at no scale", nan),
        ("views at an infinite scale", inf),
        ("views at one to a thousand million", 1.0e-9),
        ("views at full size", 1.0),
        ("views at 1:5", 0.2),
    ] {
        cases.push((name, Box::new(move |_, s| s.views.iter_mut().for_each(|v| v.scale = Some(scale)))));
    }
    let extents: [(&str, Vec<(f64, f64)>); 7] = [
        ("an extent of two points", vec![(0.0, 0.0), (4.0, 4.0)]),
        ("an extent of no area", vec![(0.0, 0.0), (4.0, 0.0), (8.0, 0.0)]),
        ("an extent that crosses itself", vec![(0.0, 0.0), (6.0, 4.0), (6.0, 0.0), (0.0, 4.0)]),
        ("an extent the other way round", vec![(0.0, 0.0), (0.0, 4.0), (6.0, 4.0), (6.0, 0.0)]),
        ("an extent far from the house", vec![(900.0, 900.0), (901.0, 900.0), (901.0, 901.0), (900.0, 901.0)]),
        ("an extent of a millimetre", vec![(1.0, 1.0), (1.001, 1.0), (1.001, 1.001), (1.0, 1.001)]),
        ("an extent through a wall", vec![(0.1, -1.0), (0.2, -1.0), (0.2, 6.0), (0.1, 6.0)]),
    ];
    for (name, pts) in extents {
        cases.push((name, Box::new(move |_, s| s.views.iter_mut().for_each(|v| v.extent = Some(path(&pts))))));
    }
    cases.push((
        "sections of no length and looking nowhere",
        Box::new(move |_, s| {
            for v in &mut s.views {
                match &mut v.kind {
                    ViewKind::Section { from, to, .. } => *to = *from,
                    ViewKind::Elevation { facing, .. } => *facing = V2::ZERO,
                    ViewKind::Plan { cut, depth, .. } => (*cut, *depth) = (Some(nan), Some(-1.0)),
                    _ => {}
                }
            }
        }),
    ));
    cases.push((
        "sections along themselves, and views that see nothing",
        Box::new(move |_, s| {
            for v in &mut s.views {
                match &mut v.kind {
                    ViewKind::Section { from, to, facing, depth, .. } => {
                        *facing = *to - *from;
                        *depth = Some(0.0);
                    }
                    ViewKind::Elevation { facing, .. } => *facing = V2::new(1.0e-300, 0.0),
                    ViewKind::Plan { cut, depth, .. } => (*cut, *depth) = (Some(1.0e6), Some(1.0e-9)),
                    _ => {}
                }
            }
        }),
    ));
    cases.push((
        "plans cut just where a floor ends",
        Box::new(|_, s| {
            for v in &mut s.views {
                if let ViewKind::Plan { cut, .. } = &mut v.kind {
                    *cut = Some(0.0);
                }
            }
        }),
    ));

    let mut dual = imperial();
    dual.secondary = Some(metric().primary);
    let mut odd = metric();
    odd.primary.round_mm = f64::NAN;
    odd.primary.inch_den = 0;
    let mut coarse = imperial();
    coarse.primary.inch_den = 1;
    coarse.primary.feet_zero = false;
    let mut faults = Vec::new();
    let quiet = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    for turn in [0.0, 30.0] {
        let h = home(turn);
        for (name, change) in &cases {
            for (system, units) in [("metric", metric()), ("dual", dual), ("odd", odd), ("coarse", coarse)] {
                let start = std::time::Instant::now();
                let run = std::panic::AssertUnwindSafe(|| whole_set(&h, change.as_ref(), &units));
                let done = std::panic::catch_unwind(run);
                let took = start.elapsed().as_secs_f64();
                match done {
                    Err(e) => {
                        let said = e.downcast_ref::<String>().cloned();
                        let said = said.or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()));
                        faults.push(format!("{name} (turned {turn}, {system}) panics: {}", said.unwrap_or_default()));
                    }
                    Ok(_) if took > 20.0 => faults.push(format!("{name} (turned {turn}, {system}) takes {took:.1} s")),
                    Ok(_) => {}
                }
            }
        }
    }
    std::panic::set_hook(quiet);
    assert!(faults.is_empty(), "{} faults:\n{}", faults.len(), faults.join("\n"));
}

// ---- The depth of a plan (8.5: "`depth: Length | all` (all: everything below the cut is seen)") ----

/// Two boxes under the cut of a plan at 1.2 m: one with its top 0.2 m below the cut, one with its top 0.9 m below it.
/// To a depth of 0.5 m only the first is seen, to 1 m both, and without a depth both.
#[test]
fn a_plan_sees_as_far_down_as_its_depth() {
    for turn in [0.0, 30.0] {
        let mut f = Fixture::empty(turned(turn));
        let high = block(&f.frame, [0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
        let low = block(&f.frame, [2.0, 0.0, 0.0], [3.0, 1.0, 0.3]);
        f.add(InstId(1), "solid", "object", vec![(high, BRICK)]);
        f.add(InstId(2), "solid", "object", vec![(low, BRICK)]);
        let seen = |depth: Option<f64>| {
            let kind = ViewKind::Plan {
                level: LEVEL,
                cut: Some(1.2),
                depth,
            };
            let d = drawing(&f, &unbounded(ViewDef::new(VIEW, "p", kind)));
            let of = |id: u128| lines(&d).iter().filter(|l| l.1 == InstId(id)).map(|l| (l.3 - l.2).length()).sum::<f64>();
            (of(1), of(2))
        };
        let near = |got: (f64, f64), expected: (f64, f64)| {
            (got.0 - expected.0).abs() < 1e-3 && (got.1 - expected.1).abs() < 1e-3
        };
        assert!(near(seen(None), (4.0, 4.0)), "all: {:?}", seen(None));
        assert!(near(seen(Some(1.0)), (4.0, 4.0)), "to 1 m: {:?}", seen(Some(1.0)));
        assert!(near(seen(Some(0.5)), (4.0, 0.0)), "to 0.5 m: {:?}", seen(Some(0.5)));
        // Nothing is as near as 0.1 m.
        assert!(near(seen(Some(0.1)), (0.0, 0.0)), "to 0.1 m: {:?}", seen(Some(0.1)));
    }
}

// ---- The ground line (13.2) ----

/// Every stretch of the Cut pen in a drawing.
fn cut_lines(d: &Drawing) -> Vec<(V2, V2)> {
    let mut out = Vec::new();
    for p in &d.prims {
        match p {
            Prim2::Polyline { pts, closed, pen: Pen::Cut, .. } => {
                let n = pts.len();
                for i in 0..if *closed { n } else { n.saturating_sub(1) } {
                    out.push((pts[i], pts[(i + 1) % n]));
                }
            }
            Prim2::Line { a, b, pen: Pen::Cut, .. } => out.push((*a, *b)),
            _ => {}
        }
    }
    out
}

/// 13.2: in an elevation the site's "section by the plane is the ground line, drawn with the `Cut` pen". A rock that
/// stands 2 m high beside the house with a ledge reaching 3 m out from it, 1.5 m over the ground: the ground line runs
/// along the ground, up the rock, out over the ledge, round its end and back under it. The one line that is not ground
/// is the bottom of the terrain, where the model ends.
#[test]
fn the_ground_line_goes_under_a_ledge() {
    let mut f = Fixture::empty(Frame::WORLD);
    let at = f.frame;
    f.add(InstId(1), "solid", "object", vec![(block(&at, [6.0, 3.0, 0.0], [8.0, 5.0, 3.0]), BRICK)]);
    f.add(InstId(2), "terrain", "site", vec![(block(&at, [-2.0, -2.0, -1.0], [10.0, 12.0, 0.0]), EARTH)]);
    f.add(InstId(3), "terrain", "site", vec![(block(&at, [0.0, 0.0, 0.0], [2.0, 10.0, 2.0]), EARTH)]);
    f.add(InstId(4), "terrain", "site", vec![(block(&at, [2.0, 0.0, 1.5], [5.0, 10.0, 2.0]), EARTH)]);
    let def = unbounded(f.elevation((0.0, 1.0), ElevationSite::Profile));
    let d = drawing(&f, &def);
    let view = f.resolve(&def);
    let drawn = cut_lines(&d);
    let on = |x: f64, z: f64| {
        let p = view.project(V3::new(x, 3.0, z));
        drawn.iter().any(|(a, b)| off(p, *a, *b).0 < 1e-4)
    };
    // The ground on either side, the rock and the top of the ledge.
    for (x, z, what) in [
        (-1.0, 0.0, "the ground left of the rock"),
        (7.0, 0.0, "the ground under the house"),
        (0.0, 1.0, "the left side of the rock"),
        (1.0, 2.0, "the top of the rock"),
        (3.5, 2.0, "the top of the ledge"),
        (5.0, 1.75, "the end of the ledge"),
        (2.0, 0.75, "the rock under the ledge"),
        (3.5, 0.0, "the ground under the ledge"),
    ] {
        assert!(on(x, z), "{what} is not drawn at ({x}, {z}): {drawn:?}");
    }
    assert!(!on(4.0, -1.0), "the bottom of the terrain is drawn");
    assert!(on(3.5, 1.5), "the underside of the ledge is not drawn: {drawn:?}");
}

// ---- Views with an extent of their own (13.2: "a closed path in the view plane outside which nothing is drawn or cut") ----

/// The south-west corner of the house, 2 m by 1.5 m, as a plan, as a section along y = 2.5 and as the south elevation,
/// each at 1:5: 400 mm by 300 mm of paper. What is written round a view (its dimensions, its title and bar scale, level
/// marks, the marks of other views) takes some tens of millimetres more, as it does round a whole view; it does not
/// stand metres away, where the rest of the building would have been.
#[test]
fn what_is_written_on_a_detail_stays_by_its_extent() {
    let h = home(0.0);
    let model = h.model();
    let of = marks(&model);
    let set = default_set(&h);
    let corner = path(&[(-0.5, -0.5), (1.5, -0.5), (1.5, 1.0), (-0.5, 1.0)]);
    let views = [
        ("the plan", h.plan_at(1.2)),
        ("the section", h.section((0.0, 2.5), (8.0, 2.5), (0.0, 1.0))),
        ("the elevation", h.elevation((0.0, 1.0), ElevationSite::Profile)),
    ];
    let mut faults = Vec::new();
    for (name, mut def) in views {
        def.extent = Some(corner.clone());
        def.scale = Some(0.2);
        let made = annotated(&model, &def, &set.views, &of.of, &metric()).expect("a view");
        // Millimetres of paper from the lower left corner of the extent, which is 400 by 300.
        let b = paper_box(&made.drawing);
        let margin = 80.0;
        if b.min.x < -margin || b.min.y < -margin || b.max.x > 400.0 + margin || b.max.y > 300.0 + margin {
            faults.push(format!("{name} covers {:?} to {:?} mm", b.min, b.max));
        }
        for p in &made.drawing.prims {
            // "A `Mark` for each level, each plate and each ridge": of the heights the view shows.
            if let Prim2::Mark { at, label, value, .. } = p {
                if at.y > 1.0 + 1e-6 || at.y < -0.5 - 1e-6 {
                    faults.push(format!("{name} marks {label} {} at y = {}, beyond its extent", value.text, at.y));
                }
            }
            // "Each section and elevation that crosses or faces a plan is marked on it": section A runs along y = 2.5
            // and section B along x = 4, and neither crosses this corner.
            if let Prim2::Text { at, parts, .. } = p {
                let text = words(parts);
                if name == "the plan" && (text == "A" || text == "B") {
                    faults.push(format!("{name} marks section {text} at {at:?}, which does not cross it"));
                }
            }
        }
    }
    assert!(faults.is_empty(), "{} faults:\n{}", faults.len(), faults.join("\n"));
}

/// 13.8: "A view that does not fit a declared sheet at a declared scale is the error `E-SHEET-OVERFLOW`." The foot of
/// the west wall in section, 1.5 m by 1 m at 1:5, is 300 mm by 200 mm, and an A2 has some 500 mm by 380 mm of room.
#[test]
fn a_detail_that_fits_its_sheet_is_not_refused() {
    let h = home(0.0);
    let mut detail = h.section((0.0, 2.5), (8.0, 2.5), (0.0, 1.0));
    detail.inst = InstId(301);
    detail.name = "detail_1".into();
    detail.extent = Some(path(&[(-0.5, -0.5), (1.0, -0.5), (1.0, 0.5), (-0.5, 0.5)]));
    detail.scale = Some(0.2);
    let mut set = default_set(&h);
    set.automatic = false;
    set.views.push(detail);
    set.sheets.push(SheetDef {
        inst: InstId(302),
        name: "a501".into(),
        size: Some("A2".into()),
        size_alt: None,
        scale: None,
        entries: vec![Entry {
            of: InstId(301),
            at: None,
        }],
        title: None,
    });
    let made = issue(&h.model(), &set, &[], &metric());
    let said: Vec<String> = made.diags.iter().map(|d| format!("{}: {}", d.code, d.message)).collect();
    assert!(said.is_empty(), "{said:?}");
    assert_eq!(made.sheets.len(), 1);
    assert_eq!(made.sheets[0].placed.len(), 1);
}

// ---- Boxes half in the ground, in elevation (13.2, 13.4 step 5) ----

/// Grid boxes that go 1 m into the ground, whose surface is at 0.25 m, seen from the south. "Building edges hidden by site
/// bodies alone are drawn with the `Hidden` pen, dashed"; what a building hides as well is not drawn; over the ground
/// everything is as without it; and the ground line runs through at 0.25 m in the `Cut` pen.
fn check_buried(seed: u64, boxes: &[B3], turn: f64) -> Result<usize, String> {
    const GROUND: f64 = 0.25;
    let sunk: Vec<B3> = boxes
        .iter()
        .map(|(lo, hi)| ([lo[0], lo[1], lo[2] - 1.0], [hi[0], hi[1], hi[2] - 1.0]))
        .collect();
    let mut f = Fixture::empty(turned(turn));
    let at = f.frame;
    let mut earth = block(&at, [-20.0, -20.0, -3.0], [24.0, 24.0, GROUND]);
    for (i, (lo, hi)) in sunk.iter().enumerate() {
        let solid = block(&at, *lo, *hi);
        earth = earth.subtract(&solid).0;
        f.add(InstId(i as u128 + 1), "solid", "object", vec![(solid, MaterialId(100 + i as u128))]);
    }
    f.add(InstId(500), "terrain", "site", vec![(earth, EARTH)]);
    let mut model = model_of(&f);
    model.materials.insert(EARTH, material("earth", "earth", false));
    let kind = ViewKind::Elevation {
        facing: f.toward(0.0, 1.0),
        site: ElevationSite::Profile,
    };
    let def = unbounded(ViewDef::new(VIEW, "v", kind));
    let view = View::resolve(&model, &def, &metric()).map_err(|e| e.to_string())?;
    let d = draw(&model, &def, &metric()).map_err(|e| e.to_string())?;
    let drawn = lines(&d);
    let sq = Square { boxes: &sunk, axis: 1 };
    let flat = |p: [f64; 3]| view.project(at.point(v3(p)));
    let what = format!("seed {seed} turn {turn} boxes {sunk:?}");
    let along = |a: [f64; 3], b: [f64; 3], t: f64| -> [f64; 3] { std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t) };
    let candidates = sq.candidates();
    let of_building = |s: &&(Pen, InstId, V2, V2)| s.1 != InstId(500);
    let mut judged = 0;
    for (i, a, b) in &candidates {
        for k in 0..25 {
            let p = along(*a, *b, (f64::from(k) + 0.5) / 25.0);
            if (p[2] - GROUND).abs() < 0.004 || sq.seen(p) != Seen::Yes {
                continue;
            }
            let over: Vec<Pen> = drawn
                .iter()
                .filter(of_building)
                .filter(|s| off(flat(p), s.2, s.3).0 < 3e-4)
                .map(|s| s.0)
                .collect();
            let buried = p[2] < GROUND;
            let right = |pen: &Pen| match buried {
                true => *pen == Pen::Hidden,
                false => matches!(pen, Pen::Outline | Pen::Medium),
            };
            judged += 1;
            if over.is_empty() || !over.iter().all(right) {
                return Err(format!(
                    "box {i}: the edge {a:?} to {b:?} at {p:?} ({}) is drawn as {over:?}; {what}",
                    if buried { "under the ground" } else { "over the ground" }
                ));
            }
        }
    }
    for (pen, src, a, b) in drawn.iter().filter(of_building) {
        for k in 0..7 {
            let q = *a + (*b - *a) * ((f64::from(k) + 0.5) / 7.0);
            let is_of = |(_, c, e): &(usize, [f64; 3], [f64; 3])| {
                let (away, t) = off(q, flat(*c), flat(*e));
                away < 3e-4 && sq.seen(along(*c, *e, t)) != Seen::No
            };
            if !candidates.iter().any(is_of) {
                return Err(format!(
                    "{pen:?} of #{} from {a:?} to {b:?} is not an edge that is seen at {q:?}; {what}",
                    src.0
                ));
            }
        }
    }
    // The ground line: at the level of the ground, across the boxes and beside them.
    let ground = cut_lines(&d);
    for k in 0..60 {
        let x = -1.0 + 0.1 * f64::from(k) + 0.013;
        let p = flat([x, 0.0, GROUND]);
        if !ground.iter().any(|(a, b)| off(p, *a, *b).0 < 3e-4) {
            return Err(format!("no ground line at x = {x}; {what}"));
        }
    }
    Ok(judged)
}

#[test]
fn boxes_half_in_the_ground_are_dashed_below_it() {
    let mut failures = Vec::new();
    let mut judged = 0;
    for seed in 0..120u64 {
        let mut rng = Rng(seed * 7919 + 17);
        let n = 1 + rng.below(5) as usize;
        let boxes = grid_boxes(&mut rng, n);
        match check_buried(seed, &boxes, [0.0, 30.0][(seed % 2) as usize]) {
            Ok(n) => judged += n,
            Err(e) => failures.push(e),
        }
    }
    assert!(judged > 5000, "{judged}");
    assert!(
        failures.is_empty(),
        "{} of 120 scenes are wrong; the first:\n{}",
        failures.len(),
        failures[0]
    );
}

// ---- Cost ----

/// A town of boxes, each a body: the time of a plan, an elevation and a section through it, at two sizes. Four times the
/// bodies may take sixteen times as long where everything stands behind everything; it must not take hundreds.
#[test]
fn the_cost_of_a_view_grows_no_worse_than_the_square_of_the_model() {
    let town = |side: usize| {
        let mut f = Fixture::empty(turned(30.0));
        let at = f.frame;
        for i in 0..side * side {
            let (x, y) = ((i % side) as f64 * 1.5, (i / side) as f64 * 1.5);
            let h = 1.0 + ((i * 7) % 5) as f64 * 0.5;
            let solid = block(&at, [x, y, 0.0], [x + 1.0, y + 1.0, h]);
            f.add(InstId(i as u128 + 1), "solid", "object", vec![(solid, BRICK)]);
        }
        f
    };
    let time = |side: usize| {
        let f = town(side);
        let model = f.model();
        let middle = side as f64 * 0.75 - 0.1;
        let views = [
            f.plan_at(1.2),
            f.elevation((0.0, 1.0), ElevationSite::Profile),
            f.section((-1.0, middle), (side as f64 * 1.5, middle), (0.0, 1.0)),
        ];
        views.map(|def| {
            let start = std::time::Instant::now();
            let d = draw(&model, &def, &metric()).expect("a view");
            (start.elapsed().as_secs_f64(), d.prims.len())
        })
    };
    let (small, large) = (time(10), time(20));
    println!("100 bodies: {small:?}\n400 bodies: {large:?}");
    for (s, l) in small.iter().zip(&large) {
        assert!(l.0 < 60.0, "{} s for 400 boxes", l.0);
        assert!(l.0 < 64.0 * s.0.max(0.02), "{} s for 100 boxes and {} s for 400", s.0, l.0);
    }
}

// ---- Extents ----

fn poched(d: &Drawing) -> f64 {
    let area = |ring: &Vec<V2>| ring_area(ring);
    d.prims
        .iter()
        .map(|p| match p {
            Prim2::Region { outer, holes, poche: Some(_), .. } => {
                area(outer).abs() - holes.iter().map(|h| area(h).abs()).sum::<f64>()
            }
            _ => 0.0,
        })
        .sum()
}

/// An extent is "a closed path in the view plane": whichever way round it is written, and where it starts, the view is
/// the same. The house at 2.4 m is its shell, 8 by 5 less 7.4 by 4.4, and the partition, 0.1 by 4.4.
#[test]
fn an_extent_means_the_same_whichever_way_round_it_is_written() {
    let h = house(turned(0.0));
    let corners = [(-1.0, -1.0), (4.0, -1.0), (4.0, 2.0), (-1.0, 2.0)];
    // Inside it: the south wall from 0 to 4, 0.3 thick, and the west wall from 0.3 to 2, 0.3 thick.
    let expected = 4.0 * 0.3 + 1.7 * 0.3;
    let mut seen = Vec::new();
    for turn in 0..4 {
        for backward in [false, true] {
            let mut pts: Vec<(f64, f64)> = (0..4).map(|i| corners[(i + turn) % 4]).collect();
            if backward {
                pts.reverse();
            }
            let def = ViewDef {
                extent: Some(path(&pts)),
                ..h.plan_at(2.4)
            };
            let d = drawing(&h, &def);
            let area = poched(&d);
            assert!((area - expected).abs() < 1e-4, "{pts:?}: {area} for {expected}");
            let length: f64 = lines(&d).iter().map(|l| (l.3 - l.2).length()).sum();
            seen.push((d.prims.len(), (length * 1e6).round()));
        }
    }
    assert!(seen.iter().all(|s| *s == seen[0]), "{seen:?}");
}

/// An extent with a corner cut out of it: an L round the south-west corner of the house, 4 m along each wall and 1.5 m
/// wide. Of the shell it holds the south wall from 0 to 4 m and the west wall from 0.3 to 4 m.
#[test]
fn an_extent_that_is_an_l() {
    let h = house(turned(0.0));
    let l = [(-1.0, -1.0), (4.0, -1.0), (4.0, 0.5), (0.5, 0.5), (0.5, 4.0), (-1.0, 4.0)];
    let expected = 4.0 * 0.3 + 3.7 * 0.3;
    for backward in [false, true] {
        let mut pts = l.to_vec();
        if backward {
            pts.reverse();
        }
        let def = ViewDef {
            extent: Some(path(&pts)),
            ..h.plan_at(2.4)
        };
        let d = drawing(&h, &def);
        let area = poched(&d);
        assert!((area - expected).abs() < 1e-4, "backward {backward}: {area} for {expected}");
        // Nothing is drawn in the corner that is cut out, nor beyond the L.
        let inside = |p: V2| {
            let e = 1e-4;
            let in_x = p.x > -1.0 - e && p.x < 4.0 + e && p.y > -1.0 - e && p.y < 0.5 + e;
            let in_y = p.x > -1.0 - e && p.x < 0.5 + e && p.y > -1.0 - e && p.y < 4.0 + e;
            in_x || in_y
        };
        for (pen, src, a, b) in lines(&d) {
            let mid = (a + b) / 2.0;
            assert!(inside(mid), "{pen:?} of {} from {a:?} to {b:?} is outside the L", src.0);
        }
    }
}

// ---- A chain through a building whose end walls are open from floor to ceiling ----

/// 8 m by 5 m with a partition at x = 4 and, in each end wall, an opening from y = 1.5 to 3.5 as high as the wall. The
/// chain through the partition still "runs from inside face to inside face of the exterior members": 3700, 100, 3600,
/// and each end names a face or a vertex of a wall and stands on it.
#[test]
fn a_chain_through_a_building_with_end_walls_open_to_the_ceiling() {
    let mut h = Fixture::empty(Frame::WORLD);
    let at = h.frame;
    let specs: [(u128, [f64; 4], Option<[f64; 4]>); 5] = [
        (1, [0.0, 0.0, 8.0, 0.3], None),
        (2, [7.7, 0.3, 8.0, 5.0], Some([7.7, 1.5, 8.0, 3.5])),
        (3, [0.0, 4.7, 7.7, 5.0], None),
        (4, [0.0, 0.3, 0.3, 4.7], Some([0.0, 1.5, 0.3, 3.5])),
        (5, [4.0, 0.3, 4.1, 4.7], None),
    ];
    for (id, [x0, y0, x1, y1], gap) in specs {
        let gross = block(&at, [x0, y0, 0.0], [x1, y1, 2.7]);
        let mut net = gross.clone();
        if let Some([a, b, c, d]) = gap {
            net = net.subtract(&block(&at, [a, b, -0.5], [c, d, 3.2])).0;
        }
        h.add(InstId(id), "wall", "wall", vec![(net, BRICK)]);
        h.call(InstId(id), &format!("w{id}"));
        h.uncut(gross);
    }
    // The openings as the engine gives them: the frame at the lower left corner seen from the face, x along it, y inward.
    h.bodiless(InstId(11), "o11", "opening", "opening");
    let west = h.face((0.0, 3.5, 0.0), (0.0, -1.0), (1.0, 0.0));
    h.opening(InstId(11), InstId(4), west, 2.0, 0.3);
    h.bodiless(InstId(12), "o12", "opening", "opening");
    let east = h.face((8.0, 1.5, 0.0), (0.0, 1.0), (-1.0, 0.0));
    h.opening(InstId(12), InstId(2), east, 2.0, 0.3);

    let def = h.plan_at(1.2);
    let made = dimensioned(&h, &def, &metric()).unwrap();
    assert!(made.unlocated.is_empty(), "{:?}", made.unlocated);
    let across: Vec<&Read> = made
        .dims
        .iter()
        .filter(|d| d.along == 0 && d.line > 0.3 && d.line < 4.7)
        .collect();
    let mut texts: Vec<(f64, &str)> = across.iter().map(|d| (d.ends[0].0.min(d.ends[1].0), d.text.as_str())).collect();
    texts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let texts: Vec<&str> = texts.iter().map(|t| t.1).collect();
    assert_eq!(texts, ["3700", "100", "3600"], "{across:?}");
    for d in &across {
        for f in [&d.features.0, &d.features.1] {
            assert!(matches!(f, Feature::Face(_) | Feature::Vertex(..)), "{d:?}");
        }
    }
    let off_face: Vec<_> = witnesses(&h, &def).into_iter().filter(|w| w.2 > 0.001).collect();
    assert!(off_face.is_empty(), "{off_face:?}");
}

// ---- Rooms: partitions both ways ----

/// A house 12 m by 9 m with two partitions across it and three more between them and the end walls, each at a random
/// place, with a door in each. Every dimension ends on a face or a jamb that is there, every run closes, and every
/// partition is located across its thickness by some dimension, or is reported.
#[test]
fn partitions_both_ways_are_all_located() {
    let mut failures = Vec::new();
    let mut count = 0;
    for seed in 0..150u64 {
        let mut rng = Rng(seed * 69_069 + 3);
        let snap = |v: f64| (v * 1000.0).round() / 1000.0;
        let (w, h) = (12.0, 9.0);
        let x1 = snap(2.5 + rng.unit() * 2.0);
        let x2 = snap(7.0 + rng.unit() * 2.0);
        let ys: Vec<f64> = (0..3).map(|_| snap(2.0 + rng.unit() * 5.0)).collect();
        // (id, rectangle, runs along x)
        let inner: Vec<(u128, [f64; 4], bool)> = vec![
            (10, [x1, T, x1 + P, h - T], false),
            (11, [x2, T, x2 + P, h - T], false),
            (12, [T, ys[0], x1, ys[0] + P], true),
            (13, [x1 + P, ys[1], x2, ys[1] + P], true),
            (14, [x2 + P, ys[2], w - T, ys[2] + P], true),
        ];
        let mut ws = vec![
            (1u128, [0.0, 0.0, w, T]),
            (2, [w - T, T, w, h]),
            (3, [0.0, h - T, w - T, h]),
            (4, [0.0, T, T, h - T]),
        ];
        ws.extend(inner.iter().map(|(id, r, _)| (*id, *r)));
        // A door in each partition that runs along x, and in the lowest stretch of each that runs along y.
        let mut holes = Vec::new();
        let mut known = [vec![0.0, T, w - T, w], vec![0.0, T, h - T, h]];
        for (id, [x0, y0, x1, y1], along_x) in &inner {
            if *along_x {
                let a = snap(x0 + 0.5 + rng.unit() * (x1 - x0 - 1.9));
                holes.push(hole(100 + id, *id, [a, *y0, a + 0.9, *y1], (0.0, 1.0)));
                known[0].extend([a, a + 0.9]);
                known[1].extend([*y0, *y1]);
            } else {
                let a = snap(y0 + 0.4 + rng.unit() * 0.5);
                holes.push(hole(100 + id, *id, [*x0, a, *x1, a + 0.8], (1.0, 0.0)));
                known[1].extend([a, a + 0.8]);
                known[0].extend([*x0, *x1]);
            }
        }
        let f = walls(placed(&mut rng), &ws, &holes);
        for units in [metric(), imperial()] {
            let mut def = f.plan_at(1.2);
            def.measure = Some(Measure::Edges);
            let what = format!("seed {seed} {:?}: partitions at x = {x1}, {x2}, y = {ys:?}", units.primary.system);
            let made = match dimensioned(&f, &def, &units) {
                Ok(m) => m,
                Err(e) => {
                    failures.push(format!("{what}: {e}"));
                    continue;
                }
            };
            count += made.dims.len();
            let q = quantum(units.primary.system);
            let snapped = |along: usize, s: f64| {
                let of = known[along].iter().copied();
                of.min_by(|a, b| (a - s).abs().total_cmp(&(b - s).abs()))
                    .filter(|k| (k - s).abs() <= 3.0 * T_IN)
            };
            for d in &made.dims {
                let (Some(a), Some(b)) = (snapped(d.along, d.ends[0].0), snapped(d.along, d.ends[1].0)) else {
                    failures.push(format!("{what}: {d:?} ends on nothing"));
                    continue;
                };
                let allowed = if d.chain.is_some() { q } else { q / 2.0 } + T_IN;
                if (d.quanta as f64 * q - (b - a).abs()).abs() > allowed || d.text != printed(d.quanta, units.primary.system) {
                    failures.push(format!("{what}: {} for {} m", d.text, (b - a).abs()));
                }
            }
            let mut sums: BTreeMap<(u32, u32), i64> = BTreeMap::new();
            for d in &made.dims {
                if let Some((id, _, Some(parent))) = d.chain {
                    *sums.entry((id, parent)).or_default() += d.quanta;
                }
            }
            for ((id, parent), sum) in sums {
                let over = made.dims.iter().find(|d| d.index == parent).map(|d| d.quanta);
                if over != Some(sum) {
                    failures.push(format!("{what}: chain {id} sums to {sum} under {over:?}"));
                }
            }
            for (id, [x0, y0, x1, y1], along_x) in &inner {
                // Across its thickness: along y for one that runs along x.
                let (axis, faces) = if *along_x { (1, [*y0, *y1]) } else { (0, [*x0, *x1]) };
                let located = made.dims.iter().filter(|d| d.along == axis).any(|d| {
                    d.ends.iter().any(|e| faces.iter().any(|f| (e.0 - f).abs() < 1e-4))
                });
                let reported = made.unlocated.contains(&InstId(*id));
                if !located && !reported {
                    failures.push(format!("{what}: w{id} is neither located nor reported"));
                }
                if reported {
                    failures.push(format!("{what}: w{id}, square to the plan, is reported as not located"));
                }
            }
        }
    }
    assert!(count > 5000, "{count}");
    assert!(
        failures.is_empty(),
        "{} faults; the first:\n{}",
        failures.len(),
        failures.iter().take(6).cloned().collect::<Vec<_>>().join("\n")
    );
}

// ---- Level marks (13.5, 13.9, and what D1 asks of a Mark) ----

/// 13.9: metric elevations "in metres with a sign and three decimals (`+2.700`, `±0.000`)"; imperial ones "signed lengths
/// with feet always printed: `+9'-6"`, and zero is `0'-0"`".
fn elevation_text(z: f64, system: UnitSystem) -> String {
    let n = rounded(z, system);
    match system {
        UnitSystem::Metric if n == 0 => "±0.000".to_owned(),
        UnitSystem::Metric => format!("{}{}.{:03}", if z < 0.0 { '-' } else { '+' }, n / 1000, n % 1000),
        UnitSystem::Imperial if n == 0 => "0'-0\"".to_owned(),
        UnitSystem::Imperial => format!("{}{}", if z < 0.0 { '-' } else { '+' }, printed(n, system)),
    }
}

/// "A `Mark` for each level, each plate and each ridge, with name and elevation", each at its own height, with the
/// number of that height, on every elevation and section of a house with a cellar level below the datum.
#[test]
fn every_level_plate_and_ridge_is_marked_at_its_height() {
    for turn in [0.0, 30.0] {
        let mut h = home(turn);
        h.levels.push(DrawLevel {
            inst: InstId(92),
            name: "cellar".into(),
            elev: -2.4384,
            cut: 1.2,
            storey: false,
        });
        h.levels.push(DrawLevel {
            inst: LOFT,
            name: "loft".into(),
            elev: 2.7,
            cut: 1.2,
            storey: true,
        });
        let model = h.model();
        let of = marks(&model);
        let set = default_set(&h);
        let expected = [("Cellar", -2.4384), ("Ground", 0.0), ("Loft", 2.7), ("Plate", 2.7), ("Ridge", 4.2)];
        for (system, units) in [(UnitSystem::Metric, metric()), (UnitSystem::Imperial, imperial())] {
            let mut views = 0;
            for def in &set.views {
                if !matches!(def.kind, ViewKind::Elevation { .. } | ViewKind::Section { .. }) {
                    continue;
                }
                views += 1;
                let made = annotated(&model, def, &set.views, &of.of, &units).expect("a view");
                let mut got: Vec<(String, f64, i64, String)> = Vec::new();
                for p in &made.drawing.prims {
                    if let Prim2::Mark { at, value, label, .. } = p {
                        got.push((label.clone(), at.y, value.quanta, value.text.clone()));
                    }
                }
                got.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
                let labels: Vec<&str> = got.iter().map(|g| g.0.as_str()).collect();
                let wanted: Vec<&str> = expected.iter().map(|e| e.0).collect();
                assert_eq!(labels, wanted, "{} turned {turn}", def.name);
                for ((label, y, quanta, text), (_, z)) in got.iter().zip(&expected) {
                    assert!((y - z).abs() < 1e-9, "{label} stands at {y} for {z}");
                    let n = rounded(*z, system) * if *z < 0.0 { -1 } else { 1 };
                    assert_eq!(*quanta, n, "{label} in {system:?}");
                    assert_eq!(text, &elevation_text(*z, system), "{label} in {system:?}");
                }
            }
            assert_eq!(views, 6, "four elevations and two sections");
        }
    }
}
