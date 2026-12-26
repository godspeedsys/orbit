//! Rooms (4.7, 13.6): what closes one, what is left out of it, and the gap where one leaks.

mod plan_support;

use orbit_core::diag::{codes, Severity};
use orbit_core::ids::InstId;
use orbit_core::kernel::Region2;
use orbit_core::kinds::plan::{
    gap_text, open_space, room_at, rooms, Boundary, MemberOpening, Obstacle, RoomInput, SeedIn,
};
use orbit_core::kinds::{PlanMember, RoomPiece, Rooms};
use orbit_core::num::V2;
use orbit_core::value::Path2;
use plan_support::*;

#[derive(Default)]
struct Given {
    members: Vec<PlanMember>,
    openings: Vec<MemberOpening>,
    obstacles: Vec<Obstacle>,
    boundaries: Vec<Boundary>,
}

impl Given {
    fn walls(walls: &[WallSpec], t: &Turn) -> Given {
        Given {
            members: members(walls, t),
            ..Given::default()
        }
    }

    fn input(&self) -> RoomInput<'_> {
        RoomInput {
            level: GROUND,
            elevation: 0.0,
            storeys: &[0.0, 2.7],
            members: &self.members,
            openings: &self.openings,
            obstacles: &self.obstacles,
            boundaries: &self.boundaries,
        }
    }

    fn rooms(&self) -> Rooms {
        rooms(&self.input())
    }

    fn at(&self, p: (f64, f64), t: &Turn) -> SeedIn {
        room_at(&self.input(), &self.rooms(), t.of(v(p.0, p.1)))
    }

    #[track_caller]
    fn room(&self, p: (f64, f64), t: &Turn) -> RoomPiece {
        match self.at(p, t) {
            SeedIn::Room(i) => self.rooms().pieces[i].clone(),
            other => panic!("{}: {p:?} is in {other:?}", t.name),
        }
    }

    #[track_caller]
    fn gap(&self, p: (f64, f64), t: &Turn) -> (V2, V2) {
        match self.at(p, t) {
            SeedIn::Outside(Some((a, b))) => (t.back(a), t.back(b)),
            other => panic!("{}: {p:?} is in {other:?}", t.name),
        }
    }
}

fn whole(r: &Rooms) -> usize {
    r.pieces.iter().filter(|p| p.leak.is_none()).count()
}

fn line(inst: u128, pts: &[(f64, f64)], t: &Turn) -> Boundary {
    Boundary {
        inst: InstId(inst),
        path: Path2 {
            closed: false,
            ..path(pts, t)
        },
    }
}

fn block(inst: u128, x: f64, y: f64, w: f64, d: f64, heights: (f64, f64), t: &Turn) -> Obstacle {
    Obstacle {
        inst: InstId(inst),
        plan: Region2::from_path(&rect(x, y, w, d, t)).unwrap(),
        base: heights.0,
        top: heights.1,
    }
}

fn house() -> WallSpec {
    shell(1, 0.0, 0.0, 8.0, 6.0).top(3.6)
}

/// A wall across the house at x = 5, 100 mm to each side.
fn partition() -> WallSpec {
    wall(2, &[(5.0, 0.2), (5.0, 5.8)])
}

#[test]
fn a_partition_makes_two_rooms() {
    // Whether or not its top is written: a floor above lies over it, but it closes the rooms below (4.7).
    for t in TURNS {
        for p in [partition(), partition().top(2.0)] {
            let g = Given::walls(&[house(), p], &t);
            let r = g.rooms();
            assert_eq!((r.level, r.pieces.len(), whole(&r)), (GROUND, 2, 2));
            let west = g.room((2.0, 3.0), &t);
            is_outline(
                &t,
                &west.outline,
                &[(0.2, 0.2), (4.9, 0.2), (4.9, 5.8), (0.2, 5.8)],
                &[],
            );
            assert_eq!(west.bounded_by, [InstId(1), InstId(2)]);
            let east = g.room((6.0, 3.0), &t);
            is_outline(
                &t,
                &east.outline,
                &[(5.1, 0.2), (7.8, 0.2), (7.8, 5.8), (5.1, 5.8)],
                &[],
            );
        }
    }
}

#[test]
fn rooms_come_in_order_from_the_lowest_corner() {
    let t = TURNS[0];
    let g = Given::walls(
        &[house(), partition(), wall(3, &[(0.2, 3.0), (4.9, 3.0)])],
        &t,
    );
    let first: Vec<V2> = g.rooms().pieces.iter().map(|p| p.outline.pts[0]).collect();
    for (p, q) in first.iter().zip([v(0.2, 0.2), v(5.1, 0.2), v(0.2, 3.1)]) {
        assert!((*p - q).length() < 1e-5, "{first:?}");
    }
}

#[test]
fn an_opening_to_the_floor_joins_two_rooms_and_a_hatch_does_not() {
    let t = TURNS[2];
    let base = MemberOpening {
        member: InstId(2),
        seg: 0,
        from: 2.0,
        to: 3.0,
        bottom: 0.0,
        top: Some(2.1),
    };
    // (bottom, top, rooms). "Reaches within 100 mm of the floor" (13.6 step 2).
    for (bottom, top, count) in [
        (0.0, Some(2.1), 1),
        (0.0, None, 1),
        (0.1, Some(2.1), 1),
        (0.12, Some(2.1), 2),
        (0.9, Some(2.1), 2),
    ] {
        let mut g = Given::walls(&[house(), partition()], &t);
        g.openings = vec![MemberOpening {
            bottom,
            top,
            ..base
        }];
        assert_eq!(whole(&g.rooms()), count, "{bottom} {top:?}");
    }
    // The room goes through it, and the two ends of the partition stand in it.
    let mut g = Given::walls(&[house(), partition()], &t);
    g.openings = vec![base];
    let r = g.room((2.0, 3.0), &t);
    // 7.6 by 5.6, less 200 mm by 4.6 m of partition.
    assert!((area_of(&r.outline) - (7.6 * 5.6 - 0.2 * 4.6)).abs() < 1e-4);
}

#[test]
fn a_room_with_a_gap_reports_the_leak() {
    for t in TURNS {
        let mut g = Given::walls(&[house()], &t);
        // An opening 1 m wide in the south wall, from x = 3 to 4.
        g.openings = vec![MemberOpening {
            member: InstId(1),
            seg: 0,
            from: 3.0,
            to: 4.0,
            bottom: 0.0,
            top: Some(2.1),
        }];
        let r = g.rooms();
        assert_eq!(whole(&r), 0, "{}", t.name);
        let [p] = r.pieces.as_slice() else {
            panic!("{r:?}")
        };
        let (a, b) = p.leak.unwrap();
        for (a, b) in [(t.back(a), t.back(b)), g.gap((6.0, 4.0), &t)] {
            assert!(((b - a).length() - 1.0).abs() < 1e-6);
            for p in [a, b] {
                assert!(
                    (p.x - 3.0).abs() < 1e-6 || (p.x - 4.0).abs() < 1e-6,
                    "{p:?}"
                );
                assert!((-1e-6..=0.200001).contains(&p.y), "{p:?}");
            }
        }
        // The rest of it is where the room would be.
        let area = area_of(&p.outline);
        assert!(
            (7.6 * 5.6 - 1e-3..=7.6 * 5.6 + 0.2 + 1e-3).contains(&area),
            "{area}"
        );
    }
}

#[test]
fn the_other_room_is_not_wrong_for_the_leak_of_one() {
    for t in TURNS {
        let mut g = Given::walls(&[house(), partition()], &t);
        g.openings = vec![MemberOpening {
            member: InstId(1),
            seg: 3,
            from: 1.0,
            to: 1.9,
            bottom: 0.0,
            top: None,
        }];
        let r = g.rooms();
        assert_eq!((r.pieces.len(), whole(&r)), (2, 1));
        assert!(matches!(g.at((6.0, 3.0), &t), SeedIn::Room(0)));
        let (a, b) = g.gap((2.0, 3.0), &t);
        assert!(((b - a).length() - 0.9).abs() < 1e-6);
        assert!(a.x < 0.21 && b.x < 0.21);
    }
}

#[test]
fn a_door_is_closed() {
    // Members are given gross and doors are not `openings`, so there is nothing to give: the room is whole.
    let t = TURNS[0];
    assert_eq!(whole(&Given::walls(&[house()], &t).rooms()), 1);
}

#[test]
fn what_closes_a_room_is_what_stands_in_the_band() {
    let t = TURNS[0];
    let across = |base: f64, top: Option<f64>| WallSpec {
        top,
        base,
        ..partition()
    };
    for (base, top, count) in [
        (0.0, None, 2),
        (0.0, Some(0.9), 2),
        (0.0, Some(0.1), 1),
        (1.0, Some(2.7), 1),
        (0.95, None, 2),
        (-1.0, Some(0.05), 1),
        (-2.7, None, 1),
    ] {
        let g = Given::walls(&[house(), across(base, top)], &t);
        assert_eq!(whole(&g.rooms()), count, "{base} {top:?}");
        // A bounding member closes one just as well.
        let g = Given::walls(&[house(), across(base, top).bounds()], &t);
        assert_eq!(whole(&g.rooms()), count, "{base} {top:?}");
    }
}

#[test]
fn an_obstacle_is_no_part_of_the_room() {
    for t in TURNS {
        let mut g = Given::walls(&[house()], &t);
        g.obstacles = vec![
            // a chimney breast against the north wall, a column, and a lamp that hangs from the ceiling
            block(7, 3.0, 5.0, 1.5, 0.8, (0.0, 6.0), &t),
            block(8, 6.0, 2.0, 0.4, 0.4, (0.0, 2.7), &t),
            block(9, 1.0, 1.0, 0.4, 0.4, (2.0, 2.7), &t),
        ];
        let r = g.room((2.0, 3.0), &t);
        let contour = [
            (0.2, 0.2),
            (7.8, 0.2),
            (7.8, 5.8),
            (4.5, 5.8),
            (4.5, 5.0),
            (3.0, 5.0),
            (3.0, 5.8),
            (0.2, 5.8),
        ];
        let column = [(6.0, 2.0), (6.0, 2.4), (6.4, 2.4), (6.4, 2.0)];
        is_outline(&t, &r.outline, &contour, &[&column]);
        assert_eq!(r.bounded_by, [1, 7, 8].map(InstId));
        assert_eq!(g.at((6.2, 2.2), &t), SeedIn::Wall(InstId(8)));
        assert_eq!(g.at((0.1, 3.0), &t), SeedIn::Wall(InstId(1)));
    }
}

#[test]
fn a_boundary_divides_an_open_plan() {
    for t in TURNS {
        // From face to face, a little short of them, and as a line with a corner.
        for (x0, x1) in [(0.2, 7.8), (0.207, 7.792), (0.0, 8.0)] {
            let mut g = Given::walls(&[house()], &t);
            g.boundaries = vec![line(5, &[(x0, 3.0), (x1, 3.0)], &t)];
            assert_eq!(whole(&g.rooms()), 2);
            let south = g.room((2.0, 1.0), &t);
            is_outline(
                &t,
                &south.outline,
                &[(0.2, 0.2), (7.8, 0.2), (7.8, 3.0), (0.2, 3.0)],
                &[],
            );
            assert_eq!(south.bounded_by, [InstId(1), InstId(5)]);
        }
        let mut g = Given::walls(&[house()], &t);
        g.boundaries = vec![line(5, &[(4.0, 0.2), (4.0, 3.0), (7.8, 3.0)], &t)];
        let nook = g.room((6.0, 1.0), &t);
        is_outline(
            &t,
            &nook.outline,
            &[(4.0, 0.2), (7.8, 0.2), (7.8, 3.0), (4.0, 3.0)],
            &[],
        );
        let rest = g.room((2.0, 1.0), &t);
        assert!((area_of(&rest.outline) - (7.6 * 5.6 - 3.8 * 2.8)).abs() < 1e-4);
        // One that stops short of the wall divides nothing.
        g.boundaries = vec![line(5, &[(0.2, 3.0), (6.0, 3.0)], &t)];
        assert_eq!(whole(&g.rooms()), 1);
    }
}

#[test]
fn a_terrace_enclosed_by_parapets_alone_is_a_space() {
    for t in TURNS {
        let rim = WallSpec {
            thickness: 0.18,
            ..shell(1, 2.0, -4.2, 9.0, 13.0)
        };
        let g = Given::walls(&[rim.bounds().top(0.85)], &t);
        let r = g.room((5.0, 0.0), &t);
        let inner = [(2.18, -4.02), (10.82, -4.02), (10.82, 8.62), (2.18, 8.62)];
        is_outline(&t, &r.outline, &inner, &[]);
    }
}

/// Model C's living room: the sill wall round its south and east, two boundaries, and the core between them.
fn living(t: &Turn, boundaries: &[usize]) -> Given {
    let sill = wall(1, &[(2.4, -3.6), (10.6, -3.6), (10.6, 1.8)])
        .thick(0.3)
        .top(0.95);
    let lines = [
        line(20, &[(10.6, 1.8), (10.6, 3.4), (9.4, 3.4)], t),
        line(21, &[(2.4, -3.6), (2.4, 3.0), (6.0, 3.0)], t),
    ];
    Given {
        members: members(&[sill], t),
        obstacles: vec![block(3, 6.0, 2.4, 3.4, 2.8, (-0.4, 9.6), t)],
        boundaries: boundaries.iter().map(|i| lines[*i].clone()).collect(),
        ..Given::default()
    }
}

#[test]
fn the_living_room_of_model_c() {
    for t in TURNS {
        let r = living(&t, &[0, 1]).room((4.0, 0.0), &t);
        let want = [
            (2.4, -3.45),
            (10.45, -3.45),
            (10.45, 1.8),
            (10.6, 1.8),
            (10.6, 3.4),
            (9.4, 3.4),
            (9.4, 2.4),
            (6.0, 2.4),
            (6.0, 3.0),
            (2.4, 3.0),
        ];
        is_outline(&t, &r.outline, &want, &[]);
        assert_eq!(r.bounded_by, [1, 3, 20, 21].map(InstId));
    }
}

#[test]
fn removing_one_boundary_opens_the_living_room_there() {
    for t in TURNS {
        // Without the eastern line: from the end of the sill wall to the core. The corners nearest one another are
        // (10.45, 1.8) and (9.4, 2.4).
        let g = living(&t, &[1]);
        assert_eq!(whole(&g.rooms()), 0);
        let (a, b) = g.gap((4.0, 0.0), &t);
        let (a, b) = if a.x > b.x { (a, b) } else { (b, a) };
        assert!(
            (a - v(10.45, 1.8)).length() < 1e-5 && (b - v(9.4, 2.4)).length() < 1e-5,
            "{a:?} {b:?}"
        );
        // Without either, what lies between the core and the sill wall is still between them, and what lies west of both
        // is in the open.
        assert!(matches!(
            living(&t, &[]).at((7.0, 0.0), &t),
            SeedIn::Outside(Some(_))
        ));
        assert_eq!(living(&t, &[]).at((4.0, 0.0), &t), SeedIn::Outside(None));
    }
}

#[test]
fn nothing_goes_round_a_seed_out_of_doors() {
    for t in TURNS {
        let g = Given::walls(&[house()], &t);
        assert_eq!(g.at((20.0, 3.0), &t), SeedIn::Outside(None));
        assert_eq!(g.at((8.5, 3.0), &t), SeedIn::Outside(None));
    }
    assert_eq!(
        Given::default().at((0.0, 0.0), &TURNS[0]),
        SeedIn::Outside(None)
    );
    assert_eq!(Given::default().rooms().pieces, []);
}

#[test]
fn the_leak_is_the_gap_and_not_the_way_round_the_house() {
    // Two rooms in a row, both open: the inner to the outer by an opening, the outer to the garden by a wider one. From
    // the inner room the nearer is named.
    let t = TURNS[1];
    let mut g = Given::walls(&[house(), partition()], &t);
    g.openings = vec![
        MemberOpening {
            member: InstId(2),
            seg: 0,
            from: 2.0,
            to: 2.8,
            bottom: 0.0,
            top: None,
        },
        MemberOpening {
            member: InstId(1),
            seg: 1,
            from: 2.0,
            to: 4.0,
            bottom: 0.0,
            top: None,
        },
    ];
    let (a, b) = g.gap((2.0, 3.0), &t);
    assert!(((b - a).length() - 0.8).abs() < 1e-6, "{a:?} {b:?}");
    let (a, b) = g.gap((7.0, 3.0), &t);
    assert!(((b - a).length() - 2.0).abs() < 1e-6 || ((b - a).length() - 0.8).abs() < 1e-6);
}

#[test]
fn a_space_that_leaks_says_where() {
    let gap = (v(3.0, 0.1), v(4.2, 0.1));
    assert_eq!(
        gap_text(gap.0, gap.1),
        "1.200 m from (3.000 m, 0.100 m) to (4.200 m, 0.100 m)"
    );
    let d = open_space(InstId(5), "kitchen", Some(gap));
    assert_eq!(
        (d.code, d.severity, d.subject),
        (codes::E_SPACE_OPEN, Severity::Error, Some(InstId(5)))
    );
    assert!(
        d.message.contains("`kitchen`") && d.message.contains("1.200 m"),
        "{}",
        d.message
    );
    assert!(d.notes.iter().any(|n| n.1.contains("`boundary`")));
    assert!(d.notes.iter().any(|n| n.1.contains("`outline:`")));
    assert_eq!(
        open_space(InstId(5), "kitchen", None).message,
        "nothing encloses `kitchen`"
    );
}

#[test]
fn the_net_area_leaves_out_wells_holes_and_what_overlaps_once() {
    use orbit_core::kernel::Region2;
    use orbit_core::kinds::plan::net_area;
    for t in TURNS {
        let of = |x, y, w, d| Region2::from_path(&rect(x, y, w, d, &t)).unwrap();
        let room = rect(0.0, 0.0, 6.0, 4.0, &t);
        for (out, want) in [
            (vec![], 24.0),
            (vec![of(1.0, 1.0, 2.0, 1.0)], 22.0),
            // Half of it is outside the room.
            (vec![of(5.0, 1.0, 2.0, 1.0)], 23.0),
            // Two that share 1 by 1 m.
            (vec![of(1.0, 1.0, 2.0, 1.0), of(2.0, 1.0, 2.0, 1.0)], 21.0),
            (vec![of(8.0, 1.0, 2.0, 1.0)], 24.0),
        ] {
            let got = net_area(&room, &out).unwrap();
            assert!(
                (got - want).abs() < 1e-4,
                "{}: {got} and not {want}",
                t.name
            );
        }
    }
}
