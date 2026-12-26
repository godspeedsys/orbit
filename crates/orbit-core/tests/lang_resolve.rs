//! Name resolution: every rule of 3.1 with what it admits and what it reports.

mod lang_common;

use lang_common::catalog::catalog;
use lang_common::doc::*;
use orbit_core::diag::{codes, Diag};
use orbit_core::doc::{Document, Op, RecordKind};
use orbit_core::expr::{Callee, Expr, Node, RefRoot, Step};
use orbit_core::ids::{ChangeId, Loc, RecordId};
use orbit_core::lang::expr::text::spell_id;
use orbit_core::lang::{check, parse_expr, resolve};
use orbit_core::types::Type;
use orbit_core::value::Value;

fn id(doc: &Document, name: &str) -> String {
    spell_id(named(doc, name).id)
}

/// The stored text of a field with `{name}` for the id of the record of that name.
fn meant(doc: &Document, text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, tail)) = rest.split_once('{') {
        let (name, after) = tail.split_once('}').unwrap();
        out += before;
        out += &id(doc, name);
        rest = after;
    }
    out + rest
}

/// Reads a source and says what the `value` of the `let` called `x` became.
#[track_caller]
fn x_is(text: &str, want: &str) {
    let b = read(text);
    let got = stored(named(&b.doc, "x"), "value");
    assert_eq!(got, meant(&b.doc, want), "{text}\n{}", told(&b));
}

fn loc(record: RecordId, field: &str) -> Loc {
    Loc {
        record,
        field: Some(field.into()),
        tokens: None,
    }
}

/// Resolves an expression as the engine does: in the place of a stored field.
fn at(doc: &Document, record: &str, text: &str, want: Option<&Type>) -> (Expr, Vec<Diag>) {
    let (e, problems) = parse_expr(text);
    assert!(problems.is_empty());
    resolve(
        &e,
        doc,
        &loc(named(doc, record).id, "value"),
        want,
        catalog(),
    )
}

// ---- Rule 1: bare identifiers are lexical ----

#[test]
fn rule_1_file_scope_holds_lets_params_blocks_groups_and_definitions() {
    let b = good(
        "param p: Length = 1m\nlet a = 2m\nlevel g at 0\nwall w on g from (0, 0) to (a, p)\n\
         group h {}\ndefine d { param q: Length = p }\nd one at h.sw + (a, p)\n",
    );
    let wall = named(&b.doc, "w");
    assert_eq!(stored(wall, "on"), meant(&b.doc, "{g}"));
    assert_eq!(stored(wall, "to"), meant(&b.doc, "({a}, {p})"));
    assert_eq!(
        stored(named(&b.doc, "one"), "at"),
        meant(&b.doc, "{h}.sw + ({a}, {p})")
    );
    assert_eq!(stored(named(&b.doc, "q"), "default"), meant(&b.doc, "{p}"));
    let RecordKind::Block(orbit_core::ids::KindRef::Defined(kind)) = &named(&b.doc, "one").kind
    else {
        panic!()
    };
    assert_eq!(*kind, named(&b.doc, "d").id);
}

#[test]
fn rule_1_declarations_are_visible_whatever_their_order() {
    x_is("let x = later\nlet later = 3m\n", "{later}");
}

#[test]
fn rule_1_inner_scope_comes_first() {
    let b = read("let a = 1m\ngroup g {\n  let a = 2m\n  let x = a\n}\nlet y = a\n");
    let (x, y) = (named(&b.doc, "x"), named(&b.doc, "y"));
    let inner = b
        .doc
        .records
        .values()
        .find(|r| r.name.as_deref() == Some("a") && r.parent.is_some());
    let outer = b
        .doc
        .records
        .values()
        .find(|r| r.name.as_deref() == Some("a") && r.parent.is_none());
    assert_eq!(stored(x, "value"), spell_id(inner.unwrap().id));
    assert_eq!(stored(y, "value"), spell_id(outer.unwrap().id));
    assert!(b.diags.is_empty());
}

#[test]
fn rule_1_the_fields_of_a_group_are_read_outside_it() {
    let b = read("let a = 1m\ngroup g at (a, 0) {\n  let a = 2m\n}\n");
    let outer = b
        .doc
        .records
        .values()
        .find(|r| r.name.as_deref() == Some("a") && r.parent.is_none());
    let want = format!("({}, 0)", spell_id(outer.unwrap().id));
    assert_eq!(stored(named(&b.doc, "g"), "at"), want);
}

#[test]
fn rule_1_a_scope_is_closed_to_what_stands_outside() {
    for text in [
        "group g {\n  let a = 1m\n}\nlet x = a\n",
        "define d {\n  let a = 1m\n}\nlet x = a\n",
        "for i in 0..3 {\n  let a = 1m\n}\nlet x = a\n",
        "if true {\n  let a = 1m\n}\nlet x = a\n",
        "if true {\n  let a = 1m\n} else {\n  let x = a\n}\n",
    ] {
        assert_eq!(fault(text), (codes::E_NAME_UNKNOWN, "a".into()), "{text}");
    }
}

#[test]
fn rule_1_a_block_in_a_loop_or_an_arm_belongs_to_the_body() {
    x_is(
        "for i in 0..3 {\n  box p {}\n}\nlet x = len(p)\n",
        "len({p})",
    );
    x_is("if true {\n  box p {}\n}\nlet x = p.top\n", "{p}.top");
    x_is(
        "if true {} else {\n  if true {\n    box p {}\n  }\n}\nlet x = p.top\n",
        "{p}.top",
    );
}

#[test]
fn rule_1_sibling_loops_and_arms_have_their_own_names() {
    good(
        "for i in 0..3 {\n  let h = i * 1m\n  box a at (h, 0)\n}\n\
         for i in [1m, 2m] {\n  let h = i\n  box b at (h, 0)\n}\n\
         if true {\n  let k = 1m\n} else {\n  let k = 2m\n}\n",
    );
}

#[test]
fn rule_1_a_loop_variable_names_the_loop() {
    let b = good("for i in 0..3 {\n  box a at (i * 1m, 0)\n}\n");
    let loops = of_kind(&b.doc, &RecordKind::For);
    let want = format!("({} * 1m, 0)", spell_id(loops[0].id));
    assert_eq!(stored(named(&b.doc, "a"), "at"), want);
}

#[test]
fn rule_1_inside_its_iteration_a_block_is_one() {
    good("for i in 0..3 {\n  box p {}\n  box q on p\n}\n");
}

#[test]
fn rule_1_outside_its_loop_a_block_is_a_list() {
    good("for i in 0..3 {\n  box p {}\n}\nbox q on p[1]\nlet n = len(p)\nlet t = p[n - 1].top\n");
    let text = "for i in 0..3 {\n  box p {}\n}\nlet t = p.top\n";
    let (_, d) = only(text);
    assert_eq!(d.code, codes::E_REF_INDEX);
    assert!(d.message.contains("`i`"), "{}", d.message);
    // A block where one is wanted, too.
    let text = "for i in 0..3 {\n  box p {}\n}\nbox q on p\n";
    assert_eq!(fault(text), (codes::E_REF_INDEX, "p".into()));
}

const TWO_LOOPS: &str = "for i in 0..3 {\n  for j in 0..4 {\n    box q {}\nINNER  }\nOUTER}\nFILE";

fn loops(inner: &str, outer: &str, file: &str) -> String {
    let put = |s: &str, n: usize| match s {
        "" => String::new(),
        s => format!("{}{s}\n", " ".repeat(n)),
    };
    TWO_LOOPS
        .replace("INNER", &put(inner, 4))
        .replace("OUTER", &put(outer, 2))
        .replace("FILE", &put(file, 0))
}

#[test]
fn rule_1_indices_address_the_innermost_loops() {
    for (inner, outer, file) in [
        ("", "", "let x = q[0][1].top"),
        ("", "let x = q[1].top", ""),
        ("", "let x = q[0][1].top", ""),
        ("let x = q.top", "", ""),
        ("let x = q[index(j) - 1].top", "", ""),
        ("let x = q[index(i) - 1][index(j)].top", "", ""),
    ] {
        good(&loops(inner, outer, file));
    }
}

#[test]
fn rule_1_too_few_indices_list_the_loops() {
    for (outer, file, loops_named) in [
        ("", "let x = q.top", "`i`, `j`"),
        ("", "let x = q[0].top", "`i`, `j`"),
        ("let x = q.top", "", "`i`, `j`"),
    ] {
        let (_, d) = only(&loops("", outer, file));
        assert_eq!(d.code, codes::E_REF_INDEX, "{outer}{file}");
        assert!(d.message.contains(loops_named), "{}", d.message);
    }
    let (_, d) = only(&loops("", "", "let x = q[0][1][2].top"));
    assert_eq!(d.code, codes::E_TYPE);
}

#[test]
fn rule_1_a_member_of_a_group() {
    let b = good("group g {\n  wall w from (0, 0) to (1m, 0)\n}\nlet x = g.w.top\n");
    assert_eq!(
        stored(named(&b.doc, "x"), "value"),
        meant(&b.doc, "{w}.top")
    );
    // "Every reference to something the author declared is an id" (2.4): it holds `Record(w)` and not the way there.
    let (e, _) = parse_expr(stored(named(&b.doc, "x"), "value"));
    let Node::Ref(p) = &e.node else { panic!() };
    assert_eq!(p.root, RefRoot::Record(named(&b.doc, "w").id));
    assert_eq!(p.steps, [Step::Member("top".into())]);
}

#[test]
fn rule_1_a_group_shows_its_blocks_and_not_its_lets() {
    let text = "group g {\n  let a = 1m\n  box w {}\n}\nlet x = g.a\n";
    let (_, d) = only(text);
    assert_eq!(d.code, codes::E_ANCHOR);
    assert!(d.message.contains("`w`"), "{}", d.message);
}

#[test]
fn rule_1_a_member_of_a_definition() {
    let b = good(
        "define d {\n  param a: Length = 1m\n  let b = a\n  box w {}\n  anchor k { at: (0, 0) }\n}\n\
         d one\nlet x = one.a + one.b\nlet y = one.w.top\nlet z = one.k + (1m, 0)\n",
    );
    assert_eq!(
        stored(named(&b.doc, "x"), "value"),
        meant(&b.doc, "{one}.{a} + {one}.{b}")
    );
    assert_eq!(
        stored(named(&b.doc, "y"), "value"),
        meant(&b.doc, "{one}.{w}.top")
    );
    assert_eq!(
        stored(named(&b.doc, "z"), "value"),
        meant(&b.doc, "{one}.{k} + (1m, 0)")
    );
}

#[test]
fn rule_1_the_condition_and_the_range_are_outside_their_scope() {
    assert_eq!(
        fault("for i in 0..i {}\n"),
        (codes::E_NAME_UNKNOWN, "i".into())
    );
    assert_eq!(
        fault("if a {\n  let a = true\n}\n"),
        (codes::E_NAME_UNKNOWN, "a".into())
    );
}

// ---- Rule 2: self, host and parent ----

#[test]
fn rule_2_a_bare_name_is_never_the_blocks_own_parameter() {
    let text = "box b { height: width * 2 }\n";
    let (_, d) = only("chimney b { width: 1m, height: width * 2 }\n");
    assert_eq!(d.code, codes::E_NAME_SELF);
    assert_eq!(
        fixed("chimney b { width: 1m, height: width * 2 }\n"),
        "chimney b { width: 1m, height: self.width * 2 }\n"
    );
    // A box has no `width`, so there the name is only unknown.
    assert_eq!(fault(text), (codes::E_NAME_UNKNOWN, "width".into()));
}

#[test]
fn rule_2_a_name_in_scope_is_meant_even_if_it_is_a_parameter() {
    good("let width = 1m\nchimney b { width: 2m, height: width * 2 }\n");
}

#[test]
fn rule_2_self_reads_own_values() {
    good("level g at 0\nwall w on g from (0, 0) to (1m, 0) { height: self.thickness * 10 }\n");
    let (_, d) = only("level g at 0\nwall w on g from (0, 0) to (1m, 0) { height: self.hight }\n");
    assert_eq!(d.code, codes::E_ANCHOR);
    assert_eq!(
        fixed("chimney b { width: 1m, height: self.widht }\n"),
        "chimney b { width: 1m, height: self.width }\n"
    );
}

#[test]
fn rule_2_self_outside_a_block_is_unknown() {
    assert_eq!(fault("let x = self.width\n").0, codes::E_NAME_UNKNOWN);
}

const WALL: &str = "level g at 0\nwall w on g from (0, 0) to (9m, 0) { height: 3m }\n";

#[test]
fn rule_2_host_reads_the_face_and_then_the_block() {
    for value in [
        "host.thickness",
        "host.width",
        "host.height",
        "(host.top - host.base)",
        "host.length",
    ] {
        good(&format!("{WALL}window in w {{ width: {value} / 2 }}\n"));
    }
    let (_, d) = only(&format!("{WALL}window in w {{ width: host.hinge }}\n"));
    assert_eq!(d.code, codes::E_ANCHOR);
}

#[test]
fn rule_2_host_without_a_host() {
    for text in [
        "box b { height: host.thickness }\n",
        "let x = host.thickness\n",
        "define d {\n  box b { height: host.thickness }\n}\n",
        "group k {\n  box b { height: host.height }\n}\n",
    ] {
        assert_eq!(fault(text).0, codes::E_NAME_HOST, "{text}");
    }
}

#[test]
fn rule_2_host_goes_outward_through_the_parents() {
    good("define d in wall as window {\n  let depth = host.thickness\n  box b { height: host.thickness }\n}\n");
    // A default is read by a block that may have a host.
    good("defaults window { width: host.height }\n");
}

#[test]
fn rule_2_a_hosted_block_in_a_definition_has_its_own_host() {
    good(
        "define d in wall as window {\n  wall w from (0, 0) to (1m, 0)\n\
         \x20 window v in w { width: host.length, height: parent.host.height }\n}\n",
    );
}

#[test]
fn rule_2_parent_reads_the_group_or_the_instance() {
    good("group k {\n  box b { height: parent.depth }\n}\n");
    good("define d {\n  param a: Length = 1m\n  box b { height: parent.a }\n}\n");
    assert_eq!(
        fault("box b { height: parent.width }\n").0,
        codes::E_NAME_UNKNOWN
    );
}

#[test]
fn rule_2_params_of_a_definition_are_lexical_and_read_resolved() {
    good(
        "define pier as object {\n  param width: Length = 60cm\n  param height: Length | auto = auto\n\
         \x20 let cap_t = 12cm\n  box shaft { size: (width, width), height: height - cap_t }\n}\n",
    );
}

// ---- Rule 3: typed words win ----

#[test]
fn rule_3_words_of_an_enum_a_direction_and_an_or_type() {
    let b = good(
        "level g at 0\nfloor f on g { outline: auto }\n\
         wall w on g along rect(1m, 1m)\nroof r on w { shape: gable, ridge_dir: northeast }\n\
         stair s facing east { shape: u }\n",
    );
    assert_eq!(stored(named(&b.doc, "r"), "shape"), "gable");
    let r = named(&b.doc, "r");
    let shape = Type::Enum(vec!["gable".into(), "hip".into()]);
    let (e, _) = parse_expr("gable");
    let (e, d) = resolve(&e, &b.doc, &loc(r.id, "shape"), Some(&shape), catalog());
    assert_eq!(e.node, Node::Lit(Value::Word("gable".into())));
    assert!(d.is_empty());
}

#[test]
fn rule_3_a_word_shadows_a_declaration_with_a_warning() {
    for (decl, what) in [
        ("let gable = 1m\n", "`let`"),
        ("param gable: Length = 1m\n", "`param`"),
        ("box gable {}\n", "block"),
    ] {
        let text = format!("{decl}wall w along rect(1m, 1m)\nroof r on w {{ shape: gable }}\n");
        let (b, d) = only(&text);
        assert_eq!(d.code, codes::W_SHADOW);
        assert!(d.message.contains(what), "{}", d.message);
        assert_eq!(stored(named(&b.doc, "r"), "shape"), "gable");
    }
}

#[test]
fn rule_3_a_label_is_always_a_label() {
    let b = good(
        "level g at 0\nfloor f on g\nparapet p on f { edges: [west, anything] }\n\
         let x = f.outline.edge(west)\nlet y = f.outline.edges(west, south)\n",
    );
    assert_eq!(stored(named(&b.doc, "p"), "edges"), "[west, anything]");
    assert_eq!(
        stored(named(&b.doc, "x"), "value"),
        meant(&b.doc, "{f}.outline.edge(west)")
    );
    let (_, d) = only("let west = 1m\nlevel g at 0\nfloor f on g\nlet x = f.outline.edge(west)\n");
    assert_eq!(d.code, codes::W_SHADOW);
}

#[test]
fn rule_3_both_arms_of_an_if_are_read_with_the_type_of_the_whole() {
    good(
        "param steep: Bool = true\nwall w along rect(1m, 1m)\n\
         roof r on w { shape: if steep then gable else hip }\n",
    );
    let (_, d) = only(
        "param steep: Bool = true\nwall w along rect(1m, 1m)\n\
         roof r on w { shape: if steep then gable else hipp }\n",
    );
    assert_eq!(d.code, codes::E_NAME_UNKNOWN);
}

#[test]
fn rule_3_the_operand_across_an_equality_is_read_as_the_enum() {
    good(&format!(
        "{WALL}door d in w {{ style: cased }}\nif d.style == cased {{}}\n"
    ));
    good(&format!("{WALL}door d in w\nif cased != d.style {{}}\n"));
    good("define d {\n  param hand: left | right = left\n  let x = if hand == left then 0 else 1m\n}\n");
    good(&format!(
        "{WALL}door d in w\nparam c: Bool = true\nlet x = d.style == (if c then cased else single)\n"
    ));
    let (_, d) = only(&format!("{WALL}door d in w\nif d.style == casd {{}}\n"));
    assert_eq!(d.code, codes::E_NAME_UNKNOWN);
    assert_eq!(d.fixes[0].title, "write `cased`");
}

#[test]
fn rule_3_a_name_that_is_no_word_is_looked_up() {
    good(
        "let d = north\n"
            .replace("north", "toward((0, 0))")
            .as_str(),
    );
    good("param s: gable | hip = hip\nwall w along rect(1m, 1m)\nroof r on w { shape: s }\n");
}

// ---- Rule 4: members ----

#[test]
fn rule_4_values_anchors_and_children() {
    good(
        "level g at 0\nwall w on g along rect(8m, 6m) { height: 3m }\nroof r on w\n\
         dormer d in r.south at 2m\nwindow in d.front\n\
         let a = w.top\nlet b = w.thickness\nlet c = w.south.inside\nlet e = w.south.start\n\
         let f = r.ridge\nlet h = w.sw.x + w.south.end.y\nlet k = w.path.length\n\
         stair s from g to g + 3m\nlet t = s.tread[2]\nlet u = s.riser_count + 1\n",
    );
}

#[test]
fn rule_4_a_face_that_the_outline_does_not_have() {
    let text = "wall shell along rect(8m, 6m)\nlet x = shell.front\n";
    let (_, d) = only(text);
    assert_eq!(d.code, codes::E_ANCHOR);
    assert!(
        d.message.contains("`south`, `east`, `north`, `west`"),
        "{}",
        d.message
    );
}

#[test]
fn rule_4_faces_by_label_part_index_and_compass() {
    let wall = "wall w along poly(a: (0, 0), b: (8m, 0), (8m, 6m))\n";
    good(&format!(
        "{wall}let x = w.a\nlet y = w.b_1\nlet z = w.north\n"
    ));
    assert_eq!(fault(&format!("{wall}let x = w.c\n")).0, codes::E_ANCHOR);
    let wall = "wall w along poly((0, 0), (8m, 0), (8m, 6m))\n";
    good(&format!("{wall}let x = w.e0\nlet y = w.south\n"));
    let (_, d) = only(&format!("{wall}let x = w.outer\n"));
    assert!(d.message.contains("`e0`, `e1`, `e2`"), "{}", d.message);
}

#[test]
fn rule_4_labels_follow_the_path_through_lets_and_blocks() {
    let head = "let p = rect(8m, 6m)\nwall w along p.inset(1m)\nwall v along w.path\nroof r on w\n";
    good(&format!("{head}let x = r.south\nlet y = v.west\n"));
    for wrong in ["w", "v", "r"] {
        assert_eq!(
            fault(&format!("{head}let x = {wrong}.outer\n")).0,
            codes::E_ANCHOR
        );
    }
}

#[test]
fn rule_4_a_misspelt_member_has_a_fix() {
    assert_eq!(
        fixed("wall shell along rect(8m, 6m)\nlet x = shell.suoth.inside\n"),
        "wall shell along rect(8m, 6m)\nlet x = shell.south.inside\n"
    );
}

#[test]
fn rule_4_a_definition_may_not_take_a_standard_name() {
    for body in [
        "param front: Length = 1m",
        "let top = 1m",
        "box center {}",
        "box w {}\n  anchor left { at: (0, 0) }",
    ] {
        let b = read(&format!("define d {{\n  {body}\n}}\n"));
        let classes: Vec<&str> = b.diags.iter().map(|d| d.code).collect();
        assert!(
            classes.contains(&codes::E_NAME_CLASS),
            "{body}: {classes:?}"
        );
    }
}

#[test]
fn rule_4_a_block_may_not_take_a_contract_parameter() {
    let text = "define d in wall as window {\n  box width {}\n}\n";
    assert_eq!(fault(text).0, codes::E_NAME_CLASS);
    let text = "define d in wall as window {\n  let sill = 1m\n}\n";
    assert_eq!(fault(text).0, codes::E_NAME_CLASS);
    // A `param` of that name is the contract parameter, and an object has no such contract.
    good("define d in wall as window {\n  param width: Length = 1m\n}\n");
    good("define d {\n  let sill = 1m\n}\n");
}

#[test]
fn rule_4_a_section_takes_part_in_the_names() {
    let text = "define d {\n  box k {}\n  anchor k { at: (0, 0) }\n}\n";
    assert_eq!(fault(text).0, codes::E_NAME_DUP);
}

// ---- Rule 5: context names, position words and calls ----

#[test]
fn rule_5_view_exists_only_in_a_symbol() {
    good(
        "define d {\n  symbol {\n    if view.detail != coarse {\n      line from (0, 0) to (1m, 0)\n    }\n\
         \x20   if view.kind == plan and view.state == cut {}\n  }\n}\n",
    );
    assert_eq!(fault("let x = view.scale\n").0, codes::E_NAME_UNKNOWN);
    let text = "define d {\n  symbol {\n    if view.zoom == 1 {}\n  }\n}\n";
    assert_eq!(fault(text).0, codes::E_NAME_UNKNOWN);
}

#[test]
fn rule_5_position_words_are_not_captured() {
    // The block draws a warning where it is declared, and the word stays a position.
    let b = read(&format!("{WALL}box center {{}}\nwindow v in w at center\n"));
    let codes_: Vec<&str> = b.diags.iter().map(|d| d.code).collect();
    assert_eq!(codes_, [codes::W_SHADOW_BUILTIN]);
    assert_eq!(stored(named(&b.doc, "v"), "at"), "center");
    // Where no position is wanted the block is meant.
    let b = read("box center {}\nbox b on center\n");
    assert_eq!(stored(named(&b.doc, "b"), "on"), id(&b.doc, "center"));
}

#[test]
fn rule_5_positions_as_arguments_defaults_and_lets() {
    good(
        "wall main along rect(8m, 6m)\nwall wing_ along wing(main.south, center, 4m, 1m)\n\
         let p = left(1m)\nwindow in main.south at p + 20cm\nwindow in main.north at center - 1m\n\
         define d in wall as window {\n  param q: Pos = center\n}\n",
    );
}

#[test]
fn rule_5_call_syntax_never_means_a_block() {
    let b = read("box left {}\nlevel g at 0\nwall w on g from (0, 0) to (9m, 0)\nwindow v in w at left(1m)\n");
    assert_eq!(stored(named(&b.doc, "v"), "at"), "left(1m)");
    assert_eq!(b.diags.len(), 1, "{}", told(&b));
    let (_, d) = only("box b {}\nlet x = b(1m)\n");
    assert_eq!(d.code, codes::E_NAME_UNKNOWN);
}

#[test]
fn rule_5_a_function_is_called_by_id() {
    let b = good("let twice(a) = a * 2\nlet x = twice(3m)\n");
    let (e, _) = parse_expr(stored(named(&b.doc, "x"), "value"));
    let Node::Call { callee, .. } = &e.node else {
        panic!()
    };
    assert_eq!(*callee, Callee::Let(named(&b.doc, "twice").id));
}

#[test]
fn rule_5_a_function_of_the_file_comes_before_a_built_in_one() {
    let b = read("let mid(a, b) = a\nlet x = mid(1m, 2m)\n");
    assert_eq!(
        stored(named(&b.doc, "x"), "value"),
        meant(&b.doc, "{mid}(1m, 2m)")
    );
    assert_eq!(b.diags.len(), 1);
    assert_eq!(b.diags[0].code, codes::W_SHADOW_BUILTIN);
}

#[test]
fn rule_5_an_unknown_function_names_the_nearest() {
    assert_eq!(fixed("let x = flor(2.5)\n"), "let x = floor(2.5)\n");
    assert_eq!(
        fixed("let half(a) = a / 2\nlet x = haf(2.5)\n"),
        "let half(a) = a / 2\nlet x = half(2.5)\n"
    );
}

#[test]
fn rule_5_declarations_that_take_a_built_in_name() {
    for text in [
        "let min = 1m\n",
        "param rect: Length = 1m\n",
        "box center {}\n",
        "define spread {}\n",
        "let bay(a) = a\n",
        "define wall {}\n",
    ] {
        let (_, d) = only(text);
        assert_eq!(d.code, codes::W_SHADOW_BUILTIN, "{text}");
        assert!(d.fixes[0].title.starts_with("rename it"), "{text}");
        fixed(text);
    }
}

// ---- Rule 6: names ----

#[test]
fn rule_6_a_second_declaration() {
    let b = read("let a = 1m\nlet a = 2m\nlet x = a\n");
    assert_eq!(b.diags.len(), 1);
    assert_eq!(place(&b.map, &b.diags[0]), "2:1 E-NAME-DUP");
    let all: Vec<_> = b.doc.order[&None]
        .iter()
        .map(|id| &b.doc.records[id])
        .collect();
    assert_ne!(all[0].id, all[1].id);
    assert_eq!(stored(all[2], "value"), spell_id(all[0].id));
}

#[test]
fn rule_6_a_block_in_both_arms_is_declared_twice() {
    let text = "if true {\n  box p {}\n} else {\n  box p {}\n}\n";
    let (b, d) = only(text);
    assert_eq!(place(&b.map, &d), "4:3 E-NAME-DUP");
}

#[test]
fn rule_6_a_block_beside_a_param_of_a_definition() {
    let text = "define d in wall as window {\n  param frame: Length = 1m\n  box frame {}\n}\n";
    let (b, d) = only(text);
    assert_eq!(place(&b.map, &d), "3:3 E-NAME-DUP");
}

#[test]
fn rule_6_a_reserved_name_that_arrived_by_sync() {
    let mut doc = good("box a {}\n").doc;
    let id = named(&doc, "a").id;
    set_name(&mut doc, id, Some("if"));
    let found = check(&doc, catalog());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].code, codes::W_NAME_RESERVED);
}

#[test]
fn rule_6_an_unknown_name_has_the_nearest_as_fixes() {
    assert_eq!(
        fixed("level ground at 0\nfloor f on grond\n"),
        "level ground at 0\nfloor f on ground\n"
    );
    let (b, d) = only("let width_a = 1m\nlet width_b = 1m\nlet x = width_c\n");
    assert_eq!(d.fixes.len(), 2);
    assert_eq!(stored(named(&b.doc, "x"), "value"), "width_c");
    let (_, d) = only("let x = nothing_like_it\n");
    assert!(d.fixes.is_empty());
}

#[test]
fn rule_6_a_missing_name_heals_when_its_target_arrives() {
    let mut doc = read("let x = late * 2\nlet y = 3m\n").doc;
    assert_eq!(stored(named(&doc, "x"), "value"), "late * 2");
    let (_, found) = at(&doc, "x", "late * 2", None);
    assert_eq!(found[0].code, codes::E_NAME_UNKNOWN);
    let y = named(&doc, "y").id;
    set_name(&mut doc, y, Some("late"));
    let (e, found) = at(&doc, "x", "late * 2", None);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].code, codes::N_NAME_LATE);
    let Node::Binary(_, a, _) = &e.node else {
        panic!()
    };
    let Node::Ref(p) = &a.node else { panic!() };
    assert_eq!(p.root, RefRoot::Record(y));
    // The fix writes the id, and nothing is left to say.
    let doc = apply(&doc, &found[0].fixes[0]);
    assert_eq!(
        stored(named(&doc, "x"), "value"),
        format!("{} * 2", spell_id(y))
    );
    assert!(check(&doc, catalog()).is_empty());
}

// ---- Stored text ----

#[test]
fn resolving_what_is_resolved_changes_nothing() {
    for m in lang_common::MODELS {
        let b = read(&lang_common::model(m));
        for r in b.doc.records.values() {
            for (key, f) in &r.fields {
                let (e, _) = parse_expr(&f.value.as_ref().unwrap().0);
                let (again, _) = resolve(&e, &b.doc, &loc(r.id, key), None, catalog());
                if let (Node::Ref(p), Node::Ref(q)) = (&e.node, &again.node) {
                    if let RefRoot::Record(_) = p.root {
                        assert_eq!(p, q);
                    }
                }
            }
        }
    }
}

#[test]
fn a_stored_built_in_call_is_not_captured() {
    let mut doc = good("let x = mid((0, 0), (1m, 1m))\nlet y(a, b) = a\n").doc;
    let y = named(&doc, "y").id;
    set_name(&mut doc, y, Some("mid"));
    let (e, found) = at(&doc, "x", "mid((0, 0), (1m, 1m))", None);
    let Node::Call { callee, .. } = &e.node else {
        panic!()
    };
    assert_eq!(*callee, Callee::Builtin("mid".into()));
    assert!(found.is_empty());
}

#[test]
fn a_dangling_reference_names_its_target_and_brings_it_back() {
    let mut doc = good("level g at 0\nfloor a on g\nfloor b on g\n").doc;
    let g = named(&doc, "g").id;
    delete(&mut doc, g);
    let found = check(&doc, catalog());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code, codes::E_REF_DANGLING);
    assert!(found[0].message.contains("`g`"));
    assert_eq!(found[0].notes.len(), 1);
    let healed = apply(&doc, &found[0].fixes[0]);
    assert!(check(&healed, catalog()).is_empty());
}

#[test]
fn each_missing_target_is_told_once_with_the_change_that_deleted_it() {
    let source =
        "group a {\n  box k\n}\ngroup b {\n  box k\n}\nbox x on a.k\nbox y on b.k\nbox z on b.k\n";
    let mut doc = good(source).doc;
    let ks: Vec<RecordId> = ["a", "b"]
        .iter()
        .map(|g| doc.order[&Some(named(&doc, g).id)][0])
        .collect();
    let gone = ks.iter().map(|k| Op::Delete { id: *k }).collect();
    edit_as(&mut doc, ChangeId(5), gone);
    let found = check(&doc, catalog());
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(
        found.iter().map(|d| d.notes.len()).collect::<Vec<_>>(),
        [0, 1]
    );
    for (d, k) in found.iter().zip(&ks) {
        assert_eq!(d.code, codes::E_REF_DANGLING);
        assert!(d.message.contains(&spell_id(*k)), "{}", d.message);
        assert!(
            d.message
                .ends_with("by the change 00000000000000000000000005"),
            "{}",
            d.message
        );
    }
}

#[test]
fn names_bound_in_an_expression_are_local() {
    let b = good("let a = 1m\nlet x = [a * 2 for a in [1, 2] if a > 1]\nlet f(a) = a + 1m\n");
    assert_eq!(
        stored(named(&b.doc, "x"), "value"),
        "[a * 2 for a in [1, 2] if a > 1]"
    );
    assert_eq!(stored(named(&b.doc, "f"), "value"), "a + 1m");
}

#[test]
fn materials_are_constants_that_a_block_of_the_name_replaces() {
    let b = good("box b { material: brick }\n");
    assert_eq!(stored(named(&b.doc, "b"), "material"), "brick");
    let b = good("material brick { color: #FF0000 }\nbox b { material: brick }\n");
    assert_eq!(stored(named(&b.doc, "b"), "material"), id(&b.doc, "brick"));
    let (_, d) = only("box b { material: brikc }\n");
    assert_eq!(d.code, codes::E_NAME_UNKNOWN);
}

#[test]
fn kinds_and_classes_in_selectors() {
    let b = good(
        "define oak_box {}\nschedule a of kind(wall) or not class(door)\nschedule b of kind(oak_box)\n",
    );
    assert_eq!(
        stored(named(&b.doc, "b"), "of"),
        meant(&b.doc, "kind({oak_box})")
    );
    assert_eq!(fault("schedule a of kind(wal)\n").0, codes::E_KIND_UNKNOWN);
    assert_eq!(fault("schedule a of class(dor)\n").0, codes::E_NAME_UNKNOWN);
}
