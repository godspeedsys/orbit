//! The sliver rule of 5.3: partition, absorb, drop, with the cases the section names; and the search behind
//! `W-NEAR-ALIGNED`.

mod kernel_util;

use kernel_util::*;
use orbit_core::kernel::tol::*;
use orbit_core::kernel::{check, near_aligned, settle, skin, Cell, Settled, Solid};
use orbit_core::num::Frame;
use orbit_core::value::ShapeExpr;
use std::sync::Arc;

const THIN: f64 = MIN_FEATURE / 2.0;

fn extent(f: &Frame, c: &Cell) -> [(f64, f64); 3] {
    [f.x, f.y, f.z].map(|a| {
        let (lo, hi) = c.extent(a);
        (lo - a.dot(f.origin), hi - a.dot(f.origin))
    })
}

/// A box of any height: `cell` builds none thinner than a feature, but a cut can leave one.
fn sheet(f: &Frame, lo: [f64; 3], hi: [f64; 3]) -> Cell {
    let thick = cell(f, lo, [hi[0], hi[1], hi[2] + 1.0]);
    thick.split(&plane(f, [0.0, 0.0, 1.0], hi[2])).0.unwrap()
}

/// The cells split by a plane of the frame, both sides kept.
fn split(f: &Frame, cells: Vec<Cell>, n: [f64; 3], d: f64) -> Vec<Cell> {
    let p = plane(f, n, d);
    cells
        .iter()
        .flat_map(|c| {
            let (a, b) = c.split(&p);
            [a, b].into_iter().flatten()
        })
        .collect()
}

/// The cells without those whose middle is in a box of the frame.
fn without(f: &Frame, cells: Vec<Cell>, lo: [f64; 3], hi: [f64; 3]) -> Vec<Cell> {
    let inside = |c: &Cell| {
        let p = f.local_point(c.centroid());
        [p.x, p.y, p.z]
            .iter()
            .zip(lo.iter().zip(&hi))
            .all(|(v, (l, h))| l < v && v < h)
    };
    cells.into_iter().filter(|c| !inside(c)).collect()
}

/// K1, K2 and K5 hold, and no volume is gone.
#[track_caller]
fn assert_settled(before: &[Cell], s: &Settled, what: &str) {
    assert_sound(
        &Solid {
            cells: s.cells.clone(),
        },
        what,
    );
    assert_eq!(check::k5(&s.cells), Ok(()), "{what}");
    let sum = |cells: &[Cell]| cells.iter().map(Cell::volume).sum::<f64>();
    let (was, is) = (sum(before), sum(&s.cells) + s.dropped_volume());
    assert!((was - is).abs() < 1e-5, "{what}: {was} m³ became {is} m³");
}

#[test]
fn a_body_without_slivers_comes_back_as_it_was() {
    for (name, f) in frames() {
        let body = block(&f, [0.0; 3], [4.0, 3.0, 2.0]);
        let (kept, _) = body.subtract(&block(&f, [1.0, 1.0, -1.0], [2.0, 2.0, 3.0]));
        let s = settle(kept.cells.clone());
        assert_eq!(s.cells, kept.cells, "{name}");
        assert!(s.dropped.is_empty());
    }
    assert_eq!(settle(vec![]), Settled::default());
}

/// "A door at `left(1m)` and, above it in the same wall, a window at `left(3ft 3 3/8in)`, whose jamb passes 0.125 mm from
/// the cell boundary the door's jamb left. The strip … is absorbed; the wall keeps a true 0.125 mm step in its face;
/// nothing is deleted."
#[test]
fn sliver_5_3_a_strip_beside_the_jamb_of_a_door_and_a_window() {
    let jamb = 39.375 * 0.0254;
    assert!((jamb - 1.000125f64).abs() < 1e-12);
    for (name, f) in frames() {
        let wall = block(&f, [0.0; 3], [6.0, 0.2, 5.0]);
        let door = block(&f, [1.0, -0.1, 0.0], [1.9, 0.3, 2.1]);
        let window = block(&f, [jamb, -0.1, 3.0], [jamb + 0.9, 0.3, 4.2]);
        for claims in [[&door, &window], [&window, &door]] {
            let cut = claims.iter().fold(wall.clone(), |b, c| b.subtract(c).0);
            assert!(
                cut.cells.iter().any(Cell::is_sliver),
                "{name}: there is a strip"
            );
            let s = settle(cut.cells.clone());
            assert_settled(&cut.cells, &s, name);
            assert!(s.dropped.is_empty(), "{name}: {} m³", s.dropped_volume());
            let expected = 0.2 * (30.0 - 0.9 * 2.1 - 0.9 * 1.2);
            assert_volume(
                &Solid {
                    cells: s.cells.clone(),
                },
                expected,
                name,
            );
            // The step is there: the wall reaches to 1 m beside the door and to the window's jamb beside the window.
            let reach = |z: f64| {
                let beside = |c: &&Cell| {
                    let [x, _, h] = extent(&f, c);
                    x.0 < 0.5 && h.0 < z && z < h.1
                };
                s.cells
                    .iter()
                    .filter(beside)
                    .map(|c| extent(&f, c)[0].1)
                    .fold(0.0, f64::max)
            };
            assert!(
                (reach(1.0) - 1.0).abs() < 3.0 * RES,
                "{name}: {}",
                reach(1.0)
            );
            assert!(
                (reach(3.6) - jamb).abs() < 3.0 * RES,
                "{name}: {}",
                reach(3.6)
            );
            // And the skin is closed about it.
            let skin = skin(&s.cells).unwrap();
            assert_eq!(check::k3(&skin), Ok(()), "{name}");
            assert_eq!(check::k4(&s.cells, &skin), Ok(()), "{name}");
        }
        // The same offset is what `W-NEAR-ALIGNED` reports, with the jamb on the other side too.
        let found = near_aligned(&wall.cells[0], &door.cells[0], &window.cells[0]);
        assert_eq!(found.len(), 2, "{name}: {found:?}");
        for n in &found {
            assert!((n.offset.abs() - 0.000125).abs() < 1e-9, "{name}: {n:?}");
        }
    }
}

/// "A sliver along the inside corner of an L-shaped slab, whose broad face spans two neighbours (it is partitioned, and
/// each half absorbed)."
#[test]
fn sliver_5_3_the_inside_corner_of_an_l_shaped_slab() {
    for (name, f) in frames() {
        // The L is two cells; the strip runs along the outside of both, from the reflex corner's side.
        let mut cells = block(&f, [0.0, -2.0, 0.0], [6.0, 5.0, 0.3]).cells;
        cells = split(&f, cells, [0.0, 1.0, 0.0], 0.0);
        cells = split(&f, cells, [0.0, 1.0, 0.0], -THIN);
        let (ell, below): (Vec<Cell>, Vec<Cell>) = cells
            .into_iter()
            .partition(|c| extent(&f, c)[1].0 > -THIN / 2.0);
        let strip: Vec<Cell> = below.into_iter().filter(Cell::is_sliver).collect();
        assert_eq!((ell.len(), strip.len()), (1, 1), "{name}");
        let mut cells = split(&f, ell, [1.0, 0.0, 0.0], 2.0);
        cells = split(&f, cells, [0.0, 1.0, 0.0], 2.0);
        cells = without(&f, cells, [2.0, 2.0, -1.0], [7.0, 6.0, 1.0]);
        assert_eq!(cells.len(), 3, "{name}");
        cells.extend(strip);

        let s = settle(cells.clone());
        assert_settled(&cells, &s, name);
        assert!(s.dropped.is_empty(), "{name}: {} m³", s.dropped_volume());
        assert_eq!(s.cells.len(), 3, "{name}: each half went to its neighbour");
        let grown = s
            .cells
            .iter()
            .filter(|c| (extent(&f, c)[1].0 + THIN).abs() < 3.0 * RES);
        assert_eq!(grown.count(), 2, "{name}");
    }
}

/// "One that a plane of its neighbour would cut (a sliver against the sloping face of a roof cell)" is dropped by the
/// letter of 5.3. Here the part inside the slope is absorbed, and so is the wedge beyond it, which lies against the slope;
/// it is dropped only when the roof cell is of another shell cell.
#[test]
fn sliver_5_3_under_an_oblique_roof_cell() {
    for (name, f) in frames() {
        // A roof cell on z = 0 from x = 0 to where its slope x − z = 3 comes down.
        let roof = block(&f, [0.0; 3], [9.0, 2.0, 1.0]);
        let slope = plane(&f, [1.0, 0.0, -1.0], 3.0);
        let (roof, _) = roof.cells[0].split(&slope);
        let strip = sheet(&f, [0.0, 0.0, -THIN], [3.0, 2.0, 0.0]);
        let cells = vec![roof.unwrap(), strip];
        let s = settle(cells.clone());
        assert_settled(&cells, &s, name);
        assert!(s.dropped.is_empty(), "{name}");
        let mut apart = cells.clone();
        apart[0].parent = 1;
        let t = settle(apart.clone());
        assert_eq!(
            (t.cells, t.dropped),
            (vec![apart[0].clone()], vec![apart[1].clone()]),
            "{name}"
        );
        // Where the slope leans away there is nothing to drop.
        let roof = block(&f, [0.0; 3], [9.0, 2.0, 1.0]).cells.remove(0);
        let (roof, _) = roof.split(&plane(&f, [1.0, 0.0, 1.0], 3.0));
        let cells = vec![roof.unwrap(), cells[1].clone()];
        let s = settle(cells.clone());
        assert_settled(&cells, &s, name);
        assert!(s.dropped.is_empty(), "{name}");
    }
}

/// "One with skin or removed material on both broad faces (a real feature thinner than the kernel keeps)."
#[test]
fn sliver_5_3_a_real_feature_too_thin_to_keep_is_dropped() {
    for (name, f) in frames() {
        // A slab with a channel that leaves a web of half a millimetre.
        let slab = block(&f, [0.0; 3], [4.0, 1.0, 0.3]);
        let one = block(&f, [1.0, -1.0, 0.1], [2.0, 2.0, 1.0]);
        let two = block(&f, [2.0 + THIN, -1.0, 0.1], [3.0, 2.0, 1.0]);
        let cut = slab.subtract(&one).0.subtract(&two).0;
        let s = settle(cut.cells.clone());
        assert_settled(&cut.cells, &s, name);
        let web = THIN * 1.0 * 0.2;
        assert!(
            (s.dropped_volume() - web).abs() < 0.01 * web,
            "{name}: {}",
            s.dropped_volume()
        );
        let alone = vec![sheet(&f, [0.0; 3], [1.0, 1.0, THIN])];
        assert_eq!(
            settle(alone.clone()).dropped,
            alone,
            "{name}: with nothing beside it"
        );
    }
}

/// "One whose only neighbour belongs to another shell cell."
#[test]
fn sliver_5_3_another_shell_cell_takes_nothing() {
    for (name, f) in frames() {
        let strip = sheet(&f, [0.0, 0.0, -THIN], [3.0, 2.0, 0.0]);
        let mut above = cell(&f, [0.0; 3], [3.0, 2.0, 1.0]);
        above.parent = 1;
        let s = settle(vec![above.clone(), strip.clone()]);
        assert_eq!(s.cells, [above.clone()], "{name}");
        assert_eq!(s.dropped, [strip.clone()], "{name}");
        // Between the two shell cells it goes to its own.
        let below = cell(&f, [0.0, 0.0, -1.0], [3.0, 2.0, -THIN]);
        let s = settle(vec![above.clone(), below, strip]);
        assert!(s.dropped.is_empty(), "{name}");
        assert_eq!(s.cells[0], above, "{name}: untouched");
        assert!(
            (extent(&f, &s.cells[1])[2].1).abs() < 3.0 * RES,
            "{name}: grew up to it"
        );
    }
}

/// "A piece left by step 2's splitting of `N` that is itself a sliver is treated by the same rule": the neighbour ends just
/// beyond the end of the strip.
#[test]
fn a_neighbour_that_ends_just_beyond_the_strip_leaves_no_strip_of_its_own() {
    for (name, f) in frames() {
        for beyond in [2.0 * T_ON, 20.0 * RES, THIN, 0.9 * MIN_FEATURE] {
            let strip = sheet(&f, [0.0, 0.0, -THIN], [3.0, 2.0, 0.0]);
            let above = cell(&f, [0.0; 3], [3.0 + beyond, 2.0 + beyond, 1.0]);
            let cells = vec![above, strip];
            let s = settle(cells.clone());
            assert_settled(&cells, &s, name);
            assert!(
                s.dropped_volume() < 1e-9,
                "{name} {beyond}: {}",
                s.dropped_volume()
            );
        }
    }
}

/// Two slivers side by side that together are thick enough: the boundary between them is an artefact too.
#[test]
fn two_slivers_that_make_a_cell_are_kept() {
    for (name, f) in frames() {
        let t = 0.7 * MIN_FEATURE;
        let cells = vec![
            sheet(&f, [0.0; 3], [2.0, 1.0, t]),
            sheet(&f, [0.0, 0.0, t], [2.0, 1.0, 2.0 * t]),
        ];
        let s = settle(cells.clone());
        assert_settled(&cells, &s, name);
        assert_eq!((s.cells.len(), s.dropped.len()), (1, 0), "{name}");
    }
}

/// The order in which the cells come does not decide what is dropped.
#[test]
fn strips_cut_across_many_neighbours_all_go() {
    for (name, f) in frames() {
        // Eight neighbours above in two rows, and one strip below them all.
        let mut cells = block(&f, [0.0; 3], [4.0, 2.0, 1.0]).cells;
        for x in [1.0, 2.0, 3.0] {
            cells = split(&f, cells, [1.0, 0.0, 0.0], x);
        }
        cells = split(&f, cells, [0.0, 1.0, 0.0], 1.0);
        assert_eq!(cells.len(), 8);
        cells.push(sheet(&f, [0.0, 0.0, -THIN], [4.0, 2.0, 0.0]));
        for _ in 0..3 {
            let s = settle(cells.clone());
            assert_settled(&cells, &s, name);
            assert_eq!((s.cells.len(), s.dropped.len()), (8, 0), "{name}");
            cells.rotate_left(4);
        }
    }
}

#[test]
fn a_shape_has_no_slivers_and_tells_what_it_dropped() {
    // A box less one that leaves a floor of half a millimetre.
    let tray = Arc::new(ShapeExpr::Diff(
        boxed(2.0, 1.0, 0.5),
        at(0.5, -1.0, THIN, boxed(1.0, 3.0, 1.0)),
    ));
    for (name, f) in frames() {
        let s = Solid::from_shape_settled(&tray, &f).unwrap();
        assert_eq!(check::k5(&s.cells), Ok(()), "{name}");
        assert!(
            (s.dropped_volume() - THIN).abs() < 0.01 * THIN,
            "{name}: {}",
            s.dropped_volume()
        );
        assert_eq!(
            Solid::from_shape(&tray, &f).unwrap().cells,
            s.cells,
            "{name}"
        );
        assert_volume(&Solid { cells: s.cells }, 0.5, name);
    }
}

#[test]
fn near_aligned_from_t_on_to_the_smallest_feature() {
    for (name, f) in frames() {
        let wall = cell(&f, [0.0; 3], [6.0, 0.2, 3.0]);
        let low = cell(&f, [1.0, -1.0, 0.0], [2.0, 1.0, 1.0]);
        let at = |x0: f64, x1: f64, z0: f64, z1: f64| cell(&f, [x0, -1.0, z0], [x1, 1.0, z1]);
        let offsets = |b: &Cell| -> Vec<f64> {
            near_aligned(&wall, &low, b)
                .iter()
                .map(|n| n.offset)
                .collect()
        };
        for (off, found) in [
            (0.0, false),
            (0.9 * T_ON, false),
            (1.1 * T_ON, true),
            (0.0005, true),
            (0.99 * MIN_FEATURE, true),
            (1.01 * MIN_FEATURE, false),
        ] {
            // The left jamb of the upper hole by the left jamb of the lower, on either side.
            for off in [off, -off] {
                let got = offsets(&at(1.0 + off, 3.0, 2.0, 2.5));
                assert_eq!(got.len(), usize::from(found), "{name} {off}: {got:?}");
                // Its normal looks to the left, so a hole further right is behind it.
                assert!(
                    got.iter().all(|g| (g + off).abs() < 1e-9),
                    "{name} {off}: {got:?}"
                );
            }
        }
        // The right jamb of one by the left jamb of the other: two planes that look at one another.
        let got = offsets(&at(2.0003, 3.0, 2.0, 2.5));
        assert_eq!(got.len(), 1, "{name}");
        assert!((got[0] - 0.0003).abs() < 1e-9, "{name}: {got:?}");
        // A plane that does not pass through the wall cuts nothing in it.
        assert!(offsets(&at(3.0, 4.0, 1.5, 3.0002)).is_empty(), "{name}");
        let short = cell(&f, [0.0; 3], [0.5, 0.2, 3.0]);
        assert!(
            near_aligned(&short, &low, &at(1.0002, 3.0, 2.0, 2.5)).is_empty(),
            "{name}"
        );
    }
}
