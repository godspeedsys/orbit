//! Schedules and marks (13.8, 10.4). The sizes are those of the house in `draw_util`: a front door in a rough opening of 900
//! by 2100, a study door in one of 800 by 2100, a window of 1800 by 1200 with its sill at 900, and two rooms.

mod draw_util;

use draw_util::*;
use orbit_base::class::class_table;
use orbit_base::draw::{Table, TextPart};
use orbit_base::units::{SlopeFormat, UnitPolicy};
use orbit_core::diag::{codes, Severity};
use orbit_core::draw::schedule::{default_schedules, marks, schedule, Marks, ScheduleDef};
use orbit_core::draw::svg::table_size_mm;
use orbit_core::value::{Selector, Value};
use orbit_core::{InstId, Sym};

fn of_class(class: &str) -> ScheduleDef {
    ScheduleDef {
        inst: DOORS,
        name: format!("{class}s").as_str().into(),
        of: Selector::Class(class.into()),
        columns: Vec::new(),
        group: true,
    }
}

fn table(h: &Fixture, def: &ScheduleDef, units: &UnitPolicy) -> Table {
    let model = h.model();
    schedule(&model, def, &marks(&model), units)
}

fn columns(t: &Table) -> Vec<&str> {
    t.columns.iter().map(|c| &**c).collect()
}

fn rows(t: &Table) -> Vec<Vec<String>> {
    t.rows
        .iter()
        .map(|(_, cells)| {
            assert_eq!(cells.len(), t.columns.len(), "a cell for every column");
            cells.iter().map(|c| words(c)).collect()
        })
        .collect()
}

fn mark_of(m: &Marks, id: InstId) -> &str {
    m.of.get(&id).map_or("", |m| &**m)
}

/// Adds a door of its own type, or of that of another, on the ground floor.
fn add_door(h: &mut Fixture, id: u128, void: f64, extra: &[(&'static str, Value)]) -> InstId {
    let id = InstId(id);
    h.bodiless(id, &format!("door_{}", id.0), "door", "door");
    let mut row = door_row(void, SHELL);
    for (c, v) in extra {
        row.retain(|(name, _)| name != c);
        row.push((*c, v.clone()));
    }
    h.row(id, &row);
    id
}

fn word(s: &str) -> Value {
    Value::Word(s.into())
}

// ---- The house, in both systems ----

const DOOR_COLUMNS: [&str; 11] = [
    "mark",
    "count",
    "width",
    "height",
    "rough_width",
    "rough_height",
    "sill",
    "head",
    "style",
    "level",
    "host",
];

#[test]
fn the_doors_of_the_house_in_metric() {
    let t = table(&home(0.0), &of_class("door"), &metric());
    assert_eq!(&*t.name, "Door schedule");
    assert_eq!(t.schedule, DOORS);
    assert_eq!(columns(&t), DOOR_COLUMNS);
    let expected = [
        [
            "D1", "1", "780", "2040", "900", "2100", "0", "2100", "single", "ground", "shell",
        ],
        [
            "D2",
            "1",
            "680",
            "2040",
            "800",
            "2100",
            "0",
            "2100",
            "single",
            "ground",
            "partition",
        ],
    ];
    assert_eq!(rows(&t), expected);
    let insts: Vec<&Vec<InstId>> = t.rows.iter().map(|(i, _)| i).collect();
    assert_eq!(insts, [&vec![FRONT], &vec![STUDY_DOOR]]);
}

/// Sixteenths of an inch are 1.5875 mm: 780 is 491.3 of them, 2040 is 1285.0, 900 is 566.9, 2100 is 1322.8, 680 is 428.3
/// and 800 is 503.9.
#[test]
fn the_doors_of_the_house_in_imperial() {
    let t = table(&home(0.0), &of_class("door"), &imperial());
    let sizes: Vec<Vec<String>> = rows(&t).into_iter().map(|r| r[2..8].to_vec()).collect();
    let expected = [
        [
            "2'-6 11/16\"",
            "6'-8 5/16\"",
            "2'-11 7/16\"",
            "6'-10 11/16\"",
            "0\"",
            "6'-10 11/16\"",
        ],
        [
            "2'-2 3/4\"",
            "6'-8 5/16\"",
            "2'-7 1/2\"",
            "6'-10 11/16\"",
            "0\"",
            "6'-10 11/16\"",
        ],
    ];
    assert_eq!(sizes, expected);
}

#[test]
fn the_window_of_the_house_in_both() {
    let h = home(0.0);
    let t = table(&h, &of_class("window"), &metric());
    assert_eq!(&*t.name, "Window schedule");
    let names = [
        "mark", "count", "width", "height", "sill", "head", "style", "level", "host",
    ];
    assert_eq!(columns(&t), names);
    assert_eq!(
        rows(&t),
        [["W1", "1", "1800", "1200", "900", "2100", "fixed", "ground", "shell"]]
    );
    // 1133.9, 755.9, 566.9 and 1322.8 sixteenths.
    let t = table(&h, &of_class("window"), &imperial());
    assert_eq!(
        rows(&t)[0][2..6],
        [
            "5'-10 7/8\"",
            "3'-11 1/4\"",
            "2'-11 7/16\"",
            "6'-10 11/16\""
        ]
    );
}

#[test]
fn the_rooms_of_the_house_in_both() {
    let h = home(0.0);
    let t = table(&h, &of_class("space"), &metric());
    assert_eq!(&*t.name, "Room schedule");
    assert_eq!(columns(&t), ["name", "level", "area", "perimeter"]);
    // 4.7 by 4.4 and 2.6 by 4.4; rooms have no marks and are not counted.
    let expected = [
        ["Living", "ground", "20.68 m²", "18200"],
        ["Study", "ground", "11.44 m²", "14000"],
    ];
    assert_eq!(rows(&t), expected);
    // A square foot is 0.09290304 m².
    let t = table(&h, &of_class("space"), &imperial());
    assert_eq!(rows(&t)[0][2], "222.6 sq ft");
    assert_eq!(rows(&t)[1][2], "123.1 sq ft");
}

/// The width a schedule gives is the width the plan dimensions: 13.7, "an opening's segment prints the `rough_width` its
/// schedule row prints".
#[test]
fn the_rough_width_is_what_the_plan_prints() {
    use orbit_base::draw::Prim2;
    use orbit_core::draw::{dims, view};
    let h = home(0.0);
    let model = h.model();
    for units in [metric(), imperial()] {
        let def = h.plan_at(1.2);
        let drawn = view::draw(&model, &def, &units).expect("a plan");
        let view = view::View::resolve(&model, &def, &units).expect("a view");
        let texts: Vec<String> = dims::chains(&model, &def, &view, &drawn, &units)
            .prims
            .iter()
            .filter_map(|p| match p {
                Prim2::Dim { values, .. } => Some(values[0].text.clone()),
                _ => None,
            })
            .collect();
        for row in rows(&table(&h, &of_class("door"), &units)) {
            assert!(texts.contains(&row[4]), "{} in {texts:?}", row[4]);
        }
    }
}

// ---- Marks ----

#[test]
fn marks_number_the_types_in_document_order() {
    let mut h = home(0.0);
    // Two more like the front door, one of them in the other wall on another level, and one like neither.
    let twin = add_door(&mut h, 50, 0.9, &[]);
    let far = add_door(
        &mut h,
        51,
        0.9,
        &[
            ("host", Value::Block(PARTITION)),
            ("level", Value::Block(LOFT)),
        ],
    );
    let wide = add_door(&mut h, 52, 1.6, &[]);
    let model = h.model();
    let m = marks(&model);
    assert_eq!(m.diags, []);
    let got = [FRONT, STUDY_DOOR, twin, far, wide, NORTH_WINDOW].map(|i| mark_of(&m, i));
    assert_eq!(got, ["D1", "D2", "D1", "D1", "D3", "W1"]);
    assert!(!m.of.contains_key(&LIVING), "a room has no mark");
}

/// The mark prefix of every class that has one is the letter of the class table.
#[test]
fn every_class_with_a_prefix_is_marked_with_it() {
    let mut seen = 0;
    for spec in class_table() {
        let mut h = Fixture::empty(orbit_core::num::Frame::WORLD);
        let id = InstId(70);
        h.bodiless(id, "one", &spec.name, &spec.name);
        h.row(id, &[("width", Value::Length(1.0))]);
        let model = h.model();
        let m = marks(&model);
        match &spec.mark {
            Some(prefix) => {
                assert_eq!(mark_of(&m, id), format!("{prefix}1"), "{}", spec.name);
                seen += 1;
            }
            None => assert!(m.of.is_empty(), "{}", spec.name),
        }
    }
    assert_eq!(seen, 4, "glazing, doors, windows and skylights");
}

#[test]
fn a_stated_mark_holds_for_its_type_and_is_not_used_again() {
    let mut h = home(0.0);
    // The type of the study door says D1, so the front door, the first by order, is not D1.
    let named = add_door(&mut h, 50, 0.8, &[("mark", word("D1"))]);
    let model = h.model();
    let m = marks(&model);
    let got = [FRONT, STUDY_DOOR, named].map(|i| mark_of(&m, i));
    assert_eq!(got, ["D2", "D1", "D1"]);
    assert_eq!(m.diags, []);
}

/// Two marks may be stated for two doors that are alike: the author tells them apart.
#[test]
fn two_stated_marks_are_two_types() {
    let mut h = Fixture::empty(orbit_core::num::Frame::WORLD);
    let a = add_door(&mut h, 50, 0.9, &[("mark", word("A"))]);
    let b = add_door(&mut h, 51, 0.9, &[("mark", word("B"))]);
    let c = add_door(&mut h, 52, 0.9, &[]);
    let model = h.model();
    let m = marks(&model);
    // One without a mark is of the first type it is like.
    assert_eq!([a, b, c].map(|i| mark_of(&m, i)), ["A", "B", "A"]);
    assert_eq!(m.diags, []);
}

#[test]
fn w_mark_dup() {
    let mut h = Fixture::empty(orbit_core::num::Frame::WORLD);
    let a = add_door(&mut h, 50, 0.9, &[("mark", word("D7"))]);
    let b = add_door(&mut h, 51, 0.8, &[("mark", word("D7"))]);
    let model = h.model();
    let m = marks(&model);
    assert_eq!([a, b].map(|i| mark_of(&m, i)), ["D7", "D7"], "both stay");
    assert_eq!(m.diags.len(), 1);
    let d = &m.diags[0];
    assert_eq!(d.code, codes::W_MARK_DUP);
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(d.subject, Some(b));
    for name in ["door_50", "door_51", "D7"] {
        assert!(d.message.contains(name), "{name} in {}", d.message);
    }
    // The schedule keeps them on rows of their own.
    let t = schedule(&model, &of_class("door"), &m, &metric());
    assert_eq!(t.rows.len(), 2);
}

/// What tells two types apart, one column at a time.
#[test]
fn instances_are_of_one_type_unless_a_column_differs() {
    let same: [(&'static str, Value); 5] = [
        ("level", Value::Block(LOFT)),
        ("host", Value::Block(PARTITION)),
        ("name", word("other")),
        ("sill_elev", Value::Elev(3.0)),
        // Noise of the lattice.
        ("width", Value::Length(0.78 + 1.0e-6)),
    ];
    let differs: [(&'static str, Value); 5] = [
        ("width", Value::Length(0.781)),
        ("head", Value::Length(2.2)),
        ("style", word("double")),
        // "Every key of an instance's `data` is available as a column."
        ("fire_rating", word("EI30")),
        ("sill", Value::Length(0.02)),
    ];
    let marks_of = |extra: &(&'static str, Value)| {
        let mut h = Fixture::empty(orbit_core::num::Frame::WORLD);
        let a = add_door(&mut h, 50, 0.9, &[]);
        let b = add_door(&mut h, 51, 0.9, std::slice::from_ref(extra));
        let model = h.model();
        let m = marks(&model);
        (mark_of(&m, a).to_owned(), mark_of(&m, b).to_owned())
    };
    for one in &same {
        let (a, b) = marks_of(one);
        assert_eq!(a, b, "{}", one.0);
    }
    for one in &differs {
        let (a, b) = marks_of(one);
        assert_ne!(a, b, "{}", one.0);
    }
}

// ---- Rows ----

#[test]
fn instances_of_one_mark_are_one_row_with_a_count() {
    let mut h = home(0.0);
    h.levels.push(orbit_core::draw::source::DrawLevel {
        inst: LOFT,
        name: "loft".into(),
        elev: 2.7,
        cut: 3.9,
        storey: true,
    });
    add_door(&mut h, 50, 0.9, &[("level", Value::Block(LOFT))]);
    add_door(&mut h, 51, 0.9, &[("host", Value::Block(PARTITION))]);
    let t = table(&h, &of_class("door"), &metric());
    let got = rows(&t);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0][..2], ["D1", "3"]);
    assert_eq!(got[0][9..], ["ground, loft", "shell, partition"]);
    assert_eq!(t.rows[0].0, [FRONT, InstId(50), InstId(51)]);
    // "`group: false` lists every instance on a row of its own."
    let single = ScheduleDef {
        group: false,
        ..of_class("door")
    };
    let t = table(&h, &single, &metric());
    assert!(!columns(&t).contains(&"count"));
    let firsts: Vec<String> = rows(&t).into_iter().map(|r| r[0].clone()).collect();
    assert_eq!(firsts, ["D1", "D1", "D1", "D2"]);
}

#[test]
fn w2_comes_before_w10() {
    let mut h = Fixture::empty(orbit_core::num::Frame::WORLD);
    for i in (1..=11).rev() {
        add_door(&mut h, 50 + i, 0.5 + 0.1 * i as f64, &[]);
    }
    let t = table(&h, &of_class("door"), &metric());
    let firsts: Vec<String> = rows(&t).into_iter().map(|r| r[0].clone()).collect();
    let expected: Vec<String> = (1..=11).map(|i| format!("D{i}")).collect();
    assert_eq!(firsts, expected);
}

#[test]
fn stated_columns_are_what_is_listed() {
    let mut h = home(0.0);
    add_door(
        &mut h,
        50,
        0.9,
        &[
            ("fire_rating", word("EI30")),
            ("sill_elev", Value::Elev(-0.15)),
        ],
    );
    let def = ScheduleDef {
        name: "fire_doors".into(),
        columns: ["name", "fire_rating", "sill_elev", "mark"]
            .map(Sym::from)
            .to_vec(),
        group: false,
        ..of_class("door")
    };
    let t = table(&h, &def, &metric());
    // No name of its own in the table of titles: its words.
    assert_eq!(&*t.name, "Fire doors");
    assert_eq!(columns(&t), ["name", "fire_rating", "sill_elev", "mark"]);
    let expected = [
        ["front", "", "", "D1"],
        ["study_door", "", "", "D2"],
        ["door_50", "EI30", "-0.150", "D3"],
    ];
    assert_eq!(rows(&t), expected);
}

/// Every kind of value a row can hold, in both systems.
#[test]
fn every_value_is_formatted_for_the_sheet() {
    let nothing = "";
    let table_of = |v: &Value, units: &UnitPolicy| {
        let mut h = Fixture::empty(orbit_core::num::Frame::WORLD);
        add_door(&mut h, 50, 0.9, &[("x", v.clone())]);
        let def = ScheduleDef {
            columns: vec!["x".into()],
            group: false,
            ..of_class("door")
        };
        rows(&table(&h, &def, units))[0][0].clone()
    };
    let rows: [(Value, &str, &str); 15] = [
        (Value::Length(0.9), "900", "2'-11 7/16\""),
        (Value::Area(10.0), "10.00 m²", "107.6 sq ft"),
        (Value::Elev(2.7), "+2.700", "+8'-10 5/16\""),
        (Value::Slope(0.5), "6:12", "6:12"),
        (Value::Angle(0.5235987755982988), "30°", "30°"),
        (Value::Number(1.25), "1.25", "1.25"),
        (Value::Number(-0.0), "0", "0"),
        (Value::Percent(0.125), "12.5%", "12.5%"),
        (Value::Ratio(1.0, 2.0), "1:2", "1:2"),
        (Value::Int(3), "3", "3"),
        (Value::Bool(true), "yes", "yes"),
        (word("tilt_turn"), "tilt turn", "tilt turn"),
        (
            Value::Text(vec![TextPart::Lit("R.O. ".into()), TextPart::Length(0.9)].into()),
            "R.O. 900",
            "R.O. 2'-11 7/16\"",
        ),
        (
            Value::List(vec![Value::Length(0.1), Value::Length(0.2)].into()),
            "100, 200",
            "0'-3 15/16\", 0'-7 7/8\"",
        ),
        (Value::Block(InstId(12345)), nothing, nothing),
    ];
    for (value, in_metric, in_imperial) in rows {
        assert_eq!(table_of(&value, &metric()), in_metric, "{value:?}");
        assert_eq!(table_of(&value, &imperial()), in_imperial, "{value:?}");
    }
    let percent = UnitPolicy {
        slope: SlopeFormat::Percent,
        ..metric()
    };
    assert_eq!(table_of(&Value::Slope(0.5), &percent), "50%");
}

#[test]
fn a_hidden_door_is_not_listed() {
    let mut h = home(0.0);
    h.insts.get_mut(&FRONT).expect("the door").hidden = true;
    let t = table(&h, &of_class("door"), &metric());
    assert_eq!(t.rows.len(), 1);
    // Hiding a block does not renumber the others.
    assert_eq!(rows(&t)[0][0], "D2");
}

#[test]
fn a_selection_is_what_is_listed() {
    let h = home(0.0);
    let def = ScheduleDef {
        of: Selector::Block(STUDY_DOOR),
        ..of_class("door")
    };
    assert_eq!(rows(&table(&h, &def, &metric())).len(), 1);
    let none = ScheduleDef {
        of: Selector::Class("skylight".into()),
        ..of_class("door")
    };
    let t = table(&h, &none, &metric());
    assert!(t.rows.is_empty() && t.columns.is_empty());
}

// ---- The default schedules ----

#[test]
fn the_default_schedules_are_those_with_rows() {
    let names = |h: &Fixture| -> Vec<String> {
        default_schedules(&h.model(), named)
            .iter()
            .map(|s| s.name.to_string())
            .collect()
    };
    let mut h = home(0.0);
    assert_eq!(names(&h), ["doors", "windows", "spaces"]);
    for (id, class) in [(60, "stair"), (61, "glazing"), (62, "skylight")] {
        h.bodiless(InstId(id), class, class, class);
        h.row(InstId(id), &[("width", Value::Length(1.0))]);
    }
    let all = [
        "doors",
        "windows",
        "spaces",
        "stairs",
        "glazing",
        "skylights",
    ];
    assert_eq!(names(&h), all);
    let ids: Vec<InstId> = default_schedules(&h.model(), named)
        .iter()
        .map(|s| s.inst)
        .collect();
    assert_eq!(ids, all.map(named));
    assert!(names(&Fixture::empty(orbit_core::num::Frame::WORLD)).is_empty());
}

/// The default columns are those of the class table, with the count of a type and the style of the built-in kinds.
#[test]
fn default_columns_follow_the_class_table() {
    for spec in class_table() {
        let Some((_, expected)) = spec.schedule else {
            continue;
        };
        let mut h = Fixture::empty(orbit_core::num::Frame::WORLD);
        h.bodiless(InstId(60), "one", &spec.name, &spec.name);
        h.row(InstId(60), &[("width", Value::Length(1.0))]);
        let t = table(&h, &of_class(&spec.name), &metric());
        let got: Vec<Sym> = t
            .columns
            .iter()
            .filter(|c| &***c != "count")
            .cloned()
            .collect();
        assert_eq!(got, expected, "{}", spec.name);
        assert_eq!(
            t.columns.len() - got.len(),
            usize::from(spec.mark.is_some())
        );
    }
}

/// The writer can size and draw every one of them, with its title.
#[test]
fn the_writer_takes_the_tables() {
    let h = home(0.0);
    let model = h.model();
    for def in default_schedules(&model, named) {
        for units in [metric(), imperial()] {
            let t = table(&h, &def, &units);
            let size = table_size_mm(&t).expect("a size");
            let bare = Table {
                name: "".into(),
                ..t
            };
            let smaller = table_size_mm(&bare).expect("a size");
            assert!(size.y > smaller.y + 3.5, "room for the title");
        }
    }
}
