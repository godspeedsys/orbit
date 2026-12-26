//! The schema card (9.5): the page on the language, the cards of kinds, classes and definitions, and their examples.

mod lang_common;

use std::sync::Arc;

use lang_common::catalog::{all_params, catalog};
use orbit_core::diag::{Diag, DiagId, Severity};
use orbit_core::eval::{Anchor, Blocked, Cx, Eval};
use orbit_core::ids::{KindRef, Sym};
use orbit_core::kinds::*;
use orbit_core::lang::{bare_with, card, card_in, card_of, type_text, value_text};
use orbit_core::num::Rect2;
use orbit_core::types::Type;
use orbit_core::value::{TextPart, Value};

fn errors(text: &str, catalog: &Catalog) -> Vec<Diag> {
    let found = bare_with("card", text, catalog).diags;
    let bad = found.into_iter().filter(|d| d.severity == Severity::Error);
    bad.collect()
}

/// The example at the end of a card.
fn example(card: &str) -> Option<String> {
    let (_, text) = card.split_once("\nExample\n")?;
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.strip_prefix("  ").unwrap())
        .collect();
    Some(lines.join("\n"))
}

/// A list of a card: the lines that stand under a head.
fn list(card: &str, head: &str) -> Vec<String> {
    let lines = card.lines().skip_while(|l| !l.starts_with(head)).skip(1);
    lines
        .take_while(|l| l.starts_with("  "))
        .map(|l| l[2..].to_string())
        .collect()
}

// ---- A kind with everything a schema can say ----

struct Kind(KindSchema);

const NOT: Blocked = Blocked { cause: DiagId(0) };

impl BlockKind for Kind {
    fn schema(&self) -> &KindSchema {
        &self.0
    }
    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Err(NOT)
    }
    fn plan_extent(&self, _: &mut Cx) -> Eval<Rect2> {
        Err(NOT)
    }
    fn anchors(&self, _: &mut Cx) -> Eval<Vec<Sym>> {
        Err(NOT)
    }
    fn anchor(&self, _: &mut Cx, _: &str) -> Eval<Anchor> {
        Err(NOT)
    }
    fn envelope(&self, _: &mut Cx) -> Eval<Envelope> {
        Err(NOT)
    }
}

fn param(name: &str, ty: Type, default: DefaultSpec, doc: &str) -> ParamSpec {
    ParamSpec {
        name: name.into(),
        ty,
        default,
        hard: None,
        soft: None,
        choices: None,
        any: false,
        step: None,
        clause: None,
        handed: false,
        fact: false,
        since: 1,
        doc: doc.into(),
    }
}

fn words(list: &[&str]) -> Vec<Sym> {
    list.iter().map(|w| Sym::from(*w)).collect()
}

fn range(a: f64, b: f64) -> Option<(Value, Value)> {
    Some((Value::Length(a), Value::Length(b)))
}

fn bench() -> KindSchema {
    let length = |x: f64| DefaultSpec::Value(Value::Length(x));
    let module = DefaultSpec::Module {
        metric: Value::Length(0.9),
        imperial: Value::Length(36.0 * 0.0254),
    };
    let auto = |t: Type| Type::Or(Box::new(t), words(&["auto"]));
    let wood = DefaultSpec::Value(Value::Word("timber".into()));
    KindSchema {
        name: "bench".into(),
        class: "object".into(),
        version: 1,
        flags: KindFlags {
            physical: true,
            ..KindFlags::default()
        },
        params: vec![
            ParamSpec {
                hard: range(0.4, 2.4),
                soft: range(0.6, 1.8),
                step: Some(Value::Length(0.05)),
                ..param("width", Type::Length, module, "along the wall")
            },
            param("seats", Type::Int, DefaultSpec::Required, "how many sit"),
            ParamSpec {
                choices: Some(vec![Value::Length(0.018), Value::Length(0.025)]),
                any: true,
                ..param("board", Type::Length, length(0.018), "")
            },
            param(
                "depth",
                Type::Length,
                DefaultSpec::Expr("self.width / 2".into()),
                "",
            ),
            param("top", auto(Type::Height), DefaultSpec::Auto, ""),
            param("finish", Type::Enum(words(&["timber", "steel"])), wood, ""),
            param("along", Type::Path, DefaultSpec::Auto, "a row of them"),
        ],
        outputs: vec![OutputSpec {
            name: "area".into(),
            ty: Type::Area,
            group: OutputGroup(0),
            stage: 1,
            doc: "of the seat".into(),
        }],
        anchors: vec![
            AnchorSpec {
                name: AnchorName::Fixed("seat".into()),
                class: AnchorClass::Face,
                doc: "".into(),
            },
            AnchorSpec {
                name: AnchorName::Indexed("place".into()),
                class: AnchorClass::Point,
                doc: "from the left".into(),
            },
        ],
        roles: vec![
            RoleSpec {
                name: "seat".into(),
                primary: true,
            },
            RoleSpec {
                name: "legs".into(),
                primary: false,
            },
        ],
        under: CapMode::Resolve,
        auto_top: Some("top".into()),
        generates: vec![("rest".into(), KindRef::Builtin("box".into()))],
        expects: Vec::new(),
    }
}

/// The test catalogue and one more kind.
fn with(schema: KindSchema) -> Catalog {
    let base = catalog();
    let mut out = Catalog {
        version: base.version,
        kinds: base.kinds.clone(),
        classes: base.classes.clone(),
        class_params: base.class_params.clone(),
        prelude: Vec::new(),
        rules: Vec::new(),
        solvers: Solvers {
            plan: base.solvers.plan.clone(),
            joints: base.solvers.joints.clone(),
            roofs: base.solvers.roofs.clone(),
        },
    };
    out.kinds
        .insert(schema.name.clone(), Arc::new(Kind(schema)));
    out
}

#[test]
fn a_card_says_all_that_a_schema_says() {
    let want = "\
bench, a kind of the class object
  bench [name] [on …] [against …] [at …] [along …] [facing …] [rotated …] { key: value, … }

Clauses, which may also stand in the body
  along: Path  // a row of them

Parameters, `key: Type(range) = default [imperial default]`; one without a default is worked out
  width: Length(40cm..2.4m) = 90cm [3ft] { soft: (60cm, 1.8m), step: 5cm }  // along the wall
  seats: Int  // required; how many sit
  board: Length = 1.8cm { choices: [1.8cm, 2.5cm], any: true }
  depth: Length = self.width / 2
  top: Height | auto = auto
  finish: timber | steel = timber

As all that is built: `material`, `materials`, `through`, `under`, `cut_by`, `fuse`, `clear`, `tags`, `rules`, `hidden`, `mark`
Left out, `top` ends level under the cover above it.

Others may read, as `name.key`
  area: Area  // of the seat

Anchors
  seat (face)
  place[i] (point)  // from the left

Roles, the keys of `materials`: seat, legs

Makes, and `name.key` names: rest (box)

Example
  bench sample { seats: 1 }
";
    let catalog = with(bench());
    let got = card_of(&catalog, "bench").unwrap();
    assert_eq!(got, want.replace("1.8cm", "18mm").replace("2.5cm", "25mm"));
}

/// What a card shows as a default or a bound is read back as that value, in a definition of the same parameter.
#[test]
fn the_parameters_are_written_as_a_definition_declares_them() {
    let text = "\
define bench {
  param width: Length(40cm..2.4m) = 90cm { soft: (60cm, 1.8m), step: 5cm }
  param board: Length = 18mm { choices: [18mm, 25mm], any: true }
  param depth: Length = self.width / 2
  param finish: timber | steel = timber
  box seat { size: (width, depth, board) }
}
bench b
";
    assert_eq!(errors(text, catalog()), []);
}

#[test]
fn a_kind_with_no_example_that_checks_has_none() {
    let mut schema = bench();
    // Nothing can stand for a block that is not there.
    schema.params = vec![param(
        "of_what",
        Type::Block(None),
        DefaultSpec::Required,
        "",
    )];
    let card = card_of(&with(schema), "bench").unwrap();
    assert_eq!(example(&card), None);
    assert!(card.contains("  of_what: Block  // required\n"), "{card}");
}

// ---- Types and values ----

#[test]
fn types_are_in_the_words_of_the_language() {
    let list = |t| Type::List(Box::new(t));
    let or = |t, w: &[&str]| Type::Or(Box::new(t), words(w));
    for (ty, want) in [
        (Type::Length, "Length"),
        (Type::Enum(words(&["left", "right"])), "left | right"),
        (or(Type::Path, &["auto"]), "Path | auto"),
        (or(Type::Number, &[]), "Number"),
        (list(or(Type::Length, &["none"])), "List<Length | none>"),
        (list(Type::Block(None)), "List<Block>"),
        (
            Type::Block(Some(KindRef::Builtin("wall".into()))),
            "Block(wall)",
        ),
        (Type::Anchor(AnchorClass::Face), "Face"),
        (
            Type::Tuple(vec![Type::Length, Type::Angle]),
            "(Length, Angle)",
        ),
        (
            Type::Record(vec![("south".into(), Type::Length)]),
            "{ south: Length }",
        ),
        (Type::Record(Vec::new()), "{ … }"),
    ] {
        assert_eq!(type_text(&ty), want);
    }
}

#[test]
fn values_are_literals_a_designer_would_write() {
    for (value, want) in [
        (Value::Length(0.0), "0"),
        (Value::Length(2.4), "2.4m"),
        (Value::Length(0.9), "90cm"),
        (Value::Length(0.006), "6mm"),
        (Value::Length(0.0125), "12.5mm"),
        (Value::Length(-0.4), "-40cm"),
        // The sum is 0.30000000000000004.
        (Value::Length(0.1 + 0.2), "30cm"),
        (Value::Elev(2.7), "2.7m"),
        (Value::Slope(0.75), "9:12"),
        (Value::Scale(0.02), "1:50"),
        (Value::Number(0.25), "0.25"),
        (Value::Int(4), "4"),
        (Value::Bool(true), "true"),
        (Value::Word("gable".into()), "gable"),
        (Value::Text([TextPart::Lit("a b".into())].into()), "\"a b\""),
        (
            Value::List([Value::Length(1.0), Value::Length(0.5)].into()),
            "[1m, 50cm]",
        ),
    ] {
        assert_eq!(value_text(&value), want);
    }
}

/// The imperial default of a module, in feet, inches and sixteenths.
#[test]
fn an_imperial_default_is_in_feet_and_inches() {
    let inch = 0.0254;
    for (x, want) in [
        (36.0 * inch, "3ft"),
        (80.0 * inch, "6ft 8in"),
        (8.0 * inch, "8in"),
        (0.5 * inch, "1/2in"),
        (5.75 * inch, "5 3/4in"),
        (12.0625 * inch, "1ft 1/16in"),
        // No multiple of 1/16 in.
        (0.1, "10cm"),
    ] {
        let mut schema = bench();
        schema.params[0].default = DefaultSpec::Module {
            metric: Value::Length(1.0),
            imperial: Value::Length(x),
        };
        let card = card_of(&with(schema), "bench").unwrap();
        assert!(
            card.contains(&format!(" = 1m [{want}] {{ soft")),
            "{want}\n{card}"
        );
        // And it is a length of the language.
        let text = format!("let a = {want}\nrequire abs(a - {x}m) < 0.001mm, \"no\"\n");
        assert_eq!(errors(&text, catalog()), []);
    }
}

// ---- The kinds of the catalogue ----

/// Written out for three kinds: one that stands, one that is hosted, one that is not built.
#[test]
fn cards_of_the_catalogue_are_stable_text() {
    let common = "As all that is built: `material`, `materials`, `through`, `under`, `cut_by`, `fuse`, `clear`, `tags`, `rules`, `hidden`, `mark`";
    let notation = "Parameters, `key: Type(range) = default [imperial default]`; one without a default is worked out";
    let wall = format!(
        "\
wall
  wall [name] [from … to …] [on …] [against …] [at …] [along …] [facing …] [rotated …] {{ key: value, … }}

Clauses, which may also stand in the body
  along: Path
  from: Point
  to: Point

{notation}
  top: Height | auto = auto
  height: Length
  thickness: Length
  justify: outside | center | inside | left | right
  edges: {{ … }}
  attach: open | closed
  root: Elev

{common}

Others may read, as `name.key`
  path: Path
  length: Length
  outline: Path
  top: Elev

Anchors
  one for each edge of its path: `south`, `east`, `north`, `west` of a `rect` (face)

Roles, the keys of `materials`: core, outside, inside

Example
  level ground at 0
  wall shell on ground along rect(8m, 6m)
"
    );
    let window = format!(
        "\
window
  window [name] [in …] [at …] {{ key: value, … }}
  placed `in` a face of: wall, glazing

Clauses, which may also stand in the body
  in: Face  // of the class
  at: Pos  // of the class

{notation}
  style: fixed | casement | double_hung | slider
  frame_width: Length
  width: Length  // of the class
  height: Length  // of the class
  head: Height  // of the class
  sill: Height | auto = auto  // of the class

{common}

Others may read, as `name.key`
  mark: Text
  sill: Elev

Anchors
  sill_edge (edge)
  head_edge (edge)

Roles, the keys of `materials`: frame, glass

Example
  wall shell along rect(8m, 6m)
  window w in shell.south at left(1m) {{ width: 1.2m, height: 1.4m, sill: 90cm }}
"
    );
    let schedule = format!(
        "\
schedule, a kind of the class annotation
  schedule [name] [of …] {{ key: value, … }}

Clauses, which may also stand in the body
  of: Selector

{notation}
  columns: List<Text>
  group: Bool

Example
  schedule doors of class(door)
"
    );
    for (kind, want) in [("wall", wall), ("window", window), ("schedule", schedule)] {
        assert_eq!(card_of(catalog(), kind).unwrap(), want, "{kind}");
        assert_eq!(card_of(catalog(), kind), card_of(catalog(), kind));
    }
}

/// Every parameter, output, anchor and role of every kind is on its card, once.
#[test]
fn a_card_leaves_nothing_out() {
    for (kind, params) in all_params() {
        let card = card_of(catalog(), &kind).unwrap();
        let mut lines = list(&card, "Clauses, ");
        lines.extend(list(&card, "Parameters, "));
        let mut got: Vec<&str> = lines.iter().map(|l| l.split(':').next().unwrap()).collect();
        let mut want: Vec<&str> = params.iter().map(|p| &*p.0).collect();
        let schema = catalog().kinds[&*kind].schema();
        let class = catalog().class_params.get(&schema.class);
        want.extend(class.iter().flat_map(|c| &c.params).map(|p| &*p.name));
        got.sort_unstable();
        want.sort_unstable();
        want.dedup();
        assert_eq!(got, want, "{card}");
        let outputs = list(&card, "Others may read");
        assert_eq!(outputs.len(), schema.outputs.len(), "{card}");
        assert_eq!(list(&card, "Anchors").len(), schema.anchors.len(), "{card}");
        let roles: Vec<&str> = schema.roles.iter().map(|r| &*r.name).collect();
        if !roles.is_empty() {
            let line = format!("Roles, the keys of `materials`: {}\n", roles.join(", "));
            assert!(card.contains(&line), "{card}");
        }
    }
}

/// "An example": each is read, checks without an error and has a block of the kind in its last line.
#[test]
fn every_kind_has_an_example_that_checks() {
    for kind in catalog().kinds.keys() {
        let card = card_of(catalog(), kind).unwrap();
        let text = example(&card).unwrap_or_else(|| panic!("no example of {kind}"));
        assert_eq!(errors(&text, catalog()), [], "{text}");
        let last = text.lines().last().unwrap();
        assert_eq!(last.split_whitespace().next(), Some(&**kind), "{text}");
    }
}

/// The examples in the source fit the catalogue: only the kinds that have none are given a made-up one.
#[test]
fn the_written_examples_are_the_ones_shown() {
    let made_up = |k: &&Sym| {
        let card = card_of(catalog(), k).unwrap();
        example(&card).unwrap().contains(" sample")
    };
    let kinds: Vec<&str> = catalog()
        .kinds
        .keys()
        .filter(made_up)
        .map(|k| &**k)
        .collect();
    assert_eq!(kinds, ["arc", "line", "region", "stair_rail", "text"]);
}

/// The parameters that a card names for all that is built are ones the checker knows.
#[test]
fn what_all_that_is_built_has() {
    let card = card_of(catalog(), "chimney").unwrap();
    let line = card
        .lines()
        .find(|l| l.starts_with("As all that is built"))
        .unwrap();
    let names: Vec<&str> = line.split('`').skip(1).step_by(2).collect();
    assert_eq!(names.len(), 11);
    for name in names {
        let text = format!("chimney c {{ {name}: ?? }}\n");
        let found = bare_with("card", &text, catalog()).diags;
        assert!(found.iter().all(|d| d.code != "W-PARAM-UNKNOWN"), "{name}");
    }
    assert!(!card_of(catalog(), "level")
        .unwrap()
        .contains("As all that is built"));
}

// ---- Classes and definitions ----

#[test]
fn the_card_of_a_class() {
    let want = "\
fixture, a class of kinds
  define my_fixture as fixture { … }

Parameters that every kind of the class has
  width: Length
  depth: Length
  height: Length
";
    assert_eq!(card_of(catalog(), "fixture").unwrap(), want);
    let object = card_of(catalog(), "object").unwrap();
    assert!(
        object.ends_with("\nKinds: beam, box, chimney, column, extrude, solid\n"),
        "{object}"
    );
    assert_eq!(card_of(catalog(), "nothing"), None);
}

#[test]
fn the_card_of_a_kind_that_a_file_defines() {
    let text = "\
let least = 40cm
// A shelf in the depth of a wall.
define niche in wall as opening {
  param width: Length(40cm..2m) = 60cm { step: 5cm }
  // How many boards.
  param boards: Int
  param gap: Length = least
  box shelf
  box back
}
";
    let doc = bare_with("card", text, catalog()).doc;
    let want = "\
niche, defined in this file, a kind of the class opening
  niche [name] [in …] [at …] { key: value, … }
  placed `in` a face of: wall
  A shelf in the depth of a wall.

Parameters, `key: Type(range) = default [imperial default]`; one without a default is worked out
  width: Length(40cm..2m) = 60cm { step: 5cm }
  boards: Int  // required; How many boards.
  gap: Length = least

Roles, the keys of `materials`: shelf, back
";
    assert_eq!(card_in(&doc, catalog(), "niche").unwrap(), want);
    assert_eq!(card_in(&doc, catalog(), "wall"), None);
}

// ---- The page ----

/// "A one-page reference … sized for a prompt."
#[test]
fn the_page_is_one_page() {
    let page = card(catalog());
    assert_eq!(page, card(catalog()));
    assert!(page.len() < 9000, "{} bytes", page.len());
    for line in page.lines() {
        assert!(line.chars().count() <= 110, "{line}");
    }
    for kind in catalog().kinds.keys() {
        assert!(page.contains(&format!("\n  {kind} ")), "{kind}");
    }
    let more = card(&with(bench()));
    let line = "\n  bench      [along]  width: Length  seats!: Int  board: Length  depth: Length  top: Height|auto\n             finish: timber|steel\n";
    assert!(more.contains(line), "{more}");
}

/// What the page says of the language is so: its statements, relations, values and functions all check.
#[test]
fn what_the_page_shows_is_the_language() {
    let page = card(catalog());
    let used = "\
level ground at 0
level loft at 2.7m
let x = 3m
let area(w, d) = w * d
param w: Length(1m..9m) = 4m { step: 10cm }
param c: Bool = true
let span = if c then 4m else area(2, 3) * 1m
define niche in wall as opening { box shelf }
defaults wall { thickness: 20cm }
wall shell on ground along rect(8m, 6m) { top: loft + 90cm }
niche in shell.south at bay(1)
group g at (2m, 0) rotated 30deg { box w }
box on g.w facing toward((0, 0))
for i in 0..4 { box on ground at (i * 1m, 0) }
if c { box a on ground } else { box b on ground }
require span <= 6m, \"too wide\"
let paths = [rect(1m, 1m), poly((0, 0), (1m, 0), (0, 1m)), circle(1m), polyline((0, 0), (1m, 0)), ell(4m, 4m, 1m, 1m)]
let bay_path = wing(shell.south, left(1m), 2m, 1m)
let n = min(1, 2) + max(1, 2) + abs(-1) + floor(1.5) + ceil(1.5) + round(1.5) + clamp(1, 0, 2)
let m = sum([1, 2]) + len([1, 2]) + sqrt(4) + sin(30deg) + cos(30deg) + tan(30deg)
let p = mid((0, 0), shell.at(1m, 1m))
window in shell.north at spread(0, 2)
solid s { shape: box(1m, 1m, 1m) + cylinder(1m, 1m) - prism(rect(1m, 1m), 1m) & box(1m, 1m, 1m) }
plan of ground { show: class(door) or kind(wall) or tag(\"x\") }
";
    assert_eq!(errors(used, catalog()), []);
    let (_, functions) = page.split_once("\nFUNCTIONS\n").unwrap();
    let functions = functions.split("\n\n").next().unwrap();
    let name = |w: &str| -> String { w.chars().take_while(|c| c.is_ascii_lowercase()).collect() };
    for word in functions.split_whitespace() {
        let called = word.contains('(') && !word.starts_with("B.");
        let listed = word.chars().all(|c| c.is_ascii_lowercase()) && word.len() > 2;
        let name = name(word);
        if (called || listed) && !["class", "kind", "tag", "with", "nw"].contains(&&*name) {
            assert!(used.contains(&format!("{name}(")), "{name}");
        }
    }
    // Every relation word of the grammar has its line.
    for word in [
        "on", "in", "against", "at", "along", "from", "to", "through", "under", "joins", "within",
        "facing", "rotated", "of",
    ] {
        assert!(page.split_whitespace().any(|w| w == word), "{word}");
    }
}
