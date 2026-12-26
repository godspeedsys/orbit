//! Adversarial tests of the SVG writer (13.1, 13.5, 13.7, 13.8, 13.9). Written by a reviewer who did not write the
//! writer. Every expected value is worked out here from the specification or by hand, never by asking the writer.
//!
//! All sheets are read back with a small reader of the subset of SVG the writer emits (one element a line).
//!
//! The first review found what these pin, and they stay as regression tests: the `leader_text_*` tests and
//! `the_golden_dimension_chain_has_no_text_with_a_line_through_it` (a text moved to where witness lines ran through it),
//! `an_upright_dimension_reads_from_the_right_whichever_way_the_lattice_leans`,
//! `a_point_on_the_dimension_line_to_rounding_is_on_it` and `a_very_long_text_does_not_overflow_the_width_sum`.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_6, PI};

use orbit_base::draw::*;
use orbit_base::ids::InstId;
use orbit_base::num::{RES, V2, V3};
use orbit_base::units::{LengthFormat, SlopeFormat, UnitPolicy, UnitSystem};
use orbit_core::draw::svg;

const SRC: InstId = InstId(7);
/// Paper used for most tests: A4 landscape.
const A4: V2 = V2::new(297.0, 210.0);

// ---- IR by hand ----

fn v(x: f64, y: f64) -> V2 {
    V2::new(x, y)
}

fn policy(system: UnitSystem) -> UnitPolicy {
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

fn projection(x: V3, y: V3, extent: Vec<V2>) -> Projection {
    Projection {
        origin: V3::ZERO,
        x,
        y,
        cut: None,
        extent,
    }
}

fn drawing(scale: f64, projection: Projection, prims: Vec<Prim2>) -> Drawing {
    Drawing {
        view: SRC,
        name: "v".into(),
        kind: "plan".into(),
        scale,
        units: policy(UnitSystem::Metric),
        projection,
        prims,
        symbols: Vec::new(),
        omitted: Vec::new(),
    }
}

/// A drawing whose view coordinates are paper millimetres: scale 1:1000 (a metre is a millimetre), no extent (so the
/// view's origin is what is placed), placed at the corner of the paper.
fn paper_drawing(prims: Vec<Prim2>) -> (Drawing, V2) {
    let plan = projection(V3::X, V3::Y, Vec::new());
    (drawing(0.001, plan, prims), V2::ZERO)
}

fn sheet(size_mm: V2, placed: Vec<(Drawing, V2)>) -> Sheet {
    Sheet {
        name: "s1".into(),
        size: "A4".into(),
        size_mm,
        placed,
        tables: Vec::new(),
        title: TitleBlock::default(),
        index: Vec::new(),
    }
}

fn metric(quanta: i64) -> Vec<DimValue> {
    vec![DimValue {
        system: UnitSystem::Metric,
        quantum: 0.001,
        quanta,
        text: quanta.to_string(),
    }]
}

fn dim(
    a: V2,
    b: V2,
    axis: V3,
    line: f64,
    chain: Option<(u32, u32, Option<u32>)>,
    values: Vec<DimValue>,
) -> Prim2 {
    Prim2::Dim {
        a,
        b,
        ends: (
            Feature::Nominal(a.with_z(0.0), SRC),
            Feature::Nominal(b.with_z(0.0), SRC),
        ),
        axis,
        line,
        values,
        chain,
        src: SRC,
    }
}

// ---- Reading the file back ----

#[derive(Debug, Clone)]
struct El {
    name: String,
    raw: String,
    text: String,
}

impl El {
    fn attr(&self, key: &str) -> Option<&str> {
        let start = self.raw.find(&format!(" {key}=\""))? + key.len() + 3;
        let len = self.raw[start..].find('"')?;
        Some(&self.raw[start..start + len])
    }

    fn num(&self, key: &str) -> f64 {
        self.attr(key)
            .unwrap_or_else(|| panic!("no {key} in {}", self.raw))
            .parse()
            .unwrap_or_else(|_| panic!("{key} is no number in {}", self.raw))
    }
}

/// The elements inside the `<g data-view>` group (or `data-table`, `data-title`), in order.
fn group(out: &str, marker: &str) -> Vec<El> {
    let mut inside = false;
    let mut els = Vec::new();
    for l in out.lines() {
        if l.starts_with("<g ") && l.contains(marker) {
            inside = true;
            continue;
        }
        if inside && l == "</g>" {
            break;
        }
        if !inside || l.starts_with("<!--") {
            continue;
        }
        let tag_end = l.find('>').expect("an element");
        let head = &l[1..tag_end];
        let name = head.split([' ', '/']).next().unwrap_or_default().to_owned();
        let text = match l.rfind("</") {
            Some(close) if close > tag_end => l[tag_end + 1..close].to_owned(),
            _ => String::new(),
        };
        els.push(El {
            name,
            raw: head.to_owned(),
            text,
        });
    }
    els
}

fn view(out: &str) -> Vec<El> {
    group(out, "data-view")
}

/// The straight segments of path data made of M, L, H, V and Z, in paper coordinates (y up) for a sheet `h` high.
fn segments(d: &str, h: f64) -> Vec<(V2, V2)> {
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    for c in d.chars() {
        if c.is_ascii_alphabetic() {
            if !current.trim().is_empty() {
                tokens.push(current.trim().to_owned());
            }
            current = String::new();
            tokens.push(c.to_string());
        } else {
            current.push(c);
        }
    }
    if !current.trim().is_empty() {
        tokens.push(current.trim().to_owned());
    }
    let numbers = |s: &str| -> Vec<f64> {
        s.split_whitespace()
            .map(|n| n.parse().expect("a number in path data"))
            .collect()
    };
    let mut out = Vec::new();
    let (mut at, mut start) = (V2::ZERO, V2::ZERO);
    let mut i = 0;
    while i < tokens.len() {
        let command = tokens[i].clone();
        let args = match tokens.get(i + 1) {
            Some(t) if !t.chars().all(|c| c.is_ascii_alphabetic()) => {
                i += 1;
                numbers(t)
            }
            _ => Vec::new(),
        };
        i += 1;
        match command.as_str() {
            "M" => {
                at = v(args[0], h - args[1]);
                start = at;
            }
            "L" => {
                let to = v(args[0], h - args[1]);
                out.push((at, to));
                at = to;
            }
            "H" => {
                let to = v(args[0], at.y);
                out.push((at, to));
                at = to;
            }
            "V" => {
                let to = v(at.x, h - args[0]);
                out.push((at, to));
                at = to;
            }
            "Z" => {
                out.push((at, start));
                at = start;
            }
            other => panic!("path command {other} in {d}"),
        }
    }
    out
}

/// A text as it lies on the paper: the point of its anchor on the baseline, the unit vector it reads along, and what
/// it says.
struct Lettering {
    at: V2,
    along: V2,
    text: String,
    size: f64,
    anchor: String,
}

fn lettering(e: &El, h: f64) -> Lettering {
    assert_eq!(e.name, "text", "{e:?}");
    let at = v(e.num("x"), h - e.num("y"));
    // rotate(t x y) turns clockwise on the screen by t degrees, so counter-clockwise on paper by -t.
    let turn = match e.attr("transform") {
        None => 0.0,
        Some(t) => {
            let inner = t
                .strip_prefix("rotate(")
                .and_then(|t| t.strip_suffix(')'))
                .unwrap_or_else(|| panic!("an unexpected transform {t}"));
            let parts: Vec<f64> = inner
                .split_whitespace()
                .map(|n| n.parse().expect("a number"))
                .collect();
            assert!(
                (parts[1] - e.num("x")).abs() < 1e-9 && (parts[2] - e.num("y")).abs() < 1e-9,
                "a text must turn about its own anchor: {e:?}"
            );
            -parts[0]
        }
    };
    let t = turn.to_radians();
    Lettering {
        at,
        along: v(t.cos(), t.sin()),
        text: e
            .text
            .replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
        size: e.num("font-size"),
        anchor: e.attr("text-anchor").unwrap_or("start").to_owned(),
    }
}

/// Helvetica's standard widths of the digits and the few characters these tests print, in thousandths of the font size
/// (Adobe's AFM for Helvetica).
fn afm(c: char) -> f64 {
    match c {
        '0'..='9' => 556.0,
        ' ' => 278.0,
        '\'' => 191.0,
        '"' => 355.0,
        '-' => 333.0,
        '/' => 278.0,
        '[' | ']' => 278.0,
        other => panic!("no width for {other:?} in this test"),
    }
}

/// The width on paper of a text whose capitals are `cap_mm` high. Helvetica's capitals are 718 thousandths.
fn width_mm(text: &str, cap_mm: f64) -> f64 {
    text.chars().map(afm).sum::<f64>() / 1000.0 * cap_mm / 0.718
}

/// Does the segment p to q pass through the box that a middle-anchored text of capitals `cap` high and `width` wide
/// covers, shrunk by `margin` all round?
fn crosses(l: &Lettering, width: f64, cap: f64, margin: f64, p: V2, q: V2) -> bool {
    let up = l.along.perp();
    let local = |p: V2| v((p - l.at).dot(l.along), (p - l.at).dot(up));
    let (p, q) = (local(p), local(q));
    let (x0, x1) = (-width / 2.0 + margin, width / 2.0 - margin);
    let (y0, y1) = (margin, cap - margin);
    // Liang–Barsky
    let d = q - p;
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (dp, lo, hi) in [(d.x, x0 - p.x, x1 - p.x), (d.y, y0 - p.y, y1 - p.y)] {
        if dp.abs() < 1e-12 {
            if lo > 0.0 || hi < 0.0 {
                return false;
            }
        } else {
            let (a, b) = (lo / dp, hi / dp);
            let (a, b) = if a < b { (a, b) } else { (b, a) };
            t0 = t0.max(a);
            t1 = t1.min(b);
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

fn write_paper(prims: Vec<Prim2>) -> String {
    svg::write(&sheet(A4, vec![paper_drawing(prims)]))
}

/// The one text of a view.
fn only_text(out: &str) -> Lettering {
    let els = view(out);
    let mut texts = els.iter().filter(|e| e.name == "text");
    let first = texts.next().unwrap_or_else(|| panic!("no text in\n{out}"));
    assert!(texts.next().is_none(), "one text expected in\n{out}");
    lettering(first, A4.y)
}

/// Every straight segment a view strokes with the pen of this width.
fn strokes(out: &str, width: &str) -> Vec<(V2, V2)> {
    view(out)
        .iter()
        .filter(|e| e.name == "path" && e.attr("stroke-width") == Some(width))
        .flat_map(|e| segments(e.attr("d").expect("path data"), A4.y))
        .collect()
}

fn close(a: V2, b: V2) -> bool {
    (a - b).length() < 2e-3
}

fn has_segment(all: &[(V2, V2)], p: V2, q: V2) -> bool {
    all.iter()
        .any(|(a, b)| (close(*a, p) && close(*b, q)) || (close(*a, q) && close(*b, p)))
}

// =====================================================================================================================
// 13.7 / 13.8: a segment too short for its text
// =====================================================================================================================

/// "A segment too short for its text has the text moved out on a leader" (13.7), and a `Dim` is drawn with "witness
/// lines from the two points, the line at its offset" (13.8). A text is moved so that it can be read: wherever the
/// writer puts it, the dimension's own witness lines, which by 13.8 run from each point to the dimension line, must not
/// run through it.
///
/// A 2 mm segment ("100" at 1:50) lettered "100": Helvetica gives 3 × 556 = 1668 thousandths of 2.5 / 0.718 mm, which
/// is 5.81 mm, so the text is wider than the segment and both witness lines, 2 mm apart, lie under any text centred on
/// the segment between the points and the line.
fn leader_text_is_clear_of_its_witness_lines(line: f64, position: u32) {
    let (a, b) = (v(100.0, 100.0), v(102.0, 100.0));
    let out = write_paper(vec![dim(
        a,
        b,
        V3::X,
        line,
        Some((0, position, None)),
        metric(100),
    )]);
    let text = only_text(&out);
    assert_eq!(text.text, "100");
    let width = width_mm("100", 2.5);
    assert!((width - 5.808).abs() < 1e-3, "{width}");
    // The witness lines by 13.8: from each point to the dimension line, which is `line` mm from the points.
    for p in [a, b] {
        let foot = v(p.x, p.y + line);
        assert!(
            !crosses(&text, width, 2.5, 0.2, p, foot),
            "line {line}, chain position {position}: the witness line from ({}, {}) to ({}, {}) runs through the \
             text \"100\" standing at ({}, {}):\n{out}",
            p.x,
            p.y,
            foot.x,
            foot.y,
            text.at.x,
            text.at.y
        );
    }
}

#[test]
fn leader_text_north_side_even_member() {
    leader_text_is_clear_of_its_witness_lines(12.0, 0);
}

#[test]
fn leader_text_north_side_odd_member() {
    leader_text_is_clear_of_its_witness_lines(12.0, 1);
}

#[test]
fn leader_text_south_side_even_member() {
    leader_text_is_clear_of_its_witness_lines(-12.0, 0);
}

#[test]
fn leader_text_south_side_odd_member() {
    leader_text_is_clear_of_its_witness_lines(-12.0, 1);
}

/// The same on the second and third tiers (8 mm further out each, 13.7), where the witness lines are longer.
#[test]
fn leader_text_outer_tiers() {
    for line in [20.0, 28.0, -20.0, -28.0] {
        for position in [0, 1, 2, 3] {
            leader_text_is_clear_of_its_witness_lines(line, position);
        }
    }
}

/// A single dimension (no chain) that is too short, drawn on the default side of 13.7 (`side: right`, which the
/// writer's head comment makes a negative `line`).
#[test]
fn leader_text_single_dimension_default_side() {
    let (a, b) = (v(100.0, 100.0), v(102.0, 100.0));
    let out = write_paper(vec![dim(a, b, V3::X, -12.0, None, metric(100))]);
    let text = only_text(&out);
    let width = width_mm("100", 2.5);
    for p in [a, b] {
        let foot = v(p.x, p.y - 12.0);
        assert!(
            !crosses(&text, width, 2.5, 0.2, p, foot),
            "the witness line at x = {} runs through the text at ({}, {}):\n{out}",
            p.x,
            text.at.x,
            text.at.y
        );
    }
}

// =====================================================================================================================
// Tolerances: what is far below the resolution of the file must not change the file
// =====================================================================================================================

/// An interior chain runs through the building (13.7), so its witness points stand on the dimension line: `line` is 0.
/// On a plan that is not square to the model the second point is on the line only to rounding. The file is written to
/// a micrometre of paper, so two IRs that differ by 1e-12 mm must give the same file.
#[test]
fn a_point_on_the_dimension_line_to_rounding_is_on_it() {
    let a = v(100.0, 100.0);
    let file = |dy: f64| {
        write_paper(vec![dim(
            a,
            v(140.0, 100.0 + dy),
            V3::X,
            0.0,
            Some((0, 0, None)),
            metric(2000),
        )])
    };
    let exact = file(0.0);
    for dy in [1e-12, -1e-12] {
        assert_eq!(
            file(dy),
            exact,
            "a second point {dy} mm off the dimension line changes what is drawn"
        );
    }
}

/// The lattice step is 2^-20 m. "The lattice holds no decimal millimetre exactly, so a 12.5 mm board is 12.4998 mm at
/// one place and 12.5008 mm at another" (13.7): two anchors that share an x differ by a lattice step once they are
/// cell vertices. An aligned dimension between two such points three metres apart is upright for every purpose of the
/// system (the step is a third of `T_ON`), and at 1:50 the two files differ by 0.00002 mm of paper, below the file's
/// resolution. It must be lettered as an upright dimension either way: read from the right of the sheet, which is the
/// writer's own stated convention ("the text reads from the bottom of the sheet or from its right") and ISO 129's.
#[test]
fn an_upright_dimension_reads_from_the_right_whichever_way_the_lattice_leans() {
    let turn = |lean: f64| {
        let (a, b) = (v(1.0, 1.0), v(1.0 + lean, 4.0));
        let plan = projection(V3::X, V3::Y, vec![v(0.0, 0.0), v(6.0, 5.0)]);
        let aligned = (b - a).with_z(0.0);
        let d = drawing(
            0.02,
            plan,
            vec![dim(a, b, aligned, 12.0, None, metric(3000))],
        );
        let out = svg::write(&sheet(A4, vec![(d, v(40.0, 40.0))]));
        let text = only_text(&out);
        (text.along, text.at, out)
    };
    let (exact, exact_at, _) = turn(0.0);
    assert!(
        (exact - v(0.0, 1.0)).length() < 1e-6,
        "an upright dimension reads upwards: {exact:?}"
    );
    for lean in [RES, -RES] {
        let (along, at, out) = turn(lean);
        assert!(
            (along - v(0.0, 1.0)).length() < 1e-3,
            "leaning {lean} m in 3 m, the text reads along ({}, {}) and not upwards:\n{out}",
            along.x,
            along.y
        );
        assert!(
            (at - exact_at).length() < 0.01,
            "leaning {lean} m in 3 m, the text moved from {exact_at:?} to {at:?}"
        );
    }
}

// =====================================================================================================================
// 13.8: the one convention of a dimension, on geometry the engineer did not try
// =====================================================================================================================

/// A dimension along a wall at 30 degrees, on a plan at 1:50 placed away from the corner of the paper. By hand:
/// a = (1, 1) m, b = a + 2 m · (cos 30, sin 30); the extent's corner (0, 0) stands at (40, 30) mm, so on paper
/// a = (60, 50) and b = (60 + 34.641, 50 + 20). The line is 10 mm to the left of a→b: left is (-sin 30, cos 30) =
/// (-0.5, 0.866), so the feet are (55, 58.660) and (89.641, 78.660), and the text reads at +30 degrees from the middle
/// of the line, on its upper side.
#[test]
fn oblique_dimension_by_hand() {
    let a = v(1.0, 1.0);
    let dir = v(FRAC_PI_6.cos(), FRAC_PI_6.sin());
    let b = a + dir * 2.0;
    let plan = projection(V3::X, V3::Y, vec![v(0.0, 0.0), v(6.0, 5.0)]);
    let d = drawing(
        0.02,
        plan,
        vec![dim(a, b, dir.with_z(0.0), 10.0, None, metric(2000))],
    );
    let out = svg::write(&sheet(A4, vec![(d, v(40.0, 30.0))]));
    let lines = strokes(&out, "0.18");
    let (foot_a, foot_b) = (v(55.0, 58.660), v(89.641, 78.660));
    assert!(has_segment(&lines, foot_a, foot_b), "{lines:?}");
    // Each witness line is square to the dimension line and reaches it from its point.
    let left = v(-0.5, 0.75f64.sqrt());
    for (p, foot) in [(v(60.0, 50.0), foot_a), (v(94.641, 70.0), foot_b)] {
        let witness = lines
            .iter()
            .find(|(s, e)| {
                let along = (*e - *s).normalized().expect("a line");
                along.cross(left).abs() < 1e-3 && (*s - p).cross(left).abs() < 2e-3
            })
            .unwrap_or_else(|| panic!("no witness line from {p:?} in {lines:?}"));
        let (near, far) = (
            (witness.0 - p).dot(left).min((witness.1 - p).dot(left)),
            (witness.0 - p).dot(left).max((witness.1 - p).dot(left)),
        );
        assert!(
            (0.0..=2.0).contains(&near),
            "it starts at the point: {near}"
        );
        assert!(far >= 10.0 - 2e-3, "it reaches the line at {foot:?}: {far}");
        assert!(far <= 13.0, "and stops soon after: {far}");
    }
    let text = only_text(&out);
    assert_eq!(text.text, "2000");
    assert_eq!(text.anchor, "middle");
    assert!((text.along - dir).length() < 1e-4, "{:?}", text.along);
    let middle = (foot_a + foot_b) * 0.5;
    let off = text.at - middle;
    assert!(off.dot(dir).abs() < 2e-3, "centred on the segment: {off:?}");
    let above = off.dot(dir.perp());
    assert!(
        above > 0.0 && above < 3.0,
        "above the line and near it: {above}"
    );
    // 2.5 mm capitals in Helvetica.
    assert!((text.size * 0.718 - 2.5).abs() < 1e-3, "{}", text.size);
}

/// A view that looks south shows model +x to the left: `projection.x` is -X. The dimension's `axis` is a model
/// direction (13.1) and the sign of `line` is about the paper, so the same witness points with the same `line` must be
/// drawn the same whether the model axis arrives as +X or -X.
#[test]
fn dimension_in_a_view_that_mirrors_the_model_axis() {
    let file = |axis: V3| {
        let looking_south = projection(V3::new(-1.0, 0.0, 0.0), V3::Z, Vec::new());
        let d = drawing(
            0.001,
            looking_south,
            vec![dim(
                v(50.0, 50.0),
                v(90.0, 50.0),
                axis,
                12.0,
                None,
                metric(4000),
            )],
        );
        svg::write(&sheet(A4, vec![(d, V2::ZERO)]))
    };
    let (plus, minus) = (file(V3::X), file(V3::new(-1.0, 0.0, 0.0)));
    assert_eq!(plus, minus);
    // From a to b is to the right on paper, so its left is up: the line is at y = 62.
    let lines = strokes(&plus, "0.18");
    assert!(
        has_segment(&lines, v(50.0, 62.0), v(90.0, 62.0)),
        "{lines:?}"
    );
    let text = only_text(&plus);
    assert!((text.along - v(1.0, 0.0)).length() < 1e-9);
    assert!(text.at.y > 62.0 && text.at.y < 65.0, "{:?}", text.at);
}

/// A height on a section: the axis is model Z, which the view shows as its y.
#[test]
fn vertical_dimension_on_a_section() {
    let section = projection(V3::X, V3::Z, Vec::new());
    let d = drawing(
        0.001,
        section,
        vec![dim(
            v(50.0, 50.0),
            v(50.0, 104.0),
            V3::Z,
            8.0,
            None,
            metric(2700),
        )],
    );
    let out = svg::write(&sheet(A4, vec![(d, V2::ZERO)]));
    let lines = strokes(&out, "0.18");
    // Upwards, left is -x.
    assert!(
        has_segment(&lines, v(42.0, 50.0), v(42.0, 104.0)),
        "{lines:?}"
    );
    let text = only_text(&out);
    assert!((text.along - v(0.0, 1.0)).length() < 1e-6, "reads upwards");
    assert!((text.at.y - 77.0).abs() < 2e-3, "{:?}", text.at);
    assert!(
        text.at.x < 42.0 && text.at.x > 39.0,
        "on the upper side for a reader at the right: {:?}",
        text.at
    );
}

/// A chain along a facade with a jog: the second point stands 2 m (40 mm at 1:50) behind the first. Both witness
/// lines must end on one dimension line, 12 mm outside the first point.
#[test]
fn chain_segment_across_a_jog() {
    let (a, b) = (v(100.0, 100.0), v(160.0, 60.0));
    let out = write_paper(vec![dim(
        a,
        b,
        V3::X,
        12.0,
        Some((0, 0, None)),
        metric(3000),
    )]);
    let lines = strokes(&out, "0.18");
    assert!(
        has_segment(&lines, v(100.0, 112.0), v(160.0, 112.0)),
        "{lines:?}"
    );
    let reaches = |x: f64, from: f64| {
        lines.iter().any(|(s, e)| {
            (s.x - x).abs() < 2e-3
                && (e.x - x).abs() < 2e-3
                && s.y.min(e.y) <= from + 1.0 + 2e-3
                && s.y.min(e.y) >= from - 2e-3
                && s.y.max(e.y) >= 112.0
        })
    };
    assert!(reaches(100.0, 100.0), "{lines:?}");
    assert!(reaches(160.0, 60.0), "{lines:?}");
}

/// 13.9: "Dual: primary, then secondary in brackets: `12'-6" [3810]`", and 13.8: "its strings are emitted as they
/// stand in the IR".
#[test]
fn dual_dimension_text_13_9() {
    let values = vec![
        DimValue {
            system: UnitSystem::Imperial,
            quantum: 0.0254 / 16.0,
            quanta: 2400,
            text: "12'-6\"".to_owned(),
        },
        DimValue {
            system: UnitSystem::Metric,
            quantum: 0.001,
            quanta: 3810,
            text: "3810".to_owned(),
        },
    ];
    let out = write_paper(vec![dim(
        v(50.0, 50.0),
        v(150.0, 50.0),
        V3::X,
        12.0,
        None,
        values,
    )]);
    assert_eq!(only_text(&out).text, "12'-6\" [3810]");
}

// =====================================================================================================================
// 13.1: primitives on the paper
// =====================================================================================================================

/// A drawing is placed by the lower left corner of its extent (8.5: "to place it by its lower left corner on the
/// paper"), at any scale, with an extent that does not start at the view's origin.
#[test]
fn placement_with_an_extent_away_from_the_origin() {
    for (denominator, mm) in [(50.0, 20.0), (48.0, 1000.0 / 48.0), (96.0, 1000.0 / 96.0)] {
        let extent = vec![v(-3.0, 2.0), v(5.0, 2.0), v(5.0, 9.0), v(-3.0, 9.0)];
        let plan = projection(V3::X, V3::Y, extent);
        let prims = vec![Prim2::Polyline {
            pts: vec![v(-3.0, 2.0), v(-2.0, 2.0), v(-2.0, 4.5)],
            closed: false,
            pen: Pen::Outline,
            src: SRC,
        }];
        let d = drawing(1.0 / denominator, plan, prims);
        let out = svg::write(&sheet(v(841.0, 594.0), vec![(d, v(25.0, 35.0))]));
        let lines: Vec<(V2, V2)> = view(&out)
            .iter()
            .filter(|e| e.name == "path")
            .flat_map(|e| segments(e.attr("d").expect("d"), 594.0))
            .collect();
        assert!(
            has_segment(&lines, v(25.0, 35.0), v(25.0 + mm, 35.0)),
            "{lines:?}"
        );
        assert!(
            has_segment(&lines, v(25.0 + mm, 35.0), v(25.0 + mm, 35.0 + 2.5 * mm)),
            "{lines:?}"
        );
    }
}

/// An arc's radius is a model length and is scaled; its angles are counter-clockwise on the paper. A door swing at
/// 1:50: centre (2, 1) m, radius 0.9 m, from 0 to 90 degrees. The extent's corner (0, 0) is at (30, 40) mm, so the
/// centre is at (70, 60), the radius is 18 mm, the arc starts at (88, 60) and ends at (70, 78), going over the upper
/// right. In SVG (y down) that is sweep flag 0.
#[test]
fn arc_is_scaled_and_turns_counter_clockwise() {
    let plan = projection(V3::X, V3::Y, vec![v(0.0, 0.0), v(6.0, 4.0)]);
    let prims = vec![Prim2::Arc {
        c: v(2.0, 1.0),
        r: 0.9,
        from: 0.0,
        to: FRAC_PI_2,
        pen: Pen::Fine,
        src: SRC,
    }];
    let d = drawing(0.02, plan, prims);
    let out = svg::write(&sheet(A4, vec![(d, v(30.0, 40.0))]));
    let els = view(&out);
    let path = els.iter().find(|e| e.name == "path").expect("an arc");
    assert_eq!(path.attr("d"), Some("M88 150A18 18 0 0 0 70 132"), "{out}");
    assert_eq!(path.attr("stroke-width"), Some("0.18"));
}

/// The same arc the other way round, and one of three quarters: every point the path names lies on the circle, and
/// the path ends where the arc ends.
#[test]
fn arc_pieces_lie_on_the_circle() {
    for (from, to) in [
        (FRAC_PI_2, 0.0),
        (0.3, 0.3 + 1.5 * PI),
        (-2.0, 1.0),
        (5.0, -0.5),
    ] {
        let (c, r) = (v(150.0, 100.0), 37.5);
        let out = write_paper(vec![Prim2::Arc {
            c,
            r,
            from,
            to,
            pen: Pen::Hidden,
            src: SRC,
        }]);
        let els = view(&out);
        let d = els[0].attr("d").expect("d").to_owned();
        let (start, rest) = d[1..].split_once('A').expect("an arc");
        let point = |s: &str| {
            let n: Vec<f64> = s
                .split_whitespace()
                .map(|n| n.parse().expect("number"))
                .collect();
            v(n[n.len() - 2], A4.y - n[n.len() - 1])
        };
        let on = |t: f64| c + v(t.cos(), t.sin()) * r;
        assert!(close(point(start), on(from)), "{d}");
        let pieces: Vec<&str> = rest.split('A').collect();
        let mut last = point(start);
        let mut turned = 0.0;
        for piece in &pieces {
            let n: Vec<f64> = piece
                .split_whitespace()
                .map(|n| n.parse().expect("number"))
                .collect();
            assert_eq!(n.len(), 7, "{d}");
            assert!(
                (n[0] - r).abs() < 1e-9 && (n[1] - r).abs() < 1e-9,
                "the radius: {d}"
            );
            assert_eq!(n[3], 0.0, "no piece is more than a half turn: {d}");
            // counter-clockwise on paper is sweep 0 in a file whose y runs down
            assert_eq!(n[4], if to > from { 0.0 } else { 1.0 }, "{d}");
            let p = point(piece);
            assert!(((p - c).length() - r).abs() < 2e-3, "{d}");
            let step = (last - c).cross(p - c).atan2((last - c).dot(p - c));
            assert!(step.abs() <= FRAC_PI_2 + 1e-3, "{d}");
            turned += step;
            last = p;
        }
        assert!(close(last, on(to)), "{d}");
        assert!((turned - (to - from)).abs() < 1e-3, "{turned} in {d}");
        assert_eq!(
            els[0].attr("stroke-dasharray"),
            Some("2 1"),
            "13.5: hidden is 2 mm on, 1 mm off"
        );
    }
}

/// A text's angle is counter-clockwise (the document's convention for every angle), about its own anchor, and its
/// height is a paper length whatever the scale of the drawing.
#[test]
fn text_angle_anchor_and_height() {
    for (scale, mm) in [(0.02, 20.0), (0.002, 2.0)] {
        let plan = projection(V3::X, V3::Y, vec![v(0.0, 0.0), v(6.0, 4.0)]);
        let prims = vec![Prim2::Text {
            at: v(2.0, 1.0),
            parts: vec![
                TextPart::Lit("R.O. ".to_owned()),
                TextPart::Lit("900".to_owned()),
            ],
            height_mm: 3.5,
            anchor: TextAnchor::End,
            angle: FRAC_PI_6,
            src: SRC,
        }];
        let d = drawing(scale, plan, prims);
        let out = svg::write(&sheet(A4, vec![(d, v(30.0, 40.0))]));
        let els = view(&out);
        let text = lettering(&els[0], A4.y);
        assert!(close(text.at, v(30.0 + 2.0 * mm, 40.0 + mm)), "{out}");
        assert!(
            (text.along - v(FRAC_PI_6.cos(), FRAC_PI_6.sin())).length() < 1e-4,
            "{out}"
        );
        assert_eq!(text.anchor, "end");
        assert_eq!(text.text, "R.O. 900");
        assert!((text.size * 0.718 - 3.5).abs() < 1e-3, "{}", text.size);
    }
}

/// 13.5, every hatch named there, read from the patterns: the distance between lines and their direction on paper.
#[test]
fn hatches_13_5_spacing_and_direction() {
    let square = |hatch: Hatch, x: f64| Prim2::Region {
        outer: vec![v(x, 20.0), v(x + 20.0, 20.0), v(x + 20.0, 40.0), v(x, 40.0)],
        holes: Vec::new(),
        hatch,
        src: SRC,
        poche: None,
    };
    let lines = |angle: f64, gap_mm: f64| Hatch::Lines { angle, gap_mm };
    let out = write_paper(vec![
        square(lines(FRAC_PI_4, 1.5), 20.0),          // brick, timber
        square(lines(FRAC_PI_4, 3.0), 50.0),          // earth
        square(lines(0.0, 1.0), 80.0),                // insulation
        square(lines(-FRAC_PI_4, 1.5), 110.0),        // the mirror image of brick
        square(Hatch::Cross { gap_mm: 2.0 }, 140.0),  // stone, rubble
        square(Hatch::Dashes { gap_mm: 2.0 }, 170.0), // water
    ]);
    let patterns: Vec<&str> = out.lines().filter(|l| l.starts_with("<pattern ")).collect();
    assert_eq!(patterns.len(), 6, "{out}");
    let attr = |l: &str, key: &str| -> String {
        let start = l.find(&format!(" {key}=\"")).expect(key) + key.len() + 3;
        let len = l[start..].find('"').expect("quote");
        l[start..start + len].to_owned()
    };
    // One horizontal line a tile, turned as a whole: the lines are one tile height apart.
    for (i, (gap, turn)) in [
        ("1.5", "rotate(-45)"),
        ("3", "rotate(-45)"),
        ("1", "rotate(0)"),
        ("1.5", "rotate(45)"),
    ]
    .into_iter()
    .enumerate()
    {
        let p = patterns[i];
        assert_eq!(attr(p, "height"), gap, "{p}");
        assert_eq!(attr(p, "patternUnits"), "userSpaceOnUse", "{p}");
        assert_eq!(attr(p, "patternTransform"), turn, "{p}");
        assert_eq!(attr(p, "stroke-width"), "0.13", "13.5: the hatch pen");
        let d = attr(p, "d");
        let segs = segments(&d, 0.0);
        assert_eq!(segs.len(), 1, "{p}");
        assert!(
            (segs[0].0.y - segs[0].1.y).abs() < 1e-9,
            "a line along the tile: {p}"
        );
        let width: f64 = attr(p, "width").parse().expect("number");
        assert!(
            (segs[0].0.x - segs[0].1.x).abs() >= width - 1e-9,
            "the line crosses its tile, so it is unbroken: {p}"
        );
    }
    // Crossed lines 2 mm apart: one line each way in a 2 mm tile.
    let cross = patterns[4];
    assert_eq!(attr(cross, "width"), "2");
    assert_eq!(attr(cross, "height"), "2");
    let segs = segments(&attr(cross, "d"), 0.0);
    assert_eq!(segs.len(), 2);
    let d0 = segs[0].1 - segs[0].0;
    let d1 = segs[1].1 - segs[1].0;
    assert!(
        d0.dot(d1).abs() < 1e-9,
        "the two sets are square to each other"
    );
    // Broken horizontal lines 2 mm apart: no turn, rows 2 mm apart, every row broken.
    let water = patterns[5];
    assert!(!water.contains("patternTransform"), "{water}");
    let (w, h): (f64, f64) = (
        attr(water, "width").parse().expect("number"),
        attr(water, "height").parse().expect("number"),
    );
    let segs = segments(&attr(water, "d"), 0.0);
    let mut rows: Vec<f64> = segs.iter().map(|(a, _)| -a.y).collect();
    rows.sort_by(f64::total_cmp);
    rows.dedup();
    assert!(
        segs.iter().all(|(a, b)| (a.y - b.y).abs() < 1e-9),
        "{water}"
    );
    for pair in rows.windows(2) {
        assert!((pair[1] - pair[0] - 2.0).abs() < 1e-9, "{rows:?}");
    }
    assert!(
        (h - (rows[rows.len() - 1] - rows[0]) - 2.0).abs() < 1e-9,
        "the tile repeats at the same spacing: {water}"
    );
    for row in &rows {
        let inked: f64 = segs
            .iter()
            .filter(|(a, _)| (-a.y - row).abs() < 1e-9)
            .map(|(a, b)| (a.x - b.x).abs())
            .sum();
        assert!(inked > 0.0 && inked < w, "row {row} is broken: {water}");
    }
    // Every region names a pattern that exists, in order of first use.
    let fills: Vec<String> = view(&out)
        .iter()
        .filter_map(|e| e.attr("fill").map(str::to_owned))
        .collect();
    assert_eq!(
        fills,
        ["url(#h1)", "url(#h2)", "url(#h3)", "url(#h4)", "url(#h5)", "url(#h6)"]
    );
}

/// A region with a hole, and a hole wound the same way as the outline: the hole stays a hole (even-odd), and the
/// region keeps its poche material.
#[test]
fn region_with_holes_wound_either_way() {
    let outer = vec![v(20.0, 20.0), v(60.0, 20.0), v(60.0, 50.0), v(20.0, 50.0)];
    let hole = vec![v(30.0, 30.0), v(40.0, 30.0), v(40.0, 40.0), v(30.0, 40.0)];
    let mut reversed = hole.clone();
    reversed.reverse();
    for hole in [hole, reversed] {
        let out = write_paper(vec![Prim2::Region {
            outer: outer.clone(),
            holes: vec![hole],
            hatch: Hatch::Solid,
            src: SRC,
            poche: Some("steel \"S355\" <hot & rolled>".into()),
        }]);
        let els = view(&out);
        assert_eq!(els[0].attr("fill-rule"), Some("evenodd"), "{out}");
        assert_eq!(els[0].attr("fill"), Some("#000"));
        assert_eq!(
            els[0].attr("data-poche"),
            Some("steel &quot;S355&quot; &lt;hot &amp; rolled&gt;")
        );
        assert_eq!(segments(els[0].attr("d").expect("d"), A4.y).len(), 8);
    }
}

/// An elevation mark stands at the projected height of its feature (13.10) and prints its label and its value's text
/// as they stand.
#[test]
fn mark_at_its_height() {
    let section = projection(V3::X, V3::Z, vec![v(-1.0, -1.0), v(9.0, 6.0)]);
    let prims = vec![Prim2::Mark {
        at: v(8.5, 2.7),
        of: Feature::Datum(1),
        value: DimValue {
            system: UnitSystem::Imperial,
            quantum: 0.0254 / 16.0,
            quanta: 1701,
            text: "+8'-10 5/16\"".to_owned(),
        },
        label: "loft".to_owned(),
        src: SRC,
    }];
    let d = drawing(1.0 / 48.0, section, prims);
    let out = svg::write(&sheet(A4, vec![(d, v(20.0, 20.0))]));
    let els = view(&out);
    let mm = 1000.0 / 48.0;
    let at = v(20.0 + 9.5 * mm, 20.0 + 3.7 * mm);
    let lines: Vec<(V2, V2)> = els
        .iter()
        .filter(|e| e.name == "path")
        .flat_map(|e| segments(e.attr("d").expect("d"), A4.y))
        .collect();
    // Some stroke is level, at the mark's height, through the mark's point.
    assert!(
        lines.iter().any(|(a, b)| (a.y - at.y).abs() < 2e-3
            && (b.y - at.y).abs() < 2e-3
            && a.x.min(b.x) <= at.x
            && a.x.max(b.x) >= at.x),
        "{lines:?} {at:?}"
    );
    let text = els.iter().find(|e| e.name == "text").expect("a text");
    assert_eq!(lettering(text, A4.y).text, "loft +8'-10 5/16\"");
}

// =====================================================================================================================
// 13.8: sheets, schedules, title block
// =====================================================================================================================

/// Physical size in millimetres for portrait and for sizes with a fraction, and nothing drawn outside the paper by the
/// writer's own furniture (border and title strip).
#[test]
fn portrait_and_fractional_sizes_are_physical() {
    for (w, h) in [
        (210.0, 297.0),
        (215.9, 279.4),
        (841.0, 1189.0),
        (863.6, 558.8),
    ] {
        let mut s = sheet(v(w, h), Vec::new());
        s.title = TitleBlock {
            project: "Project".to_owned(),
            number: "A1".to_owned(),
            title: "Plan".to_owned(),
            page: (1, 2),
            scale: "1:50".to_owned(),
            date: "2026-01-01".to_owned(),
            north: Some(0.0),
            notes: vec!["One note.".to_owned()],
            ..TitleBlock::default()
        };
        let out = svg::write(&s);
        let root = out.lines().nth(1).expect("the root");
        assert!(root.contains(&format!("width=\"{w}mm\"")), "{root}");
        assert!(root.contains(&format!("height=\"{h}mm\"")), "{root}");
        assert!(root.contains(&format!("viewBox=\"0 0 {w} {h}\"")), "{root}");
        for e in group(&out, "data-title") {
            if e.name == "path" {
                for (a, b) in segments(e.attr("d").expect("d"), h) {
                    for p in [a, b] {
                        assert!(
                            p.x >= 10.0 - 1e-9
                                && p.x <= w - 10.0 + 1e-9
                                && p.y >= 10.0 - 1e-9
                                && p.y <= h - 10.0 + 1e-9,
                            "{p:?} is outside the border of a {w} by {h} sheet"
                        );
                    }
                }
            }
            if e.name == "text" {
                let l = lettering(&e, h);
                assert!(
                    l.at.x >= w - 70.0
                        && l.at.x <= w - 10.0
                        && l.at.y >= 10.0
                        && l.at.y <= h - 10.0,
                    "{:?} {}",
                    l.at,
                    l.text
                );
            }
        }
    }
}

/// Title block, 13.8: every item the paragraph lists is on the sheet, "sheet n of N" included, and the strings arrive
/// whole.
#[test]
fn title_block_13_8_lists_everything() {
    let mut s = sheet(v(594.0, 420.0), Vec::new());
    s.title = TitleBlock {
        project: "Bear Run".to_owned(),
        address: "1491 Mill Run Rd".to_owned(),
        designer: "Kaufmann & Sons".to_owned(),
        number: "A-201".to_owned(),
        page: (3, 12),
        title: "Elevations".to_owned(),
        scale: "1/4\" = 1'-0\"".to_owned(),
        units_note: "Feet and inches".to_owned(),
        date: "1936-10-01".to_owned(),
        north: Some(0.5),
        notes: vec!["No foundation plan.".to_owned()],
    };
    s.index = vec![("A-101".to_owned(), "Plans".to_owned())];
    let out = svg::write(&s);
    let texts: Vec<String> = group(&out, "data-title")
        .iter()
        .filter(|e| e.name == "text")
        .map(|e| lettering(e, 420.0).text)
        .collect();
    let all = texts.join("\n");
    for wanted in [
        "Bear Run",
        "1491 Mill Run Rd",
        "Kaufmann & Sons",
        "A-201",
        "3 of 12",
        "Elevations",
        "1/4\" = 1'-0\"",
        "Feet and inches",
        "1936-10-01",
        "No foundation plan.",
        "A-101",
        "Plans",
    ] {
        assert!(all.contains(wanted), "{wanted:?} is not in {texts:?}");
    }
    assert!(texts.iter().any(|t| t == "N"), "a north arrow: {texts:?}");
}

/// "On plans a north arrow turned by `document.north`" (13.8). With `north` 0 the arrow points up the sheet; turned by
/// a quarter (counter-clockwise, as every angle of the document) it points to the left.
#[test]
fn north_arrow_turns_counter_clockwise() {
    let tip = |north: f64| {
        let mut s = sheet(A4, Vec::new());
        s.title.north = Some(north);
        let out = svg::write(&s);
        let els = group(&out, "data-title");
        let circle = els
            .iter()
            .find(|e| e.name == "circle")
            .expect("the arrow's circle");
        let centre = v(circle.num("cx"), A4.y - circle.num("cy"));
        let head = els
            .iter()
            .find(|e| e.name == "path" && e.attr("fill") == Some("#000"))
            .expect("the arrow head");
        let pts = segments(head.attr("d").expect("d"), A4.y);
        // The head is an isosceles triangle: its tip is the corner farthest from the centre.
        let far = pts
            .iter()
            .map(|(a, _)| *a)
            .max_by(|a, b| (*a - centre).length().total_cmp(&(*b - centre).length()))
            .expect("a triangle");
        (far - centre).normalized().expect("a direction")
    };
    assert!((tip(0.0) - v(0.0, 1.0)).length() < 1e-3);
    assert!((tip(FRAC_PI_2) - v(-1.0, 0.0)).length() < 1e-3);
    assert!((tip(-FRAC_PI_2) - v(1.0, 0.0)).length() < 1e-3);
}

/// A schedule as 13.8 describes it: a header from the columns and a row for every row of the table, every cell
/// inside its own box, and the size the layout is told (`table_size_mm`) is the size that is drawn.
#[test]
fn schedule_cells_stand_in_their_boxes() {
    let cell = |s: &str| vec![TextPart::Lit(s.to_owned())];
    let table = Table {
        schedule: SRC,
        name: "".into(),
        columns: ["mark", "rough_width", "sill"].map(Into::into).to_vec(),
        rows: vec![
            (
                vec![SRC],
                vec![cell("D1"), cell("2'-11 7/16\""), cell("0'-0\"")],
            ),
            (
                vec![SRC, SRC],
                vec![cell("W12"), cell("5'-10 7/8\""), cell("3'-0\"")],
            ),
        ],
    };
    let at = v(33.0, 47.0);
    let mut s = sheet(A4, Vec::new());
    s.tables.push((table.clone(), at));
    let out = svg::write(&s);
    let size = svg::table_size_mm(&table).expect("a formatted table");
    let els = group(&out, "data-table");
    let lines: Vec<(V2, V2)> = els
        .iter()
        .filter(|e| e.name == "path")
        .flat_map(|e| segments(e.attr("d").expect("d"), A4.y))
        .collect();
    // The frame is where the layout was told it is.
    for (p, q) in [
        (at, v(at.x + size.x, at.y)),
        (v(at.x + size.x, at.y), at + size),
        (at + size, v(at.x, at.y + size.y)),
        (v(at.x, at.y + size.y), at),
    ] {
        assert!(has_segment(&lines, p, q), "{p:?} {q:?} in {lines:?}");
    }
    // Vertical rules, from the frame's left to its right.
    let mut rules: Vec<f64> = lines
        .iter()
        .filter(|(a, b)| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() > size.y - 1e-3)
        .map(|(a, _)| a.x)
        .collect();
    rules.sort_by(f64::total_cmp);
    rules.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    assert_eq!(rules.len(), 4, "three columns have four rules: {rules:?}");
    let mut levels: Vec<f64> = lines
        .iter()
        .filter(|(a, b)| (a.y - b.y).abs() < 1e-9 && (a.x - b.x).abs() > size.x - 1e-3)
        .map(|(a, _)| a.y)
        .collect();
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    assert_eq!(levels.len(), 4, "three rows have four rules: {levels:?}");
    let texts: Vec<Lettering> = els
        .iter()
        .filter(|e| e.name == "text")
        .map(|e| lettering(e, A4.y))
        .collect();
    let said: Vec<&str> = texts.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(
        said,
        [
            "mark",
            "rough width",
            "sill",
            "D1",
            "2'-11 7/16\"",
            "0'-0\"",
            "W12",
            "5'-10 7/8\"",
            "3'-0\""
        ]
    );
    for (i, t) in texts.iter().enumerate() {
        let (row, column) = (i / 3, i % 3);
        // rows run downwards from the header
        let (top, bottom) = (levels[3 - row], levels[2 - row]);
        assert!(
            t.at.y >= bottom && t.at.y + 2.5 <= top,
            "{} between {bottom} and {top}: {:?}",
            t.text,
            t.at
        );
        assert!(t.at.x >= rules[column], "{}", t.text);
        if let Some(width) = t
            .text
            .chars()
            .all(|c| "0123456789'\"-/ ".contains(c))
            .then(|| width_mm(&t.text, 2.5))
        {
            assert!(
                t.at.x + width <= rules[column + 1],
                "{} is {width} mm wide from {} and its box ends at {}",
                t.text,
                t.at.x,
                rules[column + 1]
            );
        }
    }
}

/// The helper the sheet layout places views with must agree with the border and strip that are drawn: the drawing
/// area is bounded by the border on three sides and by the title strip's rule on the fourth.
#[test]
fn drawing_area_is_what_the_border_and_strip_leave() {
    for size in [A4, v(420.0, 297.0), v(1219.2, 914.4), v(210.0, 297.0)] {
        let out = svg::write(&sheet(size, Vec::new()));
        let area = svg::drawing_area(size);
        let border = out
            .lines()
            .find(|l| l.starts_with("<path ") && l.contains("stroke-width=\"0.5\""))
            .expect("a border");
        let start = border.find("d=\"").expect("d") + 3;
        let d = &border[start..start + border[start..].find('"').expect("quote")];
        let frame = segments(d, size.y);
        let xs: Vec<f64> = frame.iter().map(|(a, _)| a.x).collect();
        let ys: Vec<f64> = frame.iter().map(|(a, _)| a.y).collect();
        let (left, right) = (
            xs.iter().copied().fold(f64::INFINITY, f64::min),
            xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        );
        let (bottom, top) = (
            ys.iter().copied().fold(f64::INFINITY, f64::min),
            ys.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        );
        assert_eq!((area.min.x, area.min.y, area.max.y), (left, bottom, top));
        let strip: Vec<(V2, V2)> = group(&out, "data-title")
            .iter()
            .filter(|e| e.name == "path")
            .flat_map(|e| segments(e.attr("d").expect("d"), size.y))
            .collect();
        assert!(
            has_segment(&strip, v(area.max.x, bottom), v(area.max.x, top)),
            "{strip:?}"
        );
        assert!(area.max.x < right && area.max.x > left);
    }
}

/// Reproducible byte for byte (13.8), including for a sheet with every kind of content, written twice from a clone.
#[test]
fn the_same_sheet_is_the_same_file() {
    let prims = vec![
        Prim2::Region {
            outer: vec![v(20.0, 20.0), v(60.0, 20.0), v(60.0, 50.0)],
            holes: Vec::new(),
            hatch: Hatch::Dots,
            src: SRC,
            poche: Some("concrete".into()),
        },
        dim(
            v(20.0, 20.0),
            v(60.0, 20.0),
            V3::X,
            -12.0,
            None,
            metric(2000),
        ),
        Prim2::Arc {
            c: v(40.0, 40.0),
            r: 10.0,
            from: 0.0,
            to: 6.0,
            pen: Pen::Center,
            src: SRC,
        },
    ];
    let mut s = sheet(A4, vec![paper_drawing(prims)]);
    s.title.north = Some(1.0);
    s.title.notes = vec!["a".to_owned(), "b".to_owned()];
    let first = svg::write(&s);
    for _ in 0..3 {
        assert_eq!(svg::write(&s.clone()), first);
    }
    assert!(!first.contains("NaN") && !first.contains("inf"));
}

// =====================================================================================================================
// More of 13.7: a short segment beside a corner, and the engineer's own golden sheet
// =====================================================================================================================

/// Every middle-anchored text of a view that a stroke of the dimension pen (0.18 mm, solid) of the same view runs
/// through, with the stroke. Texts are measured with Helvetica's widths at 2.5 mm capitals.
fn struck_through(out: &str, h: f64) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = out;
    while let Some(start) = rest.find("<g data-view") {
        let end = start + rest[start..].find("</g>").expect("a closed group");
        let block = &rest[start..end + 5];
        rest = &rest[end + 4..];
        let els = view(block);
        let lines: Vec<(V2, V2)> = els
            .iter()
            .filter(|e| {
                e.name == "path"
                    && e.attr("stroke-width") == Some("0.18")
                    && e.attr("stroke-dasharray").is_none()
            })
            .flat_map(|e| segments(e.attr("d").expect("d"), h))
            .collect();
        for e in els.iter().filter(|e| e.name == "text") {
            let text = lettering(e, h);
            if text.anchor != "middle" {
                continue;
            }
            let width = width_mm(&text.text, 2.5);
            for (p, q) in &lines {
                if crosses(&text, width, 2.5, 0.2, *p, *q) {
                    found.push(format!(
                        "{:?} at ({}, {}) is crossed by the line ({}, {}) to ({}, {})",
                        text.text, text.at.x, text.at.y, p.x, p.y, q.x, q.y
                    ));
                }
            }
        }
    }
    found
}

/// A 100 mm return beside a corner, at 1:50: the faces tier has a 2 mm segment that starts at the corner, and the
/// overall tier, 8 mm further out (13.7), has its first witness line at the same corner. Whatever is done with the
/// text of the short segment, no line of either dimension may run through it.
#[test]
fn leader_text_beside_a_corner_is_clear_of_the_next_tier() {
    let corner = v(100.0, 100.0);
    for (first, second) in [(12.0, 20.0), (-12.0, -20.0)] {
        for position in [0, 1] {
            let out = write_paper(vec![
                dim(
                    corner,
                    v(102.0, 100.0),
                    V3::X,
                    first,
                    Some((0, position, Some(1))),
                    metric(100),
                ),
                dim(corner, v(180.0, 100.0), V3::X, second, None, metric(4000)),
            ]);
            let struck = struck_through(&out, A4.y);
            assert!(
                struck.is_empty(),
                "tiers at {first} and {second} mm, chain position {position}: {struck:#?}"
            );
        }
    }
}

/// The golden sheet `dimension_chain.svg` is what the gate pins byte for byte. A golden file that shows a dimension
/// text with a line through it pins a defect.
#[test]
fn the_golden_dimension_chain_has_no_text_with_a_line_through_it() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden/svg/dimension_chain.svg");
    let golden = std::fs::read_to_string(&path).expect("the golden sheet");
    let struck = struck_through(&golden, 210.0);
    assert!(struck.is_empty(), "{struck:#?}");
}

/// Two neighbours that are both too short go to opposite sides ("alternating sides", 13.7), so their texts do not
/// stand on each other.
#[test]
fn neighbouring_short_segments_do_not_share_a_place() {
    let out = write_paper(vec![
        dim(
            v(100.0, 100.0),
            v(102.0, 100.0),
            V3::X,
            12.0,
            Some((0, 0, None)),
            metric(100),
        ),
        dim(
            v(102.0, 100.0),
            v(104.0, 100.0),
            V3::X,
            12.0,
            Some((0, 1, None)),
            metric(100),
        ),
    ]);
    let els = view(&out);
    let texts: Vec<Lettering> = els
        .iter()
        .filter(|e| e.name == "text")
        .map(|e| lettering(e, A4.y))
        .collect();
    assert_eq!(texts.len(), 2);
    let width = width_mm("100", 2.5);
    let apart_along = (texts[0].at.x - texts[1].at.x).abs() >= width;
    let apart_across = (texts[0].at.y - texts[1].at.y).abs() >= 2.5;
    assert!(
        apart_along || apart_across,
        "{:?} {:?}",
        texts[0].at,
        texts[1].at
    );
}

// =====================================================================================================================
// Section 14: no panics on input data
// =====================================================================================================================

/// A width is summed in thousandths of the font size. A note of 4.3 million characters that the width table does not
/// hold (1000 thousandths each) passes 2^32 thousandths. The writer returns a `String` and has no error channel, so it
/// must not panic, whatever the text (section 14, "No panics").
#[test]
fn a_very_long_text_does_not_overflow_the_width_sum() {
    let long = "図".repeat(4_300_000);
    let width = std::panic::catch_unwind(|| svg::text_width_mm(&long, 2.5));
    let width = width.expect("text_width_mm must not panic on a long text");
    // 4.3 million ems of 2.5 / 0.718 mm.
    let expected = 4_300_000.0 * 2.5 / 0.718;
    assert!((width - expected).abs() < 1.0, "{width} is not {expected}");
}
