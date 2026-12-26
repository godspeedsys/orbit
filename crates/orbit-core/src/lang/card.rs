//! Work package: Language. Implements the schema card, `orbit schema --card` (9.5).
//!
//! A card is what a person or a model reads before writing a block: "a one-page reference (statement form, relation words,
//! kinds with their most-used parameters, literals) sized for a prompt" for the whole language, and for one kind or class
//! its parameters with their types, defaults, ranges and choices, what other blocks may read of it, and an example. All of
//! it but the examples and the page on the language is made from the catalogue, so it cannot be out of date. The parameters
//! are written as a definition declares them (9.2): `width: Length(40cm..2.4m) = 90cm { step: 5cm }`.

use crate::diag::Severity;
use crate::doc::{keys, Document, Record, RecordKind};
use crate::ids::{KindRef, RecordId, Sym};
use crate::kinds::{AnchorClass, AnchorName, CapMode, Catalog, DefaultSpec, KindSchema, ParamSpec};
use crate::lang::bare::bare_with;
use crate::lang::expr::names::{text_of, Names};
use crate::lang::expr::parse::{relation, RELATIONS};
use crate::lang::expr::text::{expr_text, pieces, read_id, spell};
use crate::types::Type;
use crate::value::Value;

/// The widest line of a card.
const WIDTH: usize = 100;

/// How many parameters of a kind the one-page card shows besides its clauses.
const MOST_USED: usize = 6;

// ---- Types and values as an author writes them ----

/// A type in the words of 9.2.
pub fn type_text(t: &Type) -> String {
    let words = |w: &[Sym]| w.join(" | ");
    let plain = match t {
        Type::Enum(w) => return words(w),
        Type::Or(t, w) if w.is_empty() => return type_text(t),
        Type::Or(t, w) => return format!("{} | {}", type_text(t), words(w)),
        Type::List(t) => return format!("List<{}>", type_text(t)),
        Type::Tuple(v) => {
            let items: Vec<String> = v.iter().map(type_text).collect();
            return format!("({})", items.join(", "));
        }
        Type::Record(v) if v.is_empty() => "{ … }",
        Type::Record(v) => {
            let items: Vec<String> = v
                .iter()
                .map(|(k, t)| format!("{k}: {}", type_text(t)))
                .collect();
            return format!("{{ {} }}", items.join(", "));
        }
        Type::Block(Some(KindRef::Builtin(k))) => return format!("Block({k})"),
        Type::Block(_) => "Block",
        Type::Number => "Number",
        Type::Int => "Int",
        Type::Bool => "Bool",
        Type::Text => "Text",
        Type::Color => "Color",
        Type::Percent => "Percent",
        Type::Ratio => "Ratio",
        Type::Length => "Length",
        Type::Area => "Area",
        Type::Elev => "Elev",
        Type::Height => "Height",
        Type::Angle => "Angle",
        Type::Slope => "Slope",
        Type::Scale => "Scale",
        Type::Dir => "Dir",
        // An offset is written as a tuple of lengths, and has no other name.
        Type::Vec => "(x, y, z)",
        Type::Point => "Point",
        Type::Path => "Path",
        Type::Plane => "Plane",
        Type::Shape => "Shape",
        Type::Pos => "Pos",
        Type::Asset => "Asset",
        Type::Label => "Label",
        Type::Level => "Level",
        Type::Anchor(AnchorClass::Face) => "Face",
        Type::Anchor(AnchorClass::Edge) => "Edge",
        Type::Anchor(AnchorClass::Point) => "Point",
        Type::Material => "Material",
        Type::Selector => "Selector",
        Type::Range => "a..b",
    };
    plain.into()
}

/// Without the noise of a computation in the last digits.
fn decimal(x: f64) -> String {
    let x = libm::round(x * 1e6) / 1e6;
    format!("{}", if x == 0.0 { 0.0 } else { x })
}

/// A length as a designer writes it: `2.4m`, `90cm`, `6mm`.
fn metric(x: f64) -> String {
    let whole = |x: f64| (x - libm::round(x)).abs() < 1e-6;
    match x.abs() {
        0.0 => "0".into(),
        a if a >= 1.0 => format!("{}m", decimal(x)),
        a if a >= 0.01 && whole(x * 100.0) => format!("{}cm", decimal(x * 100.0)),
        _ => format!("{}mm", decimal(x * 1000.0)),
    }
}

/// `6ft 8in`, `1/2in`; metric for what is no multiple of 1/16 in.
fn imperial(x: f64) -> String {
    let parts = libm::round(x.abs() / 0.0254 * 16.0);
    if parts == 0.0 || (parts * 0.0254 / 16.0 - x.abs()).abs() > 1e-9 || parts > 1e9 {
        return metric(x);
    }
    let parts = parts as u64;
    let (feet, inches, sixteenths) = (parts / 192, parts % 192 / 16, parts % 16);
    let mut out = Vec::new();
    if feet > 0 {
        out.push(format!("{feet}ft"));
    }
    let low = 1u64 << sixteenths.trailing_zeros().min(4);
    match (inches, sixteenths) {
        (0, 0) => {}
        (n, 0) => out.push(format!("{n}in")),
        (0, s) => out.push(format!("{}/{}in", s / low, 16 / low)),
        (n, s) => out.push(format!("{n} {}/{}in", s / low, 16 / low)),
    }
    let sign = if x < 0.0 { "-" } else { "" };
    format!("{sign}{}", out.join(" "))
}

/// A value of a schema as a literal of the language.
pub fn value_text(v: &Value) -> String {
    written(v, &metric)
}

fn written(v: &Value, length: &dyn Fn(f64) -> String) -> String {
    let lit = |v: &Value| {
        expr_text(&crate::expr::Expr {
            node: crate::expr::Node::Lit(v.clone()),
            tokens: (0, 0),
        })
    };
    let per = |x: f64| decimal(x);
    match v {
        Value::Length(x) | Value::Elev(x) => length(*x),
        Value::Area(x) => format!("{} m²", decimal(*x)),
        Value::Slope(x) => format!("{}:12", per(x * 12.0)),
        Value::Scale(x) if *x > 0.0 => format!("1:{}", per(1.0 / x)),
        Value::Number(x) => decimal(*x),
        Value::Vec(v, n) => {
            let all = [v.x, v.y, v.z];
            let items: Vec<String> = all.iter().take(*n as usize).map(|x| length(*x)).collect();
            format!("({})", items.join(", "))
        }
        Value::List(items) => {
            let items: Vec<String> = items.iter().map(|v| written(v, length)).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Int(_)
        | Value::Bool(_)
        | Value::Color(_)
        | Value::Text(_)
        | Value::Percent(_)
        | Value::Ratio(..)
        | Value::Angle(_)
        | Value::Word(_) => lit(v),
        // No parameter has a default or a bound of another type.
        _ => "…".into(),
    }
}

fn takes_auto(t: &Type) -> bool {
    matches!(t, Type::Or(_, w) | Type::Enum(w) if w.iter().any(|w| &**w == "auto"))
}

/// A parameter as a definition declares it, with what its schema says of it behind `//`.
fn param_line(p: &ParamSpec, class: bool) -> String {
    let mut out = format!("{}: {}", p.name, type_text(&p.ty));
    if let Some((a, b)) = &p.hard {
        out += &format!("({}..{})", value_text(a), value_text(b));
    }
    match &p.default {
        DefaultSpec::Required => {}
        DefaultSpec::Value(v) => out += &format!(" = {}", value_text(v)),
        DefaultSpec::Module {
            metric,
            imperial: other,
        } => out += &format!(" = {} [{}]", value_text(metric), written(other, &imperial)),
        DefaultSpec::Expr(text) => out += &format!(" = {text}"),
        // The word is written only where the type has it.
        DefaultSpec::Auto if takes_auto(&p.ty) => out += " = auto",
        DefaultSpec::Auto => {}
    }
    let mut more = Vec::new();
    if let Some((a, b)) = &p.soft {
        more.push(format!("soft: ({}, {})", value_text(a), value_text(b)));
    }
    if let Some(v) = &p.step {
        more.push(format!("step: {}", value_text(v)));
    }
    if let Some(v) = &p.choices {
        let all: Vec<String> = v.iter().map(value_text).collect();
        more.push(format!("choices: [{}]", all.join(", ")));
        if p.any {
            more.push("any: true".into());
        }
    }
    if !more.is_empty() {
        out += &format!(" {{ {} }}", more.join(", "));
    }
    let mut said: Vec<&str> = Vec::new();
    if p.default == DefaultSpec::Required {
        said.push("required");
    }
    if class {
        said.push("of the class");
    }
    if !p.doc.is_empty() {
        said.push(&p.doc);
    }
    if !said.is_empty() {
        out += &format!("  // {}", said.join("; "));
    }
    out
}

// ---- Lines ----

struct Page(String);

impl Page {
    fn line(&mut self, text: &str) {
        self.0.push_str(text.trim_end());
        self.0.push('\n');
    }

    /// Items one behind the other, in lines that begin with `head` and then with as much white space.
    fn flow(&mut self, head: &str, items: &[String], between: &str) {
        let by = " ".repeat(head.chars().count());
        let mut line = head.to_string();
        let mut empty = true;
        for (i, item) in items.iter().enumerate() {
            let last = i + 1 == items.len();
            let item = format!("{item}{}", if last { "" } else { between });
            let long = line.chars().count() + item.trim_end().chars().count() > WIDTH;
            if long && !empty {
                self.line(&line);
                line = by.clone();
            }
            line += &item;
            empty = false;
        }
        self.line(&line);
    }

    fn list(&mut self, head: &str, items: Vec<String>) {
        if items.is_empty() {
            return;
        }
        self.line("");
        self.line(head);
        for i in items {
            self.line(&format!("  {i}"));
        }
    }

    fn example(&mut self, text: Option<String>) {
        if let Some(text) = text {
            self.list("Example", text.lines().map(String::from).collect());
        }
    }
}

// ---- One kind ----

/// The parameters of a kind: its own, then those of its class.
fn params<'c>(catalog: &'c Catalog, schema: &'c KindSchema) -> Vec<(&'c ParamSpec, bool)> {
    let class = catalog.class_params.get(&schema.class);
    let more = class.map_or(&[][..], |c| &c.params);
    let own = |p: &ParamSpec| schema.params.iter().any(|q| q.name == p.name);
    // The parameters of the class are merged in when a kind is registered (2.3).
    let merged = |p: &ParamSpec| more.iter().any(|q| q == p);
    let first = schema.params.iter().map(|p| (p, merged(p)));
    let rest = more.iter().filter(|p| !own(p)).map(|p| (p, true));
    first.chain(rest).collect()
}

fn is_clause(name: &str) -> bool {
    relation(name).is_some()
}

/// Where a block of a kind stands: the clauses that every placed block has (4.2, 4.3).
fn placement(catalog: &Catalog, schema: &KindSchema) -> Vec<&'static str> {
    if !schema.flags.physical {
        return Vec::new();
    }
    let class = catalog.classes.get(&schema.class);
    let hosted = class.is_some_and(|c| !c.hosts_in.is_empty());
    if hosted || schema.params.iter().any(|p| &*p.name == "in") {
        vec!["in", "at"]
    } else {
        vec!["on", "against", "at", "facing", "rotated"]
    }
}

/// `wall [name] [on …] [along …] { key: value, … }`, the clauses in the order of the grammar.
fn form(kind: &str, clauses: &[&str]) -> String {
    let mut parts = vec![kind.to_string(), "[name]".into()];
    let has = |w: &str| clauses.contains(&w);
    for (word, _) in RELATIONS {
        match *word {
            "from" if has("from") && has("to") => parts.push("[from … to …]".into()),
            "from" | "to" => {}
            w if has(w) => parts.push(format!("[{w} …]")),
            _ => {}
        }
    }
    parts.push("{ key: value, … }".into());
    parts.join(" ")
}

const NOTATION: &str =
    "Parameters, `key: Type(range) = default [imperial default]`; one without a default is worked out";

/// What the engine reads of every block that is built (2.3).
const COMMON: &str = "As all that is built: `material`, `materials`, `through`, `under`, `cut_by`, `fuse`, `clear`, \
                      `tags`, `rules`, `hidden`, `mark`";

fn kind_card(catalog: &Catalog, schema: &KindSchema) -> String {
    let mut page = Page(String::new());
    let class = match schema.class == schema.name {
        true => String::new(),
        false => format!(", a kind of the class {}", schema.class),
    };
    page.line(&format!("{}{class}", schema.name));
    let all = params(catalog, schema);
    let mut clauses = placement(catalog, schema);
    let own = all.iter().map(|(p, _)| &*p.name).filter(|n| is_clause(n));
    clauses.extend(own);
    page.line(&format!("  {}", form(&schema.name, &clauses)));
    let class = catalog.classes.get(&schema.class);
    if let Some(c) = class.filter(|c| !c.hosts_in.is_empty()) {
        let hosts = c.hosts_in.join(", ");
        page.line(&format!("  placed `in` a face of: {hosts}"));
    }

    let lines = |clause: bool| {
        let some = all.iter().filter(|(p, _)| is_clause(&p.name) == clause);
        some.map(|(p, class)| param_line(p, *class)).collect()
    };
    page.list("Clauses, which may also stand in the body", lines(true));
    page.list(NOTATION, lines(false));
    if schema.flags.physical {
        let top = match (&schema.auto_top, schema.under) {
            (Some(p), CapMode::Trim) => {
                format!("Left out, `{p}` reaches the cover above it, which trims it.")
            }
            (Some(p), CapMode::Resolve) => {
                format!("Left out, `{p}` ends level under the cover above it.")
            }
            (None, _) => String::new(),
        };
        page.line("");
        page.line(COMMON);
        if !top.is_empty() {
            page.line(&top);
        }
    }

    let outputs = schema.outputs.iter().map(|o| {
        let doc = if o.doc.is_empty() {
            String::new()
        } else {
            format!("  // {}", o.doc)
        };
        format!("{}: {}{doc}", o.name, type_text(&o.ty))
    });
    page.list("Others may read, as `name.key`", outputs.collect());
    let anchors = schema.anchors.iter().map(|a| {
        let name = match &a.name {
            AnchorName::Fixed(n) => n.to_string(),
            AnchorName::Indexed(n) => format!("{n}[i]"),
            AnchorName::PerEdge => {
                "one for each edge of its path: `south`, `east`, `north`, `west` of a `rect`".into()
            }
            AnchorName::PerEdgeInside => "the inner face at an edge: `south.inside`".into(),
        };
        let class = match a.class {
            AnchorClass::Face => "face",
            AnchorClass::Edge => "edge",
            AnchorClass::Point => "point",
        };
        let doc = if a.doc.is_empty() {
            String::new()
        } else {
            format!("  // {}", a.doc)
        };
        format!("{name} ({class}){doc}")
    });
    page.list("Anchors", anchors.collect());
    let roles: Vec<String> = schema.roles.iter().map(|r| r.name.to_string()).collect();
    if !roles.is_empty() {
        page.line("");
        page.flow("Roles, the keys of `materials`: ", &roles, ", ");
    }
    let made = schema.generates.iter().map(|(key, kind)| match kind {
        KindRef::Builtin(k) => format!("{key} ({k})"),
        KindRef::Defined(_) => key.to_string(),
    });
    let made: Vec<String> = made.collect();
    if !made.is_empty() {
        page.line("");
        page.flow("Makes, and `name.key` names: ", &made, ", ");
    }
    page.example(example(catalog, schema));
    page.0
}

// ---- Examples ----

/// A block of each kind of section 8 with what it stands on, in the words of the models of 9.6 to 9.8.
const EXAMPLES: &[(&str, &str)] = &[
    ("document", "document { units: metric, module: metric, rules: irc }"),
    ("level", "level loft at 2.7m"),
    ("material", "material ochre { color: #E3C690, hatch: concrete }"),
    ("wall", "level ground at 0\nwall shell on ground along rect(8m, 6m)"),
    ("floor", "level ground at 0\nwall shell on ground along rect(8m, 6m)\nfloor slab on ground"),
    ("parapet", "floor tray at (0, 0) { outline: rect(9m, 6m) }\nparapet rim on tray { edges: [west, south, east] }"),
    ("roof", "wall shell along rect(8m, 6m)\nroof top on shell { shape: gable, pitch: 9:12, overhang: 45cm }"),
    ("dormer", "wall shell along rect(8m, 6m)\nroof top on shell { shape: gable, pitch: 9:12 }\ndormer d in top.south at 4m { width: 1.5m, setback: 90cm, face: 1.2m }"),
    ("door", "wall shell along rect(8m, 6m)\ndoor front in shell.south at center { width: 90cm }"),
    ("window", "wall shell along rect(8m, 6m)\nwindow w in shell.south at left(1m) { width: 1.2m, height: 1.4m, sill: 90cm }"),
    ("opening", "wall shell along rect(8m, 6m)\nopening arch in shell.south at center { width: 1.5m, height: 2.4m }"),
    ("skylight", "wall shell along rect(8m, 6m)\nroof top on shell { shape: gable, pitch: 9:12 }\nskylight in top.south at (4m, 55%)"),
    ("stair", "level ground at 0\nlevel loft at 2.7m\nstair up from ground to loft at (2m, 3m) facing east"),
    ("railing", "floor deck at (0, 0) { outline: rect(9m, 6m) }\nrailing guard on deck along polyline((0, 0), (9m, 0))"),
    ("chimney", "level ground at 0\nchimney stack on ground at (4m, 5m) { width: 1.2m, depth: 80cm, top: 7m }"),
    ("column", "level ground at 0\ncolumn post on ground at (3m, 2m) { round: 30cm }"),
    ("beam", "wall a from (0, 0) to (0, 4m)\nwall b from (5m, 0) to (5m, 4m)\nbeam tie from a.e0 to b.e0 at center { section: (15cm, 30cm) }"),
    ("glazing", "level ground at 0\nglazing ribbon on ground along polyline((0, 0), (6m, 0)) { bays: 1.1m }"),
    ("box", "level ground at 0\nbox plinth on ground at (1m, 2m) { size: (1.6m, 1.4m, 90cm) }"),
    ("extrude", "level ground at 0\nextrude pier on ground at (4m, 2m) { profile: rect(1.2m, 80cm), height: 3m }"),
    ("solid", "solid cap at (1m, 1m) { shape: box(1m, 1m, 20cm) - cylinder(20cm, 20cm) }"),
    ("terrain", "level ground at 0\nterrain yard at (-4m, -4m) { outline: rect(20m, 16m), top: ground }"),
    ("water", "level ground at 0\nwater pool at (2m, 2m) { outline: rect(6m, 3m), top: ground, depth: 50cm }"),
    ("space", "level ground at 0\nwall shell on ground along rect(8m, 6m)\nspace living on ground at (4m, 3m)"),
    ("schedule", "schedule doors of class(door)"),
    ("plan", "level ground at 0\nplan of ground { scale: 1:50 }"),
    ("elevation", "elevation street facing south { scale: 1:100 }"),
];

/// A word that names no kind and no value.
const SAMPLE: &str = "sample";

/// The example of a kind: the one above, or for a kind that has none a block with all that is required of it. None when
/// neither is without a mistake in this catalogue.
fn example(catalog: &Catalog, schema: &KindSchema) -> Option<String> {
    let known = EXAMPLES.iter().find(|(k, _)| *k == &*schema.name);
    let class = catalog.classes.get(&schema.class);
    let host = class.and_then(|c| c.hosts_in.first()).map(|h| &**h);
    let required = params(catalog, schema).into_iter();
    let required = required.filter(|(p, _)| p.default == DefaultSpec::Required);
    let fields: Option<Vec<(String, String)>> = required
        .filter(|(p, _)| host.is_none() || &*p.name != "in")
        .map(|(p, _)| Some((p.name.to_string(), sample(p)?)))
        .collect();
    let made = fields.map(|f| made_up(&schema.name, host, &f));
    let good = |t: &String| {
        let b = bare_with("card", t, catalog);
        b.diags.iter().all(|d| d.severity != Severity::Error)
    };
    let known = known.map(|(_, t)| t.to_string()).filter(good);
    known.or_else(|| made.filter(good))
}

/// A block with these fields, and the wall or the roof that it is placed in.
fn made_up(kind: &str, host: Option<&str>, fields: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut head = format!("{kind} {SAMPLE}");
    if let Some(h) = host {
        out += "wall shell along rect(8m, 6m)\n";
        let face = match h {
            "roof" => {
                out += "roof top on shell { shape: gable }\n";
                "top.south"
            }
            _ => "shell.south",
        };
        head += &format!(" in {face} at center");
    }
    let clause = |k: &str| is_clause(k) && !matches!(k, "from" | "to");
    let ends: Vec<&String> = ["from", "to"]
        .iter()
        .filter_map(|k| fields.iter().find(|f| f.0 == *k).map(|f| &f.1))
        .collect();
    if let [a, b] = ends.as_slice() {
        head += &format!(" from {a} to {b}");
    }
    for (k, v) in fields
        .iter()
        .filter(|(k, _)| clause(k) && !(host.is_some() && k == "at"))
    {
        head += &format!(" {k} {v}");
    }
    let rest = fields
        .iter()
        .filter(|(k, _)| !is_clause(k) || ends.len() == 1 && !clause(k));
    let rest: Vec<String> = rest.map(|(k, v)| format!("{k}: {v}")).collect();
    if !rest.is_empty() {
        head += &format!(" {{ {} }}", rest.join(", "));
    }
    out + &head
}

/// Some value of a type inside its range.
fn sample(p: &ParamSpec) -> Option<String> {
    let one = p.choices.as_ref().and_then(|c| c.first());
    let low = p.soft.as_ref().or(p.hard.as_ref()).map(|(a, _)| a);
    if let Some(v) = one.or(low) {
        return Some(value_text(v));
    }
    if &*p.name == "to" && p.ty == Type::Point {
        return Some("(4m, 0)".into());
    }
    sample_of(&p.ty)
}

fn sample_of(t: &Type) -> Option<String> {
    let text = match t {
        Type::Number | Type::Int => "1",
        Type::Bool => "true",
        Type::Text => "\"text\"",
        Type::Color => "#B58B5A",
        Type::Percent => "50%",
        Type::Ratio | Type::Slope => "9:12",
        Type::Length | Type::Elev | Type::Height => "1m",
        Type::Angle => "30deg",
        Type::Scale => "1:50",
        Type::Dir => "north",
        Type::Vec => "(1m, 1m, 1m)",
        Type::Point => "(0, 0)",
        Type::Path => "rect(4m, 3m)",
        Type::Shape => "box(1m, 1m, 1m)",
        Type::Pos => "center",
        Type::Label => "south",
        Type::Material => "timber",
        Type::Selector => "all",
        Type::Enum(w) => return w.first().map(|w| w.to_string()),
        Type::Or(t, w) => {
            return sample_of(t).or_else(|| w.first().map(|w| w.to_string()));
        }
        Type::List(t) => return Some(format!("[{}]", sample_of(t)?)),
        Type::Tuple(v) => {
            let items: Option<Vec<String>> = v.iter().map(sample_of).collect();
            return Some(format!("({})", items?.join(", ")));
        }
        _ => return None,
    };
    Some(text.into())
}

// ---- One class ----

fn class_card(catalog: &Catalog, name: &str) -> Option<String> {
    let class = catalog.classes.get(name)?;
    let mut page = Page(String::new());
    page.line(&format!("{name}, a class of kinds"));
    page.line(&format!("  define my_{name} as {name} {{ … }}"));
    if !class.hosts_in.is_empty() {
        let hosts = class.hosts_in.join(", ");
        page.line(&format!("  placed `in` a face of: {hosts}"));
    }
    let contract = catalog.class_params.get(name);
    let contract = contract.map_or(&[][..], |c| &c.params);
    let lines = contract.iter().map(|p| param_line(p, false)).collect();
    page.list("Parameters that every kind of the class has", lines);
    let roles: Vec<String> = class.roles.iter().map(|r| r.to_string()).collect();
    if !roles.is_empty() {
        page.line("");
        page.flow(
            "Roles that a kind of the class must provide: ",
            &roles,
            ", ",
        );
    }
    let kinds = catalog.kinds.values().map(|k| k.schema());
    let kinds = kinds.filter(|s| &*s.class == name);
    let kinds: Vec<String> = kinds.map(|s| s.name.to_string()).collect();
    if !kinds.is_empty() {
        page.line("");
        page.flow("Kinds: ", &kinds, ", ");
    }
    Some(page.0)
}

// ---- A definition of a document ----

/// Its stored text with the names of the records in the place of their ids.
fn plain(names: &Names, text: &str) -> String {
    let all = pieces(text);
    let name = |(i, p): (usize, &crate::lang::expr::text::Piece)| {
        let id: RecordId = read_id(&p.text)?;
        let name = names.get(id)?.name.as_ref()?;
        Some((i, name.to_string()))
    };
    let with = all.iter().enumerate().filter_map(name).collect();
    spell(&all, &with, false)
}

fn definition_card(doc: &Document, def: &Record, catalog: &Catalog) -> String {
    let names = Names::new(doc);
    let name = def.name.as_deref().unwrap_or("");
    let mut page = Page(String::new());
    let class = text_of(def, keys::CLASS);
    let class_said = class.map_or(String::new(), |c| format!(", a kind of the class {c}"));
    page.line(&format!("{name}, defined in this file{class_said}"));
    let of_class = class.and_then(|c| catalog.classes.get(c));
    let hosts = match (text_of(def, keys::HOST), of_class) {
        (Some(h), _) => h.to_string(),
        (None, Some(c)) => c.hosts_in.join(", "),
        (None, None) => String::new(),
    };
    let clauses: &[&str] = match hosts.is_empty() {
        false => &["in", "at"],
        true => &["on", "against", "at", "facing", "rotated"],
    };
    page.line(&format!("  {}", form(name, clauses)));
    if !hosts.is_empty() {
        page.line(&format!("  placed `in` a face of: {hosts}"));
    }
    for line in def.note.iter().flat_map(|n| n.lines()) {
        page.line(&format!("  {line}"));
    }
    let own = names.children(Some(def.id));
    let own: Vec<&Record> = own.filter(|r| r.kind == RecordKind::Param).collect();
    let mut lines = Vec::new();
    for p in &own {
        let field = |key: &str| text_of(p, key).map(|t| plain(&names, t));
        let mut line = format!(
            "{}: {}",
            p.name.as_deref().unwrap_or("…"),
            field(keys::TYPE).unwrap_or_default()
        );
        if let Some(v) = field(keys::DEFAULT) {
            line += &format!(" = {v}");
        }
        let more = [keys::SOFT, keys::STEP, keys::CHOICES, keys::ANY];
        let more = more
            .iter()
            .filter_map(|k| Some(format!("{k}: {}", field(k)?)));
        let more: Vec<String> = more.collect();
        if !more.is_empty() {
            line += &format!(" {{ {} }}", more.join(", "));
        }
        let mut said = Vec::new();
        if text_of(p, keys::DEFAULT).is_none() {
            said.push("required".to_string());
        }
        said.extend(field(keys::DOC).map(|d| d.trim_matches('"').to_string()));
        said.extend(p.note.iter().map(|n| n.replace('\n', " ")));
        if !said.is_empty() {
            line += &format!("  // {}", said.join("; "));
        }
        lines.push(line);
    }
    let contract = class.and_then(|c| catalog.class_params.get(c));
    let declared = |p: &ParamSpec| own.iter().any(|r| r.name.as_ref() == Some(&p.name));
    let more = contract.map_or(&[][..], |c| &c.params).iter();
    let more = more.filter(|p| !declared(p) && !clauses.contains(&&*p.name));
    lines.extend(more.map(|p| param_line(p, true)));
    page.list(NOTATION, lines);
    let blocks = names
        .children(Some(def.id))
        .filter(|r| matches!(r.kind, RecordKind::Block(_)));
    let roles: Vec<String> = blocks
        .filter_map(|r| r.name.as_ref())
        .map(|n| n.to_string())
        .collect();
    if !roles.is_empty() {
        page.line("");
        page.flow("Roles, the keys of `materials`: ", &roles, ", ");
    }
    page.0
}

// ---- The language ----

/// What a prompt needs to know of the language, whatever the catalogue.
const LANGUAGE: &str = r#"
STATEMENTS, one to a line; `//` begins a comment
  kind [name] {clause} [{ key: value, key: value }]    a block; clauses and fields are the same thing
  let x = 3m                  let area(w, d) = w * d   a value, a function
  param w: Length(1m..9m) = 4m { step: 10cm }          an input of the file, or of a kind in its `define`
  group g at (2m, 0) rotated 30deg { … }               blocks with a frame of their own; `g.w` names one
  for i in 0..4 { … }         if c { … } else { … }    a loop, a choice; in expressions `if c then a else b`
  defaults wall { thickness: 20cm }                    parameters of every wall below in this body
  define niche in wall as opening { param … }          a kind of your own
  require span <= 6m, "too wide"                       a rule of the author's
  Only the file, `group`, `define`, `for` and `if` hold statements: a window stands beside its wall.

RELATIONS, as clauses or as fields
  on B          stands on B, at its top          in B.south      placed in a face: doors, windows
  against F     touches a face from outside      at (x, y)       where: across and forward in B's frame
  along path    a wall, a railing                at center       on a face: center, left(d), right(d), bay(i)
  from A to B   between two points or levels     facing east     a compass word or toward(p)
  through A, B  goes through them                rotated 30deg   an angle, counter-clockwise
  under A       ends below it                    within path     a region: the well of a stair
  joins R       a roof that meets a roof         of X            what a drawing or a schedule shows

VALUES
  2.7m 90cm 6mm 8ft 9ft 6in 1/2in    lengths need a unit; only 0 does without
  30deg  55%  9:12  1:50             angle, share, slope, scale
  gable                              a word is written without quotes; "text" with them
  #E3C690  true  [a, b]  (x, y)  (x, y, z)  { south: 2m }
  self.width  host.thickness         the block's own value, that of the wall it is in
  loft + 90cm                        a level's name is its elevation; `top:` takes one, `height:` a length

FUNCTIONS
  rect(w, d)  poly(p, …)  polyline(p, …)  circle(r)  ell(w, d, nw, nd)  wing(face, pos, width, depth)
  min max abs floor ceil round clamp sum len sqrt sin cos tan  spread(i, n)  mid(p, q)  B.at(x, y)
  box(w, d, h)  cylinder(r, h)  prism(path, h)  with + - &  class(door)  kind(wall)  tag("x")
"#;

/// One line for a kind on the page: its clauses, and the first of its other parameters, for a schema has them in the
/// order of their use.
fn short(catalog: &Catalog, schema: &KindSchema, page: &mut Page) {
    let all = params(catalog, schema);
    let mut items: Vec<String> = Vec::new();
    let clauses = all.iter().map(|(p, _)| &*p.name).filter(|n| is_clause(n));
    let words: Vec<&str> = clauses.collect();
    if !words.is_empty() {
        items.push(format!("[{}]", words.join(" ")));
    }
    let item = |p: &ParamSpec| {
        let ty = match &p.ty {
            // A list of many words is on the card of the kind.
            Type::Enum(w) if w.len() > 6 => "a word".to_string(),
            t => type_text(t).replace(" | ", "|"),
        };
        let mark = match p.default {
            DefaultSpec::Required => "!",
            _ => "",
        };
        format!("{}{mark}: {ty}", p.name)
    };
    let rest = all.iter().filter(|(p, _)| !is_clause(&p.name));
    let count = rest.clone().count();
    items.extend(rest.take(MOST_USED).map(|(p, _)| item(p)));
    if count > MOST_USED {
        items.push("…".into());
    }
    page.flow(&format!("  {:<10} ", schema.name), &items, "  ");
}

/// The page on the whole language, for a prompt: `orbit schema --card`.
pub fn card(catalog: &Catalog) -> String {
    let mut page = Page(String::new());
    page.line(&format!(
        "ORBIT LANGUAGE, catalogue {}. Metres, z up; plans are x to the east, y to the north.",
        catalog.version
    ));
    page.0.push_str(LANGUAGE);
    if !catalog.kinds.is_empty() {
        page.line("");
        page.line("KINDS: [clauses] and the most used parameters, `!` required; `orbit schema <kind> --card` has all");
        for kind in catalog.kinds.values() {
            short(catalog, kind.schema(), &mut page);
        }
        page.line("  All that is built also takes `material`, `through`, `under` and `tags`.");
    }
    page.0
}

/// The card of a kind, or of a class where no kind has the name: `orbit schema <kind>|<class> --card`.
pub fn card_of(catalog: &Catalog, name: &str) -> Option<String> {
    match catalog.kinds.get(name) {
        Some(kind) => Some(kind_card(catalog, kind.schema())),
        None => class_card(catalog, name),
    }
}

/// The card of a kind that a document defines.
pub fn card_in(doc: &Document, catalog: &Catalog, name: &str) -> Option<String> {
    let id = Names::new(doc).definition(None, name)?;
    let def = doc.records.get(&id)?;
    Some(definition_card(doc, def, catalog))
}
