//! The evaluator of expressions: every operator of 2.2 and every function, method and constant of 9.3, each with the value
//! that its definition gives. Points are compared with positions worked out by hand.

mod engine_common;
use engine_common::show::show;
use engine_common::toys::cat;
use engine_common::*;

use orbit_core::ids::InstId;
use orbit_core::value::Value;

/// Two levels, a turned box `b` whose own +x points to the world's +y, a box `t` on it, and a few names.
const PLACE: &str = "level ground at 0\nlevel upper at ground + 3m\nlet w = 2m\nlet n = 3\nlet half(x) = x / 2\n\
    let side = rect(4m, 3m)\n\
    box b on ground at (10m, 20m) rotated 90deg { size: (4m, 3m, 1m) }\n\
    box t on b at (1m, 1m) { size: (1m, 50cm, 2m) }\n\
    for i in 4..7 {\n  box post at (i * 1m, -5m) { size: (10cm, 10cm, 1m) }\n}\n";

/// What a field of a `probe` comes to, or the code and the message of the one mistake.
fn field(place: &str, clauses: &str, field: &str, e: &str) -> Result<String, String> {
    // A cell of `data` takes a value of any type.
    let set = if field == "data" { format!("data: {{ v: {e} }}") } else { format!("{field}: {e}") };
    let text = format!("{place}probe p {clauses} {{ {set} }}\n");
    let mut s = Site::with(cat(), &text);
    let m = s.model();
    let mistakes: Vec<String> = m.diags.iter().map(|d| format!("{} {}", d.code, d.message)).collect();
    if !mistakes.is_empty() {
        return Err(mistakes.join("; "));
    }
    let name = |i: InstId| m.insts.get(&i).map_or("?".into(), |i| i.path.clone());
    let row = &m.presentations[&inst(&m, "p")].row;
    match row.iter().find(|(k, _)| &**k == field) {
        Some((_, Value::Record(r))) => Ok(show(&r["v"], &name)),
        Some((_, v)) => Ok(show(v, &name)),
        None => Ok("not set".into()),
    }
}

fn gives(rows: &[(&str, &str)]) {
    typed("data", rows);
}

fn typed(name: &str, rows: &[(&str, &str)]) {
    let mut wrong = String::new();
    for (e, want) in rows {
        let got = field(PLACE, "", name, e);
        if got.as_deref() != Ok(*want) {
            wrong += &format!("{e}\n    gives {got:?}\n    not   {want}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

fn refuses(rows: &[(&str, &str)]) {
    refuses_in("data", rows);
}

fn refuses_in(name: &str, rows: &[(&str, &str)]) {
    let mut wrong = String::new();
    for (e, code) in rows {
        let got = field(PLACE, "", name, e);
        if !got.as_ref().is_err_and(|m| m.starts_with(&format!("{code} "))) {
            wrong += &format!("{e}\n    gives {got:?}\n    not   {code}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

// ---- 2.2: literals and arithmetic ----

#[test]
fn literals() {
    gives(&[
        ("3", "int 3"),
        ("3.5", "3.5"),
        ("-2", "int -2"),
        ("true", "true"),
        ("3.5m", "3.5 m"),
        ("350cm", "3.5 m"),
        ("1in", "0.0254 m"),
        ("12'-6 1/2\"", "3.8227 m"),
        ("55%", "55%"),
        ("35deg", "35 deg"),
        ("10:12", "10:12"),
        ("#8B2E1E", "#8B2E1EFF"),
        ("#8B2E1E80", "#8B2E1E80"),
        ("\"a \\\"b\\\"\"", "'a \"b\"'"),
        ("(1m, 2m)", "(1, 2)"),
        ("(1m, 2m, 3m)", "(1, 2, 3)"),
        ("(1m, 55%)", "(1 m, 55%)"),
        ("[1, 2]", "[int 1, int 2]"),
        ("2..5", "2..5"),
    ]);
}

#[test]
fn arithmetic_checks_dimensions() {
    gives(&[
        ("1 + 2", "int 3"),
        ("1 + 2.5", "3.5"),
        ("7 - 9", "int -2"),
        ("3 * 4", "int 12"),
        ("7 / 2", "3.5"),
        ("2 * 3m", "6 m"),
        ("3m * 0.5", "1.5 m"),
        ("2m * 3m", "6 m2"),
        ("6m / 3m", "2"),
        ("6m / 4", "1.5 m"),
        ("2m * 3m / 4m", "1.5 m"),
        ("2m * 3m / (1m * 2m)", "3"),
        ("1m + 20cm", "1.2 m"),
        ("1m - 1ft", "0.6952 m"),
        ("-w", "-2 m"),
        ("50% * 3m", "1.5 m"),
        ("3m * 50%", "1.5 m"),
        ("50% * 8", "4"),
        ("slope(45deg) * 3m", "3 m"),
        ("90deg - 30deg", "60 deg"),
        ("30deg * 2", "60 deg"),
        ("30deg / 15deg", "2"),
        ("(1m, 2m) + (3m, 4m)", "(4, 6)"),
        ("(5m, 2m) - (3m, 4m)", "(2, -2)"),
        ("(1m, 2m) * 3", "(3, 6)"),
        ("2 * (1m, 2m, 3m)", "(2, 4, 6)"),
        ("(4m, 2m) / 2", "(2, 1)"),
        ("-(1m, 2m)", "(-1, -2)"),
    ]);
    refuses(&[
        ("1m + 2", "E-UNIT-MISSING"),
        ("2m * 3m * 4m", "E-TYPE"),
        ("1 / 2m", "E-TYPE"),
        ("1m + 2deg", "E-TYPE"),
        ("true + 1", "E-TYPE"),
        ("1 / 0", "E-RANGE"),
        ("1m / 0m", "E-RANGE"),
    ]);
}

#[test]
fn elevations_and_lengths_are_different() {
    gives(&[
        ("upper - ground", "3 m"),
        ("upper - 1m", "elev 2"),
        ("upper + 90cm", "elev 3.9"),
        ("90cm + upper", "elev 3.9"),
        ("b.top", "elev 1"),
        ("t.base", "elev 1"),
        ("t.top", "elev 3"),
        ("t.height", "2 m"),
        ("t.top - b.base", "3 m"),
        ("max(upper, ground)", "elev 3"),
    ]);
    refuses(&[("upper + ground", "E-TYPE-ELEV"), ("upper * 2", "E-TYPE-ELEV")]);
    typed("elev", &[("upper", "elev 3"), ("0", "elev 0")]);
    typed("length", &[("0", "0 m")]);
    refuses_in("length", &[("upper", "E-TYPE-ELEV"), ("3", "E-UNIT-MISSING")]);
}

#[test]
fn comparison_is_on_the_lattice() {
    gives(&[
        ("3 * 4in == 1ft", "true"),
        ("0.1m + 0.2m == 0.3m", "true"),
        ("0.1m + 0.2m > 0.3m", "false"),
        ("0.1m + 0.2m >= 0.3m", "true"),
        ("0.1m + 0.2m <= 0.3m", "true"),
        ("0.1m + 0.2m != 0.3m", "false"),
        ("1m < 1001mm", "true"),
        ("2 < 3", "true"),
        ("3 <= 2", "false"),
        ("2 == 2.0", "true"),
        ("upper > ground", "true"),
        ("upper == 3m + ground", "true"),
        ("30deg < 1deg", "false"),
        ("true and false", "false"),
        ("true or false", "true"),
        ("not (1 == 2)", "true"),
        ("\"a\" == \"a\"", "true"),
        ("\"a\" != \"b\"", "true"),
        ("n == 3 and w == 200cm", "true"),
    ]);
    refuses(&[("1m < 2", "E-UNIT-MISSING"), ("1m == 2deg", "E-TYPE"), ("text(w) == \"2 m\"", "E-TEXT-UNITS")]);
}

#[test]
fn only_the_taken_side_is_evaluated() {
    gives(&[
        ("if n == 3 then 1m else 2m", "1 m"),
        ("if n == 4 then 1m else 2m", "2 m"),
        ("if false then 1 / (n - 3) else 2", "int 2"),
        ("false and 1 / (n - 3) > 0", "false"),
        ("true or 1 / (n - 3) > 0", "true"),
    ]);
}

// ---- 9.3: numbers ----

/// "These six are unit tests" (2.2). The quotients in f64 are just beside the whole number.
#[test]
fn integer_conversions_are_tie_safe() {
    gives(&[
        ("floor(60cm / 20cm)", "int 3"),
        ("floor(1.2m / 40cm)", "int 3"),
        ("floor(14ft / 2ft)", "int 7"),
        ("ceil(8ft / 16in)", "int 6"),
        ("ceil(8.4m / 1.2m)", "int 7"),
        ("ceil(2.7m / 180mm)", "int 15"),
        // Each of the three gives the whole number, whichever side the f64 falls on.
        ("ceil(60cm / 20cm)", "int 3"),
        ("round(60cm / 20cm)", "int 3"),
        ("ceil(14ft / 2ft)", "int 7"),
        ("floor(8ft / 16in)", "int 6"),
        ("floor(8.4m / 1.2m)", "int 7"),
        ("floor(2.7m / 180mm)", "int 15"),
    ]);
}

#[test]
fn numbers() {
    gives(&[
        ("min(3, 1, 2)", "int 1"),
        ("max(1m, 20cm)", "1 m"),
        ("abs(-3)", "int 3"),
        ("abs(-3m)", "3 m"),
        ("mod(7, 3)", "int 1"),
        ("mod(-1, 3)", "int 2"),
        ("mod(5m, 2m)", "1 m"),
        ("mod(60cm, 20cm)", "0 m"),
        ("clamp(5, 1, 3)", "int 3"),
        ("clamp(0.5m, 1m, 3m)", "1 m"),
        ("lerp(1m, 3m, 0.25)", "1.5 m"),
        ("lerp(1m, 3m, 25%)", "1.5 m"),
        ("sum([1m, 2m, 50cm])", "3.5 m"),
        ("sum([1, 2, 3])", "int 6"),
        ("sqrt(9)", "3"),
        ("sqrt(2m * 8m)", "4 m"),
        ("floor(2.7)", "int 2"),
        ("floor(-2.1)", "int -3"),
        ("ceil(2.1)", "int 3"),
        ("round(2.5)", "int 3"),
        ("round(-2.5)", "int -2"),
        ("floor(3.7m, 1m)", "3 m"),
        ("ceil(3.2m, 50cm)", "3.5 m"),
        ("round(26mm, 1in)", "0.0254 m"),
        ("round(47deg, 15deg)", "45 deg"),
        ("floor(60cm, 20cm)", "0.6 m"),
        ("sin(30deg)", "0.5"),
        ("cos(60deg)", "0.5"),
        ("tan(45deg)", "1"),
        ("cos(90deg)", "0"),
        ("atan2(1m, 1m)", "45 deg"),
        ("atan2(1, 0)", "90 deg"),
        ("angle(12:12)", "45 deg"),
        ("slope(45deg)", "slope 1"),
        ("len([4, 5, 6])", "int 3"),
        ("[index(i) for i in 4..7]", "[int 0, int 1, int 2]"),
        ("half(3m)", "1.5 m"),
        ("half(half(n))", "0.75"),
    ]);
    refuses(&[
        ("floor(3.7m)", "E-TYPE"),
        ("round(3m)", "E-TYPE"),
        ("sqrt(-1)", "E-RANGE"),
        ("mod(3, 0)", "E-RANGE"),
        ("floor(3m, 0m)", "E-RANGE"),
        ("min(1m, 2)", "E-UNIT-MISSING"),
        ("nothing(3)", "E-NAME-UNKNOWN"),
    ]);
}

#[test]
fn lists_and_comprehensions() {
    gives(&[
        ("[i * 2 for i in 0..4]", "[int 0, int 2, int 4, int 6]"),
        ("[i for i in 0..5 if mod(i, 2) == 0]", "[int 0, int 2, int 4]"),
        ("[x + 1m for x in [1m, 2m]]", "[2 m, 3 m]"),
        ("sum([p.width for p in [rect(1m, 1m), rect(2m, 1m)]])", "3 m"),
        ("[4, 5, 6][1]", "int 5"),
        ("len([j for j in 0..0])", "int 0"),
    ]);
    refuses(&[("[4, 5, 6][3]", "E-REF-ABSENT"), ("[4, 5, 6][-1]", "E-REF-ABSENT"), ("sum([i for i in 0..100001])", "E-INSTANCE-LIMIT")]);
}

// ---- 9.3: paths ----

#[test]
fn path_constructors() {
    gives(&[
        ("rect(4m, 3m)", "closed south:(0, 0) east:(4, 0) north:(4, 3) west:(0, 3)"),
        ("rect(4m, 3m, at: (1m, 2m))", "closed south:(1, 2) east:(5, 2) north:(5, 5) west:(1, 5)"),
        ("poly((0, 0), (2m, 0), (0, 1m))", "closed (0, 0) (2, 0) (0, 1)"),
        ("poly([(0, 0), (2m, 0), (0, 1m)])", "closed (0, 0) (2, 0) (0, 1)"),
        (
            "poly(south: (0, 0), east: (8m, 0), (8m, 5m), (0, 5m))",
            "closed south:(0, 0) east:(8, 0) (8, 5) (0, 5)",
        ),
        ("polyline((0, 0), up: (2m, 0), (2m, 1m))", "open (0, 0) up:(2, 0) (2, 1)"),
        // A corner of `b` is a point already: its own (4, 0) is the world's (10, 24).
        ("polyline((0, 0), b.se)", "open (0, 0) (10, 24)!"),
        ("polyline(world(1m, 2m), (3m, 4m))", "open (1, 2)! (3, 4)"),
        ("regular(4, 2m)", "closed f0:(2, 0) f1:(0, 2) f2:(-2, 0) f3:(0, -2)"),
        ("circle(1m, facets: 4)", "closed f0:(1, 0) f1:(0, 1) f2:(-1, 0) f3:(0, -1)"),
        ("len(circle(1m).points)", "int 24"),
        ("arc((0, 0), 2m, from: 0deg, to: 180deg, facets: 2)", "open (2, 0) (0, 2) (-2, 0)"),
    ]);
}

/// "Outer edges keep their compass labels; the two notch edges are `notch_south`, `notch_west` and so on, by the way they
/// face": 6 by 5 with 2 by 1 taken out of a corner has the area 28 and the perimeter of the whole rectangle.
#[test]
fn an_ell_has_its_notch_in_each_corner() {
    for (corner, edges) in [
        ("ne", ["south", "east", "notch_north", "notch_east", "north", "west"]),
        ("nw", ["south", "east", "north", "notch_west", "notch_north", "west"]),
        ("sw", ["south", "east", "north", "west", "notch_south", "notch_west"]),
        ("se", ["south", "notch_east", "notch_south", "east", "north", "west"]),
    ] {
        let e = format!("ell(6m, 5m, 2m, 1m, corner: {corner})");
        let whole = field(PLACE, "", "data", &e).unwrap();
        for label in edges {
            assert!(whole.contains(&format!("{label}:")), "{corner}: no {label} in {whole}");
        }
        let missing = match corner {
            "ne" => "(6, 5)",
            "nw" => "(0, 5)",
            "sw" => "(0, 0)",
            _ => "(6, 0)",
        };
        assert!(!whole.contains(missing), "{corner}: {whole}");
        assert_eq!(field(PLACE, "", "data", &format!("{e}.area")).unwrap(), "28 m2");
        assert_eq!(field(PLACE, "", "data", &format!("{e}.length")).unwrap(), "22 m");
    }
    let ne = field(PLACE, "", "data", "ell(6m, 5m, 2m, 1m, corner: ne)").unwrap();
    assert_eq!(ne, "closed south:(0, 0) east:(6, 0) notch_north:(6, 4) notch_east:(4, 4) north:(4, 5) west:(0, 5)");
}

#[test]
fn path_methods() {
    gives(&[
        ("side.edge(east)", "open east:(4, 0) (4, 3)"),
        ("side.edges(south, east)", "open south:(0, 0) east:(4, 0) (4, 3)"),
        ("side.edges(west, south)", "open west:(0, 3) south:(0, 0) (4, 0)"),
        ("side.edge(south, from: 1m, to: 3m)", "open south:(1, 0) (3, 0)"),
        // The outside of a counter-clockwise path is on the right of travel.
        ("side.offset(1m)", "closed south:(-1, -1) east:(5, -1) north:(5, 4) west:(-1, 4)"),
        ("side.inset(1m)", "closed south:(1, 1) east:(3, 1) north:(3, 2) west:(1, 2)"),
        ("polyline((0, 0), (4m, 0)).offset(1m)", "open (0, -1) (4, -1)"),
        ("side.moved((1m, 1m))", "closed south:(1, 1) east:(5, 1) north:(5, 4) west:(1, 4)"),
        ("side.turned(90deg)", "closed south:(0, 0) east:(0, 4) north:(-3, 4) west:(-3, 0)"),
        // Reflected and run the other way, so that its outside is still on the right; an edge keeps its label.
        ("side.mirrored(x)", "closed west:(0, 0) north:(0, 3) east:(-4, 3) south:(-4, 0)"),
        ("polyline(a: (0, 0), b: (1m, 0), (1m, 1m)).reversed()", "open b:(1, 1) a:(1, 0) (0, 0)"),
        ("polyline((0, 0), (1m, 0), (1m, 1m)).closed()", "closed (0, 0) (1, 0) (1, 1)"),
        (
            "side.with_holes([rect(1m, 1m, at: (1m, 1m))])",
            "closed south:(0, 0) east:(4, 0) north:(4, 3) west:(0, 3) hole (1, 2) (2, 2) (2, 1) (1, 1)",
        ),
        (
            "polyline((0, 0), (1m, 0)) + polyline((1m, 0), (1m, 2m))",
            "open (0, 0) (1, 0) (1, 2)",
        ),
        ("side.length", "14 m"),
        ("side.area", "12 m2"),
        ("side.width", "4 m"),
        ("side.depth", "3 m"),
        ("side.center", "(2, 1.5)"),
        ("polyline((1m, 2m), (3m, 4m)).start", "(1, 2)"),
        ("polyline((1m, 2m), (3m, 4m)).end", "(3, 4)"),
        ("side.points", "[(0, 0), (4, 0), (4, 3), (0, 3)]"),
        ("side.with_holes([rect(1m, 1m, at: (1m, 1m))]).area", "11 m2"),
    ]);
    refuses(&[
        ("polyline((0, 0), b.se).moved((1m, 0))", "E-PATH-MIXED"),
        ("side.edge(top_edge)", "E-ANCHOR"),
        ("side.edges(south, north)", "E-PATH"),
    ]);
}

/// wing(face, at, width, depth, angle: a): open, edges `near`, `outer`, `far`, with `near` "the side nearer the left end of
/// the face, seen from outside" (4.6). The front of `b` lies on x = 7 and looks west, so its left end is the one at y = 24.
#[test]
fn wings() {
    typed("path", &[
        ("wing(b.front, center, 2m, 1m)", "open near:(7, 23)! outer:(6, 23)! far:(6, 21)! (7, 21)!"),
        ("wing(b.front, left(50cm), 2m, 1m)", "open near:(7, 23.5)! outer:(6, 23.5)! far:(6, 21.5)! (7, 21.5)!"),
        ("wing(b.front, right(50cm), 2m, 1m)", "open near:(7, 22.5)! outer:(6, 22.5)! far:(6, 20.5)! (7, 20.5)!"),
        // The outer edge is width − 2·depth / tan(a) long.
        (
            "wing(b.front, center, 2m, 50cm, angle: 45deg)",
            "open near:(7, 23)! outer:(6.5, 22.5)! far:(6.5, 21.5)! (7, 21)!",
        ),
    ]);
    refuses_in("path", &[
        ("wing(b.front, center, 2m, 1m, angle: 45deg)", "E-RANGE"),
        ("wing(b.top_face, center, 2m, 1m)", "E-TYPE"),
    ]);
}

// ---- 9.3: positions on a face ----

#[test]
fn positions_on_a_face() {
    typed(
        "pos",
        &[
            ("center", "center"),
            ("1.5m", "at 1.5"),
            ("left(1m)", "left 1"),
            ("right(1m)", "right 1"),
            ("start(1m)", "start 1"),
            ("end(1m)", "end 1"),
            ("from(world(1m, 2m, 3m), -20cm)", "from (1, 2, 3) -0.2"),
            ("spread(1, 4)", "spread 1 4"),
            ("bay(2)", "bay 2"),
            ("center + 1.2m", "center + 1.2"),
            ("center - 1.2m", "center + -1.2"),
            ("(left(1m), 2m)", "left 1 | 2"),
            ("(5.5m, 55%)", "at 5.5 | 0.55 of the height"),
        ],
    );
}

// ---- 9.3: points and directions ----

/// `b` stands at (10, 20) and is turned by 90 degrees: its (x, y) is the world's (10 - y, 20 + x).
#[test]
fn points() {
    typed(
        "point",
        &[
            ("world(1m, 2m)", "@(1, 2, 0)"),
            ("world(1m, 2m, 3m)", "@(1, 2, 3)"),
            ("(1m, 2m)", "@(1, 2, 0)"),
            ("b.sw", "@(10, 20, 0)"),
            ("b.se", "@(10, 24, 0)"),
            ("b.ne", "@(7, 24, 0)"),
            ("b.nw", "@(7, 20, 0)"),
            ("b.center", "@(8.5, 22, 0)"),
            // The offset runs along the axes of the block that owns the anchor.
            ("b.sw + (1m, 2m)", "@(8, 21, 0)"),
            ("b.sw - (1m, 0)", "@(10, 19, 0)"),
            ("b.at(1m, 2m)", "@(8, 21, 0)"),
            ("b.at(1m, 2m, 50cm)", "@(8, 21, 0.5)"),
            ("b.sw + (0, 0, 2m)", "@(10, 20, 2)"),
            // `t` stands on `b` at its (1, 1), and is not turned against it.
            ("t.sw", "@(9, 21, 1)"),
            ("t.at(0, 0, 1m)", "@(9, 21, 2)"),
            // A plain point is moved along the axes of the context, here the world.
            ("world(1m, 1m) + (1m, 0)", "@(2, 1, 0)"),
            ("mid(b.sw, b.ne)", "@(8.5, 22, 0)"),
            ("mid(world(0, 0), world(4m, 2m))", "@(2, 1, 0)"),
            ("point_on(polyline(world(0, 0), world(4m, 0), world(4m, 3m)), 5m)", "@(4, 1, 0)"),
            ("foot(world(3m, 5m), polyline(world(0, 0), world(4m, 0)))", "@(3, 0, 0)"),
            // The front of `b` looks to the world's west and lies at x = 7.
            ("foot(world(0, 21m, 40cm), b.front)", "@(7, 21, 0.4)"),
            ("post[1].sw", "@(5, -5, 0)"),
        ],
    );
    gives(&[
        ("b.ne - b.sw", "(-3, 4, 0)"),
        ("dist(world(0, 0), world(3m, 4m))", "5 m"),
        ("dist((0, 0), (3m, 4m))", "5 m"),
        ("b.ne.x", "7 m"),
        ("b.ne.y", "24 m"),
        ("t.sw.z", "1 m"),
        ("(1m, 2m).y", "2 m"),
        ("polar(2m, 90deg)", "(0, 2)"),
        ("polar(2m, 180deg)", "(-2, 0)"),
    ]);
}

/// "`Point + Vec` … reads the offset along the axes of the context frame of the block whose field the expression is in."
#[test]
fn a_plain_point_moves_along_the_context_of_its_reader() {
    let at = |e: &str| {
        let text = format!("group g at (100m, 0) rotated 90deg {{\n  probe p {{ point: {e} }}\n}}\n");
        let mut s = Site::with(cat(), &text);
        let m = s.model();
        assert_eq!(s.told(&m), "", "{e}");
        show(&m.presentations[&inst(&m, "g.p")].row[0].1, &|_| "?".into())
    };
    assert_eq!(at("world(1m, 1m) + (1m, 0)"), "@(1, 2, 0)");
    assert_eq!(at("(1m, 0)"), "@(100, 1, 0)");
    assert_eq!(at("world(3m, 4m)"), "@(3, 4, 0)");
    // Its coordinates are read along the same axes: (99, 1) in the world is (1, 1) there.
    assert_eq!(at("(world(99m, 1m).x, world(99m, 1m).y)"), "@(99, 1, 0)");
    assert_eq!(at("world(0, 0) + (world(3m, 4m) - world(1m, 1m))"), "@(2, 3, 0)");
}

#[test]
fn directions() {
    typed(
        "dir",
        &[
            ("north", "`north`"),
            ("southeast", "`southeast`"),
            ("30deg", "30 deg"),
            ("toward(world(3m, 4m))", "@(3, 4, 0)"),
        ],
    );
}

// ---- 9.3: shapes, planes, scales ----

#[test]
fn shapes() {
    gives(&[
        ("box(2m, 3m, 4m)", "24 m3 in (0, 0, 0) to (2, 3, 4)"),
        ("box(2m, 3m, 4m, at: (1m, 1m, 1m))", "24 m3 in (1, 1, 1) to (3, 4, 5)"),
        ("box(2m, 3m, 4m, rotated: 90deg)", "24 m3 in (-3, 0, 0) to (0, 2, 4)"),
        ("box(2m, 3m, 4m, facing: west)", "24 m3 in (-3, 0, 0) to (0, 2, 4)"),
        // Tilt is about the own x axis, raising the front: y becomes z.
        ("box(2m, 3m, 4m, tilt: 90deg)", "24 m3 in (0, -4, 0) to (2, 0, 3)"),
        // Roll is about the own y axis.
        ("box(2m, 3m, 4m, roll: 90deg)", "24 m3 in (0, 0, -2) to (4, 3, 0)"),
        ("cylinder(1m, 2m, facets: 4)", "4 m3 in (-1, -1, 0) to (1, 1, 2)"),
        ("prism(rect(2m, 1m), 3m)", "6 m3 in (0, 0, 0) to (2, 1, 3)"),
        ("box(2m, 2m, 2m) - box(1m, 1m, 2m)", "6 m3 in (0, 0, 0) to (2, 2, 2)"),
        ("box(1m, 1m, 1m) + box(1m, 1m, 1m, at: (2m, 0, 0))", "2 m3 in (0, 0, 0) to (3, 1, 1)"),
        ("box(2m, 2m, 2m) & box(2m, 2m, 2m, at: (1m, 1m, 1m))", "1 m3 in (1, 1, 1) to (2, 2, 2)"),
        ("union([box(1m, 1m, 1m), box(1m, 1m, 1m, at: (2m, 0, 0))])", "2 m3 in (0, 0, 0) to (3, 1, 1)"),
        ("inter([box(2m, 2m, 2m), box(1m, 3m, 3m)])", "4 m3 in (0, 0, 0) to (1, 2, 2)"),
        // What the normal looks to is cut off.
        ("cut(box(2m, 2m, 2m), plane((0, 0, 1m), (0, 0, 1m)))", "4 m3 in (0, 0, 0) to (2, 2, 1)"),
        ("scale(1/4\", 1')", "scale 1:48"),
        ("scale(1cm, 1m)", "scale 1:100"),
        ("plane((0, 0, 2m), (0, 0, 3m))", "plane (0, 0, 1) 2"),
        ("plane3((0, 0, 1m), (1m, 0, 1m), (0, 1m, 1m))", "plane (0, 0, 1) 1"),
    ]);
    typed("scale", &[("1:50", "scale 1:50")]);
    typed("slope", &[("10:12", "slope 0.833333333"), ("45deg", "slope 1")]);
    refuses(&[("10:12 + 1", "E-TYPE-AMBIGUOUS"), ("scale(1cm, 0m)", "E-RANGE")]);
}

// ---- 9.3: selectors and text ----

#[test]
fn selectors() {
    typed(
        "pick",
        &[
            ("all", "all"),
            ("kind(box)", "kind box"),
            ("class(wall)", "class wall"),
            ("tag(\"egress\")", "tag egress"),
            ("storey(upper)", "storey upper"),
            ("kind(box) and not tag(\"x\")", "(kind box and not tag x)"),
            ("kind(box) or storey(ground)", "(kind box or storey ground)"),
        ],
    );
}

#[test]
fn text() {
    typed(
        "note",
        &[
            ("\"a\" + \"b\"", "'ab'"),
            ("\"wide \" + text(w)", "'wide '+{2 m}"),
            ("text(2m * 3m)", "{6 m2}"),
            ("text(upper)", "{elev 3}"),
            ("text(slope(45deg))", "{slope 1}"),
            ("text(3)", "'3'"),
            ("text(true)", "'true'"),
            ("text(b)", "'b'"),
        ],
    );
}

// ---- Constants and references ----

#[test]
fn materials_are_constants() {
    let one = field(PLACE, "", "made_of", "timber").unwrap();
    assert!(one.starts_with("material "));
    assert_ne!(one, field(PLACE, "", "made_of", "steel").unwrap());
    for m in [
        "concrete", "stone", "brick", "timber", "steel", "glass", "stucco", "plaster", "slate", "shingle", "metal",
        "earth", "grass", "water",
    ] {
        assert!(field(PLACE, "", "made_of", m).unwrap().starts_with("material "), "{m}");
    }
    let with = format!("{PLACE}material oak {{ color: #AA8855 }}\n");
    assert!(field(&with, "", "made_of", "oak").unwrap().starts_with("material "));
}

#[test]
fn members_of_blocks() {
    gives(&[
        ("b.size", "(4, 3, 1)"),
        ("b.size.x", "4 m"),
        ("b.top_face", "b.top_face"),
        ("b.origin", "`corner`"),
        ("self.by_module", "0.9 m"),
        ("[post[i].size.x for i in 0..3]", "[0.1 m, 0.1 m, 0.1 m]"),
        ("side.edge(south).length + w", "6 m"),
    ]);
    typed("path", &[("b.bounds", "closed south:(10, 20)! east:(10, 24)! north:(7, 24)! west:(7, 20)!")]);
    refuses(&[
        ("b.nose", "E-ANCHOR"),
        ("post[3].size", "E-REF-ABSENT"),
        ("b.tilt + w", "E-TYPE"),
        ("b.materials", "E-REF-ABSENT"),
    ]);
    refuses_in("length", &[("nowhere", "E-NAME-UNKNOWN")]);
}

/// "The instance that shares the longest instantiation-path prefix with the referrer" (3.1 rule 1).
#[test]
fn a_reference_in_a_loop_means_its_own_iteration() {
    let text = "for i in 0..3 {\n  box a at (i * 5m, 0m) { size: (1m + i * 1m, 1m, 1m) }\n  box b on a { size: (a.size.x / 2, 50cm, 1m) }\n}\nif true {\n  box c at (0m, 9m) { size: (1m, 1m, 1m) }\n}\nbox d on c { size: (50cm, 50cm, 1m) }\n";
    let (_, m) = Site::good(text);
    for (i, width) in [0.5, 1.0, 1.5].into_iter().enumerate() {
        let (a, b) = bounds(&m, &format!("b[{i}]"));
        assert!((b.x - a.x - width).abs() < 2e-6 && (a.z - 1.0).abs() < 1e-9, "{i}: {a:?} {b:?}");
    }
    assert_bounds(&m, "d", (0.25, 9.25, 1.0), (0.75, 9.75, 2.0));
    let absent = text.replace("if true", "if false");
    let mut s = Site::new(&absent);
    let m = s.model();
    let codes: Vec<_> = m.diags.iter().map(|d| d.code).collect();
    assert_eq!(codes, ["E-REF-ABSENT"], "{}", s.told(&m));
}
