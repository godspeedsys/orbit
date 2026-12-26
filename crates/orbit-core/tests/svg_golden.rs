//! Golden SVG sheets built from hand-written IR (13.8, 14): each is compared as text with a file under
//! `tests/golden/svg`, and each is checked to be well-formed XML with the right view box and physical size.
//!
//! After an intended change of the writer, `ORBIT_BLESS=1 cargo test -p orbit-core --test svg_golden` rewrites the files;
//! look at them before committing them.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
use std::path::PathBuf;

use orbit_base::draw::*;
use orbit_base::ids::InstId;
use orbit_base::num::{Plane, V2, V3};
use orbit_base::units::{LengthFormat, SlopeFormat, UnitPolicy, UnitSystem};
use orbit_core::draw::svg;
use proptest::prelude::*;

const SRC: InstId = InstId(1);

// ---- Building IR by hand ----

fn v(x: f64, y: f64) -> V2 {
    V2::new(x, y)
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<V2> {
    vec![v(x0, y0), v(x1, y0), v(x1, y1), v(x0, y1)]
}

fn units(system: UnitSystem) -> UnitPolicy {
    UnitPolicy {
        primary: LengthFormat {
            system,
            metric_m: false,
            round_mm: 1.0,
            inch_den: 16,
            feet_zero: true,
        },
        secondary: None,
        slope: SlopeFormat::Ratio12,
    }
}

fn line(a: V2, b: V2, pen: Pen) -> Prim2 {
    Prim2::Line {
        a,
        b,
        pen,
        src: SRC,
    }
}

fn closed(pts: Vec<V2>, pen: Pen) -> Prim2 {
    Prim2::Polyline {
        pts,
        closed: true,
        pen,
        src: SRC,
    }
}

fn arc(c: V2, r: f64, from: f64, to: f64, pen: Pen) -> Prim2 {
    Prim2::Arc {
        c,
        r,
        from,
        to,
        pen,
        src: SRC,
    }
}

fn poche(outer: Vec<V2>, holes: Vec<Vec<V2>>, hatch: Hatch, material: &str) -> Prim2 {
    Prim2::Region {
        outer,
        holes,
        hatch,
        src: SRC,
        poche: Some(material.into()),
    }
}

fn filled(outer: Vec<V2>, hatch: Hatch) -> Prim2 {
    Prim2::Region {
        outer,
        holes: Vec::new(),
        hatch,
        src: SRC,
        poche: None,
    }
}

fn lit(s: &str) -> TextPart {
    TextPart::Lit(s.to_owned())
}

fn text(at: V2, parts: &[&str], height_mm: f64, anchor: TextAnchor, angle: f64) -> Prim2 {
    Prim2::Text {
        at,
        parts: parts.iter().map(|p| lit(p)).collect(),
        height_mm,
        anchor,
        angle,
        src: SRC,
    }
}

fn value(system: UnitSystem, quanta: i64, text: &str) -> DimValue {
    DimValue {
        system,
        quantum: match system {
            UnitSystem::Metric => 0.001,
            UnitSystem::Imperial => 0.0254 / 16.0,
        },
        quanta,
        text: text.to_owned(),
    }
}

fn mm(quanta: i64) -> Vec<DimValue> {
    vec![value(UnitSystem::Metric, quanta, &quanta.to_string())]
}

struct Dimension {
    a: V2,
    b: V2,
    axis: V3,
    line: f64,
    chain: Option<(u32, u32, Option<u32>)>,
}

fn dim(d: Dimension, values: Vec<DimValue>) -> Prim2 {
    let end = |p: V2| Feature::Nominal(p.with_z(0.0), SRC);
    Prim2::Dim {
        a: d.a,
        b: d.b,
        ends: (end(d.a), end(d.b)),
        axis: d.axis,
        line: d.line,
        values,
        chain: d.chain,
        src: SRC,
    }
}

fn mark(at: V2, label: &str, quanta: i64, text: &str) -> Prim2 {
    Prim2::Mark {
        at,
        of: Feature::Datum(0),
        value: value(UnitSystem::Metric, quanta, text),
        label: label.to_owned(),
        src: SRC,
    }
}

fn drawing(name: &str, kind: &str, scale: f64, extent: Vec<V2>, prims: Vec<Prim2>) -> Drawing {
    let level = kind != "section";
    Drawing {
        view: SRC,
        name: name.into(),
        kind: kind.into(),
        scale,
        units: units(UnitSystem::Metric),
        projection: Projection {
            origin: V3::ZERO,
            x: V3::X,
            y: if level { V3::Y } else { V3::Z },
            cut: level.then(|| Plane::through(V3::new(0.0, 0.0, 1.2), V3::Z)),
            extent,
        },
        prims,
        symbols: Vec::new(),
        omitted: Vec::new(),
    }
}

fn sheet(size: &str, size_mm: V2, placed: Vec<(Drawing, V2)>) -> Sheet {
    Sheet {
        name: "a101".into(),
        size: size.into(),
        size_mm,
        placed,
        tables: Vec::new(),
        title: TitleBlock {
            number: "A101".to_owned(),
            page: (1, 1),
            title: "Test sheet".to_owned(),
            ..TitleBlock::default()
        },
        index: Vec::new(),
    }
}

const A4: V2 = V2::new(297.0, 210.0);
const A3: V2 = V2::new(420.0, 297.0);
const ARCH_A: V2 = V2::new(304.8, 228.6);

// ---- The sheets ----

fn title_block() -> Sheet {
    let mut s = sheet("A3", A3, Vec::new());
    s.title = TitleBlock {
        project: "House & Studio at Mill Run".to_owned(),
        address: "1 Mill Lane, Ohiopyle".to_owned(),
        designer: "Orbit <test>".to_owned(),
        number: "A101".to_owned(),
        page: (1, 7),
        title: "Ground floor plan".to_owned(),
        scale: "1:50".to_owned(),
        units_note: "Dimensions in millimetres, levels in metres".to_owned(),
        date: "2026-03-01".to_owned(),
        north: Some(PI / 6.0),
        notes: [
            "No foundation plan.",
            "No ceiling-height lines under sloping ceilings.",
            "No wall-type or hatch legend.",
            "Support is checked for connectivity only.",
        ]
        .map(str::to_owned)
        .to_vec(),
    };
    s.index = [
        ("A101", "Ground floor plan"),
        ("A102", "Upper floor plan and roof plan"),
        ("A201", "Elevations"),
        ("A301", "Sections"),
    ]
    .map(|(number, title)| (number.to_owned(), title.to_owned()))
    .to_vec();
    s
}

const BRICK: Hatch = Hatch::Lines {
    angle: FRAC_PI_4,
    gap_mm: 1.5,
};
const EARTH: Hatch = Hatch::Lines {
    angle: FRAC_PI_4,
    gap_mm: 3.0,
};
const INSULATION: Hatch = Hatch::Lines {
    angle: 0.0,
    gap_mm: 1.0,
};

/// The corner of a brick house with a door, a concrete core with a flue, and every kind of line a plan has.
fn plan_poche() -> Sheet {
    let walls = vec![
        v(0.0, 0.0),
        v(5.0, 0.0),
        v(5.0, 0.3),
        v(0.3, 0.3),
        v(0.3, 1.0),
        v(0.0, 1.0),
    ];
    let above_door = rect(0.0, 1.9, 0.3, 4.0);
    let core = rect(2.0, 2.0, 3.2, 3.0);
    let flue = rect(2.3, 2.3, 2.9, 2.7);
    let prims = vec![
        poche(walls.clone(), vec![], BRICK, "brick"),
        poche(above_door.clone(), vec![], BRICK, "brick"),
        poche(core.clone(), vec![flue.clone()], Hatch::Dots, "concrete"),
        closed(walls, Pen::Cut),
        closed(above_door, Pen::Cut),
        closed(core, Pen::Cut),
        closed(flue, Pen::Cut),
        // the door: its leaf open at 90 degrees, and a quarter arc
        line(v(0.3, 1.0), v(1.2, 1.0), Pen::Outline),
        arc(v(0.3, 1.0), 0.9, 0.0, FRAC_PI_2, Pen::Fine),
        // the eaves overhead, a buried edge, a centre line, a floor joint
        line(v(-0.6, -0.6), v(5.0, -0.6), Pen::Above),
        line(v(3.6, 0.3), v(3.6, 4.0), Pen::Hidden),
        line(v(-0.6, 2.5), v(5.0, 2.5), Pen::Center),
        line(v(0.3, 3.5), v(5.0, 3.5), Pen::Medium),
        text(v(0.75, 1.3), &["D1"], 2.5, TextAnchor::Middle, 0.0),
    ];
    let extent = rect(-1.0, -1.0, 5.0, 4.0);
    let plan = drawing("plan_ground", "plan", 0.02, extent, prims);
    sheet("A4", A4, vec![(plan, v(40.0, 50.0))])
}

const PENS: [Pen; 9] = [
    Pen::Cut,
    Pen::Outline,
    Pen::Medium,
    Pen::Fine,
    Pen::Hidden,
    Pen::Above,
    Pen::Center,
    Pen::Hatch,
    Pen::Dim,
];

/// One field of every hatch of 13.5 and one line of every pen.
fn hatches_and_pens() -> Sheet {
    let hatches = [
        ("none", Hatch::None),
        ("steel", Hatch::Solid),
        ("brick", BRICK),
        ("stone", Hatch::Cross { gap_mm: 2.0 }),
        ("concrete", Hatch::Dots),
        ("water", Hatch::Dashes { gap_mm: 2.0 }),
        ("earth", EARTH),
        ("insulation", INSULATION),
    ];
    let mut prims = Vec::new();
    for (i, (name, hatch)) in hatches.into_iter().enumerate() {
        let y = i as f64;
        let area = rect(0.0, y, 3.0, y + 0.8);
        prims.push(filled(area.clone(), hatch));
        prims.push(closed(area, Pen::Fine));
        let at = v(3.2, y + 0.3);
        prims.push(text(at, &[name], 2.5, TextAnchor::Start, 0.0));
    }
    for (i, pen) in PENS.into_iter().enumerate() {
        let y = i as f64 * 0.8 + 0.4;
        prims.push(line(v(5.5, y), v(8.5, y), pen));
        let name = format!("{pen:?}");
        let at = v(8.7, y - 0.05);
        prims.push(text(at, &[&name], 2.5, TextAnchor::Start, 0.0));
    }
    let extent = rect(0.0, 0.0, 10.0, 8.0);
    let key = drawing("key", "plan", 0.02, extent, prims);
    sheet("A4", A4, vec![(key, v(20.0, 25.0))])
}

/// The north wall of model A (13.7): 8 m, with a 1.8 m window in the middle, in both unit systems and dual.
fn dimension_chain() -> Sheet {
    let member = |position| Some((0, position, Some(4)));
    let north = |a: f64, b: f64, line, chain| Dimension {
        a: v(a, 6.0),
        b: v(b, 6.0),
        axis: V3::X,
        line,
        chain,
    };
    let west = |a: f64, b: f64, line, chain| Dimension {
        a: v(0.0, a),
        b: v(0.0, b),
        axis: V3::Y,
        line,
        chain,
    };
    let east = |a: f64, b: f64, line, chain| Dimension {
        a: v(8.0, a),
        b: v(8.0, b),
        axis: V3::Y,
        line,
        chain,
    };
    let imperial = |quanta, text| vec![value(UnitSystem::Imperial, quanta, text)];
    let shape = || closed(rect(0.0, 0.0, 8.0, 6.0), Pen::Outline);

    let metric = vec![
        shape(),
        dim(north(0.0, 3.1, 12.0, member(0)), mm(3100)),
        dim(north(3.1, 4.9, 12.0, member(1)), mm(1800)),
        dim(north(4.9, 8.0, 12.0, member(2)), mm(3100)),
        dim(north(0.0, 8.0, 20.0, None), mm(8000)),
        // measured upwards, so a line to the west is to the left of the direction; two segments too short for their text
        dim(west(0.0, 0.1, 12.0, Some((1, 0, Some(8)))), mm(100)),
        dim(west(0.1, 0.2, 12.0, Some((1, 1, Some(8)))), mm(100)),
        dim(west(0.2, 6.0, 12.0, Some((1, 2, Some(8)))), mm(5800)),
        dim(west(0.0, 6.0, 20.0, None), mm(6000)),
        // aligned, between two corners
        dim(
            Dimension {
                a: v(0.0, 0.0),
                b: v(8.0, 6.0),
                axis: V3::new(0.8, 0.6, 0.0),
                line: -4.0,
                chain: None,
            },
            mm(10000),
        ),
        // to the right of the direction, so beyond the line is below the text; the two short ones are in the middle, where
        // the text of the overall stands
        dim(east(0.0, 2.9, -12.0, Some((2, 0, Some(14)))), mm(2900)),
        dim(east(2.9, 3.0, -12.0, Some((2, 1, Some(14)))), mm(100)),
        dim(east(3.0, 3.1, -12.0, Some((2, 2, Some(14)))), mm(100)),
        dim(east(3.1, 6.0, -12.0, Some((2, 3, Some(14)))), mm(2900)),
        dim(east(0.0, 6.0, -20.0, None), mm(6000)),
    ];
    let sixteenths = vec![
        shape(),
        dim(
            north(0.0, 3.1, 12.0, member(0)),
            imperial(1953, "10'-2 1/16\""),
        ),
        dim(
            north(3.1, 4.9, 12.0, member(1)),
            imperial(1134, "5'-10 7/8\""),
        ),
        dim(north(4.9, 8.0, 12.0, member(2)), imperial(1952, "10'-2\"")),
        dim(
            north(0.0, 8.0, 20.0, None),
            vec![
                value(UnitSystem::Imperial, 5039, "26'-2 15/16\""),
                value(UnitSystem::Metric, 8000, "8000"),
            ],
        ),
    ];
    let extent = || rect(0.0, 0.0, 8.0, 6.0);
    let a = drawing("metric", "plan", 0.01, extent(), metric);
    let b = drawing("imperial", "plan", 1.0 / 96.0, extent(), sixteenths);
    sheet("A4", A4, vec![(a, v(40.0, 110.0)), (b, v(40.0, 20.0))])
}

fn rooms(kitchen: [&str; 2], bath: [&str; 2]) -> Vec<Prim2> {
    vec![
        closed(rect(0.0, 0.0, 6.0, 4.0), Pen::Outline),
        text(v(3.0, 2.2), &[kitchen[0]], 3.5, TextAnchor::Middle, 0.0),
        text(v(3.0, 1.8), &[kitchen[1]], 2.5, TextAnchor::Middle, 0.0),
        text(v(0.3, 0.3), &[bath[0]], 2.5, TextAnchor::Start, FRAC_PI_2),
        text(v(5.7, 0.3), &["area ", bath[1]], 2.5, TextAnchor::End, 0.0),
    ]
}

fn door_schedule(rows: &[[&str; 4]]) -> Table {
    Table {
        schedule: SRC,
        name: "".into(),
        columns: ["mark", "width", "rough_width", "sill_elev"]
            .map(Into::into)
            .to_vec(),
        rows: rows
            .iter()
            .map(|row| (vec![SRC], row.iter().map(|c| vec![lit(c)]).collect()))
            .collect(),
    }
}

fn text_metric() -> Sheet {
    let prims = rooms(["Küche", "24.00 m²"], ["Bad <WC>", "4.50 m²"]);
    let plan = drawing("plan", "plan", 0.02, rect(0.0, 0.0, 6.0, 4.0), prims);
    let mut s = sheet("A4", A4, vec![(plan, v(30.0, 100.0))]);
    let doors = door_schedule(&[
        ["D1", "900", "940", "±0.000"],
        ["D2", "1200", "1240", "+2.700"],
    ]);
    s.tables.push((doors, v(30.0, 30.0)));
    s.title.scale = "1:50".to_owned();
    s
}

fn text_imperial() -> Sheet {
    let prims = rooms(["Kitchen", "258.3 sq ft"], ["Bath & WC", "48.4 sq ft"]);
    let extent = rect(0.0, 0.0, 6.0, 4.0);
    let mut plan = drawing("plan", "plan", 1.0 / 48.0, extent, prims);
    plan.units = units(UnitSystem::Imperial);
    let mut s = sheet("ARCH A", ARCH_A, vec![(plan, v(30.0, 100.0))]);
    let doors = door_schedule(&[
        ["D1", "2'-11 7/16\"", "3'-1\"", "0'-0\""],
        ["D2", "3'-11 1/4\"", "4'-0 13/16\"", "+8'-10 5/16\""],
    ]);
    s.tables.push((doors, v(30.0, 30.0)));
    s.title.scale = "1/4\" = 1'-0\"".to_owned();
    s
}

/// A section line on a plan with its two heads, and the section with its level marks.
fn section_mark() -> Sheet {
    let mut plan = vec![
        closed(rect(0.0, 0.0, 6.0, 4.0), Pen::Cut),
        line(v(-0.6, 2.0), v(6.6, 2.0), Pen::Center),
    ];
    for x in [-1.0, 7.0] {
        // the arrow behind the head: the section looks north
        let arrow = vec![v(x - 0.4, 2.0), v(x + 0.4, 2.0), v(x, 2.8)];
        plan.push(filled(arrow, Hatch::Solid));
        plan.push(arc(v(x, 2.0), 0.4, 0.0, TAU, Pen::Outline));
        plan.push(text(v(x, 1.7), &["A"], 2.5, TextAnchor::Middle, 0.0));
    }
    let house = vec![
        v(0.0, 0.0),
        v(6.0, 0.0),
        v(6.0, 2.7),
        v(3.0, 4.2),
        v(0.0, 2.7),
    ];
    let section = vec![
        poche(rect(-1.0, -0.6, 7.0, 0.0), vec![], EARTH, "earth"),
        line(v(-1.0, 0.0), v(7.0, 0.0), Pen::Cut),
        closed(house, Pen::Outline),
        mark(v(7.2, 0.0), "ground", 0, "±0.000"),
        mark(v(7.2, 2.7), "plate", 2700, "+2.700"),
        mark(v(7.2, 4.2), "ridge", 4200, "+4.200"),
        dim(
            Dimension {
                a: v(0.0, 0.0),
                b: v(0.0, 2.7),
                axis: V3::Z,
                line: 8.0,
                chain: None,
            },
            mm(2700),
        ),
    ];
    let a = drawing("plan", "plan", 0.01, rect(-1.0, 0.0, 7.0, 4.0), plan);
    let extent = rect(-1.0, -0.6, 7.0, 4.2);
    let b = drawing("section_a", "section", 0.01, extent, section);
    sheet("A4", A4, vec![(a, v(50.0, 130.0)), (b, v(50.0, 40.0))])
}

// ---- A strict reader for the XML the writer may use ----

#[derive(Debug)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    text: String,
    depth: usize,
}

impl Element {
    fn get(&self, name: &str) -> Option<&str> {
        let mut found = self.attributes.iter().filter(|(n, _)| n == name);
        found.next().map(|(_, value)| value.as_str())
    }
}

fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || "-:_".contains(c))
}

/// Character data with its references resolved.
fn unescape(raw: &str) -> Result<String, String> {
    let legal = |c: char| matches!(c, '\t' | '\n' | '\r' | ' '..='\u{fffd}' | '\u{10000}'..);
    if raw.contains('<') || raw.contains("]]>") || !raw.chars().all(legal) {
        return Err(format!("illegal character in {raw:?}"));
    }
    let mut parts = raw.split('&');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (entity, rest) = part.split_once(';').ok_or("a bare &")?;
        out.push(match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            other => return Err(format!("unknown entity {other:?}")),
        });
        out.push_str(rest);
    }
    Ok(out)
}

type Tag = (String, Vec<(String, String)>);

fn parse_tag(tag: &str) -> Result<Tag, String> {
    let (name, mut rest) = tag.split_at(tag.find(' ').unwrap_or(tag.len()));
    if !is_name(name) {
        return Err(format!("bad element name {name:?}"));
    }
    let mut attributes: Vec<(String, String)> = Vec::new();
    while !rest.is_empty() {
        rest = rest
            .strip_prefix(' ')
            .ok_or("no space before an attribute")?;
        let (key, after) = rest.split_once("=\"").ok_or("a bad attribute")?;
        let (value, after) = after.split_once('"').ok_or("an open quote")?;
        if !is_name(key) || attributes.iter().any(|(n, _)| n == key) {
            return Err(format!("bad or repeated attribute {key:?} in {tag:?}"));
        }
        attributes.push((key.to_owned(), unescape(value)?));
        rest = after;
    }
    Ok((name.to_owned(), attributes))
}

/// Every element in document order, or why the text is not well-formed XML. No general parser: it refuses what the
/// writer has no reason to write (CDATA, a doctype, single quotes).
fn parse_xml(xml: &str) -> Result<Vec<Element>, String> {
    let mut rest = xml
        .strip_prefix("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n")
        .ok_or("no XML declaration")?;
    let mut elements: Vec<Element> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    while let Some(at) = rest.find('<') {
        let (data, tail) = rest.split_at(at);
        let data = unescape(data)?;
        match open.last() {
            Some(&i) => elements[i].text.push_str(&data),
            None if data.trim().is_empty() => {}
            None => return Err(format!("text outside the root: {data:?}")),
        }
        if let Some(comment) = tail.strip_prefix("<!--") {
            let (inside, after) = comment.split_once("-->").ok_or("an open comment")?;
            if inside.contains("--") {
                return Err("-- inside a comment".to_owned());
            }
            rest = after;
            continue;
        }
        let (tag, after) = tail[1..].split_once('>').ok_or("an open tag")?;
        rest = after;
        if let Some(name) = tag.strip_prefix('/') {
            let i = open.pop().ok_or("an end tag that closes nothing")?;
            if elements[i].name != name {
                return Err(format!("</{name}> closes <{}>", elements[i].name));
            }
            continue;
        }
        if open.is_empty() && !elements.is_empty() {
            return Err("a second root element".to_owned());
        }
        let (tag, empty) = match tag.strip_suffix('/') {
            Some(tag) => (tag, true),
            None => (tag, false),
        };
        let (name, attributes) = parse_tag(tag)?;
        elements.push(Element {
            name,
            attributes,
            text: String::new(),
            depth: open.len(),
        });
        if !empty {
            open.push(elements.len() - 1);
        }
    }
    if !open.is_empty() || !rest.trim().is_empty() || elements.is_empty() {
        return Err("the document does not end with its root element".to_owned());
    }
    Ok(elements)
}

// ---- Checks every sheet passes ----

/// Well-formed, at physical size (one user unit is one millimetre), and complete: every pattern named is defined.
fn check(sheet: &Sheet, out: &str) -> Vec<Element> {
    let elements = parse_xml(out).unwrap_or_else(|e| panic!("not well-formed: {e}\n{out}"));
    let root = &elements[0];
    assert_eq!(root.name, "svg");
    assert_eq!(root.get("xmlns"), Some("http://www.w3.org/2000/svg"));
    let (w, h) = (sheet.size_mm.x, sheet.size_mm.y);
    assert_eq!(root.get("width"), Some(format!("{w}mm").as_str()));
    assert_eq!(root.get("height"), Some(format!("{h}mm").as_str()));
    let view_box = format!("0 0 {w} {h}");
    assert_eq!(root.get("viewBox"), Some(view_box.as_str()));

    let patterns: Vec<&str> = elements
        .iter()
        .filter(|e| e.name == "pattern")
        .filter_map(|e| e.get("id"))
        .collect();
    for e in &elements {
        for (name, value) in &e.attributes {
            if name.starts_with("data-") {
                continue;
            }
            assert!(!value.contains("NaN") && !value.contains("inf"), "{e:?}");
            if let Some(id) = value.strip_prefix("url(#") {
                assert!(patterns.contains(&id.trim_end_matches(')')), "{e:?}");
            }
        }
    }
    elements
}

fn golden(name: &str, sheet: &Sheet) -> Vec<Element> {
    let out = svg::write(sheet);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden/svg")
        .join(format!("{name}.svg"));
    if std::env::var_os("ORBIT_BLESS").is_some() {
        std::fs::write(&path, &out).expect("the golden directory can be written");
    }
    let kept = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; see the head of this file", path.display()));
    for (i, (new, old)) in out.lines().zip(kept.lines()).enumerate() {
        assert_eq!(new, old, "{name}.svg line {}", i + 1);
    }
    assert!(out == kept, "{name}.svg differs in length");
    check(sheet, &out)
}

fn texts(elements: &[Element]) -> Vec<&str> {
    let texts = elements.iter().filter(|e| e.name == "text");
    texts.map(|e| e.text.as_str()).collect()
}

fn assert_texts(elements: &[Element], expected: &[&str]) {
    let texts = texts(elements);
    for e in expected {
        assert!(texts.contains(e), "{e:?} in {texts:?}");
    }
}

/// The path drawn with a pen of this width.
fn path_of_width<'a>(elements: &'a [Element], width: &str) -> &'a str {
    elements
        .iter()
        .find(|e| e.name == "path" && e.get("stroke-width") == Some(width))
        .and_then(|e| e.get("d"))
        .expect("a path of that width is drawn")
}

/// The points of a path of straight lines, as the file gives them.
fn points(d: &str) -> Vec<V2> {
    d.split(['M', 'L', 'Z'])
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (x, y) = p.split_once(' ').expect("a point is two numbers");
            v(x.parse().expect("a number"), y.parse().expect("a number"))
        })
        .collect()
}

// ---- The golden sheets ----

#[test]
fn golden_title_block() {
    let elements = golden("title_block", &title_block());
    assert_texts(
        &elements,
        &[
            "A101",
            "Sheet 1 of 7",
            "Ground floor plan",
            "Scale: 1:50",
            "Date: 2026-03-01",
            "Orbit <test>",
            "N",
            "Sheet index",
            "A301",
            "Notes",
            "4.",
        ],
    );
    assert_eq!(elements[1].name, "title");
    assert_eq!(elements[1].text, "A101 Ground floor plan");
}

#[test]
fn golden_plan_poche() {
    let elements = golden("plan_poche", &plan_poche());
    let poche: Vec<_> = elements
        .iter()
        .filter_map(|e| Some((e.get("data-poche")?, e.get("fill")?)))
        .collect();
    // Two walls of one material share one pattern.
    assert_eq!(
        poche,
        [
            ("brick", "url(#h1)"),
            ("brick", "url(#h1)"),
            ("concrete", "url(#h2)")
        ]
    );
    // The core at 1:50: 1.2 m by 1 m is 24 mm by 20 mm, with the flue as a second loop.
    let core = elements
        .iter()
        .find(|e| e.get("data-poche") == Some("concrete"))
        .and_then(|e| e.get("d"))
        .expect("the core is drawn");
    assert_eq!(core.matches('Z').count(), 2);
    let pts = points(core);
    assert_eq!(pts[0], v(100.0, 210.0 - 110.0));
    assert_eq!(pts[2] - pts[0], v(24.0, -20.0));
}

#[test]
fn golden_hatches_and_pens() {
    let elements = golden("hatches_and_pens", &hatches_and_pens());
    let patterns = elements.iter().filter(|e| e.name == "pattern");
    assert_eq!(patterns.count(), 6, "all but none and solid");
}

#[test]
fn golden_dimension_chain() {
    let elements = golden("dimension_chain", &dimension_chain());
    assert_texts(
        &elements,
        &[
            "3100",
            "1800",
            "8000",
            "10'-2 1/16\"",
            "5'-10 7/8\"",
            "10'-2\"",
            "26'-2 15/16\" [8000]",
        ],
    );
}

#[test]
fn golden_text_metric() {
    let elements = golden("text_metric", &text_metric());
    assert_texts(
        &elements,
        &["Küche", "24.00 m²", "Bad <WC>", "area 4.50 m²", "±0.000"],
    );
}

#[test]
fn golden_text_imperial() {
    let elements = golden("text_imperial", &text_imperial());
    assert_texts(
        &elements,
        &[
            "258.3 sq ft",
            "Bath & WC",
            "2'-11 7/16\"",
            "rough width",
            "Scale: 1/4\" = 1'-0\"",
        ],
    );
}

#[test]
fn golden_section_mark() {
    let elements = golden("section_mark", &section_mark());
    let circles: Vec<_> = elements.iter().filter(|e| e.name == "circle").collect();
    assert_eq!(circles.len(), 2);
    assert!(circles.iter().all(|c| c.get("r") == Some("4")));
    let texts = texts(&elements);
    assert_eq!(texts.iter().filter(|t| **t == "A").count(), 2);
    assert!(texts.contains(&"plate +2.700"));
}

// ---- Behaviour across sheets ----

/// Every size of 13.8.
#[test]
fn sizes_13_8_are_physical() {
    let inch = 25.4;
    for (name, w, h) in [
        ("A4", 297.0, 210.0),
        ("A3", 420.0, 297.0),
        ("A2", 594.0, 420.0),
        ("A1", 841.0, 594.0),
        ("A0", 1189.0, 841.0),
        ("ARCH A", 12.0 * inch, 9.0 * inch),
        ("ARCH B", 18.0 * inch, 12.0 * inch),
        ("ARCH C", 24.0 * inch, 18.0 * inch),
        ("ARCH D", 36.0 * inch, 24.0 * inch),
        ("ARCH E", 48.0 * inch, 36.0 * inch),
        ("ANSI A", 11.0 * inch, 8.5 * inch),
        ("ANSI B", 17.0 * inch, 11.0 * inch),
        ("ANSI C", 22.0 * inch, 17.0 * inch),
        ("ANSI D", 34.0 * inch, 22.0 * inch),
        ("ANSI E", 44.0 * inch, 34.0 * inch),
    ] {
        let out = svg::write(&sheet(name, v(w, h), Vec::new()));
        let elements = parse_xml(&out).expect("well-formed");
        let side = |key: &str| -> f64 {
            let text = elements[0].get(key).expect("a size");
            text.trim_end_matches("mm").parse().expect("a number")
        };
        assert!((side("width") - w).abs() < 1e-3, "{name}");
        assert!((side("height") - h).abs() < 1e-3, "{name}");
        let area = svg::drawing_area(v(w, h));
        assert!(area.size().x > 0.0 && area.size().y > 0.0, "{name}");
    }
}

/// The scales of 13.8: a metre of model takes `1000 · scale` millimetres of paper.
#[test]
fn scales_13_8_are_true() {
    for denominator in [
        20.0, 24.0, 48.0, 50.0, 75.0, 96.0, 100.0, 200.0, 240.0, 480.0, 500.0,
    ] {
        let extent = rect(0.0, 0.0, 3.0, 4.0);
        let measured = vec![line(v(0.0, 0.0), v(3.0, 4.0), Pen::Outline)];
        let d = drawing("d", "plan", 1.0 / denominator, extent, measured);
        let out = svg::write(&sheet("A3", A3, vec![(d, v(20.0, 20.0))]));
        let elements = parse_xml(&out).expect("well-formed");
        let pts = points(path_of_width(&elements, "0.35"));
        let length = (pts[1] - pts[0]).length();
        assert!(
            (length - 5000.0 / denominator).abs() < 2e-3,
            "1:{denominator}"
        );
        assert_eq!(pts[0], v(20.0, 277.0));
    }
}

#[test]
fn primitives_keep_the_order_of_the_ir() {
    let order = |swap: bool| {
        let mut prims = vec![
            line(v(0.0, 0.0), v(1.0, 0.0), Pen::Cut),
            filled(rect(0.0, 0.0, 1.0, 1.0), Hatch::Solid),
        ];
        if swap {
            prims.reverse();
        }
        let d = drawing("d", "plan", 0.02, rect(0.0, 0.0, 1.0, 1.0), prims);
        let out = svg::write(&sheet("A4", A4, vec![(d, v(20.0, 20.0))]));
        let elements = parse_xml(&out).expect("well-formed");
        let start = elements
            .iter()
            .position(|e| e.get("data-view").is_some())
            .expect("the drawing has a group");
        let depth = elements[start].depth;
        elements[start + 1..]
            .iter()
            .take_while(|e| e.depth > depth)
            .map(|e| e.get("fill").is_some())
            .collect::<Vec<_>>()
    };
    assert_eq!(order(false), [false, true]);
    assert_eq!(order(true), [true, false]);
}

#[test]
fn a_part_with_no_place_on_paper_does_not_spoil_the_sheet() {
    let prims = vec![
        line(v(f64::NAN, 0.0), v(1.0, 0.0), Pen::Cut),
        filled(rect(0.0, 0.0, 1.0, 1.0), Hatch::Cross { gap_mm: 0.0 }),
        text(v(0.5, 0.5), &["kept"], 2.5, TextAnchor::Middle, 0.0),
    ];
    let d = drawing("d", "plan", 0.02, rect(0.0, 0.0, 1.0, 1.0), prims);
    let s = sheet("A4", A4, vec![(d, v(20.0, 20.0))]);
    let out = svg::write(&s);
    assert_eq!(out.matches("<!-- left out").count(), 2);
    assert_texts(&check(&s, &out), &["kept"]);
}

#[test]
fn the_xml_reader_refuses_what_is_not_well_formed() {
    let head = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
    for bad in [
        "",
        "<a>",
        "<a></b>",
        "<a/><b/>",
        "<a>&</a>",
        "<a>&nbsp;</a>",
        "<a x=\"1\" x=\"2\"/>",
        "<a x=\"<\"/>",
        "<a x=1/>",
        "<a>\u{1}</a>",
        "<a/>tail",
        "<a><!-- -- --></a>",
    ] {
        assert!(parse_xml(&format!("{head}{bad}")).is_err(), "{bad}");
    }
    assert!(parse_xml(&format!("{head}<a x=\"&lt;\">b<c/></a>\n")).is_ok());
    assert!(parse_xml("<a/>").is_err());
}

/// 13.1: `Model::sheets` hands over formatted cells. A schedule with a quantity in it has no size and is not drawn; the
/// rest of the sheet is.
#[test]
fn a_schedule_that_was_not_formatted_does_not_spoil_the_sheet() {
    let mut s = text_metric();
    let good = s.tables[0].0.clone();
    s.tables[0].0.rows[1].1[2] = vec![TextPart::Length(1.24)];
    assert!(svg::table_size_mm(&good).is_some());
    assert_eq!(svg::table_size_mm(&s.tables[0].0), None);
    s.tables.push((good, v(150.0, 30.0)));
    let out = svg::write(&s);
    let elements = check(&s, &out);
    assert_eq!(out.matches("<!-- left out").count(), 1);
    let marks = texts(&elements).into_iter().filter(|t| *t == "D2").count();
    assert_eq!(marks, 1, "the other schedule is drawn");
}

// ---- Properties ----

fn any_coordinate() -> impl Strategy<Value = f64> {
    prop_oneof![
        12 => -50.0..50.0f64,
        1 => prop::num::f64::ANY,
    ]
}

fn any_point() -> impl Strategy<Value = V2> {
    (any_coordinate(), any_coordinate()).prop_map(|(x, y)| v(x, y))
}

fn any_pen() -> impl Strategy<Value = Pen> {
    prop::sample::select(PENS.to_vec())
}

fn any_hatch() -> impl Strategy<Value = Hatch> {
    prop_oneof![
        Just(Hatch::None),
        Just(Hatch::Solid),
        Just(Hatch::Dots),
        (any_coordinate(), any_coordinate())
            .prop_map(|(angle, gap_mm)| Hatch::Lines { angle, gap_mm }),
        any_coordinate().prop_map(|gap_mm| Hatch::Cross { gap_mm }),
        any_coordinate().prop_map(|gap_mm| Hatch::Dashes { gap_mm }),
    ]
}

fn any_prim() -> impl Strategy<Value = Prim2> {
    let pts = || prop::collection::vec(any_point(), 0..6);
    let holes = prop::collection::vec(pts(), 0..3);
    prop_oneof![
        (any_point(), any_point(), any_pen()).prop_map(|(a, b, pen)| line(a, b, pen)),
        (pts(), any_pen()).prop_map(|(pts, pen)| closed(pts, pen)),
        (
            any_point(),
            any_coordinate(),
            any_coordinate(),
            any_coordinate(),
            any_pen()
        )
            .prop_map(|(c, r, from, to, pen)| arc(c, r, from, to, pen)),
        (pts(), holes, any_hatch(), any::<String>())
            .prop_map(|(outer, holes, hatch, m)| poche(outer, holes, hatch, &m)),
        (
            any_point(),
            any::<String>(),
            any_coordinate(),
            any_coordinate()
        )
            .prop_map(|(at, s, h, angle)| text(at, &[&s], h, TextAnchor::End, angle)),
        (any_point(), any_coordinate()).prop_map(|(at, q)| Prim2::Text {
            at,
            parts: vec![lit("R.O. "), TextPart::Length(q)],
            height_mm: 2.5,
            anchor: TextAnchor::Start,
            angle: 0.0,
            src: SRC,
        }),
        (any_point(), any_point(), any_coordinate(), any::<String>()).prop_map(
            |(a, b, line, s)| {
                let d = Dimension {
                    a,
                    b,
                    axis: V3::new(b.y, a.x, 1.0),
                    line,
                    chain: Some((0, 1, None)),
                };
                dim(d, vec![value(UnitSystem::Metric, 1, &s)])
            }
        ),
        (any_point(), any::<String>(), any::<String>())
            .prop_map(|(at, label, s)| mark(at, &label, 1, &s)),
    ]
}

/// What a text reads back as: white space is a space, and what XML cannot carry is replaced.
fn carried(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' => ' ',
            c if c < ' ' => '\u{fffd}',
            c => c,
        })
        .collect()
}

proptest! {
    /// Whatever the IR holds, the file is well-formed, at size, free of numbers that are none, and the same every time.
    #[test]
    fn any_ir_gives_a_well_formed_sheet(
        prims in prop::collection::vec(any_prim(), 0..12),
        extent in prop::collection::vec(any_point(), 0..5),
        name in any::<String>(),
        notes in prop::collection::vec(any::<String>(), 0..8),
        north in prop::option::of(any_coordinate()),
        at in any_point(),
    ) {
        let d = drawing(&name, &name, 0.02, extent, prims);
        let mut s = sheet("A4", A4, vec![(d, at)]);
        s.tables.push((door_schedule(&[[&name, "", "a", "b"]]), at));
        s.title.title = name;
        s.title.notes = notes;
        s.title.north = north;
        let out = svg::write(&s);
        prop_assert_eq!(&out, &svg::write(&s.clone()));
        check(&s, &out);
    }

    /// No text is changed on its way into the file, markup included.
    #[test]
    fn text_survives_the_file(s in "[ -~\u{a0}-\u{2ff}\t\n\u{0}-\u{3}]{1,20}") {
        let prims = vec![text(v(0.0, 0.0), &[&s], 2.5, TextAnchor::Start, 0.0)];
        let d = drawing("d", "plan", 0.02, rect(0.0, 0.0, 1.0, 1.0), prims);
        let mut sheet = sheet("A4", A4, vec![(d, v(20.0, 20.0))]);
        sheet.title = TitleBlock::default();
        let elements = parse_xml(&svg::write(&sheet)).expect("well-formed");
        let carried = carried(&s);
        prop_assert_eq!(texts(&elements), vec![carried.as_str()]);
    }

    /// Every point of a line survives in its place, to the micrometre of paper.
    #[test]
    fn polylines_keep_their_points(
        pts in prop::collection::vec((-5.0..5.0f64, -5.0..5.0f64), 2..9),
        denominator in 10.0..500.0f64,
    ) {
        let pts: Vec<V2> = pts.into_iter().map(|(x, y)| v(x, y)).collect();
        let prims = vec![closed(pts.clone(), Pen::Medium)];
        let extent = rect(-5.0, -5.0, 5.0, 5.0);
        let d = drawing("d", "plan", 1.0 / denominator, extent, prims);
        let s = sheet("A3", A3, vec![(d, v(20.0, 30.0))]);
        let elements = parse_xml(&svg::write(&s)).expect("well-formed");
        let read = points(path_of_width(&elements, "0.25"));
        let mm = 1000.0 / denominator;
        prop_assert_eq!(read.len(), pts.len());
        for (p, q) in pts.iter().zip(read) {
            let want = v(20.0 + (p.x + 5.0) * mm, 297.0 - 30.0 - (p.y + 5.0) * mm);
            prop_assert!((want - q).length() < 1e-3, "{:?} {:?}", want, q);
        }
    }
}
