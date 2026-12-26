//! Work package: foundation. Implements `Type` of 2.2.

use serde::{Deserialize, Serialize};

use crate::ids::{KindRef, Sym};
use crate::kinds::AnchorClass;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Type {
    Number,
    Int,
    Bool,
    Text,
    Color,
    Percent,
    Ratio,
    Length,
    Area,
    Elev,
    Height,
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
    Asset,
    Enum(Vec<Sym>),
    Label,
    Level,
    Block(Option<KindRef>),
    Anchor(AnchorClass),
    Material,
    Selector,
    List(Box<Type>),
    Tuple(Vec<Type>),
    Record(Vec<(Sym, Type)>),
    Range,
    /// a type or one of the listed words: `Path | auto`, `Length | through`
    Or(Box<Type>, Vec<Sym>),
}
