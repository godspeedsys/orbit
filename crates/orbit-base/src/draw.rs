//! Work package: foundation. Implements 13.1 (the drawing IR) and `Hatch` of 11.1. The checker reads these types when it
//! proves D1 (13.10); the drawing code in the core makes them.

use serde::{Deserialize, Serialize};

use crate::bundle::{CellAddr, FaceAddr};
use crate::ids::{InstId, Sym};
use crate::num::{Plane, V2, V3};
use crate::units::{UnitPolicy, UnitSystem};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Drawing {
    pub view: InstId,
    pub name: Sym,
    pub kind: Sym,
    pub scale: f64,
    pub units: UnitPolicy,
    pub projection: Projection,
    pub prims: Vec<Prim2>,
    /// instances drawn as a symbol here, with the symbol's extent
    pub symbols: Vec<(InstId, V2, V2)>,
    /// instances left out by `show` or `hidden`
    pub omitted: Vec<InstId>,
}

/// A model point p is drawn at ((p − origin)·x, (p − origin)·y), in metres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Projection {
    pub origin: V3,
    pub x: V3,
    pub y: V3,
    /// normal toward the viewer
    pub cut: Option<Plane>,
    /// the view's frame, in view coordinates: nothing is drawn, and nothing is cut, outside it
    /// (13.2)
    pub extent: Vec<V2>,
}

/// coordinates in metres in the view plane
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Prim2 {
    Line {
        a: V2,
        b: V2,
        pen: Pen,
        src: InstId,
    },
    Polyline {
        pts: Vec<V2>,
        closed: bool,
        pen: Pen,
        src: InstId,
    },
    Arc {
        c: V2,
        r: f64,
        from: f64,
        to: f64,
        pen: Pen,
        src: InstId,
    },
    Region {
        outer: Vec<V2>,
        holes: Vec<Vec<V2>>,
        hatch: Hatch,
        src: InstId,
        /// the material, when the region is a body cut by the view's plane
        poche: Option<Sym>,
    },
    Text {
        at: V2,
        parts: Vec<TextPart>,
        height_mm: f64,
        anchor: TextAnchor,
        angle: f64,
        src: InstId,
    },
    /// the two witness points
    Dim {
        a: V2,
        b: V2,
        // what is measured, and along which model direction
        ends: (Feature, Feature),
        axis: V3,
        /// signed distance on paper from the witness points to the dimension line, mm
        line: f64,
        /// one per unit system printed; two when dual
        values: Vec<DimValue>,
        /// (chain, position, parent: the index of the Dim this run must sum to)
        chain: Option<(u32, u32, Option<u32>)>,
        src: InstId,
    },
    /// an elevation mark: a level, a plate, a ridge
    Mark {
        at: V2,
        of: Feature,
        value: DimValue,
        label: String,
        src: InstId,
    },
}

/// prints quanta × quantum
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DimValue {
    pub system: UnitSystem,
    pub quantum: f64,
    pub quanta: i64,
    pub text: String,
}

/// formatted by the drawing's unit policy
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TextPart {
    Lit(String),
    Length(f64),
    Area(f64),
    Elev(f64),
    Slope(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pen {
    Cut,
    Outline,
    Medium,
    Fine,
    Hidden,
    Above,
    Center,
    Hatch,
    Dim,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAnchor {
    Start,
    Middle,
    End,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub schedule: InstId,
    /// its title on the sheet; empty: none is drawn
    pub name: Sym,
    pub columns: Vec<Sym>,
    pub rows: Vec<(Vec<InstId>, Vec<Vec<TextPart>>)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    pub name: Sym,
    pub size: Sym,
    pub size_mm: V2,
    pub placed: Vec<(Drawing, V2)>,
    pub tables: Vec<(Table, V2)>,
    pub title: TitleBlock,
    /// on the first sheet of a set: number and title of every sheet
    pub index: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct TitleBlock {
    pub project: String,
    pub address: String,
    pub designer: String,
    pub number: String,
    /// this sheet, of how many
    pub page: (u32, u32),
    pub title: String,
    pub scale: String,
    pub units_note: String,
    pub date: String,
    pub north: Option<f64>,
    pub notes: Vec<String>,
}

/// in the block's plan frame; text still in typed parts
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Symbol2 {
    pub prims: Vec<Prim2>,
}

/// something a dimension can end at, which the checker finds again in the bundle
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Feature {
    Vertex(CellAddr, u16),
    Face(FaceAddr),
    /// the centre of an opening: between its two jambs
    Mid(Box<Feature>, Box<Feature>),
    /// a level: a row of the bundle's `lines`
    Datum(u32),
    /// a vertex of a lot line, a boundary or a room outline: (row, index)
    Line(u32, u32),
    /// an anchor that is no cell feature (a centre, a path end inside a junction)
    Nominal(V3, InstId),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Hatch {
    None,
    Solid,
    Lines {
        angle: f64,
        gap_mm: f64,
    },
    Cross {
        gap_mm: f64,
    },
    Dots,
    /// broken horizontal lines: water
    Dashes {
        gap_mm: f64,
    },
}
