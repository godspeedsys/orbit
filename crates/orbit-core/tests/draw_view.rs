//! Views (13.2, 8.5): their frames, cuts, extents and scales, and which instances they show.

mod draw_util;

use draw_util::*;
use orbit_base::draw::Projection;
use orbit_base::units::UnitSystem;
use orbit_core::draw::source::{DrawLevel, DrawModel};
use orbit_core::draw::view::*;
use orbit_core::kernel::PathError;
use orbit_core::num::{Plane, V2, V3};
use orbit_core::value::Selector;
use orbit_core::{InstId, KindRef};
use std::sync::Arc;

fn v(x: f64, y: f64) -> V2 {
    V2::new(x, y)
}

fn near(a: V2, b: V2) -> bool {
    (a - b).length() < 1e-5
}

/// The corners of a rectangle, from the lower left one.
#[track_caller]
fn assert_extent(p: &Projection, lo: (f64, f64), hi: (f64, f64)) {
    let expected = [lo, (hi.0, lo.1), hi, (lo.0, hi.1)].map(|(x, y)| v(x, y));
    assert_eq!(p.extent.len(), 4);
    for (got, e) in p.extent.iter().zip(expected) {
        assert!(near(*got, e), "{:?} and should be {expected:?}", p.extent);
    }
}

fn error(f: &Fixture, def: &ViewDef) -> ViewError {
    View::resolve(&f.model(), def, &metric()).expect_err("it cannot be drawn")
}

#[test]
fn a_plan_looks_down_from_its_cut() {
    let mut h = house(turned(0.0));
    h.levels.push(DrawLevel {
        inst: LOFT,
        name: "loft".into(),
        elev: 2.7,
        cut: 0.9,
        storey: true,
    });
    // A datum is no storey, whatever its height.
    h.levels.push(DrawLevel {
        inst: InstId(92),
        name: "sill".into(),
        elev: 1.5,
        cut: 1.2,
        storey: false,
    });
    let plan = |level, cut| {
        let depth = None;
        ViewDef::new(VIEW, "p", ViewKind::Plan { level, cut, depth })
    };
    let ground = h.resolve(&plan(LEVEL, None));
    assert_eq!((ground.projection.x, ground.projection.y), (V3::X, V3::Y));
    // The level's own cut, with the normal to the viewer.
    assert_eq!(ground.projection.cut, Some(Plane { n: V3::Z, d: 1.2 }));
    assert_eq!(ground.above, Some(2.7));
    // The coordinates are the model's.
    assert_eq!(ground.project(V3::new(3.0, 4.0, 9.0)), v(3.0, 4.0));
    let loft = h.resolve(&plan(LOFT, None));
    let d = loft.projection.cut.unwrap().d;
    assert!((d - 3.6).abs() < 1e-12);
    assert_eq!(loft.above, None);
    // The plan's `cut` replaces the level's, and is a height above the level.
    let d = h.resolve(&plan(LOFT, Some(0.5))).projection.cut.unwrap().d;
    assert!((d - 3.2).abs() < 1e-12);
    // Both have one extent: the house and 2 m, and not the 30 m of ground.
    assert_extent(&ground.projection, (-2.0, -2.0), (10.0, 7.0));
    assert_eq!(ground.projection.extent, loft.projection.extent);
}

#[test]
fn an_elevation_shows_the_side_it_faces_with_the_viewers_right_on_the_right() {
    let h = house(turned(0.0));
    let site = ElevationSite::Profile;
    // (looking, x on paper, the house's corner on the left at its foot, the nearest point of the building)
    let cases = [
        ((0.0, 1.0), V3::X, (0.0, 8.0), 0.0),
        ((-1.0, 0.0), V3::Y, (0.0, 5.0), 8.0),
        ((0.0, -1.0), -V3::X, (-8.0, 0.0), 5.0),
        ((1.0, 0.0), -V3::Y, (-5.0, 0.0), 0.0),
    ];
    for (facing, x, (left, right), nearest) in cases {
        let view = h.resolve(&h.elevation(facing, site));
        let p = &view.projection;
        assert_eq!((p.x, p.y, p.cut), (x, V3::Z, None), "{facing:?}");
        // Not mirrored: x, y and the direction to the viewer are a right-handed frame.
        assert_eq!(p.x.cross(p.y).dot(V3::new(facing.0, facing.1, 0.0)), -1.0);
        // From the underside of the floor to the ridge, and 2 m.
        assert_extent(p, (left - 2.0, -2.25), (right + 2.0, 6.2));
        // The profile plane is square to the view, through the nearest point of the house.
        let profile = view.profile.unwrap();
        assert_eq!(profile.n, V3::new(-facing.0, -facing.1, 0.0));
        assert!((profile.d - nearest).abs() < 1e-6, "{facing:?}");
    }
    for site in [ElevationSite::Full, ElevationSite::None] {
        assert_eq!(h.resolve(&h.elevation((0.0, 1.0), site)).profile, None);
    }
    // The direction needs no particular length.
    let long = h.resolve(&h.elevation((0.0, 25.0), site));
    assert_eq!(long, h.resolve(&h.elevation((0.0, 1.0), site)));
}

#[test]
fn a_section_is_measured_from_the_left_end_of_its_line() {
    let h = house(turned(0.0));
    // Written either way round, a section that looks north has west on its left.
    for (from, to) in [((1.0, 3.0), (7.0, 3.0)), ((7.0, 3.0), (1.0, 3.0))] {
        let view = h.resolve(&h.section(from, to, (0.0, 1.0)));
        let p = &view.projection;
        assert_eq!((p.origin, p.x, p.y), (V3::new(1.0, 3.0, 0.0), V3::X, V3::Z));
        assert_eq!(
            p.cut,
            Some(Plane {
                n: -V3::Y + V3::ZERO,
                d: -3.0
            })
        );
        assert_eq!(view.project(V3::new(4.0, 9.0, 2.0)), v(3.0, 2.0));
        // The cut runs on to the extent at both ends, which is the house's and not the line's. North of y = 3 the roof is
        // 2.7 + 2 x 1.5 / 2.5 high at most: the ridge, at y = 2.5, is behind the viewer.
        assert_extent(p, (-3.0, -2.25), (9.0, 5.9));
    }
    let south = h.resolve(&h.section((1.0, 3.0), (7.0, 3.0), (0.0, -1.0)));
    let p = &south.projection;
    assert_eq!((p.origin, p.x), (V3::new(7.0, 3.0, 0.0), -V3::X));
    assert_eq!(south.project(V3::new(4.0, 9.0, 2.0)), v(3.0, 2.0));
    assert_extent(p, (-3.0, -2.25), (9.0, 6.2));
}

#[test]
fn a_section_looks_square_to_its_line_to_the_side_named() {
    let h = house(turned(0.0));
    // A line to the north-east, "facing north": the view is to the north-west.
    let view = h.resolve(&h.section((0.0, 0.0), (5.0, 5.0), (0.0, 1.0)));
    let n = view.projection.cut.unwrap().n;
    let half = 0.5f64.sqrt();
    assert!((n - V3::new(half, -half, 0.0)).length() < 1e-12);
    assert!((view.projection.x - V3::new(half, half, 0.0)).length() < 1e-12);
    let def = h.section((0.0, 0.0), (5.0, 0.0), (1.0, 0.0));
    assert_eq!(error(&h, &def), ViewError::AlongLine);
}

#[test]
fn a_section_is_framed_round_what_it_sees() {
    let h = house(turned(0.0));
    // From x = 3, looking east at 5 m of house; to a depth of 1 m the ridge still runs through all of it.
    let mut def = h.section((3.0, 2.5), (3.0, 4.0), (1.0, 0.0));
    // Looking east, north is on the left, and the line's left end is at y = 4.
    assert_extent(&h.resolve(&def).projection, (-3.0, -2.25), (6.0, 6.2));
    // Without the roof and the walls: the stair from x = 6, y = 1 to 2.08 and 0.72 high, seen from x = 3 but not to a
    // depth of 1 m, nor from x = 7.
    def.show = Selector::Block(STAIR);
    assert_extent(
        &h.resolve(&def).projection,
        (4.0 - 2.08 - 2.0, -2.0),
        (5.0, 2.72),
    );
    if let ViewKind::Section { depth, .. } = &mut def.kind {
        *depth = Some(1.0);
    }
    assert!(h.resolve(&def).projection.extent.is_empty());
    let mut behind = h.section((7.0, 2.5), (7.0, 4.0), (1.0, 0.0));
    behind.show = Selector::Block(STAIR);
    assert!(h.resolve(&behind).projection.extent.is_empty());
}

#[test]
fn the_extent_is_taken_from_the_building_and_not_from_the_site() {
    let mut h = house(turned(0.0));
    let site_plan = ViewDef::new(VIEW, "site_plan", ViewKind::SitePlan);
    let roof_plan = ViewDef::new(VIEW, "roof_plan", ViewKind::RoofPlan);
    assert_extent(&h.resolve(&roof_plan).projection, (-2.0, -2.0), (10.0, 7.0));
    // Without a lot, a site plan is of everything: the ground is 30 x 27 from (-11, -11).
    assert_extent(
        &h.resolve(&site_plan).projection,
        (-13.0, -13.0),
        (21.0, 18.0),
    );
    // With one, of the lot.
    h.lots = vec![(
        InstId(8),
        vec![v(-5.0, -4.0), v(12.0, -4.0), v(14.0, 9.0), v(-5.0, 9.0)],
    )];
    assert_extent(
        &h.resolve(&site_plan).projection,
        (-7.0, -6.0),
        (16.0, 11.0),
    );
    assert_extent(&h.resolve(&roof_plan).projection, (-2.0, -2.0), (10.0, 7.0));
    // A view of the ground alone is a view of the ground.
    let ground = ViewDef {
        show: Selector::Class("site".into()),
        ..roof_plan.clone()
    };
    assert_extent(&h.resolve(&ground).projection, (-13.0, -13.0), (21.0, 18.0));
    // A view of nothing has none.
    let nothing = ViewDef {
        show: Selector::Block(InstId(1000)),
        ..roof_plan
    };
    let view = h.resolve(&nothing);
    assert!(view.projection.extent.is_empty() && view.shown.is_empty());
    let empty = Fixture::empty(turned(0.0));
    assert!(empty
        .resolve(&empty.plan_at(1.0))
        .projection
        .extent
        .is_empty());
}

#[test]
fn a_stated_extent_is_read_in_the_views_coordinates() {
    let h = house(turned(0.0));
    let frame = path(&[(0.0, 0.0), (0.0, 3.0), (4.0, 3.0), (4.0, 0.0)]);
    let def = ViewDef {
        extent: Some(frame),
        ..h.section((2.0, 1.0), (6.0, 1.0), (0.0, 1.0))
    };
    // Given clockwise, it comes back counter-clockwise.
    let extent = h.resolve(&def).projection.extent;
    assert_eq!(extent.len(), 4);
    assert!((ring_area(&extent) - 12.0).abs() < 1e-5);
    // A path that crosses itself is `E-PATH`.
    let def = ViewDef {
        extent: Some(path(&[(0.0, 0.0), (4.0, 3.0), (4.0, 0.0), (0.0, 3.0)])),
        ..def
    };
    let crossed = matches!(
        error(&h, &def),
        ViewError::Extent(PathError::SelfIntersection { .. })
    );
    assert!(crossed);
}

#[test]
fn what_cannot_be_drawn_is_an_error() {
    let h = house(turned(0.0));
    let plan = |level, cut, depth| ViewDef::new(VIEW, "p", ViewKind::Plan { level, cut, depth });
    let section = |a, b, facing| h.section(a, b, facing);
    let scaled = |scale| ViewDef {
        scale: Some(scale),
        ..h.plan_at(1.2)
    };
    let cases = [
        (plan(InstId(7), None, None), ViewError::Level(InstId(7))),
        (plan(LEVEL, Some(f64::NAN), None), ViewError::Cut),
        (plan(LEVEL, None, Some(0.0)), ViewError::Depth),
        (plan(LEVEL, None, Some(f64::INFINITY)), ViewError::Depth),
        (section((1.0, 1.0), (1.0, 1.0), (0.0, 1.0)), ViewError::Line),
        (
            section((1.0, 1.0), (1.0005, 1.0), (0.0, 1.0)),
            ViewError::Line,
        ),
        (
            section((1.0, 1.0), (2.0, 1.0), (0.0, 0.0)),
            ViewError::Direction,
        ),
        (
            h.elevation((0.0, 0.0), ElevationSite::Full),
            ViewError::Direction,
        ),
        (scaled(0.0), ViewError::Scale),
        (scaled(-0.02), ViewError::Scale),
        (scaled(f64::NAN), ViewError::Scale),
    ];
    for (def, expected) in cases {
        assert_eq!(error(&h, &def), expected);
        assert_eq!(draw(&h.model(), &def, &metric()), Err(expected));
    }
}

#[test]
fn a_view_that_leaves_out_the_site_says_so() {
    let h = house(turned(0.0));
    let mut section = h.section((0.0, 1.0), (8.0, 1.0), (0.0, 1.0));
    assert!(h.resolve(&section).omitted.is_empty());
    if let ViewKind::Section { site, .. } = &mut section.kind {
        *site = false;
    }
    assert_eq!(h.resolve(&section).omitted, [GROUND]);
    let elevation = h.elevation((0.0, 1.0), ElevationSite::None);
    assert_eq!(h.resolve(&elevation).omitted, [GROUND]);
    let d = draw(&h.model(), &section, &metric()).unwrap();
    assert_eq!(
        (d.view, &*d.kind, &d.omitted[..]),
        (VIEW, "section", &[GROUND][..])
    );
}

#[test]
fn every_selector() {
    // A defined door in the shell: its frame is a part of it, and carries the solid.
    let (door, frame) = (InstId(20), InstId(21));
    let mut h = Fixture::empty(turned(0.0));
    h.insts.insert(SHELL, inst("wall", "wall"));
    h.insts.insert(door, inst("wall", "door"));
    h.insts.insert(frame, inst("solid", "object"));
    let d = h.insts.get_mut(&door).unwrap();
    d.kind = KindRef::Defined(orbit_core::RecordId(5));
    d.tags = vec!["egress".into()];
    h.insts.get_mut(&frame).unwrap().parent = Some(door);
    h.insts.get_mut(&frame).unwrap().storeys = vec![LOFT];
    let m: DrawModel = h.model();

    let kind = |k: &str| Selector::Kind(KindRef::Builtin(k.into()));
    let not = |s: Selector| Selector::Not(Arc::new(s));
    let both = |a: Selector, b: Selector| (Arc::new(a), Arc::new(b));
    let (wall_door_a, wall_door_b) = both(kind("wall"), Selector::Class("door".into()));
    // (selector, the shell, the frame)
    let cases = [
        (Selector::All, true, true),
        (kind("wall"), true, false),
        (kind("solid"), false, true),
        (
            Selector::Kind(KindRef::Defined(orbit_core::RecordId(5))),
            false,
            true,
        ),
        (Selector::Class("door".into()), false, true),
        (Selector::Tag("egress".into()), false, true),
        (Selector::Tag("stone".into()), false, false),
        (Selector::Storey(LEVEL), true, false),
        (Selector::Storey(LOFT), false, true),
        (Selector::Block(door), false, true),
        (Selector::Block(frame), false, true),
        (not(Selector::Block(door)), true, false),
        (
            Selector::Or(wall_door_a.clone(), wall_door_b.clone()),
            true,
            true,
        ),
        (Selector::And(wall_door_a, wall_door_b), false, false),
    ];
    for (by, shell, part) in cases {
        assert_eq!(m.selects(&by, SHELL), shell, "{by:?} and the shell");
        assert_eq!(m.selects(&by, frame), part, "{by:?} and the frame");
    }
    // An instance that the model does not describe is in `all` and in itself.
    assert!(m.selects(&Selector::All, InstId(77)));
    assert!(m.selects(&Selector::Block(InstId(77)), InstId(77)));
    assert!(!m.selects(&kind("wall"), InstId(77)));
}

#[test]
fn a_hidden_block_hides_its_parts_and_a_loop_of_parents_ends() {
    let mut h = Fixture::empty(turned(0.0));
    for i in 1..=3u128 {
        let mut part = inst("solid", "object");
        part.parent = Some(InstId(i % 3 + 1));
        h.insts.insert(InstId(i), part);
    }
    assert!(!h.model().is_hidden(InstId(1)));
    h.insts.get_mut(&InstId(3)).unwrap().hidden = true;
    assert!(h.model().is_hidden(InstId(1)));
}

#[test]
fn the_detail_of_every_scale() {
    // "`fine` at 1:25 and larger, `coarse` below 1:100, `medium` between"; and the two scales of a pair agree.
    let cases = [
        (1.0, "fine"),
        (20.0, "fine"),
        (24.0, "fine"),
        (25.0, "fine"),
        (26.0, "medium"),
        (48.0, "medium"),
        (50.0, "medium"),
        (75.0, "medium"),
        (96.0, "medium"),
        (100.0, "medium"),
        (101.0, "coarse"),
        (200.0, "coarse"),
        (240.0, "coarse"),
        (480.0, "coarse"),
        (500.0, "coarse"),
    ];
    for (ratio, expected) in cases {
        assert_eq!(detail(1.0 / ratio), expected, "1:{ratio}");
    }
    for (metric, imperial) in SCALES {
        assert_eq!(detail(metric), detail(imperial));
    }
}

#[test]
fn a_scale_has_a_neighbour_in_the_other_system() {
    // Paper to the foot: 1/2 in is 1:24, 1/4 in 1:48, 1/8 in 1:96; 1 in to 20 ft is 1:240 and to 40 ft 1:480.
    let inch_per_foot = |inches: f64| inches / 12.0;
    let pairs = [
        (20.0, inch_per_foot(0.5)),
        (50.0, inch_per_foot(0.25)),
        (100.0, inch_per_foot(0.125)),
        (200.0, 1.0 / (20.0 * 12.0)),
        (500.0, 1.0 / (40.0 * 12.0)),
    ];
    for (metric, imperial) in pairs {
        let metric = 1.0 / metric;
        assert!((scale_in(metric, UnitSystem::Imperial) - imperial).abs() < 1e-12);
        assert_eq!(scale_in(imperial, UnitSystem::Metric), metric);
        assert_eq!(scale_in(metric, UnitSystem::Metric), metric);
    }
    // "A scale with none is kept as its ratio."
    assert_eq!(scale_in(1.0 / 75.0, UnitSystem::Imperial), 1.0 / 75.0);
}

#[test]
fn a_view_without_a_scale_steps_until_it_fits() {
    let h = house(turned(0.0));
    let def = h.plan_at(1.2);
    assert_eq!(h.resolve(&def).scale, 1.0 / 50.0);
    let feet = View::resolve(&h.model(), &def, &units(UnitSystem::Imperial)).unwrap();
    assert_eq!(feet.scale, 1.0 / 48.0);
    let stated = ViewDef {
        scale: Some(1.0 / 75.0),
        ..def
    };
    assert_eq!(h.resolve(&stated).scale, 1.0 / 75.0);

    // 30 x 20 m is 600 x 400 mm at 1:50, 300 x 200 at 1:100, 150 x 100 at 1:200 and 60 x 40 at 1:500.
    let fit = |w: f64, h: f64| scale_to_fit(v(30.0, 20.0), v(w, h), UnitSystem::Metric);
    assert_eq!(fit(700.0, 500.0), Some(1.0 / 50.0));
    assert_eq!(fit(700.0, 399.0), Some(1.0 / 100.0));
    assert_eq!(fit(299.0, 399.0), Some(1.0 / 200.0));
    assert_eq!(fit(100.0, 100.0), Some(1.0 / 500.0));
    assert_eq!(fit(59.0, 100.0), None);
    let feet = scale_to_fit(v(30.0, 20.0), v(630.0, 500.0), UnitSystem::Imperial);
    assert_eq!(feet, Some(1.0 / 48.0), "625 x 417 mm");
}

#[test]
fn the_default_views() {
    let mut h = house(turned(0.0));
    h.levels.insert(
        0,
        DrawLevel {
            inst: LOFT,
            name: "loft".into(),
            elev: 2.7,
            cut: 1.2,
            storey: true,
        },
    );
    h.levels.push(DrawLevel {
        inst: InstId(92),
        name: "sill".into(),
        elev: 0.9,
        cut: 1.2,
        storey: false,
    });
    let views = default_views(&h.model(), |name| InstId(name.len() as u128));
    let names: Vec<&str> = views.iter().map(|d| &*d.name).collect();
    let expected = [
        "plan_ground",
        "plan_loft",
        "roof_plan",
        "elevation_south",
        "elevation_east",
        "elevation_north",
        "elevation_west",
        "section_a",
        "section_b",
        "site_plan",
    ];
    assert_eq!(names, expected);
    assert_eq!(views[0].inst, InstId(11));
    let of = |name: &str| &views.iter().find(|d| &*d.name == name).unwrap().kind;
    // "Named by the plan side it shows": the south side is seen looking north.
    assert!(
        matches!(of("elevation_south"), ViewKind::Elevation { facing, .. } if *facing == v(0.0, 1.0))
    );
    assert!(
        matches!(of("elevation_east"), ViewKind::Elevation { facing, .. } if *facing == v(-1.0, 0.0))
    );
    // Through the centre of the building's bounds, (4, 2.5), and not of the ground's.
    let line = |name: &str| match of(name) {
        ViewKind::Section {
            from, to, facing, ..
        } => (*from, *to, *facing),
        other => panic!("{other:?}"),
    };
    let (from, to, facing) = line("section_a");
    assert!(near(from, v(0.0, 2.5)) && near(to, v(8.0, 2.5)) && facing == v(0.0, 1.0));
    let (from, to, facing) = line("section_b");
    assert!(near(from, v(4.0, 0.0)) && near(to, v(4.0, 5.0)) && facing == v(-1.0, 0.0));
    // Each can be drawn.
    for def in &views {
        assert!(draw(&h.model(), def, &metric()).is_ok(), "{}", def.name);
    }

    // Without terrain there is no site plan, and with a lot there is.
    h.insts.remove(&GROUND);
    let count = |h: &Fixture| default_views(&h.model(), |_| VIEW).len();
    assert_eq!(count(&h), 9);
    h.lots
        .push((InstId(8), vec![v(0.0, 0.0), v(9.0, 0.0), v(9.0, 9.0)]));
    assert_eq!(count(&h), 10);
    // A model of nothing has no centre to cut through.
    assert_eq!(count(&Fixture::empty(turned(0.0))), 1 + 1 + 4);
}

#[test]
fn a_declared_view_replaces_the_default_of_its_name_and_the_others_are_added() {
    let h = house(turned(0.0));
    let defaults = default_views(&h.model(), |_| VIEW);
    let mine = |name: &str| ViewDef::new(InstId(7), name, ViewKind::RoofPlan);
    let set = view_set(defaults.clone(), vec![mine("detail"), mine("section_a")]);
    assert_eq!(set.len(), defaults.len() + 1);
    for (a, b) in defaults.iter().zip(&set) {
        assert_eq!(a.name, b.name);
        assert_eq!(b.inst == InstId(7), &*a.name == "section_a");
    }
    assert_eq!(set.last(), Some(&mine("detail")));
}
