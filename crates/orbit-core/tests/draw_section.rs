//! Section cuts and poche (13.3) on the house of `draw_util`. Every area, count and length is worked out by hand from the
//! dimensions at the head of that file.

mod draw_util;

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::FRAC_PI_4;
use std::path::PathBuf;

use draw_util::*;
use orbit_base::draw::*;
use orbit_core::draw::section::{cut, draw as draw_cut, ground_line, hatch_named, Cut, Outline};
use orbit_core::draw::svg;
use orbit_core::draw::view::{draw, ElevationSite, ViewDef, ViewKind};
use orbit_core::kernel::Solid;
use orbit_core::num::{Frame, RES, TOL, T_IN, V2, V3};
use orbit_core::value::Selector;
use orbit_core::{InstId, MaterialId};
use proptest::prelude::*;

fn cut_of(f: &Fixture, def: &ViewDef) -> Cut {
    cut(&f.model(), &f.resolve(def), &BTreeSet::new()).expect("it is cut")
}

/// The poched area by body and material.
fn areas(c: &Cut) -> BTreeMap<(InstId, MaterialId), f64> {
    let mut out = BTreeMap::new();
    for p in &c.poche {
        *out.entry((p.body, p.material)).or_default() += p.area();
    }
    out
}

/// The number of regions of each body, with the number of holes in them.
fn counts(c: &Cut) -> BTreeMap<InstId, (usize, usize)> {
    let mut out: BTreeMap<InstId, (usize, usize)> = BTreeMap::new();
    for p in &c.poche {
        let n = out.entry(p.body).or_default();
        n.0 += 1;
        n.1 += p.holes.len();
    }
    out
}

#[track_caller]
fn assert_areas(c: &Cut, expected: &[(InstId, f64)], what: &str) {
    let got = areas(c);
    assert_eq!(
        got.keys().map(|k| k.0).collect::<Vec<_>>(),
        expected.iter().map(|e| e.0).collect::<Vec<_>>(),
        "{what}: the bodies that are cut"
    );
    for (((_, _), area), (id, e)) in got.iter().zip(expected) {
        close(*area, *e, &format!("{what}: {id:?}"));
    }
}

fn lines_of(c: &Cut, m: MaterialId) -> Vec<&Outline> {
    c.outlines.iter().filter(|o| o.material == m).collect()
}

/// The part of a drawing that lies on a line from `a` to `b`, as the length of the outlines along it.
fn drawn_along(lines: &[Outline], a: V2, b: V2) -> f64 {
    let along = (b - a) / (b - a).length();
    let place = |p: V2| (along.dot(p - a), along.cross(p - a).abs());
    let mut sum = 0.0;
    for l in lines {
        let n = l.pts.len();
        for i in 0..if l.closed { n } else { n - 1 } {
            let ((t, d), (u, e)) = (place(l.pts[i]), place(l.pts[(i + 1) % n]));
            if d < 1e-4 && e < 1e-4 {
                let (lo, hi) = (t.min(u).max(0.0), t.max(u).min((b - a).length()));
                sum += (hi - lo).max(0.0);
            }
        }
    }
    sum
}

const FRAMES: [f64; 4] = [0.0, 30.0, 90.0, 201.7];

#[test]
fn a_plan_at_1_2_m_is_the_walls_less_their_openings() {
    for turn in FRAMES {
        let h = house(turned(turn));
        let c = cut_of(&h, &h.plan_at(1.2));
        // 8 x 5 less 7.4 x 4.4 inside, less the door and the window; the partition less its door. The stair is 0.72 high
        // and the floor, the ground and the roof are clear of the cut.
        let shell = 8.0 * 5.0 - 7.4 * 4.4 - 0.9 * 0.3 - 1.8 * 0.3;
        let partition = 0.1 * (4.4 - 0.8);
        assert_areas(&c, &[(SHELL, shell), (PARTITION, partition)], "1.2 m");
        // The door and the window cut the shell in two, and the door the partition.
        let expected = [(SHELL, (2, 0)), (PARTITION, (2, 0))];
        assert_eq!(counts(&c), expected.into_iter().collect(), "{turn}");
        // Both halves of the partition stand against the eastern part of the shell, so there are two outlines and not four.
        let brick = lines_of(&c, BRICK);
        assert_eq!(brick.len(), 2, "{turn}");
        assert!(brick.iter().all(|o| o.closed && o.src == SHELL));
        assert_eq!(c.outlines.len(), 2);
        // West: an L with a return each side: 8 corners. East: the same with two stubs on it, two more corners at each foot
        // and two at each end.
        let mut corners: Vec<usize> = brick.iter().map(|o| o.pts.len()).collect();
        corners.sort_unstable();
        assert_eq!(corners, [8, 16], "{turn}");
        let inside: f64 = brick.iter().map(|o| ring_area(&o.pts)).sum();
        close(inside, shell + partition, "the outlines enclose the poche");
    }
}

#[test]
fn connected_walls_of_one_material_have_one_outline_with_the_rooms_as_holes() {
    for turn in FRAMES {
        let h = house(turned(turn));
        // Over the heads of the openings.
        let c = cut_of(&h, &h.plan_at(2.4));
        let shell = 8.0 * 5.0 - 7.4 * 4.4;
        assert_areas(&c, &[(SHELL, shell), (PARTITION, 0.44)], "2.4 m");
        assert_eq!(
            counts(&c),
            [(SHELL, (1, 1)), (PARTITION, (1, 0))].into_iter().collect()
        );
        let brick = lines_of(&c, BRICK);
        assert!(brick.iter().all(|o| o.closed && o.pts.len() == 4));
        let mut rings: Vec<f64> = brick.iter().map(|o| ring_area(&o.pts)).collect();
        rings.sort_by(f64::total_cmp);
        assert_eq!(rings.len(), 3, "{turn}");
        close(rings[0], -4.7 * 4.4, "the west room");
        close(rings[1], -2.6 * 4.4, "the east room");
        close(rings[2], 40.0, "the outside");
    }
}

#[test]
fn a_section_through_the_roof_and_the_floor() {
    for turn in FRAMES {
        let h = house(turned(turn));
        // Looking west along the line x = 2.5, through the window and beside the door.
        let c = cut_of(&h, &h.section((2.5, 0.0), (2.5, 5.0), (-1.0, 0.0)));
        // The extent is the house and 2 m: 9 wide, from -2.25 up to 6.2. The ground, -1.5 to -0.1, is cut to it.
        let ground = 9.0 * 1.4 - 5.0 * 0.15;
        let walls = 0.3 * 2.7 + 0.3 * (2.7 - 1.2);
        assert_areas(
            &c,
            &[
                (SHELL, walls),
                (FLOOR, 5.0 * 0.25),
                (ROOF, 5.0 * 1.5 / 2.0),
                (GROUND, ground),
            ],
            "the cross section",
        );
        // The south wall, and the north wall below and above the window.
        assert_eq!(counts(&c)[&SHELL], (3, 0));
        // All three sides of the roof are drawn, each once: where it lies on the walls the line is the walls'.
        let (south, north, ridge) = (V2::new(0.0, 2.7), V2::new(5.0, 2.7), V2::new(2.5, 4.2));
        for (a, b) in [(south, north), (north, ridge), (ridge, south)] {
            close(
                drawn_along(&c.outlines, a, b),
                (b - a).length(),
                "a side of the roof",
            );
        }

        // Along the house at y = 1, looking north: both end walls, the partition south of its door, the first step's front
        // edge exactly, and the roof 0.6 high there.
        let c = cut_of(&h, &h.section((0.0, 0.9), (8.0, 0.9), (0.0, 1.0)));
        assert_areas(
            &c,
            &[
                (SHELL, 2.0 * 0.3 * 2.7),
                (PARTITION, 0.1 * 2.7),
                (FLOOR, 2.0),
                (ROOF, 8.0 * 0.9 * 1.5 / 2.5),
                (GROUND, 12.0 * 1.4 - 8.0 * 0.15),
            ],
            "the long section",
        );
    }
}

#[test]
fn a_stepped_body_is_one_region_with_its_steps() {
    for turn in FRAMES {
        let h = house(turned(turn));
        let c = cut_of(&h, &h.section((6.5, 5.0), (6.5, 0.0), (-1.0, 0.0)));
        let area = 0.27 * 0.18 * (1.0 + 2.0 + 3.0 + 4.0);
        close(areas(&c)[&(STAIR, TIMBER)], area, "the stair");
        assert_eq!(counts(&c)[&STAIR], (1, 0));
        // Two corners a step, and the two ends of the base.
        let stair = c.poche.iter().find(|p| p.body == STAIR).unwrap();
        assert_eq!(stair.outer.len(), 10, "{turn}");
        // It stands on the floor: the line between timber and concrete is there, once.
        let (y0, y1) = (1.0, 1.0 + 4.0 * 0.27);
        // Looking west, north is on the right, and x is measured from the south end, the left one.
        let base = drawn_along(&c.outlines, V2::new(y0, 0.0), V2::new(y1, 0.0));
        close(base, y1 - y0, "one line under the stair");
    }
}

#[test]
fn a_cut_along_a_face_takes_what_rises_toward_the_viewer() {
    for turn in [0.0, 30.0] {
        let h = house(turned(turn));
        // Exactly at the floor's top: what stands on the floor, and not the floor.
        let c = cut_of(&h, &h.plan_at(0.0));
        let shell = 7.44 - 0.9 * 0.3;
        let on_floor = [(SHELL, shell), (PARTITION, 0.36), (STAIR, 0.9 * 4.0 * 0.27)];
        assert_areas(&c, &on_floor, "at the floor's top");
        // At the walls' top: the roof that stands on them, and no wall.
        let c = cut_of(&h, &h.plan_at(2.7));
        assert_areas(&c, &[(ROOF, 40.0)], "at the walls' top");

        // Along the south face. Looking north the viewer stands outside, and the walls only touch the plane from the far
        // side; looking south, the wall rises toward the viewer and its face is cut, once.
        let north = cut_of(&h, &h.section((0.0, 0.0), (8.0, 0.0), (0.0, 1.0)));
        assert!(north.poche.iter().all(|p| p.site), "{turn}");
        close(
            areas(&north)[&(GROUND, EARTH)],
            12.0 * 1.4,
            "the ground in front of the house, clear of the floor",
        );
        let south = cut_of(&h, &h.section((0.0, 0.0), (8.0, 0.0), (0.0, -1.0)));
        let got = areas(&south);
        close(
            got[&(SHELL, BRICK)],
            8.0 * 2.7 - 0.9 * 2.1,
            "the south wall",
        );
        close(got[&(FLOOR, CONCRETE)], 2.0, "the floor's edge");
        // The roof meets the plane in its eave alone.
        assert!(!got.contains_key(&(ROOF, SLATE)));
    }
}

#[test]
fn the_tolerance_of_a_cut() {
    // A floor's top within `T_ON`, three lattice steps, of the plane is on it (5.3). For a whole face that is level with the
    // plane `Skin::cut` goes on to say so up to `T_VTX`, as far as welding may have moved its corners; whichever it says, a
    // plane there cuts either the floor or what stands on it, and never both or neither.
    let h = house(turned(0.0));
    for (steps, floor_is_cut) in [
        (-17.0, true),
        (-16.0, false),
        (-4.0, false),
        (-3.0, false),
        (0.0, false),
        (3.0, false),
        (17.0, false),
    ] {
        let c = cut_of(&h, &h.plan_at(steps * RES));
        assert_eq!(
            counts(&c).contains_key(&FLOOR),
            floor_is_cut,
            "{steps} steps"
        );
        assert_eq!(
            counts(&c).contains_key(&SHELL),
            !floor_is_cut,
            "{steps} steps"
        );
    }
}

#[test]
fn two_walls_back_to_back_are_never_both_cut_by_their_common_face() {
    for turn in FRAMES {
        let mut f = Fixture::empty(turned(turn));
        let at = f.frame;
        let south = block(&at, [0.0, 0.0, 0.0], [3.0, 0.2, 2.0]);
        let north = block(&at, [0.0, 0.2, 0.0], [3.0, 0.5, 2.0]);
        f.add(SHELL, "wall", "wall", vec![(south, BRICK)]);
        f.add(PARTITION, "wall", "wall", vec![(north, BRICK)]);
        for (facing, cut) in [(1.0, SHELL), (-1.0, PARTITION)] {
            let c = cut_of(&f, &f.section((0.0, 0.2), (3.0, 0.2), (0.0, facing)));
            assert_areas(&c, &[(cut, 6.0)], "along the joint");
            // And a few lattice steps to either side: one of the two, whole, and never both or neither.
            for steps in [-40.0, -10.0, -5.0, -2.0, 2.0, 5.0, 10.0, 40.0] {
                let y = 0.2 + steps * RES;
                let c = cut_of(&f, &f.section((0.0, y), (3.0, y), (0.0, facing)));
                assert_eq!((c.poche.len(), c.outlines.len()), (1, 1), "{turn} {steps}");
                close(c.poche[0].area(), 6.0, "beside the joint");
            }
        }
    }
}

/// Two bodies side by side along x and what is drawn of the 2 m between them.
fn side_by_side(
    a: MaterialId,
    b: MaterialId,
    site: [bool; 2],
    gap: f64,
    turn: f64,
) -> (usize, f64) {
    let mut f = Fixture::empty(turned(turn));
    let at = f.frame;
    let class = |s: bool| if s { "site" } else { "object" };
    let left = block(&at, [0.0, 0.0, 0.0], [1.0, 2.0, 2.0]);
    let right = block(&at, [1.0 + gap, 0.0, 0.0], [3.0, 2.0, 2.0]);
    f.add(InstId(1), "solid", class(site[0]), vec![(left, a)]);
    f.add(InstId(2), "solid", class(site[1]), vec![(right, b)]);
    let c = cut_of(&f, &f.plan_at(1.0));
    let between = |x: f64| drawn_along(&c.outlines, f.plan(x, 0.0), f.plan(x, 2.0));
    let sum = if gap > 1e-3 {
        between(1.0) + between(1.0 + gap)
    } else {
        between(1.0 + gap / 2.0)
    };
    (c.outlines.len(), sum)
}

#[test]
fn a_joint_has_a_line_only_where_it_separates_something() {
    for turn in FRAMES {
        let same = [false, false];
        // One material: one outline and no line between.
        let (n, line) = side_by_side(BRICK, BRICK, same, 0.0, turn);
        assert_eq!(n, 1, "{turn}");
        close(line, 0.0, "brick against brick");
        // Within the tolerance of a contact it is still one.
        let (n, line) = side_by_side(BRICK, BRICK, same, 0.5 * TOL, turn);
        assert_eq!(n, 1, "{turn}");
        close(line, 0.0, "a contact with an allowance");
        // "Brick against concrete keeps its line": one, not two on top of one another.
        let (_, line) = side_by_side(BRICK, CONCRETE, same, 0.0, turn);
        close(line, 2.0, "brick against concrete");
        // A gap is a gap: both faces are drawn.
        let (n, line) = side_by_side(BRICK, BRICK, same, 0.01, turn);
        assert_eq!(n, 2, "{turn}");
        close(line, 4.0, "a gap of 10 mm");
        // "Site bodies never merge with building bodies."
        for site in [[true, false], [false, true], [true, true]] {
            let (_, line) = side_by_side(EARTH, EARTH, site, 0.0, turn);
            close(line, 2.0, "rubble against a rubble cliff");
        }
    }
}

#[test]
fn a_partition_butted_to_the_shell_and_mitred_walls_and_a_parapet_have_no_joint() {
    for turn in FRAMES {
        // Two walls mitred at a corner: the joint runs at 45 degrees.
        let mut f = Fixture::empty(turned(turn));
        let at = f.frame;
        let prism =
            |pts: &[(f64, f64)]| Solid::prism_in(&at, &path(pts), 0.0, 2.0, None).expect("a wall");
        let south = prism(&[(0.0, 0.0), (3.0, 0.0), (2.8, 0.2), (0.0, 0.2)]);
        let east = prism(&[(3.0, 0.0), (3.0, 4.0), (2.8, 4.0), (2.8, 0.2)]);
        // And a third that butts against the middle of the first.
        let butt = prism(&[(1.0, 0.2), (1.2, 0.2), (1.2, 1.0), (1.0, 1.0)]);
        for (i, wall) in [south, east, butt].into_iter().enumerate() {
            f.add(InstId(i as u128 + 1), "wall", "wall", vec![(wall, BRICK)]);
        }
        let c = cut_of(&f, &f.plan_at(1.0));
        assert_eq!((c.poche.len(), c.outlines.len()), (3, 1), "{turn}");
        // An L with a stub: six corners and four.
        assert_eq!(c.outlines[0].pts.len(), 10, "{turn}");
        close(
            length(&c.outlines[0].pts, true),
            2.0 * 7.0 + 2.0 * 0.8,
            "round it",
        );

        // A slab under its parapet, in section.
        let mut f = Fixture::empty(turned(turn));
        let slab = block(&at, [0.0, 0.0, 0.0], [4.0, 2.0, 0.3]);
        let parapet = block(&at, [0.0, 0.0, 0.3], [0.15, 2.0, 1.2]);
        f.add(InstId(1), "floor", "floor", vec![(slab, CONCRETE)]);
        f.add(InstId(2), "parapet", "wall", vec![(parapet, CONCRETE)]);
        let c = cut_of(&f, &f.section((0.0, 1.0), (4.0, 1.0), (0.0, 1.0)));
        assert_eq!((c.poche.len(), c.outlines.len()), (2, 1), "{turn}");
        assert_eq!(c.outlines[0].pts.len(), 6, "an L");
    }
}

#[test]
fn a_body_of_two_materials_is_cut_by_material() {
    for turn in FRAMES {
        let mut f = Fixture::empty(turned(turn));
        let at = f.frame;
        let brick = block(&at, [0.0, 0.0, 0.0], [2.0, 1.0, 2.0]);
        let stone = block(&at, [2.0, 0.0, 0.0], [2.5, 1.0, 2.0]);
        f.add(
            SHELL,
            "wall",
            "wall",
            vec![(brick, BRICK), (stone, CONCRETE)],
        );
        let c = cut_of(&f, &f.plan_at(1.0));
        let got = areas(&c);
        assert_eq!(got.len(), 2);
        close(got[&(SHELL, BRICK)], 2.0, "brick");
        close(got[&(SHELL, CONCRETE)], 0.5, "concrete");
        let joint = drawn_along(&c.outlines, f.plan(2.0, 0.0), f.plan(2.0, 1.0));
        close(joint, 1.0, "the line between them, once");
    }
}

#[test]
fn glass_is_one_line_down_the_pane() {
    for turn in FRAMES {
        let mut f = Fixture::empty(turned(turn));
        let at = f.frame;
        let pane = block(&at, [0.1, 0.09, 0.0], [1.9, 0.11, 2.0]);
        let post = block(&at, [0.0, 0.0, 0.0], [0.1, 0.2, 2.0]);
        f.add(InstId(1), "glazing", "glazing", vec![(pane, GLASS)]);
        f.add(InstId(2), "column", "column", vec![(post, TIMBER)]);
        let c = cut_of(&f, &f.plan_at(1.0));
        // It is poched all the same, for the proof.
        close(areas(&c)[&(InstId(1), GLASS)], 1.8 * 0.02, "glass");
        let glass = lines_of(&c, GLASS);
        assert_eq!((glass.len(), glass[0].closed), (1, false), "{turn}");
        close(length(&glass[0].pts, false), 1.8, "the pane");
        let middle = drawn_along(&c.outlines, f.plan(0.1, 0.1), f.plan(1.9, 0.1));
        close(middle, 1.8, "down the middle");
        // The post keeps its whole outline.
        assert_eq!(lines_of(&c, TIMBER)[0].pts.len(), 4);
        assert!(lines_of(&c, TIMBER)[0].closed);
    }
}

#[test]
fn a_symbol_is_not_cut_and_nor_is_what_show_or_hidden_leaves_out() {
    let mut h = house(turned(0.0));
    let def = h.plan_at(1.2);
    let view = h.resolve(&def);
    let symbols = BTreeSet::from([PARTITION]);
    let c = cut(&h.model(), &view, &symbols).unwrap();
    assert_eq!(counts(&c).into_keys().collect::<Vec<_>>(), [SHELL]);

    let brick_less = ViewDef {
        show: Selector::Not(Selector::Block(SHELL).into()),
        ..def.clone()
    };
    let d = draw(&h.model(), &brick_less, &metric()).unwrap();
    assert_eq!(d.omitted, [SHELL]);
    assert!(d
        .prims
        .iter()
        .all(|p| !matches!(p, Prim2::Region { src, .. } if *src == SHELL)));
    h.insts.get_mut(&PARTITION).unwrap().hidden = true;
    let d = draw(&h.model(), &def, &metric()).unwrap();
    assert_eq!(d.omitted, [PARTITION]);
}

#[test]
fn one_member_of_a_body_can_be_left_out() {
    // A body of two members, of which the view shows one: the cut is closed where the other one was.
    let mut f = Fixture::empty(turned(30.0));
    let at = f.frame;
    let a = block(&at, [0.0, 0.0, 0.0], [2.0, 1.0, 2.0]);
    let b = block(&at, [2.0, 0.0, 0.0], [3.0, 1.0, 2.0]);
    f.add(InstId(1), "roof", "roof", vec![(a, SLATE), (b, SLATE)]);
    let body = &mut f.bodies[0];
    body.members.push(InstId(2));
    for c in body.cells.iter_mut().filter(|c| c.tag.part == 1) {
        c.tag.inst = InstId(2);
    }
    f.insts.insert(InstId(2), inst("roof", "roof"));
    let whole = f.plan_at(1.0);
    let c = cut_of(&f, &whole);
    assert_eq!((c.poche.len(), c.outlines.len()), (1, 1));
    close(c.poche[0].area(), 3.0, "both");
    let part = ViewDef {
        show: Selector::Block(InstId(1)),
        ..whole
    };
    let c = cut_of(&f, &part);
    close(c.poche[0].area(), 2.0, "one");
    close(length(&c.outlines[0].pts, true), 6.0, "all round it");
}

#[test]
fn the_ground_runs_on_to_the_extent_and_has_no_line_there() {
    for turn in FRAMES {
        let h = house(turned(turn));
        let c = cut_of(&h, &h.section((2.5, 0.0), (2.5, 5.0), (-1.0, 0.0)));
        let earth: Vec<Outline> = lines_of(&c, EARTH).into_iter().cloned().collect();
        assert!(earth.iter().all(|o| !o.closed), "{turn}");
        // At the two ends of the extent, y = -2 and y = 7 of the house, there is no line.
        for x in [-2.0, 7.0] {
            let end = drawn_along(&earth, V2::new(x, -2.0), V2::new(x, 0.0));
            close(end, 0.0, "the end of the extent");
        }
        // The ground beside the house, 2 m each side.
        for (from, to) in [(-2.0, 0.0), (5.0, 7.0)] {
            let top = drawn_along(&earth, V2::new(from, -0.1), V2::new(to, -0.1));
            close(top, 2.0, "the ground line");
        }
        // Where the floor lies in the ground the line is there, and it is the floor's.
        let under = (V2::new(0.0, -0.25), V2::new(5.0, -0.25));
        close(drawn_along(&earth, under.0, under.1), 0.0, "earth");
        close(drawn_along(&c.outlines, under.0, under.1), 5.0, "concrete");
    }
}

#[test]
fn the_ground_line_of_an_elevation() {
    for turn in FRAMES {
        let h = house(turned(turn));
        let model = h.model();
        let view = h.resolve(&h.elevation((0.0, 1.0), ElevationSite::Profile));
        // The south wall is in the plane; the ground in front of it is whole there.
        let line = ground_line(&model, &view).unwrap();
        assert_eq!((line.len(), line[0].closed), (1, false), "{turn}");
        close(
            length(&line[0].pts, false),
            12.0,
            "8 m of house and 2 m each side",
        );
        assert!(line[0].pts.iter().all(|p| (p.y + 0.1).abs() < 1e-5));
        let prims = draw_cut(&model, &view, &BTreeSet::new()).unwrap();
        assert!(
            matches!(prims.as_slice(), [Prim2::Polyline { pen: Pen::Cut, .. }]),
            "the Cut pen and no poche: {prims:?}"
        );
        for site in [ElevationSite::Full, ElevationSite::None] {
            let view = h.resolve(&h.elevation((0.0, 1.0), site));
            assert_eq!(ground_line(&model, &view), Ok(vec![]));
        }
    }
}

#[test]
fn the_bed_of_a_stream_is_the_ground_line_under_the_water() {
    let mut h = house(turned(0.0));
    // A stream 3 m wide and 0.4 m deep through the ground in front of the house, from its south face on.
    let stream = block(&h.frame, [2.0, -11.0, -0.5], [5.0, -0.0, -0.1]);
    let ground = h.bodies.pop().unwrap();
    h.cell_materials.pop();
    let (ground, _) = Solid {
        cells: ground.cells,
    }
    .subtract(&stream);
    h.add(GROUND, "terrain", "site", vec![(ground, EARTH)]);
    let water = InstId(7);
    h.add(water, "water", "site", vec![(stream, GLASS)]);
    let mut model = h.model();
    model
        .materials
        .insert(GLASS, material("water", "water", true));
    let view = h.resolve(&h.elevation((0.0, 1.0), ElevationSite::Profile));
    let line = ground_line(&model, &view).unwrap();
    // The bed and the banks, and the ground beside them; and the surface of the water.
    close(
        drawn_along(&line, V2::new(2.0, -0.5), V2::new(5.0, -0.5)),
        3.0,
        "the bed",
    );
    close(
        drawn_along(&line, V2::new(2.0, -0.5), V2::new(2.0, -0.1)),
        0.4,
        "a bank, once",
    );
    let total: f64 = line.iter().map(|l| length(&l.pts, l.closed)).sum();
    close(total, 12.0 + 2.0 * 0.4 + 3.0, "all of it");
}

/// The site's "section by the plane is the ground line" (13.2): all of it but the bottom, where the model ends. Each site
/// stands on x from 0 to 10 of the elevation, with a post of the building in front of it to say where the plane is; the
/// lengths of the lines are counted off its section.
#[test]
fn the_ground_line_leaves_out_the_bottom_of_the_site_and_no_more() {
    let at = Frame::WORLD;
    let slab = |x0: f64, x1: f64, z0: f64, z1: f64| block(&at, [x0, 0.0, z0], [x1, 8.0, z1]);
    // A section in x and z, carried back over y.
    let upright = Frame {
        origin: V3::new(0.0, 8.0, 0.0),
        x: V3::X,
        y: V3::Z,
        z: -V3::Y,
    };
    let profile =
        |pts: &[(f64, f64)]| Solid::prism_in(&upright, &path(pts), 0.0, 8.0, None).expect("a site");
    let ground = || slab(0.0, 10.0, -1.0, 0.0);
    let slope = |rise: f64| (100.0 + rise * rise).sqrt();
    type Stretch = ((f64, f64), (f64, f64));
    let rows: Vec<(&str, Vec<Solid>, f64, Vec<Stretch>, Vec<Stretch>)> = vec![
        (
            "level ground: its surface and its two ends",
            vec![ground()],
            12.0,
            vec![((0.0, 0.0), (10.0, 0.0))],
            vec![((0.0, -1.0), (10.0, -1.0))],
        ),
        (
            "a rock on it with a ledge 3 m out: the line goes round the ledge",
            // The two lines where the bodies touch are drawn once each.
            vec![ground(), slab(0.0, 2.0, 0.0, 2.0), slab(2.0, 5.0, 1.5, 2.0)],
            12.0 + (2.0 + 2.0 + 2.0) + (3.0 + 0.5 + 3.0),
            vec![((2.0, 1.5), (5.0, 1.5)), ((5.0, 1.5), (5.0, 2.0))],
            vec![((0.0, -1.0), (10.0, -1.0))],
        ),
        (
            "the ledge runs on 2 m beyond the ground: there the model ends under it",
            vec![
                ground(),
                slab(8.0, 10.0, 0.0, 2.0),
                slab(10.0, 12.0, 1.5, 2.0),
            ],
            12.0 + (2.0 + 2.0 + 2.0) + (2.0 + 0.5),
            vec![((10.0, 2.0), (12.0, 2.0))],
            vec![((10.0, 1.5), (12.0, 1.5))],
        ),
        (
            "a ledge half over the ground: half of its underside",
            vec![slab(0.0, 4.0, -1.0, 0.0), slab(3.0, 5.0, 1.0, 2.0)],
            (4.0 + 1.0 + 1.0) + (2.0 + 1.0 + 1.0) + 1.0,
            vec![((3.0, 1.0), (4.0, 1.0))],
            vec![((4.0, 1.0), (5.0, 1.0)), ((0.0, -1.0), (4.0, -1.0))],
        ),
        (
            "a culvert through it: all round",
            vec![ground().subtract(&slab(4.0, 6.0, -0.8, -0.3)).0],
            12.0 + 5.0,
            vec![((4.0, -0.3), (6.0, -0.3)), ((4.0, -0.8), (6.0, -0.8))],
            vec![((0.0, -1.0), (10.0, -1.0))],
        ),
        (
            "an undercut bank in one body, its face leaning out over the stream",
            vec![profile(&[
                (0.0, -3.0),
                (10.0, -3.0),
                (10.0, -2.0),
                (3.0, -2.0),
                (5.0, 0.0),
                (0.0, 0.0),
            ])],
            1.0 + 7.0 + 8.0f64.sqrt() + 5.0 + 3.0,
            vec![((3.0, -2.0), (5.0, 0.0))],
            vec![((0.0, -3.0), (10.0, -3.0))],
        ),
        (
            "a hillside of even depth, steeper than one in one: its bottom is as steep",
            vec![profile(&[
                (0.0, -1.0),
                (10.0, -21.0),
                (10.0, -20.0),
                (0.0, 0.0),
            ])],
            slope(20.0) + 2.0,
            vec![((0.0, 0.0), (10.0, -20.0))],
            vec![((0.0, -1.0), (10.0, -21.0))],
        ),
    ];
    for (what, site, total, drawn, left_out) in rows {
        let mut f = Fixture::empty(at);
        let post = block(&at, [6.0, 3.0, 5.0], [7.0, 4.0, 6.0]);
        f.add(InstId(1), "solid", "object", vec![(post, BRICK)]);
        for (i, solid) in site.into_iter().enumerate() {
            f.add(
                InstId(10 + i as u128),
                "terrain",
                "site",
                vec![(solid, EARTH)],
            );
        }
        let view = f.resolve(&unbounded(f.elevation((0.0, 1.0), ElevationSite::Profile)));
        let line = ground_line(&f.model(), &view).unwrap();
        let point = |(x, y): (f64, f64)| V2::new(x, y);
        for (a, b) in drawn {
            let (a, b) = (point(a), point(b));
            close(drawn_along(&line, a, b), (b - a).length(), what);
        }
        for (a, b) in left_out {
            close(drawn_along(&line, point(a), point(b)), 0.0, what);
        }
        let all: f64 = line.iter().map(|l| length(&l.pts, l.closed)).sum();
        close(all, total, what);
    }
}

#[test]
fn a_view_without_a_cut_has_no_poche() {
    let h = house(turned(0.0));
    for kind in [ViewKind::RoofPlan, ViewKind::SitePlan] {
        let d = draw(&h.model(), &ViewDef::new(VIEW, "v", kind), &metric()).unwrap();
        // What it shows is seen and not cut.
        let is_cut = |p: &Prim2| match p {
            Prim2::Region { .. } => true,
            Prim2::Line { pen, .. } | Prim2::Polyline { pen, .. } => *pen == Pen::Cut,
            _ => false,
        };
        assert!(!d.prims.iter().any(is_cut) && d.projection.cut.is_none());
    }
}

#[test]
fn every_hatch_of_the_table() {
    let cases = [
        ("none", Hatch::None),
        ("concrete", Hatch::Dots),
        ("brick", lines_hatch(FRAC_PI_4, 1.5)),
        ("timber", lines_hatch(FRAC_PI_4, 1.5)),
        ("stone", Hatch::Cross { gap_mm: 2.0 }),
        ("rubble", Hatch::Cross { gap_mm: 2.0 }),
        ("earth", lines_hatch(FRAC_PI_4, 3.0)),
        ("steel", Hatch::Solid),
        ("insulation", lines_hatch(0.0, 1.0)),
        ("water", Hatch::Dashes { gap_mm: 2.0 }),
    ];
    for (word, hatch) in cases {
        assert_eq!(hatch_named(word), Some(hatch), "{word}");
    }
    assert_eq!(hatch_named("marble"), None);
}

#[test]
fn a_region_carries_its_material_and_its_hatch() {
    let h = house(turned(0.0));
    let d = draw(
        &h.model(),
        &h.section((2.5, 0.0), (2.5, 5.0), (-1.0, 0.0)),
        &metric(),
    )
    .unwrap();
    let mut seen: BTreeMap<InstId, (String, Hatch)> = BTreeMap::new();
    for p in &d.prims {
        match p {
            Prim2::Region {
                hatch, src, poche, ..
            } => {
                let name = poche.clone().expect("poche").to_string();
                seen.insert(*src, (name, *hatch));
            }
            Prim2::Polyline { pen, .. } => assert_eq!(*pen, Pen::Cut),
            // What is beyond the cut.
            Prim2::Line { pen, .. } => assert_ne!(*pen, Pen::Cut),
            other => panic!("{other:?}"),
        }
    }
    let expected = [
        (SHELL, ("brick", "brick")),
        (FLOOR, ("concrete", "concrete")),
        (ROOF, ("slate", "none")),
        (GROUND, ("earth", "earth")),
    ];
    assert_eq!(seen.len(), expected.len());
    for (id, (name, hatch)) in expected {
        assert_eq!(seen[&id], (name.to_owned(), hatch_named(hatch).unwrap()));
    }
    // Regions first, so that no fill covers a line.
    let first_line = d
        .prims
        .iter()
        .position(|p| matches!(p, Prim2::Polyline { .. } | Prim2::Line { .. }));
    let last_region = d
        .prims
        .iter()
        .rposition(|p| matches!(p, Prim2::Region { .. }));
    assert!(last_region < first_line);
}

/// The views of the metamorphic tests.
fn views(h: &Fixture) -> Vec<ViewDef> {
    vec![
        h.plan_at(0.0),
        h.plan_at(0.3),
        h.plan_at(1.2),
        h.plan_at(2.4),
        h.plan_at(3.0),
        h.section((2.5, 0.0), (2.5, 5.0), (-1.0, 0.0)),
        h.section((8.0, 1.1), (0.0, 1.1), (0.0, 1.0)),
        h.section((0.0, 0.0), (8.0, 5.0), (0.0, 1.0)),
        h.elevation((0.0, 1.0), ElevationSite::Profile),
    ]
}

/// Whether two outlines have the same corners in the same order, wherever they start.
fn same_line(a: &[V2], b: &[V2]) -> bool {
    a.len() == b.len()
        && (0..a.len()).any(|k| (0..a.len()).all(|i| (a[i] - b[(i + k) % b.len()]).length() < T_IN))
}

#[test]
fn a_model_with_every_cell_split_in_two_gives_the_same_drawing() {
    for turn in FRAMES {
        let h = house(turned(turn));
        let split = h.split();
        for def in views(&h) {
            let [a, b] = [&h, &split].map(|f| draw(&f.model(), &def, &metric()).unwrap());
            assert_eq!(a.prims.len(), b.prims.len(), "{turn}: {def:?}");
            for p in &a.prims {
                let twin = b.prims.iter().any(|q| match (p, q) {
                    (
                        Prim2::Region {
                            outer: o,
                            holes: h,
                            src: s,
                            ..
                        },
                        Prim2::Region {
                            outer: u,
                            holes: k,
                            src: t,
                            ..
                        },
                    ) => {
                        s == t
                            && same_line(o, u)
                            && h.len() == k.len()
                            && h.iter().all(|r| k.iter().any(|q| same_line(r, q)))
                    }
                    (
                        Prim2::Polyline {
                            pts: o,
                            closed: c,
                            src: s,
                            ..
                        },
                        Prim2::Polyline {
                            pts: u,
                            closed: d,
                            src: t,
                            ..
                        },
                    ) => s == t && c == d && same_line(o, u),
                    (
                        Prim2::Line {
                            a,
                            b,
                            pen: m,
                            src: s,
                        },
                        Prim2::Line {
                            a: c,
                            b: d,
                            pen: n,
                            src: t,
                        },
                    ) => (s, m) == (t, n) && (*a - *c).length() < TOL && (*b - *d).length() < TOL,
                    _ => false,
                });
                assert!(twin, "{turn}: {def:?}: {p:?}");
            }
        }
    }
}

/// What must not change when a model is turned: per body the regions and holes, their areas, and of each outline the
/// corners, whether it is closed and the length.
type Shape = (
    BTreeMap<InstId, (usize, usize)>,
    Vec<f64>,
    Vec<(usize, bool, f64)>,
);

fn shape(f: &Fixture, def: &ViewDef) -> Shape {
    let c = cut_of(f, def);
    let mut areas: Vec<f64> = c.poche.iter().map(|p| p.area()).collect();
    areas.sort_by(f64::total_cmp);
    let mut lines: Vec<(usize, bool, f64)> = c
        .outlines
        .iter()
        .map(|o| (o.pts.len(), o.closed, length(&o.pts, o.closed)))
        .collect();
    lines.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.0.cmp(&b.0)));
    (counts(&c), areas, lines)
}

#[track_caller]
fn assert_same_shape(a: &Fixture, x: &ViewDef, b: &Fixture, y: &ViewDef, what: &str) {
    let ((n, p, l), (m, q, k)) = (shape(a, x), shape(b, y));
    assert_eq!(n, m, "{what}: regions and holes");
    for (s, t) in p.iter().zip(&q) {
        close(*s, *t, what);
    }
    assert_eq!(l.len(), k.len(), "{what}: outlines");
    for ((i, c, s), (j, d, t)) in l.iter().zip(&k) {
        assert_eq!((i, c), (j, d), "{what}: corners");
        close(*s, *t, what);
    }
}

/// A plan's automatic extent is a rectangle square to the sheet, so a turned model has another one. What is compared must
/// not depend on it.
fn unbounded(def: ViewDef) -> ViewDef {
    let far = path(&[(-60.0, -60.0), (60.0, -60.0), (60.0, 60.0), (-60.0, 60.0)]);
    ViewDef {
        extent: Some(far),
        ..def
    }
}

#[test]
fn the_house_turned_30_degrees_gives_the_same_regions() {
    let straight = house(turned(0.0));
    let around = house(turned(30.0));
    for (x, y) in views(&straight).into_iter().zip(views(&around)) {
        let what = format!("{:?}", x.kind);
        let (x, y) = (unbounded(x), unbounded(y));
        assert_same_shape(&straight, &x, &around, &y, &what);
    }
    // A section's own extent turns with it.
    let along = |h: &Fixture| h.section((2.5, 0.0), (2.5, 5.0), (-1.0, 0.0));
    assert_same_shape(
        &straight,
        &along(&straight),
        &around,
        &along(&around),
        "its own extent",
    );
}

#[test]
fn a_drawing_does_not_depend_on_the_order_of_the_bodies() {
    let h = house(turned(30.0));
    let mut other = h.clone();
    other.bodies.reverse();
    other.cell_materials.reverse();
    for def in views(&h) {
        let [a, b] = [&h, &other].map(|f| draw(&f.model(), &def, &metric()).unwrap());
        assert_eq!(a, b);
    }
}

/// The rotated-model property of section 14, at any angle and for any cut.
fn turned_house_has_the_same_cut(turn: f64, z: f64, x: f64) {
    let straight = house(turned(0.0));
    let around = house(turned(turn));
    let defs = |h: &Fixture| [h.plan_at(z), h.section((x, 0.0), (x, 5.0), (1.0, 0.0))];
    for (a, b) in defs(&straight).into_iter().zip(defs(&around)) {
        let (a, b) = (unbounded(a), unbounded(b));
        assert_same_shape(&straight, &a, &around, &b, &format!("{turn} {z} {x}"));
    }
}

const WIDE: usize = 5;

/// Boxes on a grid, each a body of its own, of three materials or none. The poche of a material is its squares, and the
/// outlines are the sides of the grid between two squares that differ.
fn mosaic_is_outlined_where_its_materials_differ(grid: &[usize], turn: f64, side: f64) {
    let kinds = [BRICK, CONCRETE, SLATE];
    let mut f = Fixture::empty(turned(turn));
    let at = f.frame;
    for (i, k) in grid.iter().enumerate().filter(|(_, k)| **k > 0) {
        let (x, y) = ((i % WIDE) as f64 * side, (i / WIDE) as f64 * side);
        let cell = block(&at, [x, y, 0.0], [x + side, y + side, 2.0]);
        let id = InstId(i as u128 + 1);
        f.add(id, "solid", "object", vec![(cell, kinds[k - 1])]);
    }
    let c = cut_of(&f, &f.plan_at(1.0));
    for (k, m) in kinds.iter().enumerate() {
        let squares = grid.iter().filter(|g| **g == k + 1).count() as f64;
        let of = c.poche.iter().filter(|p| p.material == *m);
        close(
            of.map(|p| p.area()).sum(),
            squares * side * side,
            "the poche",
        );
    }
    let deep = (grid.len() / WIDE) as i32;
    let tile = |x: i32, y: i32| {
        let inside = (0..WIDE as i32).contains(&x) && (0..deep).contains(&y);
        if inside {
            grid[y as usize * WIDE + x as usize]
        } else {
            0
        }
    };
    let mut sides = 0;
    for x in -1..WIDE as i32 {
        for y in -1..deep {
            sides += usize::from(tile(x, y) != tile(x + 1, y));
            sides += usize::from(tile(x, y) != tile(x, y + 1));
        }
    }
    let drawn: f64 = c.outlines.iter().map(|o| length(&o.pts, o.closed)).sum();
    assert!(
        (drawn - sides as f64 * side).abs() < 1e-3,
        "{turn}: {drawn} and {sides} x {side}"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn a_turned_house_has_the_same_cut(turn in 0.0..360.0f64, z in 0.0..4.1f64, x in 0.01..7.9f64) {
        turned_house_has_the_same_cut(turn, z, x);
    }

    #[test]
    fn a_mosaic_is_outlined_where_its_materials_differ(
        grid in prop::collection::vec(0usize..4, 4 * WIDE),
        turn in 0.0..360.0f64,
        side in 0.05..1.5f64,
    ) {
        mosaic_is_outlined_where_its_materials_differ(&grid, turn, side);
    }

    /// A house cut by a frame: the poche inside a rectangle is the walls inside it.
    #[test]
    fn a_stated_extent_cuts_the_poche(x0 in -1.0..4.0f64, y0 in -1.0..2.0f64, w in 0.5..5.0f64, h in 0.5..4.0f64) {
        let house = house(turned(0.0));
        let (x1, y1) = (x0 + w, y0 + h);
        let def = ViewDef {
            extent: Some(path(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])),
            ..house.plan_at(2.4)
        };
        let c = cut_of(&house, &def);
        // The common part of the frame and a rectangle.
        let common = |a: f64, b: f64, c: f64, d: f64| {
            (x1.min(b) - x0.max(a)).max(0.0) * (y1.min(d) - y0.max(c)).max(0.0)
        };
        let shell = common(0.0, 8.0, 0.0, 5.0) - common(0.3, 7.7, 0.3, 4.7);
        let partition = common(5.0, 5.1, 0.3, 4.7);
        let got: f64 = c.poche.iter().map(|p| p.area()).sum();
        close(got, shell + partition, "inside the frame");
        for p in c.poche.iter().flat_map(|p| p.outer.iter()).chain(c.outlines.iter().flat_map(|o| &o.pts)) {
            prop_assert!(p.x > x0 - TOL && p.x < x1 + TOL && p.y > y0 - TOL && p.y < y1 + TOL);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(5000))]

    /// The two properties above, for longer: `cargo test -p orbit-core --test draw_section -- --ignored`.
    #[test]
    #[ignore]
    fn sweep(
        turn in 0.0..360.0f64,
        z in 0.0..4.1f64,
        x in 0.01..7.9f64,
        grid in prop::collection::vec(0usize..4, 4 * WIDE),
        side in 0.05..1.5f64,
    ) {
        turned_house_has_the_same_cut(turn, z, x);
        mosaic_is_outlined_where_its_materials_differ(&grid, turn, side);
    }
}

#[test]
fn an_extent_that_is_not_convex() {
    // An L round the south-west corner of the house: all of the west wall and the south wall up to x = 3.
    let h = house(turned(0.0));
    let frame = [
        (-1.0, -1.0),
        (3.0, -1.0),
        (3.0, 1.0),
        (1.0, 1.0),
        (1.0, 6.0),
        (-1.0, 6.0),
    ];
    let def = ViewDef {
        extent: Some(path(&frame)),
        ..h.plan_at(2.4)
    };
    let c = cut_of(&h, &def);
    let shell = 0.3 * 5.0 + 2.7 * 0.3 + 0.7 * 0.3;
    assert_areas(&c, &[(SHELL, shell)], "the corner");
    // The line does not show where the frame is divided: the outside and the inside of the walls, each in one.
    assert_eq!(c.outlines.len(), 2);
    let mut lines: Vec<f64> = c
        .outlines
        .iter()
        .map(|o| length(&o.pts, o.closed))
        .collect();
    lines.sort_by(f64::total_cmp);
    close(lines[0], 0.7 + 4.4 + 2.7, "inside");
    close(lines[1], 1.0 + 5.0 + 3.0, "outside");
}

// ---- Golden drawings ----

/// One view on an A3 sheet, as SVG.
fn sheet(drawing: Drawing) -> String {
    svg::write(&Sheet {
        name: "a101".into(),
        size: "A3".into(),
        size_mm: V2::new(420.0, 297.0),
        placed: vec![(drawing, V2::new(20.0, 40.0))],
        tables: Vec::new(),
        title: TitleBlock::default(),
        index: Vec::new(),
    })
}

/// After an intended change, `ORBIT_BLESS=1 cargo test -p orbit-core --test draw_section` rewrites the files; look at them.
fn golden(name: &str, out: &str) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden/drawings");
    let path = dir.join(format!("{name}.svg"));
    if std::env::var_os("ORBIT_BLESS").is_some() {
        std::fs::create_dir_all(&dir).expect("the golden directory can be made");
        std::fs::write(&path, out).expect("the golden directory can be written");
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert!(out == kept, "{name}.svg has changed");
}

#[test]
fn golden_cuts_of_the_house() {
    for (turn, suffix) in [(0.0, ""), (30.0, "_30")] {
        let h: Fixture = house(turned(turn));
        for (name, def) in [
            ("cut_plan", h.plan_at(1.2)),
            (
                "cut_section",
                h.section((2.5, 0.0), (2.5, 5.0), (-1.0, 0.0)),
            ),
            (
                "cut_section_stair",
                h.section((6.5, 0.0), (6.5, 5.0), (-1.0, 0.0)),
            ),
        ] {
            let mut d = draw(&h.model(), &def, &metric()).unwrap();
            // What is beyond the cut has golden files of its own.
            d.prims.retain(|p| !matches!(p, Prim2::Line { .. }));
            golden(&format!("{name}{suffix}"), &sheet(d));
        }
    }
}

#[test]
fn the_poche_of_a_body_is_the_section_of_its_cells() {
    // `Solid::section` cuts each cell by itself and never sees the skin, as the checker will (13.10).
    for turn in FRAMES {
        let h = house(turned(turn));
        for def in views(&h)
            .into_iter()
            .filter(|d| !matches!(d.kind, ViewKind::Elevation { .. }))
        {
            let def = unbounded(def);
            let c = cut_of(&h, &def);
            let plane = h.resolve(&def).projection.cut.unwrap();
            for body in &h.bodies {
                let cells = Solid {
                    cells: body.cells.clone(),
                };
                let got: f64 = c
                    .poche
                    .iter()
                    .filter(|p| p.body == body.id)
                    .map(|p| p.area())
                    .sum();
                close(
                    got,
                    cells.section(&plane).area(),
                    &format!("{turn} {:?}", body.id),
                );
            }
        }
    }
}
