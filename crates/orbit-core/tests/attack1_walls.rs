//! Adversarial tests of the walls track (4.4 to 4.7, 8.2): inputs the track's own tests did not try, with the expected
//! values worked out from the specification and not from the code.
#![allow(dead_code)]

mod wall_util;

use orbit_core::kernel::{check, separate, Cell, Separation};
use orbit_core::kinds::opening::{DoorSpec, OpeningSpec, Span, Up, WindowSpec};
use orbit_core::kinds::wall::joints::{band_solid, JoinClass};
use orbit_core::kinds::wall::members::{Justify, MemberSpec, PathMember};
use orbit_core::kinds::wall::railing::{railing_solid, Infill, RailingSpec};
use orbit_core::value::FacePos;
use orbit_core::{T_SNAP, V2, V3};
use wall_util::openings::{guest_id, materials, Wallside};
use wall_util::solids::{build, cut, volume};
use wall_util::*;

fn to(from: V2, angle: f64, length: f64) -> (f64, f64) {
    let p = from + turned(V2::new(length, 0.0), angle);
    (p.x, p.y)
}

// ---- Plain geometry of my own, so that no expected value comes from the code under test ----

/// A small generator with a fixed seed: the same plans on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }

    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
}

/// The distance of a point from a convex polygon given counter-clockwise; 0 inside.
fn off_polygon(p: V2, poly: &[V2]) -> f64 {
    let n = poly.len();
    let mut inside = true;
    let mut least = f64::INFINITY;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let e = b - a;
        if e.cross(p - a) < 0.0 {
            inside = false;
        }
        let t = ((p - a).dot(e) / e.dot(e)).clamp(0.0, 1.0);
        least = least.min((p - (a + e * t)).length());
    }
    if inside {
        0.0
    } else {
        least
    }
}

/// Whether two segments cross in their interiors.
fn cross_properly(a: V2, b: V2, c: V2, d: V2) -> bool {
    let side = |p: V2, q: V2, r: V2| (q - p).cross(r - p);
    side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
}

/// How deep a point lies in a cell: the least distance to one of its planes, negative outside.
fn depth(c: &Cell, p: V3) -> f64 {
    c.sides().map(|(_, s)| -s.distance(p)).fold(f64::INFINITY, f64::min)
}

// ---- Random plans (4.6) ----

/// The cells of each segment of each wall.
fn seg_cells(p: &Plan) -> Vec<Vec<Vec<Cell>>> {
    p.walls
        .iter()
        .zip(&p.joints)
        .map(|(m, j)| {
            let segs = m.member.segs.iter().zip(&j.segs);
            segs.map(|(s, bands)| bands.iter().flat_map(|b| band_solid(s, b).cells).collect())
                .collect()
        })
        .collect()
}

/// A wall of a random plan, as it can be printed and written down again.
#[derive(Clone, Debug)]
struct Drawn {
    pts: Vec<(f64, f64)>,
    closed: bool,
    t: f64,
    j: Justify,
    base: f64,
    top: f64,
    class: JoinClass,
}

impl Drawn {
    fn wall(&self) -> Wall {
        along(path(&self.pts, self.closed, &[]), self.t)
            .just(self.j)
            .from_to(self.base, self.top)
            .class(self.class)
    }
}

/// A point on a wall already drawn, somewhere in its footprint, and the direction of the segment it is on.
fn on_a_wall(rng: &mut Rng, drawn: &[Drawn]) -> (V2, V2) {
    let w = &drawn[rng.below(drawn.len())];
    let n = w.pts.len();
    let count = if w.closed { n } else { n - 1 };
    let i = rng.below(count);
    let (a, b) = (w.pts[i], w.pts[(i + 1) % n]);
    let (a, b) = (v(a.0, a.1), v(b.0, b.1));
    let u = (b - a) / (b - a).length();
    let (left, right) = w.j.offsets(w.t);
    // On the path, on a face, or anywhere between the faces.
    let across = match rng.below(4) {
        0 => 0.0,
        1 => left,
        2 => -right,
        _ => rng.range(-right, left),
    };
    let at = a + (b - a) * rng.range(0.15, 0.85) + u.perp() * across;
    (at, u)
}

/// An end of a wall already drawn, to the bit or a few millimetres off, and the direction of the segment that ends there.
fn at_an_end(rng: &mut Rng, drawn: &[Drawn]) -> Option<(V2, V2)> {
    let open: Vec<&Drawn> = drawn.iter().filter(|d| !d.closed).collect();
    if open.is_empty() {
        return None;
    }
    let w = open[rng.below(open.len())];
    let n = w.pts.len();
    let (end, before) = if rng.chance(0.5) { (w.pts[0], w.pts[1]) } else { (w.pts[n - 1], w.pts[n - 2]) };
    let (end, before) = (v(end.0, end.1), v(before.0, before.1));
    let u = (end - before) / (end - before).length();
    let off = match rng.below(3) {
        0 => V2::new(rng.range(-0.006, 0.006), rng.range(-0.006, 0.006)),
        _ => V2::new(0.0, 0.0),
    };
    Some((end + off, u))
}

fn random_plan(rng: &mut Rng) -> Vec<Drawn> {
    let ts = [0.1, 0.15, 0.2, 0.2, 0.3, 0.4];
    let mut drawn = Vec::new();
    let (w, d) = (rng.range(4.0, 9.0), rng.range(4.0, 9.0));
    let skew = rng.range(-1.5, 1.5);
    drawn.push(Drawn {
        pts: vec![(0.0, 0.0), (w, 0.0), (w + skew, d), (skew * 0.5, d)],
        closed: rng.chance(0.6),
        t: rng.pick(&ts),
        j: rng.pick(&Justify::ALL),
        base: 0.0,
        top: rng.pick(&[2.7, 2.7, 5.4]),
        class: JoinClass::Wall,
    });
    for _ in 0..1 + rng.below(6) {
        let place = |rng: &mut Rng, drawn: &[Drawn]| match rng.below(10) {
            0..=5 => Some(on_a_wall(rng, drawn)),
            6..=8 => at_an_end(rng, drawn),
            _ => None,
        };
        let Some((from, u)) = place(rng, &drawn).or_else(|| Some(on_a_wall(rng, &drawn))) else {
            continue;
        };
        let far = place(rng, &drawn);
        let to_pt = match far {
            Some((p, _)) => p,
            None => from + turned(u, rng.range(25.0, 155.0) * if rng.chance(0.5) { 1.0 } else { -1.0 }) * rng.range(1.0, 4.0),
        };
        let mut pts = vec![from];
        // A corner on the way, sometimes on a wall.
        if rng.chance(0.3) {
            let mid = if rng.chance(0.5) {
                on_a_wall(rng, &drawn).0
            } else {
                (from + to_pt) * 0.5 + V2::new(rng.range(-1.5, 1.5), rng.range(-1.5, 1.5))
            };
            pts.push(mid);
        }
        pts.push(to_pt);
        let legs: Vec<V2> = pts.windows(2).map(|w| w[1] - w[0]).collect();
        if legs.iter().any(|l| l.length() < 0.8) {
            continue;
        }
        let ways: Vec<V2> = legs.iter().map(|l| *l / l.length()).collect();
        // Not along the walls it starts and ends on: those lie in one another, which is for the verifier. And no hairpin.
        let steep = |u: V2, way: V2| u.cross(way).abs() > 0.4;
        if !steep(u, ways[0]) || far.is_some_and(|(_, u)| !steep(u, ways[ways.len() - 1])) {
            continue;
        }
        if ways.len() == 2 && !steep(ways[0], ways[1]) {
            continue;
        }
        let base = rng.pick(&[0.0, 0.0, 0.0, 1.0, 2.7]);
        drawn.push(Drawn {
            pts: pts.iter().map(|p| (p.x, p.y)).collect(),
            closed: false,
            t: rng.pick(&ts),
            j: rng.pick(&Justify::ALL),
            base,
            top: base + rng.pick(&[1.0, 2.7, 2.7, 2.7, 3.5]),
            class: rng.pick(&[
                JoinClass::Wall,
                JoinClass::Wall,
                JoinClass::Wall,
                JoinClass::Wall,
                JoinClass::Glazing,
                JoinClass::Parapet,
                JoinClass::Railing,
            ]),
        });
    }
    drawn
}

/// What the spec says of two segments: whether they have a joint (4.6: an end of one path within `T_SNAP` of the other's
/// nominal footprint, or the paths cross), and whether they run along each other.
fn joined(p: &Plan, (a, s): (usize, usize), (b, t): (usize, usize)) -> bool {
    let (ma, mb) = (&p.walls[a], &p.walls[b]);
    let (sa, sb) = (&ma.member.segs[s], &mb.member.segs[t]);
    let ends = |m: &orbit_core::kinds::wall::members::PathMember, i: usize| {
        let seg = &m.member.segs[i];
        let mut out = Vec::new();
        if !m.closed && i == 0 {
            out.push(seg.a);
        }
        if !m.closed && i + 1 == m.member.segs.len() {
            out.push(seg.b);
        }
        out
    };
    let meets = ends(ma, s).iter().any(|e| off_polygon(*e, &sb.strip) <= T_SNAP)
        || ends(mb, t).iter().any(|e| off_polygon(*e, &sa.strip) <= T_SNAP);
    meets || cross_properly(sa.a, sa.b, sb.a, sb.b)
}

fn along_each_other(p: &Plan, (a, s): (usize, usize), (b, t): (usize, usize)) -> bool {
    let (sa, sb) = (&p.walls[a].member.segs[s], &p.walls[b].member.segs[t]);
    let way = |x: V2, y: V2| (y - x) / (y - x).length();
    way(sa.a, sa.b).cross(way(sb.a, sb.b)).abs() < 0.2
}

/// Whether a wall has a member at all: a corner too tight for its thickness is refused (`E-PATH`), which is no fault.
fn sound_path(w: &Wall) -> bool {
    use orbit_core::kinds::wall::members::{MemberSpec, PathMember};
    PathMember::new(&MemberSpec {
        inst: inst(0),
        role: orbit_core::kinds::PlanRole::Encloses,
        level: None,
        path: &w.path,
        frame: orbit_core::Frame::WORLD,
        thickness: w.thickness,
        justify: w.justify,
        edges: &w.edges,
        base: w.base,
        top: Some(w.top),
    })
    .is_ok()
}

/// What was looked at in a run of random plans.
#[derive(Default, Debug)]
struct Seen {
    pairs: usize,
    undecided: usize,
    samples: usize,
    bare: usize,
}

/// What a random plan must not do, whatever else it does. Returns what is wrong, if anything.
fn judge(drawn: &[Drawn], degrees: f64, seen: &mut Seen) -> Vec<String> {
    let walls: Vec<Wall> = drawn.iter().map(Drawn::wall).collect();
    if !walls.iter().all(sound_path) {
        return Vec::new();
    }
    let p = plan_at(&walls, degrees);
    let cells = seg_cells(&p);
    let mut wrong = Vec::new();
    for (w, segs) in cells.iter().enumerate() {
        for (s, cs) in segs.iter().enumerate() {
            for c in cs {
                if let Err(e) = check::k1(c) {
                    wrong.push(format!("wall {w} segment {s}: a cell is not sound: {e:?}"));
                }
            }
        }
    }
    // No two segments that the spec joins share volume: one of them butts, or they mitre.
    let all: Vec<(usize, usize, &Cell)> = cells
        .iter()
        .enumerate()
        .flat_map(|(w, segs)| {
            segs.iter()
                .enumerate()
                .flat_map(move |(s, cs)| cs.iter().map(move |c| (w, s, c)))
        })
        .collect();
    for (i, (wa, sa, ca)) in all.iter().enumerate() {
        for (wb, sb, cb) in &all[i + 1..] {
            let (x, y) = ((*wa, *sa), (*wb, *sb));
            if wa != wb && (!joined(&p, x, y) || along_each_other(&p, x, y)) {
                continue;
            }
            seen.pairs += 1;
            match separate(ca, cb) {
                Separation::Apart(_) => {}
                Separation::Overlap { centre, radius } => {
                    // Seen with my own eyes: the witness lies well inside both cells.
                    let (da, db) = (depth(ca, centre), depth(cb, centre));
                    if da > 2.0e-4 && db > 2.0e-4 {
                        wrong.push(format!(
                            "walls {wa} (segment {sa}) and {wb} (segment {sb}) are joined and share volume: a ball of {radius:.4} m at {centre:?}, {da:.4} and {db:.4} m deep in the two"
                        ));
                    }
                }
                Separation::Undecided => seen.undecided += 1,
            }
        }
    }
    // Nothing of a wall is missing far from every other wall: joints only take what is at a joint.
    let thickest = drawn.iter().map(|d| d.t).fold(0.0, f64::max);
    let heights: Vec<f64> = {
        let mut h: Vec<f64> = drawn.iter().flat_map(|d| [d.base, d.top]).collect();
        h.sort_by(f64::total_cmp);
        h.dedup();
        h.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect()
    };
    for (w, m) in p.walls.iter().enumerate() {
        for (s, seg) in m.member.segs.iter().enumerate() {
            let length = (seg.b - seg.a).length();
            let u = (seg.b - seg.a) / length;
            let steps = (length / 0.25).ceil() as usize;
            for k in 0..=steps {
                let on_path = seg.a + u * (length * k as f64 / steps as f64);
                for off in [-seg.right + 0.004, (seg.left - seg.right) / 2.0, seg.left - 0.004] {
                    let at = on_path + u.perp() * off;
                    // Only what the drawing itself has there.
                    if off_polygon(at, &seg.strip) > 0.0 {
                        continue;
                    }
                    for z in heights.iter().filter(|z| **z > drawn[w].base && **z < drawn[w].top) {
                        seen.samples += 1;
                        let here = at.with_z(*z);
                        if all.iter().any(|(_, _, c)| depth(c, here) >= -1.0e-6) {
                            continue;
                        }
                        seen.bare += 1;
                        let others = p.walls.iter().enumerate().filter(|(o, _)| *o != w);
                        // At any height: a wall that runs through to the far face of a lower one stays flush with it above.
                        let near = others
                            .flat_map(|(_, o)| o.member.segs.iter())
                            .map(|o| off_polygon(at, &o.strip))
                            .fold(f64::INFINITY, f64::min);
                        if near > 3.0 * thickest {
                            wrong.push(format!(
                                "wall {w} segment {s} has nothing at {here:?}, {near:.3} m from every other wall"
                            ));
                        }
                    }
                }
            }
        }
    }
    wrong
}

fn show(drawn: &[Drawn]) -> String {
    let mut out = String::new();
    for d in drawn {
        out.push_str(&format!("  {d:?}\n"));
    }
    out
}

/// Walls drawn onto one another the way plans are: a shell, and walls from points on it and on each other, in any
/// thickness, justification, class and storey. Whatever the solver makes of that, members that the spec joins (4.6) never
/// share volume: "every other member butts the faces already present", "split in two by that member's two faces".
#[test]
fn random_plans_have_no_overlap_where_walls_are_joined() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut failures = Vec::new();
    let mut seen = Seen::default();
    let cases: usize = std::env::var("ATTACK_CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(400);
    for case in 0..cases {
        let drawn = random_plan(&mut rng);
        let degrees = if case % 2 == 0 { 0.0 } else { rng.range(0.0, 360.0) };
        let wrong = judge(&drawn, degrees, &mut seen);
        if !wrong.is_empty() {
            failures.push(format!("case {case} at {degrees} degrees:\n{}{}", show(&drawn), wrong.join("\n")));
        }
    }
    eprintln!("{seen:?}");
    assert!(
        failures.is_empty(),
        "{} plans:\n{}",
        failures.len(),
        failures.iter().take(4).cloned().collect::<Vec<_>>().join("\n\n")
    );
}

// ---- The gate (step 4): `cargo test --workspace` fails in `wall_joint_props::a_star_is_tiled` ----

/// As in `wall_joint_props.rs`: the parallelogram two walls have in common.
fn shared(p: &Plan, a: usize, b: usize) -> Vec<V2> {
    let faces = |w: usize| {
        let s = &p.walls[w].member.segs[0];
        let u = (s.b - s.a) / (s.b - s.a).length();
        (s.a - u.perp() * s.right, s.a + u.perp() * s.left, u)
    };
    let ((ar, al, u), (br, bl, w)) = (faces(a), faces(b));
    let meet = |p: V2, q: V2| p + u * ((q - p).cross(w) / u.cross(w));
    let mut out = vec![meet(ar, br), meet(ar, bl), meet(al, bl), meet(al, br)];
    if shoelace(&out) < 0.0 {
        out.reverse();
    }
    out
}

/// As in `wall_joint_props.rs`: where wall `a` may be once it is joined to `b`.
fn may_be(p: &Plan, a: usize, b: usize) -> Vec<V2> {
    let (s, o) = (&p.walls[a].member.segs[0], &p.walls[b].member.segs[0]);
    let u = (s.b - s.a) / (s.b - s.a).length();
    let turn = u.cross((o.b - o.a) / (o.b - o.a).length()).abs();
    let mut ends = [[0.0, (s.b - s.a).length()]; 2];
    let faces = [-s.right, s.left].map(|off| s.a + u.perp() * off);
    let near = |x: V2| (x - o.a).length().min((x - o.b).length());
    let at_start = near(s.a) < near(s.b);
    for (face, [from, to]) in faces.iter().zip(&mut ends) {
        let mut on = Vec::new();
        if turn < 0.707 {
            let half = (s.left + s.right).max(o.left + o.right) / 2.0;
            on.extend([*from - half, *to + half]);
        } else {
            let here = |v: &V2| (*v - *face).dot(u.perp()).abs() < 1e-9;
            let common = shared(p, a, b);
            on.extend(common.iter().filter(|v| here(v)).map(|v| (*v - *face).dot(u)));
        }
        for t in on {
            if at_start {
                *from = from.min(t);
            } else {
                *to = to.max(t);
            }
        }
    }
    let [r, l] = ends;
    let [fr, fl] = faces;
    vec![fr + u * r[0], fr + u * r[1], fl + u * l[1], fl + u * l[0]]
}

/// The star proptest shrank to when the workspace run failed (the property draws fresh seeds on every run). The walls the
/// joint solver builds for it are sound and disjoint; what panics is the property's own measure, which folds
/// `Region2::subtract` over convex polygons and so walks into a debug assertion of the kernel (`Cell::prism_in`, K1: "a
/// vertex is 0.0497 m above plane 0") on a piece with an edge of 30 micrometres that an earlier subtraction returned.
/// Fails in debug builds, which is what `cargo test --workspace` runs.
#[test]
fn the_star_that_failed_the_gate_is_sound_and_its_measure_does_not_panic() {
    let angles = [
        346.00846573548813,
        414.41920469106094,
        467.08894928612744,
        523.474849695382,
        573.8246579120181,
        644.3275439058891,
    ];
    let ts = [0.3, 0.1, 0.1, 0.2, 0.2, 0.1];
    let c = V2::new(1.0, 2.0);
    let walls: Vec<Wall> = (0..6)
        .map(|i| {
            let ends = [(c.x, c.y), to(c, angles[i], 4.0)];
            if i == 0 {
                wall(&[ends[1], ends[0]], ts[i]).class(JoinClass::Glazing)
            } else {
                wall(&ends, ts[i])
            }
        })
        .collect();
    let p = plan(&walls);
    // The code under test did its part.
    p.check_disjoint();
    for cell in p.cells.iter().flatten() {
        assert_eq!(check::k1(cell), Ok(()));
    }
    let there = p.at(1.0);
    let pairs = (0..6).flat_map(|a| (0..6).map(move |b| (a, b))).filter(|(a, b)| a != b);
    let may: Vec<Vec<V2>> = pairs.map(|(a, b)| may_be(&p, a, b)).collect();
    for ring in &may {
        assert!(shoelace(ring) > 0.0, "the polygons taken away are convex and counter-clockwise");
    }
    let measure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        may.iter().fold(there.clone(), |rest, r| rest.subtract(&region(r))).area()
    }));
    assert!(
        measure.is_ok(),
        "the measure of `a_star_is_tiled` panics in the kernel on a star whose walls are sound: the gate fails on some seeds"
    );
}

// ---- W-WALL-NEAR (4.6) ----

/// The footprint of a straight wall drawn from `a` to `b`, centred, by hand: counter-clockwise.
fn footprint(a: (f64, f64), b: (f64, f64), t: f64) -> Vec<V2> {
    let (a, b) = (v(a.0, a.1), v(b.0, b.1));
    let u = (b - a) / (b - a).length();
    let n = u.perp() * (t / 2.0);
    vec![a - n, b - n, b + n, a + n]
}

/// The control: an end 11 mm short of the face it runs at is reported, with the gap. This passes.
#[test]
fn an_end_that_stops_short_of_the_face_in_front_of_it_is_near() {
    let p = plan(&[
        wall(&[(-3.0, 0.0), (3.0, 0.0)], 0.2),
        wall(&[(0.0, 3.0), (0.0, 0.111)], 0.2),
    ]);
    assert_eq!(p.near[1].len(), 1);
    assert_eq!(p.near[1][0].end, 1);
    assert!((p.near[1][0].gap - 0.011).abs() < 1.0e-6);
    assert!(p.near[0].is_empty());
}

/// 4.6: "An end between 10 mm and one thickness away [from that member's nominal footprint] draws `W-WALL-NEAR`". A corner
/// that was not closed: the second wall starts 50 mm to the side of and 150 mm beyond the end of the first. Each end is
/// more than 10 mm and less than one thickness (200 mm) from the other wall's footprint, and neither is reported, because
/// the code looks only along the line of the wall for something in front of the end.
#[test]
fn a_corner_that_does_not_close_draws_w_wall_near() {
    let (a, b) = ([(0.0, 0.0), (5.0, 0.0)], [(5.05, 0.15), (5.05, 4.0)]);
    let t = 0.2;
    // By hand: the end of the first is 150 mm under the second; the start of the second is 50 mm right of and 50 mm above
    // the corner (5, 0.1) of the first, 70.7 mm away.
    let first_to_second = off_polygon(v(5.0, 0.0), &footprint(b[0], b[1], t));
    let second_to_first = off_polygon(v(5.05, 0.15), &footprint(a[0], a[1], t));
    assert!((first_to_second - 0.15).abs() < 1e-12);
    assert!((second_to_first - 0.05 * 2f64.sqrt()).abs() < 1e-12);
    for gap in [first_to_second, second_to_first] {
        assert!(gap > T_SNAP && gap <= t);
    }
    let p = plan(&[wall(&a, t), wall(&b, t)]);
    // Nothing joins them: both keep their drawn length.
    assert!((p.volume(0) - 5.0 * t * 2.7).abs() < 1e-4);
    assert!((p.volume(1) - 3.85 * t * 2.7).abs() < 1e-4);
    assert!(
        !p.near[0].is_empty() && !p.near[1].is_empty(),
        "an open corner goes unreported: near = {:?}",
        p.near
    );
}

/// The same rule for an end that went through a wall and stops just past its far face: 11 mm and 50 mm past are more than
/// `T_SNAP` and less than a thickness from the footprint, so the end does not meet (the wall is split, `N-WALL-CROSS`, and a
/// stub of 11 mm or 50 mm is left on the far side) and `W-WALL-NEAR` is owed. None is given.
#[test]
fn an_end_just_past_the_far_face_draws_w_wall_near() {
    for past in [0.011, 0.05] {
        let end = (0.0, -0.15 - past);
        let p = plan(&[
            wall(&[(-3.0, 0.0), (3.0, 0.0)], 0.3),
            wall(&[(0.0, 3.0), end], 0.2),
        ]);
        let gap = off_polygon(v(end.0, end.1), &footprint((-3.0, 0.0), (3.0, 0.0), 0.3));
        assert!((gap - past).abs() < 1e-12 && gap > T_SNAP && gap <= 0.2);
        // What is built: the thinner wall less the 300 mm of the crossing, the stub included.
        assert!((p.volume(1) - (2.85 + past) * 0.2 * 2.7).abs() < 1e-4);
        assert_eq!(p.crossings[1].len(), 1);
        assert!(
            p.near[1].iter().any(|n| n.end == 1),
            "a stub of {} mm past the far face goes unreported: near = {:?}",
            past * 1000.0,
            p.near
        );
    }
}

// ---- Niches (4.4, 8.2, 12.3 H1) ----

/// Two niches 80 mm deep, back to back in a wall 300 mm thick, leave 140 mm of wall between them. They share no volume
/// (H1 clause 1: "a niche: between the face plane and its own back plane"), so "clear of other voids" holds and neither
/// clause 2 nor a margin (an `opening` has none) stands in the way. The host refuses the second with `E-OPENING-OVERLAP`,
/// because it compares the profiles on the face and never the depths.
#[test]
fn niches_back_to_back_share_nothing_and_are_admitted() {
    let b = build(&[wall(&[(1.0, 2.0), (6.0, 2.0)], 0.3)], &[], 0.0);
    let (right, left) = (Wallside::new(&b, 0, "right"), Wallside::new(&b, 0, "left"));
    let at = FacePos::Center;
    let niche = OpeningSpec {
        at: &at,
        width: Span::Length(0.6),
        height: Span::Length(0.6),
        sill: Some(Up::Length(1.0)),
        profile: None,
        depth: Some(0.08),
    };
    let first = right.lay(&[], "niche", |h| niche.void(h, guest_id(0))).unwrap();
    let second = left.with(&[], |h| niche.void(h, guest_id(1))).unwrap();
    assert!(first.niche && second.niche);
    // Independently: cut both out. The kernel checks K1 to K6 on the way; each takes its own 0.6 x 0.6 x 0.08 and the two
    // have nothing in common.
    let done = cut(&right.cells, &[first.clone(), second.clone()]);
    for removed in &done.removed {
        assert!((volume(removed) - 0.6 * 0.6 * 0.08).abs() < 1e-5);
    }
    assert!((volume(&done.body) - (5.0 * 0.3 * 2.7 - 2.0 * 0.6 * 0.6 * 0.08)).abs() < 1e-4);
    let admitted = left.with(&[first.clone()], |h| h.admit(&second, "niche"));
    assert!(
        admitted.is_ok(),
        "{}",
        admitted.err().map(|e| format!("{}: {}", e.code, e.message)).unwrap_or_default()
    );
}

// ---- Cost (step 1: "hidden quadratic or worse cost") ----

fn tees(n: usize) -> Vec<Wall> {
    let mut walls = vec![wall(&[(-1.0, 0.0), (n as f64, 0.0)], 0.1)];
    for i in 0..n {
        let x = i as f64 + 0.5;
        walls.push(wall(&[(x, 0.0), (x, 2.0)], 0.2));
    }
    walls
}

/// One long wall with a partition every metre. Four times the partitions cost about forty times as long (release: 50 take
/// 11 ms, 100 take 64 ms, 200 take 440 ms), where walls that have nothing to do with one another cost in proportion. The
/// bound here is that of a quadratic, with nothing to spare for worse.
#[test]
fn many_partitions_on_one_wall_cost_no_worse_than_quadratic() {
    let time = |n: usize| {
        let walls = tees(n);
        let best = (0..3).map(|_| {
            let t = std::time::Instant::now();
            let p = plan(&walls);
            assert_eq!(p.cells[0].len(), n + 1);
            t.elapsed().as_secs_f64()
        });
        best.fold(f64::INFINITY, f64::min)
    };
    let (small, large) = (time(50), time(200));
    assert!(
        large <= 16.0 * small * 1.25,
        "50 partitions: {small:.4} s, 200 partitions: {large:.4} s, {:.1} times as long",
        large / small
    );
}

// ---- What held (kept as regression tests; every expected number is worked out by hand) ----

/// The deepest ball two walls of a plan share.
fn deepest_overlap(p: &Plan, a: usize, b: usize) -> f64 {
    let mut worst: f64 = 0.0;
    for ca in &p.cells[a] {
        for cb in &p.cells[b] {
            if let Separation::Overlap { centre, .. } = separate(ca, cb) {
                worst = worst.max(depth(ca, centre).min(depth(cb, centre)));
            }
        }
    }
    worst
}

#[track_caller]
fn volumes(p: &Plan, want: &[f64]) {
    for (i, w) in want.iter().enumerate() {
        assert!((p.volume(i) - w).abs() < 2e-4, "wall {i}: {} m³, not {w}", p.volume(i));
        for j in i + 1..want.len() {
            assert!(deepest_overlap(p, i, j) < 1e-4, "walls {i} and {j} share volume");
        }
    }
}

#[test]
fn corners_drawn_in_many_ways_share_nothing_and_keep_their_area() {
    let h = 2.7;
    let a = [(0.0, 0.0), (5.0, 0.0)];
    // Two ends at one point: a mitre, each wall its centre length.
    volumes(&plan(&[wall(&a, 0.2), wall(&[(5.0, 0.0), (5.0, 4.0)], 0.2)]), &[1.0 * h, 0.8 * h]);
    // The second starts at the outer corner of the first's end and laps it: a mitre from inner to outer corner.
    volumes(&plan(&[wall(&a, 0.2), wall(&[(4.9, -0.1), (4.9, 4.0)], 0.2)]), &[0.98 * h, 0.8 * h]);
    // The second stands against the end of the first: the first (earlier) runs through, the second butts its side.
    volumes(&plan(&[wall(&a, 0.2), wall(&[(5.1, -0.1), (5.1, 4.0)], 0.2)]), &[5.2 * 0.2 * h, 3.9 * 0.2 * h]);
    // A thicker second wall runs through to the far face of the first.
    volumes(&plan(&[wall(&a, 0.2), wall(&[(5.0, 0.0), (5.0, 4.0)], 0.3)]), &[4.85 * 0.2 * h, 4.1 * 0.3 * h]);
    // In one line: end to end, lapping by 100 mm, and 5 mm apart (within `T_SNAP`, so closed).
    for x in [5.0, 4.9, 5.005] {
        volumes(&plan(&[wall(&a, 0.2), wall(&[(x, 0.0), (10.0, 0.0)], 0.2)]), &[1.0 * h, 1.0 * h]);
    }
    volumes(&plan(&[wall(&a, 0.2), wall(&[(4.9, 0.0), (10.0, 0.0)], 0.1)]), &[1.0 * h, 0.5 * h]);
    // An end 9 mm past the far face of a thicker wall meets it: no stub, cut at the near face.
    let through = [(-3.0, 0.0), (3.0, 0.0)];
    volumes(&plan(&[wall(&through, 0.3), wall(&[(0.0, 3.0), (0.0, -0.159)], 0.2)]), &[6.0 * 0.3 * h, 2.85 * 0.2 * h]);
    // A shell 8 by 6 with its outer faces on the outline (48 - 7.6 x 5.6 = 5.44 m²), and walls at its corner.
    let shell = || along(rect(8.0, 6.0), 0.2);
    volumes(&plan(&[shell(), wall(&[(8.0, 0.0), (12.0, 0.0)], 0.2)]), &[5.44 * h, 0.8 * h]);
    // Off the corner at 45 degrees: the square end is fitted round the corner, which adds two triangles, 0.01 m² in all.
    let slant = 18f64.sqrt();
    volumes(&plan(&[shell(), wall(&[(8.0, 0.0), (11.0, -3.0)], 0.2)]), &[5.44 * h, (slant * 0.2 + 0.01) * h]);
    // Into the corner at 45 degrees, 100 mm thick: it loses the 283 mm through the corner and the two triangles beside
    // the inner corner (0.0025 m²).
    let lost = 0.1 * 0.08f64.sqrt() + 0.0025;
    volumes(&plan(&[shell(), wall(&[(8.0, 0.0), (5.0, 3.0)], 0.1)]), &[5.44 * h, (slant * 0.1 - lost) * h]);
}

/// The case the engineer could not promise: ends given on faces that contradict the order by thickness.
#[test]
fn ends_given_on_faces_against_the_order_leave_no_overlap() {
    for (ta, tb, tc) in [(0.3, 0.1, 0.2), (0.2, 0.2, 0.2), (0.3, 0.2, 0.1)] {
        for at in [(0.0, 0.0), (-tb / 2.0, 0.0)] {
            let p = plan(&[
                wall(&[(-4.0, 0.0), at], ta).on_face(1, 1, (-tb / 2.0, 0.0), (-1.0, 0.0)),
                wall(&[(0.0, 4.0), (0.0, 0.0)], tb),
                wall(&[(0.0, -4.0), (0.0, 0.0)], tc),
            ]);
            for (i, j) in [(0, 1), (0, 2), (1, 2)] {
                assert!(deepest_overlap(&p, i, j) < 1e-4);
            }
            // The wall given on the face ends in that face, whatever the thicknesses.
            assert!((p.volume(0) - (4.0 - tb / 2.0) * ta * 2.7).abs() < 2e-4);
            for cell in p.cells.iter().flatten() {
                assert_eq!(check::k1(cell), Ok(()));
            }
        }
    }
}

fn member_of(w: &Wall) -> Result<(), String> {
    let spec = MemberSpec {
        inst: inst(0),
        role: orbit_core::kinds::PlanRole::Encloses,
        level: None,
        path: &w.path,
        frame: orbit_core::Frame::WORLD,
        thickness: w.thickness,
        justify: w.justify,
        edges: &w.edges,
        base: w.base,
        top: Some(w.top),
    };
    PathMember::new(&spec).map(|_| ()).map_err(|e| format!("{e:?}"))
}

/// Paths and sizes nobody should draw: each is refused or built, and nothing panics.
#[test]
fn degenerate_walls_are_refused_or_built_and_never_panic() {
    let (nan, inf) = (f64::NAN, f64::INFINITY);
    let closed = |pts: &[(f64, f64)]| along(path(pts, true, &[]), 0.2);
    let refused: Vec<Wall> = vec![
        wall(&[(0.0, 0.0)], 0.2),
        wall(&[], 0.2),
        wall(&[(1.0, 1.0), (1.0, 1.0)], 0.2),
        wall(&[(0.0, 0.0), (3.0, 0.0), (3.0, 0.0001), (6.0, 3.0)], 0.2),
        wall(&[(0.0, 0.0), (3.0, 0.0), (0.0, 0.0)], 0.2),
        wall(&[(0.0, 0.0), (3.0, 0.0), (0.0, 0.01)], 0.2),
        wall(&[(0.0, 0.0), (nan, 0.0)], 0.2),
        wall(&[(0.0, 0.0), (inf, 0.0)], 0.2),
        wall(&[(0.0, 0.0), (3.0, 0.0)], nan),
        wall(&[(0.0, 0.0), (3.0, 0.0)], 0.0),
        wall(&[(0.0, 0.0), (3.0, 0.0)], -0.2),
        wall(&[(0.0, 0.0), (3.0, 0.0)], inf),
        wall(&[(0.0, 0.0), (1.0e9, 0.0)], 0.2),
        wall(&[(9000.0, 0.0), (9003.0, 0.0)], 0.2),
        wall(&[(0.0, 0.0), (0.0005, 0.0)], 0.0005),
        closed(&[(0.0, 0.0), (3.0, 0.0)]),
        closed(&[(0.0, 0.0), (3.0, 3.0), (3.0, 0.0), (0.0, 3.0)]),
        wall(&[(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (1.5, -3.0)], 0.2),
        closed(&[(0.0, 0.0), (3.0, 0.0), (3.0, 0.3), (0.0, 0.3)]),
    ];
    for w in &refused {
        assert!(member_of(w).is_err(), "{:?} at {} thick", w.path.pts, w.thickness);
    }
    let built: Vec<(Wall, f64)> = vec![
        // A point given twice, and a vertex on the line: the wall of its length.
        (wall(&[(0.0, 0.0), (3.0, 0.0), (3.0, 0.0), (3.0, 3.0)], 0.2), 6.0 * 0.2),
        (wall(&[(0.0, 0.0), (3.0, 0.0), (6.0, 0.0)], 0.2), 6.0 * 0.2),
        (wall(&[(8000.0, 8000.0), (8003.0, 8000.0)], 0.2), 3.0 * 0.2),
        // Clockwise, and with the first point given again at the end: 9 - 2.6² = 2.24 m².
        (closed(&[(0.0, 0.0), (0.0, 3.0), (3.0, 3.0), (3.0, 0.0)]), 2.24),
        (closed(&[(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (0.0, 3.0), (0.0, 0.0)]), 2.24),
    ];
    for (w, area) in &built {
        assert_eq!(member_of(w), Ok(()));
        let p = plan(&[w.clone()]);
        assert!((p.volume(0) - area * 2.7).abs() < 2e-4, "{} m³, not {}", p.volume(0), area * 2.7);
    }
}

/// 12.3 H1 clause 3 at its limit: a window in the outside face of a shell 200 mm thick has 50 mm of wall beside it on the
/// back only from 250 mm off the outside corner; in the inside face from 50 mm off the inside corner.
#[test]
fn a_window_by_a_corner_needs_its_margin_on_the_back_of_the_wall() {
    let b = build(&[along(rect(8.0, 6.0), 0.2)], &[], 0.0);
    let ask = |face: &str, at: FacePos| {
        let side = Wallside::new(&b, 0, face);
        side.lay(&[], "window", |h| WindowSpec::at(&at).void(h, guest_id(0))).map(|v| v.u)
    };
    assert!(ask("south", FacePos::Left(0.249)).is_err());
    assert!(ask("south", FacePos::Right(0.249)).is_err());
    let u = ask("south", FacePos::Left(0.251)).unwrap();
    assert!((u[0] - 0.251).abs() < 1e-9 && (u[1] - 1.451).abs() < 1e-9);
    assert!(ask("south.inside", FacePos::Left(0.049)).is_err());
    assert!(ask("south.inside", FacePos::Left(0.051)).is_ok());
    // On the inside face, 7.6 m long, the path runs from right to left: `start` is at the right.
    let u = ask("south.inside", FacePos::Start(0.051)).unwrap();
    assert!((u[1] - (7.6 - 0.051)).abs() < 1e-9 && (u[0] - (7.6 - 1.251)).abs() < 1e-9);
    // 8.2: the void of the default door is the leaf and its frame, 1.02 by 2.16, and 848 mm are clear.
    let at = FacePos::Center;
    let door = DoorSpec::at(&at);
    let side = Wallside::new(&b, 0, "south");
    let void = side.lay(&[], "door", |h| door.void(h, guest_id(0))).unwrap();
    assert!((void.rough_width() - 1.02).abs() < 1e-9 && (void.rough_height() - 2.16).abs() < 1e-9);
    assert!((void.u[0] - 3.49).abs() < 1e-9 && void.v[0].abs() < 1e-9);
    assert!((door.clear_width() - 0.848).abs() < 1e-12);
    assert!(door.build(&void, &materials()).is_ok());
}

/// 7.7 and 8.2 over many lengths: between two members of a baluster railing there are never more than 100 mm clear, posts
/// stand at both ends and no further apart than `post_spacing`, and the rail runs the whole length at 1.0 m.
#[test]
fn a_railing_of_any_length_has_no_gap_over_100_mm() {
    let mut rng = Rng(77);
    for case in 0..400 {
        let l = if case < 40 { 0.25 + case as f64 * 0.013 } else { rng.range(0.2, 14.0) };
        let spacing = rng.pick(&[1.2, 1.2, 0.9, 2.0, 0.3, 1.0]);
        let run = wall(&[(0.0, 0.0), (l, 0.0)], 0.04).from_to(0.0, 1.0).class(JoinClass::Railing);
        let p = plan(&[run]);
        let spec = RailingSpec { run: &p.walls[0], infill: Infill::Balusters, post_spacing: spacing };
        let Ok(s) = railing_solid(&spec, &p.joints[0], &[]) else {
            continue;
        };
        let upright = s.cells.iter().filter(|c| c.aabb().min.z < 0.5 && c.aabb().max.z > 0.5);
        let mut spans: Vec<(f64, f64, bool)> =
            upright.map(|c| (c.aabb().min.x, c.aabb().max.x, &*c.tag.role == "post")).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(spans[0].2 && spans[0].0.abs() < 1e-4, "length {l}");
        assert!(spans[spans.len() - 1].2 && (spans[spans.len() - 1].1 - l).abs() < 1e-4, "length {l}");
        for w in spans.windows(2) {
            assert!(w[1].0 - w[0].1 <= 0.1 + 2e-6, "length {l}: {} m clear", w[1].0 - w[0].1);
        }
        let posts: Vec<f64> = spans.iter().filter(|s| s.2).map(|s| (s.0 + s.1) / 2.0).collect();
        for w in posts.windows(2) {
            assert!(w[1] - w[0] <= spacing + 2e-6, "length {l}: posts {} m apart", w[1] - w[0]);
        }
        let rail = s.cells.iter().filter(|c| &*c.tag.role == "rail").map(Cell::aabb);
        let (from, to, top) = rail.fold((f64::INFINITY, 0.0, 0.0), |(a, b, t): (f64, f64, f64), r| {
            (a.min(r.min.x), b.max(r.max.x), t.max(r.max.z))
        });
        assert!(from.abs() < 1e-4 && (to - l).abs() < 1e-4 && (top - 1.0).abs() < 1e-4, "length {l}");
    }
}

/// The second property that failed in a workspace run, `order_does_not_change_what_is_there`, at the input proptest shrank
/// to. Again the walls are sound and disjoint in both orders; the panic (K1, "a vertex is 0.0000517 m above plane 0", from
/// the debug assertion in `Cell::prism_in`) comes when the property's `sound` folds `Region2::union` over the pieces of the
/// section of the plan in reversed order.
#[test]
fn the_plan_that_failed_the_gate_is_sound_in_both_orders_and_its_measure_does_not_panic() {
    use orbit_core::kernel::Region2;
    let x = [4.515524812681016, 1.0, 6.930728035240477, 1.2498578193714176];
    let ts = [0.1, 0.1, 0.3, 0.1];
    let turn = 231.97310583929254;
    let mut walls = vec![along(rect(8.0, 6.0), 0.2)];
    for (i, (x, t)) in x.iter().zip(&ts).enumerate() {
        let y = 0.9 + 1.2 * i as f64;
        walls.push(match i % 3 {
            0 => wall(&[(*x, 0.1), (*x, 5.9)], *t),
            1 => wall(&[(-1.0, y), (9.0, y)], *t),
            _ => wall(&[(0.1, y), (*x, y)], *t),
        });
    }
    let forward = plan_at(&walls, turn);
    walls.reverse();
    let reversed = plan_at(&walls, turn);
    for p in [&forward, &reversed] {
        p.check_disjoint();
        for cell in p.cells.iter().flatten() {
            assert_eq!(check::k1(cell), Ok(()));
        }
    }
    // By hand: the shell (5.44 m²) and the four walls, less what each loses where it meets or crosses another, is the
    // same whichever wall is cut; the two orders agree on the volume to within a thousandth.
    let total = |p: &Plan| (0..5).map(|i| p.volume(i)).sum::<f64>();
    assert!((total(&forward) - total(&reversed)).abs() < 2.7e-3);
    let measure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let there = reversed.at(1.0);
        let one = |r: &Vec<[i64; 2]>| Region2 { pieces: vec![r.clone()] };
        there.pieces.iter().fold(Region2::default(), |u, r| u.union(&one(r))).area()
    }));
    assert!(
        measure.is_ok(),
        "the measure of `order_does_not_change_what_is_there` panics in the kernel on a plan whose walls are sound"
    );
}
