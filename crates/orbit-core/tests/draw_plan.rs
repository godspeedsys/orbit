//! The conventions of plans (13.5): what is below, at and above the cut, the symbols and where they stand, openings in the
//! floor, and roof plans. Expected coordinates are worked out by hand from the dimensions given to the fixtures.

mod draw_util;

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;

use draw_util::*;
use orbit_base::draw::Pen::{self, Above, Cut, Fine, Hidden, Medium, Outline};
use orbit_base::draw::{Drawing, Hatch, Prim2, Symbol2, TextAnchor, TextPart};
use orbit_base::ids::RecordId;
use orbit_core::draw::source::{DrawLevel, FloorOpening};
use orbit_core::draw::symbol::{self, Door, DoorStyle, Side, Swing, Window};
use orbit_core::draw::view::{ViewDef, ViewKind};
use orbit_core::kernel::Solid;
use orbit_core::kinds::stair::flight::{layout, Form, StairLayout, Support};
use orbit_core::kinds::stair::solve::{solve, Profile, Shape, StairSpec, Turn};
use orbit_core::kinds::ViewCx;
use orbit_core::num::{Frame, V2, V3};
use orbit_core::rules::rule_registry;
use orbit_core::{InstId, KindRef};
use proptest::prelude::*;

const FRAMES: [f64; 4] = [0.0, 30.0, 90.0, 201.7];
const A: InstId = InstId(1);
const B: InstId = InstId(2);
const C: InstId = InstId(3);
const DOOR: InstId = InstId(7);
const WINDOW: InstId = InstId(8);

fn v(x: f64, y: f64) -> V2 {
    V2::new(x, y)
}

fn near(a: V2, b: V2) -> bool {
    (a - b).length() < 1e-4
}

/// The four sides of a rectangle of the frame, as they are in plan.
fn rect(f: &Fixture, pen: Pen, src: InstId, x: (f64, f64), y: (f64, f64)) -> Vec<Seg> {
    let c = [(x.0, y.0), (x.1, y.0), (x.1, y.1), (x.0, y.1)].map(|(x, y)| f.plan(x, y));
    (0..4).map(|i| (pen, src, c[i], c[(i + 1) % 4])).collect()
}

fn line(f: &Fixture, pen: Pen, src: InstId, a: (f64, f64), b: (f64, f64)) -> Seg {
    (pen, src, f.plan(a.0, a.1), f.plan(b.0, b.1))
}

fn roof_plan() -> ViewDef {
    ViewDef::new(VIEW, "roof_plan", ViewKind::RoofPlan)
}

fn loft(elev: f64) -> DrawLevel {
    DrawLevel {
        inst: LOFT,
        name: "loft".into(),
        elev,
        cut: 1.2,
        storey: true,
    }
}

fn cx(state: &str, detail: &str) -> ViewCx {
    ViewCx {
        kind: "plan".into(),
        scale: 0.02,
        detail: detail.into(),
        state: state.into(),
        level: Some(LEVEL),
        cut: Some(1.2),
    }
}

fn pens(prims: &[Prim2]) -> Vec<Pen> {
    let pen = |p: &Prim2| match p {
        Prim2::Line { pen, .. } | Prim2::Polyline { pen, .. } | Prim2::Arc { pen, .. } => {
            Some(*pen)
        }
        _ => None,
    };
    prims.iter().filter_map(pen).collect()
}

/// The closed rings of a pen, as corners.
fn rings(prims: &[Prim2], of: Pen) -> Vec<Vec<V2>> {
    let ring = |p: &Prim2| match p {
        Prim2::Polyline {
            pts,
            closed: true,
            pen,
            ..
        } if *pen == of => Some(pts.clone()),
        _ => None,
    };
    prims.iter().filter_map(ring).collect()
}

#[track_caller]
fn assert_box(ring: &[V2], x: (f64, f64), y: (f64, f64)) {
    assert_eq!(ring.len(), 4);
    for c in [v(x.0, y.0), v(x.1, y.0), v(x.1, y.1), v(x.0, y.1)] {
        assert!(ring.iter().any(|p| near(*p, c)), "no {c:?} in {ring:?}");
    }
}

fn texts(prims: &[Prim2]) -> Vec<(V2, String, f64)> {
    let text = |p: &Prim2| match p {
        Prim2::Text {
            at, parts, angle, ..
        } => {
            let [TextPart::Lit(s)] = parts.as_slice() else {
                panic!("the writer is given only formatted text: {parts:?}");
            };
            Some((*at, s.to_string(), *angle))
        }
        _ => None,
    };
    prims.iter().filter_map(text).collect()
}

// ---- Below, at and above the cut ----

/// A block on the ground and, over a cut at 1.2: a slab 5 x 4 at 2.5 to 2.7 with a well 1 x 1, a beam under it, and a
/// slab of the storey after the next.
fn overhead(turn: f64) -> Fixture {
    let mut f = Fixture::empty(turned(turn));
    let at = f.frame;
    f.levels.push(loft(2.7));
    let slab = block(&at, [0.0, 0.0, 2.5], [5.0, 4.0, 2.7]);
    let (slab, _) = slab.subtract(&block(&at, [1.0, 1.0, 2.4], [2.0, 2.0, 2.8]));
    f.add(A, "floor", "floor", vec![(slab, CONCRETE)]);
    let beam = block(&at, [3.0, 0.0, 2.2], [3.2, 4.0, 2.5]);
    f.add(B, "beam", "beam", vec![(beam, TIMBER)]);
    f.insts.get_mut(&B).unwrap().plan_above = true;
    let high = block(&at, [-1.0, -1.0, 5.4], [6.0, 5.0, 5.6]);
    f.add(C, "floor", "floor", vec![(high, CONCRETE)]);
    // Below the cut, and a shelf over it, of a kind that is not drawn there.
    let low = block(&at, [0.5, 3.0, 0.0], [1.5, 3.5, 0.9]);
    f.add(InstId(4), "solid", "object", vec![(low, TIMBER)]);
    let shelf = block(&at, [4.0, 1.0, 1.5], [4.5, 2.0, 1.6]);
    f.add(InstId(5), "solid", "object", vec![(shelf, TIMBER)]);
    f
}

#[test]
fn below_the_cut_is_seen_and_the_flagged_kinds_above_it_are_dashed() {
    for turn in FRAMES {
        let f = overhead(turn);
        let mut expected = rect(&f, Outline, InstId(4), (0.5, 1.5), (3.0, 3.5));
        expected.extend(rect(&f, Above, A, (1.0, 2.0), (1.0, 2.0)));
        // The beam is under the slab and seen from below, in front of it. So where its ends are flush with the edge of the
        // slab, the line there is the beam's.
        expected.extend(rect(&f, Above, B, (3.0, 3.2), (0.0, 4.0)));
        for x in [0.0, 5.0] {
            expected.push(line(&f, Above, A, (x, 0.0), (x, 4.0)));
        }
        for y in [0.0, 4.0] {
            expected.push(line(&f, Above, A, (0.0, y), (3.0, y)));
            expected.push(line(&f, Above, A, (3.2, y), (5.0, y)));
        }
        let d = drawing(&f, &unbounded(f.plan_at(1.2)));
        assert_segs(&segs(&d), &expected, &format!("{turn}"));
    }
}

#[test]
fn above_ends_at_the_next_storey_level() {
    let mut f = overhead(0.0);
    let over = |f: &Fixture| {
        let d = drawing(f, &unbounded(f.plan_at(1.2)));
        let above = segs(&d).into_iter().filter(|s| s.0 == Above);
        above
            .map(|s| s.1)
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(over(&f), [A, B].into());
    // Of the highest storey, the top of the model.
    f.levels.pop();
    assert_eq!(over(&f), [A, B, C].into());
    // A level that is no storey does not count.
    f.levels.push(DrawLevel {
        storey: false,
        ..loft(2.7)
    });
    assert_eq!(over(&f), [A, B, C].into());
    // Hidden things are nowhere.
    f.insts.get_mut(&C).unwrap().hidden = true;
    assert_eq!(over(&f), [A, B].into());
}

#[test]
fn a_part_of_a_flagged_kind_is_drawn_above_with_it() {
    let mut f = overhead(0.0);
    let parent = InstId(50);
    f.insts.insert(parent, inst("roof", "roof"));
    f.insts.get_mut(&InstId(5)).unwrap().parent = Some(parent);
    let d = drawing(&f, &unbounded(f.plan_at(1.2)));
    let shelf = segs(&d)
        .into_iter()
        .filter(|s| s.1 == InstId(5))
        .collect::<Vec<_>>();
    assert_segs(
        &shelf,
        &rect(&f, Above, InstId(5), (4.0, 4.5), (1.0, 2.0)),
        "the shelf",
    );
}

#[test]
fn the_eaves_and_the_ridge_inside_are_dashed_over_the_highest_storey() {
    // A gable roof 0.2 m thick, open underneath, over 4 x 3 of walls, with 0.5 m of overhang all round.
    for turn in [0.0, 30.0] {
        let mut f = Fixture::empty(turned(turn));
        let at = f.frame;
        let gable = Frame {
            origin: at.origin,
            x: at.y,
            y: at.z,
            z: at.x,
        };
        // Its underside is a corner upward at y = 1.5.
        let section = [
            (-0.5, 2.5),
            (1.5, 3.5),
            (3.5, 2.5),
            (3.5, 2.7),
            (1.5, 3.7),
            (-0.5, 2.7),
        ];
        let roof = Solid::prism_in(&gable, &path(&section), -0.5, 4.5, None).unwrap();
        f.add(A, "roof", "roof", vec![(roof, SLATE)]);
        let post = block(&at, [0.0, 0.0, 0.0], [0.2, 0.2, 2.0]);
        f.add(B, "column", "column", vec![(post, TIMBER)]);
        let d = drawing(&f, &unbounded(f.plan_at(1.2)));
        let mut expected = rect(&f, Above, A, (-0.5, 4.5), (-0.5, 3.5));
        expected.push(line(&f, Above, A, (-0.5, 1.5), (4.5, 1.5)));
        assert_segs(&segs(&d), &expected, &format!("{turn}"));
    }
}

// ---- Openings in the floor ----

#[test]
fn an_opening_in_this_levels_floor_has_a_cross() {
    for turn in FRAMES {
        let mut f = Fixture::empty(turned(turn));
        let at = f.frame;
        f.levels.push(loft(3.0));
        let slab = block(&at, [0.0, 0.0, -0.2], [5.0, 4.0, 0.0]);
        let (slab, _) = slab.subtract(&block(&at, [1.0, 1.0, -0.3], [3.0, 2.0, 0.1]));
        f.add(A, "floor", "floor", vec![(slab, CONCRETE)]);
        let corners = [(1.0, 1.0), (3.0, 1.0), (3.0, 2.0), (1.0, 2.0)];
        f.floor_openings.push(FloorOpening {
            inst: B,
            host: A,
            outline: corners.iter().map(|(x, y)| f.plan(*x, *y)).collect(),
        });
        let mut expected = rect(&f, Outline, A, (0.0, 5.0), (0.0, 4.0));
        expected.extend(rect(&f, Outline, A, (1.0, 3.0), (1.0, 2.0)));
        let plain = expected.clone();
        expected.push(line(&f, Fine, B, (1.0, 1.0), (3.0, 2.0)));
        expected.push(line(&f, Fine, B, (1.0, 2.0), (3.0, 1.0)));
        let def = unbounded(f.plan_at(1.2));
        assert_segs(&segs(&drawing(&f, &def)), &expected, &format!("{turn}"));

        // It is the opening of its own level only: not on the plan above, nor where its floor is hidden.
        let above = ViewKind::Plan {
            level: LOFT,
            cut: None,
            depth: None,
        };
        let d = drawing(&f, &unbounded(ViewDef::new(VIEW, "loft", above)));
        assert_segs(&segs(&d), &plain, "on the plan above");
        f.insts.get_mut(&A).unwrap().hidden = true;
        assert!(segs(&drawing(&f, &def)).is_empty());
    }
}

#[test]
fn the_cross_of_an_l_stays_in_it() {
    let mut f = Fixture::empty(turned(0.0));
    let slab = block(&f.frame, [0.0, 0.0, -0.2], [5.0, 5.0, 0.0]);
    f.add(A, "floor", "floor", vec![(slab, CONCRETE)]);
    // 4 x 4 less its upper right quarter.
    let l = [
        (0.5, 0.5),
        (4.5, 0.5),
        (4.5, 2.5),
        (2.5, 2.5),
        (2.5, 4.5),
        (0.5, 4.5),
    ];
    f.floor_openings.push(FloorOpening {
        inst: B,
        host: A,
        outline: l.iter().map(|(x, y)| v(*x, *y)).collect(),
    });
    let d = drawing(&f, &unbounded(f.plan_at(1.2)));
    let cross: Vec<Seg> = segs(&d).into_iter().filter(|s| s.1 == B).collect();
    let expected = [
        line(&f, Fine, B, (0.5, 0.5), (2.5, 2.5)),
        line(&f, Fine, B, (0.5, 4.5), (4.5, 0.5)),
    ];
    assert_segs(&cross, &expected, "an L");
}

// ---- Roof plans ----

/// Walls 4 x 3 with a door and a wall standing free inside, and a flat roof with 0.5 m of overhang.
fn under_a_flat_roof(turn: f64) -> Fixture {
    let mut f = Fixture::empty(turned(turn));
    let at = f.frame;
    let mut ring = path(&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)]);
    ring.holes = vec![vec![v(0.2, 0.2), v(0.2, 2.8), v(3.8, 2.8), v(3.8, 0.2)]];
    let walls = Solid::prism_in(&at, &ring, 0.0, 2.5, None).unwrap();
    let (cut, _) = walls.subtract(&block(&at, [1.0, -0.1, 0.0], [2.0, 0.3, 2.0]));
    f.add(A, "wall", "wall", vec![(cut, BRICK)]);
    f.uncut(walls);
    let inner = block(&at, [1.5, 1.4, 0.0], [2.5, 1.5, 2.5]);
    f.add(B, "wall", "wall", vec![(inner, BRICK)]);
    let roof = block(&at, [-0.5, -0.5, 2.5], [4.5, 3.5, 2.7]);
    f.add(C, "roof", "roof", vec![(roof, SLATE)]);
    let ground = block(&at, [-5.0, -5.0, -1.0], [9.0, 8.0, 0.0]);
    f.add(GROUND, "terrain", "site", vec![(ground, EARTH)]);
    f
}

#[test]
fn a_roof_plan_has_the_wall_line_dashed_and_no_site() {
    for turn in FRAMES {
        let f = under_a_flat_roof(turn);
        let mut expected = rect(&f, Outline, C, (-0.5, 4.5), (-0.5, 3.5));
        // On past the door, and not of the wall inside.
        expected.extend(rect(&f, Hidden, A, (0.0, 4.0), (0.0, 3.0)));
        let d = drawing(&f, &unbounded(roof_plan()));
        assert_segs(&segs(&d), &expected, &format!("{turn}"));
        assert!(texts(&d.prims).is_empty(), "a flat roof has no slope");
        // The site plan has the ground, against which nothing of the building is a silhouette.
        let site = ViewDef::new(VIEW, "site", ViewKind::SitePlan);
        let d = drawing(&f, &unbounded(site));
        let mut expected = rect(&f, Medium, C, (-0.5, 4.5), (-0.5, 3.5));
        expected.extend(rect(&f, Hidden, A, (0.0, 4.0), (0.0, 3.0)));
        expected.extend(rect(&f, Outline, GROUND, (-5.0, 9.0), (-5.0, 8.0)));
        assert_segs(&segs(&d), &expected, &format!("{turn}, the site"));
    }
}

#[test]
fn a_slope_has_an_arrow_down_it_with_its_pitch() {
    for turn in FRAMES {
        let h = house(turned(turn));
        let d = drawing(&h, &roof_plan());
        // 1.5 m up over 2.5 m.
        let slopes = texts(&d.prims);
        assert_eq!(slopes.len(), 2);
        assert!(slopes.iter().all(|t| t.1 == "7.2:12"), "{slopes:?}");
        // 10 mm on paper, 0.5 m at 1:50, about the middle of each slope and pointing to its eave.
        for (tail, tip) in [((4.0, 1.5), (4.0, 1.0)), ((4.0, 3.5), (4.0, 4.0))] {
            let (tail, tip) = (h.plan(tail.0, tail.1), h.plan(tip.0, tip.1));
            let is_shaft = |p: &Prim2| matches!(p, Prim2::Polyline { pts, .. } if pts.len() == 2 && near(pts[0], tail) && near(pts[1], tip));
            assert!(d.prims.iter().any(is_shaft), "{turn}");
        }
        for (_, _, angle) in slopes {
            assert!(
                angle > -FRAC_PI_2 && angle <= FRAC_PI_2,
                "it reads from below or the right"
            );
        }
    }
    // A slope smaller than the arrow has none.
    let h = house(turned(0.0));
    let small = ViewDef {
        scale: Some(0.002),
        ..roof_plan()
    };
    assert!(texts(&drawing(&h, &small).prims).is_empty());
}

// ---- The house with its symbols ----

const FRONT: Door = Door {
    style: DoorStyle::Single,
    width: 0.8,
    height: 2.05,
    frame_width: 0.05,
    leaf_thickness: 0.04,
    depth: 0.3,
    hinge: Side::Left,
    swing: Swing::In,
};
const CASEMENT: Window = Window {
    width: 1.8,
    frame_width: 0.06,
    depth: 0.3,
    glass: 0.15,
};

/// The house with a leaf in its south door and a pane in its north window. A symbol's frame is at the lower left corner of
/// the void, seen from the face: of the window in the north wall that is its east end, with x to the west.
fn furnished(turn: f64) -> Fixture {
    let mut h = house(turned(turn));
    let at = h.frame;
    let leaf = block(&at, [1.05, 0.26, 0.0], [1.85, 0.3, 2.05]);
    h.add(DOOR, "door", "door", vec![(leaf, TIMBER)]);
    let pane = block(&at, [2.0, 4.84, 0.9], [3.8, 4.86, 2.1]);
    h.add(WINDOW, "window", "window", vec![(pane, GLASS)]);
    let south = Frame {
        origin: at.point(V3::new(1.0, 0.0, 0.0)),
        ..at
    };
    let north = Frame {
        origin: at.point(V3::new(3.8, 5.0, 0.9)),
        x: -at.x,
        y: -at.y,
        z: at.z,
    };
    h.symbols.0.insert(DOOR, (south, SymbolOf::Door(FRONT)));
    h.symbols
        .0
        .insert(WINDOW, (north, SymbolOf::Window(CASEMENT)));
    h
}

/// The one arc of a drawing: its centre and its two ends.
fn arc(d: &Drawing) -> (V2, V2, V2) {
    let arcs = d.prims.iter().filter_map(|p| match p {
        Prim2::Arc {
            c,
            r,
            from,
            to,
            pen,
            ..
        } => {
            assert_eq!(*pen, Fine);
            close(to - from, FRAC_PI_2, "a quarter");
            let end = |t: f64| *c + v(t.cos(), t.sin()) * *r;
            Some((*c, end(*from), end(*to)))
        }
        _ => None,
    });
    let arcs: Vec<_> = arcs.collect();
    assert_eq!(arcs.len(), 1);
    arcs[0]
}

#[test]
fn the_plan_of_the_house_shows_the_door_swing_and_the_window() {
    for turn in FRAMES {
        let h = furnished(turn);
        let d = drawing(&h, &h.plan_at(1.2));
        // Hinged at the left jamb on the inside of the wall, open into the room.
        let (c, closed, open) = arc(&d);
        assert!(near(c, h.plan(1.05, 0.3)), "{turn}: {c:?}");
        assert!(near(closed, h.plan(1.85, 0.3)), "{turn}: {closed:?}");
        assert!(near(open, h.plan(1.05, 1.1)), "{turn}: {open:?}");
        let leaf = rings(&d.prims, Medium);
        assert_eq!(leaf.len(), 1);
        for (x, y) in [(1.05, 0.3), (1.09, 0.3), (1.09, 1.1), (1.05, 1.1)] {
            assert!(leaf[0].iter().any(|p| near(*p, h.plan(x, y))), "{turn}");
        }
        // Two sill lines and the glass, and neither a cut nor a projection of the pane.
        let of = |inst| {
            segs(&d)
                .into_iter()
                .filter(|s| s.1 == inst)
                .collect::<Vec<_>>()
        };
        let expected = [
            line(&h, Cut, WINDOW, (2.0, 5.0), (3.8, 5.0)),
            line(&h, Cut, WINDOW, (2.0, 4.7), (3.8, 4.7)),
            line(&h, Fine, WINDOW, (2.0, 4.85), (3.8, 4.85)),
        ];
        assert_segs(&of(WINDOW), &expected, &format!("{turn}"));
        assert!(of(DOOR).is_empty());
        let replaced = [DOOR, WINDOW];
        assert!(!d
            .prims
            .iter()
            .any(|p| matches!(p, Prim2::Region { src, .. } if replaced.contains(src))));
        // The sill of the wall is under the lines of the window.
        assert!(of(SHELL).is_empty(), "{:?}", of(SHELL));
        let listed: Vec<InstId> = d.symbols.iter().map(|s| s.0).collect();
        assert_eq!(listed, replaced);
    }
}

#[test]
fn golden_plans_with_symbols() {
    golden_text(
        "plan_symbols",
        &drawing(&furnished(0.0), &furnished(0.0).plan_at(1.2)),
    );
    let h = furnished(30.0);
    golden_text("plan_symbols_30", &drawing(&h, &h.plan_at(1.2)));
    let mut stairs = Fixture::empty(turned(0.0));
    let low = block(&stairs.frame, [-1.0, -1.0, -0.2], [1.0, 5.0, 0.0]);
    stairs.add(FLOOR, "floor", "floor", vec![(low, CONCRETE)]);
    stairs.insts.insert(STAIR, inst("stair", "stair"));
    let levels = BTreeMap::from([(LEVEL, 0.0)]);
    let of = SymbolOf::Stair(Arc::new(straight()), levels);
    stairs.symbols.0.insert(STAIR, (Frame::WORLD, of));
    golden_text("plan_stair", &drawing(&stairs, &stairs.plan_at(1.2)));
    let roof = under_a_flat_roof(30.0);
    golden_text("roof_flat_30", &drawing(&roof, &roof_plan()));
    golden_text("roof_gable", &drawing(&house(turned(0.0)), &roof_plan()));
}

#[test]
fn a_symbol_is_told_its_state() {
    // The window is between 0.9 and 2.1.
    for (cut, expected) in [
        (0.5, vec![Above, Above, Above]),
        (0.9, vec![Cut, Cut, Fine]),
        (1.2, vec![Cut, Cut, Fine]),
        // What only reaches up to the plane is not cut by it.
        (2.1, vec![Medium, Medium, Medium]),
        (2.5, vec![Medium, Medium, Medium]),
    ] {
        let h = furnished(0.0);
        let d = drawing(&h, &h.plan_at(cut));
        let of = segs(&d).into_iter().filter(|s| s.1 == WINDOW);
        assert_eq!(
            of.map(|s| s.0).collect::<Vec<_>>(),
            expected,
            "cut at {cut}"
        );
    }
}

#[test]
fn a_symbol_is_on_the_plan_of_its_storey_only() {
    let mut h = furnished(0.0);
    h.levels.push(loft(2.7));
    h.insts.get_mut(&WINDOW).unwrap().storeys = vec![LOFT];
    let d = drawing(&h, &h.plan_at(1.2));
    // On the plan of another it is what it is: a pane that is cut.
    assert_eq!(d.symbols.iter().map(|s| s.0).collect::<Vec<_>>(), [DOOR]);
    assert!(d
        .prims
        .iter()
        .any(|p| matches!(p, Prim2::Region { src: WINDOW, .. })));
}

#[test]
fn a_symbol_replaces_nothing_where_it_should_not() {
    let h = furnished(0.0);
    // In elevations and sections things are what they are.
    for def in [
        h.elevation((0.0, 1.0), Default::default()),
        h.section((2.5, 0.0), (2.5, 5.0), (-1.0, 0.0)),
    ] {
        assert!(drawing(&h, &def).symbols.is_empty());
    }
    // A hidden instance has no symbol, and one that gives none is projected.
    let mut hidden = h.clone();
    hidden.insts.get_mut(&DOOR).unwrap().hidden = true;
    hidden.symbols.0.get_mut(&WINDOW).unwrap().1 = SymbolOf::Nothing;
    let d = drawing(&hidden, &hidden.plan_at(1.2));
    assert!(d.symbols.is_empty());
    assert!(!d.prims.iter().any(|p| matches!(p, Prim2::Arc { .. })));
    assert!(d
        .prims
        .iter()
        .any(|p| matches!(p, Prim2::Region { src: WINDOW, .. })));
}

#[test]
fn a_skylight_is_dashed_below_the_roof_and_an_outline_on_it() {
    // In the south slope of the house: 1 m along the eave and 0.8 m up the slope, from y = 1.
    for turn in [0.0, 30.0] {
        let mut h = house(turned(turn));
        let light = InstId(9);
        let up = V3::new(0.0, 2.5, 1.5) / (2.5f64 * 2.5 + 1.5 * 1.5).sqrt();
        let frame = Frame {
            origin: h.frame.point(V3::new(3.0, 1.0, 2.7 + 0.6)),
            x: h.frame.x,
            y: h.frame.vector(up),
            z: h.frame.vector(V3::X.cross(up)),
        };
        // A pane lying on the slope.
        let pane = block(&frame, [0.0, 0.0, 0.0], [1.0, 0.8, 0.02]);
        h.add(light, "skylight", "skylight", vec![(pane, GLASS)]);
        h.symbols
            .0
            .insert(light, (frame, SymbolOf::Skylight(1.0, 0.8)));
        let corners = |d: &Drawing, pen| {
            let rings = rings(&d.prims, pen);
            let ring = rings.iter().find(|r| near(r[0], h.plan(3.0, 1.0)));
            let ring = ring.unwrap_or_else(|| panic!("{turn}: {:#?}", d.prims));
            // Seen from above, the slope is shorter.
            let far = 1.0 + 0.8 * up.y;
            for (p, (x, y)) in ring
                .iter()
                .zip([(3.0, 1.0), (4.0, 1.0), (4.0, far), (3.0, far)])
            {
                assert!(near(*p, h.plan(x, y)), "{turn}: {p:?}");
            }
        };
        corners(&drawing(&h, &h.plan_at(1.2)), Above);
        let on_top = drawing(&h, &roof_plan());
        corners(&on_top, Outline);
        // A skylight is no hole: what is beneath stays hidden.
        assert!(segs(&on_top).iter().all(|s| s.1 != STAIR && s.1 != light));
    }
}

#[test]
fn a_roof_plan_has_no_symbols_of_what_is_under_the_roof() {
    let h = furnished(0.0);
    let d = drawing(&h, &roof_plan());
    assert!(d.symbols.is_empty(), "{:?}", d.symbols);
}

// ---- Whose cells a symbol stands for ----

/// One line, to tell the symbols apart.
fn mark(length: f64) -> SymbolOf {
    let (a, b) = (V2::ZERO, v(length, 0.0));
    let src = InstId::default();
    let pen = Fine;
    SymbolOf::Drawn(Symbol2 {
        prims: vec![Prim2::Line { a, b, pen, src }],
    })
}

/// An outer block with two parts, one of them with a symbol of its own.
fn nested(outer: KindRef) -> Fixture {
    let mut f = Fixture::empty(turned(0.0));
    let at = f.frame;
    for (i, id) in [A, B, C].into_iter().enumerate() {
        let x = 2.0 * i as f64;
        f.add(
            id,
            "solid",
            "object",
            vec![(block(&at, [x, 0.0, 0.0], [x + 1.0, 1.0, 2.0]), TIMBER)],
        );
    }
    f.insts.get_mut(&A).unwrap().kind = outer;
    for part in [B, C] {
        f.insts.get_mut(&part).unwrap().parent = Some(A);
    }
    f.symbols.0.insert(A, (at, mark(0.5)));
    f.symbols.0.insert(B, (at, mark(0.7)));
    f
}

#[test]
fn a_built_in_kind_leaves_its_parts_their_own_symbols() {
    let f = nested(KindRef::Builtin("stair".into()));
    let d = drawing(&f, &f.plan_at(1.2));
    // The stair stands for itself and for the part without a symbol; the rail for itself.
    let extents: Vec<(InstId, f64)> = d.symbols.iter().map(|s| (s.0, s.2.x)).collect();
    assert_eq!(extents, [(A, 0.5), (C, 0.5), (B, 0.7)]);
    assert_eq!(d.prims.len(), 2, "{:?}", d.prims);
}

#[test]
fn the_symbol_of_a_defined_kind_stands_for_all_of_it() {
    let f = nested(KindRef::Defined(RecordId::default()));
    let d = drawing(&f, &f.plan_at(1.2));
    let extents: Vec<(InstId, f64)> = d.symbols.iter().map(|s| (s.0, s.2.x)).collect();
    assert_eq!(extents, [(A, 0.5), (B, 0.5), (C, 0.5)]);
    assert_eq!(d.prims.len(), 1, "{:?}", d.prims);
}

#[test]
fn a_kind_that_is_only_a_mark_is_drawn() {
    let mut f = Fixture::empty(turned(0.0));
    f.add(
        A,
        "solid",
        "object",
        vec![(block(&Frame::WORLD, [0.0; 3], [1.0, 1.0, 1.0]), TIMBER)],
    );
    f.insts.insert(B, inst("north_arrow", "symbol"));
    f.symbols.0.insert(B, (Frame::WORLD, mark(3.0)));
    let d = drawing(&f, &unbounded(f.plan_at(1.2)));
    assert!(segs(&d).iter().any(|s| s.1 == B && near(s.3, v(3.0, 0.0))));
}

// ---- Placing a symbol ----

/// A symbol drawn in a frame, in a view bounded by the given corners.
fn placed(frame: Frame, prims: Vec<Prim2>, size: f64) -> Vec<Prim2> {
    let mut f = Fixture::empty(Frame::WORLD);
    f.add(
        A,
        "solid",
        "object",
        vec![(block(&Frame::WORLD, [0.0; 3], [0.1; 3]), TIMBER)],
    );
    f.insts.insert(B, inst("mark", "symbol"));
    f.symbols
        .0
        .insert(B, (frame, SymbolOf::Drawn(Symbol2 { prims })));
    let extent = path(&[(-size, -size), (size, -size), (size, size), (-size, size)]);
    let def = ViewDef {
        extent: Some(extent),
        ..f.plan_at(1.2)
    };
    let own = |p: &Prim2| match p {
        Prim2::Line { src, .. }
        | Prim2::Polyline { src, .. }
        | Prim2::Arc { src, .. }
        | Prim2::Region { src, .. }
        | Prim2::Text { src, .. } => *src == B,
        _ => false,
    };
    drawing(&f, &def).prims.into_iter().filter(own).collect()
}

fn quarter(from: f64) -> Prim2 {
    Prim2::Arc {
        c: v(1.0, 0.5),
        r: 2.0,
        from,
        to: from + FRAC_PI_2,
        pen: Fine,
        src: InstId::default(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, failure_persistence: None, ..ProptestConfig::default() })]

    /// An arc in any frame, mirrored or not, runs through the points it ran through, counter-clockwise.
    #[test]
    fn an_arc_is_placed_with_its_frame(turn in 0.0..TAU, from in 0.0..TAU, mirrored: bool) {
        let x = V3::new(turn.cos(), turn.sin(), 0.0);
        let y = V3::Z.cross(x) * if mirrored { -1.0 } else { 1.0 };
        let frame = Frame { origin: V3::new(3.0, -1.0, 0.0), x, y, z: V3::Z };
        let got = placed(frame, vec![quarter(from)], 50.0);
        let [Prim2::Arc { c, r, from: a, to: b, .. }] = got.as_slice() else {
            panic!("{got:?}");
        };
        prop_assert!(b > a && (b - a - FRAC_PI_2).abs() < 1e-9);
        let place = |p: V2| (frame.origin + x * p.x + y * p.y).xy();
        for k in 0..=4 {
            let t = f64::from(k) / 4.0;
            let given = from + FRAC_PI_2 * t;
            let expected = place(v(1.0, 0.5) + v(given.cos(), given.sin()) * 2.0);
            let s = if mirrored { b - (b - a) * t } else { a + (b - a) * t };
            prop_assert!(near(*c + v(s.cos(), s.sin()) * *r, expected));
        }
    }

    /// A text reads from below or from the right in any frame, along the line it was given.
    #[test]
    fn a_text_can_be_read(turn in 0.0..TAU, angle in 0.0..TAU, mirrored: bool) {
        let x = V3::new(turn.cos(), turn.sin(), 0.0);
        let y = V3::Z.cross(x) * if mirrored { -1.0 } else { 1.0 };
        let frame = Frame { origin: V3::ZERO, x, y, z: V3::Z };
        let text = Prim2::Text {
            at: v(1.0, 0.0),
            parts: vec![TextPart::Length(1.25)],
            height_mm: 2.5,
            anchor: TextAnchor::Start,
            angle,
            src: InstId::default(),
        };
        let got = placed(frame, vec![text], 50.0);
        let [Prim2::Text { at, parts, anchor, angle: now, .. }] = got.as_slice() else {
            panic!("{got:?}");
        };
        prop_assert!(near(*at, x.xy()));
        prop_assert_eq!(parts, &vec![TextPart::Lit("1250".into())]);
        prop_assert!(*now > -FRAC_PI_2 && *now <= FRAC_PI_2 + 1e-9);
        let along = (x * angle.cos() + y * angle.sin()).xy();
        let kept = along.dot(v(now.cos(), now.sin()));
        prop_assert!((kept.abs() - 1.0).abs() < 1e-9);
        // Turned round it ends where it began.
        let expected = if kept > 0.0 { TextAnchor::Start } else { TextAnchor::End };
        prop_assert_eq!(*anchor, expected);
    }
}

#[test]
fn a_symbol_on_a_slope_is_seen_shorter() {
    // Tilted 60 degrees about x: what runs up it is half as long in plan, and a circle is no circle.
    let (s, c) = 60f64.to_radians().sin_cos();
    let frame = Frame {
        origin: V3::ZERO,
        x: V3::X,
        y: V3::new(0.0, c, s),
        z: V3::new(0.0, -s, c),
    };
    let got = placed(frame, vec![quarter(0.0)], 50.0);
    let [Prim2::Polyline {
        pts, closed: false, ..
    }] = got.as_slice()
    else {
        panic!("{got:?}");
    };
    assert!(near(pts[0], v(3.0, 0.25)));
    assert!(near(pts[pts.len() - 1], v(1.0, 0.5 * 2.5)));
    // On the ellipse, and close to it between.
    for p in pts {
        let q = v((p.x - 1.0) / 2.0, (p.y - 0.25) / 1.0);
        close(q.length(), 1.0, "the ellipse");
    }
    assert!(pts.len() >= 19);
}

#[test]
fn a_symbol_ends_at_the_edge_of_the_view() {
    let line = |a, b| Prim2::Line {
        a,
        b,
        pen: Fine,
        src: InstId::default(),
    };
    let got = placed(Frame::WORLD, vec![line(v(0.0, 1.0), v(9.0, 1.0))], 2.0);
    let [Prim2::Line { a, b, .. }] = got.as_slice() else {
        panic!("{got:?}");
    };
    assert!(near(*a, v(0.0, 1.0)) && near(*b, v(2.0, 1.0)));
    // An arc that leaves the view is drawn as far as it goes, as a line of short strokes.
    let got = placed(Frame::WORLD, vec![quarter(0.0)], 2.4);
    let [Prim2::Polyline { pts, .. }] = got.as_slice() else {
        panic!("{got:?}");
    };
    // It comes in where 1 + 2 cos t = 2.4 and leaves where 0.5 + 2 sin t = 2.4. A stroke of 5 degrees is
    // 2 (1 - cos 2.5) = 1.9 mm off the arc, which along the upper edge, met at 18 degrees, is 6 mm.
    let (first, last) = (pts[0], pts[pts.len() - 1]);
    assert!(
        (first - v(2.4, 0.5 + 2.0 * (1.0f64 - 0.49).sqrt())).length() < 3e-3,
        "{first:?}"
    );
    assert!(
        (last - v(1.0 + 2.0 * (1.0f64 - 0.9025).sqrt(), 2.4)).length() < 7e-3,
        "{last:?}"
    );
    // A region is cut, and a text outside is left out.
    let square = Prim2::Region {
        outer: vec![v(1.0, 1.0), v(3.0, 1.0), v(3.0, 3.0), v(1.0, 3.0)],
        holes: Vec::new(),
        hatch: Hatch::Solid,
        src: InstId::default(),
        poche: None,
    };
    let text = Prim2::Text {
        at: v(2.5, 0.0),
        parts: vec![TextPart::Lit("x".into())],
        height_mm: 2.5,
        anchor: TextAnchor::Middle,
        angle: 0.0,
        src: InstId::default(),
    };
    let got = placed(Frame::WORLD, vec![square, text], 2.0);
    let [Prim2::Region { outer, .. }] = got.as_slice() else {
        panic!("{got:?}");
    };
    close(ring_area(outer), 1.0, "the corner inside");
}

#[test]
fn a_mirrored_region_keeps_its_direction() {
    let frame = Frame {
        x: -V3::X,
        ..Frame::WORLD
    };
    let ring = |lo: f64, hi: f64| vec![v(lo, lo), v(hi, lo), v(hi, hi), v(lo, hi)];
    let mut hole = ring(0.5, 1.5);
    hole.reverse();
    let region = Prim2::Region {
        outer: ring(0.0, 2.0),
        holes: vec![hole],
        hatch: Hatch::Solid,
        src: InstId::default(),
        poche: None,
    };
    let got = placed(frame, vec![region], 9.0);
    let [Prim2::Region { outer, holes, .. }] = got.as_slice() else {
        panic!("{got:?}");
    };
    close(ring_area(outer), 4.0, "the outside runs counter-clockwise");
    close(ring_area(&holes[0]), -1.0, "the hole clockwise");
}

// ---- The symbols themselves ----

#[test]
fn a_single_door_of_every_hand() {
    use Side::{Left, Right};
    use Swing::{In, Out};
    // Jambs of 0.05 either side of a leaf of 0.8 in a wall of 0.3.
    for (hinge, swing, at, closed, open) in [
        (Left, In, v(0.05, 0.3), v(0.85, 0.3), v(0.05, 1.1)),
        (Right, In, v(0.85, 0.3), v(0.05, 0.3), v(0.85, 1.1)),
        (Left, Out, v(0.05, 0.0), v(0.85, 0.0), v(0.05, -0.8)),
        (Right, Out, v(0.85, 0.0), v(0.05, 0.0), v(0.85, -0.8)),
    ] {
        for (state, detail) in ["cut", "below", "above"]
            .into_iter()
            .flat_map(|s| ["coarse", "medium", "fine"].map(|d| (s, d)))
        {
            let what = format!("{hinge:?} {swing:?} {state} {detail}");
            let door = Door {
                hinge,
                swing,
                ..FRONT
            };
            let prims = symbol::door(&door, &cx(state, detail)).prims;
            let dashed = state == "above";
            let pen = |p: Pen| if dashed { Above } else { p };
            // The arc runs counter-clockwise between the leaf's free end closed and open.
            let arcs = prims.iter().filter_map(|p| match p {
                Prim2::Arc {
                    c,
                    r,
                    from,
                    to,
                    pen,
                    ..
                } => Some((*c, *r, *from, *to, *pen)),
                _ => None,
            });
            let arcs: Vec<_> = arcs.collect();
            let [(c, r, from, to, arc_pen)] = arcs[..] else {
                panic!("{what}");
            };
            assert_eq!(arc_pen, pen(Fine), "{what}");
            close(to - from, FRAC_PI_2, &what);
            close(r, 0.8, &what);
            assert!(near(c, at), "{what}");
            let end = |t: f64| c + v(t.cos(), t.sin()) * r;
            let ends = [end(from), end(to)];
            for p in [closed, open] {
                assert!(ends.iter().any(|e| near(*e, p)), "{what}: {p:?} {ends:?}");
            }
            // The leaf, from the hinge to its open end.
            if detail == "coarse" {
                let is_leaf = |p: &Prim2| {
                    matches!(p, Prim2::Line { a, b, pen: q, .. }
                        if *q == pen(Medium) && near(*a, at) && near(*b, open))
                };
                assert!(prims.iter().any(is_leaf), "{what}");
                assert_eq!(prims.len(), 2, "{what}");
            } else {
                let leaf = rings(&prims, pen(Medium));
                let leaf = leaf.iter().find(|r| r.iter().any(|p| near(*p, open)));
                let leaf = leaf.unwrap_or_else(|| panic!("{what}"));
                let inward = if hinge == Left {
                    at.x + 0.04
                } else {
                    at.x - 0.04
                };
                let (y0, y1) = (at.y.min(open.y), at.y.max(open.y));
                assert_box(leaf, (at.x.min(inward), at.x.max(inward)), (y0, y1));
                assert_eq!(prims.len(), if detail == "fine" { 4 } else { 2 }, "{what}");
            }
            // What leaves the wall may be neither `Cut` nor `Outline` (9.4).
            let out = |p: &Prim2| match p {
                Prim2::Polyline { pts, .. } => pts.iter().any(|p| p.y < -0.05 || p.y > 0.35),
                _ => false,
            };
            for p in prims.iter().filter(|p| out(p)) {
                assert!(!matches!(
                    pens(std::slice::from_ref(p))[..],
                    [Cut] | [Outline]
                ));
            }
        }
    }
}

#[test]
fn an_overhead_door_and_a_cased_opening() {
    let door = Door {
        style: DoorStyle::Overhead,
        width: 2.4,
        ..FRONT
    };
    let prims = symbol::door(&door, &cx("cut", "medium")).prims;
    // The closed leaf inside the wall, and where it travels, as deep as it is high.
    assert_box(&rings(&prims, Cut)[0], (0.05, 2.45), (0.26, 0.3));
    assert_box(&rings(&prims, Above)[0], (0.05, 2.45), (0.3, 2.35));
    assert_eq!(prims.len(), 2);
    assert_eq!(symbol::door(&door, &cx("cut", "fine")).prims.len(), 4);
    let below = symbol::door(&door, &cx("below", "medium")).prims;
    assert_eq!(pens(&below), [Medium, Above]);

    let cased = Door {
        style: DoorStyle::Cased,
        ..FRONT
    };
    for detail in ["coarse", "medium", "fine"] {
        let prims = symbol::door(&cased, &cx("cut", detail)).prims;
        let jambs = rings(&prims, Cut);
        assert_eq!((prims.len(), jambs.len()), (2, 2));
        assert_box(&jambs[0], (0.0, 0.05), (0.0, 0.3));
        assert_box(&jambs[1], (0.85, 0.9), (0.0, 0.3));
    }
}

#[test]
fn a_window_of_every_state_and_detail() {
    for (state, sill, glass) in [
        ("cut", Cut, Fine),
        ("below", Medium, Medium),
        ("above", Above, Above),
    ] {
        for detail in ["coarse", "medium", "fine"] {
            let prims = symbol::window(&CASEMENT, &cx(state, detail)).prims;
            let lines: Vec<(Pen, V2, V2)> = prims
                .iter()
                .filter_map(|p| match p {
                    Prim2::Line { a, b, pen, .. } => Some((*pen, *a, *b)),
                    _ => None,
                })
                .collect();
            // With its frame drawn, the glass is between the jambs.
            let f = if detail == "fine" { 0.06 } else { 0.0 };
            let expected = [
                (sill, v(0.0, 0.0), v(1.8, 0.0)),
                (sill, v(0.0, 0.3), v(1.8, 0.3)),
                (glass, v(f, 0.15), v(1.8 - f, 0.15)),
            ];
            assert_eq!(lines, expected, "{state} {detail}");
            let jambs = rings(&prims, sill);
            assert_eq!(jambs.len(), if detail == "fine" { 2 } else { 0 });
            if let [a, b] = &jambs[..] {
                assert_box(a, (0.0, 0.06), (0.0, 0.3));
                assert_box(b, (1.74, 1.8), (0.0, 0.3));
            }
        }
    }
}

#[test]
fn a_glazing_run_is_its_mullions_and_one_line() {
    let post = |x: f64| vec![v(x, 0.0), v(x + 0.05, 0.0), v(x + 0.05, 0.1), v(x, 0.1)];
    let panes = [(v(0.05, 0.05), v(1.0, 0.05)), (v(1.05, 0.05), v(2.0, 0.05))];
    let mullions = [post(0.0), post(1.0), post(2.0)];
    for (state, detail, expected) in [
        ("cut", "medium", vec![Cut, Cut, Cut, Fine, Fine]),
        ("cut", "coarse", vec![Fine, Fine]),
        ("above", "fine", vec![Above; 5]),
        ("below", "medium", vec![Medium, Medium, Medium, Fine, Fine]),
    ] {
        let prims = symbol::glazing(&mullions, &panes, &cx(state, detail)).prims;
        assert_eq!(pens(&prims), expected, "{state} {detail}");
    }
}

#[test]
fn a_railing_is_a_line_with_square_posts() {
    let run = [v(0.0, 0.0), v(2.0, 0.0), v(2.0, 1.0)];
    let (s, c) = 30f64.to_radians().sin_cos();
    let turn = |p: V2| v(c * p.x - s * p.y, s * p.x + c * p.y);
    let run = run.map(turn);
    let posts = [v(0.5, 0.0), v(2.0, 0.6)].map(turn);
    let prims = symbol::railing(&run, &posts, 0.1, &cx("below", "medium")).prims;
    let Prim2::Polyline {
        pts, closed, pen, ..
    } = &prims[0]
    else {
        panic!("{prims:?}");
    };
    assert_eq!((pts.as_slice(), *closed, *pen), (&run[..], false, Medium));
    let squares = rings(&prims, Medium);
    assert_eq!(squares.len(), 2);
    for (square, at) in squares.iter().zip([v(0.5, 0.0), v(2.0, 0.6)]) {
        for (dx, dy) in [(-0.05, -0.05), (0.05, -0.05), (0.05, 0.05), (-0.05, 0.05)] {
            let corner = turn(at + v(dx, dy));
            assert!(square.iter().any(|p| near(*p, corner)), "{square:?}");
        }
    }
    assert_eq!(
        symbol::railing(&run, &posts, 0.1, &cx("below", "coarse"))
            .prims
            .len(),
        1
    );
    let above = symbol::railing(&run, &posts, 0.1, &cx("above", "medium")).prims;
    assert_eq!(pens(&above), [Above; 3]);
}

// ---- Stairs ----

fn stair_of(shape: Shape, turn: Turn, risers: u32, landing_after: Option<u32>) -> StairLayout {
    let profile = Profile::from_rules(&rule_registry(), "irc", shape).unwrap();
    let spec = StairSpec {
        shape,
        turn,
        width: Some(0.92),
        nosing: 0.0,
        riser_count: Some(risers),
        going: Some(0.26),
        landing_after,
        ..StairSpec::new(0.0, 0.18 * f64::from(risers))
    };
    let solved = solve(&spec, &profile).unwrap_or_else(|r| panic!("{r:?}"));
    let form = Form {
        support: Support::Solid,
        open_risers: false,
        tread_thickness: None,
    };
    layout(&solved.solution, &form, &profile).unwrap_or_else(|d| panic!("{d:?}"))
}

/// Sixteen risers of 0.18 and fifteen treads of 0.26, 0.92 wide: 2.88 up over 3.9.
fn straight() -> StairLayout {
    stair_of(Shape::Straight, Turn::Left, 16, None)
}

/// The lines of a symbol in the coordinates of a straight stair: along the flight, and to the right of its centre.
fn along(l: &StairLayout, prims: &[Prim2]) -> Vec<Seg> {
    let f = &l.flights[0].flight;
    let own = |p: V2| {
        let d = p - f.origin;
        v(d.dot(f.dir), -d.dot(f.dir.perp()))
    };
    let line = |p: &Prim2| match p {
        Prim2::Line { a, b, pen, .. } => Some((*pen, A, own(*a), own(*b))),
        _ => None,
    };
    prims.iter().filter_map(line).collect()
}

#[test]
fn a_stair_is_broken_at_the_cut() {
    let l = straight();
    let prims = symbol::stair(&l, Some(0.0), &cx("cut", "medium")).prims;
    // The pitch line is over the first nosing at 0.18 and rises 0.18 in 0.26: it is at 1.2 after 1.02 / 0.18 goings.
    let at = 1.02 / 0.18 * 0.26;
    let half = 0.46;
    // The break leans half a metre along for each across.
    let (left, right) = (at - half / 2.0, at + half / 2.0);
    let mut expected: Vec<Seg> = Vec::new();
    let mut push = |pen, a: V2, b: V2| expected.push((pen, A, a, b));
    for (w, s) in [(-half, left), (half, right)] {
        push(Medium, v(0.0, w), v(s, w));
        push(Above, v(s, w), v(3.9, w));
    }
    for k in 0..16 {
        let s = 0.26 * f64::from(k);
        // Where the break crosses the line of this nosing.
        let w = (s - at) * 2.0;
        if w <= -half {
            push(Medium, v(s, -half), v(s, half));
        } else if w >= half {
            push(Above, v(s, -half), v(s, half));
        } else {
            push(Above, v(s, -half), v(s, w));
            push(Medium, v(s, w), v(s, half));
        }
    }
    assert_segs(&along(&l, &prims), &expected, "the lines");

    // The way up, from the foot to half a tread short of the break.
    let f = &l.flights[0].flight;
    let open: Vec<&Vec<V2>> = prims
        .iter()
        .filter_map(|p| match p {
            Prim2::Polyline { pts, .. } => Some(pts),
            _ => None,
        })
        .collect();
    // The break line, the arrow and its head.
    let [cut, way, head] = open[..] else {
        panic!("{open:?}");
    };
    assert!(near(cut[0], f.at(left, -half)) && near(cut[cut.len() - 1], f.at(right, half)));
    assert_eq!(cut.len(), 6);
    assert!(near(way[0], f.at(0.0, 0.0)) && near(way[way.len() - 1], f.at(at - 0.13, 0.0)));
    assert!(near(head[1], way[way.len() - 1]));
    let text = texts(&prims);
    assert_eq!(text[0].1, "UP 16R");
    // 3.5 mm before the foot, at 1:50.
    assert!(near(text[0].0, f.at(-0.175, 0.0)), "{text:?}");
    // Coarsely, the break is a straight line.
    let coarse = symbol::stair(&l, Some(0.0), &cx("cut", "coarse")).prims;
    let is_break = |p: &Prim2| matches!(p, Prim2::Polyline { pts, .. } if pts.len() == 2 && near(pts[0], f.at(left, -half)));
    assert!(coarse.iter().any(is_break));
}

#[test]
fn where_it_arrives_a_stair_is_whole_and_goes_down() {
    let l = straight();
    let f = &l.flights[0].flight;
    // The plan above, at 2.88, cuts nothing of it.
    let view = ViewCx {
        cut: Some(2.88 + 1.2),
        ..cx("below", "medium")
    };
    let prims = symbol::stair(&l, Some(2.88), &view).prims;
    assert!(pens(&prims).iter().all(|p| matches!(p, Medium | Fine)));
    assert_eq!(along(&l, &prims).len(), 2 + 16);
    let text = texts(&prims);
    assert_eq!(text[0].1, "DN 16R");
    assert!(near(text[0].0, f.at(3.9 + 0.175, 0.0)), "{text:?}");
    // Even where the cut of that plan would pass through it.
    let low = symbol::stair(&l, Some(2.88), &cx("cut", "medium")).prims;
    assert_eq!(low, prims);
    // A plan of no level shows it whole, and up.
    let site = ViewCx {
        level: None,
        cut: None,
        ..view
    };
    let prims = symbol::stair(&l, None, &site).prims;
    assert!(!pens(&prims).contains(&Above));
    assert_eq!(texts(&prims)[0].1, "UP 16R");
}

#[test]
fn a_stair_over_the_cut_is_dashed() {
    let l = straight();
    let view = ViewCx {
        cut: Some(0.1),
        ..cx("above", "medium")
    };
    let prims = symbol::stair(&l, Some(-1.0), &view).prims;
    assert!(pens(&prims).iter().all(|p| *p == Above), "{prims:?}");
}

#[test]
fn a_stair_with_a_landing_is_broken_in_the_flight_that_passes_the_cut() {
    for (shape, turn) in [
        (Shape::L, Turn::Left),
        (Shape::L, Turn::Right),
        (Shape::U, Turn::Left),
        (Shape::U, Turn::Right),
    ] {
        // The landing is at 0.18 k: 0.72 is under the cut of 1.2, and 1.44 over it.
        for (k, broken) in [(4, 1), (8, 0)] {
            let what = format!("{shape:?} {turn:?} {k}");
            let l = stair_of(shape, turn, 16, Some(k));
            let prims = symbol::stair(&l, Some(0.0), &cx("cut", "medium")).prims;
            let breaks: Vec<&Vec<V2>> = prims
                .iter()
                .filter_map(|p| match p {
                    Prim2::Polyline {
                        pts, pen: Medium, ..
                    } if pts.len() == 6 => Some(pts),
                    _ => None,
                })
                .collect();
            assert_eq!(breaks.len(), 1, "{what}");
            let mid = (breaks[0][0] + breaks[0][5]) / 2.0;
            // Flight 1 starts from the ground; flight 2, from the landing.
            let base = if broken == 0 {
                0.0
            } else {
                0.18 * f64::from(k)
            };
            let at = (1.2 - base - 0.18) / 0.18 * 0.26;
            let f = &l.flights[broken].flight;
            assert!(near(mid, f.at(at, 0.0)), "{what}: {mid:?}");
            // The landing's edge is whole when it is under the cut, and dashed when it is over it.
            let edge = &l.landing.as_ref().unwrap().outer;
            let pen = prims.iter().find_map(|p| match p {
                Prim2::Polyline { pts, pen, .. } if pts == edge => Some(*pen),
                _ => None,
            });
            assert_eq!(
                pen,
                Some(if broken == 1 { Medium } else { Above }),
                "{what}"
            );
            assert_eq!(texts(&prims)[0].1, "UP 16R");
            // The arrow turns where the walk does, if it comes so far.
            let way = prims.iter().find_map(|p| match p {
                Prim2::Polyline { pts, pen: Fine, .. } => Some(pts.clone()),
                _ => None,
            });
            let way = way.unwrap_or_else(|| panic!("{what}: no arrow"));
            assert!(near(way[0], l.walk[0]), "{what}");
            assert!(near(way[way.len() - 1], f.at(at - 0.13, 0.0)), "{what}");
            assert_eq!(way.len() > 2, broken == 1, "{what}");
        }
    }
}

/// Writes the plans with symbols to look at, as `draw_look.rs` does the rest.
#[test]
#[ignore]
fn write_the_symbols() {
    use orbit_base::draw::{Sheet, TitleBlock};
    let dir = std::env::var_os("ORBIT_LOOK").expect("ORBIT_LOOK names a directory");
    let h = furnished(30.0);
    let mut stairs = Fixture::empty(turned(0.0));
    let low = block(&stairs.frame, [-1.0, -1.0, -0.2], [7.0, 5.0, 0.0]);
    stairs.add(FLOOR, "floor", "floor", vec![(low, CONCRETE)]);
    for (i, (shape, k)) in [
        (Shape::Straight, None),
        (Shape::L, Some(4)),
        (Shape::U, Some(8)),
    ]
    .into_iter()
    .enumerate()
    {
        let id = InstId(20 + i as u128);
        stairs.insts.insert(id, inst("stair", "stair"));
        let frame = Frame {
            origin: V3::new(3.0 * i as f64, 0.0, 0.0),
            ..Frame::WORLD
        };
        let layout = Arc::new(stair_of(shape, Turn::Left, 16, k));
        let of = SymbolOf::Stair(layout, BTreeMap::from([(LEVEL, 0.0)]));
        stairs.symbols.0.insert(id, (frame, of));
    }
    let roof = under_a_flat_roof(30.0);
    for (name, d) in [
        ("symbols", drawing(&h, &h.plan_at(1.2))),
        ("stairs", drawing(&stairs, &stairs.plan_at(1.2))),
        ("roof_flat", drawing(&roof, &roof_plan())),
    ] {
        let sheet = Sheet {
            name: "a101".into(),
            size: "A3".into(),
            size_mm: v(420.0, 297.0),
            placed: vec![(d, v(20.0, 40.0))],
            tables: Vec::new(),
            title: TitleBlock::default(),
            index: Vec::new(),
        };
        let path = std::path::Path::new(&dir).join(format!("{name}.svg"));
        std::fs::write(path, orbit_core::draw::svg::write(&sheet)).expect("it can be written");
    }
}
