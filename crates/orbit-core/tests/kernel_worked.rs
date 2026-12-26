//! A worked example through the whole kernel, as a slab goes through it: an L-shaped slab is built from its outline, a hole
//! is made through it and a notch in its edge, the slivers are settled, the skin taken and the skin cut. K1 to K6 hold, and
//! the volume and the faces are what one counts by hand.

mod kernel_util;

use kernel_util::*;
use orbit_core::kernel::{check, settle, skin, Solid};
use orbit_core::num::{Frame, V2, V3};

const T: f64 = 0.3;

/// 6 m by 5 m, less 4 m by 3 m: 18 m².
const OUTLINE: [(f64, f64); 6] = [
    (0.0, 0.0),
    (6.0, 0.0),
    (6.0, 2.0),
    (2.0, 2.0),
    (2.0, 5.0),
    (0.0, 5.0),
];

fn slab(f: &Frame) -> Solid {
    let mut s = Solid::prism_in(f, &path(&OUTLINE), 0.0, T, None).unwrap();
    // The cells of a body as it was built are its shell, and each is its own parent.
    for (c, i) in s.cells.iter_mut().zip(0..) {
        c.parent = i;
    }
    s
}

#[test]
fn an_l_shaped_slab_with_a_through_hole_and_a_notch() {
    for (name, f) in frames() {
        let shell = slab(&f);
        // Across the boundary of the cells, wherever that runs from the inside corner: 0.5 m square about (1.6, 1.6).
        let hole = block(&f, [1.35, 1.35, -1.0], [1.85, 1.85, 1.0]);
        let notch = block(&f, [2.6, -1.0, 0.1], [3.4, 0.5, 1.0]);
        for order in [[&hole, &notch], [&notch, &hole]] {
            let (mut body, mut children) = (shell.clone(), Vec::new());
            for claim in order {
                let (kept, removed) = body.subtract(claim);
                body = kept;
                children.extend(removed.cells);
            }
            let s = settle(body.cells);
            assert!(s.dropped.is_empty(), "{name}");
            let body = Solid { cells: s.cells };
            assert_sound(&body, name);
            assert_eq!(check::k5(&body.cells), Ok(()), "{name}");
            children.extend(body.cells.iter().cloned());
            assert_eq!(check::k6(&shell.cells, &children), Ok(()), "{name}");
            assert_volume(&body, 18.0 * T - 0.25 * T - 0.8 * 0.5 * 0.2, name);

            let skin = skin(&body.cells).unwrap();
            assert_eq!(check::k3(&skin), Ok(()), "{name}");
            assert_eq!(check::k4(&body.cells, &skin), Ok(()), "{name}");
            assert!((skin.volume() - body.volume()).abs() < 1e-4, "{name}");

            // Eight faces of the slab, the hole's four sides, and the notch's floor, back and two sides.
            assert_eq!(skin.faces().len(), 8 + 4 + 4, "{name}");
            // The lines drawn: the slab's, less the piece of the top edge that the notch took; the hole's; the notch's, on
            // the top, on the side and within.
            let v = |i: u32| skin.verts[i as usize].to_v3();
            let drawn: f64 = skin.edges.iter().map(|e| (v(e.a) - v(e.b)).length()).sum();
            let slab = 2.0 * 22.0 + 6.0 * T - 0.8;
            let shaft = 2.0 * 2.0 + 4.0 * T;
            let notch = (0.8 + 2.0 * 0.5) + (0.8 + 2.0 * 0.2) + (0.8 + 2.0 * 0.2 + 2.0 * 0.5);
            assert!(
                (drawn - slab - shaft - notch).abs() < 1e-3,
                "{name}: {drawn}"
            );

            // The area of all faces, and Euler's formula for a solid with one hole through it: the corners are those where
            // drawn lines turn, 12 of the slab and 8 each of the hole and the notch.
            let point = |i: u32| skin.verts[i as usize].to_v3();
            let area: f64 = skin
                .pieces
                .iter()
                .map(|p| {
                    let o = point(p.ring[0]);
                    let n = p.ring.len();
                    let cross =
                        |i: usize| (point(p.ring[i]) - o).cross(point(p.ring[(i + 1) % n]) - o);
                    (0..n).map(cross).fold(V3::ZERO, |s, c| s + c).dot(p.normal) / 2.0
                })
                .sum();
            let expected = 2.0 * (18.0 - 0.25) + 22.0 * T + 2.0 * T + 2.0 * 0.5 * 0.2;
            assert!(
                (area - expected).abs() < 1e-3,
                "{name}: {area} and not {expected}"
            );
            let mut at: Vec<Vec<V3>> = vec![Vec::new(); skin.verts.len()];
            for e in &skin.edges {
                let along = (v(e.b) - v(e.a)).normalized().unwrap();
                at[e.a as usize].push(along);
                at[e.b as usize].push(-along);
            }
            let corners = at
                .iter()
                .filter(|w| w.len() > 2 || matches!(w[..], [a, b] if a.dot(b) > -0.99))
                .count();
            assert_eq!(corners, 12 + 8 + 8, "{name}");

            // What a plan at mid height shows: the outline with the notch in it, and the hole.
            let mut loops = skin.cut(&plane(&f, [0.0, 0.0, 1.0], 0.2));
            loops.sort_by_key(|l| l.pts.len());
            let area = |p: &[V2]| {
                (0..p.len())
                    .map(|i| p[i].cross(p[(i + 1) % p.len()]))
                    .sum::<f64>()
                    / 2.0
            };
            let areas: Vec<f64> = loops.iter().map(|l| area(&l.pts)).collect();
            assert_eq!(areas.len(), 2, "{name}");
            let turned = areas.iter().filter(|a| **a < 0.0).sum::<f64>();
            assert!((turned + 0.25).abs() < 1e-4, "{name}: {areas:?}");
            assert!(
                (areas.iter().sum::<f64>() - (18.0 - 0.25 - 0.4)).abs() < 1e-4,
                "{name}: {areas:?}"
            );
        }
    }
}
