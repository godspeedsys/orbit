//! Work package: Drawings. What the drawings read of a model, and nothing else: the bodies, the material of each cell, and
//! a few facts of each instance, material, level and lot. A drawing is a function of this value alone, so it can be made of
//! hand-built bodies in a test, and the `Model` of 2.7 needs only to fill it in. The symbols of the kinds are asked for as
//! they are needed, because they depend on the view.

use std::collections::BTreeMap;

use orbit_base::draw::{Feature, Hatch};

use crate::ids::{InstId, KindRef, MaterialId, Sym};
use crate::kernel::Body;
use crate::kinds::{Symbol2, ViewCx};
use crate::num::{Frame, V2, V3};
use crate::units::UnitSystem;
use crate::value::{Selector, Value};

#[derive(Clone, Debug, Default)]
pub struct DrawModel<'a> {
    pub bodies: &'a [Body],
    /// The material of each cell: `cell_materials[b][c]` is that of `bodies[b].cells[c]`. The skin alone does not tell it:
    /// a piece carries the finish of its face where there is one, and a cell inside a body has no piece.
    pub cell_materials: Vec<Vec<MaterialId>>,
    pub materials: BTreeMap<MaterialId, DrawMaterial>,
    /// Every instance, with its ancestors.
    pub insts: BTreeMap<InstId, DrawInst>,
    /// In the order of the rows of the proof bundle's `lines`, which begin with the levels: a dimension or a mark that ends
    /// on a level names it by its place here (`Feature::Datum`, 13.1).
    pub levels: Vec<DrawLevel>,
    /// The outline of each `lot`, in the order of their rows in the bundle's `lines`, which follow those of the levels: a
    /// dimension names a corner by its row and its place in the outline (`Feature::Line`, 13.1).
    pub lots: Vec<(InstId, Vec<V2>)>,
    /// The `setback` of the lots that have one.
    pub setbacks: BTreeMap<InstId, f64>,
    /// The `dimension` blocks (8.5), their anchors resolved.
    pub dims: Vec<DrawDim>,
    /// Every `opening` in the face of a floor (8.2). It has no cells, so nothing but its host's hole tells of it.
    pub floor_openings: Vec<FloorOpening>,
    /// The plan symbols of the kinds. None: no kind has one, and every solid is drawn as it is.
    pub symbols: Option<&'a dyn SymbolSource>,
    /// Every door, window and `opening` in a wall or a glazing run, for the dimension chains (13.7).
    pub openings: Vec<DrawOpening>,
    pub roofs: Vec<DrawRoof>,
    /// The schedule row of every instance that has one (`Presentation::row`, 2.7), in document order: derived marks are
    /// numbered in it (10.4).
    pub rows: Vec<(InstId, Vec<(Sym, Value)>)>,
    pub spaces: Vec<DrawSpace>,
    pub document: DrawDocument,
}

/// The void of a door, a window or an `opening` in the face of a wall or a glazing run.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawOpening {
    pub inst: InstId,
    pub host: InstId,
    /// Its plan frame, as `SymbolSource::frame` gives it: the origin at the lower left corner of the void seen from the face
    /// it is placed in, x along the face, y into the wall.
    pub frame: Frame,
    /// Of the void: the `rough_width`.
    pub width: f64,
    /// Of the void, along the frame's y: the thickness of the host.
    pub depth: f64,
}

/// The heights a roof is marked at on elevations and sections (13.5).
#[derive(Clone, Debug, PartialEq)]
pub struct DrawRoof {
    pub inst: InstId,
    pub plate: f64,
    /// None for a flat roof.
    pub ridge: Option<f64>,
}

/// A `space` (13.6): what is written in it on the plan of its level.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawSpace {
    pub inst: InstId,
    pub level: InstId,
    /// Its `label`, else its name.
    pub label: String,
    /// The seed, in the world.
    pub at: V2,
    /// Net of wells and holes.
    pub area: f64,
}

/// A `dimension` (8.5, 13.7): `from A to B` has two ends, and `through […]` as many as are listed.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawDim {
    pub inst: InstId,
    pub ends: Vec<DimEnd>,
    /// `x`, `y`, `z` and `along(edge)` as a direction in the world, from the frame of the level or view the dimension
    /// belongs to. None is `aligned`.
    pub axis: Option<V3>,
    /// From the geometry to the dimension line, on paper in millimetres.
    pub offset_mm: f64,
    /// Of the way from the first end to the last.
    pub side: DimSide,
    pub on: DimOn,
}

/// An anchor that a dimension ends at.
#[derive(Clone, Debug, PartialEq)]
pub struct DimEnd {
    /// The point, or the middle of the edge or the face, in the world.
    pub at: V3,
    pub form: EndForm,
    /// The block whose anchor it is.
    pub owner: InstId,
    /// For an anchor that is a row of the bundle's `lines`, a level, a lot line, a boundary or a room outline: that row
    /// (`Feature::Datum` or `Feature::Line`). None: the feature is looked for in the cells.
    pub datum: Option<Feature>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EndForm {
    Point,
    /// with its direction
    Edge(V3),
    /// with its normal
    Face(V3),
}

/// The default is `right`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DimSide {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DimOn {
    /// `on L`: the plans of a level.
    Level(InstId),
    /// `of V`: that view alone.
    View(InstId),
}

/// What the title blocks and the defaults read of the `document` block (8.1).
#[derive(Clone, Debug, PartialEq)]
pub struct DrawDocument {
    /// `units`: the system the sheets are declared in.
    pub units: UnitSystem,
    pub module: UnitSystem,
    pub title: String,
    pub project: String,
    pub address: String,
    pub designer: String,
    pub date: String,
    /// True north, counter-clockwise from the top of the sheet.
    pub north: f64,
    /// `ground`, resolved: where the ground is when there is no site (13.5).
    pub ground: f64,
}

impl Default for DrawDocument {
    fn default() -> DrawDocument {
        DrawDocument {
            units: UnitSystem::Metric,
            module: UnitSystem::Metric,
            title: String::new(),
            project: String::new(),
            address: String::new(),
            designer: String::new(),
            date: String::new(),
            north: 0.0,
            ground: 0.0,
        }
    }
}

/// An `opening` through a floor.
#[derive(Clone, Debug, PartialEq)]
pub struct FloorOpening {
    pub inst: InstId,
    /// The floor.
    pub host: InstId,
    /// Its profile in plan, in the world.
    pub outline: Vec<V2>,
}

/// `BlockKind::symbol` of every instance (2.7).
pub trait SymbolSource: std::fmt::Debug {
    /// The plan frame of an instance whose kind has a symbol: a point (x, y) of the symbol is at x and y along its first two
    /// axes. For a wall host they run along the face and into the wall, for a roof along the eave and up the slope (9.4). A
    /// mirrored instance has a left-handed one. None for an instance without a symbol.
    fn frame(&self, inst: InstId) -> Option<Frame>;
    /// The symbol in a view. None: "project my solids".
    fn symbol(&self, inst: InstId, view: &ViewCx) -> Option<Symbol2>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct DrawMaterial {
    pub name: Sym,
    pub hatch: Hatch,
    /// Opacity below one.
    pub transparent: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DrawInst {
    /// As it is named to the reader: its path in the document.
    pub name: Sym,
    pub parent: Option<InstId>,
    pub kind: KindRef,
    pub class: Sym,
    pub storeys: Vec<InstId>,
    /// The `tags` as the document has them (8.1), for `tag(…)`.
    pub tags: Vec<Sym>,
    /// `hidden: true` on this instance itself.
    pub hidden: bool,
    /// The kind's flags `site` and `plan_above` (2.3).
    pub site: bool,
    pub plan_above: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DrawLevel {
    pub inst: InstId,
    pub name: Sym,
    /// Metres above the project datum.
    pub elev: f64,
    /// The height of the plan's cut above the level (8.1).
    pub cut: f64,
    pub storey: bool,
}

impl DrawMaterial {
    /// What stands in for a material nobody described.
    pub fn unknown() -> DrawMaterial {
        DrawMaterial {
            name: "unknown".into(),
            hatch: Hatch::None,
            transparent: false,
        }
    }
}

impl DrawModel<'_> {
    /// The material of a cell; the nil material when the model does not state one.
    pub fn material_of(&self, body: usize, cell: usize) -> MaterialId {
        let row = self.cell_materials.get(body);
        row.and_then(|r| r.get(cell)).copied().unwrap_or_default()
    }

    pub fn material(&self, id: MaterialId) -> DrawMaterial {
        self.materials
            .get(&id)
            .cloned()
            .unwrap_or_else(DrawMaterial::unknown)
    }

    /// What a level or an instance is called.
    pub fn name_of(&self, id: InstId) -> Sym {
        let level = self.levels.iter().find(|l| l.inst == id).map(|l| &l.name);
        let inst = || self.insts.get(&id).map(|i| &i.name);
        level.or_else(inst).cloned().unwrap_or_else(|| "".into())
    }

    /// The instance and those it is in, itself first. A parent that is its own ancestor ends the walk.
    pub fn lineage(&self, inst: InstId) -> impl Iterator<Item = (InstId, &DrawInst)> {
        std::iter::successors(self.insts.get(&inst).map(|i| (inst, i)), |(_, i)| {
            let parent = i.parent?;
            Some((parent, self.insts.get(&parent)?))
        })
        .take(self.insts.len())
    }

    pub fn is_site(&self, inst: InstId) -> bool {
        self.lineage(inst).any(|(_, i)| i.site)
    }

    /// Whether the instance, or one it is a part of, is `hidden`.
    pub fn is_hidden(&self, inst: InstId) -> bool {
        self.lineage(inst).any(|(_, i)| i.hidden)
    }

    /// Whether a selector (8.5) means the instance. A block is what its parts are: the frame of a defined door is in
    /// `class(door)`, and everything in a group is in the group's name. `not` is the plain opposite, so
    /// `not kind(roof)` leaves out the walls of a dormer in the roof as well.
    pub fn selects(&self, by: &Selector, inst: InstId) -> bool {
        let any = |test: &dyn Fn(InstId, &DrawInst) -> bool| {
            self.lineage(inst).any(|(id, info)| test(id, info))
        };
        match by {
            Selector::All => true,
            Selector::Block(b) => *b == inst || any(&|id, _| id == *b),
            Selector::Kind(k) => any(&|_, i| i.kind == *k),
            Selector::Class(c) => any(&|_, i| i.class == *c),
            Selector::Tag(t) => any(&|_, i| i.tags.contains(t)),
            // Each part has storeys of its own (4.1): a rail on the upper floor is not in the lower storey.
            Selector::Storey(s) => self.insts.get(&inst).is_some_and(|i| i.storeys.contains(s)),
            Selector::Not(a) => !self.selects(a, inst),
            Selector::And(a, b) => self.selects(a, inst) && self.selects(b, inst),
            Selector::Or(a, b) => self.selects(a, inst) || self.selects(b, inst),
        }
    }
}
