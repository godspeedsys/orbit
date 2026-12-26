//! Author dimensions (13.7), and what is drawn of the ground that is no solid: the lot of a site plan and the line at
//! `document.ground` (13.2, 13.5). Expected numbers are worked out from the sizes in `draw_util`; at 1:50 a metre is 20 mm.

mod draw_util;

use draw_util::*;
use orbit_base::draw::{Drawing, Feature, Pen, Prim2};
use orbit_base::units::UnitPolicy;
use orbit_core::diag::{codes, Severity};
use orbit_core::draw::notes::{annotated, Annotated};
use orbit_core::draw::sheet::{issue, SetDef};
use orbit_core::draw::source::{DimEnd, DimOn, DimSide, DrawDim, DrawModel, EndForm};
use orbit_core::draw::svg::{dims_on_paper, text_width_mm, TEXT_MM};
use orbit_core::draw::view::{ElevationSite, ViewDef, ViewKind};
use orbit_core::num::{Frame, T_IN, V2, V3};
use orbit_core::InstId;
use proptest::prelude::*;

const OWN: InstId = InstId(500);
const LOT: InstId = InstId(600);

type P = (f64, f64, f64);

fn world(h: &Fixture, p: P) -> V3 {
    h.frame.point(V3::new(p.0, p.1, p.2))
}

fn point(h: &Fixture, p: P) -> DimEnd {
    DimEnd {
        at: world(h, p),
        form: EndForm::Point,
        owner: SHELL,
        datum: None,
    }
}

fn face(h: &Fixture, p: P, normal: P, owner: InstId) -> DimEnd {
    DimEnd {
        form: EndForm::Face(h.frame.vector(V3::new(normal.0, normal.1, normal.2))),
        owner,
        ..point(h, p)
    }
}

/// On the plan of the ground floor, 10 mm to the right.
fn dim(ends: Vec<DimEnd>, axis: Option<V3>) -> DrawDim {
    DrawDim {
        inst: OWN,
        ends,
        axis,
        offset_mm: 10.0,
        side: DimSide::Right,
        on: DimOn::Level(LEVEL),
    }
}

fn made(h: &Fixture, def: &ViewDef, dims: Vec<DrawDim>, units: &UnitPolicy) -> Annotated {
    let model = DrawModel { dims, ..h.model() };
    annotated(&model, def, &[], &Default::default(), units).expect("a view")
}

#[derive(Clone, Debug)]
struct Read {
    a: V2,
    b: V2,
    ends: (Feature, Feature),
    axis: V3,
    line: f64,
    text: String,
    quanta: i64,
    chain: Option<(u32, u32, Option<u32>)>,
    index: u32,
}

/// The dimensions of one source.
fn read(d: &Drawing, of: InstId) -> Vec<Read> {
    let all = d.prims.iter().zip(0..).filter_map(|(p, index)| match p {
        Prim2::Dim {
            a,
            b,
            ends,
            axis,
            line,
            values,
            chain,
            src,
        } if *src == of => Some(Read {
            a: *a,
            b: *b,
            ends: ends.clone(),
            axis: *axis,
            line: *line,
            text: values[0].text.clone(),
            quanta: values[0].quanta,
            chain: *chain,
            index,
        }),
        _ => None,
    });
    all.collect()
}

fn only(h: &Fixture, def: &ViewDef, d: DrawDim) -> Read {
    let made = made(h, def, vec![d], &metric());
    assert_eq!(made.undrawn, []);
    let found = read(&made.drawing, OWN);
    assert_eq!(found.len(), 1, "{found:?}");
    found[0].clone()
}

fn is_face(f: &Feature) -> bool {
    matches!(f, Feature::Face(_))
}

// ---- dimension from A to B ----

/// "`aligned` (the default for two points: the distance between them), `x`, `y`": and the side of the direction of
/// measurement on which the line is, `offset` away on paper from the geometry.
#[test]
fn between_two_points() {
    for turn in [0.0, 30.0] {
        let h = home(turn);
        let plan = h.plan_at(1.2);
        let (sw, ne) = ((0.0, 0.0, 0.0), (8.0, 5.0, 0.0));
        let (x, y) = (h.frame.x, h.frame.y);
        // The root of 89 is 9.43398. Right of the way along x is south, along y east; the line is clear of both ends, so
        // from the end that lies farther in it is 5 m or 8 m more, 100 or 160 mm.
        let rows = [
            (sw, ne, None, DimSide::Right, "9434", -10.0),
            (sw, ne, None, DimSide::Left, "9434", 10.0),
            (sw, ne, Some(x), DimSide::Right, "8000", -10.0),
            (sw, ne, Some(x), DimSide::Left, "8000", 110.0),
            (sw, ne, Some(y), DimSide::Right, "5000", -170.0),
            (sw, ne, Some(y), DimSide::Left, "5000", 10.0),
            // The other way round the right is the north, and the way the axis is written does not matter.
            (ne, sw, Some(x), DimSide::Right, "8000", -10.0),
            (ne, sw, Some(-x), DimSide::Left, "8000", 110.0),
        ];
        for (from, to, axis, side, text, line) in rows {
            let d = DrawDim {
                side,
                ..dim(vec![point(&h, from), point(&h, to)], axis)
            };
            let got = only(&h, &plan, d);
            let what = format!("{from:?} {axis:?} {side:?} turned {turn}");
            assert_eq!(got.text, text, "{what}");
            assert!((got.line - line).abs() < 0.01, "{what}: {}", got.line);
            assert_eq!(got.chain, None);
            // "Turned to point from a to b."
            assert!((got.b - got.a).dot(got.axis.xy()) > 0.0);
            close((got.a - h.plan(from.0, from.1)).length(), 0.0, &what);
            close((got.b - h.plan(to.0, to.1)).length(), 0.0, &what);
            // Along an axis of the walls the corner is on a face square to it; along the diagonal it is a vertex.
            assert_eq!(
                (is_face(&got.ends.0), is_face(&got.ends.1)),
                (axis.is_some(), axis.is_some())
            );
            assert!(axis.is_some() || matches!(got.ends.0, Feature::Vertex(..)));
        }
    }
}

/// "When an end is an edge or a face, the default is the perpendicular distance to it."
#[test]
fn square_to_an_edge_or_a_face() {
    for turn in [0.0, 30.0] {
        let h = home(turn);
        let plan = h.plan_at(1.2);
        let west_inside = face(&h, (0.3, 2.5, 1.35), (1.0, 0.0, 0.0), SHELL);
        // The middle of the partition is in its doorway: y from 2 to 2.8, up to 2.1.
        let partition = face(&h, (5.0, 2.5, 1.35), (-1.0, 0.0, 0.0), PARTITION);
        let got = only(&h, &plan, dim(vec![west_inside.clone(), partition], None));
        assert_eq!(got.text, "4700");
        assert!(
            is_face(&got.ends.0) && is_face(&got.ends.1),
            "{:?}",
            got.ends
        );

        // From a corner, or from a jamb of the front door, to that face.
        for (p, text) in [((0.0, 0.0, 0.0), "300"), ((1.9, 0.0, 0.0), "1600")] {
            for ends in [
                vec![point(&h, p), west_inside.clone()],
                vec![west_inside.clone(), point(&h, p)],
            ] {
                assert_eq!(only(&h, &plan, dim(ends, None)).text, text);
            }
        }
        // To an edge along the west side: the distance to its line, however far along it the point is.
        let edge = DimEnd {
            form: EndForm::Edge(h.frame.y),
            ..point(&h, (0.0, 2.5, 0.0))
        };
        let got = only(&h, &plan, dim(vec![edge, point(&h, (1.0, 0.0, 0.0))], None));
        assert_eq!(got.text, "1000");
    }
}

/// "An anchor maps to … `Nominal` otherwise; levels, lot lines, boundaries and room outlines map to `Datum` and `Line`."
#[test]
fn ends_that_are_no_solid() {
    let h = home(0.0);
    let plan = h.plan_at(1.2);
    let centre = point(&h, (1.45, 0.15, 0.0));
    let corner = DimEnd {
        datum: Some(Feature::Line(1, 2)),
        ..point(&h, (0.0, -1.0, 0.0))
    };
    let got = only(&h, &plan, dim(vec![corner, centre.clone()], Some(V3::X)));
    assert_eq!(got.text, "1450");
    assert_eq!(
        got.ends,
        (Feature::Line(1, 2), Feature::Nominal(centre.at, SHELL))
    );
}

/// "A `z` dimension belongs to an elevation or section": the example of 13.7, the clear height of a storey.
#[test]
fn a_height_is_dimensioned_on_a_section() {
    let h = home(0.0);
    let section = h.section((2.5, 0.0), (2.5, 5.0), (-1.0, 0.0));
    let height = DrawDim {
        on: DimOn::View(VIEW),
        ..dim(
            vec![
                face(&h, (1.5, 2.5, 0.0), (0.0, 0.0, 1.0), FLOOR),
                face(&h, (1.5, 2.5, 2.7), (0.0, 0.0, -1.0), ROOF),
            ],
            Some(V3::Z),
        )
    };
    let got = only(&h, &section, height.clone());
    assert_eq!(got.text, "2700");
    assert_eq!(got.axis, V3::Z);
    // Right of up is right.
    assert!(got.line < 0.0);
    // On a plan it cannot be drawn, and that is said.
    let made = made(&h, &h.plan_at(1.2), vec![height], &metric());
    assert_eq!(made.undrawn, [OWN]);
    assert!(read(&made.drawing, OWN).is_empty());
}

/// The marks of the levels stand clear of a dimension at the side of an elevation.
#[test]
fn marks_stand_beyond_a_height() {
    let h = home(0.0);
    let south = h.elevation((0.0, 1.0), ElevationSite::Profile);
    let height = DrawDim {
        on: DimOn::View(VIEW),
        offset_mm: 15.0,
        ..dim(
            vec![point(&h, (8.0, 0.0, 0.0)), point(&h, (8.0, 0.0, 2.7))],
            Some(V3::Z),
        )
    };
    let made = made(&h, &south, vec![height], &metric());
    let marks: Vec<f64> = made
        .drawing
        .prims
        .iter()
        .filter_map(|p| match p {
            Prim2::Mark { at, .. } => Some(at.x),
            _ => None,
        })
        .collect();
    // 15 mm to the line and 8 mm on: more than 0.46 m from the wall at x = 8.
    assert_eq!(marks.len(), 3);
    assert!(marks.iter().all(|x| *x > 8.46), "{marks:?}");
}

// ---- dimension through [a, b, c] ----

/// "One chain through the listed anchors, with an overall, closed by the rule above."
#[test]
fn a_chain_through_the_front_wall() {
    let h = home(0.0);
    let plan = h.plan_at(1.2);
    let ends = |xs: &[f64]| {
        xs.iter()
            .map(|x| point(&h, (*x, 0.0, 0.0)))
            .collect::<Vec<_>>()
    };
    // Sixteenths of an inch: 1 m is 629.92, 0.9 m is 566.93, 6.1 m is 3842.52 and 8 m is 5039.37; 630 + 567 + 3843 is one
    // too many, and the last wall was rounded up furthest.
    let rows = [
        (metric(), vec![1000, 900, 6100], 8000),
        (imperial(), vec![630, 567, 3842], 5039),
    ];
    for (units, members, total) in rows {
        for order in [[0.0, 1.0, 1.9, 8.0], [0.0, 1.9, 1.0, 8.0]] {
            let d = dim(ends(&order), None);
            let made = made(&h, &plan, vec![d], &units);
            let all = read(&made.drawing, OWN);
            let (overall, chain) = all.split_first().expect("dimensions");
            assert_eq!((overall.quanta, overall.chain), (total, None));
            let got: Vec<i64> = chain.iter().map(|d| d.quanta).collect();
            assert_eq!(got, members);
            // The chain is where the author put it, and its overall a tier further out.
            assert!((overall.line + 18.0).abs() < 0.01);
            let id = chain[0].chain.expect("a chain").0;
            for (i, d) in chain.iter().enumerate() {
                assert!((d.line + 10.0).abs() < 0.01);
                assert_eq!(d.chain, Some((id, i as u32, Some(overall.index))));
            }
            // No automatic chain has its number.
            for d in read(&made.drawing, VIEW) {
                assert!(d.chain.is_none_or(|c| c.0 != id));
            }
        }
    }
}

/// An end that is out of line with the others is measured to along the axis.
#[test]
fn a_chain_clears_the_end_that_is_farthest_out() {
    let h = home(0.0);
    let ends = [(0.0, 5.0, 0.0), (5.0, 0.3, 0.0), (8.0, 0.0, 0.0)];
    let d = dim(ends.map(|p| point(&h, p)).into(), Some(V3::X));
    let made = made(&h, &h.plan_at(1.2), vec![d], &metric());
    let all = read(&made.drawing, OWN);
    let texts: Vec<&str> = all.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(texts, ["8000", "5000", "3000"]);
    // One line, 10 mm south of the wall: 110 mm from the first end and 16 from the second.
    let lines: Vec<f64> = all.iter().map(|d| (d.line * 10.0).round() / 10.0).collect();
    assert_eq!(lines, [-118.0, -110.0, -16.0]);
}

// ---- Where it is shown ----

#[test]
fn a_dimension_is_on_the_plans_of_its_level_or_on_its_view() {
    let h = home(0.0);
    let ends = vec![point(&h, (0.0, 0.0, 0.0)), point(&h, (8.0, 0.0, 0.0))];
    let roof = ViewDef::new(InstId(98), "roof_plan", ViewKind::RoofPlan);
    let rows = [
        (DimOn::Level(LEVEL), 1, 0),
        (DimOn::Level(LOFT), 0, 0),
        (DimOn::View(VIEW), 1, 0),
        (DimOn::View(InstId(98)), 0, 1),
    ];
    for (on, on_plan, on_roof) in rows {
        let d = DrawDim {
            on,
            ..dim(ends.clone(), None)
        };
        for (def, count) in [(&h.plan_at(1.2), on_plan), (&roof, on_roof)] {
            let made = made(&h, def, vec![d.clone()], &metric());
            assert_eq!(read(&made.drawing, OWN).len(), count, "{on:?} {}", def.name);
            assert_eq!(made.undrawn, []);
        }
    }
    // `dims: none` is of the automatic ones.
    let bare = ViewDef {
        dims: false,
        ..h.plan_at(1.2)
    };
    let made = made(&h, &bare, vec![dim(ends, None)], &metric());
    let all = made
        .drawing
        .prims
        .iter()
        .filter(|p| matches!(p, Prim2::Dim { .. }));
    assert_eq!(all.count(), 1);
}

/// "Nothing is drawn outside" an extent (13.2). A detail leaves out what is said of its level, and one that is said of the
/// detail itself is reported.
#[test]
fn a_dimension_beyond_the_extent() {
    let h = home(0.0);
    let detail = ViewDef {
        extent: Some(path(&[(-0.5, -0.5), (2.5, -0.5), (2.5, 1.0), (-0.5, 1.0)])),
        ..h.plan_at(1.2)
    };
    for (to, on, drawn, undrawn) in [
        (1.9, DimOn::Level(LEVEL), 1, 0),
        (8.0, DimOn::Level(LEVEL), 0, 0),
        (1.9, DimOn::View(VIEW), 1, 0),
        (8.0, DimOn::View(VIEW), 0, 1),
    ] {
        let d = DrawDim {
            on,
            ..dim(
                vec![point(&h, (0.0, 0.0, 0.0)), point(&h, (to, 0.0, 0.0))],
                None,
            )
        };
        let made = made(&h, &detail, vec![d], &metric());
        assert_eq!(read(&made.drawing, OWN).len(), drawn);
        assert_eq!(made.undrawn.len(), undrawn);
    }
}

/// Ends at one place, or numbers that are none: no dimension, and an error that names it.
#[test]
fn e_range_of_a_dimension_that_measures_nothing() {
    let mut h = home(0.0);
    h.bodiless(OWN, "gap", "dimension", "annotation");
    let p = (1.0, 0.0, 0.0);
    let rows = [
        dim(vec![point(&h, p), point(&h, p)], None),
        dim(vec![point(&h, p), point(&h, (1.0, 5.0, 0.0))], Some(V3::X)),
        dim(vec![point(&h, p), point(&h, (f64::NAN, 5.0, 0.0))], None),
        dim(
            vec![point(&h, p), point(&h, (4.0, 5.0, 0.0))],
            Some(V3::ZERO),
        ),
        dim(vec![point(&h, p)], None),
        dim(Vec::new(), None),
    ];
    for d in rows {
        let set = SetDef {
            views: vec![h.plan_at(1.2)],
            automatic: true,
            ..SetDef::default()
        };
        let model = DrawModel {
            dims: vec![d.clone()],
            ..h.model()
        };
        let made = issue(&model, &set, &[], &metric());
        assert_eq!(made.sheets.len(), 1);
        assert_eq!(made.diags.len(), 1, "{d:?}");
        let said = &made.diags[0];
        assert_eq!(
            (said.code, said.severity),
            (codes::E_RANGE, Severity::Error)
        );
        assert_eq!(said.subject, Some(OWN));
        assert!(said.message.contains("gap") && said.message.contains("Ground plan"));
    }
}

// ---- What it locates ----

/// "An author dimension locates like any other and silences" `W-DIM-UNLOCATED`: a wall oblique to both axes.
#[test]
fn a_dimension_silences_w_dim_unlocated() {
    let mut h = walls(
        Frame::WORLD,
        &[
            (1, [0.0, 0.0, 6.0, 0.3]),
            (2, [5.7, 0.3, 6.0, 5.0]),
            (3, [0.0, 4.7, 5.7, 5.0]),
            (4, [0.0, 0.3, 0.3, 4.7]),
        ],
        &[],
    );
    let slanted = Frame {
        origin: V3::new(2.0, 2.0, 0.0),
        ..turned(40.0)
    };
    let skew = InstId(40);
    let wall = block(&slanted, [0.0, 0.0, 0.0], [2.0, 0.1, 2.7]);
    h.add(skew, "wall", "wall", vec![(wall, BRICK)]);
    let plan = h.plan_at(1.2);
    assert_eq!(made(&h, &plan, vec![], &metric()).unlocated, [skew]);
    let side = DimEnd {
        at: slanted.point(V3::new(1.0, 0.0, 1.35)),
        form: EndForm::Face(-slanted.y),
        owner: skew,
        datum: None,
    };
    // From the inside corner (0.3, 0.3) square to the wall through (2, 2): 1.7 (cos 40 - sin 40) = 0.2095.
    let d = dim(vec![point(&h, (0.3, 0.3, 0.0)), side], None);
    let made = made(&h, &plan, vec![d], &metric());
    assert_eq!(made.unlocated, []);
    assert_eq!(read(&made.drawing, OWN)[0].text, "210");
}

/// What the author located, the coverage pass does not: the partition is dimensioned once.
#[test]
fn the_coverage_pass_leaves_out_what_the_author_located() {
    let h = home(0.0);
    let plan = h.plan_at(1.2);
    let texts = |dims: Vec<DrawDim>| -> Vec<String> {
        let made = made(&h, &plan, dims, &metric());
        assert_eq!(made.unlocated, []);
        read(&made.drawing, VIEW)
            .into_iter()
            .map(|d| d.text)
            .collect()
    };
    let chain = ["4700", "100", "2600"];
    let has = |all: &[String], t: &str| all.iter().any(|a| a == t);
    let automatic = texts(vec![]);
    assert!(chain.iter().all(|t| has(&automatic, t)));
    let across = dim(
        vec![
            face(&h, (0.3, 2.5, 1.35), (1.0, 0.0, 0.0), SHELL),
            face(&h, (5.0, 2.5, 1.35), (-1.0, 0.0, 0.0), PARTITION),
        ],
        None,
    );
    let rest = texts(vec![across]);
    assert!(!chain.iter().any(|t| has(&rest, t)), "{rest:?}");
    // The door in the partition is on the other axis, and still has its own.
    assert!(has(&rest, "800"));
    // One that ends on its jambs has it too.
    let along = dim(
        vec![point(&h, (5.0, 2.0, 0.0)), point(&h, (5.0, 2.8, 0.0))],
        None,
    );
    assert!(!has(&texts(vec![along]), "800"));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, failure_persistence: None, ..ProptestConfig::default() })]

    /// 13.10: a dimension is within half a quantum of what it measures (and `T_IN` where it ends on a vertex), a member of a
    /// chain within one, a chain sums to its overall, and the witness points are where the ends are.
    #[test]
    fn what_is_printed_is_what_is_measured(
        picks in prop::collection::vec(0usize..12, 2..7),
        turn in 0.0f64..360.0,
        along in 0usize..3,
        is_metric in any::<bool>(),
    ) {
        let h = home(turn);
        // Corners of the house, jambs, corners of the stair, and points in the open.
        let points = [
            (0.0, 0.0), (8.0, 0.0), (8.0, 5.0), (0.0, 5.0), (0.3, 0.3), (7.7, 4.7),
            (1.0, 0.0), (1.9, 0.3), (5.1, 2.8), (6.9, 1.27), (3.3333, 2.7182), (0.01, 4.123),
        ];
        let axis = [None, Some(h.frame.x), Some(h.frame.y)][along];
        let ends = picks.iter().map(|i| point(&h, (points[*i].0, points[*i].1, 0.0)));
        let units = if is_metric { metric() } else { imperial() };
        let q = units.primary.quantum();
        let made = made(&h, &h.plan_at(1.2), vec![dim(ends.collect(), axis)], &units);
        let all = read(&made.drawing, OWN);
        prop_assert_eq!(all.is_empty(), !made.undrawn.is_empty());
        for d in &all {
            let truth = (d.b - d.a).dot(d.axis.xy());
            let off = (d.quanta as f64 * q - truth).abs();
            let room = if d.chain.is_some() { q } else { q / 2.0 };
            prop_assert!(off <= room + T_IN, "{} for {}", d.text, truth);
            for p in [d.a, d.b] {
                let near = picks.iter().map(|i| (h.plan(points[*i].0, points[*i].1) - p).length());
                prop_assert!(near.fold(f64::MAX, f64::min) < 1e-4);
            }
        }
        if let Some((overall, chain)) = all.split_first() {
            if !chain.is_empty() {
                prop_assert_eq!(chain.iter().map(|d| d.quanta).sum::<i64>(), overall.quanta);
            }
        }
    }
}

// ---- The lot (8.4, 13.2) ----

fn site_plan() -> ViewDef {
    ViewDef::new(VIEW, "site_plan", ViewKind::SitePlan)
}

fn lines_of(d: &Drawing, of: InstId, with: Pen) -> Vec<(Vec<V2>, bool)> {
    let all = d.prims.iter().filter_map(|p| match p {
        Prim2::Polyline {
            pts,
            closed,
            pen,
            src,
        } if *src == of && *pen == with => Some((pts.clone(), *closed)),
        _ => None,
    });
    all.collect()
}

/// "The `lot` boundary and setback with their dimensions": 20 by 16 m with a setback of 3 m, so 14 by 10 inside it.
#[test]
fn a_lot_is_drawn_with_its_setback_and_dimensioned() {
    let around = [(-6.0, -5.0), (14.0, -5.0), (14.0, 11.0), (-6.0, 11.0)];
    let clockwise = [(-6.0, 11.0), (14.0, 11.0), (14.0, -5.0), (-6.0, -5.0)];
    for outline in [around, clockwise] {
        let mut h = home(0.0);
        h.bodiless(LOT, "lot", "lot", "annotation");
        h.lots = vec![(LOT, outline.map(|(x, y)| V2::new(x, y)).into())];
        let model = DrawModel {
            setbacks: [(LOT, 3.0)].into(),
            ..h.model()
        };
        let made = |def: &ViewDef| {
            let made = annotated(&model, def, &[], &Default::default(), &metric());
            made.expect("a view").drawing
        };
        let d = made(&site_plan());
        let (boundary, setback) = (
            lines_of(&d, LOT, Pen::Center),
            lines_of(&d, LOT, Pen::Hidden),
        );
        assert_eq!((boundary.len(), setback.len()), (1, 1));
        assert!(boundary[0].1 && setback[0].1, "closed");
        close(ring_area(&boundary[0].0).abs(), 320.0, "the lot");
        close(
            ring_area(&setback[0].0).abs(),
            140.0,
            "what may be built on",
        );

        let dims = read(&d, LOT);
        let texts: Vec<&str> = dims.iter().map(|d| d.text.as_str()).collect();
        assert_eq!(texts, ["20000", "16000", "20000", "16000", "3000"]);
        // The corners by their row, which follows the one level's, and their place as written.
        for (k, d) in dims.iter().take(4).enumerate() {
            let corner = |k: usize| Feature::Line(1, (k % 4) as u32);
            assert_eq!(d.ends, (corner(k), corner(k + 1)));
            // The line is outside.
            let left = (d.b - d.a).normalized().expect("a side").perp();
            let on = (d.a + d.b) * 0.5 + left * (d.line / 20.0);
            let is_out = on.x < -6.0 || on.x > 14.0 || on.y < -5.0 || on.y > 11.0;
            assert!(is_out, "{on:?}");
        }
        // On no other view.
        for def in [
            h.plan_at(1.2),
            ViewDef::new(VIEW, "roof_plan", ViewKind::RoofPlan),
        ] {
            assert!(read(&made(&def), LOT).is_empty());
            assert!(lines_of(&made(&def), LOT, Pen::Center).is_empty());
        }
    }
}

#[test]
fn a_setback_that_leaves_nothing_has_no_line() {
    let mut h = home(0.0);
    h.lots = vec![(
        LOT,
        [(0.0, 0.0), (9.0, 0.0), (9.0, 6.0), (0.0, 6.0)]
            .map(|(x, y)| V2::new(x, y))
            .into(),
    )];
    for setback in [0.0, 3.5, -1.0, f64::NAN, f64::INFINITY] {
        let model = DrawModel {
            setbacks: [(LOT, setback)].into(),
            ..h.model()
        };
        let d = annotated(&model, &site_plan(), &[], &Default::default(), &metric());
        let d = d.expect("a view").drawing;
        assert_eq!(lines_of(&d, LOT, Pen::Center).len(), 1, "{setback}");
        assert!(lines_of(&d, LOT, Pen::Hidden).is_empty(), "{setback}");
        assert_eq!(read(&d, LOT).len(), 4, "{setback}");
    }
}

// ---- The ground line without a site (13.5) ----

/// "A ground line (13.2, or a line at `document.ground` when there is no site)": across an elevation, and in a section on
/// either side of what is cut, 2 m each.
#[test]
fn the_ground_line_at_document_ground() {
    let mut h = home(0.0);
    let section = h.section((0.0, 2.5), (8.0, 2.5), (0.0, 1.0));
    let south = h.elevation((0.0, 1.0), ElevationSite::Profile);
    let ground = |h: &Fixture, def: &ViewDef| -> Vec<(V2, V2)> {
        let d = made(h, def, vec![], &metric()).drawing;
        let lines = lines_of(&d, VIEW, Pen::Cut).into_iter();
        lines.map(|(pts, _)| (pts[0], pts[1])).collect()
    };
    h.document.ground = -0.2;
    // The house has a site, whose own section is the ground line.
    assert!(ground(&h, &south).is_empty() && ground(&h, &section).is_empty());
    let i = h
        .bodies
        .iter()
        .position(|b| b.id == GROUND)
        .expect("a site");
    h.bodies.remove(i);
    h.cell_materials.remove(i);
    for (def, spans) in [
        (&south, vec![(-2.0, 10.0)]),
        (&section, vec![(-2.0, 0.0), (8.0, 10.0)]),
        (&h.plan_at(1.2), vec![]),
    ] {
        let got = ground(&h, def);
        assert_eq!(got.len(), spans.len(), "{}", def.name);
        for ((a, b), (from, to)) in got.into_iter().zip(spans) {
            close(a.x, from, &def.name);
            close(b.x, to, &def.name);
            close(a.y, -0.2, &def.name);
            close(b.y, -0.2, &def.name);
        }
    }
    h.document.ground = f64::NAN;
    assert!(ground(&h, &south).is_empty());
}

/// The number of a dimension is over the line it is of, where the writer draws it.
#[test]
fn an_author_dimension_reaches_the_paper() {
    let h = home(0.0);
    let ends = vec![point(&h, (0.0, 0.0, 0.0)), point(&h, (8.0, 0.0, 0.0))];
    let bare = ViewDef {
        dims: false,
        ..h.plan_at(1.2)
    };
    let d = DrawDim {
        offset_mm: 25.0,
        ..dim(ends, None)
    };
    let made = made(&h, &bare, vec![d], &metric());
    let laid = dims_on_paper(&made.drawing, V2::ZERO);
    assert_eq!(laid.len(), 1);
    assert_eq!(laid[0].text, "8000");
    // The extent begins 2 m, 40 mm, south and west of the corner: the line is 25 mm south of the wall, its middle 80 on.
    let at = laid[0].at;
    assert!((at.x - 120.0).abs() < 1.0 && at.y > 15.0 && at.y < 15.0 + 2.0 * TEXT_MM);
    assert!(text_width_mm("8000", TEXT_MM) < 20.0);
}
