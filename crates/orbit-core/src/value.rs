//! Work package: foundation. Implements the values of 2.2. A length is always metres and an angle always radians; the
//! literal spellings are `LenLit` in `orbit-base`.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use orbit_base::draw::TextPart;
pub use orbit_base::units::{LenLit, Spelling};

use crate::eval::AnchorRef;
use crate::ids::{InstId, KindRef, MaterialId, Sym};
use crate::num::{Frame, Plane, V2, V3};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Number(f64),
    Int(i64),
    Bool(bool),
    Color([u8; 4]),
    /// literal pieces and unformatted quantities (13.1); a length in a text is formatted when a drawing is made
    Text(Arc<[TextPart]>),
    /// 55% is 0.55
    Percent(f64),
    /// 10:12 or 1:50; becomes a Slope or a Scale where one is expected
    Ratio(f64, f64),
    /// metres
    Length(f64),
    Area(f64),
    /// metres above the project datum
    Elev(f64),
    /// radians
    Angle(f64),
    /// rise over run; 10:12 is 0.8333
    Slope(f64),
    /// paper over real, 1:50 is 0.02
    Scale(f64),
    /// a frame-free offset with 2 or 3 components
    Vec(V3, u8),
    /// a position in the world frame
    Point(V3),
    Path(Arc<Path2>),
    Plane(Plane),
    /// a construction tree, not cells (5.2)
    Shape(Arc<ShapeExpr>),
    /// a position on a face (4.3)
    Pos(Arc<FacePos>),
    /// a content hash, "sha256:…" (10.6); never the bytes
    Asset(Sym),
    /// an enum variant, an edge label, a compass word, `auto`, `none`
    Word(Sym),
    Block(InstId),
    Anchor(AnchorRef),
    Material(MaterialId),
    Selector(Arc<Selector>),
    List(Arc<[Value]>),
    Tuple(Arc<[Value]>),
    Record(Arc<BTreeMap<Sym, Value>>),
    Range(i64, i64),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Path2 {
    pub pts: Vec<V2>,
    pub closed: bool,
    /// fixed[i]: pts[i] is a world position already (it came from an anchor, a face position or `world(…)`).
    /// Otherwise it is as written, and is read in the frame of the field that holds it (4.2)
    pub fixed: Vec<bool>,
    /// labels[i] names the edge that starts at pts[i]
    pub labels: Vec<Option<Sym>>,
    /// inner contours of a closed path, clockwise
    pub holes: Vec<Vec<V2>>,
    /// the faces the first and the last point of an open path lie on, when they were given on a face: exact butt
    /// joints (4.3), and an attached path such as a wing (4.6)
    pub ends: [Option<AnchorRef>; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ShapeExpr {
    Box {
        size: V3,
    },
    Cylinder {
        r: f64,
        h: f64,
        facets: u32,
    },
    Prism {
        path: Arc<Path2>,
        h: f64,
    },
    /// at:, facing:, tilt:, roll: on any constructor
    Placed(Frame, Arc<ShapeExpr>),
    Union(Vec<Arc<ShapeExpr>>),
    Inter(Vec<Arc<ShapeExpr>>),
    Diff(Arc<ShapeExpr>, Arc<ShapeExpr>),
    Cut(Arc<ShapeExpr>, Plane),
}

/// u along the face; an optional v up the face
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FacePos {
    Center,
    At(f64),
    Left(f64),
    Right(f64),
    Start(f64),
    End(f64),
    From(V3, f64),
    Spread(u32, u32),
    /// the i-th bay of a glazing run (4.4)
    Bay(u32),
    /// `center + 1.2m`
    Offset(Arc<FacePos>, f64),
    /// v as a length, or as a share of the face height when the flag is set
    Uv(Arc<FacePos>, f64, bool),
}

/// which instances a view, schedule or CLI filter means (8.5)
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Selector {
    All,
    Kind(KindRef),
    Class(Sym),
    Tag(Sym),
    Storey(InstId),
    Block(InstId),
    Not(Arc<Selector>),
    And(Arc<Selector>, Arc<Selector>),
    Or(Arc<Selector>, Arc<Selector>),
}
