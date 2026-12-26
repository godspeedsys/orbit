//! The fixes that diagnostics carry, in the text of a bare file (2.8, 9.5, 3.5): what each writes, that nothing else
//! changes, and that every fix removes its diagnostic.

mod lang_common;
mod lang_import_support;
mod lang_patch_support;

use lang_common::catalog::catalog;
use lang_common::doc::named;
use lang_common::model;
use lang_patch_support::*;
use orbit_core::diag::{codes, Diag};
use orbit_core::doc::*;
use orbit_core::ids::RecordId;
use orbit_core::lang::fixes::*;
use orbit_core::lang::{check, fix_text, patch_all, Bare};

const SHELL: &str = "level loft at 2.7m\nwall shell on loft along rect(8m, 6m)\n";
const PARTS: &str = "wall p along polyline((0, 0), (3m, 0), (3m, 3m), (0, 3m))\n";

/// `$` is where the text of `SHELL` stands.
fn full(text: &str) -> String {
    text.replace('$', SHELL)
}

/// The rows of 9.5 whose fix is known to the language, in its order, and the text after the fix. The comments and the
/// spacing are not of the canonical form, so that a fix which prints anything again would show.
const ROWS: &[(&str, &str, &str)] = &[
    (codes::E_UNIT_MISSING, "$window  in shell.south { width: 3.5 } // so\n", "$window  in shell.south { width: 3.5m } // so\n"),
    (codes::E_UNIT_MISSING, "document { units: imperial }\nwindow { width: 3.5 }\n", "document { units: imperial }\nwindow { width: 3.5ft }\n"),
    (codes::E_PARSE_FIELD, "$window in shell.south { width  = 3m }\n", "$window in shell.south { width: 3m }\n"),
    (codes::E_NAME_SELF, "$window in shell.south {\n  height:  width * 2 // tall\n}\n", "$window in shell.south {\n  height:  self.width * 2 // tall\n}\n"),
    (codes::E_RELATION, "$window  on shell.south\n", "$window  in shell.south\n"),
    (codes::E_TYPE_ELEV, "$wall w  from (0, 0) to (1m, 0) { height:   loft }\n", "$wall w  from (0, 0) to (1m, 0) { top: loft }\n"),
    (codes::E_ENUM_QUOTED, "$roof r on shell { shape:  \"gable\", pitch: 9:12 }\n", "$roof r on shell { shape:  gable, pitch: 9:12 }\n"),
    (codes::E_KIND_UNKNOWN, "$// The roof.\nrof  top on shell { pitch:  9:12 } // so\nlet x = top.ridge\n", "$// The roof.\nroof  top on shell { pitch:  9:12 } // so\nlet x = top.ridge\n"),
    (codes::E_COMMENT, "# a comment\nlevel g at 0\n", "// a comment\nlevel g at 0\n"),
    (codes::E_TYPE, "$roof r on shell { pitch: 9/12 }\n", "$roof r on shell { pitch: 9:12 }\n"),
    (codes::E_PARAM_BOTH, "$window in shell.south at (2m, 1.5m) { sill: 90cm }\n", "$window in shell.south at 2m { sill: 90cm }\n"),
    (codes::E_TYPE, "let run = 9m\nfor i in 0..floor(run / 1.2) {}\n", "let run = 9m\nfor i in 0..floor(run / 1.2m) {}\n"),
    (codes::E_TYPE, "group  g at (8m, 2m) facing 30deg {}\n", "group  g at (8m, 2m) rotated 30deg {}\n"),
    (codes::E_TYPE, "chimney c through none { width: 1m }\n", "chimney c { width: 1m, automatic: under }\n"),
    (
        codes::E_NEST,
        "level g at 0\nwall shell on g along rect(8m, 6m) {\n  height: 3m\n\n  // Of the wall.\n  window w1 in shell.south\n}\n",
        "level g at 0\nwall shell on g along rect(8m, 6m) {\n  height: 3m\n}\n// Of the wall.\nwindow w1 in shell.south\n",
    ),
];

/// Mistakes that other sections give a fix, and those of the syntax, which only an edit of the text corrects.
const MORE: &[(&str, &str, &str)] = &[
    // Names, words, parameters and kinds that are nearly right.
    (
        codes::W_PARAM_UNKNOWN,
        "chimney c {  widht: 3m }\n",
        "chimney c {  width: 3m }\n",
    ),
    (
        codes::E_KIND_UNKNOWN,
        "define casement in wall {}\ncasment c\n",
        "define casement in wall {}\ncasement c\n",
    ),
    (
        codes::E_NAME_UNKNOWN,
        "define d as windw {}\n",
        "define d as window {}\n",
    ),
    (
        codes::E_NAME_UNKNOWN,
        "wall shell\nbox b on shel // so\n",
        "wall shell\nbox b on shell // so\n",
    ),
    (
        codes::E_NAME_UNKNOWN,
        "$roof r on shell { shape: gabel }\n",
        "$roof r on shell { shape: gable }\n",
    ),
    (
        codes::E_RELATION,
        "level g at 0\nbox b in g\n",
        "level g at 0\nbox b on g\n",
    ),
    (
        codes::E_PARAM_BOTH,
        "box b facing north rotated 30deg\n",
        "box b rotated 30deg\n",
    ),
    // A field that is given twice.
    (
        codes::E_PARAM_BOTH,
        "box b { height: 1m, tilt: 1deg, height: 1m }\n",
        "box b { height: 1m, tilt: 1deg }\n",
    ),
    (
        codes::E_PARAM_BOTH,
        "define d { param p: Length }\nd x { p: 1m, p: 1m }\n",
        "define d { param p: Length }\nd x { p: 1m }\n",
    ),
    // Statements of other languages.
    (
        codes::E_PARSE,
        "level g at 0; // so\n",
        "level g at 0 // so\n",
    ),
    (codes::E_PARSE, "a = 3m // so\n", "let a = 3m // so\n"),
    (
        codes::E_PARSE,
        "level g at 0;\nlevel h at 3m\n",
        "level g at 0\nlevel h at 3m\n",
    ),
    (
        codes::E_PARSE,
        "wall a {}, wall b {}\n",
        "wall a {}\n wall b {}\n",
    ),
    (
        codes::E_PARSE,
        "wall w along rect(8m, 6m)\n{ height: 1m }\n",
        "wall w along rect(8m, 6m) { height: 1m }\n",
    ),
    (
        codes::E_PARSE_FIELD,
        "box b { at (1m, 2m) }\n",
        "box b { at: (1m, 2m) }\n",
    ),
    (
        codes::E_PARSE,
        "let a = 2 == 1 && 1 == 1\n",
        "let a = 2 == 1 and 1 == 1\n",
    ),
    (codes::E_PARSE, "let a = [1m, 2m,]\n", "let a = [1m, 2m]\n"),
    // Comments that belong to no statement, and one over several lines.
    (
        codes::E_COMMENT,
        "level g at 0\n\n# The end.\n",
        "level g at 0\n\n// The end.\n",
    ),
    (
        codes::E_COMMENT,
        "/* One.\n   Two. */\nlevel g at 0\n",
        "// One.\n//   Two.\nlevel g at 0\n",
    ),
    (
        codes::E_COMMENT,
        "level g at 0\n\n/* The end. */\n",
        "level g at 0\n\n// The end.\n",
    ),
];

fn told(b: &Bare) -> String {
    let one = |d: &Diag| format!("{}: {}", d.code, d.message);
    b.diags.iter().map(one).collect::<Vec<_>>().join("\n")
}

/// The text after the first repair of its only diagnostic.
fn repaired(code: &str, text: &str) -> String {
    let b = bare(text);
    assert_eq!(b.diags.len(), 1, "{text}\n{}", told(&b));
    assert_eq!(b.diags[0].code, code, "{text}\n{}", told(&b));
    let all = repairs(text, &b);
    let first = all
        .first()
        .unwrap_or_else(|| panic!("no repair\n{text}\n{}", told(&b)));
    assert!(!first.title.is_empty());
    first
        .apply(text, &b, catalog())
        .unwrap_or_else(|d| panic!("{text}\n{d:?}"))
}

#[test]
fn every_row_of_9_5_is_mended_in_place() {
    for (code, text, want) in ROWS.iter().chain(MORE) {
        let (text, want) = (full(text), full(want));
        let got = repaired(code, &text);
        assert_eq!(got, want, "\n--- from\n{text}\n--- got\n{got}");
        let b = bare(&got);
        assert_eq!(b.diags, [], "{got}\n{}", told(&b));
    }
}

/// Every fix, applied, removes its diagnostic: the first one and the others, of texts with one mistake and with all of
/// them.
#[test]
fn every_fix_removes_its_diagnostic() {
    let all: Vec<String> = ROWS.iter().chain(MORE).map(|(_, t, _)| full(t)).collect();
    // Each mistake in a group of its own, so that names do not meet; without those that a group cannot hold.
    let groups = all
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.contains("document"));
    let whole: String = groups
        .map(|(n, t)| format!("group k{n} {{\n{t}}}\n\n"))
        .collect();
    let more = [
        "box b { height: 1m, top: 2m }\n",
        "box b facing north rotated 30deg\n",
        "wall shell\nwall shall\nbox b on shll\n",
        "spaceship a\n",
        "wall w { door d { width: 1 } }\n",
    ];
    let texts = all
        .iter()
        .cloned()
        .chain([whole])
        .chain(more.map(String::from));
    let mut count = 0;
    for text in texts {
        let b = bare(&text);
        for r in repairs(&text, &b) {
            let d = &b.diags[r.diag];
            let new = r.apply(&text, &b, catalog());
            let new = new.unwrap_or_else(|e| panic!("{text}\n{d:?}\n{r:?}\n{e:?}"));
            let same = |b: &Bare| {
                let same = |e: &&Diag| e.code == d.code && e.message == d.message;
                b.diags.iter().filter(same).count()
            };
            let left = bare(&new);
            assert!(
                same(&left) < same(&b),
                "{:?}\n{text}\n--- {}\n{new}\n{}",
                d,
                r.title,
                told(&left)
            );
            count += 1;
        }
    }
    assert!(count > 2 * ROWS.len() + MORE.len(), "{count}");
}

/// The fixes of the document do the same to a document that is no file.
#[test]
fn a_fix_of_a_document_is_an_edit() {
    for (_, text, _) in ROWS.iter().chain(MORE) {
        let b = bare(&full(text));
        for d in &b.diags {
            for fix in &d.fixes {
                let doc = after(&b.doc, &fix.ops);
                let left = check(&doc, catalog());
                let same = |e: &Diag| e.code == d.code && e.message == d.message;
                assert!(!left.iter().any(same), "{text}\n{fix:?}\n{left:?}");
            }
        }
    }
}

// ---- All of them ----

#[test]
fn a_text_with_many_mistakes() {
    let text = "\
# The house.
level loft at 2.7m;
wall shell on loft along rect(8m, 6m) {
  height = 3
  window w1 in shell.south at center { width: 1.2 }
}
rof top on shell { shape: \"gable\", pitch: 9/12 }

spaceship x // Nothing is like it.
";
    let want = "\
// The house.
level loft at 2.7m
wall shell on loft along rect(8m, 6m) {
  height: 3m
}
window w1 in shell.south at center { width: 1.2m }
roof top on shell { shape: gable, pitch: 9:12 }

spaceship x // Nothing is like it.
";
    let fixed = fix_text("model", text, catalog());
    let done: Vec<&String> = fixed.done.iter().map(|(_, t)| t).collect();
    assert_eq!(fixed.text, want, "{done:#?}");
    let left: Vec<&str> = fixed.bare.diags.iter().map(|d| d.code).collect();
    assert_eq!(left, [codes::E_KIND_UNKNOWN]);
    assert_eq!(fixed.done.len(), 9, "{:#?}", fixed.done);
    // What is left has no fix, and a second time changes nothing.
    let again = fix_text("model", want, catalog());
    assert_eq!((again.text.as_str(), again.done.len()), (want, 0));
}

#[test]
fn a_good_text_is_left_alone() {
    for name in ["starter", "tudor", "fallingwater"] {
        let text = model(name);
        let fixed = fix_text(name, &text, catalog());
        assert_eq!(fixed.text, text);
        assert!(fixed.done.is_empty());
    }
    // The warning of `wall bay` offers another name, for a person to take.
    let text = model("tudor");
    let b = bare(&text);
    let all = repairs(&text, &b);
    assert_eq!(all.len(), 1);
    let new = all[0].apply(&text, &b, catalog()).unwrap();
    assert_eq!(
        new,
        text.replace(" bay ", " bay_2 ").replace(" bay.", " bay_2.")
    );
}

#[test]
fn a_mistake_in_a_model_is_mended_where_it_stands() {
    for (name, good, bad) in [
        ("starter", "pitch: 9:12", "pitch: 9/12"),
        ("starter", "overhang: 45cm", "overhang = 45cm"),
        (
            "starter",
            "window   in shell.north",
            "window   on shell.north",
        ),
        ("starter", "// Starter house", "# Starter house"),
        ("tudor", "thickness: 8in", "thicknes: 8in"),
        (
            "tudor",
            "shape: gable, pitch: 10:12",
            "shape: \"gable\", pitch: 10:12",
        ),
        ("tudor", "chimney stack", "chimny stack"),
        ("tudor", "ridge_dir: north", "ridge_dir: nrth"),
        ("fallingwater", "terrain ledge", "terain ledge"),
        ("fallingwater", "width: 1.1m", "width: 1.1"),
        ("fallingwater", "let slab_t = 40cm", "slab_t = 40cm"),
        (
            "fallingwater",
            "parapet rim3  on tray3",
            "parapet rim3  on tray33",
        ),
    ] {
        let text = model(name);
        assert_eq!(text.matches(good).count(), 1, "{good}");
        let broken = text.replace(good, bad);
        let fixed = fix_text(name, &broken, catalog());
        assert_eq!(fixed.text, text, "{bad}: {:#?}", fixed.done);
        assert_eq!(fixed.done.len(), 1, "{bad}: {:#?}", fixed.done);
    }
}

/// `orbit fix` writes what leaves no choice, and nothing that somebody would have to choose. The offers stay.
#[test]
fn only_what_leaves_no_choice_is_applied() {
    let cases: &[(&str, usize, Option<&str>)] = &[
        // Of several names the one that is nearer than all others.
        (
            "wall tray1\nwall tray2\nbox b on trayy1\n",
            2,
            Some("wall tray1\nwall tray2\nbox b on tray1\n"),
        ),
        ("wall tray1\nwall tray2\nbox b on tray3\n", 2, None),
        ("level a at 0\nlevel b at 3m\nbox c on d\n", 2, None),
        // A name of one letter has nothing in common with another.
        ("level a at 0\nbox c on d\n", 1, None),
        (
            "chimney c { widt: 3m }\n",
            1,
            Some("chimney c { width: 3m }\n"),
        ),
        // Which face, and which of two fields.
        ("$window in shell at center\n", 4, None),
        ("box b { height: 1m, top: 2m }\n", 2, None),
        ("box b facing north rotated 30deg\n", 2, None),
        (
            "$window in shell.sout at center\n",
            1,
            Some("$window in shell.south at center\n"),
        ),
    ];
    for (text, offers, want) in cases {
        let text = full(text);
        let b = bare(&text);
        assert_eq!(b.diags.len(), 1, "{text}\n{}", told(&b));
        let offered = repairs(&text, &b).len();
        assert_eq!(offered, *offers, "{text}\n{:#?}", repairs(&text, &b));
        let fixed = fix_text("model", &text, catalog());
        let want = want.map_or(text.clone(), full);
        assert_eq!(fixed.text, want, "{:#?}", fixed.done);
        assert_eq!(fixed.done.len(), usize::from(want != text));
        assert_eq!(fixed.bare.diags.len(), usize::from(want == text));
    }
}

/// No fix writes the name of a statement into the statement itself.
#[test]
fn a_statement_is_no_candidate_for_a_name_in_it() {
    for text in [
        "box b1 on ground at (b2, 1m)\n",
        "let run1 = run2 * 2\n",
        "let run1(n) = run2(n) * 2\n",
    ] {
        let b = bare(text);
        let unknown = |d: &&Diag| d.code == codes::E_NAME_UNKNOWN;
        assert!(b.diags.iter().any(|d| unknown(&d)), "{}", told(&b));
        for r in repairs(text, &b) {
            assert!(
                !r.title.contains("b1") && !r.title.contains("run1"),
                "{r:?}"
            );
        }
    }
}

/// What is wrong in a statement of an unknown kind is seen once the kind is known. When that can be mended the kind is
/// written, and otherwise the name is as likely another one.
#[test]
fn a_fix_that_brings_errors_with_it_must_mend_them() {
    let text = full("$rof top on shell { shape: \"gable\", pitch: 9/12 }\n");
    let fixed = fix_text("model", &text, catalog());
    assert_eq!(
        fixed.text,
        full("$roof top on shell { shape: gable, pitch: 9:12 }\n")
    );
    assert_eq!((fixed.done.len(), fixed.bare.diags.len()), (3, 0));

    let text = full("$rof top on shell { shape: 3m, pitch: 9/12 }\n");
    let fixed = fix_text("model", &text, catalog());
    assert_eq!(fixed.text, text, "{:#?}", fixed.done);
    assert!(fixed.done.is_empty());

    // The syntax is certain: the statement is read for the first time, and what is wrong in it takes the place of its
    // mistake.
    let fixed = fix_text("model", "h = nothing_like_it\n", catalog());
    assert_eq!(fixed.text, "let h = nothing_like_it\n");
    let left: Vec<&str> = fixed.bare.diags.iter().map(|d| d.code).collect();
    assert_eq!(left, [codes::E_NAME_UNKNOWN]);
}

/// Statements that are moved out of one body keep the order their author gave them, also out of two bodies in each other.
#[test]
fn what_is_moved_out_of_a_body_keeps_its_order() {
    let text = "\
wall shell along rect(8m, 6m) {
  // One.
  window w1 in shell.south
  height: 3m
  door d1 in shell.north
  window w2 in shell.east
}
box last
";
    let want = "\
wall shell along rect(8m, 6m) {
  height: 3m
}
// One.
window w1 in shell.south
door d1 in shell.north
window w2 in shell.east
box last
";
    let fixed = fix_text("model", text, catalog());
    assert_eq!(fixed.text, want);
    assert_eq!((fixed.done.len(), fixed.bare.diags.len()), (3, 0));

    let deep = "wall a {\n  box b {\n    box c {}\n    box d {}\n  }\n  box e {}\n}\n";
    let fixed = fix_text("model", deep, catalog());
    assert_eq!(fixed.bare.diags, [], "{}", fixed.text);
    let at = |name: &str| fixed.text.find(&format!("box {name}")).unwrap();
    let order = ["b", "c", "d", "e"].map(at);
    assert!(order.is_sorted(), "{}", fixed.text);
}

// ---- What the engine finds ----

fn id(b: &Bare, name: &str) -> RecordId {
    named(&b.doc, name).id
}

/// The text after a fix.
fn with(text: &str, fix: impl Fn(&Bare) -> Option<orbit_core::diag::Fix>) -> Option<String> {
    let b = bare(text);
    let fix = fix(&b)?;
    let new = patch_all(text, &b.doc, &b.map, &fix.ops, catalog()).unwrap();
    assert!(
        !bare(&new).diags.iter().any(|d| d.code.starts_with("E-")),
        "{new}\n{}",
        told(&bare(&new))
    );
    Some(new)
}

/// "`box b on yard at (1m, 4m)` landing outside `yard`: fix `at yard.sw + (1m, 4m)`."
#[test]
fn row_block_outside_its_support() {
    let yard = "terrain yard { outline: rect(9m, 9m) }\n";
    for (block, want) in [
        (
            "box b on yard at (1m, 4m)",
            Some("box b on yard at yard.sw + (1m, 4m)"),
        ),
        (
            "box b on yard at (1m, 4m) + (1m, 0) { height: 1m }",
            Some("box b on yard at yard.sw + (1m, 4m) + (1m, 0) { height: 1m }"),
        ),
        (
            "box b on yard at if 1 < 2 then (1m, 4m) else (2m, 4m)",
            Some("box b on yard at yard.sw + (if 1 < 2 then (1m, 4m) else (2m, 4m))"),
        ),
        ("box b on yard", None),
        ("box b at (1m, 4m)", None),
    ] {
        let got = with(&format!("{yard}{block}\n"), |b| {
            from_corner(&b.doc, id(b, "b"))
        });
        assert_eq!(got, want.map(|w| format!("{yard}{w}\n")), "{block}");
    }
}

/// "A wall that stops one thickness short of its neighbour: fix `justify: left` or `to <face>`."
#[test]
fn row_wall_near_its_neighbour() {
    let text = format!("{SHELL}wall w on loft from (1m, 0) to (1m, 5.8m) // inner\n");
    let face = |end: &'static str| {
        with(&text, move |b| {
            end_at_face(&b.doc, id(b, "w"), end, id(b, "shell"), "north")
        })
    };
    assert_eq!(
        face("to").unwrap(),
        text.replace("to (1m, 5.8m)", "to shell.north")
    );
    assert_eq!(
        face("from").unwrap(),
        text.replace("from (1m, 0)", "from shell.north")
    );
    let left = with(&text, |b| Some(justify(id(b, "w"), "left")));
    assert_eq!(
        left.unwrap(),
        text.replace(" // inner", " { justify: left } // inner")
    );
    // A wall along a path has no ends of its own.
    let none = with(PARTS, |b| {
        end_at_face(&b.doc, id(b, "p"), "to", id(b, "p"), "e0")
    });
    assert_eq!(none, None);
}

/// "`orbit fix` writes them": the automatic targets.
#[test]
fn automatic_targets_are_written_out() {
    let floors = "floor f1\nfloor f2\nfloor f3\n";
    let write = |block: &str| {
        let text = format!("{floors}{block}\n");
        let new = with(&text, |b| {
            write_targets(&b.doc, id(b, "c"), "through", &[id(b, "f2"), id(b, "f3")])
        });
        new.map(|n| n.strip_prefix(floors).unwrap().trim_end().to_string())
    };
    for (block, want) in [
        (
            "chimney c { width: 1m }",
            Some("chimney c through f2, f3 { width: 1m }"),
        ),
        ("chimney c through f1", Some("chimney c through f1, f2, f3")),
        (
            "chimney c through f3, f1",
            Some("chimney c through f3, f1, f2"),
        ),
        ("chimney c through f3, f2", None),
    ] {
        assert_eq!(write(block).as_deref(), want, "{block}");
    }
}

/// "`E-REF-DANGLING` per missing target … with a `Restore` fix" (3.5).
#[test]
fn a_deleted_target_comes_back() {
    let b = bare("group g {\n  wall w\n}\nbox b on g.w\n");
    let (g, w) = (id(&b, "g"), id(&b, "w"));
    assert_eq!(restore(&b.doc, w), None);
    for gone in [vec![w], vec![g], vec![w, g]] {
        let ops: Vec<Op> = gone.iter().map(|id| Op::Delete { id: *id }).collect();
        let doc = after(&b.doc, &ops);
        let found = check(&doc, catalog());
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].code, codes::E_REF_DANGLING);
        let fix = restore(&doc, w).unwrap();
        assert_eq!(fix.ops.len(), gone.len());
        assert_eq!(found[0].fixes[0].ops, fix.ops);
        assert_eq!(check(&after(&doc, &fix.ops), catalog()), []);
    }
}

/// "With the fix that states the height" (3.2).
#[test]
fn a_value_is_stated() {
    let text = "wall w { thickness: 20cm }\n";
    let new = with(text, |b| {
        Some(state("state its height", id(b, "w"), "height", "2.7m"))
    });
    assert_eq!(new.unwrap(), "wall w { thickness: 20cm, height: 2.7m }\n");
}
