//! The free edges of a floor (4.7, parapets): what of its outline nothing stands on or passes, and what the runs are called.

mod plan_support;

use std::sync::Arc;

use orbit_core::kinds::plan::{free_edges, PARAPET_HEIGHT};
use orbit_core::kinds::{EdgeRun, PlanMember};
use orbit_core::value::Path2;
use plan_support::*;

const LEVELS: [f64; 4] = [0.0, 2.7, 5.4, 8.1];
const LOW: (f64, f64) = (0.0, PARAPET_HEIGHT);

/// (name, edge, from, to) of every run, to the tenth of a millimetre.
fn runs(found: &[EdgeRun]) -> Vec<(String, u32, f64, f64)> {
    let mm = |v: f64| (v * 1e4).round() / 1e4;
    let all = found.iter();
    all.map(|r| (r.name.to_string(), r.edge, mm(r.from), mm(r.to)))
        .collect()
}

fn free(slab: Path2, band: (f64, f64), members: &[PlanMember]) -> Vec<(String, u32, f64, f64)> {
    runs(&free_edges(&[Arc::new(slab)], band, members, &LEVELS))
}

#[track_caller]
fn same(t: &Turn, found: Vec<(String, u32, f64, f64)>, want: &[(&str, u32, f64, f64)]) {
    let want: Vec<_> = want
        .iter()
        .map(|w| (w.0.to_string(), w.1, w.2, w.3))
        .collect();
    assert_eq!(found, want, "{}", t.name);
}

#[test]
fn a_bare_slab_is_free_all_round() {
    for t in TURNS {
        let all = [
            ("south", 0, 0.0, 8.0),
            ("east", 1, 0.0, 6.0),
            ("north", 2, 0.0, 8.0),
            ("west", 3, 0.0, 6.0),
        ];
        same(&t, free(rect(0.0, 0.0, 8.0, 6.0, &t), LOW, &[]), &all);
    }
}

#[test]
fn walls_that_stand_on_two_sides_leave_the_others() {
    // Along the south and the east, their outside faces on the slab's edges, and 200 mm thick: where they end square on
    // the west edge and the north one, those begin 200 mm further on.
    for t in TURNS {
        let l = wall(1, &[(0.0, 0.0), (8.0, 0.0), (8.0, 6.0)])
            .body(Body::Left)
            .top(2.7);
        let found = free(rect(0.0, 0.0, 8.0, 6.0, &t), LOW, &members(&[l], &t));
        same(&t, found, &[("north", 2, 0.2, 8.0), ("west", 3, 0.0, 5.8)]);
    }
}

#[test]
fn a_wall_in_the_middle_of_an_edge_leaves_two_runs() {
    for t in TURNS {
        // The west edge runs from north to south (4.3), so `west_1` is the northern part.
        let w = wall(1, &[(0.0, 4.0), (0.0, 2.5)]).body(Body::Left).top(2.7);
        let found = free(rect(0.0, 0.0, 8.0, 6.0, &t), LOW, &members(&[w], &t));
        same(
            &t,
            found,
            &[
                ("south", 0, 0.0, 8.0),
                ("east", 1, 0.0, 6.0),
                ("north", 2, 0.0, 8.0),
                ("west_1", 3, 0.0, 2.0),
                ("west_2", 3, 3.5, 6.0),
            ],
        );
    }
}

#[test]
fn a_wall_that_passes_the_slab_edge_takes_its_own_thickness() {
    // It crosses the north edge at right angles and runs on past it: the edge is taken where the wall is.
    for t in TURNS {
        let w = wall(1, &[(3.0, 2.0), (3.0, 9.0)]).thick(0.3).top(2.7);
        let found = free(rect(0.0, 0.0, 8.0, 6.0, &t), LOW, &members(&[w], &t));
        let north: Vec<_> = found.into_iter().filter(|r| r.1 == 2).collect();
        same(
            &t,
            north,
            &[("north_1", 2, 0.0, 4.85), ("north_2", 2, 5.15, 8.0)],
        );
        // One that runs on along the edge and out past its end takes the edge to its end.
        let w = wall(1, &[(5.0, 6.0), (11.0, 6.0)])
            .body(Body::Right)
            .top(2.7);
        let found = free(rect(0.0, 0.0, 8.0, 6.0, &t), LOW, &members(&[w], &t));
        let north: Vec<_> = found.into_iter().filter(|r| r.1 == 2).collect();
        same(&t, north, &[("north", 2, 3.0, 8.0)]);
    }
}

#[test]
fn what_takes_an_edge_from_either_side() {
    let t = TURNS[2];
    // (how far from the edge the nearer face is, whether inside, whether it takes it)
    for (off, inside, takes) in [
        (0.0, true, true),
        (0.0, false, true),
        (0.009, true, true),
        (0.009, false, true),
        (0.012, true, false),
        (0.012, false, false),
        (0.050, true, false),
    ] {
        let x = if inside { 8.0 - off } else { 8.0 + off };
        let body = if inside { Body::Left } else { Body::Right };
        let w = wall(1, &[(x, -1.0), (x, 7.0)]).body(body).top(2.7);
        let found = free(rect(0.0, 0.0, 8.0, 6.0, &t), LOW, &members(&[w], &t));
        let east = found.iter().any(|r| r.0 == "east");
        assert_eq!(!east, takes, "{off} {inside}");
    }
}

#[test]
fn only_a_wall_at_the_parapets_own_height_takes_the_edge() {
    let t = TURNS[0];
    let slab = || rect(0.0, 0.0, 8.0, 6.0, &t);
    let on_edge = || wall(1, &[(8.0, 0.0), (8.0, 6.0)]).body(Body::Left);
    // The slab's top is at 2.7 m. (base, top, whether it takes the edge)
    for (base, top, takes) in [
        // of the storey below, to the slab's underside, or to the level
        (0.0, Some(2.45), false),
        (0.0, None, false),
        // rising past it
        (0.0, Some(6.0), true),
        // standing on it
        (2.7, None, true),
        (2.7, Some(2.8), true),
        // on the slab above
        (5.4, None, false),
    ] {
        let m = members(&[WallSpec { top, ..on_edge() }.on(LOFT, base)], &t);
        let found = free(slab(), (2.7, 3.6), &m);
        assert_eq!(found.len(), if takes { 3 } else { 4 }, "{base} {top:?}");
    }
    // A parapet does not take an edge: it is what runs along it.
    let m = members(&[on_edge().bounds().top(0.9)], &t);
    assert_eq!(free(slab(), LOW, &m).len(), 4);
}

#[test]
fn a_mass_takes_the_edge_it_stands_on() {
    for t in TURNS {
        // Model C: the core stands across the north edge of the first tray, 7 m to 10.4 m from its west end.
        let core = [(7.0, 7.4), (10.4, 7.4), (10.4, 10.2), (7.0, 10.2)];
        let m = [mass(1, &core, -0.4, 10.0, &t)];
        let found = free(rect(0.0, 0.0, 15.0, 10.0, &t), LOW, &m);
        let north: Vec<_> = found.into_iter().filter(|r| r.1 == 2).collect();
        same(
            &t,
            north,
            &[("north_1", 2, 0.0, 4.6), ("north_2", 2, 8.0, 15.0)],
        );
    }
}

#[test]
fn holes_are_numbered_after_the_contour_and_runs_without_a_label_by_their_edge() {
    let t = TURNS[0];
    let hole = [(3.0, 2.0), (3.0, 4.0), (5.0, 4.0), (5.0, 2.0)];
    let slab = Path2 {
        holes: vec![hole.iter().map(|p| t.of(v(p.0, p.1))).collect()],
        ..rect(0.0, 0.0, 8.0, 6.0, &t)
    };
    let names: Vec<_> = free(slab.clone(), LOW, &[])
        .into_iter()
        .map(|r| (r.0, r.1))
        .collect();
    let want = ["south", "east", "north", "west", "e4", "e5", "e6", "e7"];
    assert_eq!(
        names,
        want.iter()
            .map(|n| n.to_string())
            .zip(0..)
            .collect::<Vec<_>>()
    );
    // A second part goes on counting.
    let two = [Arc::new(slab), Arc::new(rect(10.0, 0.0, 2.0, 6.0, &t))];
    let found = runs(&free_edges(&two, LOW, &[], &LEVELS));
    assert_eq!(found.len(), 12);
    assert_eq!((found[8].0.as_str(), found[8].1), ("south_2", 8));
    assert_eq!(found[0].0, "south_1");
}

#[test]
fn a_remnant_too_short_for_a_parapet_is_no_run() {
    let t = TURNS[2];
    let w = wall(1, &[(8.0, 0.008), (8.0, 6.0)])
        .body(Body::Left)
        .top(2.7);
    let found = free(rect(0.0, 0.0, 8.0, 6.0, &t), LOW, &members(&[w], &t));
    assert!(found.iter().all(|r| r.0 != "east"), "{found:?}");
}

#[test]
fn the_plan_of_a_level_carries_the_free_edges_of_its_floors() {
    for t in TURNS {
        let l = wall(1, &[(0.0, 0.0), (8.0, 0.0), (8.0, 6.0)])
            .body(Body::Left)
            .top(2.7);
        let tray = written(10, 0.0, rect(0.0, 0.0, 8.0, 6.0, &t));
        let s = on_ground(&members(&[l], &t), &[], &[tray]);
        assert_eq!(s.plan.free_edges.len(), 1);
        let found = runs(&s.plan.free_edges[0].1);
        same(&t, found, &[("north", 2, 0.2, 8.0), ("west", 3, 0.0, 5.8)]);
        // The outer walls of a house stand on the edges of its slab.
        let s = on_ground(
            &members(&[shell(1, 0.0, 0.0, 8.0, 6.0)], &t),
            &[],
            &[auto(10, 0.0)],
        );
        assert_eq!(s.plan.free_edges[0].1, []);
    }
}

#[test]
fn the_trays_of_model_c() {
    // In world coordinates: tray1 at (-1, -5), 15 by 10; tray2 at (2, -4.2), 9 by 13; tray3 at (4, 0), 6 by 9. The core
    // stands at (6, 2.4), 3.4 by 2.8, and passes all three.
    let core: &[(f64, f64)] = &[(6.0, 2.4), (9.4, 2.4), (9.4, 5.2), (6.0, 5.2)];
    for t in TURNS {
        let m = [mass(1, core, -0.4, 9.6, &t)];
        let trays = [
            written(11, 0.0, rect(-1.0, -5.0, 15.0, 10.0, &t)),
            written(12, 0.0, rect(2.0, -4.2, 9.0, 13.0, &t)),
            written(13, 0.0, rect(4.0, 0.0, 6.0, 9.0, &t)),
        ];
        let s = on_ground(&m, &[], &trays);
        assert_eq!(s.problems, []);
        assert_eq!(s.plan.floors.len(), 3);
        for (f, (w, d)) in [(11, (15.0, 10.0)), (12, (9.0, 13.0)), (13, (6.0, 9.0))] {
            assert!((area_of(&parts(&s, f)[0]) - w * d).abs() < 1e-3);
        }
        let count: Vec<usize> = s.plan.free_edges.iter().map(|(_, r)| r.len()).collect();
        // The first is parted where the core stands across its north edge; the others contain it.
        assert_eq!(count, [5, 4, 4]);
    }
}
