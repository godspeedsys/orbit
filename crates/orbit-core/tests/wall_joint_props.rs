//! Properties of the joints (14): what they cut tiles the walls as drawn, with no overlap and no gap, in any position.

mod wall_util;

use orbit_core::kernel::{check, separate, Region2, Separation};
use orbit_core::kinds::wall::joints::JoinClass;
use orbit_core::kinds::wall::members::Justify;
use orbit_core::{RES, T_SNAP, V2};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use wall_util::*;

/// The case count with a fixed seed, so that every run looks at the same plans, or `ORBIT_WALL_CASES` for a longer run on
/// plans of its own.
fn cases(n: u32) -> ProptestConfig {
    let set = std::env::var("ORBIT_WALL_CASES")
        .ok()
        .and_then(|n| n.parse().ok());
    ProptestConfig {
        cases: set.unwrap_or(n),
        rng_seed: set.map_or(RngSeed::Fixed(46), |_| RngSeed::Random),
        failure_persistence: None,
        max_global_rejects: 1_000_000,
        ..ProptestConfig::default()
    }
}

/// The area of what lies in `a` and in no polygon of `b`.
fn outside(a: &Region2, b: &[Vec<V2>]) -> f64 {
    area(&less(&rings(a), b))
}

/// What rounding to the lattice may leave of regions a few metres round, in square metres.
const CRUMBS: f64 = 3.0e-4;

fn justify() -> impl Strategy<Value = Justify> {
    prop::sample::select(Justify::ALL.to_vec())
}

fn to(from: V2, angle: f64, length: f64) -> (f64, f64) {
    let p = from + turned(V2::new(length, 0.0), angle);
    (p.x, p.y)
}

/// All cells are sound, no two share volume, and their areas add up to what is there: no overlap.
#[track_caller]
fn sound(p: &Plan, z: f64) -> Region2 {
    p.check_disjoint();
    for c in p.cells.iter().flatten() {
        assert_eq!(check::k1(c), Ok(()));
    }
    let there = p.at(z);
    let pieces = rings(&there);
    let twice = (0..pieces.len()).flat_map(|i| (0..i).map(move |j| (i, j)));
    let twice: f64 = twice
        .map(|(i, j)| shoelace(&common(&pieces[i], &pieces[j])))
        .sum();
    within(twice, 0.0, CRUMBS);
    there
}

/// The polygon two endless walls have in common: the corner between them.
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

/// All that a wall may be at a corner with another: its strip, each face going on as far as the corner does. Where the two
/// are nearly in line there is no such corner, and it may go on by half a thickness.
fn may_be(p: &Plan, a: usize, b: usize) -> Vec<V2> {
    let (s, o) = (&p.walls[a].member.segs[0], &p.walls[b].member.segs[0]);
    let u = (s.b - s.a) / (s.b - s.a).length();
    let turn = u.cross((o.b - o.a) / (o.b - o.a).length()).abs();
    let mut ends = [[0.0, (s.b - s.a).length()]; 2];
    let faces = [-s.right, s.left].map(|off| s.a + u.perp() * off);
    // The joint is at the end of `a` that is nearer to `b`.
    let near = |x: V2| (x - o.a).length().min((x - o.b).length());
    let at_start = near(s.a) < near(s.b);
    for (face, [from, to]) in faces.iter().zip(&mut ends) {
        let mut on = Vec::new();
        if turn < 0.707 {
            let half = (s.left + s.right).max(o.left + o.right) / 2.0;
            on.extend([*from - half, *to + half]);
        } else {
            let here = |v: &V2| (*v - *face).dot(u.perp()).abs() < 1e-9;
            on.extend(
                shared(p, a, b)
                    .iter()
                    .filter(|v| here(v))
                    .map(|v| (*v - *face).dot(u)),
            );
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

/// The tip of the strip of `a` past the outer face of `b`. A wall that runs through to the far face of a thinner one at a
/// slant ends flush with it, and one corner of its square end would stick out.
fn tip(p: &Plan, a: usize, b: usize) -> Vec<V2> {
    let (s, o) = (&p.walls[a].member.segs[0], &p.walls[b].member.segs[0]);
    let n = ((o.b - o.a) / (o.b - o.a).length()).perp();
    // The far side of `b` is the one away from the free end of `a`.
    let free = if (s.a - o.a).length().min((s.a - o.b).length()) > 1.0 {
        s.a
    } else {
        s.b
    };
    let (n, off) = if (free - o.a).dot(n) > 0.0 {
        (-n, o.right)
    } else {
        (n, o.left)
    };
    let beyond = |v: V2| (v - o.a).dot(n) - off;
    let mut out = Vec::new();
    for (i, v) in s.strip.iter().enumerate() {
        let w = s.strip[(i + 1) % s.strip.len()];
        let (f, g) = (beyond(*v), beyond(w));
        if f >= 0.0 {
            out.push(*v);
        }
        if f * g < 0.0 {
            out.push(*v + (w - *v) * (f / (f - g)));
        }
    }
    out
}

fn sides(ring: &[V2]) -> impl Iterator<Item = (V2, V2)> + '_ {
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
}

/// The least width of a convex polygon.
fn width(ring: &[V2]) -> f64 {
    let over = sides(ring)
        .filter(|(a, b)| (*b - *a).length() > 1e-4)
        .map(|(a, b)| {
            let n = ((b - a) / (b - a).length()).perp();
            ring.iter()
                .map(|v| (*v - a).dot(n).abs())
                .fold(0.0, f64::max)
        });
    over.fold(f64::INFINITY, f64::min)
}

/// The length of edge two polygons have in common.
fn contact(a: &[V2], b: &[V2]) -> f64 {
    let mut out = 0.0;
    for (p, q) in sides(a).filter(|(p, q)| (*q - *p).length() > 1e-3) {
        let l = (q - p).length();
        let u = (q - p) / l;
        for (r, s) in sides(b) {
            if (r - p).dot(u.perp()).abs() < 1e-4 && (s - p).dot(u.perp()).abs() < 1e-4 {
                let (r, s) = ((r - p).dot(u), (s - p).dot(u));
                out += (r.max(s).min(l) - r.min(s).max(0.0)).max(0.0);
            }
        }
    }
    out
}

/// Angles of `n` arms round a point, no two closer than 50 degrees.
fn arms(n: usize) -> impl Strategy<Value = Vec<f64>> {
    let room = 360.0 - 50.0 * n as f64;
    (0.0..360.0, prop::collection::vec(0.01f64..1.0, n)).prop_map(move |(first, parts)| {
        let sum: f64 = parts.iter().sum();
        let mut at = first;
        parts
            .iter()
            .map(|p| {
                at += 50.0 + room * p / sum;
                at
            })
            .collect()
    })
}

proptest! {
    #![proptest_config(cases(96))]

    /// A closed outline: the segments tile the ring between the outline and the outline moved in by the thickness.
    #[test]
    fn a_ring_is_tiled(
        radii in prop::collection::vec(3.0f64..6.0, 3..9),
        t in 0.05f64..0.4,
        turn in 0.0f64..360.0,
    ) {
        let n = radii.len() as f64;
        let points: Vec<(f64, f64)> = radii
            .iter()
            .enumerate()
            .map(|(i, r)| to(V2::ZERO, 360.0 * i as f64 / n, *r))
            .collect();
        let path = path(&points, true, &[]);
        let (outer, inner) = (shoelace(&path.pts), path.offset(t));
        prop_assume!(inner.is_ok());
        let inner = shoelace(&inner.unwrap().pts);
        let p = plan_at(&[along(path, t)], turn);
        let there = sound(&p, 1.0);
        within(there.area(), outer - inner, 1e-3);
        prop_assert!(outside(&there, &p.strips()) < CRUMBS);
    }

    /// Two walls that cross: together they are the two strips as drawn.
    #[test]
    fn a_crossing_is_tiled(
        angle in 15.0f64..165.0,
        (t, s) in (0.05f64..0.4, 0.05f64..0.4),
        (j, k) in (justify(), justify()),
        turn in 0.0f64..360.0,
    ) {
        let c = V2::new(20.0, 10.0);
        let walls = [
            wall(&[to(c, 0.0, -5.0), to(c, 0.0, 5.0)], t).just(j),
            wall(&[to(c, angle, -5.0), to(c, angle, 5.0)], s).just(k),
        ];
        let p = plan_at(&walls, turn);
        let there = sound(&p, 1.0);
        let common = t * s / angle.to_radians().sin();
        within(there.area(), 10.0 * (t + s) - common, 1e-4);
        prop_assert!(outside(&there, &p.strips()) < CRUMBS);
        // The one that is split lost just what they share.
        let lost: Vec<f64> = p.crossings.iter().flatten().map(|c| c.volume).collect();
        prop_assert_eq!(lost.len(), 1);
        within(lost[0], common * 2.7, 1e-6);
    }

    /// A wall that ends in another: together they are the bar and the stem as far as the bar, with nothing beyond it.
    #[test]
    fn a_t_is_tiled(
        angle in 50.0f64..130.0,
        (t, s) in (0.05f64..0.4, 0.05f64..0.4),
        (j, k) in (justify(), justify()),
        inside in 0.0f64..1.0,
        turn in 0.0f64..360.0,
    ) {
        // The bar runs along y = 0, and the stem comes from above and ends somewhere in it.
        let (left, right) = j.offsets(t);
        let end = V2::new(0.0, left - inside * t);
        let walls = [
            wall(&[(-5.0, 0.0), (5.0, 0.0)], t).just(j),
            wall(&[to(end, angle, 4.0), (end.x, end.y)], s).just(k),
        ];
        let p = plan_at(&walls, turn);
        let there = sound(&p, 1.0);
        // The stem from its square top down to the near face, along its middle.
        let (sl, sr) = k.offsets(s);
        let sin = angle.to_radians().sin();
        // Travel is along −(cos, sin), so its left is (sin, −cos): the middle is lower than the path by the cosine of half
        // the difference, and so much nearer to the bar.
        let lower = (sl - sr) / 2.0 * angle.to_radians().cos();
        let length = 4.0 - inside * t / sin - lower / sin;
        within(there.area(), 10.0 * t + s * length, 1e-4);
        let far = turned(V2::new(0.0, -right), turn);
        let down = turned(V2::new(0.0, -1.0), turn);
        for c in p.cells.iter().flatten() {
            for v in &c.verts {
                prop_assert!((v.to_v3().xy() - far).dot(down) < 8.0 * RES, "nothing sticks out of the bar");
            }
        }
    }

    /// Two walls from one point: the strips as drawn with the corner between them, whatever the two are.
    #[test]
    fn a_corner_is_closed(
        first in 0.0f64..360.0,
        apart in 50.0f64..130.0,
        (t, s) in (0.05f64..0.4, 0.05f64..0.4),
        equal in any::<bool>(),
        (j, k) in (justify(), justify()),
    ) {
        let s = if equal { t } else { s };
        let c = V2::new(-3.0, 7.0);
        let walls = [
            wall(&[to(c, first, 4.0), (c.x, c.y)], t).just(j),
            wall(&[(c.x, c.y), to(c, first + apart, 4.0)], s).just(k),
        ];
        let p = plan(&walls);
        let there = sound(&p, 1.0);
        let corner = shared(&p, 0, 1);
        // The corner is all there.
        let built: f64 = rings(&there).iter().map(|r| shoelace(&common(&corner, r))).sum();
        within(built, shoelace(&corner), 1e-4);
        // And neither wall goes on past it.
        prop_assert!(outside(&there, &[may_be(&p, 0, 1), may_be(&p, 1, 0)]) < CRUMBS);
    }

    /// Any number of centred walls from one point, of any thickness, class and order: no overlap, nothing of a wall as drawn
    /// is missing but what would stick out behind those it meets, and nothing is there but the walls and the corners between them.
    #[test]
    fn a_star_is_tiled(
        (angles, ts, classes) in (2usize..=6).prop_flat_map(|n| (
            arms(n),
            prop::collection::vec(prop::sample::select(vec![0.1, 0.15, 0.2, 0.2, 0.3]), n),
            prop::collection::vec(prop::sample::select(vec![JoinClass::Wall, JoinClass::Wall, JoinClass::Glazing]), n),
        )),
        out in prop::collection::vec(any::<bool>(), 6),
    ) {
        let c = V2::new(1.0, 2.0);
        let walls: Vec<Wall> = angles
            .iter()
            .zip(&ts)
            .zip(&classes)
            .zip(&out)
            .map(|(((a, t), class), out)| {
                let mut ends = [(c.x, c.y), to(c, *a, 4.0)];
                if *out {
                    ends.reverse();
                }
                wall(&ends, *t).class(*class)
            })
            .collect();
        let p = plan(&walls);
        let there = sound(&p, 1.0);
        let pairs = (0..walls.len()).flat_map(|a| (0..walls.len()).map(move |b| (a, b)));
        let pairs: Vec<(usize, usize)> = pairs.filter(|(a, b)| a != b).collect();
        for (a, strip) in p.strips().iter().enumerate() {
            let steep = |b: usize| (angles[a] - angles[b]).to_radians().sin().abs() > 0.7;
            let thinner = (0..walls.len()).filter(|b| *b != a && steep(*b) && ts[a] > ts[*b]);
            let mut there = rings(&there);
            there.extend(thinner.map(|b| tip(&p, a, b)).filter(|t| t.len() > 2));
            let missing = less(&[strip.clone()], &there);
            // What else is not there does not hang together with the wall, or is a tongue of less than 10 mm: that is measured
            // on convex pieces, of which two may lie side by side.
            let kept = rings(&p.section(1.0, [a]));
            for piece in &missing {
                let hangs: f64 = kept.iter().map(|k| contact(piece, k)).sum();
                prop_assert!(
                    width(piece) < 2.0 * T_SNAP || hangs < T_SNAP,
                    "wall {a} lacks {} m², {} m wide, on {hangs} m: {piece:?}", shoelace(piece), width(piece)
                );
            }
            // And it is all behind what the end meets.
            prop_assert!(area(&missing) < 0.01, "wall {a} lacks {} m²", area(&missing));
        }
        let may: Vec<Vec<V2>> = pairs.iter().map(|(a, b)| may_be(&p, *a, *b)).collect();
        prop_assert!(outside(&there, &may) < CRUMBS, "{} m² too much", outside(&there, &may));
    }

    /// The order of the members in the document changes who is cut, never what is there.
    #[test]
    fn order_does_not_change_what_is_there(
        x in prop::collection::vec(1.0f64..7.0, 2..5),
        ts in prop::collection::vec(prop::sample::select(vec![0.1, 0.2, 0.3]), 5),
        turn in 0.0f64..360.0,
    ) {
        let mut walls = vec![along(rect(8.0, 6.0), 0.2)];
        for (i, (x, t)) in x.iter().zip(&ts).enumerate() {
            let y = 0.9 + 1.2 * i as f64;
            walls.push(match i % 3 {
                0 => wall(&[(*x, 0.1), (*x, 5.9)], *t),
                1 => wall(&[(-1.0, y), (9.0, y)], *t),
                _ => wall(&[(0.1, y), (*x, y)], *t),
            });
        }
        let a = plan_at(&walls, turn);
        walls.reverse();
        let b = plan_at(&walls, turn);
        // Walls side by side may lie in one another; that is for the verifier.
        prop_assume!(x.len() < 4 || (x[0] - x[3]).abs() > 0.35);
        let (a, b) = (sound(&a, 1.0), sound(&b, 1.0));
        within(a.area(), b.area(), 1e-3);
        prop_assert!(outside(&a, &rings(&b)) < CRUMBS);
    }

    /// A plan turned about the origin has the same joints, turned.
    #[test]
    fn a_turned_plan_has_the_same_volumes(turn in 0.0f64..360.0, x in 1.0f64..7.0, t in 0.05f64..0.4) {
        let walls = [
            along(rect(8.0, 6.0), 0.2).edge("east", Some(0.3), None).edge("north", None, Some(2.0)),
            wall(&[(x, 0.1), (x, 7.0)], t),
            wall(&[(-1.0, 3.0), (x, 3.0)], 0.25).from_to(1.0, 4.0),
        ];
        let (a, b) = (plan(&walls), plan_at(&walls, turn));
        b.check_disjoint();
        for w in 0..walls.len() {
            within(a.volume(w), b.volume(w), 1e-4);
            for (s, r) in a.joints[w].segs.iter().zip(&b.joints[w].segs) {
                prop_assert_eq!(s.len(), r.len());
                for (s, r) in s.iter().zip(r) {
                    prop_assert_eq!((s.z0, s.z1, s.gaps.len()), (r.z0, r.z1, r.gaps.len()));
                }
            }
        }
    }
}

/// Walls of the same storey thrown at random over a plan. Whatever they do, the solver answers, and no wall loses volume
/// that no other one has.
#[test]
#[ignore = "a long run: cargo test --release -- --ignored"]
fn walls_at_random() {
    let config = ProptestConfig {
        cases: 20_000,
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    let point = || (0.0f64..6.0, 0.0f64..6.0);
    let one = (
        point(),
        point(),
        0.05f64..0.4,
        justify(),
        0.0f64..2.0,
        2.5f64..4.0,
    );
    proptest!(config, |(walls in prop::collection::vec(one, 2..7))| {
        let walls: Vec<Wall> = walls
            .into_iter()
            .filter(|(a, b, ..)| (a.0 - b.0).hypot(a.1 - b.1) > 0.5)
            .map(|(a, b, t, j, base, top)| wall(&[a, b], t).just(j).from_to(base, top))
            .collect();
        prop_assume!(!walls.is_empty());
        let p = plan(&walls);
        for c in p.cells.iter().flatten() {
            prop_assert_eq!(check::k1(c), Ok(()));
        }
        // Walls whose paths cross have a joint, and share no volume at any height.
        for (a, b) in (0..walls.len()).flat_map(|b| (0..b).map(move |a| (a, b))) {
            let ends = |w: usize| (walls[w].path.pts[0], walls[w].path.pts[1]);
            let apart = |(p, q): (V2, V2), (r, s): (V2, V2)| {
                (q - p).cross(r - p) * (q - p).cross(s - p) > 0.0
            };
            // Two that lie in one another within a degree have none: they collide, for the verifier to say.
            let way = |(p, q): (V2, V2)| (q - p) / (q - p).length();
            let along = way(ends(a)).cross(way(ends(b))).abs() < 1f64.to_radians().sin();
            if along || apart(ends(a), ends(b)) || apart(ends(b), ends(a)) {
                continue;
            }
            for (c, d) in p.cells[a].iter().flat_map(|c| p.cells[b].iter().map(move |d| (c, d))) {
                let shared = separate(c, d);
                prop_assert!(matches!(shared, Separation::Apart(_)), "walls {a} and {b}: {shared:?}");
            }
        }
        // Of each strip what is neither built nor in a strip before it.
        let there = rings(&p.at(2.25));
        let strips = p.strips();
        let missing = (0..strips.len()).map(|i| area(&less(&less(&strips[i..=i], &there), &strips[..i])));
        // What is missing is behind walls that ends meet: less at each end than a square of twice the greatest thickness.
        let gap: f64 = missing.sum();
        prop_assert!(gap < 0.64 * 2.0 * walls.len() as f64, "a gap of {gap} m²");
    });
}
