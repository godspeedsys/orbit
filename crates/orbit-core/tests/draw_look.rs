//! Writes drawings of the fixtures to look at: `ORBIT_LOOK=dir cargo test -p orbit-core --test draw_look -- --ignored`.

mod draw_util;

use draw_util::*;
use orbit_base::draw::*;
use orbit_core::draw::svg;
use orbit_core::draw::view::*;
use orbit_core::num::V2;

#[test]
#[ignore]
fn write_the_sheets() {
    let dir = std::env::var_os("ORBIT_LOOK").expect("ORBIT_LOOK names a directory");
    for (turn, h) in [0.0, 30.0].map(|t| (t, house(turned(t)))) {
        for (name, def) in [
            ("plan", h.plan_at(1.2)),
            ("loft", h.plan_at(3.0)),
            ("section", h.section((2.5, 0.0), (2.5, 5.0), (-1.0, 0.0))),
            ("long", h.section((0.0, 1.5), (8.0, 1.5), (0.0, 1.0))),
            ("south", h.elevation((0.0, 1.0), ElevationSite::Profile)),
            ("east", h.elevation((-1.0, 0.0), ElevationSite::Profile)),
            ("north", h.elevation((0.0, -1.0), ElevationSite::Profile)),
            ("roof", ViewDef::new(VIEW, "roof_plan", ViewKind::RoofPlan)),
        ] {
            let d = drawing(&h, &def);
            let name = format!("{name}_{turn}");
            println!("{name}\n{}", dump(&d));
            let sheet = Sheet {
                name: "a101".into(),
                size: "A3".into(),
                size_mm: V2::new(420.0, 297.0),
                placed: vec![(d, V2::new(20.0, 40.0))],
                tables: Vec::new(),
                title: TitleBlock::default(),
                index: Vec::new(),
            };
            let path = std::path::Path::new(&dir).join(format!("{name}.svg"));
            std::fs::write(path, svg::write(&sheet)).expect("the directory can be written");
        }
    }
}

/// The whole set of the house, in both unit systems.
#[test]
#[ignore]
fn write_the_set() {
    use orbit_core::draw::{schedule::default_schedules, sheet};
    let dir = std::env::var_os("ORBIT_LOOK").expect("ORBIT_LOOK names a directory");
    for (name, turn, units) in [
        ("metric", 0.0, metric()),
        ("imperial", 0.0, imperial()),
        ("turned", 30.0, metric()),
    ] {
        let h = home(turn);
        let model = h.model();
        let set = sheet::SetDef {
            views: default_views(&model, named),
            schedules: default_schedules(&model, named),
            sheets: Vec::new(),
            automatic: true,
        };
        let issue = sheet::issue(&model, &set, &[], &units);
        println!("{:#?}", issue.diags);
        for s in &issue.sheets {
            let path = std::path::Path::new(&dir).join(format!("{name}_{}.svg", s.name));
            std::fs::write(path, svg::write(s)).expect("the directory can be written");
        }
    }
}

/// Plans of plain walls with their dimensions, a sheet of each.
#[test]
#[ignore]
fn write_the_plans() {
    use orbit_core::draw::{notes::annotated, sheet};
    use orbit_core::num::V2;
    let dir = std::env::var_os("ORBIT_LOOK").expect("ORBIT_LOOK names a directory");
    for (name, h) in [
        ("l", l_plan(turned(0.0))),
        ("u", u_plan(turned(20.0))),
        ("pinwheel", pinwheel(turned(0.0))),
    ] {
        let model = h.model();
        let def = h.plan_at(1.2);
        let made = annotated(&model, &def, &[], &Default::default(), &metric()).expect("a plan");
        let room = orbit_core::draw::notes::paper_box(&made.drawing);
        let page = orbit_base::draw::Sheet {
            name: name.into(),
            size: "A2".into(),
            size_mm: sheet::Size::named("A2").expect("a size").mm(),
            placed: vec![(made.drawing, V2::new(20.0, 20.0) - room.min)],
            tables: Vec::new(),
            title: Default::default(),
            index: Vec::new(),
        };
        let path = std::path::Path::new(&dir).join(format!("plan_{name}.svg"));
        std::fs::write(path, svg::write(&page)).expect("the directory can be written");
    }
}

/// The set of the house on a lot, with dimensions of its author's and details, each a view with an extent of its own.
#[test]
#[ignore]
fn write_the_details() {
    use orbit_core::draw::source::{DimEnd, DimOn, DimSide, DrawDim, DrawModel, EndForm};
    use orbit_core::draw::{schedule::default_schedules, sheet};
    use orbit_core::num::V3;
    use orbit_core::InstId;
    let dir = std::env::var_os("ORBIT_LOOK").expect("ORBIT_LOOK names a directory");
    let mut h = home(0.0);
    let lot = InstId(600);
    let corners = [(-6.0, -5.0), (14.0, -5.0), (16.0, 11.0), (-6.0, 11.0)];
    h.lots = vec![(lot, corners.map(|(x, y)| V2::new(x, y)).into())];
    let own = |on: DimOn, side: DimSide, axis: Option<V3>, ends: &[(f64, f64, f64)]| DrawDim {
        inst: InstId(500),
        ends: ends
            .iter()
            .map(|(x, y, z)| DimEnd {
                at: V3::new(*x, *y, *z),
                form: EndForm::Point,
                owner: SHELL,
                datum: None,
            })
            .collect(),
        axis,
        offset_mm: 15.0,
        side,
        on,
    };
    let level = DimOn::Level(LEVEL);
    let wall = [
        (0.3, 1.0, 0.0),
        (1.9, 1.0, 0.0),
        (5.0, 1.0, 0.0),
        (6.0, 1.0, 0.0),
    ];
    let model = DrawModel {
        setbacks: [(lot, 3.0)].into(),
        dims: vec![
            own(level, DimSide::Left, None, &wall),
            own(
                level,
                DimSide::Left,
                None,
                &[(0.3, 0.3, 0.0), (5.0, 4.7, 0.0)],
            ),
            own(
                DimOn::View(named("section_b")),
                DimSide::Right,
                Some(V3::Z),
                &[(2.0, 5.0, 0.0), (2.0, 5.0, 2.7), (2.0, 2.5, 4.2)],
            ),
        ],
        ..h.model()
    };
    let mut views = default_views(&model, named);
    let mut sheets = Vec::new();
    let north = (0.0, 1.0);
    let along = h.section((0.0, 2.5), (8.0, 2.5), north);
    for (i, (view, lo, hi)) in [
        (h.plan_at(1.2), (-0.5, -0.5), (1.5, 1.0)),
        (h.plan_at(1.2), (3.0, 2.0), (5.5, 3.5)),
        (along.clone(), (-0.5, -0.5), (1.5, 1.0)),
        (along, (3.0, 2.4), (5.5, 4.4)),
        (
            h.elevation(north, ElevationSite::Profile),
            (-0.5, 1.5),
            (2.5, 3.0),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let view = ViewDef {
            inst: InstId(300 + i as u128),
            name: format!("detail_{}", i + 1).into(),
            extent: Some(path(&[lo, (hi.0, lo.1), hi, (lo.0, hi.1)])),
            scale: Some(0.1),
            ..view
        };
        sheets.push(view.inst);
        views.push(view);
    }
    let own = sheet::SheetDef {
        inst: InstId(400),
        name: "a001".into(),
        size: Some("A0".into()),
        size_alt: None,
        scale: None,
        entries: sheets
            .iter()
            .map(|i| sheet::Entry { of: *i, at: None })
            .collect(),
        title: Some("Details".into()),
    };
    let set = sheet::SetDef {
        views,
        schedules: default_schedules(&model, named),
        sheets: vec![own],
        automatic: true,
    };
    let issue = sheet::issue(&model, &set, &[], &metric());
    println!("{:#?}", issue.diags);
    for s in &issue.sheets {
        let path = std::path::Path::new(&dir).join(format!("details_{}.svg", s.name));
        std::fs::write(path, svg::write(s)).expect("the directory can be written");
    }
}
