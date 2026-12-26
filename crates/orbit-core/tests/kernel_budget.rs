//! The rows of the tolerance budget of 5.2 that involve welding, "at its limit, on oblique inputs, with welding and with
//! vertices of two bodies". The rows without it are in `kernel_contact.rs`.

mod kernel_util;

use kernel_util::*;
use orbit_core::kernel::tol::*;
use orbit_core::kernel::{check, separate, skin, weld, Cell, Separation, Solid};
use orbit_core::num::{Frame, P3i, Plane, V3};

/// The oblique planes on which a full cluster moves a vertex furthest: along a diagonal of the lattice.
fn diagonal(signs: [f64; 3]) -> V3 {
    V3::new(signs[0], signs[1], signs[2]) / 3f64.sqrt()
}

/// Points that make a cluster with `v` whose representative is `v + by`: each is within `T_ON` of the next.
fn chain(v: P3i, by: [i64; 3]) -> [P3i; 2] {
    let step = |k: i64| P3i([0, 1, 2].map(|i| v.0[i] + by[i] * k / 2));
    [step(1), step(2)]
}

/// The points after welding them together with others.
fn welded(points: &[P3i], others: &[P3i]) -> Vec<P3i> {
    let w = weld(&[points, others].concat());
    w.of.iter()
        .take(points.len())
        .map(|i| w.verts[*i as usize])
        .collect()
}

fn steps(d: f64) -> f64 {
    d.abs() / RES
}

/// "A vertex moved by welding: √3 · 2·`T_ON` = 10.4 `RES`."
#[test]
fn budget_a_vertex_moved_by_welding() {
    let limit = 3f64.sqrt() * 2.0 * T_ON;
    let v = P3i([-812_345_678, 433_700_001, 61_900_003]);
    for by in [
        [-6, -6, -6],
        [-6, 6, -6],
        [-6, 6, 6],
        [0, -6, 6],
        [0, 0, -6],
    ] {
        let to = welded(&[v], &chain(v, by))[0];
        assert_eq!(to, P3i([0, 1, 2].map(|i| v.0[i] + by[i])), "{by:?}");
        assert!((to.to_v3() - v.to_v3()).length() <= limit + 1e-12, "{by:?}");
    }
    assert!(
        (steps((V3::new(6.0, 6.0, 6.0) * RES).length()) - steps(limit)).abs() < 1e-9,
        "the first is at the limit"
    );
    // Nothing takes it further, however long the chain.
    let long: Vec<P3i> = (0..40).map(|k| P3i(v.0.map(|c| c - 3 * k))).collect();
    for (p, q) in long.iter().zip(welded(&long, &[])) {
        assert!((q.to_v3() - p.to_v3()).length() <= limit + 1e-12);
    }
}

/// The oblique corner that the next two tests cut: a cell with a vertex `v`, and the plane 3 RES beyond it, which adopts it.
fn adopted(f: &Frame, i: usize, n: V3, off: f64) -> Option<(Cell, usize, Plane)> {
    let c = cell(f, [0.0; 3], [4.0, 3.0, 2.0]);
    let v = c.verts[i];
    let p = Plane {
        n,
        d: n.dot(v.to_v3()) + off,
    };
    let (below, above) = c.split(&p);
    let above = above?;
    let at = above.verts.iter().position(|w| *w == v)?;
    below?;
    Some((above, at, p))
}

/// "A welded vertex from each plane it lies on: 3 + 10.4 = 13.4 `RES`, within `T_VTX`": the case that sets `T_ON`, "a vertex
/// 3 `RES` off a cut plane, adopted by it, inside a weld cluster of full width, which must still pass G1".
#[test]
fn budget_an_adopted_vertex_in_a_full_cluster_passes_g1() {
    let mut worst = 0.0f64;
    let mut tried = 0;
    for (name, f) in frames() {
        for i in 0..8 {
            for (signs, by) in [
                ([1.0, 1.0, 1.0], [-6, -6, -6]),
                ([1.0, -1.0, 1.0], [-6, 6, -6]),
                ([1.0, 1.0, -1.0], [-6, -6, 6]),
                ([1.0, -1.0, -1.0], [-6, 6, 6]),
            ] {
                for (n, off) in [
                    (diagonal(signs), 0.999 * T_ON),
                    (-diagonal(signs), -0.999 * T_ON),
                ] {
                    // The vertex is below the plane by 3 RES or above it, and the weld takes it further the same way.
                    let Some((mut c, at, p)) = adopted(&f, i, n, off) else {
                        continue;
                    };
                    let v = c.verts[at];
                    let cut = c.planes.iter().position(|q| *q == p.flipped()).unwrap();
                    let face = c
                        .faces
                        .iter()
                        .find(|g| usize::from(g.plane) == cut)
                        .unwrap();
                    if !face.ring.iter().any(|w| usize::from(*w) == at) {
                        continue;
                    }
                    tried += 1;
                    // The chain is of the vertices of a second cell of the body.
                    c.verts = welded(&c.verts, &chain(v, by));
                    assert_ne!(c.verts[at], v, "{name}");
                    for (g, q) in c.sides() {
                        for w in &g.ring {
                            worst = worst.max(q.distance(c.verts[usize::from(*w)].to_v3()).abs());
                        }
                    }
                    assert_eq!(check::k1(&c), Ok(()), "{name}, vertex {i}");
                }
            }
        }
    }
    assert!(tried > 40, "{tried}");
    assert!(steps(worst) <= 13.4, "{} RES", steps(worst));
    assert!(
        steps(worst) > 13.3,
        "at the limit, not {} RES",
        steps(worst)
    );
    // A `T_ON` one step wider would break the bound of G1: 4 + √3·8.
    assert!(4.0 + 3f64.sqrt() * 8.0 > steps(T_VTX) && steps(worst) <= steps(T_VTX));
}

/// "A welded vertex from the line of an edge it lies on: `T_IN`": the ends go one way and the vertex the other.
#[test]
fn budget_a_welded_vertex_from_the_line_of_its_edge() {
    let mut worst = 0.0f64;
    for (name, f) in frames() {
        for (dir, ends, middle) in [
            ([1.0, 0.0, 0.0], [-6, -6, -6], [-6, 6, 6]),
            ([1.0, 0.2, -0.1], [0, -6, -6], [-3, 6, 6]),
            ([0.1, 0.0, 1.0], [-6, -6, 0], [0, -6, 6]),
        ] {
            let along = V3::new(dir[0], dir[1], dir[2]).normalized().unwrap();
            let (a, b) = (f.origin, f.origin + along * 3.0);
            // The vertex is on the edge as a split leaves it, `T_ON` to one side.
            let aside = V3::new(0.0, 1.0, 1.0).normalized().unwrap() * (0.99 * T_ON);
            let [a, v, b] = [a, a + along * 1.234 + aside, b].map(P3i::snap);
            let others = [chain(a, ends), chain(v, middle), chain(b, ends)].concat();
            let w = welded(&[a, v, b], &others);
            let [a, v, b] = [w[0], w[1], w[2]].map(|p| p.to_v3());
            let line = (b - a).normalized().unwrap();
            let off = (v - a).cross(line).length();
            assert!(off <= T_IN, "{name}: {} RES", steps(off));
            worst = worst.max(off);
        }
    }
    assert!(
        steps(worst) > 18.0,
        "near what can happen, not {} RES",
        steps(worst)
    );
}

/// "… or from a coplanar face of a neighbouring cell": the neighbour's plane is `T_ON` further.
#[test]
fn budget_a_welded_vertex_from_a_coplanar_face_of_a_neighbour() {
    let mut worst = 0.0f64;
    for (name, f) in frames() {
        for i in 0..8 {
            let n = diagonal([1.0, 1.0, 1.0]);
            let Some((mut c, at, p)) = adopted(&f, i, n, 0.999 * T_ON) else {
                continue;
            };
            let neighbour = Plane {
                d: p.d + 0.999 * T_ON,
                ..p
            };
            c.verts = welded(&c.verts, &chain(c.verts[at], [-6, -6, -6]));
            let off = neighbour.distance(c.verts[at].to_v3()).abs();
            assert!(off <= T_IN, "{name}: {} RES", steps(off));
            worst = worst.max(off);
        }
    }
    assert!(steps(worst) > 16.3, "{} RES", steps(worst));
}

/// "Two cells of different bodies in exact contact, apparent overlap: 2·`T_VTX` = 32 `RES` = `TOL` / 2", each welded in a body
/// of its own whose clusters push it into the other.
#[test]
fn budget_two_welded_bodies_in_exact_contact() {
    let mut worst = 0.0f64;
    for (name, f) in frames() {
        for (signs, by_a, by_b) in [
            ([-1.0, -1.0, -1.0], [-6, -6, -6], [-1, 6, 6]),
            ([-1.0, 1.0, -1.0], [-6, 6, -6], [-1, -6, 6]),
        ] {
            let n = diagonal(signs);
            let middle = f.point(V3::new(1.0, 1.0, 1.0));
            let p = Plane::through(middle, n);
            // Each body is cut to the common plane by an operation of its own.
            let a = cell(&f, [-1.0, -1.0, -1.0], [3.0, 3.0, 3.0])
                .split(&p)
                .0
                .unwrap();
            let b = cell(&f, [-2.0, -0.5, -0.7], [2.5, 3.5, 2.8])
                .split(&p)
                .1
                .unwrap();
            let pushed = |mut c: Cell, by: [i64; 3]| {
                let on: Vec<P3i> = c
                    .verts
                    .iter()
                    .copied()
                    .filter(|v| p.distance(v.to_v3()).abs() <= T_ON)
                    .collect();
                let others: Vec<P3i> = on.iter().flat_map(|v| chain(*v, by)).collect();
                c.verts = welded(&c.verts, &others);
                c
            };
            let (a, b) = (pushed(a, by_a), pushed(b, by_b));
            assert_eq!((check::k1(&a), check::k1(&b)), (Ok(()), Ok(())), "{name}");
            let shown = a.extent(n).1 - b.extent(n).0;
            assert!(shown <= TOL / 2.0, "{name}: {} RES", steps(shown));
            assert!(
                matches!(separate(&a, &b), Separation::Apart(_)),
                "{name}: {} RES",
                steps(shown)
            );
            worst = worst.max(shown);
        }
    }
    assert!(steps(worst) > 15.0, "{} RES", steps(worst));
}

/// The same in one piece: two bodies of several cells that reach one oblique plane by cuts of their own. In the skin of each
/// every vertex is within `T_VTX` of the plane of the piece it is on, and the skins show no more overlap than the budget.
#[test]
fn budget_the_skins_of_two_bodies_in_contact() {
    for (name, f) in frames() {
        let p = plane(&f, [0.3, -0.45, 1.0], 1.1);
        let post = |x: f64, up: bool| {
            let mut s = Solid::default();
            for i in 0..3 {
                let x = x + 0.4 * f64::from(i);
                let c = cell(&f, [x, 0.1 * f64::from(i), -2.0], [x + 0.4, 2.0, 5.0]);
                let (below, above) = c.split(&p);
                s.cells.extend(if up { above } else { below });
            }
            s
        };
        let (under, over) = (post(0.0, false), post(0.1, true));
        let mut reach = [f64::NEG_INFINITY, f64::INFINITY];
        for (k, body) in [&under, &over].into_iter().enumerate() {
            let s = skin(&body.cells).unwrap();
            assert_eq!(check::k3(&s), Ok(()), "{name}");
            assert_eq!(check::k4(&body.cells, &s), Ok(()), "{name}");
            for q in &s.pieces {
                let c = &body.cells[q.source.0 as usize];
                let of = &c.planes[usize::from(c.faces[usize::from(q.source.1)].plane)];
                for v in &q.ring {
                    let off = of.distance(s.verts[*v as usize].to_v3());
                    assert!(off.abs() <= T_VTX, "{name}: {} RES", steps(off));
                }
            }
            for v in &s.verts {
                let h = p.distance(v.to_v3());
                reach[k] = if k == 0 {
                    reach[0].max(h)
                } else {
                    reach[1].min(h)
                };
            }
        }
        let shown = reach[0] - reach[1];
        assert!(shown <= TOL / 2.0, "{name}: {} RES", steps(shown));
    }
}
