//! Work package: foundation. The signatures of the built-in functions and of the methods and members of values (9.3), read
//! by the resolver, for the words an argument admits, and by the type checker.

use crate::ids::Sym;
use crate::kinds::AnchorClass;
use crate::types::Type;

/// One argument of a function: the types it admits, of which the first says how a literal is read.
#[derive(Clone, Copy)]
pub(crate) struct ArgSpec {
    pub types: &'static [T],
    /// Given by this label only; an argument without one is given by its place.
    pub label: Option<&'static str>,
    pub optional: bool,
}

/// The types of 2.2 that the signatures use, as constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum T {
    Number,
    Int,
    Bool,
    Text,
    Length,
    Area,
    Angle,
    Slope,
    Scale,
    Dir,
    Vec,
    Point,
    Path,
    Plane,
    Shape,
    Pos,
    Label,
    Level,
    Selector,
    Edge,
    Face,
    Asset,
    Words(&'static [&'static str]),
    ListOf(&'static T),
    Three(&'static T),
}

impl T {
    pub fn ty(self) -> Type {
        match self {
            T::Number => Type::Number,
            T::Int => Type::Int,
            T::Bool => Type::Bool,
            T::Text => Type::Text,
            T::Length => Type::Length,
            T::Area => Type::Area,
            T::Angle => Type::Angle,
            T::Slope => Type::Slope,
            T::Scale => Type::Scale,
            T::Dir => Type::Dir,
            T::Vec => Type::Vec,
            T::Point => Type::Point,
            T::Path => Type::Path,
            T::Plane => Type::Plane,
            T::Shape => Type::Shape,
            T::Pos => Type::Pos,
            T::Label => Type::Label,
            T::Level => Type::Level,
            T::Selector => Type::Selector,
            T::Edge => Type::Anchor(AnchorClass::Edge),
            T::Face => Type::Anchor(AnchorClass::Face),
            T::Asset => Type::Asset,
            T::Words(w) => Type::Enum(w.iter().map(|w| Sym::from(*w)).collect()),
            T::ListOf(t) => Type::List(Box::new(t.ty())),
            T::Three(t) => Type::Tuple(vec![t.ty(); 3]),
        }
    }
}

pub(crate) enum Signature {
    /// Arguments of fixed types.
    Fixed(&'static [ArgSpec], T),
    /// The type depends on the arguments; `typecheck.rs` has the rule of each.
    Special,
}

const fn arg(types: &'static [T]) -> ArgSpec {
    ArgSpec {
        types,
        label: None,
        optional: false,
    }
}

const fn more(types: &'static [T]) -> ArgSpec {
    ArgSpec {
        types,
        label: None,
        optional: true,
    }
}

const fn named(label: &'static str, types: &'static [T]) -> ArgSpec {
    ArgSpec {
        types,
        label: Some(label),
        optional: true,
    }
}

const LEN: ArgSpec = arg(&[T::Length]);
const POINT: ArgSpec = arg(&[T::Point]);
const FACETS: ArgSpec = named("facets", &[T::Int]);
const AT: ArgSpec = named("at", &[T::Point]);
const FACING: ArgSpec = named("facing", &[T::Dir]);
const ROTATED: ArgSpec = named("rotated", &[T::Angle]);
const TILT: ArgSpec = named("tilt", &[T::Angle]);
const ROLL: ArgSpec = named("roll", &[T::Angle]);
const SHAPES: &[ArgSpec] = &[
    arg(&[T::ListOf(&T::Shape)]),
    AT,
    FACING,
    ROTATED,
    TILT,
    ROLL,
];

/// The function list of 9.3 but for the ones whose type depends on their arguments.
const FIXED: &[(&str, &[ArgSpec], T)] = &[
    ("sin", &[arg(&[T::Angle])], T::Number),
    ("cos", &[arg(&[T::Angle])], T::Number),
    ("tan", &[arg(&[T::Angle])], T::Number),
    ("angle", &[arg(&[T::Slope])], T::Angle),
    ("slope", &[arg(&[T::Angle])], T::Slope),
    ("rect", &[LEN, LEN, AT], T::Path),
    (
        "ell",
        &[
            LEN,
            LEN,
            LEN,
            LEN,
            named("corner", &[T::Words(&["ne", "nw", "se", "sw"])]),
        ],
        T::Path,
    ),
    ("circle", &[LEN, FACETS], T::Path),
    ("regular", &[arg(&[T::Int]), LEN], T::Path),
    (
        "arc",
        &[
            POINT,
            LEN,
            named("from", &[T::Angle]),
            named("to", &[T::Angle]),
            FACETS,
        ],
        T::Path,
    ),
    (
        "wing",
        &[
            arg(&[T::Face]),
            arg(&[T::Pos]),
            LEN,
            LEN,
            named("angle", &[T::Angle]),
        ],
        T::Path,
    ),
    ("left", &[LEN], T::Pos),
    ("right", &[LEN], T::Pos),
    ("start", &[LEN], T::Pos),
    ("end", &[LEN], T::Pos),
    ("from", &[POINT, LEN], T::Pos),
    ("spread", &[arg(&[T::Int]), arg(&[T::Int])], T::Pos),
    ("bay", &[arg(&[T::Int])], T::Pos),
    ("world", &[LEN, LEN, more(&[T::Length])], T::Point),
    ("mid", &[POINT, POINT], T::Point),
    ("dist", &[POINT, POINT], T::Length),
    ("point_on", &[arg(&[T::Path, T::Edge]), LEN], T::Point),
    (
        "foot",
        &[POINT, arg(&[T::Face, T::Edge, T::Path])],
        T::Point,
    ),
    ("toward", &[POINT], T::Dir),
    ("polar", &[LEN, arg(&[T::Angle])], T::Vec),
    (
        "box",
        &[LEN, LEN, LEN, AT, FACING, ROTATED, TILT, ROLL],
        T::Shape,
    ),
    (
        "cylinder",
        &[LEN, LEN, FACETS, AT, FACING, ROTATED, TILT, ROLL],
        T::Shape,
    ),
    (
        "prism",
        &[arg(&[T::Path]), LEN, AT, FACING, ROTATED, TILT, ROLL],
        T::Shape,
    ),
    (
        "cut",
        &[
            arg(&[T::Shape]),
            arg(&[T::Plane]),
            AT,
            FACING,
            ROTATED,
            TILT,
            ROLL,
        ],
        T::Shape,
    ),
    ("union", SHAPES, T::Shape),
    ("inter", SHAPES, T::Shape),
    (
        "plane",
        &[POINT, arg(&[T::Vec, T::Dir, T::Three(&T::Number)])],
        T::Plane,
    ),
    ("plane3", &[POINT, POINT, POINT], T::Plane),
    ("scale", &[LEN, LEN], T::Scale),
    ("asset", &[arg(&[T::Text])], T::Asset),
    ("tag", &[arg(&[T::Text])], T::Selector),
    ("storey", &[arg(&[T::Level])], T::Selector),
];

const SPECIAL: &[&str] = &[
    "min", "max", "abs", "mod", "clamp", "lerp", "sum", "sqrt", "floor", "ceil", "round", "atan2",
    "len", "index", "poly", "polyline", "text", "kind", "class",
];

pub(crate) fn signature(name: &str) -> Option<Signature> {
    if SPECIAL.contains(&name) {
        return Some(Signature::Special);
    }
    let found = FIXED.iter().find(|(n, _, _)| *n == name);
    found.map(|(_, args, out)| Signature::Fixed(args, *out))
}

pub(crate) fn is_function(name: &str) -> bool {
    signature(name).is_some()
}

/// The names of all functions, for the candidates of `E-NAME-UNKNOWN`.
pub(crate) fn names() -> impl Iterator<Item = &'static str> {
    FIXED
        .iter()
        .map(|(n, _, _)| *n)
        .chain(SPECIAL.iter().copied())
}

/// The spec of the argument with that label, or of the `place`-th without one.
pub(crate) fn argument(
    args: &'static [ArgSpec],
    label: Option<&str>,
    place: usize,
) -> Option<&'static ArgSpec> {
    match label {
        Some(_) => args.iter().find(|a| a.label == label),
        None => args.iter().filter(|a| a.label.is_none()).nth(place),
    }
}

/// The methods of a path and the point of a block's frame, `B.at(x, y)` (9.3).
const METHODS: &[(&str, &[ArgSpec], T)] = &[
    (
        "edge",
        &[
            arg(&[T::Label]),
            named("from", &[T::Length]),
            named("to", &[T::Length]),
        ],
        T::Path,
    ),
    ("offset", &[LEN], T::Path),
    ("inset", &[LEN], T::Path),
    ("moved", &[arg(&[T::Vec])], T::Path),
    ("turned", &[arg(&[T::Angle])], T::Path),
    ("mirrored", &[arg(&[T::Words(&["x", "y"])])], T::Path),
    ("reversed", &[], T::Path),
    ("closed", &[], T::Path),
    ("with_holes", &[arg(&[T::ListOf(&T::Path)])], T::Path),
];

/// `B.at(x, y)` and `B.at(x, y, z)`.
pub(crate) const FRAME_POINT: &[ArgSpec] = &[LEN, LEN, more(&[T::Length])];

/// The arguments and the type of a method of a path. `edges` takes any number of labels.
pub(crate) fn method(name: &str) -> Option<(&'static [ArgSpec], T)> {
    let found = METHODS.iter().find(|(n, _, _)| *n == name);
    found.map(|(_, args, out)| (*args, *out))
}

/// The values of a path that are written without parentheses.
pub(crate) fn path_member(name: &str) -> Option<Type> {
    Some(match name {
        "length" | "width" | "depth" => Type::Length,
        "area" => Type::Area,
        "center" | "start" | "end" => Type::Point,
        "points" => Type::List(Box::new(Type::Point)),
        _ => return None,
    })
}

/// The members of a face or an edge anchor: what 3.1 rule 4 and 4.3 name, and the values `host` reads from a face (rule 2).
pub(crate) fn anchor_member(class: AnchorClass, name: &str) -> Option<Type> {
    let face = class == AnchorClass::Face;
    Some(match name {
        "x" | "y" | "z" if class == AnchorClass::Point => Type::Length,
        "inside" if face => Type::Anchor(AnchorClass::Face),
        "start" | "end" if class != AnchorClass::Point => Type::Anchor(AnchorClass::Point),
        "length" if class == AnchorClass::Edge => Type::Length,
        "thickness" | "width" | "height" if face => Type::Length,
        "base" | "top" if face => Type::Elev,
        _ => return None,
    })
}

/// The members of `view` (3.1 rule 5, 9.4).
pub(crate) fn view_member(name: &str) -> Option<Type> {
    let words = |w: &'static [&'static str]| T::Words(w).ty();
    Some(match name {
        "kind" => words(&["plan", "roof_plan", "site_plan"]),
        "detail" => words(&["coarse", "medium", "fine"]),
        "state" => words(&["cut", "above", "below"]),
        "scale" => Type::Scale,
        "cut" => Type::Elev,
        _ => return None,
    })
}
