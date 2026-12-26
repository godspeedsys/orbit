//! Parameters: the field, the `defaults`, the module and the table (4.8); ranges and choices (3.5); the statements `let`,
//! `param` and `require` (9.2); the settings of the document (8.1).

mod engine_common;
use engine_common::show::show;
use engine_common::toys::cat;
use engine_common::*;

use orbit_core::diag::{codes, Severity};
use orbit_core::doc::{Op, Record, RecordKind};
use orbit_core::eval::{InstState, Model};
use orbit_core::ids::KindRef;
use orbit_core::units::UnitSystem;

fn cell(m: &Model, path: &str, name: &str) -> String {
    let row = &m.presentations[&inst(m, path)].row;
    let v = row.iter().find(|(n, _)| &**n == name);
    v.map_or("not set".into(), |(_, v)| show(v, &|i| m.insts[&i].path.clone()))
}

fn toy(text: &str) -> (Site, std::sync::Arc<Model>) {
    let mut s = Site::with(cat(), text);
    let m = s.model();
    (s, m)
}

fn good(text: &str) -> std::sync::Arc<Model> {
    let (s, m) = toy(text);
    assert_eq!(s.told(&m), "", "{text}");
    m
}

// ---- Defaults (4.8) ----

#[test]
fn the_field_wins_over_every_default() {
    let m = good("defaults probe { length: 2m }\nprobe a { length: 1m }\nprobe b\n");
    assert_eq!(cell(&m, "a", "length"), "1 m");
    assert_eq!(cell(&m, "b", "length"), "2 m");
    assert_eq!(cell(&m, "b", "number"), "not set");
}

/// The nearest enclosing `defaults` wins, and within one body the later one, parameter by parameter.
#[test]
fn defaults_are_scoped_and_the_later_wins() {
    let m = good(
        "defaults probe { length: 1m, number: 1 }\nprobe out\ngroup g {\n  defaults probe { length: 2m }\n  defaults probe { length: 3m, int: 7 }\n  \
         probe inner\n  group h {\n    probe deep\n  }\n  for i in 0..1 {\n    probe turn\n  }\n}\nprobe after\ndefaults probe { angle: 5deg }\n",
    );
    assert_eq!([cell(&m, "out", "length"), cell(&m, "out", "int")], ["1 m", "not set"]);
    for p in ["g.inner", "g.h.deep", "g.turn[0]"] {
        assert_eq!(cell(&m, p, "length"), "3 m", "{p}");
        assert_eq!(cell(&m, p, "int"), "int 7", "{p}");
        assert_eq!(cell(&m, p, "number"), "1", "{p}: the outer one still gives what the inner one does not");
    }
    // A `defaults` holds for its whole body, also above it.
    assert_eq!(cell(&m, "out", "angle"), "5 deg");
    assert_eq!(cell(&m, "after", "length"), "1 m");
}

#[test]
fn a_default_is_evaluated_for_the_block_it_goes_to() {
    let m = good("level ground at 0\ndefaults probe { length: self.by_module / 2 }\nprobe a\nprobe b { by_module: 4m }\n");
    assert_eq!(cell(&m, "a", "length"), "0.45 m");
    assert_eq!(cell(&m, "b", "length"), "2 m");
}

/// The sizes that are left out are those of the document's module, whatever units it prints in.
#[test]
fn module_defaults() {
    let doc = |f: &str| format!("document {{ catalog: 1, {f} }}\nprobe p\n");
    for (fields, size, derived) in [
        ("module: metric", "0.9 m", "1.8 m"),
        ("module: imperial", "0.9144 m", "1.8288 m"),
        ("module: metric, units: imperial", "0.9 m", "1.8 m"),
    ] {
        let m = good(&doc(fields));
        assert_eq!(cell(&m, "p", "by_module"), size, "{fields}");
        assert_eq!(cell(&m, "p", "derived"), derived, "{fields}: the default is an expression of another parameter");
    }
    assert_eq!(cell(&good("probe p\n"), "p", "by_module"), "0.9 m", "a file without a document is metric");
}

/// A default is evaluated hygienically: built-ins, `self`, `host`, `parent` only.
#[test]
fn names_of_the_document_do_not_reach_into_a_schema() {
    let m = good("let by_module = 9m\nprobe p\n");
    assert_eq!(cell(&m, "p", "derived"), "1.8 m");
}

#[test]
fn an_edit_of_a_default_reaches_only_those_that_take_it() {
    let mut s = Site::with(cat(), "defaults probe { length: 2m }\nprobe a { length: 1m }\nprobe b\nprobe c { int: 3 }\n");
    s.model();
    let id = s.doc.records.values().find(|r| r.fields.contains_key("length") && r.name.is_none()).unwrap().id;
    let value = Some(orbit_core::expr::ExprSrc("5m".into()));
    s.edit(vec![orbit_core::doc::Op::SetField { id, field: "length".into(), value }]);
    let m = s.check_scratch();
    let ran = s.ran();
    assert_eq!([cell(&m, "a", "length"), cell(&m, "b", "length"), cell(&m, "c", "length")], ["1 m", "5 m", "5 m"]);
    assert!(ran.iter().all(|q| !q.contains("(a")), "{ran:?}");
    let params: Vec<_> = ran.iter().filter(|q| q.starts_with("Param")).collect();
    assert_eq!(params, ["Param(b.length)", "Param(c.length)"]);
}

// ---- Ranges and choices (3.5) ----

#[test]
fn hard_and_soft_ranges() {
    for (value, code) in [
        ("1m", None),
        ("600mm", None),
        ("2m", None),
        ("59cm", Some(codes::W_RANGE_UNUSUAL)),
        ("50cm", Some(codes::W_RANGE_UNUSUAL)),
        ("6m", Some(codes::W_RANGE_UNUSUAL)),
        ("49cm", Some(codes::E_RANGE)),
        ("6001mm", Some(codes::E_RANGE)),
        // A bound that is met in exact arithmetic is met.
        ("20cm * 3", None),
    ] {
        let (s, m) = toy(&format!("probe p {{ ranged: {value} }}\n"));
        let found: Vec<_> = m.diags.iter().map(|d| d.code).collect();
        assert_eq!(found, Vec::from_iter(code), "{value}: {}", s.told(&m));
        if let Some(d) = m.diags.first() {
            assert_eq!(s.place(d), format!("1:11 {}", d.code), "{value}");
            let says = |x: &str| assert!(d.message.contains(x), "{value}: {}", d.message);
            says("`ranged`");
            says(if d.severity == Severity::Error { "from 0.5" } else { "from 0.6" });
        }
        let blocked = code == Some(codes::E_RANGE);
        assert_eq!(!m.presentations.contains_key(&inst(&m, "p")), blocked, "{value}: what presents it reads it");
    }
}

#[test]
fn choices() {
    for (field, code) in [
        ("chosen: 10cm", None),
        ("chosen: 100mm", None),
        ("chosen: 15cm", Some(codes::E_RANGE)),
        ("advised: 20cm", None),
        ("advised: 15cm", Some(codes::W_RANGE_UNUSUAL)),
    ] {
        let (s, m) = toy(&format!("probe p {{ {field} }}\n"));
        assert_eq!(m.diags.iter().map(|d| d.code).collect::<Vec<_>>(), Vec::from_iter(code), "{field} {}", s.told(&m));
    }
}

#[test]
fn a_required_parameter_that_is_missing() {
    let mut s = Site::new("box a\nlevel l\n");
    let m = s.model();
    let told: Vec<_> = m.diags.iter().map(|d| (d.code, d.message.as_str())).collect();
    assert_eq!(
        told,
        [
            (codes::E_TYPE, "this `box` needs `size`: it has no default"),
            (codes::E_TYPE, "this `level` needs `at`: it has no default"),
        ]
    );
    assert_eq!(info(&m, "a").state, InstState::Blocked);
}

// ---- let, param, require (9.2) ----

#[test]
fn params_of_the_file() {
    let m = good(
        "param width: Length(1m..5m) = 2m { soft: (1.5m, 3m) }\nparam count: Int = 3\nparam style: plain | rich = rich\n\
         let twice = 2 * width\nprobe p { length: twice, int: count, bool: style == rich }\n",
    );
    assert_eq!([cell(&m, "p", "length"), cell(&m, "p", "int"), cell(&m, "p", "bool")], ["4 m", "int 3", "true"]);
    for (value, code) in [("4m", codes::W_RANGE_UNUSUAL), ("6m", codes::E_RANGE), ("50cm", codes::E_RANGE)] {
        let (s, m) = toy(&format!("param width: Length(1m..5m) = {value} {{ soft: (1.5m, 3m) }}\nprobe p {{ length: width }}\n"));
        assert_eq!(m.diags.iter().map(|d| d.code).collect::<Vec<_>>(), [code], "{value} {}", s.told(&m));
    }
    for (value, any, code) in [("10cm", "", None), ("15cm", "", Some(codes::E_RANGE)), ("15cm", ", any: true", Some(codes::W_RANGE_UNUSUAL))] {
        let (s, m) = toy(&format!("param t: Length = {value} {{ choices: [10cm, 20cm]{any} }}\n"));
        assert_eq!(m.diags.iter().map(|d| d.code).collect::<Vec<_>>(), Vec::from_iter(code), "{value}{any} {}", s.told(&m));
    }
}

#[test]
fn lets_are_values_of_their_place() {
    let m = good(
        "let a = 1m\ngroup g {\n  let a = 2m\n  probe p { length: a }\n}\nfor i in 0..3 {\n  let k = i * a\n  probe q { length: k }\n}\nprobe r { length: a }\n",
    );
    assert_eq!([cell(&m, "g.p", "length"), cell(&m, "r", "length")], ["2 m", "1 m"]);
    assert_eq!(["q[0]", "q[1]", "q[2]"].map(|p| cell(&m, p, "length")), ["0 m", "1 m", "2 m"]);
}

/// "Produces `E-REQUIRE` with the message and the values of the names in the expression" (3.5), in the document's units.
#[test]
fn a_requirement_that_is_not_met() {
    let text = |doc: &str| {
        format!("{doc}let w = 3m\nbox b {{ size: (w, 1m, 1m) }}\nrequire w < 2m, \"too wide: \" + text(w)\nrequire b.size.y < b.size.x, \"fine\"\nrequire b.top > 0m + b.base + 2m, \"too low\"\n")
    };
    let mut s = Site::new(&text(""));
    let m = s.model();
    let told: Vec<_> = m.diags.iter().map(|d| (d.code, d.message.as_str())).collect();
    assert_eq!(told, [(codes::E_REQUIRE, "too wide: 3000"), (codes::E_REQUIRE, "too low")], "{}", s.told(&m));
    let notes = |i: usize| m.diags[i].notes.iter().map(|(_, n)| n.clone()).collect::<Vec<_>>();
    assert_eq!(notes(0), ["`w` is 3000"]);
    assert_eq!(notes(1).len(), 2, "{:?}", notes(1));
    assert!(notes(1)[0].starts_with("`b.top` is"), "{:?}", notes(1));
    let mut s = Site::new(&text("document { units: imperial, module: metric, catalog: 1 }\n"));
    let m = s.model();
    assert!(m.diags[0].message.starts_with("too wide: 9'-10"), "{}", m.diags[0].message);
    assert_eq!(info(&m, "b").state, InstState::Evaluated, "a requirement stops nothing");
}

#[test]
fn a_requirement_whose_condition_cannot_be_evaluated() {
    let mut s = Site::new("box b { size: (1m, 2, 1m) }\nrequire b.size.x > 0m, \"never said\"\n");
    let m = s.model();
    assert_eq!(m.diags.len(), 1, "{}", s.told(&m));
    assert_eq!(m.diags[0].code, codes::E_UNIT_MISSING);
}

// ---- The document block (8.1) ----

#[test]
fn a_second_document_is_ignored() {
    let mut s = Site::with(cat(), "document { module: imperial, catalog: 1 }\ndocument { module: metric, catalog: 1 }\nprobe p\n");
    let m = s.model();
    assert_eq!(m.diags.iter().map(|d| s.place(d)).collect::<Vec<_>>(), ["2:1 W-DOCUMENT-DUP"]);
    assert_eq!(cell(&m, "p", "by_module"), "0.9144 m");
    let ops = m.diags[0].fixes[0].ops.clone();
    s.edit(ops);
    assert!(s.check_scratch().diags.is_empty());
}

#[test]
fn a_document_that_does_not_pin_what_its_sizes_come_from() {
    let mut s = Site::new("document { units: imperial }\nbox b { size: (1ft, 2ft, 3in) }\n");
    let m = s.model();
    let mut found: Vec<_> = m.diags.iter().map(|d| (d.code, d.fixes[0].title.as_str())).collect();
    found.sort();
    assert_eq!(
        found,
        [(codes::W_CATALOG_UNPINNED, "write `catalog: 1`"), (codes::W_MODULE_UNPINNED, "write `module: imperial`")]
    );
    // Every length in it is in feet and inches; one that is metric decides for metric.
    let mut s = Site::new("document { catalog: 1 }\nbox b { size: (1ft, 2ft, 3cm) }\n");
    let m = s.model();
    assert_eq!(m.diags[0].fixes[0].title, "write `module: metric`");
    let ops = m.diags[0].fixes[0].ops.clone();
    s.edit(ops);
    assert!(s.check_scratch().diags.is_empty());
}

/// "Without `catalog` the current catalogue applies and `W-CATALOG-UNPINNED` offers the fix that writes it. Without `module`
/// … `W-MODULE-UNPINNED`" (4.8): a file without the block has neither.
#[test]
fn a_document_without_the_block() {
    for (text, module) in [
        ("box b { size: (1ft, 2ft, 3in) }\n", "imperial"),
        ("box b { size: (1ft, 2ft, 3cm) }\n", "metric"),
        // No length at all: the metric set applies.
        ("group g {}\n", "metric"),
    ] {
        // Whichever fix is taken, and both, make one block with both values.
        for taken in [vec![0], vec![1], vec![0, 1]] {
            let mut s = Site::unpinned(text);
            let m = s.model();
            let told: Vec<_> = m.diags.iter().map(|d| s.place(d)).collect();
            assert_eq!(told, ["1:1 W-CATALOG-UNPINNED", "1:1 W-MODULE-UNPINNED"], "{text}");
            let ops = taken.iter().flat_map(|i| m.diags[*i].fixes[0].ops.clone()).collect();
            let change = s.change(ops);
            s.engine.apply(&change);
            let m = s.check_scratch();
            assert!(m.diags.is_empty(), "{text}\n{}", s.told(&m));
            s.doc.apply(&change);
            let is_document = |r: &&Record| r.kind == RecordKind::Block(KindRef::Builtin("document".into()));
            let blocks: Vec<_> = s.doc.records.values().filter(is_document).collect();
            assert_eq!(blocks.len(), 1, "{text}");
            let text_of = |key: &str| blocks[0].fields[key].value.as_ref().map(|v| v.0.to_string());
            assert_eq!((text_of("catalog"), text_of("module")), (Some("1".into()), Some(module.into())), "{text}");
        }
    }
}

/// A fix that was taken and undone leaves its record behind, and an id is never used again (10.2): the offer is still good.
#[test]
fn the_offer_to_pin_can_be_taken_again() {
    let mut s = Site::unpinned("box b { size: (1m, 1m, 1m) }\n");
    for _ in 0..3 {
        let m = s.model();
        let Op::Insert { id, .. } = m.diags[0].fixes[0].ops[0].clone() else { panic!("{:?}", m.diags) };
        s.edit(m.diags[0].fixes[0].ops.clone());
        assert!(s.check_scratch().diags.is_empty());
        s.edit(vec![Op::Delete { id }]);
        assert_eq!(s.check_scratch().diags.len(), 2);
    }
}

/// A file with nothing in it takes nothing from a catalogue.
#[test]
fn an_empty_document_is_not_told_to_pin() {
    for text in ["", "\n\n", "// nothing yet\n"] {
        let mut s = Site::unpinned(text);
        let m = s.model();
        assert!(m.diags.is_empty(), "{}", s.told(&m));
    }
}

#[test]
fn the_unit_policy_of_the_document() {
    // Read through a `require`, whose message is printed by it.
    let print = |doc: &str, e: &str| {
        let mut s = Site::new(&format!("document {{ module: metric, catalog: 1, {doc} }}\nrequire false, \"\" + text({e})\n"));
        let m = s.model();
        assert_eq!(m.diags.len(), 1, "{}", s.told(&m));
        m.diags[0].message.clone()
    };
    assert_eq!(print("units: metric", "1234.4mm"), "1234");
    assert_eq!(print("units: metric, round: 5mm", "1234.4mm"), "1235");
    assert_eq!(print("units: metric, length_unit: m", "1234mm"), "1.234");
    assert_eq!(print("units: imperial", "6ft 1/16in"), "6'-0 1/16\"");
    assert_eq!(print("units: imperial, round: 1/2in", "6ft 1/8in"), "6'-0\"");
    assert_eq!(print("units: metric, slope: degrees", "slope(45deg)"), "45.0°");
    assert_eq!(print("units: metric, slope: percent", "slope(45deg)"), "100%");
    assert!(print("units: metric, dual: true", "1ft").contains("305"));
    assert_eq!(UnitSystem::Metric, UnitSystem::Metric);
}

// ---- What the scene takes from parameters ----

#[test]
fn tags_and_hidden_blocks() {
    let m = good("box a { size: (1m, 1m, 1m), tags: [\"x\", \"egress\"], hidden: true }\nbox b at (3m, 0m) { size: (1m, 1m, 1m) }\n");
    let a = inst(&m, "a");
    assert_eq!(m.style.tags[&a].iter().map(|t| &**t).collect::<Vec<_>>(), ["x", "egress"]);
    assert!(m.style.hidden.contains(&a));
    let shown: Vec<_> = m.scene().items.iter().map(|i| i.name.clone()).collect();
    assert_eq!(shown, ["b"]);
    // Only a tag that a rule names is a fact of the instance (12.1).
    let facts: Vec<_> = info(&m, "a").facts.facts.iter().map(|(k, v)| format!("{k}={v}")).collect();
    assert_eq!(facts, ["tag=egress"]);
    assert_eq!(&*info(&m, "a").facts.rules, "irc");
    let m = good("box a { size: (1m, 1m, 1m), rules: none }\n");
    assert_eq!(&*info(&m, "a").facts.rules, "none");
}
