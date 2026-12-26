//! Site yielding and headspace (4.5 rule 6): the ground loses exactly what a block takes up in it, a floor set into it gets
//! its room, and of two site blocks one keeps its place. Every case is built in five poses, two of them turned 30 degrees.

mod structure_util;

use orbit_core::ids::InstId;
use orbit_core::kernel::{Cell, ConvexRegion, Solid};
use orbit_core::kinds::site::{
    headspace, headspace_end, yielding, Ground, InGround, Nature, Yielded,
};
use orbit_core::kinds::VoidRole;
use orbit_core::num::{Frame, V3};
use proptest::prelude::*;
use structure_util::*;

fn body(inst: u128, nature: Nature, cells: &[Cell]) -> InGround {
    InGround {
        inst: InstId(inst),
        nature,
        cells: cells.to_vec(),
        through: Vec::new(),
    }
}

fn rock(inst: u128, cells: &[Cell]) -> InGround {
    body(inst, Nature::Site(Ground::Terrain), cells)
}

fn water(inst: u128, cells: &[Cell]) -> InGround {
    body(inst, Nature::Site(Ground::Water), cells)
}

fn building(inst: u128, cells: &[Cell]) -> InGround {
    body(inst, Nature::Building, cells)
}

fn floor(inst: u128, cells: &[Cell], room_to: f64) -> InGround {
    body(inst, Nature::Floor { room_to }, cells)
}

/// Who takes from whom, and as what.
fn rows(claims: &[Yielded]) -> Vec<(u128, u128, VoidRole)> {
    claims
        .iter()
        .map(|y| (y.claim.target.0, y.claimant.0, y.claim.role))
        .collect()
}

/// What is left of a block after every claim on it, and the volume each claim took.
#[track_caller]
fn apply(shell: &[Cell], inst: u128, claims: &[Yielded]) -> (Vec<Cell>, Vec<f64>) {
    let own: Vec<&Yielded> = claims.iter().filter(|y| y.claim.target.0 == inst).collect();
    let voids: Vec<ConvexRegion> = own.iter().flat_map(|y| y.claim.region.clone()).collect();
    let cut = cut_soundly(shell, &voids);
    let mut taken = Vec::new();
    let mut from = cut.removed.iter();
    for y in own {
        let n = y.claim.region.len();
        taken.push(from.by_ref().take(n).map(Solid::volume).sum());
    }
    (cut.cells, taken)
}

/// Ground whose top falls: `z0` at the origin of the pose, `sx` and `sy` along it; 20 by 20 m about the origin.
fn hillside(f: &Frame, z0: f64, sx: f64, sy: f64) -> Vec<Cell> {
    let mut plan = [(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)]
        .map(|(x, y)| at(f, x, y))
        .to_vec();
    if f.is_reflection() {
        plan.reverse();
    }
    let base = slope(f, -20.0, 0.0, 0.0);
    vec![Cell::between(&plan, &base.flipped(), &slope(f, z0, sx, sy)).unwrap()]
}

// ---- What a block takes ----

#[test]
fn a_block_in_sloping_ground_takes_what_it_fills() {
    // A cellar 4 by 3 m from -2 to 2, in ground that is at 0 over its middle and falls 1 in 4 along x: at its sides the
    // ground is 0.5 m up and down, so all of the slope is within its height.
    for f in poses() {
        let ground = hillside(&f, 0.0, -0.25, 0.0);
        let cellar = block(&f, (-2.0, 2.0), (-1.5, 1.5), (-2.0, 2.0));
        let blocks = [rock(1, &ground), building(2, &cellar)];
        let claims = yielding(&blocks);
        assert_eq!(rows(&claims), [(1, 2, VoidRole::Seat)]);
        assert_eq!(claims[0].claim.face, None);
        let (left, taken) = apply(&ground, 1, &claims);
        within(taken[0], 4.0 * 3.0 * 2.0, 1e-3);
        within(volume(&ground) - volume(&left), 24.0, 1e-3);
        apart(&left, &cellar);
        // The bottom, two sides 2 m high on average, and the uphill and downhill ends at 2.5 and 1.5.
        let t = touching(&cellar, &left);
        assert_eq!(t.len(), 5);
        close(
            t.iter().map(|t| t.1).sum(),
            12.0 + 2.0 * 4.0 * 2.0 + 3.0 * (2.5 + 1.5),
        );
    }
}

#[test]
fn a_block_in_stepped_ground_takes_from_each_step() {
    // Ledges at 0, 1 and 2 m, each 4 m deep, and a block across all three from -1 to 5 m: 2 m of it in each.
    for f in poses() {
        let steps: Vec<Vec<Cell>> = [(0.0, 0.0), (4.0, 1.0), (8.0, 2.0)]
            .iter()
            .map(|(y, top)| block(&f, (0.0, 12.0), (*y, y + 4.0), (-3.0, *top)))
            .collect();
        let house = block(&f, (3.0, 8.0), (2.0, 10.0), (-1.0, 5.0));
        let mut blocks: Vec<InGround> = steps.iter().zip(1..).map(|(s, i)| rock(i, s)).collect();
        blocks.push(building(9, &house));
        let claims = yielding(&blocks);
        let seat = VoidRole::Seat;
        assert_eq!(rows(&claims), [(1, 9, seat), (2, 9, seat), (3, 9, seat)]);
        for (i, volume) in [
            (0, 5.0 * 2.0 * 1.0),
            (1, 5.0 * 4.0 * 2.0),
            (2, 5.0 * 2.0 * 3.0),
        ] {
            let (left, taken) = apply(&steps[i], i as u128 + 1, &claims);
            close(taken[0], volume);
            apart(&left, &house);
        }
    }
}

#[test]
fn a_block_on_the_ground_takes_nothing() {
    for f in poses() {
        let ground = block(&f, (0.0, 10.0), (0.0, 10.0), (-2.0, 0.0));
        for z in [0.0, 1e-5, -1e-5, 1.0] {
            let house = block(&f, (2.0, 6.0), (2.0, 6.0), (z, z + 3.0));
            assert_eq!(yielding(&[rock(1, &ground), building(2, &house)]), []);
        }
        // Beside it, against its side.
        let beside = block(&f, (10.0, 12.0), (0.0, 4.0), (-2.0, 3.0));
        assert_eq!(yielding(&[rock(1, &ground), building(2, &beside)]), []);
    }
}

#[test]
fn a_pier_stands_in_the_water_and_on_the_bed() {
    // Model C's pier: 300 mm square from the bed at -4.7, in 500 mm of water.
    for f in poses() {
        let g = moved(&f, -8.0, -8.0);
        let bed = block(&g, (0.0, 30.0), (0.0, 24.0), (-6.7, -4.7));
        let run = block(&g, (0.0, 30.0), (0.0, 9.0), (-4.7, -4.2));
        let pier = block(&f, (2.35, 2.65), (-3.95, -3.65), (-4.7, -0.4));
        let claims = yielding(&[rock(1, &bed), water(2, &run), building(3, &pier)]);
        assert_eq!(rows(&claims), [(2, 3, VoidRole::Seat)]);
        let (left, taken) = apply(&run, 2, &claims);
        close(taken[0], 0.3 * 0.3 * 0.5);
        apart(&left, &pier);
        assert_eq!(touching(&pier, &left).len(), 4);
        within(touch_area(&pier, &bed), 0.09, 1e-5);
    }
}

#[test]
fn seats_are_in_document_order_and_what_two_blocks_share_goes_once() {
    // Two blocks that overlap each other by 1 m in the ground. The first takes all it fills, the second the rest.
    let f = Frame::WORLD;
    let ground = block(&f, (0.0, 10.0), (0.0, 10.0), (-2.0, 0.0));
    let a = block(&f, (1.0, 4.0), (1.0, 3.0), (-1.0, 1.0));
    let b = block(&f, (3.0, 6.0), (1.0, 3.0), (-1.0, 1.0));
    let claims = yielding(&[building(8, &a), rock(1, &ground), building(4, &b)]);
    assert_eq!(
        rows(&claims),
        [(1, 8, VoidRole::Seat), (1, 4, VoidRole::Seat)]
    );
    let (_, taken) = apply(&ground, 1, &claims);
    close(taken[0], 6.0);
    close(taken[1], 4.0);
}

// ---- Headspace ----

#[test]
fn where_the_room_over_a_floor_ends() {
    let storeys = [0.0, 3.1, 6.2];
    for (top, level, want, why) in [
        (0.0, 0.0, 3.1, "on the first storey"),
        (3.1, 3.1, 6.2, "on the next"),
        (6.2, 6.2, 8.9, "on the last: 2.7 m"),
        (-0.15, 0.0, 3.1, "dropped 150 mm from its level"),
        (0.3, 0.0, 3.1, "raised"),
        (3.5, 0.0, 6.2, "raised above the next storey"),
        (
            -0.3,
            -0.3,
            3.1,
            "a terrace on a datum below the first storey",
        ),
        (0.0, -0.3, 3.1, "on a datum, its top level with a storey"),
        (
            -3.0,
            -3.0,
            0.0,
            "a cellar on a datum: a whole room below the storey",
        ),
        (-2.7, -2.7, 0.0, "exactly a room"),
        (-2.5, -2.5, 3.1, "less than a room"),
        (7.0, 7.0, 9.7, "above them all"),
    ] {
        within(headspace_end(top, level, &storeys), want, 1e-9);
        let mut reversed = storeys;
        reversed.reverse();
        within(headspace_end(top, level, &reversed), want, 1e-9);
        assert!(!why.is_empty());
    }
    within(headspace_end(1.0, 1.0, &[]), 3.7, 1e-12);
}

#[test]
fn a_floor_set_into_a_hillside_gets_its_room() {
    // The floor is 6 by 4 m and 300 mm thick, its top at 0. The ground is 1 m up over its middle and rises 1 in 4 along y:
    // 0.5 to 1.5 m of it lies over the floor, all of which goes, up to a room of 2.7 m.
    for f in poses() {
        let ground = hillside(&f, 1.0, 0.0, 0.25);
        let (slab, _) = slab(2, &f, &rect(-3.0, -2.0, 6.0, 4.0), (-0.3, 0.0));
        let claims = yielding(&[rock(1, &ground), floor(2, &slab, 2.7)]);
        assert_eq!(
            rows(&claims),
            [(1, 2, VoidRole::Seat), (1, 2, VoidRole::Headspace)]
        );
        let (left, taken) = apply(&ground, 1, &claims);
        close(taken[0], 24.0 * 0.3);
        close(taken[1], 24.0 * 1.0);
        apart(&left, &slab);
        // Nothing is left over the floor.
        let room = block(&f, (-3.0, 3.0), (-2.0, 2.0), (0.0, 2.7));
        apart(&left, &room);
    }
}

#[test]
fn the_room_ends_where_it_is_told_to() {
    // Under 5 m of rock, a room up to 2 m leaves a cave: 3 m of rock over it.
    for f in poses() {
        let ground = block(&f, (0.0, 10.0), (0.0, 10.0), (-2.0, 5.0));
        let (slab, _) = slab(2, &f, &rect(2.0, 2.0, 4.0, 3.0), (-0.2, 0.0));
        let claims = yielding(&[rock(1, &ground), floor(2, &slab, 2.0)]);
        let (left, taken) = apply(&ground, 1, &claims);
        close(taken[0], 12.0 * 0.2);
        close(taken[1], 12.0 * 2.0);
        close(volume(&left), 700.0 - 12.0 * 2.2);
        let over = block(&f, (2.0, 6.0), (2.0, 5.0), (2.0, 5.0));
        close(
            touch_area(&block(&f, (2.0, 6.0), (2.0, 5.0), (0.0, 2.0)), &left),
            12.0 + 14.0 * 2.0,
        );
        assert!(!yielding(&[rock(1, &left), building(3, &over)]).is_empty());
    }
}

#[test]
fn the_room_over_an_l_is_an_l() {
    let l = path(&[
        (0.0, 0.0),
        (8.0, 0.0),
        (8.0, 3.0),
        (3.0, 3.0),
        (3.0, 7.0),
        (0.0, 7.0),
    ]);
    for f in poses() {
        let g = moved(&f, 2.0, 2.0);
        let ground = block(&f, (0.0, 12.0), (0.0, 12.0), (-2.0, 1.0));
        let (slab, _) = slab(2, &g, &l, (-0.25, 0.0));
        assert!(slab.len() > 1);
        assert_eq!(headspace(&slab, 2.7).len(), slab.len());
        let claims = yielding(&[rock(1, &ground), floor(2, &slab, 2.7)]);
        let (left, taken) = apply(&ground, 1, &claims);
        close(taken[0], 36.0 * 0.25);
        close(taken[1], 36.0);
        // The rock in the corner of the L stays.
        close(volume(&left), 144.0 * 3.0 - 36.0 * 1.25);
    }
}

#[test]
fn a_floor_that_only_touches_the_ground_has_no_headspace() {
    // Model C's first tray bears on the ledge at -0.4 m, and is not seated in it; the ledge ends under it.
    for f in poses() {
        let ledge = block(&f, (-4.0, 16.0), (2.0, 16.0), (-6.7, -0.4));
        let tray = block(&f, (-1.0, 14.0), (-5.0, 5.0), (-0.4, 0.0));
        assert_eq!(yielding(&[rock(1, &ledge), floor(2, &tray, 3.1)]), []);
        close(touch_area(&tray, &ledge), 15.0 * 3.0);
        // Rock that begins over a floor is not one it is seated in.
        let above = block(&f, (0.0, 5.0), (0.0, 5.0), (1.0, 2.0));
        assert_eq!(yielding(&[rock(1, &above), floor(2, &tray, 3.1)]), []);
    }
}

#[test]
fn the_cliff_makes_room_for_a_tray() {
    // A tray 1 m into the cliff, which rises 1.2 m above it: the seat is 0.4 m high, the room as high as the rock.
    for f in poses() {
        let cliff = block(&f, (16.0, 24.0), (6.0, 18.0), (-6.7, 4.3));
        let tray = block(&f, (8.0, 17.0), (7.0, 12.0), (2.7, 3.1));
        let claims = yielding(&[rock(1, &cliff), floor(2, &tray, 6.2)]);
        let (left, taken) = apply(&cliff, 1, &claims);
        close(taken[0], 1.0 * 5.0 * 0.4);
        close(taken[1], 1.0 * 5.0 * 1.2);
        apart(&left, &tray);
    }
}

#[test]
fn no_room_where_there_is_no_height() {
    let (slab, _) = slab(2, &Frame::WORLD, &rect(0.0, 0.0, 4.0, 4.0), (-0.3, 0.0));
    assert_eq!(headspace(&slab, 0.0), []);
    assert_eq!(headspace(&slab, -1.0), []);
    let r = &headspace(&slab, 2.7)[0];
    assert!(r.is_bounded());
    let room = Cell::from_planes(&r.planes).unwrap();
    close(room.volume(), 16.0 * 2.7);
    within(room.extent(V3::Z).0, 0.0, 1e-6);
}

// ---- Site against site ----

#[test]
fn of_two_site_blocks_one_yields() {
    // Two masses that share 2 by 4 by 1 m.
    for f in poses() {
        let a = block(&f, (0.0, 6.0), (0.0, 4.0), (-1.0, 0.0));
        let b = block(&f, (4.0, 9.0), (0.0, 4.0), (-1.0, 0.0));
        let seat = VoidRole::Seat;
        for (blocks, loser, keeper) in [
            ([rock(1, &a), rock(2, &b)], 2, 1),
            ([rock(2, &b), rock(1, &a)], 1, 2),
            ([water(1, &a), water(2, &b)], 2, 1),
            // Water yields to terrain, whichever is first.
            ([water(1, &a), rock(2, &b)], 1, 2),
            ([rock(1, &a), water(2, &b)], 2, 1),
        ] {
            let claims = yielding(&blocks);
            assert_eq!(rows(&claims), [(loser, keeper, seat)]);
            let shell = if loser == 1 { &a } else { &b };
            let (left, taken) = apply(shell, loser, &claims);
            close(taken[0], 8.0);
            apart(&left, if keeper == 1 { &a } else { &b });
        }
    }
}

#[test]
fn the_ground_of_model_c() {
    // The ledge and the cliff overlap the bed in plan, but the bed's top is at -4.7 and all three go down to -6.7.
    for f in poses() {
        let ledge = block(&f, (-4.0, 16.0), (2.0, 16.0), (-6.7, -0.4));
        let cliff = block(&f, (16.0, 24.0), (6.0, 18.0), (-6.7, 4.3));
        let bed = block(&f, (-8.0, 22.0), (-8.0, 16.0), (-6.7, -4.7));
        let run = block(&f, (-8.0, 22.0), (-8.0, 1.0), (-4.7, -4.2));
        let blocks = [
            rock(1, &ledge),
            rock(2, &cliff),
            rock(3, &bed),
            water(4, &run),
        ];
        let claims = yielding(&blocks);
        let seat = VoidRole::Seat;
        assert_eq!(rows(&claims), [(3, 1, seat), (3, 2, seat)]);
        let (left, taken) = apply(&bed, 3, &claims);
        within(taken[0], 20.0 * 14.0 * 2.0, 2e-3);
        within(taken[1], 6.0 * 10.0 * 2.0, 2e-3);
        apart(&left, &ledge);
        apart(&left, &cliff);
        apart(&ledge, &cliff);
        within(touch_area(&run, &left), 30.0 * 9.0, 1e-3);
    }
}

// ---- The boulder ----

#[test]
fn a_boulder_through_a_floor() {
    // A site block that names the floor in `through`: the floor loses, and gets no seat and no room of it. The ground beside
    // it, which names nothing, yields as ever.
    for f in poses() {
        let (slab, _) = slab(2, &f, &rect(0.0, 0.0, 8.0, 6.0), (-0.3, 0.0));
        let stone = block(&f, (2.0, 4.0), (2.0, 3.0), (-2.0, 0.6));
        let ground = block(&f, (6.0, 10.0), (0.0, 6.0), (-2.0, 0.5));
        let boulder = InGround {
            through: vec![InstId(2)],
            ..rock(1, &stone)
        };
        let blocks = [boulder, rock(3, &ground), floor(2, &slab, 2.7)];
        let claims = yielding(&blocks);
        assert_eq!(
            rows(&claims),
            [
                (3, 2, VoidRole::Seat),
                (3, 2, VoidRole::Headspace),
                (2, 1, VoidRole::Passage)
            ]
        );
        let (left, taken) = apply(&slab, 2, &claims);
        close(taken[0], 2.0 * 1.0 * 0.3);
        apart(&left, &stone);
        assert_eq!(touching(&stone, &left).len(), 4);
        let (_, taken) = apply(&ground, 3, &claims);
        close(taken[0], 2.0 * 6.0 * 0.3);
        close(taken[1], 2.0 * 6.0 * 0.5);
    }
}

#[test]
fn building_blocks_do_not_yield_to_each_other() {
    let f = Frame::WORLD;
    let a = block(&f, (0.0, 6.0), (0.0, 4.0), (-1.0, 0.0));
    let b = block(&f, (4.0, 9.0), (0.0, 4.0), (-1.0, 0.0));
    assert_eq!(yielding(&[building(1, &a), floor(2, &b, 2.7)]), []);
    assert_eq!(yielding(&[]), []);
}

// ---- Any block in any slope ----

proptest! {
    #![proptest_config(ProptestConfig { cases: 150, failure_persistence: None, ..ProptestConfig::default() })]

    /// A floor under the surface of any slope: the seat is the floor, the room is what is over it, and the ground that is
    /// left with what was taken is the ground there was.
    #[test]
    fn a_floor_in_any_slope(
        turn in 0.0f64..6.3, by in 0.0f64..6.3, sx in -0.2f64..0.2, sy in -0.2f64..0.2,
        w in 1.0f64..5.0, d in 1.0f64..5.0, thick in 0.1f64..0.5,
    ) {
        let f = frame(40.0, -9.0, turn, false);
        // Over the middle the ground is 1.5 m up, and no corner of the floor is as far as 3.6 m from there, or 1.02 m lower.
        let ground = hillside(&f, 1.5, sx, sy);
        let g = f.compose(&frame(0.0, 0.0, by, false));
        let (slab, _) = slab(2, &g, &rect(-w / 2.0, -d / 2.0, w, d), (-thick, 0.0));
        let claims = yielding(&[rock(1, &ground), floor(2, &slab, 2.7)]);
        prop_assert_eq!(rows(&claims), [(1, 2, VoidRole::Seat), (1, 2, VoidRole::Headspace)]);
        let (left, taken) = apply(&ground, 1, &claims);
        within(taken[0], w * d * thick, 1e-3);
        within(taken[1], w * d * 1.5, 1e-3);
        within(volume(&left) + taken[0] + taken[1], volume(&ground), 1e-2);
        apart(&left, &slab);
    }

    /// A block anywhere in level ground takes the part of it that is inside.
    #[test]
    fn a_block_anywhere(
        turn in 0.0f64..6.3, x in -8.0f64..5.0, y in -8.0f64..5.0, z in -3.0f64..0.5, h in 0.5f64..4.0,
    ) {
        let f = frame(1.0, 2.0, turn, false);
        let ground = block(&f, (-6.0, 6.0), (-6.0, 6.0), (-2.0, 0.0));
        let house = block(&f, (x, x + 3.0), (y, y + 3.0), (z, z + h));
        let shared = |a: f64, b: f64, lo: f64, hi: f64| b.min(hi) - a.max(lo);
        let sides = [shared(x, x + 3.0, -6.0, 6.0), shared(y, y + 3.0, -6.0, 6.0), shared(z, z + h, -2.0, 0.0)];
        // Clear of the sizes at which the kernel gives a sliver to its neighbour.
        prop_assume!(sides.iter().all(|s| s.abs() > 0.002));
        let claims = yielding(&[rock(1, &ground), building(2, &house)]);
        if sides.iter().all(|s| *s > 0.0) {
            let (left, taken) = apply(&ground, 1, &claims);
            within(taken[0], sides.iter().product(), 1e-3);
            apart(&left, &house);
        } else {
            prop_assert_eq!(claims, vec![]);
        }
    }
}
