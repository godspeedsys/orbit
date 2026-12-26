//! Work package: foundation. Implements `document`, `level`, `group` and `material` (8.1), and the class parameters
//! of 2.3 with the contract rows of 8.6.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::diag::codes;
use crate::eval::{Anchor, Cx, Eval, HostForm};
use crate::ids::Sym;
use crate::kinds::{
    AnchorClass, AnchorName, AnchorSpec, BlockKind, CapMode, Catalog, ClassParams, DefaultSpec, Envelope, KindFlags,
    KindSchema, OutputGroup, ParamSpec, PlanRole, RelWord,
};
use crate::num::{Frame, Rect2, V2, V3};
use crate::types::Type;
use crate::value::Value;

/// Adds the kinds of this file and the class parameters to the catalogue (15.2).
pub fn register(cat: &mut Catalog) {
    let kinds: [Arc<dyn BlockKind>; 4] = [
        Arc::new(Settings { schema: document() }),
        Arc::new(Level { schema: level() }),
        Arc::new(Group { schema: group() }),
        Arc::new(Settings { schema: material() }),
    ];
    for kind in kinds {
        cat.kinds.insert(kind.schema().name.clone(), kind);
    }
    cat.class_params.extend(class_params());
}

// ---- Writing schemas ----

/// A parameter that has no default: it is not set until something sets it.
pub fn param(name: &str, ty: Type, doc: &str) -> ParamSpec {
    ParamSpec {
        name: name.into(),
        ty,
        default: DefaultSpec::Auto,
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

impl ParamSpec {
    pub fn required(self) -> ParamSpec {
        ParamSpec { default: DefaultSpec::Required, ..self }
    }

    pub fn or(self, v: Value) -> ParamSpec {
        ParamSpec { default: DefaultSpec::Value(v), ..self }
    }

    pub fn or_word(self, w: &str) -> ParamSpec {
        self.or(Value::Word(w.into()))
    }

    /// A length by the document's module (4.8), both in metres.
    pub fn or_module(self, metric: f64, imperial: f64) -> ParamSpec {
        let default = DefaultSpec::Module { metric: Value::Length(metric), imperial: Value::Length(imperial) };
        ParamSpec { default, ..self }
    }

    pub fn within(self, lo: Value, hi: Value) -> ParamSpec {
        ParamSpec { hard: Some((lo, hi)), ..self }
    }

    pub fn clause(self, word: RelWord) -> ParamSpec {
        ParamSpec { clause: Some(word), ..self }
    }

    pub fn handed(self) -> ParamSpec {
        ParamSpec { handed: true, ..self }
    }
}

pub fn one_of(words: &[&str]) -> Type {
    Type::Enum(words.iter().map(|w| Sym::from(*w)).collect())
}

pub fn or_auto(ty: Type) -> Type {
    Type::Or(Box::new(ty), vec!["auto".into()])
}

const FOOT: f64 = 0.3048;
const INCH: f64 = 0.0254;

/// A kind without parameters, outputs or anchors, for the kinds of this file to fill in.
pub fn schema(name: &str, class: &str, params: Vec<ParamSpec>) -> KindSchema {
    KindSchema {
        name: name.into(),
        class: class.into(),
        version: 1,
        flags: KindFlags::default(),
        params,
        outputs: Vec::new(),
        anchors: Vec::new(),
        roles: Vec::new(),
        under: CapMode::Trim,
        auto_top: None,
        generates: Vec::new(),
        expects: Vec::new(),
    }
}

/// The anchors of 4.3 that every block with a rectangular extent has.
pub fn extent_anchors() -> Vec<AnchorSpec> {
    let spec = |class, doc: &str, names: &[&str]| {
        let of = |n: &&str| AnchorSpec { name: AnchorName::Fixed(Sym::from(*n)), class, doc: doc.into() };
        names.iter().map(of).collect::<Vec<_>>()
    };
    let mut all = spec(AnchorClass::Face, "the top and the underside", &["top_face", "bottom_face"]);
    all.extend(spec(AnchorClass::Face, "a side of the extent", &["front", "back", "left", "right"]));
    all.extend(spec(AnchorClass::Point, "a corner or the middle, at the base", &["sw", "se", "ne", "nw", "center"]));
    all
}

fn document() -> KindSchema {
    let word = |name, words: &[&str], doc| {
        let first = words.first().copied().unwrap_or("auto");
        param(name, one_of(words), doc).or_word(first)
    };
    let text = |name, doc| param(name, Type::Text, doc);
    schema(
        "document",
        "annotation",
        vec![
            word("units", &["metric", "imperial"], "the units that sizes are printed in"),
            word("module", &["metric", "imperial"], "whether sizes that are left out are round in metres or in feet"),
            word("length_unit", &["mm", "m"], "the unit of metric lengths"),
            param("round", Type::Length, "the step that printed lengths are rounded to")
                .within(Value::Length(0.0001), Value::Length(1.0)),
            param("round_secondary", Type::Length, "the same, for the second system")
                .within(Value::Length(0.0001), Value::Length(1.0)),
            param("dual", Type::Bool, "print both systems").or(Value::Bool(false)),
            word("slope", &["ratio", "degrees", "percent"], "how slopes are printed"),
            param("feet_zero", Type::Bool, "print 0' before inches").or(Value::Bool(true)),
            param("rules", one_of(&["irc", "none"]), "the profile of building rules").or_word("irc"),
            param("north", Type::Angle, "the direction of true north").or(Value::Angle(0.0)),
            param("ground", or_auto(Type::Elev), "the elevation of the ground").or_word("auto"),
            param("catalog", Type::Int, "the version of the catalogue"),
            word("views", &["default", "declared"], "which drawings are made"),
            text("title", "the title of the project"),
            text("project", "the number or the name of the project"),
            text("address", "where the building stands"),
            text("designer", "who drew it"),
            text("date", "the date on the drawings"),
        ],
    )
}

fn level() -> KindSchema {
    let mut s = schema(
        "level",
        "annotation",
        vec![
            param("at", Type::Height, "the height above the project datum").required().clause(RelWord::At),
            param("storey", Type::Bool, "false: a bare datum without a floor plan").or(Value::Bool(true)),
            param("cut", Type::Length, "how far above it a plan is cut")
                .or_module(1.2, 4.0 * FOOT)
                .within(Value::Length(0.0), Value::Length(100.0)),
        ],
    );
    s.anchors = vec![AnchorSpec {
        name: AnchorName::Fixed("plane".into()),
        class: AnchorClass::Face,
        doc: "the horizontal plane at its elevation".into(),
    }];
    s
}

fn group() -> KindSchema {
    let mirror = param("mirror", one_of(&["none", "x", "y"]), "reflects the group across x = 0 or y = 0 of its frame");
    let mut s = schema("group", "annotation", vec![mirror.or_word("none")]);
    s.anchors = extent_anchors();
    s
}

fn material() -> KindSchema {
    let hatches = [
        "none", "concrete", "brick", "stone", "rubble", "timber", "earth", "steel", "insulation", "water",
    ];
    schema(
        "material",
        "annotation",
        vec![
            param("color", Type::Color, "the colour of its surfaces").or(Value::Color([0xBF, 0xBF, 0xBF, 0xFF])),
            param("opacity", Type::Number, "1 is opaque")
                .or(Value::Number(1.0))
                .within(Value::Number(0.0), Value::Number(1.0)),
            param("hatch", one_of(&hatches), "the pattern where it is cut").or_word("none"),
            param("cut_color", Type::Color, "its colour where it is cut"),
            param("edges", Type::Bool, "whether its edges are drawn").or(Value::Bool(true)),
        ],
    )
}

// ---- The kinds ----

/// `document` and `material`: parameters that the engine reads, and nothing in space.
struct Settings {
    schema: KindSchema,
}

impl BlockKind for Settings {
    fn schema(&self) -> &KindSchema {
        &self.schema
    }

    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(Vec::new())
    }

    fn plan_extent(&self, _: &mut Cx) -> Eval<Rect2> {
        Ok(Rect2::EMPTY)
    }

    fn anchors(&self, _: &mut Cx) -> Eval<Vec<Sym>> {
        Ok(Vec::new())
    }

    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        Err(no_anchor(cx, &self.schema, name))
    }

    fn envelope(&self, _: &mut Cx) -> Eval<Envelope> {
        Ok(Envelope::default())
    }
}

pub fn no_anchor(cx: &mut Cx, schema: &KindSchema, name: &str) -> crate::eval::Blocked {
    // "`E-ANCHOR` lists the candidates" (4.3).
    let has = cx.standard_anchors().unwrap_or_default();
    let fixed = schema.anchors.iter().filter_map(|a| match &a.name {
        AnchorName::Fixed(n) if !has.contains(n) => Some(n.clone()),
        _ => None,
    });
    let all: Vec<String> = has.iter().cloned().chain(fixed).map(|n| format!("`{n}`")).collect();
    let list = if all.is_empty() { String::new() } else { format!("; its anchors are {}", all.join(", ")) };
    cx.block(codes::E_ANCHOR, format!("a `{}` has no anchor `{name}`{list}", schema.name))
}

struct Level {
    schema: KindSchema,
}

impl BlockKind for Level {
    fn schema(&self) -> &KindSchema {
        &self.schema
    }

    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(Vec::new())
    }

    fn plan_extent(&self, _: &mut Cx) -> Eval<Rect2> {
        Ok(Rect2::EMPTY)
    }

    /// A level is an elevation: it begins and ends there.
    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        let z = cx.param::<f64>("at")?;
        Ok((z, Some(z)))
    }

    fn anchors(&self, _: &mut Cx) -> Eval<Vec<Sym>> {
        Ok(vec!["plane".into()])
    }

    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        if name != "plane" {
            return Err(no_anchor(cx, &self.schema, name));
        }
        let owner = cx.inst();
        let z = cx.base_of(owner)?;
        Ok(Anchor {
            name: name.into(),
            class: AnchorClass::Face,
            owner,
            frame: Frame { origin: V3::new(0.0, 0.0, z), ..Frame::WORLD },
            // It has no edges.
            extent: V2::ZERO,
            host: HostForm::None,
        })
    }

    fn envelope(&self, _: &mut Cx) -> Eval<Envelope> {
        Ok(Envelope::default())
    }
}

/// "Gives its children a context frame" (8.1). Its extent and its height are those of what is in it (4.3).
struct Group {
    schema: KindSchema,
}

impl BlockKind for Group {
    fn schema(&self) -> &KindSchema {
        &self.schema
    }

    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(Vec::new())
    }

    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        cx.children_extent()
    }

    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        cx.children_vertical()
    }

    fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>> {
        cx.standard_anchors()
    }

    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        match cx.standard_anchor(name)? {
            Some(a) => Ok(a),
            None => Err(no_anchor(cx, &self.schema, name)),
        }
    }

    fn envelope(&self, _: &mut Cx) -> Eval<Envelope> {
        Ok(Envelope::default())
    }
}

// ---- Classes (8.6) ----

/// The contract parameters of every class: "the ones the engine itself reads", which every kind of the class has
/// (8.6). `register` puts them in `Catalog.class_params`.
fn class_params() -> BTreeMap<Sym, ClassParams> {
    let size = |name, doc, lo: f64, hi: f64| {
        param(name, Type::Length, doc).within(Value::Length(lo), Value::Length(hi))
    };
    let at = || param("at", Type::Pos, "where it is on the face").clause(RelWord::At).or_word("center");
    let head = || param("head", Type::Height, "the height of its top, in place of `height`");
    let door = vec![
        at(),
        size("width", "the width of the leaf", 0.5, 6.0).or_module(0.9, 3.0 * FOOT),
        size("height", "the height of the leaf", 0.1, 20.0).or_module(2.1, 6.0 * FOOT + 8.0 * INCH),
        head(),
        param("sill", or_auto(Type::Height), "the height of its threshold; auto: the floor").or_word("auto"),
        param("hinge", one_of(&["left", "right"]), "the side of the hinges, seen from the face").or_word("left").handed(),
        param("swing", one_of(&["in", "out"]), "away from the viewer, or toward").or_word("in"),
    ];
    let window = vec![
        at(),
        size("width", "the width of the unit", 0.05, 50.0).or_module(1.2, 4.0 * FOOT),
        size("height", "the height of the unit", 0.05, 50.0).or_module(1.2, 4.0 * FOOT),
        head(),
        param("sill", Type::Height, "the height of its lower edge").or_module(0.9, 3.0 * FOOT),
    ];
    let skylight = vec![
        at(),
        size("width", "along the eave", 0.05, 50.0).or_module(0.78, 2.5 * FOOT),
        size("height", "up the slope", 0.05, 50.0).or_module(1.18, 4.0 * FOOT),
    ];
    let full = Type::Or(Box::new(Type::Length), vec!["full".into()]);
    let opening = vec![
        at(),
        size("width", "the width of the hole", 0.01, 1000.0),
        param("height", full, "the height of the hole, or that of the face"),
        param("sill", Type::Height, "the height of its lower edge").or(Value::Length(0.0)),
        param("profile", Type::Path, "the outline of the hole, in the frame of the face"),
    ];
    let fixture = ["width", "depth", "height"].map(|n| size(n, "a side of the space it takes", 0.001, 100.0));
    let of = |params, plan| ClassParams { params, plan };
    use PlanRole::*;
    let rows: [(&str, ClassParams); 17] = [
        ("wall", of(vec![], Encloses)),
        ("glazing", of(vec![], Encloses)),
        ("floor", of(vec![], None)),
        ("roof", of(vec![], None)),
        ("door", of(door, None)),
        ("window", of(window, None)),
        ("skylight", of(skylight, None)),
        ("opening", of(opening, None)),
        ("stair", of(vec![], None)),
        ("railing", of(vec![], Bounds)),
        ("object", of(vec![], None)),
        ("fixture", of(fixture.to_vec(), None)),
        ("divider", of(vec![], Bounds)),
        ("symbol", of(vec![], None)),
        ("site", of(vec![], None)),
        ("space", of(vec![], None)),
        ("annotation", of(vec![], None)),
    ];
    rows.into_iter().map(|(name, row)| (name.into(), row)).collect()
}

/// The material of a role that nothing names (8.1).
pub fn default_material(kind: &str, role: &str) -> &'static str {
    match (kind, role) {
        ("terrain", _) => "earth",
        ("water", _) => "water",
        (_, "slab" | "shaft" | "cap") => "concrete",
        (_, "shell") => "shingle",
        (_, "stack") => "brick",
        (_, "frame" | "leaf" | "tread" | "riser" | "stringer" | "landing" | "beam") => "timber",
        (_, "rod" | "post" | "rail" | "baluster" | "bracket" | "panel" | "column") => "steel",
        (_, "glass") => "glass",
        _ => "stucco",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_class_of_8_6_has_a_row_and_every_row_a_class() {
        let cat = Catalog::builtin(1);
        let classes: Vec<_> = cat.classes.keys().collect();
        let rows: Vec<_> = cat.class_params.keys().collect();
        assert_eq!(classes, rows);
        let encloses = |c: &str| cat.class_params[c].plan;
        assert_eq!(encloses("wall"), PlanRole::Encloses);
        assert_eq!(encloses("glazing"), PlanRole::Encloses);
        assert_eq!(encloses("railing"), PlanRole::Bounds);
        assert_eq!(encloses("divider"), PlanRole::Bounds);
        assert_eq!(encloses("object"), PlanRole::None);
    }

    /// The contract parameters of 8.6, and their defaults of 8.2 by module.
    #[test]
    fn contract_parameters_and_defaults_of_8_2_and_8_6() {
        let cat = Catalog::builtin(1);
        let names = |c: &str| {
            let of = |p: &ParamSpec| p.name.to_string();
            cat.class_params[c].params.iter().map(of).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(names("door"), "at width height head sill hinge swing");
        assert_eq!(names("window"), "at width height head sill");
        assert_eq!(names("skylight"), "at width height");
        assert_eq!(names("opening"), "at width height sill profile");
        assert_eq!(names("fixture"), "width depth height");
        assert_eq!(names("wall"), "");
        for (class, name, metric, imperial) in [
            ("door", "width", 0.9, 0.9144),
            ("door", "height", 2.1, 2.032),
            ("window", "width", 1.2, 1.2192),
            ("window", "sill", 0.9, 0.9144),
            ("skylight", "width", 0.78, 0.762),
            ("skylight", "height", 1.18, 1.2192),
        ] {
            let p = cat.class_params[class].params.iter().find(|p| &*p.name == name).unwrap();
            let DefaultSpec::Module { metric: Value::Length(m), imperial: Value::Length(i) } = p.default else {
                panic!("{class}.{name}")
            };
            assert!((m - metric).abs() < 1e-12 && (i - imperial).abs() < 1e-12, "{class}.{name}: {m} {i}");
        }
    }

    #[test]
    fn default_materials_of_8_1() {
        for (kind, role, material) in [
            ("wall", "core", "stucco"),
            ("box", "body", "stucco"),
            ("wall", "inside", "stucco"),
            ("wall", "outside", "stucco"),
            ("floor", "slab", "concrete"),
            ("column", "shaft", "concrete"),
            ("chimney", "cap", "concrete"),
            ("roof", "shell", "shingle"),
            ("chimney", "stack", "brick"),
            ("door", "frame", "timber"),
            ("door", "leaf", "timber"),
            ("beam", "beam", "timber"),
            ("railing", "post", "steel"),
            ("stair", "column", "steel"),
            ("window", "glass", "glass"),
            ("terrain", "body", "earth"),
            ("water", "body", "water"),
        ] {
            assert_eq!(default_material(kind, role), material, "{kind} {role}");
        }
    }
}
