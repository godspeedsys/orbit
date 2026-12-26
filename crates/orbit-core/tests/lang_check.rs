//! The static checks of whole documents: the table of 9.5, kinds, relations, fields given twice, and recursion.

mod lang_common;

use lang_common::catalog::catalog;
use lang_common::doc::*;
use orbit_core::diag::{codes, Severity};
use orbit_core::doc::RecordKind;
use orbit_core::ids::KindRef;
use orbit_core::lang::expr::text::spell_id;
use orbit_core::lang::{check, Checker};

const SHELL: &str = "level loft at 2.7m\nwall shell on loft along rect(8m, 6m)\n";

// ---- The worked examples of 9.5, one test for each row ----

#[test]
fn row_width_without_a_unit() {
    let (b, d) = only(&format!("{SHELL}window in shell.south {{ width: 3.5 }}\n"));
    assert_eq!(place(&b.map, &d), "3:32 E-UNIT-MISSING");
    assert_eq!(d.fixes[0].title, "write `3.5m`");
}

#[test]
fn row_equals_sign_in_a_body() {
    let text = format!("{SHELL}window in shell.south {{ width = 3m }}\n");
    assert_eq!(fault(&text).0, codes::E_PARSE_FIELD);
    assert_eq!(
        fixed(&text),
        format!("{SHELL}window in shell.south {{ width: 3m }}\n")
    );
}

#[test]
fn row_bare_name_of_an_own_parameter() {
    let text = format!("{SHELL}window in shell.south {{ height: width * 2 }}\n");
    assert_eq!(fault(&text), (codes::E_NAME_SELF, "width".into()));
    assert_eq!(fixed(&text), text.replace("width", "self.width"));
}

#[test]
fn row_window_on_a_wall() {
    let text = format!("{SHELL}window on shell.south\n");
    let (b, d) = only(&text);
    assert_eq!(place(&b.map, &d), "3:8 E-RELATION");
    assert!(d.message.contains("`in` a face"), "{}", d.message);
    assert_eq!(fixed(&text), format!("{SHELL}window in shell.south\n"));
}

#[test]
fn row_height_of_an_elevation() {
    let text = "level loft at 2.7m\nwall w from (0, 0) to (1m, 0) { height: loft }\n";
    assert_eq!(fault(text), (codes::E_TYPE_ELEV, "loft".into()));
    assert_eq!(fixed(text), text.replace("height", "top"));
}

#[test]
fn row_quoted_word() {
    let text = format!("{SHELL}roof r on shell {{ shape: \"gable\" }}\n");
    assert_eq!(fault(&text), (codes::E_ENUM_QUOTED, "\"gable\"".into()));
    assert_eq!(fixed(&text), text.replace('"', ""));
}

#[test]
fn row_front_of_a_rectangle() {
    let (_, d) = only(&format!("{SHELL}window in shell.front\n"));
    assert_eq!(d.code, codes::E_ANCHOR);
    assert!(d.message.contains("`south`, `east`, `north`, `west`"));
}

#[test]
fn row_misspelt_kind() {
    let text =
        format!("{SHELL}rof top on shell {{ shape: gable, pitch: 9:12 }}\nlet x = top.ridge\n");
    let (b, d) = only(&text);
    assert_eq!(d.code, codes::E_KIND_UNKNOWN);
    assert_eq!(place(&b.map, &d), "3:1 E-KIND-UNKNOWN");
    assert_eq!(fixed(&text), text.replace("rof ", "roof "));
}

#[test]
fn row_hash_comment() {
    let text = "# a comment\nlevel g at 0\n";
    let (_, d) = only(text);
    assert_eq!(d.code, codes::E_COMMENT);
}

#[test]
fn row_quotient_for_a_pitch() {
    let text = format!("{SHELL}roof r on shell {{ pitch: 9/12 }}\n");
    assert_eq!(fault(&text), (codes::E_TYPE, "9/12".into()));
    assert_eq!(fixed(&text), text.replace('/', ":"));
}

#[test]
fn row_height_given_twice() {
    let text = format!("{SHELL}window in shell.south at (2m, 1.5m) {{ sill: 90cm }}\n");
    assert_eq!(fault(&text).0, codes::E_PARAM_BOTH);
    assert_eq!(fixed(&text), text.replace("(2m, 1.5m)", "2m"));
}

#[test]
fn row_loop_over_a_length() {
    let text = "let run = 9m\nfor i in 0..floor(run / 1.2) {}\n";
    assert_eq!(fault(text), (codes::E_TYPE, "run / 1.2".into()));
    assert_eq!(fixed(text), text.replace("1.2", "1.2m"));
}

#[test]
fn row_facing_an_angle() {
    let text = "group wing_ at (8m, 2m) facing 30deg {}\n";
    assert_eq!(fault(text), (codes::E_TYPE, "30deg".into()));
    assert_eq!(fixed(text), text.replace("facing", "rotated"));
}

#[test]
fn row_through_none() {
    let text = "chimney c through none\n";
    assert_eq!(fault(text), (codes::E_TYPE, "none".into()));
    assert_eq!(fixed(text), "chimney c { automatic: under }\n");
}

#[test]
fn row_statement_in_the_body_of_a_wall() {
    let text = "level g at 0\nwall shell on g along rect(8m, 6m) {\n  height: 3m\n  window w1 in shell.south\n}\n";
    let (b, d) = only(text);
    assert_eq!(place(&b.map, &d), "4:3 E-NEST");
    assert_eq!(
        fixed(text),
        "level g at 0\nwall shell on g along rect(8m, 6m) { height: 3m }\nwindow w1 in shell.south\n"
    );
}

#[test]
fn the_nesting_fix_takes_its_word_from_the_catalogue() {
    // A definition hosted by a wall goes `in`, a free one `on`.
    let text = "define hung in wall {}\nwall w from (0, 0) to (1m, 0) {\n  hung a {}\n}\n";
    assert_eq!(
        fixed(text),
        "define hung in wall {}\nwall w from (0, 0) to (1m, 0)\nhung a in w\n"
    );
    let text = "define free {}\nwall w from (0, 0) to (1m, 0) {\n  free a {}\n}\n";
    assert_eq!(
        fixed(text),
        "define free {}\nwall w from (0, 0) to (1m, 0)\nfree a on w\n"
    );
}

#[test]
fn row_door_in_a_wall_of_three_segments() {
    let text =
        "wall partition along polyline((0, 0), (3m, 0), (3m, 3m), (0, 3m))\ndoor in partition\n";
    let (_, d) = only(text);
    assert_eq!(d.code, codes::E_ANCHOR);
    assert!(d.message.contains("`e0`, `e1`, `e2`"));
}

#[test]
fn row_names_in_a_definition() {
    let text = "define d in wall as window {\n  param frame: Length = 1m\n  box frame {}\n}\n";
    assert_eq!(fault(text).0, codes::E_NAME_DUP);
    let text = "define d in wall as window {\n  box width {}\n}\n";
    assert_eq!(fault(text).0, codes::E_NAME_CLASS);
}

// ---- Kinds ----

#[test]
fn a_kind_that_is_like_none() {
    let (_, d) = only("spaceship a\n");
    assert_eq!(d.code, codes::E_KIND_UNKNOWN);
    assert!(d.fixes.is_empty());
}

#[test]
fn a_misspelt_kind_with_children_keeps_them() {
    let text = "gruop g {\n  box b {}\n}\nlet x = 1m\n";
    let b = read(text);
    let d = b
        .diags
        .iter()
        .find(|d| d.code == codes::E_KIND_UNKNOWN)
        .unwrap();
    let doc = apply(&b.doc, &d.fixes[0]);
    let group = named(&doc, "g");
    let live: Vec<_> = doc.records.values().filter(|r| !r.deleted).collect();
    assert_eq!(
        live.iter().filter(|r| r.parent == Some(group.id)).count(),
        1
    );
}

#[test]
fn a_misspelt_definition_is_found_too() {
    assert_eq!(
        fixed("define casement in wall {}\ncasment c\n"),
        "define casement in wall {}\ncasement c\n"
    );
    let (_, d) = only("defaults wal { thickness: 1m }\n");
    assert_eq!(d.code, codes::E_KIND_UNKNOWN);
}

#[test]
fn a_definition_that_is_deleted() {
    let mut doc = good("define d {}\nd one\n").doc;
    let id = named(&doc, "d").id;
    delete(&mut doc, id);
    let found = check(&doc, catalog());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].code, codes::E_REF_DANGLING);
    assert!(check(&apply(&doc, &found[0].fixes[0]), catalog()).is_empty());
}

#[test]
fn the_host_and_the_class_of_a_definition() {
    assert_eq!(fixed("define d as windw {}\n"), "define d as window {}\n");
    let mut doc = good("define d in wall {}\n").doc;
    let id = named(&doc, "d").id;
    set_field(&mut doc, id, "host", "sea");
    assert_eq!(check(&doc, catalog())[0].code, codes::E_NAME_UNKNOWN);
}

// ---- Parameters and relations ----

#[test]
fn a_parameter_the_kind_does_not_have() {
    let (b, d) = only("chimney c { widht: 3m }\n");
    assert_eq!(d.code, codes::W_PARAM_UNKNOWN);
    assert_eq!(d.severity, Severity::Warning);
    // It is kept as it is written.
    assert_eq!(stored(named(&b.doc, "c"), "widht"), "3m");
    assert_eq!(
        fixed("chimney c { widht: 3m }\n"),
        "chimney c { width: 3m }\n"
    );
}

#[test]
fn a_parameter_of_a_definition_is_named_by_its_id() {
    let head = "define d {\n  param hand: left | right = left\n}\n\n";
    let b = good(&format!("{head}d one {{ hand: right }}\n"));
    let key = spell_id(named(&b.doc, "hand").id);
    assert_eq!(stored(named(&b.doc, "one"), &key), "right");
    assert_eq!(
        fixed(&format!("{head}d one {{ hnad: right }}\n")),
        format!("{head}d one {{ hand: right }}\n")
    );
    let (_, d) = only(&format!("{head}d one {{ hand: up }}\n"));
    assert_eq!(d.code, codes::E_NAME_UNKNOWN);
}

#[test]
fn a_parameter_that_was_deleted_is_kept_and_reported() {
    let mut doc =
        good("define d {\n  param hand: left | right = left\n}\nd one { hand: right }\n").doc;
    let id = named(&doc, "hand").id;
    delete(&mut doc, id);
    let found = check(&doc, catalog());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code, codes::W_PARAM_UNKNOWN);
    assert!(found[0].message.contains("`hand`"));
}

#[test]
fn relations_a_kind_does_not_take() {
    let text = "level g at 0\nbox b in g\n";
    assert_eq!(fault(text).0, codes::E_RELATION);
    assert_eq!(fixed(text), "level g at 0\nbox b on g\n");
    let (_, d) = only(&format!("{SHELL}window in shell.south facing north\n"));
    assert_eq!(d.code, codes::E_RELATION);
    assert!(d.fixes.is_empty());
}

#[test]
fn two_fields_for_one_quantity() {
    for (text, a, b) in [
        (
            "wall w from (0, 0) to (1m, 0) { height: 3m, top: 4m }\n",
            "height",
            "top",
        ),
        ("window w { height: 1m, head: 2m }\n", "height", "head"),
        ("box b facing north rotated 30deg\n", "facing", "rotated"),
    ] {
        let (_, d) = only(text);
        assert_eq!(d.code, codes::E_PARAM_BOTH, "{text}");
        let titles: Vec<&str> = d.fixes.iter().map(|f| f.title.as_str()).collect();
        assert_eq!(titles, [format!("remove `{a}`"), format!("remove `{b}`")]);
        fixed(text);
    }
    good("window w { sill: 1m, head: 2m }\nwindow v at 2m { sill: 1m }\n");
    good("box b { size: (1m, 1m), height: 2m }\n");
}

#[test]
fn a_field_that_cannot_be_read() {
    let mut doc = good("chimney c { width: 3m }\n").doc;
    let id = named(&doc, "c").id;
    set_field(&mut doc, id, "width", "3m +");
    let found = check(&doc, catalog());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].code, codes::E_EXPR_STORED);
    // In a file the parser has said it already.
    let b = read("chimney c { width: 3m + }\nlet x = 1m\n");
    assert_eq!(b.diags.len(), 1, "{}", told(&b));
    assert_ne!(b.diags[0].code, codes::E_EXPR_STORED);
    // What the printer wrote for such a field says so again.
    let (_, d) = only("chimney c { width: invalid(\"3m +\") }\n");
    assert_eq!(d.code, codes::E_EXPR_STORED);
    let (_, d) = only("param p: invalid(\"List<\") = 3m\n");
    assert_eq!(d.code, codes::E_EXPR_STORED);
}

#[test]
fn the_fields_of_an_unknown_kind_are_not_judged() {
    let (_, d) = only(
        "spaceship a on nothing_ { shape: odd, size: 3, name_: { a: b } }\n"
            .replace(" on nothing_", "")
            .as_str(),
    );
    assert_eq!(d.code, codes::E_KIND_UNKNOWN);
}

// ---- Recursion (3.3) ----

#[test]
fn definitions_that_contain_themselves() {
    let (_, d) = only("define a {\n  a x\n}\n");
    assert_eq!(d.code, codes::E_DEFINE_RECURSIVE);
    assert!(d.message.ends_with("`a` → `a`"), "{}", d.message);
    let text = "define a {\n  for i in 0..2 {\n    b x\n  }\n}\ndefine b {\n  c x\n}\ndefine c {\n  a x\n}\n";
    let (b, d) = only(text);
    assert_eq!(place(&b.map, &d), "1:1 E-DEFINE-RECURSIVE");
    assert!(
        d.message.ends_with("`a` → `b` → `c` → `a`"),
        "{}",
        d.message
    );
    good("define a {}\ndefine b {\n  a x\n  a y\n}\ndefine c {\n  a x\n  b y\n}\n");
}

#[test]
fn functions_that_call_themselves() {
    let (_, d) = only("let f(a) = f(a) + 1\n");
    assert_eq!(d.code, codes::E_CYCLE);
    let (_, d) = only("let f(a) = g(a)\nlet g(a) = f(a)\nlet x = f(1)\n");
    assert_eq!(d.code, codes::E_CYCLE);
    assert!(d.message.ends_with("`f` → `g` → `f`"), "{}", d.message);
}

// ---- The definitions of 9.4 ----

pub const CASEMENT: &str = r#"define casement in wall as window {
  param width:  Length(40cm..2.4m) = 90cm { step: 5cm }
  param height: Length(40cm..2.4m) = 1.2m
  param hand:   left | right = left { handed: true }
  param stile:  Length = 6cm { soft: (4cm, 10cm) }
  let depth   = min(host.thickness, 12cm)
  let hinge_x = if hand == left then 0 else width
  require width <= 2 * height, "a casement wider than twice its height will sag"

  void { profile: rect(width, height) }

  solid frame {
    shape: box(width, depth, height) - box(width - 2 * stile, depth, height - 2 * stile, at: (stile, 0, stile))
    material: timber
  }
  box pane { size: (width - 2 * stile, 6mm, height - 2 * stile), at: (stile, depth / 2 - 3mm, stile), material: glass }

  symbol {
    line from (0, 0) to (width, 0) { pen: cut }
    line from (0, depth) to (width, depth) { pen: cut }
    line from (0, depth / 2) to (width, depth / 2) { pen: fine }
    if view.detail != coarse {
      arc at (hinge_x, 0) { radius: width, start: if hand == left then -30deg else 180deg, sweep: 30deg, pen: fine }
    }
  }
  data   { type: "casement " + text(width), hand: hand }
}
"#;

const SLIDING: &str = r#"define sliding_door in wall as door {
  param width: Length = 1.8m
  param height: Length = 2.1m
  let depth = min(host.thickness, 10cm)
  motion: none
  solid frame { shape: box(width, depth, height) - box(width - 10cm, depth, height - 5cm, at: (5cm, 0, 0)), material: timber }
  box leaf  { size: (width / 2, 4cm, height - 5cm), at: (5cm, depth / 2, 0), material: glass }
  box fixed { size: (width / 2 - 10cm, 4cm, height - 5cm), at: (width / 2 + 5cm, depth / 2 - 4cm, 0), material: glass }
  symbol { line from (5cm, depth / 2 + 2cm) to (width / 2 + 5cm, depth / 2 + 2cm) { pen: outline } }
}
"#;

const PIER: &str = r#"define pier as object {
  param width:  Length = 60cm
  param depth:  Length = 60cm
  param height: Length | auto = auto
  let cap_t = 12cm
  box shaft { size: (width, depth), height: height - cap_t, material: stone }
  box capstone on shaft at (-5cm, -5cm) { size: (width + 10cm, depth + 10cm, cap_t), material: concrete }
}
"#;

const COOKER: &str = r#"define cooker as fixture {
  param width: Length = 90cm
  box body { size: (width, 60cm, 90cm), material: steel }
  anchor flue { at: (width / 2, 30cm, 90cm) }
  clearance apron { shape: box(width, 1m, 2m, at: (0, 60cm, 0)) }
  symbol { region { outline: rect(width, 60cm), pen: outline } }
}
"#;

#[test]
fn the_definitions_of_9_4_have_no_mistake() {
    let head = "level ground at 0\nwall shell on ground along rect(8m, 6m)\nwall kitchen on ground along rect(4m, 4m)\n";
    for (define, uses) in [
        (CASEMENT, "casement w1 in shell.east at center { sill: 90cm, hand: right }\nlet x = w1.depth\nlet y = w1.pane.top\n"),
        (CASEMENT, "casement w2 in shell.east { materials: { frame: stone } }\n"),
        (SLIDING, "sliding_door in shell.south at left(1m) { width: 2m }\n"),
        (PIER, "pier p1 on ground against shell.south at start(3m)\n"),
        (COOKER, "cooker stove on ground against kitchen.north.inside at start(1.2m)\nlet x = stove.flue + (0, 0, 1m)\n"),
    ] {
        good(&format!("{head}{define}{uses}"));
    }
}

// ---- A checker for many records ----

#[test]
fn one_record_at_a_time_finds_what_the_whole_check_does() {
    let b = read("chimney c { width: 3 }\nbox b in c\nlet x = y\n");
    let checker = Checker::new(&b.doc, catalog());
    let mut found = Vec::new();
    for id in &b.ids {
        found.extend(checker.check_record(*id));
    }
    assert_eq!(found, check(&b.doc, catalog()));
    assert_eq!(found.len(), 3);
}

#[test]
fn diagnostics_come_in_the_order_of_the_text() {
    assert_eq!(
        codes("let x = y\nchimney c { width: 3, height = 2m }\nbox b in c\nlet x = 1\n"),
        [
            "1:9 E-NAME-UNKNOWN",
            "2:20 E-UNIT-MISSING",
            "2:23 E-PARSE-FIELD",
            "3:7 E-RELATION",
            "4:1 E-NAME-DUP"
        ]
    );
}

#[test]
fn a_builtin_kind_named_by_a_definition() {
    let b = read("define wall {}\nwall w\n");
    let RecordKind::Block(KindRef::Defined(id)) = named(&b.doc, "w").kind else {
        panic!()
    };
    assert_eq!(id, named(&b.doc, "wall").id);
    assert_eq!(b.diags.len(), 1);
    assert_eq!(b.diags[0].code, codes::W_SHADOW_BUILTIN);
}
