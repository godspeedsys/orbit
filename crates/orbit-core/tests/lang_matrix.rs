//! Whole tables of the type rules, against an account of 2.2 that is written here and not taken from the checker: every
//! operator between every two types, and every parameter of every test kind with a value of every type.

mod lang_common;

use std::collections::BTreeMap;

use lang_common::catalog::catalog;
use lang_common::doc::*;
use orbit_core::diag::{codes, Severity};
use orbit_core::ids::Loc;
use orbit_core::kinds::AnchorClass;
use orbit_core::lang::{parse_expr, resolve, typecheck};
use orbit_core::types::Type;
use proptest::prelude::*;

// ---- Operators ----

/// What 2.2 says of two operands.
#[derive(Debug, PartialEq)]
enum Says {
    Is(Type),
    Error(&'static str),
    /// It leaves the case open.
    Nothing,
}

/// The operands: how they are written, and their types. None of them is a zero, which has rules of its own.
const OPERANDS: &[(&str, Type)] = &[
    ("3", Type::Int),
    ("2.5", Type::Number),
    ("55%", Type::Percent),
    ("slope(30deg)", Type::Slope),
    ("9:12", Type::Ratio),
    ("3m", Type::Length),
    ("(3m * 2m)", Type::Area),
    ("loft", Type::Elev),
    ("30deg", Type::Angle),
    ("true", Type::Bool),
    ("\"a\"", Type::Text),
    ("shell.sw", Type::Point),
    ("(1m, 2m)", Type::Vec),
    ("rect(1m, 1m)", Type::Path),
    ("box(1m, 1m, 1m)", Type::Shape),
];

/// The power of a length that a type is: "any other result whose length exponent is not 0, 1 or 2 is `E-TYPE`".
fn exponent(t: &Type) -> Option<i32> {
    match t {
        Type::Int | Type::Number => Some(0),
        Type::Length => Some(1),
        Type::Area => Some(2),
        _ => None,
    }
}

fn power(n: i32) -> Says {
    match n {
        0 => Says::Is(Type::Number),
        1 => Says::Is(Type::Length),
        2 => Says::Is(Type::Area),
        _ => Says::Error(codes::E_TYPE),
    }
}

fn rule(op: &str, a: &Type, b: &Type) -> Says {
    use Says::*;
    use Type::*;
    let number = |t: &Type| matches!(t, Int | Number);
    let sum = matches!(op, "+" | "-");
    // "A ratio used in arithmetic is `E-TYPE-AMBIGUOUS`."
    if *a == Ratio || *b == Ratio {
        return Error(codes::E_TYPE_AMBIGUOUS);
    }
    match (op, a, b) {
        ("+" | "-", Elev, Length) | ("+", Length, Elev) => return Is(Elev),
        ("-", Elev, Elev) => return Is(Length),
        ("+" | "-", Point, Vec) => return Is(Point),
        ("-", Point, Point) => return Is(Vec),
        ("+", Text, Text) => return Is(Text),
        ("+", Path, Path) => return Is(Path),
        ("+" | "-", Shape, Shape) => return Is(Shape),
        ("+", Vec, Point) => return Nothing,
        _ => {}
    }
    // "A bare `3.5` where a length is expected."
    let long = |t: &Type| matches!(t, Length | Elev);
    if sum && (number(a) && long(b) || long(a) && number(b)) {
        return Error(codes::E_UNIT_MISSING);
    }
    if *a == Elev || *b == Elev {
        return Error(codes::E_TYPE_ELEV);
    }
    // Of these the section says nothing more than that they have no sum with other things.
    let open = |t: &Type| matches!(t, Percent | Slope | Angle | Vec);
    if open(a) || open(b) {
        return match (op, a, b) {
            // Of an `Int` too, but a share of it is no whole number.
            ("*", Percent, Int) | ("*", Int, Percent) => Is(Number),
            ("*", Percent, t) | ("*", t, Percent) if exponent(t).is_some() => Is(t.clone()),
            ("*", Percent, Angle) | ("*", Angle, Percent) => Is(Angle),
            ("*", Slope, Length) | ("*", Length, Slope) => Is(Length),
            ("+" | "-", Vec, Vec) => Is(Vec),
            ("+" | "-", a, b) if a == b => Is(a.clone()),
            ("+" | "-", a, b) if !number(a) && !number(b) => Error(codes::E_TYPE),
            _ => Nothing,
        };
    }
    match (exponent(a), exponent(b)) {
        (Some(_), Some(_)) if sum && *a == Int && *b == Int => Is(Int),
        (Some(m), Some(n)) if sum && m == n => power(m),
        (Some(m), Some(n)) if op == "*" && m + n == 0 && *a == Int && *b == Int => Is(Int),
        (Some(m), Some(n)) if op == "*" => power(m + n),
        (Some(m), Some(n)) if op == "/" => power(m - n),
        _ => Error(codes::E_TYPE),
    }
}

const DOC: &str = "level ground at 0\nlevel loft at 2.7m\nwall shell on ground along rect(8m, 6m)\nlet here = 0\n";

fn types_of(texts: &[String], want: Option<&Type>) -> Vec<(Type, Vec<&'static str>)> {
    let b = good(DOC);
    let names: BTreeMap<&str, String> = ["loft", "shell"]
        .iter()
        .map(|n| {
            (
                *n,
                orbit_core::lang::expr::text::spell_id(named(&b.doc, n).id),
            )
        })
        .collect();
    let at = Loc {
        record: named(&b.doc, "here").id,
        field: Some("value".into()),
        tokens: None,
    };
    let one = |text: &String| {
        let text = names
            .iter()
            .fold(text.clone(), |t, (n, id)| t.replace(n, id));
        let (e, problems) = parse_expr(&text);
        assert!(problems.is_empty(), "{text}");
        let (e, mut found) = resolve(&e, &b.doc, &at, want, catalog());
        let (ty, more) = typecheck(&e, &b.doc, &at, want, catalog());
        found.extend(more);
        (ty, found.iter().map(|d| d.code).collect())
    };
    texts.iter().map(one).collect()
}

#[test]
fn every_operator_between_every_two_types() {
    let mut texts = Vec::new();
    let mut rules = Vec::new();
    for op in ["+", "-", "*", "/"] {
        for (a, t) in OPERANDS {
            for (b, u) in OPERANDS {
                texts.push(format!("{a} {op} {b}"));
                rules.push(rule(op, t, u));
            }
        }
    }
    let mut wrong = Vec::new();
    let mut decided = 0;
    for ((text, says), (ty, found)) in texts.iter().zip(rules).zip(types_of(&texts, None)) {
        // Whatever it is, there is one type or one mistake.
        assert!(found.len() <= 1, "{text}: {found:?}");
        decided += usize::from(says != Says::Nothing);
        let right = match &says {
            Says::Is(t) => found.is_empty() && *t == ty,
            Says::Error(code) => found == [*code],
            Says::Nothing => true,
        };
        if !right {
            wrong.push(format!("{text}: {ty:?} {found:?}, and 2.2 says {says:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(decided > 700, "{decided}");
}

/// "Comparison requires equal dimensions."
#[test]
fn every_comparison_between_every_two_types() {
    let ordered = |t: &Type| {
        use Type::*;
        matches!(
            t,
            Int | Number | Percent | Slope | Ratio | Length | Area | Elev | Angle
        )
    };
    let number = |t: &Type| matches!(t, Type::Int | Type::Number);
    for op in ["<", "<=", ">", ">=", "==", "!="] {
        let pairs = || {
            OPERANDS
                .iter()
                .flat_map(|a| OPERANDS.iter().map(move |b| (a, b)))
        };
        let texts: Vec<String> = pairs()
            .map(|(a, b)| format!("{} {op} {}", a.0, b.0))
            .collect();
        for (((a, b), text), (ty, found)) in pairs().zip(&texts).zip(types_of(&texts, None)) {
            assert_eq!(ty, Type::Bool, "{text}");
            assert!(found.len() <= 1, "{text}: {found:?}");
            let same = a.1 == b.1 || number(&a.1) && number(&b.1);
            if same && ordered(&a.1) && a.1 != Type::Ratio {
                assert!(found.is_empty(), "{text}: {found:?}");
            }
            let equal = |t: &Type| ordered(t) || matches!(t, Type::Bool | Type::Text);
            if same && matches!(op, "==" | "!=") && equal(&a.1) {
                assert!(found.is_empty(), "{text}: {found:?}");
            }
            let dimension = |t: &Type| {
                exponent(t).is_some()
                    || matches!(t, Type::Elev | Type::Angle | Type::Bool | Type::Text)
            };
            if !same && dimension(&a.1) && dimension(&b.1) {
                assert_eq!(found.len(), 1, "{text}");
            }
        }
    }
}

/// "Comparison requires equal dimensions", and equal has no first and second: `a == b` and `b == a` have one verdict, for
/// every two of the operands above and of values that only a parameter takes otherwise.
#[test]
fn a_comparison_does_not_depend_on_the_order() {
    let mut operands: Vec<&str> = OPERANDS.iter().map(|(t, _)| *t).collect();
    operands.extend([
        "0",
        "shell",
        "shell.south",
        "left(1m)",
        "toward(shell.sw)",
        "kind(wall)",
        "#FF0000",
        "[1m, 2m]",
        "[1, 2]",
        "[]",
        "(1m, 55%)",
        "{ a: 1 }",
        "none",
        "north",
    ]);
    let swapped = |op: &str| match op {
        "<" => ">",
        "<=" => ">=",
        ">" => "<",
        ">=" => "<=",
        _ => "",
    };
    let mut wrong = Vec::new();
    for op in ["<", "<=", ">", ">=", "==", "!="] {
        let back = Some(swapped(op)).filter(|s| !s.is_empty()).unwrap_or(op);
        let (mut there, mut again) = (Vec::new(), Vec::new());
        for (i, a) in operands.iter().enumerate() {
            for b in &operands[i..] {
                there.push(format!("({a}) {op} ({b})"));
                again.push(format!("({b}) {back} ({a})"));
            }
        }
        let found = types_of(&there, None)
            .into_iter()
            .zip(types_of(&again, None));
        for ((a, b), ((_, x), (_, y))) in there.iter().zip(&again).zip(found) {
            if x != y {
                wrong.push(format!("{a}: {x:?}, and {b}: {y:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---- Parameters ----

/// Values of every type, each with the types it is taken for.
const VALUES: &[(&str, &[&str])] = &[
    ("3", &["Int", "Number"]),
    ("2.5", &["Number"]),
    ("55%", &["Percent"]),
    ("9:12", &["Slope", "Scale"]),
    ("3m", &["Length", "Height", "Pos"]),
    ("(3m * 2m)", &["Area"]),
    ("loft", &["Elev", "Height", "Level", "Block", "Selector"]),
    ("loft + 1m", &["Elev", "Height"]),
    ("30deg", &["Angle", "Slope", "Dir"]),
    ("true", &["Bool"]),
    ("\"a\"", &["Text"]),
    ("#FF0000", &["Color"]),
    ("shell.sw", &["Point"]),
    ("(1m, 2m)", &["Vec", "Point", "Pos"]),
    ("(1m, 55%)", &["Pos"]),
    ("left(1m)", &["Pos"]),
    ("rect(1m, 1m)", &["Path"]),
    ("box(1m, 1m, 1m)", &["Shape"]),
    ("shell", &["Block", "Selector"]),
    ("shell.south", &["Face", "Point", "Block"]),
    ("kind(wall)", &["Selector"]),
    ("toward(shell.sw)", &["Dir"]),
    ("glass", &["Material"]),
];

fn type_word(t: &Type) -> Option<&'static str> {
    Some(match t {
        Type::Int => "Int",
        Type::Number => "Number",
        Type::Percent => "Percent",
        Type::Slope => "Slope",
        Type::Scale => "Scale",
        Type::Length => "Length",
        Type::Height => "Height",
        Type::Area => "Area",
        Type::Elev => "Elev",
        Type::Angle => "Angle",
        Type::Bool => "Bool",
        Type::Text => "Text",
        Type::Color => "Color",
        Type::Point => "Point",
        Type::Vec => "Vec",
        Type::Pos => "Pos",
        Type::Path => "Path",
        Type::Shape => "Shape",
        Type::Level => "Level",
        Type::Block(_) => "Block",
        Type::Anchor(AnchorClass::Face) => "Face",
        Type::Selector => "Selector",
        Type::Dir => "Dir",
        Type::Material => "Material",
        _ => return None,
    })
}

/// Whether the type takes the value; None when this account does not say.
fn takes(t: &Type, value: &str, of: &[&str]) -> Option<bool> {
    match t {
        Type::Or(t, words) => takes(t, value, of).map(|y| y || words.iter().any(|w| **w == *value)),
        Type::Enum(words) => Some(words.iter().any(|w| **w == *value)),
        Type::List(t) if type_word(t).is_some() => match &**t {
            // One block stands for a list of one.
            Type::Block(_) => None,
            _ => Some(false),
        },
        // Which face anchor is meant as a block, or a face as a point, is said in 4.2 for each kind.
        Type::Block(_) if value == "shell.south" => None,
        t => type_word(t).map(|w| of.contains(&w)),
    }
}

#[test]
fn every_parameter_takes_the_values_of_its_type_and_no_others() {
    let mut count = 0;
    let mut wrong = Vec::new();
    for (kind, schema) in schemas() {
        for (name, ty) in &schema {
            for (value, of) in VALUES {
                let Some(right) = takes(ty, value, of) else {
                    continue;
                };
                // "The clause `facing` takes the first two only": a compass word or `toward`, and no angle.
                let right = right && (name != "facing" || *value != "30deg");
                let b = read(&format!("{DOC}{kind} probe {{ {name}: {value} }}\n"));
                let errors: Vec<_> = b
                    .diags
                    .iter()
                    .filter(|d| d.severity == Severity::Error)
                    .collect();
                count += 1;
                if right != errors.is_empty() || errors.len() > 1 {
                    wrong.push(format!("{kind}.{name}: {ty:?} = {value}: {}", told(&b)));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {count}\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(count > 3000, "{count}");
}

#[test]
fn every_word_of_every_enum_is_a_word_and_none_in_quotes() {
    for (kind, schema) in schemas() {
        for (name, ty) in &schema {
            let words = match ty {
                Type::Enum(w) | Type::Or(_, w) => w,
                _ => continue,
            };
            for w in words {
                let b = read(&format!("{DOC}{kind} probe {{ {name}: {w} }}\n"));
                assert!(b.diags.is_empty(), "{kind}.{name}: {w}\n{}", told(&b));
                if matches!(ty, Type::Enum(_)) {
                    let text = format!("{DOC}{kind} probe {{ {name}: \"{w}\" }}\n");
                    assert_eq!(fault(&text).0, codes::E_ENUM_QUOTED, "{text}");
                    assert!(fixed(&text).contains(&format!("{name}: {w}")));
                }
            }
        }
    }
}

/// The kinds of the test catalogue with the parameters that are their own.
fn schemas() -> Vec<(String, Vec<(String, Type)>)> {
    lang_common::catalog::all_params()
}

// ---- What is left of the diagnostics ----

#[test]
fn a_word_hides_a_variable_too() {
    let text = "level g at 0\nfloor f on g\nlet x = [f.outline.edge(west) for west in 0..3]\n";
    let (_, d) = only(text);
    assert_eq!(d.code, codes::W_SHADOW);
    assert!(d.message.contains("variable"), "{}", d.message);
}

#[test]
fn the_arguments_of_min_have_no_labels() {
    let (_, d) = only("let x = min(a: 1m, 2m)\n");
    assert_eq!(d.code, codes::E_TYPE);
    assert!(d.message.contains("no labels"), "{}", d.message);
}

#[test]
fn a_tree_that_is_no_expression_is_reported() {
    let b = good(DOC);
    let at = Loc {
        record: named(&b.doc, "here").id,
        field: Some("value".into()),
        tokens: None,
    };
    let (e, problems) = parse_expr("1m +");
    assert_eq!(problems.len(), 1);
    let (_, found) = typecheck(&e, &b.doc, &at, Some(&Type::Length), catalog());
    assert_eq!(
        found.iter().map(|d| d.code).collect::<Vec<_>>(),
        [codes::E_EXPR_STORED]
    );
}

// ---- Properties ----

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, failure_persistence: None, ..ProptestConfig::default() })]

    /// "Declarations are visible throughout their scope": the order of the statements changes no meaning, no mistake and
    /// no id.
    #[test]
    fn the_order_of_statements_changes_nothing(
        values in prop::collection::vec((0..8usize, 0..8usize, 0..7usize), 8),
        order in Just((0..8usize).collect::<Vec<_>>()).prop_shuffle(),
    ) {
        let line = |i: usize| {
            let (a, b, shape) = values[i];
            // A value names only what comes before it here, so that nothing goes round in a circle.
            let (a, b) = (a.min(i.saturating_sub(1)), b.min(i.saturating_sub(1)));
            match (i, shape) {
                (0, _) => "let n0 = 1m\n".to_string(),
                (_, 0) => format!("let n{i} = n{a} + n{b}\n"),
                (_, 1) => format!("let n{i} = n{a} * n{b}\n"),
                (_, 2) => format!("let n{i} = if n{a} > n{b} then 1m else n{a}\n"),
                (_, 3) => format!("chimney n{i} {{ width: n{a}, depth: n{b} }}\n"),
                (_, 4) => format!("let n{i} = n{a}.width\n"),
                (_, 5) => format!("box n{i} on n{a} {{ height: n{b} }}\n"),
                _ => format!("let n{i} = gone + n{a}\n"),
            }
        };
        let source = |order: &[usize]| order.iter().map(|i| line(*i)).collect::<String>();
        let (a, b) = (read(&source(&(0..8).collect::<Vec<_>>())), read(&source(&order)));
        prop_assert_eq!(&a.doc.records, &b.doc.records);
        let told = |b: &orbit_core::lang::Bare| {
            let mut all: Vec<String> = b.diags.iter().map(|d| format!("{:?} {} {}", d.at, d.code, d.message)).collect();
            all.sort();
            all
        };
        prop_assert_eq!(told(&a), told(&b));
    }

    /// What is inferred without a mistake is taken where that type is wanted.
    #[test]
    fn an_expression_fits_its_own_type(picks in prop::collection::vec((0..OPERANDS.len(), 0..4usize), 1..4)) {
        let mut text = String::new();
        for (n, (i, op)) in picks.iter().enumerate() {
            if n > 0 {
                text += [" + ", " - ", " * ", " / "][*op];
            }
            text += OPERANDS[*i].0;
        }
        let (ty, found) = types_of(std::slice::from_ref(&text), None).remove(0);
        prop_assert!(found.len() <= 1, "{}: {:?}", text, found);
        if found.is_empty() && ty != Type::Ratio {
            let again = types_of(std::slice::from_ref(&text), Some(&ty)).remove(0);
            prop_assert!(again.1.is_empty(), "{} as {:?}: {:?}", text, ty, again.1);
        }
    }
}
