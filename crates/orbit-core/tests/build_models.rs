//! "A model built in Rust and one parsed from text are the same document" (9.9): the statements of the three models of 9.6
//! to 9.8, every form of statement, and the checks of `finish`.

mod lang_common;
mod lang_import_support;

use std::collections::BTreeMap;

use lang_common::catalog::catalog;
use lang_common::model;
use lang_import_support::{edit, Ids};
use orbit_core::build::*;
use orbit_core::diag::{codes, Diag};
use orbit_core::doc::*;
use orbit_core::expr::{ExprSrc, KindRef};
use orbit_core::ids::*;
use orbit_core::lang::{bare_with, print_with};

/// The document with other ids.
fn relabelled(doc: &Document, ids: &BTreeMap<RecordId, RecordId>) -> Document {
    let new = |id: &RecordId| ids[id];
    let text = |t: &str| {
        let mut t = t.to_string();
        for (a, b) in ids {
            t = t.replace(&a.spelled(), &b.spelled());
        }
        t
    };
    let mut out = Document::new(doc.id);
    for r in doc.records.values() {
        let mut r = r.clone();
        r.id = new(&r.id);
        r.parent = r.parent.as_ref().map(new);
        r.kind = match r.kind {
            RecordKind::Block(KindRef::Defined(d)) => RecordKind::Block(KindRef::Defined(new(&d))),
            RecordKind::Defaults(KindRef::Defined(d)) => {
                RecordKind::Defaults(KindRef::Defined(new(&d)))
            }
            k => k,
        };
        let fields = std::mem::take(&mut r.fields).into_iter();
        r.fields = fields
            .map(|(k, mut f)| {
                f.value = f.value.map(|v| ExprSrc(text(&v.0).into()));
                (text(&k).into(), f)
            })
            .collect();
        out.records.insert(r.id, r);
    }
    for (parent, list) in &doc.order {
        out.order
            .insert(parent.as_ref().map(new), list.iter().map(new).collect());
    }
    out
}

/// The records of a document in the order of a text.
fn in_order(doc: &Document, of: Option<RecordId>, out: &mut Vec<RecordId>) {
    for id in doc.children(of) {
        out.push(*id);
        in_order(doc, Some(*id), out);
    }
}

/// The built document is that of the text, but for the ids of its records.
#[track_caller]
fn same(built: Builder, text: &str) {
    let built = built.for_file("model").finish_with(catalog());
    let built = built.unwrap_or_else(|d| panic!("{d:#?}"));
    built.check().unwrap();
    let read = bare_with("model", text, catalog());
    let errors: Vec<&Diag> = read
        .diags
        .iter()
        .filter(|d| d.code.starts_with('E'))
        .collect();
    assert!(errors.is_empty(), "{text}\n{errors:#?}");
    let (mut a, mut b) = (Vec::new(), Vec::new());
    in_order(&built, None, &mut a);
    in_order(&read.doc, None, &mut b);
    let print = |d: &Document| print_with(d, "model.oil", catalog()).base.text;
    assert_eq!(
        a.len(),
        b.len(),
        "{}\n---\n{}",
        print(&built),
        print(&read.doc)
    );
    let ids = a.into_iter().zip(b).collect();
    let built = relabelled(&built, &ids);
    assert_eq!(print(&built), print(&read.doc));
    assert_eq!(built, read.doc);
}

/// The part of a model before a line that begins with `end`.
fn head(name: &str, end: &str) -> String {
    let text = model(name);
    let i = text
        .find(&format!("\n{end}"))
        .unwrap_or_else(|| panic!("no {end}"));
    text[..i + 1].to_string()
}

// ---- The models ----

/// 9.6, all of it, as 9.9 builds it.
#[test]
fn starter() {
    let mut b = Builder::new();
    b.block("document")
        .set("units", "metric")
        .set("module", word("metric"))
        .set("rules", "irc")
        .set("catalog", 1)
        .set("title", string("Starter house"))
        .note("Starter house: one storey and a loft under a gable roof.");
    let ground = b.block("level").name("ground").at(0).id();
    let loft = b.block("level").name("loft").at(m(2.7)).id();
    let top = elev(loft) + cm(90.0);
    let shell = b
        .block("wall")
        .name("shell")
        .on(ground)
        .along(rect(m(8.0), m(6.0)))
        .set("top", top.clone())
        .id();
    b.block("floor").name("slab").on(ground);
    b.block("floor").name("deck").on(loft);
    let attic = b
        .block("roof")
        .name("attic")
        .on(shell)
        .set("shape", word("gable"))
        .set("pitch", ratio(9, 12))
        .set("overhang", cm(45.0))
        .id();
    b.block("door")
        .name("front")
        .in_(face(shell, "south"))
        .at(center());
    b.block("window").in_(face(shell, "south")).at(left(m(1.0)));
    b.block("window")
        .in_(face(shell, "south"))
        .at(right(m(1.0)));
    // "Any expression can also be given as source text."
    b.block("window")
        .in_(face(shell, "north"))
        .at(center())
        .set("width", "1.8m");
    b.block("window").in_("shell.east").at("center");
    b.block("window")
        .in_(face(shell, "west"))
        .at(center())
        .set("sill", top)
        .set("width", cm(90.0))
        .set("height", m(1.1));
    b.block("skylight")
        .in_(face(attic, "south"))
        .at(tuple([m(5.5), pct(55.0)]));
    b.block("stair")
        .name("up")
        .from_to(ground, loft)
        .at(vec2(m(2.0), m(3.0)))
        .facing(word("east"));
    b.block("space")
        .name("living")
        .on(ground)
        .at(vec2(m(4.0), m(1.5)));
    b.block("space").name("sleeping").on(loft).at("(1m, 3m)");
    same(b, &model("starter"));
}

/// 9.7, up to the dormer: feet and inches, `let`, `defaults`, wings and joined roofs.
#[test]
fn tudor() {
    let mut b = Builder::new();
    b.block("document")
        .set("units", "imperial")
        .set("module", "imperial")
        .set("round", "1/16in")
        .set("rules", "irc")
        .set("catalog", 1);
    let first = b.block("level").name("first").at(0).id();
    let second = b.block("level").name("second").at("9ft 6in").id();
    let plate = b.let_("plate", "second + 8ft 6in").id();
    b.defaults("wall")
        .set("thickness", inch(8.0))
        .set("material", "stucco");
    b.defaults("roof")
        .set("thickness", inch(10.0))
        .set("overhang", ft(1.0))
        .set("material", word("slate"));
    let main = b
        .block("wall")
        .name("main")
        .on(first)
        .along(rect(ft(34.0), ft(26.0)))
        .set("top", plate)
        .id();
    b.block("floor").name("slab").on(first);
    b.block("floor").name("f2").on(second);
    let big = b
        .block("roof")
        .name("big")
        .on(main)
        .set("shape", "gable")
        .set("pitch", ratio(10, 12))
        .set("ridge_dir", "east")
        .id();
    let bay_ = b
        .block("wall")
        .name("bay")
        .on(first)
        .along(wing(face(main, "south"), left(ft(6.0)), ft(14.0), ft(4.0)))
        .set("top", plate)
        .note("Front cross gable: 14 ft wide, 4 ft proud, its ridge below the main ridge.")
        .id();
    b.block("roof")
        .name("front")
        .on(bay_)
        .joins(big)
        .set("shape", "gable")
        .set("pitch", "12:12")
        .set("ridge_dir", "north");
    b.block("door")
        .name("entry")
        .in_(face(bay_, "outer"))
        .at(center())
        .set("width", ft(3.0))
        .set("height", "6ft 8in")
        .set("tags", list([string("egress")]));
    b.block("window")
        .in_(face(bay_, "outer"))
        .at(center())
        .set("sill", "second + 2ft 6in")
        .set("width", "3ft")
        .set("height", "4ft 6in");
    same(b, &head("tudor", "dormer"));
}

/// 9.8, up to the stone core: the site, a stair between two blocks that stand on each other's points, and a loop.
#[test]
fn fallingwater() {
    let mut b = Builder::new();
    b.block("document")
        .set("units", "metric")
        .set("module", "metric")
        .set("rules", "irc")
        .set("catalog", 1);
    let stream = b
        .block("level")
        .name("stream")
        .at(m(-4.2))
        .set("storey", false)
        .id();
    let living = b.block("level").name("living").at(0).id();
    let second = b.block("level").name("second").at(m(3.1)).id();
    b.block("level").name("third").at(m(5.9));
    let ochre = b
        .block("material")
        .name("ochre")
        .set("color", "#E3C690")
        .set("hatch", "concrete")
        .id();
    let rubble = b
        .block("material")
        .name("rubble")
        .set("color", "#8A8378")
        .set("hatch", "rubble")
        .id();
    b.block("material").name("cherokee").set("color", "#8B2E1E");
    let slab_t = b.let_("slab_t", cm(40.0)).id();
    b.defaults("floor")
        .set("thickness", slab_t)
        .set("material", ochre)
        .set("rules", "none")
        .note("The parapets are 85 cm, lower than a modern guard: the trays opt out of the guard rule, and the report says so.");
    b.defaults("parapet")
        .set("height", cm(85.0))
        .set("thickness", cm(18.0))
        .set("material", ochre);
    b.defaults("terrain").set("material", rubble);

    let ledge = b
        .block("terrain")
        .name("ledge")
        .at(vec2(m(-4.0), m(2.0)))
        .set("outline", rect(m(20.0), m(14.0)))
        .set("top", elev(living) - slab_t.into())
        .note("The site. Each mass is placed by its corner. A later mass yields to an earlier one, water to rock, all of it to the house.")
        .id();
    b.block("terrain")
        .name("cliff")
        .at(vec2(m(16.0), m(6.0)))
        .set("outline", rect(m(8.0), m(12.0)))
        .set("top", elev(second) + m(1.2));
    b.block("terrain")
        .name("bed")
        .at(vec2(m(-8.0), m(-8.0)))
        .set("outline", rect(m(30.0), m(24.0)))
        .set("top", elev(stream) - cm(50.0));
    b.block("water")
        .name("run")
        .at(vec2(m(-8.0), m(-8.0)))
        .set("outline", rect(m(30.0), m(9.0)))
        .set("top", stream)
        .set("depth", cm(50.0));

    let tray = b
        .block("floor")
        .name("tray1")
        .on(living)
        .at(vec2(m(-1.0), m(-5.0)))
        .set("outline", rect(m(15.0), m(10.0)))
        .note("First tray: bears on the ledge and cantilevers over the stream. Everything on it is measured from its corner.")
        .id();
    b.block("parapet")
        .name("rim1")
        .on(tray)
        .set("edges", list([word("west"), word("south"), word("east")]));
    // The stair names a block that comes after it, by its name.
    let plunge = b
        .block("stair")
        .name("plunge")
        .from_to("plinth.top", living)
        .on(tray)
        .at("(6.6m, 6m)")
        .facing("north")
        .set("pin", "top")
        .set("support", "hung")
        .set("riser_style", "open")
        .set("width", m(1.1))
        .set("railing", "none")
        .set("well_guard", "none")
        .set("rules", "none")
        .note("Hatch and hung stair from the living room down to a plinth in the stream.")
        .id();
    let foot_ = face(plunge, "foot");
    b.block("box")
        .name("plinth")
        .on("bed")
        .at(foot_.clone() - vec2(cm(80.0), m(1.2)))
        .set("size", tuple([m(1.6), m(1.4), cm(90.0)]))
        .set("material", ochre);
    let loop_ = b
        .for_("i", range(0, 4))
        .note("Bolsters under the tray, two on each side of the stair, measured from its foot so the lane it hangs in cannot close.")
        .id();
    b.body(loop_, |b| {
        let i = Expr::from(loop_);
        b.block("extrude")
            .name("bolster")
            .against(face(ledge, "south"))
            .at(from(foot_, (i - 1.5.into()) * m(3.6)))
            .under(tray)
            .set("axis", "across")
            .set("length", cm(80.0))
            .set("material", ochre)
            .set(
                "profile",
                "poly((0, 0), (3.6m, 0), (3.6m, -40cm), (2.4m, -40cm), (2.4m, -80cm), (1.2m, -80cm), (1.2m, -1.2m), (0, -1.2m))",
            );
    });
    same(b, &head("fallingwater", "// Stone core"));
}

// ---- Every statement ----

#[test]
fn every_statement_of_the_language() {
    let mut b = Builder::new();
    let twice = b.function("twice", &["x"], "x * 2").id();
    let size = b
        .param("size", "Length(1m..4m)")
        .default(m(2.0))
        .set("step", cm(10.0))
        .id();
    let pane = b.define("pane").host("wall").class("window").id();
    b.body(pane, |b| {
        let wide = b.param("width", "Length").default(m(1.0)).id();
        b.param("height", "Length").default("self.width * 1.5");
        b.param("hand", "left | right")
            .default("left")
            .set("handed", true);
        b.let_("deep", "min(host.thickness, 12cm)");
        b.section("void");
        b.block("box")
            .name("leaf")
            .set("size", tuple([wide.into(), cm(3.0), host("thickness")]));
        b.require("width <= 2 * height", "too wide");
    });
    b.defaults("pane").set("hand", "right");
    let w = b
        .block("wall")
        .name("w")
        .from_to("(0, 0)", "(4m, 0)")
        .set("thickness", apply(twice, [m(0.1)]))
        .id();
    b.block("pane")
        .name("p")
        .in_(face(w, "e0"))
        .set("hand", "left")
        .set("width", size);
    let cond = b.if_("size > 2m").id();
    b.body(cond, |b| {
        b.block("box").name("one");
    });
    let other = b.else_(cond).id();
    b.body(other, |b| {
        let g = b.block("group").name("g").at("(1m, 0)").id();
        b.body(g, |b| {
            b.block("box").name("two").note("Two\nlines.");
        });
    });
    b.block("box").on("g.two").rotated(deg(30.0));
    same(
        b,
        "\
let twice(x) = x * 2
param size: Length(1m..4m) = 2m { step: 10cm }
define pane in wall as window {
  param width: Length = 1m
  param height: Length = self.width * 1.5
  param hand: left | right = left { handed: true }
  let deep = min(host.thickness, 12cm)
  void {}
  box leaf { size: (width, 3cm, host.thickness) }
  require width <= 2 * height, \"too wide\"
}
defaults pane { hand: right }
wall w from (0, 0) to (4m, 0) { thickness: twice(0.1m) }
pane p in w.e0 { hand: left, width: size }
if size > 2m {
  box one
} else {
  group g at (1m, 0) {
    // Two
    // lines.
    box two
  }
}
box on g.two rotated 30deg
",
    );
}

#[test]
fn every_clause_has_a_method() {
    let mut b = Builder::new();
    let f = b.block("floor").name("f").id();
    let r = b.block("roof").name("r").id();
    let w = b.block("wall").name("w").along(rect(m(4.0), m(4.0))).id();
    b.block("roof").on(w).joins(r);
    b.block("chimney")
        .against(face(w, "north"))
        .at(center())
        .through(list([f.into(), r.into()]));
    b.block("wall")
        .along(polyline([vec2(0.into(), 0.into()), vec2(m(1.0), 0.into())]))
        .under(r);
    b.block("stair")
        .within(rect(m(1.0), m(2.0)))
        .facing(word("north"));
    b.block("schedule").of("class(door)");
    same(
        b,
        "\
floor f
roof r
wall w along rect(4m, 4m)
roof on w joins r
chimney against w.north at center through f, r
wall along polyline((0, 0), (1m, 0)) under r
stair within rect(1m, 2m) facing north
schedule of class(door)
",
    );
}

// ---- The checks ----

fn errors(b: Builder) -> Vec<(&'static str, Option<RecordId>, Option<String>)> {
    let found = b.finish_with(catalog()).expect_err("no error");
    let one = |d: Diag| {
        let field = d.at.as_ref().and_then(|at| at.field.as_ref());
        let field = field.map(|f| f.to_string());
        (d.code, d.at.map(|at| at.record), field)
    };
    let found = found.into_iter().filter(|d| d.code.starts_with('E'));
    found.map(one).collect()
}

/// "The same static checks as a text import."
#[test]
fn finish_checks_what_a_text_import_checks() {
    let one = |make: &dyn Fn(&mut Builder)| {
        let mut b = Builder::new();
        make(&mut b);
        errors(b)
    };
    let field = |code, n, key: &str| vec![(code, Some(RecordId(n)), Some(key.to_string()))];
    let whole = |code, n| vec![(code, Some(RecordId(n)), None)];
    for (got, want) in [
        (
            one(&|b| drop(b.block("chimney").set("width", 3))),
            field(codes::E_UNIT_MISSING, 1, "width"),
        ),
        (
            one(&|b| drop(b.block("chimney").set("width", "3m +"))),
            field(codes::E_PARSE, 1, "width"),
        ),
        (
            one(&|b| drop(b.block("chimney").set("width", m(f64::NAN)))),
            field(codes::E_NAME_UNKNOWN, 1, "width"),
        ),
        (
            one(&|b| drop(b.block("chimney").on("nothing"))),
            field(codes::E_NAME_UNKNOWN, 1, "on"),
        ),
        (
            one(&|b| drop(b.block("chimny"))),
            whole(codes::E_KIND_UNKNOWN, 1),
        ),
        (
            one(&|b| drop(b.block("chimney").set("width", m(1.0)).set("width", m(2.0)))),
            field(codes::E_PARAM_BOTH, 1, "width"),
        ),
        (
            one(&|b| drop(b.block("box").name("at"))),
            whole(codes::E_PARSE, 1),
        ),
        (one(&|b| drop(b.let_("a b", 1))), whole(codes::E_PARSE, 1)),
        (
            one(&|b| drop(b.param("p", "List<"))),
            field(codes::E_PARSE, 1, "type"),
        ),
    ] {
        assert_eq!(got.first(), want.first(), "{got:?}");
        assert_eq!(got.len(), 1, "{got:?}");
    }
    // Two of one name.
    let twice = one(&|b| {
        b.block("box").name("a");
        b.block("box").name("a");
    });
    assert_eq!(twice[0].0, codes::E_NAME_DUP);
}

#[test]
fn statements_stand_where_the_language_has_them() {
    for word in ["box", "wall"] {
        let mut b = Builder::new();
        let outer = b.block(word).id();
        b.body(outer, |b| drop(b.block("box")));
        assert_eq!(errors(b), [(codes::E_NEST, Some(RecordId(2)), None)]);
    }
    let mut b = Builder::new();
    b.section("void");
    assert_eq!(errors(b), [(codes::E_NEST, Some(RecordId(1)), None)]);
    let mut b = Builder::new();
    let g = b.block("group").id();
    b.else_(g);
    assert_eq!(errors(b), [(codes::E_NEST, Some(RecordId(2)), None)]);
    let mut b = Builder::new();
    let i = b.if_("1 < 2").id();
    b.else_(i);
    b.else_(i);
    assert_eq!(errors(b), [(codes::E_PARSE, Some(RecordId(3)), None)]);
}

#[test]
fn a_warning_does_not_refuse_the_document() {
    let mut b = Builder::new();
    b.block("chimney").set("odd", 1);
    let doc = b.finish_with(catalog()).unwrap();
    let found = orbit_core::lang::check(&doc, catalog());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].code, codes::W_PARAM_UNKNOWN);
}

/// "References are record ids, exactly as in the stored document."
#[test]
fn the_ids_given_out_are_those_of_the_document() {
    let mut b = Builder::new();
    let level = b.block("level").name("g").at(0).id();
    let wall = b.block("wall").on(level).set("top", "g + 1m").id();
    let doc = b.finish_with(catalog()).unwrap();
    assert_eq!(
        doc.records.keys().copied().collect::<Vec<_>>(),
        [level, wall]
    );
    let field = |key: &str| {
        doc.records[&wall].fields[key]
            .value
            .clone()
            .unwrap()
            .0
            .to_string()
    };
    assert_eq!(field("on"), level.spelled());
    assert_eq!(field("top"), format!("{} + 1m", level.spelled()));
}

/// "The builder produces the same edit operations as the text importer": its insertions make the same document, also in
/// one that has blocks already.
#[test]
fn the_ops_build_the_document() {
    let make = |b: &mut Builder| {
        let g = b.block("group").name("g").id();
        b.body(g, |b| {
            let w = b.block("wall").name("w").id();
            b.block("box").on(w).note("On it.");
        });
        b.block("box").on("g.w");
    };
    let mut b = Builder::new().for_file("model");
    make(&mut b);
    let want = b.finish_with(catalog()).unwrap();
    let mut b = Builder::new().with_ids(Ids(0x700));
    make(&mut b);
    let mut doc = bare_with("model", "level l at 0\n", catalog()).doc;
    let level = doc.children(None)[0];
    let ops = b.ops_with(catalog(), &doc, None, Some(level)).unwrap();
    assert_eq!(ops.len(), 4);
    let done = edit(&mut doc, ops);
    assert_eq!(done.adjusted, []);
    let text = print_with(&doc, "model.oil", catalog()).base.text;
    let alone = print_with(&want, "model.oil", catalog()).base.text;
    let body = |t: &str| t.split_once('\n').unwrap().1.trim_start().to_string();
    assert!(body(&text).ends_with(&body(&alone)), "{text}\n---\n{alone}");
    assert!(doc.records.contains_key(&RecordId(0x700)));
}

/// Blocks for a document that has others mention these by id and by name, stand in its groups, and are of its kinds.
#[test]
fn the_ops_are_read_where_they_will_stand() {
    let text = "level l at 0\nwall old on l along rect(4m, 3m)\nlet h = 2m\n\ngroup g {\n  wall inner\n}\n\ndefine sash in wall {\n  param w: Length = 1m\n}\n\nbox last\n";
    let mut doc = bare_with("model", text, catalog()).doc;
    let find = |doc: &Document, name: &str| {
        let mut all = doc.records.values();
        all.find(|r| r.name.as_deref() == Some(name)).unwrap().id
    };
    let (level, old, g) = (find(&doc, "l"), find(&doc, "old"), find(&doc, "g"));
    let before = doc.clone();

    let mut b = Builder::new().with_ids(Ids(0x700));
    b.block("wall").name("w").on(level).set("height", "h * 2");
    b.block("sash").in_("old.south").set("w", m(2.0));
    b.body(g, |b| {
        b.block("box").on("inner");
        b.block("box").on("w");
    });
    let ops = b.ops_with(catalog(), &doc, None, Some(old)).unwrap();
    assert_eq!(edit(&mut doc, ops).adjusted, []);
    let want = "level l at 0\nwall old on l along rect(4m, 3m)\nwall w on l { height: h * 2 }\nsash in old.south { w: 2m }\nlet h = 2m\n\ngroup g {\n  wall inner\n  box on inner\n  box on w\n}\n\ndefine sash in wall {\n  param w: Length = 1m\n}\n\nbox last\n";
    let printed = print_with(&doc, "model.oil", catalog()).base.text;
    let body = printed.split_once("\n\n").unwrap().1;
    // The blank lines are those of the printer; the statements and their order are what is compared.
    let lines = |t: &str| {
        let all = t.lines().filter(|l| !l.is_empty());
        all.map(str::to_string).collect::<Vec<_>>()
    };
    assert_eq!(lines(body), lines(want));
    for r in before.records.values() {
        assert_eq!(doc.records[&r.id], *r, "what was there is as it was");
    }

    // Into a group, at its front.
    let mut b = Builder::new().with_ids(Ids(0x800));
    b.block("box").name("first");
    b.block("box").name("second");
    let ops = b.ops_with(catalog(), &doc, Some(g), None).unwrap();
    edit(&mut doc, ops);
    assert_eq!(
        doc.children(Some(g))[..2],
        [RecordId(0x800), RecordId(0x801)]
    );
}

#[test]
fn ops_that_do_not_fit_the_document_are_refused() {
    let mut doc = bare_with("model", "wall old\ngroup g {}\nbox on nothing\n", catalog()).doc;
    let (old, g) = (doc.children(None)[0], doc.children(None)[1]);
    let refused = |doc: &Document, parent, make: &dyn Fn(&mut Builder)| {
        let mut b = Builder::new().with_ids(Ids(0x700));
        make(&mut b);
        let found = b.ops_with(catalog(), doc, parent, None).unwrap_err();
        found.iter().map(|d| d.code).collect::<Vec<_>>()
    };
    let block = |b: &mut Builder| drop(b.block("box").id());
    // The mistake that the document has itself does not count.
    let mut b = Builder::new().with_ids(Ids(0x700));
    block(&mut b);
    assert_eq!(b.ops_with(catalog(), &doc, None, None).unwrap().len(), 1);

    let named = |b: &mut Builder| drop(b.block("box").name("old").id());
    assert!(refused(&doc, None, &named).contains(&codes::E_NAME_DUP));
    let unknown = |b: &mut Builder| drop(b.block("box").on("older").id());
    assert_eq!(refused(&doc, None, &unknown), [codes::E_NAME_UNKNOWN]);
    // Only what holds statements takes one, and only if it is there.
    assert_eq!(refused(&doc, Some(old), &block), [codes::E_NEST]);
    assert_eq!(refused(&doc, Some(RecordId(5)), &block), [codes::E_NEST]);
    let on_old = |b: &mut Builder| drop(b.block("box").on(old).id());
    edit(&mut doc, vec![Op::Delete { id: old }, Op::Delete { id: g }]);
    assert_eq!(refused(&doc, None, &on_old), [codes::E_REF_DANGLING]);
    assert_eq!(refused(&doc, Some(g), &block), [codes::E_NEST]);

    // Ids that are taken, by the document and by another block.
    let mut b = Builder::new();
    let first = b.block("box").id();
    let doc = b.finish_with(catalog()).unwrap();
    let mut b = Builder::new();
    b.block("wall");
    let found = b.ops_with(catalog(), &doc, None, Some(first)).unwrap_err();
    assert_eq!((found.len(), found[0].code), (1, codes::E_PATCH));
    struct Same;
    impl IdSource for Same {
        fn next(&mut self) -> u128 {
            7
        }
    }
    let mut b = Builder::new().with_ids(Same);
    b.block("wall");
    b.block("wall");
    assert_eq!(errors(b), [(codes::E_PATCH, Some(RecordId(7)), None)]);
}

/// With the kinds of the program itself, which know the language's own statements at least.
#[test]
fn finish_uses_the_kinds_of_the_program() {
    let mut b = Builder::new();
    let a = b.let_("a", m(1.0)).id();
    b.let_("b", Expr::from(a) * 2.0);
    let doc = b.finish().unwrap();
    assert_eq!(doc.records.len(), 2);
    assert_eq!(Builder::new().finish().unwrap().records.len(), 0);
}
