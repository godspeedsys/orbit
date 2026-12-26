//! Types and dimensions: the rules of 2.2, the functions of 9.3 and the type errors of 3.5.

mod lang_common;

use lang_common::catalog::catalog;
use lang_common::doc::*;
use orbit_core::diag::{codes, Diag};
use orbit_core::ids::Loc;
use orbit_core::kinds::AnchorClass;
use orbit_core::lang::{parse_expr, resolve, typecheck, Checker};
use orbit_core::types::Type;

/// What the expressions of the tables may name.
const DOC: &str = "\
level ground at 0
level loft at 2.7m
wall shell on ground along rect(8m, 6m)
roof top_roof on shell
box b on ground
let len_a = 3m
let num = 2.5
let area = 3m * 2m
let path = rect(4m, 3m)
let solid_a = box(1m, 1m, 1m)
let where = left(1m)
let words_ = \"a\"
let list_a = [1m, 2m]
let twice(a) = a * 2
let long(a) = a + 1m
let here = 0
";

/// The type of an expression in the place of `here`, with what was found.
fn infer(text: &str, want: Option<&Type>) -> (Type, Vec_<Diag>) {
    thread_local! {
        static BASE: orbit_core::lang::Bare = good(DOC);
    }
    BASE.with(|b| {
        let (e, problems) = parse_expr(text);
        assert!(problems.is_empty(), "{text}: {problems:?}");
        let at = Loc {
            record: named(&b.doc, "here").id,
            field: Some("value".into()),
            tokens: None,
        };
        let (e, mut found) = Checker::new(&b.doc, catalog()).resolve(&e, &at, want);
        found.retain(|d| d.code != codes::N_NAME_LATE);
        let (ty, more) = typecheck(&e, &b.doc, &at, want, catalog());
        found.extend(more);
        (ty, found)
    })
}

#[track_caller]
fn has(text: &str, want: Type) {
    let (ty, found) = infer(text, None);
    assert!(found.is_empty(), "{text}: {found:#?}");
    assert_eq!(ty, want, "{text}");
}

#[track_caller]
fn bad(text: &str, code: &str) {
    let (_, found) = infer(text, None);
    let codes: Vec_<&str> = found.iter().map(|d| d.code).collect();
    assert_eq!(codes, [code], "{text}: {found:#?}");
}

fn list(t: Type) -> Type {
    Type::List(Box::new(t))
}

fn words(w: &[&str]) -> Type {
    Type::Enum(w.iter().map(|w| (*w).into()).collect())
}

use Type::*;

// ---- Literals ----

#[test]
fn literals() {
    for (text, ty) in [
        ("3", Int),
        ("2.5", Number),
        ("true", Bool),
        ("\"a\"", Text),
        ("#AABBCC", Color),
        ("55%", Percent),
        ("10:12", Ratio),
        ("3.5m", Length),
        ("12'-6 1/2\"", Length),
        ("30deg", Angle),
        ("(1m, 2m)", Vec),
        ("(1m, 2m, 0)", Vec),
        ("(0, 0)", Vec),
        ("(1m, 55%)", Tuple(vec![Length, Percent])),
        ("[1m, 2m]", list(Length)),
        ("[0, 2m]", list(Length)),
        ("[1, 2.5]", list(Number)),
        ("0..3", Range),
        ("center", Pos),
        ("all", Selector),
        ("brick", Material),
        (
            "{ a: 1, b: 2m }",
            Record(vec![("a".into(), Int), ("b".into(), Length)]),
        ),
        ("[i * 1m for i in 0..3 if i > 1]", list(Length)),
        ("[x / 2 for x in list_a]", list(Length)),
    ] {
        has(text, ty);
    }
}

// ---- Dimensions (2.2) ----

#[test]
fn sums() {
    for (text, ty) in [
        ("1 + 2", Int),
        ("1 + 2.5", Number),
        ("1m + 2ft", Length),
        ("area - area", Area),
        ("30deg + 10deg", Angle),
        ("5% + 6%", Percent),
        ("loft + 90cm", Elev),
        ("90cm + loft", Elev),
        ("loft - 90cm", Elev),
        ("loft - ground", Length),
        ("shell.sw + (1m, 2m)", Point),
        ("shell.sw - (1m, 2m)", Point),
        ("shell.sw - b.ne", Vec),
        ("world(0, 0) + (1m, 0)", Point),
        ("(1m, 2m) + (1m, 0)", Vec),
        ("where + 1.2m", Pos),
        ("center - 1.2m", Pos),
        ("solid_a + solid_a", Shape),
        ("solid_a - solid_a", Shape),
        ("solid_a & solid_a", Shape),
        ("path + path", Path),
        ("\"a \" + text(3m)", Text),
        ("0 + 3m", Length),
        ("3m - 0", Length),
        ("loft + 0", Elev),
        ("-3m", Length),
        ("-(1m, 2m)", Vec),
    ] {
        has(text, ty);
    }
}

#[test]
fn products_and_quotients() {
    for (text, ty) in [
        ("2 * 3", Int),
        ("2 * 2.5", Number),
        ("7 / 2", Number),
        ("3m * 2", Length),
        ("2 * 3m", Length),
        ("3m * 2m", Area),
        ("3m / 2m", Number),
        ("area / 2m", Length),
        ("area / area", Number),
        ("55% * 3m", Length),
        ("55% * area", Area),
        ("3m * 55%", Length),
        ("slope(30deg) * 3m", Length),
        ("3m * slope(30deg)", Length),
        ("3m / slope(30deg)", Length),
        ("30deg * 2", Angle),
        ("30deg / 10deg", Number),
        ("3m / 2", Length),
        ("(1m, 2m) * 2", Vec),
    ] {
        has(text, ty);
    }
}

#[test]
fn a_length_exponent_other_than_0_1_and_2_is_an_error() {
    for text in [
        "3m * 2m * 1m",
        "area * area",
        "1 / 3m",
        "3m / area",
        "2 / area",
    ] {
        bad(text, codes::E_TYPE);
    }
}

#[test]
fn operands_that_do_not_go_together() {
    for (text, code) in [
        ("3m + 2", codes::E_UNIT_MISSING),
        ("2 + 3m", codes::E_UNIT_MISSING),
        ("loft + 2", codes::E_UNIT_MISSING),
        ("loft + ground", codes::E_TYPE_ELEV),
        ("loft * 2", codes::E_TYPE_ELEV),
        ("-loft", codes::E_TYPE_ELEV),
        ("3m - loft", codes::E_TYPE_ELEV),
        ("10:12 * 3m", codes::E_TYPE_AMBIGUOUS),
        ("3m * 10:12", codes::E_TYPE_AMBIGUOUS),
        ("-10:12", codes::E_TYPE_AMBIGUOUS),
        ("3m + area", codes::E_TYPE),
        ("3m + 30deg", codes::E_TYPE),
        ("true + 1", codes::E_TYPE),
        ("\"a\" + 1", codes::E_TYPE),
        ("\"a\" - \"b\"", codes::E_TYPE),
        ("-\"a\"", codes::E_TYPE),
        ("path - path", codes::E_TYPE),
        ("path & path", codes::E_TYPE),
        ("solid_a * 2", codes::E_TYPE),
        ("shell.sw + b.ne", codes::E_TYPE),
        ("brick + 1m", codes::E_TYPE),
    ] {
        bad(text, code);
    }
}

#[test]
fn comparisons() {
    for text in [
        "3m < 2ft",
        "1 <= 2.5",
        "loft > ground",
        "loft > 0",
        "3m > 0",
        "area >= area",
        "30deg == 20deg",
        "3m == 0",
        "\"a\" == \"b\"",
        "true != false",
        "b == shell",
        "brick == stone",
    ] {
        has(text, Bool);
    }
    for (text, code) in [
        ("3m < 2", codes::E_UNIT_MISSING),
        ("2 == 3m", codes::E_UNIT_MISSING),
        ("30deg > 20", codes::E_UNIT_MISSING),
        ("loft > 3m", codes::E_TYPE_ELEV),
        ("3m < area", codes::E_TYPE),
        ("true < false", codes::E_TYPE),
        ("\"a\" < \"b\"", codes::E_TYPE),
        ("\"a\" == 1", codes::E_TYPE),
    ] {
        bad(text, code);
    }
}

#[test]
fn conditions() {
    has("true and not false or 1 < 2", Bool);
    has("kind(wall) and not class(door)", Selector);
    has("if 1 < 2 then 1m else 0", Length);
    has("if 1 < 2 then 0 else 1m", Length);
    has("if 1 < 2 then 1 else 2.5", Number);
    bad("1 and true", codes::E_TYPE);
    bad("not 3m", codes::E_TYPE);
    bad("if 1 then 1m else 2m", codes::E_TYPE);
    bad("if true then 1m else 2", codes::E_UNIT_MISSING);
    bad("if true then 1m else loft", codes::E_TYPE_ELEV);
    bad("[1m, true]", codes::E_TYPE);
}

// ---- Functions (9.3) ----

#[test]
fn every_function_has_its_type() {
    for (text, ty) in [
        ("min(1m, 2m, 0)", Length),
        ("max(1, 2.5)", Number),
        ("abs(-3m)", Length),
        ("mod(7m, 2m)", Length),
        ("clamp(num, 0, 1)", Number),
        ("lerp(1m, 2m, 50%)", Length),
        ("lerp(1, 2, 0.5)", Number),
        ("sum(list_a)", Length),
        ("sqrt(2)", Number),
        ("sqrt(area)", Length),
        ("floor(3m / 2ft)", Int),
        ("ceil(2.5)", Int),
        ("round(2.5)", Int),
        ("round(3m, 1in)", Length),
        ("floor(30deg, 5deg)", Angle),
        ("sin(30deg)", Number),
        ("cos(30deg)", Number),
        ("tan(30deg)", Number),
        ("atan2(1m, 2m)", Angle),
        ("angle(10:12)", Angle),
        ("slope(30deg)", Slope),
        ("len(list_a)", Int),
        ("rect(3m, 2m)", Path),
        ("rect(3m, 2m, at: (1m, 1m))", Path),
        ("poly((0, 0), (1m, 0), (1m, 1m))", Path),
        ("poly(a: (0, 0), b: (1m, 0), shell.sw)", Path),
        ("polyline(shell.south, (1m, 0))", Path),
        ("polyline([(0, 0), (1m, 0)])", Path),
        ("ell(3m, 2m, 1m, 1m, corner: ne)", Path),
        ("circle(1m, facets: 12)", Path),
        ("regular(6, 1m)", Path),
        ("arc((0, 0), 1m, from: 0deg, to: 90deg, facets: 6)", Path),
        ("wing(shell.south, center, 4m, 2m, angle: 10deg)", Path),
        ("path.edges(west, south)", Path),
        ("path.edge(west)", Path),
        ("path.edge(west, from: 1m, to: 2m)", Path),
        ("path.offset(1m)", Path),
        ("path.inset(1m).moved((1m, 0)).turned(30deg)", Path),
        ("path.mirrored(x)", Path),
        ("path.reversed()", Path),
        ("path.closed()", Path),
        ("path.with_holes([rect(1m, 1m)])", Path),
        ("path.length + path.width + path.depth", Length),
        ("path.area", Area),
        ("path.center", Point),
        ("path.points", list(Point)),
        ("path.points[0].x", Length),
        ("left(1m)", Pos),
        ("right(1m)", Pos),
        ("start(1m)", Pos),
        ("end(1m)", Pos),
        ("from(shell.sw, 1m)", Pos),
        ("spread(1, 3)", Pos),
        ("bay(2)", Pos),
        ("world(1m, 2m)", Point),
        ("world(1m, 2m, 3m)", Point),
        ("b.at(1m, 2m)", Point),
        ("b.at(1m, 2m, 3m)", Point),
        ("mid(shell.sw, (0, 0))", Point),
        ("dist(shell.sw, (0, 0))", Length),
        ("point_on(path, 1m)", Point),
        ("foot(shell.sw, b.front)", Point),
        ("toward(shell.sw)", Dir),
        ("polar(1m, 30deg)", Vec),
        ("box(1m, 1m, 1m, at: (0, 0, 1m), tilt: 10deg)", Shape),
        ("cylinder(1m, 2m, facets: 8, facing: north)", Shape),
        ("prism(path, 1m, rotated: 10deg, roll: 5deg)", Shape),
        ("cut(solid_a, plane((0, 0, 0), (0, 0, 1)))", Shape),
        ("union([solid_a, solid_a])", Shape),
        ("inter([solid_a])", Shape),
        ("plane((0, 0), north)", Plane),
        ("plane3((0, 0), (1m, 0), (0, 1m))", Plane),
        ("scale(1/4in, 1ft)", Scale),
        ("kind(wall)", Selector),
        ("class(door)", Selector),
        ("tag(\"stone\")", Selector),
        ("storey(ground)", Selector),
        ("text(area)", Text),
        ("asset(\"sha256:00\")", Asset),
        ("twice(3m)", Length),
        ("twice(3)", Int),
        ("top_roof.ridge + 2ft", Elev),
        ("shell.south", Anchor(AnchorClass::Face)),
    ] {
        has(text, ty);
    }
}

#[test]
fn arguments_that_do_not_fit() {
    for (text, code) in [
        ("sin(30)", codes::E_UNIT_MISSING),
        ("rect(3, 2m)", codes::E_UNIT_MISSING),
        ("rect(3m)", codes::E_TYPE),
        ("rect(3m, 2m, 1m)", codes::E_TYPE),
        ("rect(3m, 2m, near: (0, 0))", codes::E_TYPE),
        ("rect(3m, 2m, at: (0, 0), at: (0, 0))", codes::E_TYPE),
        ("circle(1m, facets: 2.5)", codes::E_TYPE),
        ("floor(3m)", codes::E_TYPE),
        ("floor(3m, 2)", codes::E_UNIT_MISSING),
        ("floor()", codes::E_TYPE),
        ("clamp(1, 2)", codes::E_TYPE),
        ("min(1m, 2)", codes::E_UNIT_MISSING),
        ("min(1m, area)", codes::E_TYPE),
        ("min(1m, loft)", codes::E_TYPE_ELEV),
        ("min(10:12, 1)", codes::E_TYPE_AMBIGUOUS),
        ("max(\"a\", 1)", codes::E_TYPE),
        ("sum(3m)", codes::E_TYPE),
        ("sum([ground, loft])", codes::E_TYPE_ELEV),
        ("sqrt(3m)", codes::E_TYPE),
        ("len(3m)", codes::E_TYPE),
        ("index(3)", codes::E_TYPE),
        ("poly(3m)", codes::E_TYPE),
        ("poly((0, 0), (1, 0), (1m, 1m))", codes::E_UNIT_MISSING),
        ("ell(3m, 2m, 1m, 1m, corner: north)", codes::E_NAME_UNKNOWN),
        ("wing(shell, center, 4m, 2m)", codes::E_ANCHOR),
        ("point_on(3m, 1m)", codes::E_TYPE),
        ("tag(stone)", codes::E_TYPE),
        ("lerp(1m, 2m, 3m)", codes::E_TYPE),
        ("path.offset(1)", codes::E_UNIT_MISSING),
        ("path.edges()", codes::E_TYPE),
        ("path.widen(1m)", codes::E_TYPE),
        ("path.size", codes::E_TYPE),
        ("len_a[0]", codes::E_TYPE),
        ("(1m + 2m)[0]", codes::E_TYPE),
        ("len_a.x", codes::E_TYPE),
        ("twice", codes::E_TYPE),
        ("twice(1, 2)", codes::E_TYPE),
        ("twice(a: 1)", codes::E_TYPE),
        ("twice(\"a\")", codes::E_TYPE),
        ("long(loft + 1m)", ""),
        ("long(3)", codes::E_UNIT_MISSING),
        ("[x for x in 3m]", codes::E_TYPE),
        ("1.5..3", codes::E_TYPE),
    ] {
        if code.is_empty() {
            has(text, Elev);
        } else {
            bad(text, code);
        }
    }
}

// ---- Against the type of a place ----

#[test]
fn what_a_type_takes() {
    let or = |t: Type, w: &str| Or(Box::new(t), vec![w.into()]);
    let face = Anchor(AnchorClass::Face);
    for (text, want) in [
        ("3m", Height),
        ("loft", Height),
        ("loft + 1m", Height),
        ("0", Height),
        ("0", Length),
        ("0", Elev),
        ("0", Angle),
        ("0.0", Length),
        ("-0", Length),
        ("loft", Elev),
        ("loft", Level),
        ("10:12", Slope),
        ("35deg", Slope),
        ("1:50", Scale),
        ("7.5:12", Slope),
        ("(1m, 2m)", Point),
        ("shell.sw", Point),
        ("shell.south", Point),
        ("center", Pos),
        ("3m", Pos),
        ("(5.5m, 55%)", Pos),
        ("(center, 1m)", Pos),
        ("(left(1m), 0)", Pos),
        ("center + 1m", Pos),
        ("(25cm, 50cm)", Tuple(vec![Length, Length])),
        ("north", Dir),
        ("30deg", Dir),
        ("toward(shell.sw)", Dir),
        ("brick", Material),
        ("auto", or(Path, "auto")),
        ("path", or(Path, "auto")),
        ("if true then path else auto", or(Path, "auto")),
        ("shell", Block(None)),
        ("shell", list(Block(None))),
        ("[shell, b]", list(Block(None))),
        ("[]", list(Block(None))),
        ("shell.north", face.clone()),
        ("3", Number),
        ("[1, 2]", list(Number)),
        ("[west, south]", list(Label)),
        ("b", Selector),
        ("kind(wall) and all", Selector),
        ("{ any: 3 }", Record(Vec_::new())),
        ("[1m * i for i in 0..3]", list(Length)),
    ] {
        let (_, found) = infer(text, Some(&want));
        assert!(found.is_empty(), "{text} as {want:?}: {found:#?}");
    }
}

type Vec_<T> = std::vec::Vec<T>;

#[test]
fn what_a_type_does_not_take() {
    let face = Anchor(AnchorClass::Face);
    let shape = words(&["gable", "hip"]);
    for (text, want, code) in [
        ("3.5", Length, codes::E_UNIT_MISSING),
        ("3.5", Height, codes::E_UNIT_MISSING),
        ("num", Length, codes::E_UNIT_MISSING),
        ("3", Elev, codes::E_UNIT_MISSING),
        ("(1, 2m)", Point, codes::E_UNIT_MISSING),
        ("(1m, 2)", Pos, codes::E_UNIT_MISSING),
        ("30", Angle, codes::E_UNIT_MISSING),
        ("loft", Length, codes::E_TYPE_ELEV),
        ("loft - 1m", Length, codes::E_TYPE_ELEV),
        ("(1m, loft)", Pos, codes::E_TYPE_ELEV),
        ("3m", Elev, codes::E_TYPE),
        ("3m", Number, codes::E_TYPE),
        ("2.5", Int, codes::E_TYPE),
        ("9 / 12", Slope, codes::E_TYPE),
        ("1", Bool, codes::E_TYPE),
        ("\"gable\"", shape.clone(), codes::E_ENUM_QUOTED),
        ("\"north\"", Dir, codes::E_ENUM_QUOTED),
        ("\"west\"", Label, codes::E_ENUM_QUOTED),
        ("3m", shape.clone(), codes::E_TYPE),
        ("auto", Length, codes::E_TYPE),
        ("none", list(Block(None)), codes::E_TYPE),
        ("none", shape, codes::E_TYPE),
        ("(1m, 2m, 3m)", Tuple(vec![Length, Length]), codes::E_TYPE),
        ("[1m, 2]", list(Length), codes::E_UNIT_MISSING),
        ("[1m, 2]", list(Label), codes::E_TYPE),
        ("3m", list(Length), codes::E_TYPE),
        ("path", Point, codes::E_TYPE),
        ("shell", face, codes::E_ANCHOR),
        ("shell", Path, codes::E_TYPE),
        ("b", Material, codes::E_TYPE),
        ("path", Block(None), codes::E_TYPE),
    ] {
        let (_, found) = infer(text, Some(&want));
        assert!(!found.is_empty(), "{text} as {want:?}");
        assert!(
            found.iter().all(|d| d.code == code),
            "{text} as {want:?}: {found:#?}"
        );
    }
}

#[test]
fn an_unknown_type_is_the_expected_one_or_the_empty_tuple() {
    assert_eq!(infer("nothing", None).0, Tuple(Vec_::new()));
    assert_eq!(infer("nothing", Some(&Length)).0, Length);
    // One mistake is told once, however far it reaches.
    let (_, found) = infer("max(nothing * 2, 3m) + 1m", Some(&Length));
    assert_eq!(found.len(), 1);
}

#[test]
fn a_tree_that_was_built_and_not_read_has_no_token_places() {
    let b = good("let x = 1m\n");
    let (mut e, _) = parse_expr("2 + 3m");
    fn clear(e: &mut orbit_core::expr::Expr) {
        e.tokens = (0, 0);
        if let orbit_core::expr::Node::Binary(_, a, b) = &mut e.node {
            clear(a);
            clear(b);
        }
    }
    clear(&mut e);
    let at = Loc {
        record: named(&b.doc, "x").id,
        field: Some("value".into()),
        tokens: None,
    };
    let (e, _) = resolve(&e, &b.doc, &at, None, catalog());
    let (_, found) = typecheck(&e, &b.doc, &at, None, catalog());
    assert_eq!(found[0].code, codes::E_UNIT_MISSING);
    assert_eq!(found[0].at.as_ref().unwrap().tokens, None);
    assert!(found[0].fixes.is_empty());
}

// ---- The table of 3.5 and the fixes, on whole files ----

#[test]
fn units_of_the_document_choose_the_fix() {
    assert_eq!(
        fixed("chimney c { width: 3.5 }\n"),
        "chimney c { width: 3.5m }\n"
    );
    let head = "document { units: imperial }\n";
    assert_eq!(
        fixed(&format!("{head}chimney c {{ width: 3.5 }}\n")),
        format!("{head}chimney c {{ width: 3.5ft }}\n")
    );
    assert_eq!(
        fixed("chimney c { width: -3 }\n"),
        "chimney c { width: -3m }\n"
    );
    assert_eq!(
        fixed("group g rotated 30 {}\n"),
        "group g rotated 30deg {}\n"
    );
    assert_eq!(fixed("let x = 3m + 2\n"), "let x = 3m + 2m\n");
}

#[test]
fn a_zero_needs_no_unit() {
    good("level ground at 0\nwindow w { sill: 0 }\n");
}

#[test]
fn an_elevation_where_a_height_is_a_length() {
    let head = "level loft at 2.7m\n";
    assert_eq!(
        fixed(&format!(
            "{head}wall w from (0, 0) to (1m, 0) {{ height: loft }}\n"
        )),
        format!("{head}wall w from (0, 0) to (1m, 0) {{ top: loft }}\n")
    );
    // Where there is no `top` there is no such fix.
    let (_, d) = only(&format!("{head}window w {{ width: loft }}\n"));
    assert_eq!(d.code, codes::E_TYPE_ELEV);
    assert!(d.fixes.is_empty());
}

#[test]
fn a_quotient_where_a_slope_is_wanted() {
    let head = "wall w along rect(1m, 1m)\n";
    assert_eq!(
        fixed(&format!("{head}roof r on w {{ pitch: 9/12 }}\n")),
        format!("{head}roof r on w {{ pitch: 9:12 }}\n")
    );
    assert_eq!(
        fixed(&format!("{head}roof r on w {{ pitch: (7.5/12) }}\n")),
        format!("{head}roof r on w {{ pitch: 7.5:12 }}\n")
    );
}

#[test]
fn an_angle_where_a_direction_is_wanted() {
    assert_eq!(
        fixed("group wing_ at (8m, 2m) facing 30deg {}\n"),
        "group wing_ at (8m, 2m) rotated 30deg {}\n"
    );
}

#[test]
fn a_length_divided_by_a_number_is_a_length() {
    let (b, d) = only("let run = 9m\nfor i in 0..floor(run / 1.2) {}\n");
    assert_eq!(d.code, codes::E_TYPE);
    let out = plain(&printed(&apply(&b.doc, &d.fixes[0])));
    assert_eq!(out, "let run = 9m\nfor i in 0..floor(run / 1.2m) {}\n");
}

#[test]
fn a_block_with_several_faces() {
    let head = "wall partition from (0, 0) to (3m, 0)\n";
    good(&format!("{head}door d in partition\n"));
    let head = "wall partition along polyline((0, 0), (3m, 0), (3m, 3m), (0, 3m))\n";
    let (_, d) = only(&format!("{head}door d in partition\n"));
    assert_eq!(d.code, codes::E_ANCHOR);
    assert!(d.message.contains("`e0`, `e1`, `e2`"), "{}", d.message);
    assert_eq!(d.fixes.len(), 3);
    assert_eq!(
        fixed(&format!("{head}door d in partition\n")),
        format!("{head}door d in partition.e0\n")
    );
}

#[test]
fn edges_take_the_parameters_of_the_kind() {
    good(
        "level g at 0\nwall w on g along rect(4m, 4m) { edges: { north: { top: 2.4m }, west: { thickness: 30cm } } }\n\
         roof r on w { edges: { north: { kind: gable }, south: { pitch: 6:12, overhang: 60cm, plate: g + 2.1m }, east: { kind: abut, against: w } } }\n",
    );
    let (_, d) = only("wall w along rect(4m, 4m) { edges: { west: { thickness: 30 } } }\n");
    assert_eq!(d.code, codes::E_UNIT_MISSING);
}

#[test]
fn materials_by_role() {
    good("window w { materials: { frame: steel, glass: glass } }\n");
    let (_, d) = only("window w { materials: { fram: steel } }\n");
    assert_eq!(d.code, codes::W_PARAM_UNKNOWN);
    assert_eq!(d.fixes.len(), 1);
    good("define d {\n  box frame {}\n  box k { role: leaf }\n}\nd one { materials: { frame: steel, leaf: brick } }\n");
}

#[test]
fn params_with_every_part_of_their_body() {
    good(
        "param a: Length(40cm..2.4m) = 90cm { doc: \"wide\", step: 5cm, soft: (50cm, 1m), choices: [60cm, 90cm], any: true }\n\
         param b: Length(40cm..a - 10cm) = 40cm\nparam c: left | right = left { handed: true }\n\
         param d: Path | auto = auto\nparam e: List<Length> = [1m]\nparam f: (Length, Length) = (1m, 2m)\n\
         param g: Block(wall)\nparam h: Face\nparam i: Material = brick\nparam j: Int = 3\n",
    );
    for (text, code) in [
        ("param a: Length = 3\n", codes::E_UNIT_MISSING),
        ("param a: Length(1..2m) = 1m\n", codes::E_UNIT_MISSING),
        ("param a: Length(1m) = 1m\n", codes::E_TYPE),
        ("param a: Length = 1m { step: 5 }\n", codes::E_UNIT_MISSING),
        (
            "param a: Length = 1m { soft: (1m, 2) }\n",
            codes::E_UNIT_MISSING,
        ),
        (
            "param a: Length = 1m { choices: [1m, 2deg] }\n",
            codes::E_TYPE,
        ),
        ("param a: Length = 1m { any: 1 }\n", codes::E_TYPE),
        ("param a: Length = 1m { doc: 1 }\n", codes::E_TYPE),
        ("param a: Lenth = 1m\n", codes::E_NAME_UNKNOWN),
        ("param a: length = 1m\n", codes::E_NAME_UNKNOWN),
        ("param a: Block(wal)\n", codes::E_KIND_UNKNOWN),
        ("param a: Path | Length = 1m\n", codes::E_TYPE),
        ("param a: left | right = up\n", codes::E_NAME_UNKNOWN),
    ] {
        let b = read(text);
        assert!(b.diags.iter().any(|d| d.code == code), "{text}{}", told(&b));
    }
}

#[test]
fn every_statement_is_checked_wherever_it_stands() {
    for text in [
        "if false {\n  chimney c { width: 3 }\n}\n",
        "for i in 0..0 {\n  chimney c { width: 3 }\n}\n",
        "define d {\n  chimney c { width: 3 }\n}\n",
        "group g {\n  chimney c { width: 3 }\n}\n",
        "defaults chimney { width: 3 }\n",
    ] {
        assert_eq!(fault(text), (codes::E_UNIT_MISSING, "3".into()), "{text}");
    }
}

#[test]
fn statements_have_their_types() {
    for (text, code) in [
        ("if 3 {}\n", codes::E_TYPE),
        ("for i in 3m {}\n", codes::E_TYPE),
        ("require 3m, \"a\"\n", codes::E_TYPE),
        ("define d {\n  void { profile: 3m }\n}\n", codes::E_TYPE),
        (
            "define d {\n  clearance c { shape: rect(1m, 1m) }\n}\n",
            codes::E_TYPE,
        ),
        (
            "define d {\n  anchor c { at: 3 }\n}\n",
            codes::E_UNIT_MISSING,
        ),
    ] {
        assert_eq!(fault(text).0, code, "{text}");
    }
    good("define d {\n  void: none\n}\n");
}

#[test]
fn a_mistake_in_a_function_is_told_at_the_call() {
    let text = "let f(a) = a + 1m\nlet x = f(3deg)\n";
    let (b, d) = only(text);
    assert_eq!(place(&b.map, &d), "2:9 E-TYPE");
    assert!(d.message.contains("in `f`"), "{}", d.message);
    // One that no argument makes is told where it is.
    let (b, d) = only("let f(a) = 1m + true\nlet x = f(3deg)\n");
    assert_eq!(place(&b.map, &d), "1:12 E-TYPE");
}

#[test]
fn deep_and_long_expressions_do_not_exhaust_the_stack() {
    let sum = vec!["1m"; 390].join(" + ");
    good(&format!("let x = {sum}\n"));
    let nested = format!("{}1m{}", "(".repeat(60), ")".repeat(60));
    good(&format!("let x = {nested}\n"));
    // A long chain of names: what lies too deep is taken as unknown, and reported by nobody.
    let chain: String = (1..300)
        .map(|i| format!("let a{i} = a{} + 1m\n", i - 1))
        .collect();
    good(&format!("let a0 = 1m\n{chain}"));
    let ring = "let a = b\nlet b = c\nlet c = a\n";
    good(ring);
}

/// Each of these is short and doubles at every step. None may take more than a moment.
#[test]
fn what_doubles_at_each_step_does_not_double_the_work() {
    let tower = |first: &str, step: &dyn Fn(usize) -> String| -> String {
        let steps: String = (1..60).map(step).collect();
        format!("{first}\n{steps}")
    };
    let calls = tower("let f0(x) = x", &|i| {
        format!("let f{i}(x) = f{0}(x) + f{0}(x)\n", i - 1)
    });
    // Deeper than 48 functions the type is unknown, and nothing is said of it.
    good(&format!("{calls}let y = f59(1m)\nlet z = f9(1m) + 1m\n"));
    assert_eq!(
        fault(&format!("{calls}let z = f9(1m) + 1\n")).0,
        codes::E_UNIT_MISSING
    );
    good(&tower("let a0 = 1m", &|i| {
        format!("let a{i} = (a{0}, a{0})\n", i - 1)
    }));
    good(&format!(
        "{}let y = f40(1m)\n",
        tower("let f0(x) = x", &|i| format!(
            "let f{i}(x) = (f{0}(x), f{0}(x))\n",
            i - 1
        ))
    ));
    // The parser reads 64 levels, and a condition in parentheses is two.
    let nested =
        |n: usize, open: &str, close: &str| format!("{}true{}", open.repeat(n), close.repeat(n));
    good(&format!("let x = {}\n", nested(40, "(true == ", ")")));
    good(&format!("let x = {}\n", nested(40, "(", " == true)")));
    good(&format!(
        "let x = {}\n",
        nested(28, "(if true then false else ", ")")
    ));
    good(&format!(
        "let x = {}\n",
        nested(18, "(true == (if true then false else ", "))")
    ));
}
