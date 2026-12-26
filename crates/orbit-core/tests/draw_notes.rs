//! What is written on a view beside its lines (13.5): titles, bar scales, tags, the names of rooms, and the marks of levels,
//! sections and elevations. Lengths on paper are worked out from the scale: at 1:50 a metre is 20 mm.

mod draw_util;

use std::collections::BTreeMap;

use draw_util::*;
use orbit_base::draw::{Drawing, Feature, Pen, Prim2, TextAnchor};
use orbit_base::units::{UnitPolicy, UnitSystem};
use orbit_core::draw::notes::{annotated, paper_box, scale_text, title};
use orbit_core::draw::schedule::marks;
use orbit_core::draw::source::{DrawLevel, DrawRoof};
use orbit_core::draw::svg::{dims_on_paper, text_width_mm, TEXT_MM};
use orbit_core::draw::view::{default_views, ElevationSite, ViewDef, ViewKind};
use orbit_core::num::{Rect2, V2};
use orbit_core::InstId;

fn made(h: &Fixture, def: &ViewDef, set: &[ViewDef], units: &UnitPolicy) -> Drawing {
    let model = h.model();
    let marks = marks(&model).of;
    annotated(&model, def, set, &marks, units)
        .expect("a drawing")
        .drawing
}

fn plan(h: &Fixture, units: &UnitPolicy) -> Drawing {
    let set = default_views(&h.model(), named);
    made(h, &set[0], &set, units)
}

fn holds(r: &Rect2, p: V2) -> bool {
    r.min.x <= p.x && p.x <= r.max.x && r.min.y <= p.y && p.y <= r.max.y
}

struct Written {
    at: V2,
    text: String,
    height: f64,
    anchor: TextAnchor,
    src: InstId,
}

fn texts(d: &Drawing) -> Vec<Written> {
    d.prims
        .iter()
        .filter_map(|p| match p {
            Prim2::Text {
                at,
                parts,
                height_mm,
                anchor,
                src,
                ..
            } => Some(Written {
                at: *at,
                text: words(parts),
                height: *height_mm,
                anchor: *anchor,
                src: *src,
            }),
            _ => None,
        })
        .collect()
}

fn find<'a>(all: &'a [Written], text: &str) -> &'a Written {
    let found: Vec<&Written> = all.iter().filter(|t| t.text == text).collect();
    assert_eq!(found.len(), 1, "one {text}");
    found[0]
}

// ---- Scales and titles ----

/// "The scale in the notation of the unit system (`1:50` or `1/4\" = 1'-0\"`)": the five pairs, and scales with no neighbour.
#[test]
fn scales_are_written_in_the_notation_of_the_system() {
    let rows = [
        (20.0, "1:20", 24.0, "1/2\" = 1'-0\""),
        (50.0, "1:50", 48.0, "1/4\" = 1'-0\""),
        (100.0, "1:100", 96.0, "1/8\" = 1'-0\""),
        (200.0, "1:200", 240.0, "1\" = 20'-0\""),
        (500.0, "1:500", 480.0, "1\" = 40'-0\""),
        (75.0, "1:75", 64.0, "3/16\" = 1'-0\""),
        (33.3, "1:33.3", 8.0, "1 1/2\" = 1'-0\""),
        (1.0, "1:1", 12.0, "1\" = 1'-0\""),
        (5.0, "1:5", 4.0, "3\" = 1'-0\""),
        (1000.0, "1:1000", 50.0, "1:50"),
    ];
    for (m, in_metric, i, in_imperial) in rows {
        assert_eq!(scale_text(1.0 / m, UnitSystem::Metric), in_metric);
        assert_eq!(scale_text(1.0 / i, UnitSystem::Imperial), in_imperial);
    }
}

#[test]
fn views_are_titled_in_words() {
    let h = home(0.0);
    let model = h.model();
    let titles: Vec<String> = default_views(&model, named)
        .iter()
        .map(|v| title(&model, v))
        .collect();
    let expected = [
        "Ground plan",
        "Roof plan",
        "South elevation",
        "East elevation",
        "North elevation",
        "West elevation",
        "Section A",
        "Section B",
        "Site plan",
    ];
    assert_eq!(titles, expected);
    // A plan somebody named keeps the name.
    let own = ViewDef {
        name: "kitchen_layout".into(),
        ..h.plan_at(1.2)
    };
    assert_eq!(title(&model, &own), "Kitchen layout");
}

/// "An elevation is titled by its true bearing, whatever the block is called": with north turned by an angle,
/// counter-clockwise from the top of the sheet.
#[test]
fn an_elevation_is_titled_by_its_true_bearing() {
    // Looking up the sheet one sees the side at its bottom. With north to the left (90 degrees) the bottom is west.
    let rows = [
        (0.0, "South"),
        (22.0, "South"),
        (23.0, "South-west"),
        (45.0, "South-west"),
        (90.0, "West"),
        (135.0, "North-west"),
        (180.0, "North"),
        (225.0, "North-east"),
        (-90.0, "East"),
        (-45.0, "South-east"),
        (360.0, "South"),
    ];
    let mut h = home(0.0);
    let def = ViewDef {
        name: "elevation_anything".into(),
        ..h.elevation((0.0, 1.0), ElevationSite::default())
    };
    for (north, side) in rows {
        h.document.north = f64::to_radians(north);
        let expected = format!("{side} elevation");
        assert_eq!(title(&h.model(), &def), expected, "north at {north}");
    }
}

/// "Each view is titled beneath with its name, its scale and a bar scale."
#[test]
fn the_title_stands_under_the_drawing_with_a_bar_scale() {
    let h = home(0.0);
    for (units, scale, label, end) in [
        // Four parts of 0.5 m are 40 mm at 1:50, of 1 m 80 mm; four of 2 ft are 2438.4 mm at 1:48, 50.8 mm.
        (metric(), "Scale 1:50", "2 m", 2.0),
        (imperial(), "Scale 1/4\" = 1'-0\"", "8'", 8.0 * 0.3048),
    ] {
        let d = plan(&h, &units);
        let all = texts(&d);
        let name = find(&all, "Ground plan");
        let ratio = find(&all, scale);
        assert_eq!((name.height, name.anchor), (3.5, TextAnchor::Start));
        assert!(ratio.at.y < name.at.y);
        let covered: Vec<f64> = all
            .iter()
            .filter(|t| !["Ground plan", scale, "0", label].contains(&t.text.as_str()))
            .filter(|t| t.src != d.view)
            .map(|t| t.at.y)
            .collect();
        assert!(covered.iter().all(|y| *y > name.at.y), "nothing beside it");
        // The bar is as long as it says, in the model.
        let bar: Vec<&Vec<V2>> = d
            .prims
            .iter()
            .filter_map(|p| match p {
                Prim2::Polyline {
                    pts,
                    closed: true,
                    pen: Pen::Fine,
                    src,
                } if *src == d.view => Some(pts),
                _ => None,
            })
            .collect();
        assert_eq!(bar.len(), 4);
        let xs = bar.iter().flat_map(|r| r.iter().map(|p| p.x));
        let (lo, hi) = xs.fold((f64::MAX, f64::MIN), |(l, h), x| (l.min(x), h.max(x)));
        close(hi - lo, end, "the bar");
        let last = find(&all, label);
        close(last.at.x, hi, "its last number stands over its end");
    }
}

/// A bar scale is at most 60 mm long and at least a third of that, at every scale of the defaults.
#[test]
fn bar_scales_are_of_a_handy_length() {
    let h = home(0.0);
    for units in [metric(), imperial()] {
        for scale in orbit_core::draw::view::default_scales(units.primary.system) {
            let def = ViewDef {
                scale: Some(scale),
                ..h.plan_at(1.2)
            };
            let d = made(&h, &def, &[], &units);
            let mut xs: Vec<f64> = Vec::new();
            for p in &d.prims {
                if let Prim2::Polyline {
                    pts,
                    closed: true,
                    pen: Pen::Fine,
                    src: VIEW,
                } = p
                {
                    xs.extend(pts.iter().map(|p| p.x));
                }
            }
            xs.sort_by(f64::total_cmp);
            let mm = (xs[xs.len() - 1] - xs[0]) * 1000.0 * scale;
            assert!((20.0..=60.0 + 1e-6).contains(&mm), "{mm} mm at {scale}");
        }
    }
}

// ---- Tags and rooms ----

/// The rings of the tags, by the mark in them.
fn tags(d: &Drawing) -> BTreeMap<String, (V2, f64)> {
    let mut out = BTreeMap::new();
    for t in texts(d) {
        for p in &d.prims {
            if let Prim2::Arc {
                c, r, src, from, ..
            } = p
            {
                let is_ring = *from == 0.0 && *src == t.src && (t.at - *c).length() < *r;
                if is_ring {
                    out.insert(t.text.clone(), (*c, *r));
                }
            }
        }
    }
    out
}

/// "Each door, window, skylight and glazing run carries its mark in a tag beside its symbol", where nothing is drawn.
#[test]
fn doors_and_windows_are_tagged_beside_their_symbols() {
    for turn in [0.0, 30.0] {
        let h = home(turn);
        for units in [metric(), imperial()] {
            let d = plan(&h, &units);
            let tags = tags(&d);
            let names: Vec<&str> = tags.keys().map(String::as_str).collect();
            assert_eq!(names, ["D1", "D2", "W1"]);
            for (mark, x, y) in [("D1", 1.45, 0.15), ("D2", 5.05, 2.4), ("W1", 2.9, 4.85)] {
                let (c, r) = tags[mark];
                let away = (c - h.plan(x, y)).length();
                assert!(
                    away < 0.8,
                    "{mark} is {away} from the middle of its opening"
                );
                // It is on paper what a tag is, whatever the scale.
                assert!((3.0..5.0).contains(&(r * 1000.0 * d.scale)));
            }
            // The wall ends at y = 0.3 and 4.7: a tag is clear of it.
            let (c, r) = tags["W1"];
            let inward = h.toward(0.0, 1.0).dot(h.plan(2.9, 4.7) - c);
            assert!(inward > r, "clear of the wall");
        }
    }
}

/// Two windows of one type carry one mark, each its own tag.
#[test]
fn a_tag_shows_the_mark_of_the_type() {
    let h = home(0.0);
    let model = h.model();
    let marks: BTreeMap<_, _> = [(FRONT, "X9".into()), (STUDY_DOOR, "X9".into())].into();
    let def = h.plan_at(1.2);
    let d = annotated(&model, &def, &[], &marks, &metric()).expect("a plan");
    let count = texts(&d.drawing).iter().filter(|t| t.text == "X9").count();
    assert_eq!(count, 2);
    assert!(!texts(&d.drawing).iter().any(|t| t.text == "W1"));
}

/// "Rooms carry their name and area", in the room and clear of the lines through it.
#[test]
fn rooms_are_named_clear_of_the_lines_through_them() {
    let h = home(0.0);
    for (units, areas) in [
        (metric(), ["20.68 m²", "11.44 m²"]),
        (imperial(), ["222.6 sq ft", "123.1 sq ft"]),
    ] {
        let d = plan(&h, &units);
        let all = texts(&d);
        let rooms = [("Living", 0.3, 5.0), ("Study", 5.1, 7.7)];
        for ((name, west, east), area) in rooms.into_iter().zip(areas) {
            let (name, area) = (find(&all, name), find(&all, area));
            assert_eq!(name.src, area.src);
            for t in [name, area] {
                let half = text_width_mm(&t.text, t.height) / 2.0 / 1000.0 / d.scale;
                assert!(t.at.x - half > west && t.at.x + half < east, "{}", t.text);
                assert!((0.3..4.7).contains(&t.at.y));
                let high = t.height / 1000.0 / d.scale;
                // No dimension line, no wall: neither of the two directions of lines.
                for dim in dims_on_paper(&d, V2::ZERO) {
                    let bounds = Rect2::from_points(d.projection.extent.iter().copied());
                    let real = |p: V2| bounds.min + p * (1.0 / 1000.0 / d.scale);
                    for [a, b] in dim.lines {
                        let (a, b) = (real(a), real(b));
                        let is_level = (a.y - b.y).abs() < 1e-9;
                        let cuts = is_level
                            && a.y > t.at.y
                            && a.y < t.at.y + high
                            && a.x.min(b.x) < t.at.x
                            && a.x.max(b.x) > t.at.x;
                        assert!(!cuts, "{} at {:?} by {a:?} {b:?}", t.text, t.at);
                    }
                }
            }
        }
    }
}

#[test]
fn a_room_is_named_on_the_plan_of_its_own_level() {
    let mut h = home(0.0);
    h.spaces[1].level = LOFT;
    h.insts.get_mut(&LIVING).expect("the room").hidden = true;
    let all = texts(&plan(&h, &metric()));
    assert!(!all.iter().any(|t| t.text == "Study" || t.text == "Living"));
}

// ---- Heights ----

fn heights(d: &Drawing) -> Vec<(V2, String, String, Feature)> {
    d.prims
        .iter()
        .filter_map(|p| match p {
            Prim2::Mark {
                at,
                of,
                value,
                label,
                ..
            } => Some((*at, label.clone(), value.text.clone(), of.clone())),
            _ => None,
        })
        .collect()
}

/// "Elevations and sections carry a `Mark` for each level, each plate and each ridge, with name and elevation", at the height
/// of what it names.
#[test]
fn levels_plates_and_ridges_are_marked() {
    let h = home(0.0);
    let model = h.model();
    let views = default_views(&model, named);
    let mut count = 0;
    for def in &views {
        let is_upright = matches!(
            def.kind,
            ViewKind::Elevation { .. } | ViewKind::Section { .. }
        );
        for (units, expected) in [
            (metric(), ["±0.000", "+2.700", "+4.200"]),
            // 1700.8 and 2645.7 sixteenths of an inch.
            (imperial(), ["0'-0\"", "+8'-10 5/16\"", "+13'-9 3/8\""]),
        ] {
            let d = made(&h, def, &views, &units);
            let found = heights(&d);
            if !is_upright {
                assert!(found.is_empty(), "{}", def.name);
                continue;
            }
            count += 1;
            let names: Vec<&str> = found.iter().map(|m| m.1.as_str()).collect();
            assert_eq!(names, ["Ground", "Plate", "Ridge"], "{}", def.name);
            for ((at, _, text, of), (z, expected)) in
                found.iter().zip([0.0, 2.7, 4.2].into_iter().zip(expected))
            {
                close(d.projection.origin.z + at.y, z, "the height of the mark");
                assert_eq!(text, expected);
                match of {
                    Feature::Datum(i) => assert_eq!((*i, z), (0, 0.0)),
                    Feature::Vertex(..) => assert!(z > 0.0),
                    other => panic!("{other:?}"),
                }
            }
        }
    }
    assert_eq!(count, 12);
}

/// Levels that lie close stand in columns beside each other, not on each other.
#[test]
fn close_levels_do_not_overlap() {
    let mut h = home(0.0);
    for (i, (name, elev)) in [("terrace", -0.05), ("sunken_hall", -0.1), ("loft", 2.75)]
        .into_iter()
        .enumerate()
    {
        h.levels.push(DrawLevel {
            inst: InstId(91 + i as u128),
            name: name.into(),
            elev,
            cut: elev + 1.2,
            storey: false,
        });
    }
    h.roofs.push(DrawRoof {
        inst: ROOF,
        plate: 2.7,
        ridge: None,
    });
    let def = h.elevation((0.0, 1.0), ElevationSite::default());
    let d = made(&h, &def, &[], &metric());
    let found = heights(&d);
    let mut names: Vec<&str> = found.iter().map(|m| m.1.as_str()).collect();
    names.sort_unstable();
    // The second roof's plate is the first one's.
    let expected = ["Ground", "Loft", "Plate", "Ridge", "Sunken hall", "Terrace"];
    assert_eq!(names, expected);
    let boxes: Vec<Rect2> = found
        .iter()
        .map(|(at, label, text, _)| {
            let at = *at * (1000.0 * d.scale);
            let width = text_width_mm(&format!("{label} {text}"), TEXT_MM);
            Rect2 {
                min: at - V2::new(3.0, 0.0),
                max: at + V2::new(3.0 + width, 1.0 + TEXT_MM),
            }
        })
        .collect();
    for (i, a) in boxes.iter().enumerate() {
        for b in &boxes[i + 1..] {
            let apart =
                a.max.x < b.min.x || b.max.x < a.min.x || a.max.y < b.min.y || b.max.y < a.min.y;
            assert!(apart, "{a:?} on {b:?}");
        }
    }
}

// ---- Views on plans ----

/// "Each section and elevation that crosses or faces a plan is marked on it with its name."
#[test]
fn a_plan_is_marked_with_the_views_of_the_set() {
    let h = home(0.0);
    let all = texts(&plan(&h, &metric()));
    for letter in ["A", "B"] {
        let ends: Vec<&Written> = all.iter().filter(|t| t.text == letter).collect();
        assert_eq!(ends.len(), 2, "both ends of section {letter}");
    }
    let ends: Vec<V2> = all.iter().filter(|t| t.text == "A").map(|t| t.at).collect();
    assert!(ends[0].x < 0.0 && ends[1].x > 8.0, "beyond the walls");
    let at = |side: &str| find(&all, side).at;
    assert!(at("South").y < 0.0 && at("North").y > 5.0);
    assert!(at("West").x < 0.0 && at("East").x > 8.0);
    // Turned with true north, as the titles are.
    let mut h = home(0.0);
    h.document.north = 90f64.to_radians();
    let all = texts(&plan(&h, &metric()));
    assert!(find(&all, "West").at.y < 0.0);
}

/// What is marked is clear of the dimensions: it stands beyond the overall, 20 mm from the wall.
#[test]
fn view_marks_stand_outside_the_dimensions() {
    let h = home(0.0);
    let d = plan(&h, &metric());
    for t in texts(&d) {
        if ["South", "B"].contains(&t.text.as_str()) && t.at.y < 0.0 {
            assert!(t.at.y + t.height * 0.05 < -1.0, "{} at {:?}", t.text, t.at);
        }
    }
}

fn boxed(def: ViewDef, lo: (f64, f64), hi: (f64, f64)) -> ViewDef {
    ViewDef {
        extent: Some(path(&[lo, (hi.0, lo.1), hi, (lo.0, hi.1)])),
        scale: Some(0.2),
        ..def
    }
}

/// Nothing is drawn outside a stated extent (13.2), and what is written beside the view is of what it shows: the marks of
/// the heights in it, 8 mm on paper (0.04 m at 1:5) beyond the building, or beyond the extent where the building goes on.
#[test]
fn a_detail_is_marked_with_the_heights_it_shows() {
    let mut h = home(0.0);
    // Something else with a plate, at 2 m, over the stair: x from 6 to 6.9, and up to 0.72.
    h.roofs.push(DrawRoof {
        inst: STAIR,
        plate: 2.0,
        ridge: None,
    });
    let section = h.section((0.0, 2.5), (8.0, 2.5), (0.0, 1.0));
    let elevation = h.elevation((0.0, 1.0), ElevationSite::Profile);
    type Row = ((f64, f64), (f64, f64), &'static [&'static str], f64);
    let rows: [Row; 7] = [
        ((-0.5, -0.5), (1.5, 1.0), &["Ground"], 1.5),
        ((6.5, -0.5), (9.0, 1.0), &["Ground"], 8.0),
        ((3.0, 3.5), (5.0, 5.0), &["Ridge"], 5.0),
        ((2.0, 2.5), (4.0, 3.0), &["Plate"], 4.0),
        ((0.0, -0.5), (3.0, 5.0), &["Ground", "Plate", "Ridge"], 3.0),
        // A level at the edge of the extent is in it.
        ((0.0, 0.0), (1.0, 1.0), &["Ground"], 1.0),
        // Beside the building.
        ((9.0, -0.5), (11.0, 3.0), &[], 0.0),
    ];
    for def in [section.clone(), elevation] {
        for (lo, hi, expected, right) in rows {
            let d = made(&h, &boxed(def.clone(), lo, hi), &[], &metric());
            let found = heights(&d);
            let names: Vec<&str> = found.iter().map(|m| m.1.as_str()).collect();
            assert_eq!(names, expected, "{} {lo:?}", def.name);
            for (at, name, ..) in found {
                close(at.x, right + 0.04, &name);
            }
        }
    }
    // The section looks north from y = 2.5, and the stair ends at 2.08. One that looks at it marks its plate, where the
    // extent has some of it.
    let south = h.section((0.0, 1.5), (8.0, 1.5), (0.0, 1.0));
    for (lo, hi, expected) in [
        ((5.5, 0.1), (8.0, 2.5), vec!["Plate"]),
        ((2.0, 0.1), (4.0, 2.5), vec![]),
    ] {
        let found = heights(&made(&h, &boxed(south.clone(), lo, hi), &[], &metric()));
        let names: Vec<&str> = found.iter().map(|m| m.1.as_str()).collect();
        assert_eq!(names, expected, "{lo:?}");
    }
}

/// An automatic extent is drawn round the building (13.2), and every level is marked beside it (13.5), one that lies deeper
/// too.
#[test]
fn a_whole_view_marks_every_level() {
    let mut h = home(0.0);
    h.levels.push(DrawLevel {
        inst: InstId(92),
        name: "cellar".into(),
        elev: -4.0,
        cut: 1.2,
        storey: false,
    });
    let d = made(
        &h,
        &h.elevation((0.0, 1.0), ElevationSite::Profile),
        &[],
        &metric(),
    );
    assert_eq!(heights(&d)[0].1, "Cellar");
}

/// "Each section and elevation that crosses or faces a plan is marked on it": the plan is what is in its extent. Section A
/// runs along y = 2.5, B along x = 4, both through the whole house.
#[test]
fn a_part_of_a_plan_is_marked_with_what_crosses_it() {
    let h = home(0.0);
    let whole = default_views(&h.model(), named);
    let detail = ViewDef {
        name: "detail_1".into(),
        ..boxed(
            h.section((0.0, 2.0), (8.0, 2.0), (0.0, 1.0)),
            (0.0, -0.5),
            (1.5, 1.0),
        )
    };
    // Written from x = 0 to 3; "carried on to the view's extent at both ends" it runs through the house.
    let short = ViewDef {
        name: "section_c".into(),
        ..h.section((0.0, 2.2), (3.0, 2.2), (0.0, 1.0))
    };
    let mut set = whole;
    set.extend([detail, short]);
    type Row = ((f64, f64), (f64, f64), &'static [&'static str]);
    let rows: [Row; 5] = [
        ((-0.5, -0.5), (1.5, 1.0), &[]),
        ((3.0, -0.5), (5.0, 1.0), &["B"]),
        ((-0.5, 1.8), (1.5, 3.0), &["A", "C", "Detail 1"]),
        ((6.5, 1.8), (8.5, 3.0), &["A", "C"]),
        ((3.0, 1.8), (5.0, 3.0), &["A", "B", "C"]),
    ];
    for (lo, hi, expected) in rows {
        let def = boxed(h.plan_at(1.2), lo, hi);
        let all = texts(&made(&h, &def, &set, &metric()));
        let mut found: Vec<&str> = Vec::new();
        for name in ["A", "B", "C", "Detail 1"] {
            let ends: Vec<V2> = all
                .iter()
                .filter(|t| t.text == name)
                .map(|t| t.at)
                .collect();
            match ends[..] {
                [] => {}
                [p, q] => {
                    found.push(name);
                    // One on either side of the part of the house, which is 8 by 5, that is in the extent.
                    let (west, south) = (lo.0.max(0.0), lo.1.max(0.0));
                    let (east, north) = (hi.0.min(8.0), hi.1.min(5.0));
                    let is_out = |p: V2| p.x < west || p.x > east || p.y < south || p.y > north;
                    let size = (east - west).min(north - south);
                    assert!(is_out(p) && is_out(q) && (p - q).length() > size, "{name}");
                }
                _ => panic!("{name} at {ends:?}"),
            }
        }
        assert_eq!(found, expected, "{lo:?}");
    }
}

/// An elevation with an extent of its own faces the part of the plan before it.
#[test]
fn an_elevation_of_a_part_faces_that_part() {
    let h = home(0.0);
    let west_end = boxed(
        h.elevation((0.0, 1.0), ElevationSite::Profile),
        (-0.5, -0.5),
        (2.0, 3.0),
    );
    for (lo, hi, count) in [((-0.5, -0.5), (1.5, 1.0), 1), ((5.0, -0.5), (8.5, 1.0), 0)] {
        let def = boxed(h.plan_at(1.2), lo, hi);
        let all = texts(&made(&h, &def, std::slice::from_ref(&west_end), &metric()));
        assert_eq!(
            all.iter().filter(|t| t.text == "South").count(),
            count,
            "{lo:?}"
        );
    }
}

/// Two sections along one line, a whole one and a detail of it, are marked one beyond the other.
#[test]
fn marks_along_one_line_are_clear_of_each_other() {
    let h = home(0.0);
    let line = h.section((0.0, 2.5), (8.0, 2.5), (0.0, 1.0));
    let detail = ViewDef {
        name: "section_d".into(),
        ..boxed(line.clone(), (-0.5, -0.5), (1.5, 1.0))
    };
    let all = texts(&made(&h, &h.plan_at(1.2), &[line, detail], &metric()));
    let at = |name: &str| -> Vec<V2> {
        let of = all.iter().filter(|t| t.text == name);
        of.map(|t| t.at).collect()
    };
    let (a, d) = (at("A"), at("D"));
    assert_eq!((a.len(), d.len()), (2, 2));
    for (p, q) in a.iter().zip(&d) {
        // The stroke of a mark is 6 mm long: 0.3 m at 1:50.
        close(p.y, q.y, "on one line");
        assert!(q.x.abs() > p.x.abs() + 0.3, "{q:?} beyond {p:?}");
    }
}

/// A section that runs past all that is drawn, in the frame of the plan, has a mark at either end and not two in one place.
#[test]
fn a_section_beside_the_building_is_marked_at_both_ends() {
    let h = home(0.0);
    let far = h.section((0.0, -9.0), (8.0, -9.0), (0.0, 1.0));
    let mut def = boxed(h.plan_at(1.2), (-20.0, -20.0), (30.0, 30.0));
    def.scale = None;
    let all = texts(&made(&h, &def, &[far], &metric()));
    let mut xs: Vec<f64> = all
        .iter()
        .filter(|t| t.text == "A")
        .map(|t| t.at.x)
        .collect();
    xs.sort_by(f64::total_cmp);
    assert_eq!(xs.len(), 2);
    assert!(xs[0] < 0.0 && xs[1] > 8.0, "{xs:?}");
}

// ---- What a drawing covers ----

/// Every line, text and dimension of a drawing is in its box, which is what the layout goes by.
#[test]
fn the_box_holds_everything() {
    let h = home(0.0);
    let model = h.model();
    let views = default_views(&model, named);
    for units in [metric(), imperial()] {
        for def in &views {
            let d = made(&h, def, &views, &units);
            let covered = paper_box(&d);
            let grown = Rect2 {
                min: covered.min - V2::new(1e-6, 1e-6),
                max: covered.max + V2::new(1e-6, 1e-6),
            };
            let corner = Rect2::from_points(d.projection.extent.iter().copied()).min;
            for t in texts(&d) {
                let at = (t.at - corner) * (1000.0 * d.scale);
                let width = text_width_mm(&t.text, t.height);
                if t.anchor == TextAnchor::Start {
                    assert!(holds(&grown, at) && holds(&grown, at + V2::new(width, t.height)));
                } else {
                    assert!(holds(&grown, at));
                }
            }
            for dim in dims_on_paper(&d, V2::ZERO) {
                assert!(dim.lines.iter().flatten().all(|p| holds(&grown, *p)));
                assert!(dim.ticks.iter().flatten().all(|p| holds(&grown, *p)));
            }
        }
    }
}

/// Only formatted text reaches the writer (`words` panics on anything else), and it depends on the sheet's units alone.
#[test]
fn every_text_is_formatted() {
    let h = home(0.0);
    let model = h.model();
    let views = default_views(&model, named);
    for def in &views {
        for units in [metric(), imperial()] {
            let is_metric = units.primary.system == UnitSystem::Metric;
            for t in texts(&made(&h, def, &views, &units)) {
                let has_feet = t.text.contains('\'') || t.text.contains("sq ft");
                assert!(!(is_metric && has_feet), "{}", t.text);
                assert!(is_metric || !t.text.contains("m²"), "{}", t.text);
            }
        }
    }
}
