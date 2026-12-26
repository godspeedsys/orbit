//! A catalogue for the language tests: hand-written schemas of the kinds that the models and the examples of the
//! specification use (8.1 to 8.5), with the parameters, values and anchors of its tables. None of them evaluates.

use std::sync::{Arc, OnceLock};

use orbit_core::diag::DiagId;
use orbit_core::eval::{Anchor, Blocked, Cx, Eval};
use orbit_core::ids::{KindRef, Sym};
use orbit_core::kinds::*;
use orbit_core::num::Rect2;
use orbit_core::types::Type;
use orbit_core::value::Value;

/// class, kind, flags (`p` physical), parameters, outputs, anchors (`*` per edge, `n[]` indexed, `n:point`), roles,
/// generated children.
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

const OPENING: &str =
    "in: Face; at: Pos; width: Length; height: Length; head: Height; sill: Height|auto";

#[rustfmt::skip]
const KINDS: &[Row] = &[
    ("annotation", "document", "", "units: metric|imperial; module: metric|imperial; length_unit: mm|m; round: Length; round_secondary: Length; dual: Bool; slope: ratio|degrees|percent; feet_zero: Bool; rules: irc|none; north: Angle; ground: Elev|auto; catalog: Int; views: default|declared; title: Text; project: Text; address: Text; designer: Text; date: Text", "", "", "", ""),
    ("annotation", "level", "", "at: Height; storey: Bool; cut: Length", "", "plane", "", ""),
    ("annotation", "material", "", "color: Color; opacity: Number|Percent; hatch: none|concrete|brick|stone|rubble|timber|earth|steel|insulation|water; cut_color: Color; edges: Bool", "", "", "", ""),
    ("wall", "wall", "p", "along: Path; from: Point; to: Point; top: Height|auto; height: Length; thickness: Length; justify: outside|center|inside|left|right; edges: Record; attach: open|closed; root: Elev", "path: Path; length: Length; outline: Path; top: Elev", "*", "core outside inside", ""),
    ("floor", "floor", "p", "outline: Path|auto; holes: List<Path>; thickness: Length; drop: Length", "outline: Path; area: Area", "*", "slab", ""),
    ("wall", "parapet", "p", "edges: List<Label>|free; height: Length; thickness: Length", "path: Path; length: Length", "*", "core", ""),
    ("roof", "roof", "p", "on: List<Block>; outline: Path; plate: Elev; joins: List<Block>; shape: gable|hip|shed|flat|gambrel; pitch: Slope; upper_pitch: Slope; break: Length; ridge_dir: Dir; low: Label; overhang: Length; thickness: Length; edges: Record; enclosed: Bool", "plate: Elev; ridge: Elev; eave: Elev; outline: Path; area: Area", "* ridge_line:edge", "shell", ""),
    ("roof", "dormer", "p", "in: Face; at: Pos; width: Length; setback: Length; face: Length; pitch: Slope; overhang: Length; thickness: Length; wall_thickness: Length", "plate: Elev; ridge: Elev", "", "shell", "front:wall left:wall right:wall"),
    ("door", "door", "p", "swing: in|out; hinge: left|right; style: single|overhead|cased; frame_width: Length; leaf_thickness: Length", "clear_width: Length; mark: Text", "threshold:edge head_edge:edge", "frame leaf", ""),
    ("window", "window", "p", "style: fixed|casement|double_hung|slider; frame_width: Length", "mark: Text; sill: Elev", "sill_edge:edge head_edge:edge", "frame glass", ""),
    ("opening", "opening", "p", "in: Face; at: Pos|Point; width: Length; height: Length|full; sill: Height; profile: Path; depth: Length|through", "", "", "", ""),
    ("skylight", "skylight", "p", "in: Face; at: Pos; width: Length; height: Length; curb: Length", "mark: Text", "", "frame glass", ""),
    ("stair", "stair", "p", "from: Height; to: Height; within: Path; shape: straight|l|u|spiral; width: Length|auto; riser_count: Int|auto; going: Length|auto; max_run: Length; nosing: Length; tread_thickness: Length|auto; pin: top|bottom; turn: left|right; landing_after: Int; gap: Length; support: stringers|hung|solid; riser_style: closed|open; railing: both|left|right|none; rail: Record; well_guard: auto|none; radius: Length; column: Length; sweep: Angle; exit: Dir; handed: left|right; hang_from: Block", "run: Length; riser: Length; riser_count: Int; rise: Length", "foot:point head:point tread[]", "tread riser stringer rod landing", "rail_left:stair_rail rail_right:stair_rail"),
    ("railing", "stair_rail", "p", "side: left|right; mount: auto|posts|wall|none; height: Length; infill: balusters|rails|panel|none", "length: Length", "", "rail post", ""),
    ("railing", "railing", "p", "along: Path; from: Point; to: Point; height: Length; infill: balusters|rails|panel|none; post_spacing: Length", "length: Length", "*", "post rail", ""),
    ("object", "chimney", "p", "width: Length; depth: Length; top: Height; flue: Length; cap: Length", "", "", "stack cap", ""),
    ("object", "column", "p", "section: Vec; round: Length; facets: Int; top: Height|auto; height: Length", "", "", "shaft", ""),
    ("object", "beam", "p", "from: Point; to: Point; at: Pos; section: Vec; top: Height; bear: Length", "length: Length", "start:point end:point", "beam", ""),
    ("glazing", "glazing", "p", "along: Path; from: Point; to: Point; head: Height|auto; height: Length; sill: Length; bays: Length; rails: List<Length>; mullion: Vec; justify: outside|center|inside; corner_posts: Bool", "length: Length; bay: Length; bay_count: Int; mark: Text", "*", "frame glass", ""),
    ("object", "box", "p", "size: Vec; height: Length; top: Height|auto; origin: corner|center; tilt: Angle; roll: Angle", "", "front back left right", "body", ""),
    ("object", "extrude", "p", "profile: Path; axis: up|across|forward; height: Length; top: Height|auto; length: Length; tilt: Angle; roll: Angle; plan: none|divider|encloses", "", "*", "body", ""),
    ("object", "solid", "p", "shape: Shape; tilt: Angle; roll: Angle", "", "", "body", ""),
    ("site", "terrain", "p", "outline: Path; top: Elev; base: Elev", "", "*", "body", ""),
    ("site", "water", "p", "outline: Path; top: Elev; depth: Length", "", "*", "body", ""),
    ("space", "space", "", "on: Block; at: Point; label: Text; outline: Path|auto", "outline: Path; area: Area; perimeter: Length", "", "", ""),
    ("annotation", "schedule", "", "of: Selector; columns: List<Text>; group: Bool", "", "", "", ""),
    ("annotation", "plan", "", "of: Level; cut: Elev; depth: Length|all; scale: Scale; extent: Path|auto; show: Selector", "", "", "", ""),
    ("annotation", "elevation", "", "facing: Dir; show: Selector; scale: Scale; site: profile|full|none; see_through: Bool", "", "", "", ""),
    ("annotation", "line", "", "from: Point; to: Point; pen: cut|outline|fine|hidden|center|above", "", "", "", ""),
    ("annotation", "arc", "", "at: Point; radius: Length; start: Angle; sweep: Angle; pen: cut|outline|fine|hidden|center|above", "", "", "", ""),
    ("annotation", "region", "", "outline: Path; pen: cut|outline|fine; hatch: Label", "", "", "", ""),
    ("annotation", "text", "", "at: Point; text: Text; size: Length", "", "", "", ""),
];

const CLASSES: &[(&str, &str)] = &[
    ("door", OPENING),
    ("window", OPENING),
    (
        "skylight",
        "in: Face; at: Pos; width: Length; height: Length",
    ),
    ("fixture", "width: Length; depth: Length; height: Length"),
];

fn words(text: &str) -> impl Iterator<Item = Sym> + '_ {
    text.split_whitespace().map(Sym::from)
}

fn ty(text: &str) -> Type {
    if let Some((first, _)) = text.split_once('|') {
        let list: Vec<&str> = text.split('|').collect();
        let upper = |w: &&&str| w.starts_with(|c: char| c.is_ascii_uppercase());
        let plain: Vec<Sym> = list
            .iter()
            .filter(|w| !upper(w))
            .map(|w| Sym::from(*w))
            .collect();
        return if upper(&&first) {
            Type::Or(Box::new(ty(first)), plain)
        } else {
            Type::Enum(plain)
        };
    }
    if let Some(item) = text.strip_prefix("List<") {
        return Type::List(Box::new(ty(item.strip_suffix('>').unwrap())));
    }
    match text {
        "Number" => Type::Number,
        "Int" => Type::Int,
        "Bool" => Type::Bool,
        "Text" => Type::Text,
        "Color" => Type::Color,
        "Length" => Type::Length,
        "Area" => Type::Area,
        "Elev" => Type::Elev,
        "Height" => Type::Height,
        "Angle" => Type::Angle,
        "Slope" => Type::Slope,
        "Scale" => Type::Scale,
        "Dir" => Type::Dir,
        "Vec" => Type::Vec,
        "Point" => Type::Point,
        "Path" => Type::Path,
        "Shape" => Type::Shape,
        "Pos" => Type::Pos,
        "Label" => Type::Label,
        "Level" => Type::Level,
        "Block" => Type::Block(None),
        "Face" => Type::Anchor(AnchorClass::Face),
        "Selector" => Type::Selector,
        "Record" => Type::Record(Vec::new()),
        other => panic!("{other}"),
    }
}

fn pairs(text: &str) -> impl Iterator<Item = (Sym, Type)> + '_ {
    let one = |p: &str| {
        let (name, t) = p.split_once(": ").unwrap();
        (Sym::from(name), ty(t))
    };
    text.split("; ").filter(|p| !p.is_empty()).map(one)
}

fn params(text: &str) -> Vec<ParamSpec> {
    let spec = |(name, ty)| ParamSpec {
        name,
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
        doc: "".into(),
    };
    pairs(text).map(spec).collect()
}

fn anchor(text: &str) -> AnchorSpec {
    let (name, class) = text.split_once(':').unwrap_or((text, "face"));
    let name = match (name, name.strip_suffix("[]")) {
        ("*", _) => AnchorName::PerEdge,
        (_, Some(n)) => AnchorName::Indexed(n.into()),
        (n, None) => AnchorName::Fixed(n.into()),
    };
    AnchorSpec {
        name,
        class: match class {
            "point" => AnchorClass::Point,
            "edge" => AnchorClass::Edge,
            _ => AnchorClass::Face,
        },
        doc: "".into(),
    }
}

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

fn kind(row: &Row) -> Kind {
    let (class, name, flags, own, outputs, anchors, roles, children) = *row;
    let output = |(name, ty)| OutputSpec {
        name,
        ty,
        group: OutputGroup(0),
        stage: 2,
        doc: "".into(),
    };
    Kind(KindSchema {
        name: name.into(),
        class: class.into(),
        version: 1,
        flags: KindFlags {
            physical: flags == "p",
            ..KindFlags::default()
        },
        params: params(own),
        outputs: pairs(outputs).map(output).collect(),
        anchors: anchors.split_whitespace().map(anchor).collect(),
        roles: words(roles)
            .map(|name| RoleSpec {
                name,
                primary: true,
            })
            .collect(),
        under: CapMode::Trim,
        auto_top: None,
        generates: children
            .split_whitespace()
            .map(|c| {
                let (key, kind) = c.split_once(':').unwrap();
                (key.into(), KindRef::Builtin(kind.into()))
            })
            .collect(),
        expects: Vec::new(),
    })
}

fn build() -> Catalog {
    let base = Catalog::builtin(CATALOG_VERSION);
    let mut cat = Catalog {
        version: base.version,
        kinds: Default::default(),
        classes: base.classes.clone(),
        class_params: Default::default(),
        prelude: Vec::new(),
        rules: Vec::new(),
        solvers: Solvers {
            plan: base.solvers.plan.clone(),
            joints: base.solvers.joints.clone(),
            roofs: base.solvers.roofs.clone(),
        },
    };
    for row in KINDS {
        cat.kinds.insert(row.1.into(), Arc::new(kind(row)));
    }
    for (class, own) in CLASSES {
        let row = ClassParams {
            params: params(own),
            plan: PlanRole::None,
        };
        cat.class_params.insert((*class).into(), row);
    }
    cat
}

/// The test catalogue.
pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(build)
}

/// Each kind with its own parameters, as the table above has them.
pub fn all_params() -> Vec<(String, Vec<(String, Type)>)> {
    let own = |row: &Row| pairs(row.3).map(|(n, t)| (n.to_string(), t)).collect();
    KINDS.iter().map(|r| (r.1.to_string(), own(r))).collect()
}
