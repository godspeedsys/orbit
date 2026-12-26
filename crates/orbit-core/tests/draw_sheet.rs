//! Sheets (13.8, 13.9): sizes and their pairs, scales, the flow of views, declared sheets in both unit systems, title
//! blocks, and the whole set of the house in metric and in imperial, compared with golden files.

mod draw_util;

use draw_util::*;
use orbit_base::draw::{Drawing, Prim2, Sheet};
use orbit_base::units::{UnitPolicy, UnitSystem};
use orbit_core::diag::{codes, Severity};
use orbit_core::draw::notes::paper_box;
use orbit_core::draw::schedule::default_schedules;
use orbit_core::draw::sheet::{issue, Entry, Issue, SetDef, SheetDef, Size, SIZES};
use orbit_core::draw::svg::{self, drawing_area, table_size_mm};
use orbit_core::draw::view::{default_views, ElevationSite, ViewDef};
use orbit_core::num::{Frame, Rect2, V2};
use orbit_core::value::Selector;
use orbit_core::{InstId, Sym};
use proptest::prelude::*;

const A101: InstId = InstId(201);

fn automatic(h: &Fixture) -> SetDef {
    let model = h.model();
    SetDef {
        views: default_views(&model, named),
        schedules: default_schedules(&model, named),
        sheets: Vec::new(),
        automatic: true,
    }
}

fn sheet_of(entries: &[(&str, Option<(f64, f64)>)]) -> SheetDef {
    SheetDef {
        inst: A101,
        name: "a201".into(),
        size: Some("A2".into()),
        size_alt: None,
        scale: None,
        entries: entries
            .iter()
            .map(|(name, at)| Entry {
                of: named(name),
                at: at.map(|(x, y)| V2::new(x, y)),
            })
            .collect(),
        title: None,
    }
}

/// A declared sheet alone, without automatic ones.
fn declared(h: &Fixture, def: SheetDef, units: &UnitPolicy) -> Issue {
    let set = SetDef {
        sheets: vec![def],
        automatic: false,
        ..automatic(h)
    };
    issue(&h.model(), &set, &[], units)
}

fn codes_of(i: &Issue) -> Vec<&'static str> {
    i.diags.iter().map(|d| d.code).collect()
}

/// What each view and table covers on the paper, by its name.
fn boxes(s: &Sheet) -> Vec<(String, Rect2)> {
    let views = s.placed.iter().map(|(d, at)| {
        let b = paper_box(d);
        let moved = Rect2 {
            min: b.min + *at,
            max: b.max + *at,
        };
        (d.name.to_string(), moved)
    });
    let tables = s.tables.iter().map(|(t, at)| {
        let size = table_size_mm(t).expect("a size");
        let b = Rect2 {
            min: *at,
            max: *at + size,
        };
        (t.name.to_string(), b)
    });
    views.chain(tables).collect()
}

/// Everything on a sheet is inside its border and clear of everything else.
fn check_layout(s: &Sheet) {
    let area = drawing_area(s.size_mm);
    let all = boxes(s);
    for (i, (name, b)) in all.iter().enumerate() {
        let e = 1e-6;
        let is_in = b.min.x >= area.min.x - e
            && b.min.y >= area.min.y - e
            && b.max.x <= area.max.x + e
            && b.max.y <= area.max.y + e;
        assert!(is_in, "{name} at {b:?} is outside {area:?} of {}", s.name);
        for (other, c) in &all[i + 1..] {
            let apart = b.max.x <= c.min.x + e
                || c.max.x <= b.min.x + e
                || b.max.y <= c.min.y + e
                || c.max.y <= b.min.y + e;
            assert!(apart, "{name} and {other} on {}", s.name);
        }
    }
}

// ---- Sizes and scales ----

/// The published sizes in millimetres, and in inches for the American ones, lying on the long side.
#[test]
fn every_size_of_the_spec() {
    let metric_sizes = [
        ("A4", 297.0, 210.0),
        ("A3", 420.0, 297.0),
        ("A2", 594.0, 420.0),
        ("A1", 841.0, 594.0),
        ("A0", 1189.0, 841.0),
    ];
    let inches = [
        ("ARCH A", 12.0, 9.0),
        ("ARCH B", 18.0, 12.0),
        ("ARCH C", 24.0, 18.0),
        ("ARCH D", 36.0, 24.0),
        ("ARCH E", 48.0, 36.0),
        ("ANSI A", 11.0, 8.5),
        ("ANSI B", 17.0, 11.0),
        ("ANSI C", 22.0, 17.0),
        ("ANSI D", 34.0, 22.0),
        ("ANSI E", 44.0, 34.0),
    ];
    let all = metric_sizes
        .into_iter()
        .chain(inches.map(|(n, x, y)| (n, x * 25.4, y * 25.4)));
    let mut count = 0;
    for (name, x, y) in all {
        let size = Size::named(name).expect("a size").mm();
        close(size.x, x, name);
        close(size.y, y, name);
        count += 1;
    }
    assert_eq!(count, SIZES.iter().flatten().count());
    for spelled in ["arch c", "ARCH_C", "archC", "Arch-C"] {
        assert_eq!(Size::named(spelled), Size::named("ARCH C"), "{spelled}");
    }
    for wrong in ["", "A5", "ARCH", "ARCH F", "letter"] {
        assert_eq!(Size::named(wrong), None, "{wrong}");
    }
}

/// "The paired size … (A4 to A0 with ARCH A to E, and with ANSI A to E)".
#[test]
fn every_size_has_its_pair() {
    use UnitSystem::{Imperial, Metric};
    let rows = [
        ("A4", "ARCH A", "ANSI A"),
        ("A3", "ARCH B", "ANSI B"),
        ("A2", "ARCH C", "ANSI C"),
        ("A1", "ARCH D", "ANSI D"),
        ("A0", "ARCH E", "ANSI E"),
    ];
    let of = |n: &str| Size::named(n).expect("a size");
    for (a, arch, ansi) in rows {
        assert_eq!(of(a).paired(Imperial).name(), arch);
        assert_eq!(of(arch).paired(Metric).name(), a);
        assert_eq!(of(ansi).paired(Metric).name(), a);
        // In its own system a size is its own pair.
        assert_eq!(of(a).paired(Metric).name(), a);
        assert_eq!(of(arch).paired(Imperial).name(), arch);
        assert_eq!(of(ansi).paired(Imperial).name(), ansi);
    }
    for (small, large) in rows.iter().zip(&rows[1..]) {
        assert_eq!(of(small.0).larger(), Some(of(large.0)));
        assert_eq!(of(small.1).larger(), Some(of(large.1)));
        assert_eq!(of(small.2).larger(), Some(of(large.2)));
    }
    for largest in ["A0", "ARCH E", "ANSI E"] {
        assert_eq!(of(largest).larger(), None);
    }
    assert_eq!(Size::automatic(Metric).name(), "A2");
    assert_eq!(Size::automatic(Imperial).name(), "ARCH C");
}

/// "The same scales map to their neighbours": a declared scale, in the document's system and in the other.
#[test]
fn declared_scales_map_to_their_neighbours() {
    let h = home(0.0);
    let rows = [
        (20.0, 24.0, "1/2\" = 1'-0\""),
        (50.0, 48.0, "1/4\" = 1'-0\""),
        (100.0, 96.0, "1/8\" = 1'-0\""),
        (200.0, 240.0, "1\" = 20'-0\""),
        (500.0, 480.0, "1\" = 40'-0\""),
        // "A scale with none is kept as its ratio."
        (75.0, 75.0, "1:75"),
    ];
    for (declared_at, other, text) in rows {
        let def = SheetDef {
            size: Some("A0".into()),
            scale: Some(1.0 / declared_at),
            ..sheet_of(&[("plan_ground", None)])
        };
        let own = declared(&h, def.clone(), &metric());
        close(1.0 / own.sheets[0].placed[0].0.scale, declared_at, "own");
        assert_eq!(own.sheets[0].title.scale, format!("1:{declared_at}"));
        let issued = declared(&h, def, &imperial());
        close(1.0 / issued.sheets[0].placed[0].0.scale, other, "other");
        assert_eq!(issued.sheets[0].title.scale, text);
        assert_eq!(&*issued.sheets[0].size, "ARCH E");
    }
}

// ---- The automatic set ----

#[test]
fn the_automatic_set_has_every_view_and_schedule_once() {
    let h = home(0.0);
    let set = automatic(&h);
    for (units, size) in [(metric(), "A2"), (imperial(), "ARCH C")] {
        let made = issue(&h.model(), &set, &[], &units);
        assert_eq!(made.diags, []);
        let mut views: Vec<InstId> = Vec::new();
        let mut tables: Vec<InstId> = Vec::new();
        for s in &made.sheets {
            check_layout(s);
            assert_eq!(&*s.size, size);
            views.extend(s.placed.iter().map(|(d, _)| d.view));
            tables.extend(s.tables.iter().map(|(t, _)| t.schedule));
        }
        // In the order they were given.
        let expected: Vec<InstId> = set.views.iter().map(|v| v.inst).collect();
        assert_eq!(views, expected);
        let expected: Vec<InstId> = set.schedules.iter().map(|s| s.inst).collect();
        assert_eq!(tables, expected);
    }
}

#[test]
fn title_blocks() {
    let mut h = home(0.0);
    h.document.north = 0.25;
    let set = automatic(&h);
    let made = issue(&h.model(), &set, &[], &metric());
    let of = made.sheets.len() as u32;
    for (i, s) in made.sheets.iter().enumerate() {
        let t = &s.title;
        assert_eq!(t.project, "Two-room house");
        assert_eq!(t.address, "1 Lattice Lane");
        assert_eq!(t.designer, "Orbit");
        assert_eq!(t.date, "2026-01-15");
        assert_eq!(t.number, format!("A{}", 101 + i));
        assert_eq!(&*s.name, format!("a{}", 101 + i));
        assert_eq!(t.page, (i as u32 + 1, of));
        assert_eq!(
            t.units_note,
            "Dimensions in millimetres; elevations in metres"
        );
        assert!(!t.title.is_empty());
        // "On plans a north arrow turned by `document.north`."
        let has_plan = s.placed.iter().any(|(d, _)| d.kind.contains("plan"));
        assert_eq!(t.north, has_plan.then_some(0.25));
        // "The first sheet of an automatic set carries the sheet index."
        assert_eq!(s.index.is_empty(), i > 0);
        // Until D1 exists, on every sheet.
        assert!(t.notes[0].contains("UNCHECKED"));
    }
    let index: Vec<(String, String)> = made
        .sheets
        .iter()
        .map(|s| (s.title.number.clone(), s.title.title.clone()))
        .collect();
    assert_eq!(made.sheets[0].index, index);
    let made = issue(&h.model(), &set, &[], &imperial());
    assert_eq!(
        made.sheets[0].title.units_note,
        "Dimensions in feet and inches"
    );
    assert_eq!(made.sheets[0].title.scale, "1/4\" = 1'-0\"");
}

/// "The notes of an automatic set state what the set does not contain, so it is not mistaken for a permit set."
#[test]
fn the_notes_say_what_the_set_lacks() {
    let h = home(0.0);
    let made = issue(&h.model(), &automatic(&h), &[], &metric());
    let notes = made.sheets[0].title.notes.join("\n");
    for missing in [
        "permit set",
        "foundation plan",
        "ceiling-height lines",
        "storey or ceiling heights",
        "wall-type or hatch legend",
        "Roof pitch and overhang",
        "keynotes",
        "specifications",
        "connectivity only",
    ] {
        assert!(notes.contains(missing), "{missing}");
    }
    // Once in a set, and not on a sheet its author composed.
    assert_eq!(made.sheets[1].title.notes.len(), 1);
    let own = declared(&h, sheet_of(&[("plan_ground", None)]), &metric());
    assert_eq!(own.sheets[0].title.notes.len(), 1);
}

/// 8.5: a default set "is always generated" unless `document.views` is `declared`. So a set stays automatic, and no permit
/// set, when its author adds sheets to it, or puts all that is in it on sheets of his own.
#[test]
fn an_automatic_set_with_declared_sheets_says_what_it_lacks_beside_its_index() {
    let h = home(0.0);
    let mixed = SetDef {
        sheets: vec![sheet_of(&[("plan_ground", None)])],
        ..automatic(&h)
    };
    let mut whole = mixed.clone();
    whole.views.truncate(1);
    whole.schedules.clear();
    for (set, count) in [(&mixed, 3), (&whole, 1)] {
        let made = issue(&h.model(), set, &[], &metric());
        assert_eq!(made.diags, []);
        assert_eq!(made.sheets.len(), count);
        for (i, s) in made.sheets.iter().enumerate() {
            let lacks = s.title.notes.iter().any(|n| n.contains("foundation plan"));
            assert_eq!((lacks, !s.index.is_empty()), (i == 0, i == 0), "{}", s.name);
        }
    }
    // Refused, the declared sheet is not the first one.
    let mut refused = mixed;
    refused.sheets[0].scale = Some(1.0);
    let made = issue(&h.model(), &refused, &[], &metric());
    assert_eq!(codes_of(&made), [codes::E_SHEET_OVERFLOW]);
    assert!(made.sheets[0]
        .title
        .notes
        .iter()
        .any(|n| n.contains("foundation plan")));
}

/// Details, each 1.5 m by 1 m at 1:5: 300 by 200 mm of an A2, which has some 500 by 380 mm of room. "A view that does not
/// fit a declared sheet at a declared scale is the error" (13.8), and these do.
#[test]
fn details_go_on_the_sheet_they_fit() {
    let h = home(0.0);
    let frame = |x: f64, y: f64| path(&[(x, y), (x + 1.5, y), (x + 1.5, y + 1.0), (x, y + 1.0)]);
    let north = (0.0, 1.0);
    let rows = [
        ("the corner in plan", h.plan_at(1.2), frame(-0.5, -0.5)),
        (
            "where the partition meets the north wall",
            h.plan_at(1.2),
            frame(4.4, 4.3),
        ),
        (
            "the foot of the west wall",
            h.section((0.0, 2.5), (8.0, 2.5), north),
            frame(-0.5, -0.5),
        ),
        (
            "the ridge",
            h.section((4.0, 0.0), (4.0, 5.0), (-1.0, 0.0)),
            frame(1.7, 3.5),
        ),
        (
            "the eave",
            h.elevation(north, ElevationSite::Profile),
            frame(-0.5, 2.2),
        ),
    ];
    for (what, view, extent) in rows {
        let view = ViewDef {
            inst: InstId(301),
            name: "detail".into(),
            extent: Some(extent),
            scale: Some(0.2),
            ..view
        };
        let own = SheetDef {
            entries: vec![Entry {
                of: view.inst,
                at: None,
            }],
            ..sheet_of(&[])
        };
        let mut set = SetDef {
            sheets: vec![own],
            automatic: false,
            ..automatic(&h)
        };
        set.views.push(view);
        let made = issue(&h.model(), &set, &[], &metric());
        assert_eq!(made.diags, [], "{what}");
        assert_eq!(made.sheets.len(), 1, "{what}");
        assert_eq!(made.sheets[0].placed.len(), 1, "{what}");
        check_layout(&made.sheets[0]);
    }
}

/// "Where the dimension pass left any, the members it could not locate", by name, and `W-DIM-UNLOCATED` for each.
#[test]
fn w_dim_unlocated() {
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
        origin: orbit_core::num::V3::new(2.0, 2.0, 0.0),
        ..turned(40.0)
    };
    let wall = block(&slanted, [0.0, 0.0, 0.0], [2.0, 0.1, 2.7]);
    h.add(InstId(40), "wall", "wall", vec![(wall, BRICK)]);
    h.call(InstId(40), "skew");
    let made = issue(&h.model(), &automatic(&h), &[], &metric());
    let found: Vec<_> = made
        .diags
        .iter()
        .filter(|d| d.code == codes::W_DIM_UNLOCATED)
        .collect();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].severity, Severity::Warning);
    assert_eq!(found[0].subject, Some(named("plan_ground")));
    assert!(found[0].message.contains("skew") && found[0].message.contains("Ground plan"));
    let notes = made.sheets[0].title.notes.join("\n");
    assert!(notes.contains("Not located by a dimension on Ground plan: skew."));
}

#[test]
fn named_sheets_are_what_is_given() {
    let h = home(0.0);
    let set = automatic(&h);
    let all = issue(&h.model(), &set, &[], &metric());
    let one = issue(&h.model(), &set, &["a102".into()], &metric());
    assert_eq!(one.sheets.len(), 1);
    // The same sheet: it is still the second of three.
    assert_eq!(one.sheets[0], all.sheets[1]);
    assert!(issue(&h.model(), &set, &["z9".into()], &metric())
        .sheets
        .is_empty());
}

#[test]
fn an_empty_document_has_no_sheets() {
    let h = Fixture::empty(Frame::WORLD);
    let set = SetDef {
        automatic: true,
        ..SetDef::default()
    };
    assert_eq!(issue(&h.model(), &set, &[], &metric()), Issue::default());
}

/// A plain building of a size, in walls 0.3 thick.
fn hall(x: f64, y: f64) -> Fixture {
    walls(
        Frame::WORLD,
        &[
            (1, [0.0, 0.0, x, 0.3]),
            (2, [x - 0.3, 0.3, x, y]),
            (3, [0.0, y - 0.3, x - 0.3, y]),
            (4, [0.0, 0.3, 0.3, y - 0.3]),
        ],
        &[],
    )
}

fn plan_alone(h: &Fixture) -> SetDef {
    SetDef {
        views: vec![default_views(&h.model(), named).remove(0)],
        automatic: true,
        ..SetDef::default()
    }
}

/// "A view with no `scale` is drawn at 1:50, stepping to 1:100, 1:200 and 1:500 when it would not fit its sheet", and a
/// sheet steps to A1 and A0 for one that does not fit at 1:500. The room of an A2 is 594 less two margins of 10, the title
/// strip of 60 and the gutters: just under 500 mm, of which the dimensions take some 60.
#[test]
fn scales_and_then_sizes_step_up() {
    let rows = [
        (18.0, 0, "A2"),
        (30.0, 1, "A2"),
        (70.0, 2, "A2"),
        (150.0, 3, "A2"),
        (300.0, 3, "A1"),
        (450.0, 3, "A0"),
    ];
    let scales = [(50.0, 48.0), (100.0, 96.0), (200.0, 240.0), (500.0, 480.0)];
    for (length, step, size) in rows {
        let h = hall(length, length / 3.0);
        let made = issue(&h.model(), &plan_alone(&h), &[], &metric());
        assert_eq!(made.sheets.len(), 1, "{length}: {:?}", made.diags);
        let s = &made.sheets[0];
        close(1.0 / s.placed[0].0.scale, scales[step].0, "the scale");
        assert_eq!(&*s.size, size, "{length}");
        check_layout(s);
        let made = issue(&h.model(), &plan_alone(&h), &[], &imperial());
        let s = &made.sheets[0];
        let scale = 1.0 / s.placed[0].0.scale;
        assert!(scales.iter().any(|(_, i)| (scale - i).abs() < 1e-9));
        assert!(s.size.starts_with("ARCH"));
        check_layout(s);
    }
}

/// "Past that it is `E-SHEET-OVERFLOW`, with the extent that would fit", and nothing is drawn of it.
#[test]
fn e_sheet_overflow_of_an_automatic_sheet() {
    let h = hall(900.0, 100.0);
    let made = issue(&h.model(), &plan_alone(&h), &[], &metric());
    assert!(made.sheets.is_empty());
    assert_eq!(codes_of(&made), [codes::E_SHEET_OVERFLOW]);
    let d = &made.diags[0];
    assert_eq!(d.severity, Severity::Error);
    assert_eq!(d.subject, Some(named("plan_ground")));
    // An A0 has 1189 - 20 - 60 - 16 = 1093 by 841 - 20 - 16 = 805 mm of room: 546.5 by 402.5 m at 1:500.
    assert!(d.message.contains("A0"), "{}", d.message);
    assert!(d.message.contains("1:500"), "{}", d.message);
    assert!(d.message.contains("546.5"), "{}", d.message);
    assert!(d.message.contains("402.5"), "{}", d.message);
}

/// A stated scale is kept: the sheet grows, not the ratio.
#[test]
fn a_stated_scale_is_never_changed() {
    let h = hall(30.0, 10.0);
    let mut set = plan_alone(&h);
    set.views[0].scale = Some(0.02);
    let made = issue(&h.model(), &set, &[], &metric());
    let s = &made.sheets[0];
    close(1.0 / s.placed[0].0.scale, 50.0, "the scale");
    assert_eq!(&*s.size, "A1");
}

/// A view that is on true scale: 8 m of wall are 160 mm of paper at 1:50, wherever it is placed.
#[test]
fn views_are_at_true_scale() {
    let h = home(0.0);
    for (units, ratio) in [(metric(), 50.0), (imperial(), 48.0)] {
        let made = issue(&h.model(), &automatic(&h), &[], &units);
        let d: &Drawing = &made.sheets[0].placed[0].0;
        close(d.scale, 1.0 / ratio, "the scale");
        let overall = d.prims.iter().find_map(|p| match p {
            Prim2::Dim {
                a, b, chain: None, ..
            } => Some((*b - *a).length()),
            _ => None,
        });
        let overall = overall.expect("an overall");
        assert!((overall - 8.0).abs() < 1e-4);
        // The writer's own lines for it.
        let lines = svg::dims_on_paper(d, V2::ZERO);
        let longest = lines
            .iter()
            .flat_map(|d| &d.lines)
            .map(|[a, b]| (*b - *a).length())
            .fold(0.0, f64::max);
        assert!((longest - 8000.0 / ratio).abs() < 0.01, "{longest} mm");
    }
}

#[test]
fn a_long_schedule_goes_on() {
    let mut h = Fixture::empty(Frame::WORLD);
    let count = 150;
    for i in 0..count {
        let id = InstId(1000 + i);
        h.bodiless(id, &format!("d{i}"), "door", "door");
        h.row(id, &door_row(0.5 + 0.01 * i as f64, SHELL));
    }
    let set = SetDef {
        schedules: default_schedules(&h.model(), named),
        automatic: true,
        ..SetDef::default()
    };
    for units in [metric(), imperial()] {
        let made = issue(&h.model(), &set, &[], &units);
        assert_eq!(made.diags, []);
        let mut marks = Vec::new();
        let mut parts = 0;
        for s in &made.sheets {
            check_layout(s);
            for (t, _) in &s.tables {
                let name = if parts == 0 {
                    "Door schedule"
                } else {
                    "Door schedule (continued)"
                };
                assert_eq!(&*t.name, name);
                parts += 1;
                marks.extend(t.rows.iter().map(|(_, r)| words(&r[0])));
            }
        }
        assert!(parts > 1);
        let expected: Vec<String> = (1..=count).map(|i| format!("D{i}")).collect();
        assert_eq!(marks, expected, "every row, once, in order");
    }
}

// ---- Declared sheets ----

#[test]
fn a_declared_sheet_has_what_it_says() {
    let h = home(0.0);
    let def = SheetDef {
        title: Some("Ground floor".into()),
        ..sheet_of(&[("plan_ground", None), ("doors", None)])
    };
    let made = declared(&h, def.clone(), &metric());
    assert_eq!(made.diags, []);
    let s = &made.sheets[0];
    check_layout(s);
    assert_eq!((&*s.name, &*s.size), ("a201", "A2"));
    assert_eq!(s.title.title, "Ground floor");
    assert_eq!(s.title.number, "A201");
    assert_eq!((s.placed.len(), s.tables.len()), (1, 1));
    // With the automatic ones, those have all the rest, and come after it.
    let set = SetDef {
        sheets: vec![def],
        ..automatic(&h)
    };
    let made = issue(&h.model(), &set, &[], &metric());
    assert_eq!(&*made.sheets[0].name, "a201");
    let on: Vec<Vec<InstId>> = made
        .sheets
        .iter()
        .map(|s| s.placed.iter().map(|(d, _)| d.view).collect())
        .collect();
    let all: Vec<InstId> = on.concat();
    assert_eq!(all.len(), set.views.len());
    assert_eq!(all[0], named("plan_ground"));
    assert!(!on[1..].concat().contains(&named("plan_ground")));
    let doors = made.sheets.iter().flat_map(|s| &s.tables);
    let doors = doors.filter(|(t, _)| t.schedule == named("doors")).count();
    assert_eq!(doors, 1);
    // The index of the set is on its first sheet, whichever that is.
    assert_eq!(made.sheets[0].index.len(), made.sheets.len());
}

/// An automatic number that an author has used is passed over.
#[test]
fn sheet_numbers_are_not_used_twice() {
    let h = home(0.0);
    let set = SetDef {
        sheets: vec![SheetDef {
            name: "a102".into(),
            ..sheet_of(&[("plan_ground", None)])
        }],
        ..automatic(&h)
    };
    let made = issue(&h.model(), &set, &[], &metric());
    let names: Vec<&str> = made.sheets.iter().map(|s| &*s.name).collect();
    assert_eq!(names, ["a102", "a101", "a103", "a104"][..names.len()]);
    assert!(names.len() >= 3);
}

/// "`{ view: p1, at: (40mm, 60mm) }` to place it by its lower left corner."
#[test]
fn a_view_is_placed_by_its_lower_left_corner() {
    let h = home(0.0);
    let def = SheetDef {
        scale: Some(0.02),
        ..sheet_of(&[
            ("roof_plan", Some((40.0, 60.0))),
            ("doors", Some((300.0, 30.0))),
        ])
    };
    let made = declared(&h, def, &metric());
    assert_eq!(made.diags, []);
    let s = &made.sheets[0];
    assert_eq!(s.placed[0].1, V2::new(40.0, 60.0));
    assert_eq!(s.tables[0].1, V2::new(300.0, 30.0));
}

/// "Positions given with `at` are kept in proportion to the drawing area", from one system to the other.
#[test]
fn positions_keep_their_proportion_in_the_other_system() {
    let h = home(0.0);
    let def = SheetDef {
        scale: Some(0.02),
        ..sheet_of(&[("roof_plan", Some((40.0, 60.0)))])
    };
    let made = declared(&h, def, &imperial());
    let s = &made.sheets[0];
    assert_eq!(&*s.size, "ARCH C");
    // The border is 10 mm in and the title strip 60 mm wide: 514 by 400 mm on A2, 529.6 by 437.2 mm on ARCH C.
    let expected = V2::new(10.0 + 30.0 * 529.6 / 514.0, 10.0 + 50.0 * 437.2 / 400.0);
    close(s.placed[0].1.x, expected.x, "x");
    close(s.placed[0].1.y, expected.y, "y");
}

/// "A view that does not fit a declared sheet at a declared scale is the error `E-SHEET-OVERFLOW`, and `orbit draw` writes
/// nothing for that sheet."
#[test]
fn e_sheet_overflow_of_a_declared_sheet() {
    let h = home(0.0);
    let small = |entries: &[(&str, Option<(f64, f64)>)], size: &str, scale: Option<f64>| SheetDef {
        size: Some(size.into()),
        scale,
        ..sheet_of(entries)
    };
    let cases = [
        // 8 m at 1:20 is 400 mm.
        small(&[("plan_ground", None)], "A4", Some(0.05)),
        // Each fits, both do not.
        small(
            &[("elevation_south", None), ("elevation_north", None)],
            "A4",
            Some(0.02),
        ),
        // In part beyond the border.
        small(&[("roof_plan", Some((500.0, 60.0)))], "A2", Some(0.02)),
        small(&[("doors", Some((40.0, 412.0)))], "A2", None),
        // Beyond the edge of the paper.
        small(&[("windows", Some((-5.0, 20.0)))], "A2", None),
    ];
    for def in cases {
        let what = format!("{:?}", def.entries);
        let made = declared(&h, def, &metric());
        assert!(made.sheets.is_empty(), "{what}");
        assert_eq!(codes_of(&made), [codes::E_SHEET_OVERFLOW], "{what}");
        assert_eq!(made.diags[0].severity, Severity::Error);
        assert!(made.diags[0].message.contains("a201"), "{what}");
    }
}

#[test]
fn a_size_that_does_not_exist_is_refused() {
    let h = home(0.0);
    let def = SheetDef {
        size: Some("A7".into()),
        ..sheet_of(&[("plan_ground", None)])
    };
    let made = declared(&h, def, &metric());
    assert!(made.sheets.is_empty());
    assert!(made.diags[0].message.contains("A7"));
}

/// Views without a scale share the largest at which all of them fit the sheet they are declared on.
#[test]
fn views_without_a_scale_take_the_largest_that_fits() {
    let h = home(0.0);
    let entries = [
        ("elevation_south", None),
        ("elevation_east", None),
        ("elevation_north", None),
        ("elevation_west", None),
    ];
    let scale_on = |size: &str| {
        let def = SheetDef {
            size: Some(size.into()),
            ..sheet_of(&entries)
        };
        let made = declared(&h, def, &metric());
        let s = &made.sheets[0];
        check_layout(s);
        let first = s.placed[0].0.scale;
        assert!(s.placed.iter().all(|(d, _)| d.scale == first));
        (1.0 / first).round()
    };
    assert_eq!(scale_on("A2"), 50.0);
    assert_eq!(scale_on("A3"), 100.0);
    assert_eq!(scale_on("A4"), 200.0);
}

#[test]
fn size_alt_is_the_size_in_the_other_system() {
    let h = home(0.0);
    let def = SheetDef {
        size_alt: Some("ANSI D".into()),
        ..sheet_of(&[("plan_ground", None)])
    };
    assert_eq!(&*declared(&h, def.clone(), &metric()).sheets[0].size, "A2");
    let made = declared(&h, def, &imperial());
    assert_eq!(&*made.sheets[0].size, "ANSI D");
    assert_eq!(made.diags, []);
}

/// "The pairs do not scale together exactly, so if the views no longer fit, the sheet steps to the next size up and says so
/// (`N-SHEET-STEPPED`)."
#[test]
fn n_sheet_stepped() {
    // An A3 has 297 - 20 - 16 = 261 mm of room in height, and an ANSI B 279.4 - 36 = 243.4. The hall is 188 mm high at 1:50
    // and 195.8 at 1:48, and its dimensions, marks and title take some 60 mm more.
    let h = hall(8.0, 9.4);
    let def = SheetDef {
        size: Some("A3".into()),
        size_alt: Some("ANSI B".into()),
        scale: Some(0.02),
        ..sheet_of(&[("plan_ground", None)])
    };
    let own = declared(&h, def.clone(), &metric());
    assert_eq!(own.diags, []);
    assert_eq!(&*own.sheets[0].size, "A3");
    let made = declared(&h, def, &imperial());
    assert_eq!(codes_of(&made), [codes::N_SHEET_STEPPED]);
    assert_eq!(made.diags[0].severity, Severity::Note);
    assert_eq!(made.diags[0].subject, Some(A101));
    assert!(made.diags[0].message.contains("ANSI C"));
    assert_eq!(&*made.sheets[0].size, "ANSI C");
    check_layout(&made.sheets[0]);
}

/// A document in feet and inches is declared in ARCH sizes and issued in metric on the A series.
#[test]
fn an_imperial_document_is_issued_in_metric() {
    let mut h = home(0.0);
    h.document.units = UnitSystem::Imperial;
    h.document.module = UnitSystem::Imperial;
    let def = SheetDef {
        size: Some("ARCH C".into()),
        scale: Some(1.0 / 48.0),
        ..sheet_of(&[("plan_ground", None)])
    };
    let made = declared(&h, def.clone(), &imperial());
    assert_eq!(&*made.sheets[0].size, "ARCH C");
    assert_eq!(made.sheets[0].title.scale, "1/4\" = 1'-0\"");
    let made = declared(&h, def, &metric());
    assert_eq!(&*made.sheets[0].size, "A2");
    assert_eq!(made.sheets[0].title.scale, "1:50");
}

/// What dual will print (15.4) is laid out already: both texts are measured, and nothing overlaps.
#[test]
fn a_dual_set_is_laid_out() {
    let h = home(0.0);
    let dual = UnitPolicy {
        secondary: Some(imperial().primary),
        ..metric()
    };
    let made = issue(&h.model(), &automatic(&h), &[], &dual);
    made.sheets.iter().for_each(check_layout);
    let note = &made.sheets[0].title.units_note;
    assert_eq!(
        note,
        "Dimensions in millimetres, feet and inches in brackets; elevations in metres"
    );
}

// ---- The unit policy (13.9) ----

/// "The same model yields a metric set and an imperial set": the same views and the same lines at scales of their own.
/// Whatever differs is text.
#[test]
fn both_sets_draw_the_same_model() {
    let h = home(0.0);
    let set = automatic(&h);
    let lines = |units: &UnitPolicy| -> Vec<(Sym, usize, usize)> {
        issue(&h.model(), &set, &[], units)
            .sheets
            .iter()
            .flat_map(|s| s.placed.iter())
            .map(|(d, _)| {
                let count = |f: fn(&Prim2) -> bool| d.prims.iter().filter(|p| f(p)).count();
                (
                    d.name.clone(),
                    count(|p| matches!(p, Prim2::Region { poche: Some(_), .. })),
                    count(|p| matches!(p, Prim2::Dim { .. })),
                )
            })
            .collect()
    };
    let m = lines(&metric());
    assert_eq!(m, lines(&imperial()));
    assert!(m.iter().any(|(_, cut, dims)| *cut > 0 && *dims > 0));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, failure_persistence: None, ..ProptestConfig::default() })]

    /// Whatever the building's size and turn, all of it is on the sheets, inside the border and clear of the rest.
    #[test]
    fn nothing_overlaps_and_nothing_is_lost(x in 3.0f64..60.0, y in 3.0f64..40.0, imperially in any::<bool>()) {
        let h = hall((x * 100.0).round() / 100.0, (y * 100.0).round() / 100.0);
        let set = automatic(&h);
        let units = if imperially { imperial() } else { metric() };
        let made = issue(&h.model(), &set, &[], &units);
        prop_assert!(made.diags.is_empty(), "{:?}", made.diags);
        made.sheets.iter().for_each(check_layout);
        let count: usize = made.sheets.iter().map(|s| s.placed.len()).sum();
        prop_assert_eq!(count, set.views.len());
    }
}

// ---- Golden sheets ----

/// The whole set of the house as it is issued in each unit system, through the SVG writer.
#[test]
fn golden_sets_of_the_house() {
    let h = home(0.0);
    let set = automatic(&h);
    for (name, units) in [("metric", metric()), ("imperial", imperial())] {
        let made = issue(&h.model(), &set, &[], &units);
        assert_eq!(made.diags, []);
        assert_eq!(made.sheets.len(), 3);
        for s in &made.sheets {
            check_layout(s);
            let out = svg::write(s);
            // The writer leaves out what it cannot draw, with a comment in its place.
            assert!(!out.contains("<!--"), "all of {} is drawn", s.name);
            assert_eq!(out, svg::write(s), "twice the same");
            golden_sheet(&format!("house_{name}_{}", s.name), &out);
        }
    }
}

/// The selection of a view reaches its dimensions and its tags.
#[test]
fn a_view_that_shows_less_says_less() {
    let h = home(0.0);
    let mut set = automatic(&h);
    let not_study = Selector::Not(std::sync::Arc::new(Selector::Block(STUDY_DOOR)));
    set.views[0] = ViewDef {
        show: not_study,
        ..set.views[0].clone()
    };
    let made = issue(&h.model(), &set, &[], &metric());
    assert_eq!(made.diags, []);
    let plan = &made.sheets[0].placed[0].0;
    let has = |id: InstId| {
        plan.prims
            .iter()
            .any(|p| matches!(p, Prim2::Text { src, .. } if *src == id))
    };
    assert!(has(FRONT) && !has(STUDY_DOOR));
}

/// The remedy of `E-SHEET-OVERFLOW` is a smaller extent only where the view is too large. One that would fit alone is told
/// that the sheet is full.
#[test]
fn a_full_sheet_says_that_it_is_full() {
    let h = home(0.0);
    let full = SheetDef {
        scale: Some(0.02),
        ..sheet_of(
            &[
                "plan_ground",
                "roof_plan",
                "section_a",
                "elevation_south",
                "elevation_north",
            ]
            .map(|n| (n, None)),
        )
    };
    let large = SheetDef {
        scale: Some(0.1),
        ..sheet_of(&[("plan_ground", None)])
    };
    for (def, says, does_not) in [
        (full, "beside what else is on it", "an extent of"),
        (large, "an extent of", "beside"),
    ] {
        let made = declared(&h, def, &metric());
        assert_eq!(codes_of(&made), [codes::E_SHEET_OVERFLOW]);
        let message = &made.diags[0].message;
        assert!(
            message.contains(says) && !message.contains(does_not),
            "{message}"
        );
    }
}
