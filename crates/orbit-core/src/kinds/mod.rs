//! Work package: foundation. The kind registry: schemas (2.3), the kind trait and what its methods return, the multi-block
//! layouts and their solver traits (2.7), the catalogue, and the stub solvers of 15.2.
//!
//! A package adds a kind, or puts its solver in place of a stub, in the `register` function of a file it owns. Nobody
//! edits this file to do so.
//!
//! # How to write a kind
//!
//! `tests/engine_guide.rs` holds a complete example that is compiled and tested: `deck`, a slab that hosts, covers and is cut,
//! and `hatch`, which is put in it and cuts a hole. Start from a copy of the one that is nearer to what you write. What
//! follows says what each part is for and what it may do. Numbers in brackets are sections of `docs/ARCHITECTURE.md`.
//!
//! ## The rules that hold for every method
//!
//! - **A kind reads everything through [`Cx`].** What it reads is recorded, and the method runs again when one of those
//!   values has changed. So a method is a pure function of its reads: no state in the kind's struct besides its schema, no
//!   clock, no chance, no walk over a hash map, `libm` for `sin` and its like. The engine calls a method whenever it likes,
//!   once per revision at the most, and in an order that nobody may count on.
//! - **`Err(Blocked)` comes from [`Cx`] and from nowhere else.** Hand on with `?` what a read gives. For a mistake that the
//!   kind finds itself, return what [`Cx::fail_at`] (at a field), [`Cx::block`] (at the block) or [`Cx::fail`] (a whole
//!   [`Diag`](crate::diag::Diag)) give: they emit the diagnostic. A `Blocked` made in another way is reported as
//!   `E-INTERNAL`.
//! - **A mistake is reported once, by the method that finds it.** Whoever reads the value of a blocked method is blocked by
//!   the same cause and says nothing more. Two methods that need the same check share a method of the struct: the same code
//!   at the same field of the same block is one diagnostic (2.8).
//! - **No panic.** One is caught and becomes `E-INTERNAL` with the name of the method, and the other blocks stand; still it
//!   is a defect of the kind. No `unwrap`, no index that input decides, no division by a parameter that its range lets be 0.
//! - Lengths are metres, angles are radians, z is up, a level is an elevation. Messages print lengths through `units`; a fix
//!   writes them with [`written`](crate::eval::written).
//!
//! ## The schema
//!
//! Build it once, in `register`, with the functions of [`base`]: [`base::schema`], [`base::param`] and the methods that
//! follow it (`required`, `or`, `or_word`, `or_module`, `within`, `clause`, `handed`), [`base::one_of`], [`base::or_auto`],
//! [`base::extent_anchors`]. [`Catalog::mistakes`] finds what is wrong with it.
//!
//! - `class` decides more than any other field: the contract parameters ([`ClassParams`]), whether a block is `in` a face
//!   (`ClassSpec::hosts_in` is not empty: the kind then has `in` and a `Pos` for `at`), margins and fill of its void, its
//!   schedule and its obligations. The classes are fixed (8.6).
//! - `params` are the kind's own. **Leave out** what every physical kind has: `material`, `materials`, `tags`, `hidden`,
//!   `rules`, `automatic`, `clear`, `through`, `under`, `cut_by`, `fuse`, `mark`, `data`, `role`; and for one that is not hosted `on`, `at`,
//!   `facing`, `rotated`, `against`, `side`, `base`, `datum`, and `height` and `top` unless its class is floor, roof or
//!   stair. One that is listed all the same takes the place of that of the class, to give it a default or a range.
//! - A default is `Required`, a value, one by module, an expression ([`DefaultSpec::Expr`], which may read `self`, `host` and
//!   `parent`), or `Auto`: not set, and the kind sees to it. A parameter whose type has the word `auto` in it
//!   (`or_auto(Type::Height)`, `.or_word("auto")`) shows it to the author; both read as `None` through [`Cx::param_opt`].
//! - `hard` stops the block with `E-RANGE` before any method sees the value; `soft` warns. A bound here is what keeps a loop
//!   in a method short, so give one to everything that is divided by or counted with.
//! - `outputs`: values that others read as `d.area`. All outputs of one [`OutputGroup`] are computed by one call and have one
//!   stage: 1 when own parameters and other stage 1 values are enough, 2 when the position, a level or a layout is read, 5
//!   when solids are. An output with the name of a parameter is that parameter's resolved value (`stair.riser_count`): others
//!   read the output, and [`Cx::param`] still gives what was written. `base`, `top`, `height`, `bounds` and `mirrored` are
//!   there for every physical block; do not list them.
//! - `anchors`: every name that [`BlockKind::anchor`] answers to, or the checker refuses it before the kind is asked.
//! - `roles`: one per material. `material:` sets the primary ones. The default material of a role is looked up in
//!   [`base::default_material`], which has every role of section 8.
//! - `flags`: `physical` for all that has a body or may be placed; `covers` for a floor or a roof; `gross` for a kind made of
//!   thin members; `plan` with [`BlockKind::member`]; `may_be_empty` when no cells at all are right.
//! - `auto_top` names the parameter that is `auto` until a cover or a level resolves it (4.5), and `under` says whether a
//!   cover trims the block or sets its top.
//! - `generates` lists each (key, kind) that `expand` may give. One that is not listed is an internal error.
//!
//! ## The methods, by stage
//!
//! | Method | Stage | Says | Default |
//! |---|---|---|---|
//! | `expand` | 0 | the blocks that this one generates | none |
//! | `outputs` | 1, 2 or 5 | one group of outputs | has to be written |
//! | `plan_extent` | 1 | the plan rectangle in the own frame | has to be written |
//! | `place` | 2 | where it is in its context, in plan | `on`, `in`, `against`, `at`, `along`, `from … to` |
//! | `vertical` | 2 | base, and top unless it is `auto` | `on`, `base`, `height`, `top`, `size`, `sill`, `head` |
//! | `layout` | 2 | what the other methods share | nothing |
//! | `edges` | 2 | the plan edges and how far the faces are from them | a path or a closed `outline` |
//! | `anchors`, `anchor` | 2 | names, and one of them | have to be written; [`Cx::standard_anchor`] does most |
//! | `footprint` | 2 | the plan region in the world | the plan rectangle |
//! | `member` | 2 | what a wall-like kind is in plan | not one |
//! | `cap_mode`, `soffit` | 2 | how it is capped; how low it hangs over a region | the schema's; (base, top) |
//! | `targets` | 2 | whom it may cut, rather too many than too few | host, declared, automatic |
//! | `envelope` | 3 | the gross parts | has to be written |
//! | `cover` | 3 | the region under it | below each cell of the envelope |
//! | `claims` | 3 | the holes it makes in others | the hosted void, declared and automatic passages |
//! | `present` | 5 | schedule row, clearances, rule facts, handles | nothing |
//! | `symbol` | 5 | what it draws in one view | its solids, projected |
//!
//! Write a method only where the default is wrong. The defaults handle mirrors, groups, definitions and paths, and a kind
//! that places itself has all of that to do again.
//!
//! ## What a method may read
//!
//! | In | May be called | What goes wrong otherwise |
//! |---|---|---|
//! | every method | `inst`, `param`, `param_opt`, `param_raw`, `param_part`, `material`, `definition`, `diag` and the others that report | |
//! | `expand` | nothing else: it reads own parameters only | a search for blocks would run every loop of the document (3.2) |
//! | `plan_extent` | `own_outline`, `own_path`; `plan_extent_of`, `param_of`, `value_of` for stage 1 outputs. Of a size written as a tuple, `param_part(name, 0)` and `(name, 1)` and never `param(name)` | `E-CYCLE` when the height of the block depends on its place |
//! | `outputs` of stage 1 | the same | the same |
//! | `place`, `footprint`, `edges` | the above, `plan_of`, `plan_frame_of`, `edges_of`; `anchor_of` for its plan position. No height: not `base_of`, `top_of`, `placed_of` | the same |
//! | `vertical` | `standing`, `base_of`, `top_of`, `underside_of`, `next_storey`, `storey_levels`. Not its own place | the same |
//! | `member`, `soffit` | own `footprint_of`, `vertical_of`, `level_under`, `plan_role_of`; not `top_of` in `member` | the same, in the plan of the level |
//! | `layout`, `anchor`, `targets`, `outputs` of stage 2 | all of the above and `top_of`, `top_of_seg`, `placed_of`, `local_of`, `layout_of`, `footprint_of`, `member_of`, `instances`, `children_of`, `level_plan`, `rooms`, `roof_layout`, `soffit_of`, `body_of` | |
//! | `envelope` | all of stage 2, and `joints` for this block | `E-STAGE` for `shell`, `solid_of` |
//! | `cover` | all of stage 2, and `standard_cover`, which reads the own envelope | `E-STAGE` |
//! | `claims` | all of stage 2, `shell` for the own shell, `standard_claims` | `E-STAGE` for the shell or the solid of another |
//! | `present`, `symbol`, `outputs` of stage 5 | everything, `solid_of` too | |
//!
//! `E-STAGE` is refused where the read is made (`Query::may_read`). Within stages 0 to 2 nothing is refused: a read that comes
//! round to itself is an `E-CYCLE`, and the author is told that a value of the document depends on itself. If the document is
//! innocent, the kind has read too much. The table of read sets in 3.2 is the contract; test it with
//! [`Engine::reads_of`](crate::eval::Engine::reads_of).
//!
//! ## Reading other blocks
//!
//! - [`Cx::value_of`] is `b.name` as the language reads it: resolved, in the world. [`Cx::param_of`] is what was written or
//!   defaulted, `None` while it is `auto`. In a layout prefer the second: it can take part in fewer cycles.
//! - [`Cx::instances`] with a [`Filter`] finds blocks by kind, class or flag, in document order. `near` asks for the extents of
//!   all of them, so it belongs in `targets`, `envelope` and later.
//! - **Publishing a layout.** `layout` returns an `Arc` of any type of the kind's own, public in its file. It is computed once
//!   and read with [`Cx::layout_of`]`::<T>(inst)`, by the kind's own methods, by the children it generates and by other kinds.
//!   Before you read that of another block, look at [`Cx::kind_of`]: a layout of another type than was asked for is an internal
//!   error. The type needs no comparison: whoever read it runs again when anything that it was made from has changed, so keep
//!   apart what changes often from what is read by many.
//! - The multi-block layouts are those of the solvers in [`Solvers`]. A package that has one sets it in its `register`:
//!   `cat.solvers.roofs = Arc::new(…)`. In a solver `cx.inst()` is the level, the main roof or the member that was asked about.
//!
//! ## Frames and shapes
//!
//! - The own frame has +x to the right, +y forward and +z up, with its origin where `at` is, at the base. A block that is `in`
//!   an upright face has x along the face, y **into** the host, and z up; in a floor or a roof plane z is up the face, so take
//!   the size along it from [`Cx::own_height`] and not from the elevations.
//! - Build in the own frame and place the result with `cx.placed_of(me)?.frame`. It may be a reflection: `Frame::point`,
//!   `Frame::vector` and `Solid::prism_in` take care of that, a cross product of your own does not.
//! - [`Cx::param`] gives points and paths in the world; [`Cx::param_raw`] as written; [`Cx::own_outline`] and [`Cx::own_path`]
//!   in the own frame, whether they were written there or name points of the world.
//! - Each [`Part`] has one material and one role. `piece` is the index of the segment for a wall, one per run for a `gross`
//!   kind, and else 0. Parts of one envelope may touch and may not overlap.
//!
//! ## Holes
//!
//! A kind never cuts itself. It makes its gross shape, and the engine takes away what the claims of others name.
//!
//! - A hosted kind has its hole from [`Cx::standard_claims`]: as wide as its plan extent, or as its output `rough_width` when
//!   the schema has one, and from its base to its top. One that overrides `claims` begins with the standard ones.
//! - More holes are more [`Claim`]s. The target has to be among `targets` (a kind that names none is not asked for claims),
//!   the region bounded by planes with their normals outward, and the [`VoidRole`] says what it is owed (12.3). Claims on one
//!   block may overlap: each takes what the earlier ones left.
//! - The host says with [`Anchor::host`] what bounds a hole in a face: the standard anchors give
//!   [`HostForm::Slab`]; glazing gives `Framed` with its bays, a roof plane `Sloped`.
//!
//! ## Diagnostics with fixes
//!
//! ```ignore
//! // Stops the block, at the field that is wrong.
//! let Some(path) = cx.own_outline("outline")?.filter(|p| p.closed) else {
//!     return Err(cx.fail_at("outline", codes::E_PATH, "the `outline` of a `deck` is a closed path".into()));
//! };
//! // Goes on. The fix is an edit that an editor can apply, and belongs to the diagnostic emitted last.
//! cx.remark(Some("thickness"), codes::W_RANGE_UNUSUAL, message);
//! cx.offer(format!("make it {} thick", written(least)), "thickness", Some(&written(least)));
//! ```
//!
//! The code is a constant of [`codes`](crate::diag::codes) and its first letter is the severity. A message says what is wrong
//! in the words of the document and what would be right, in one sentence without a capital or a full stop. A fix that cannot be
//! written as one parameter of the block is built as a [`Fix`](crate::diag::Fix) and given with [`Cx::fail`] or [`Cx::diag`].
//!
//! ## Testing
//!
//! Make a catalogue, evaluate a source with [`Model::evaluate`](crate::eval::Model::evaluate) and look at the bodies, the claims,
//! the presentations and the diagnostics; `tests/engine_guide.rs` does it in a dozen lines without help, and
//! `tests/engine_common` (`mod engine_common;`) has more: `Site` edits a document, `Site::check_scratch` compares what the
//! engine kept with a model from scratch, `sound` checks the invariants K1 to K6 of every body. Each kind should have:
//!
//! 1. the volumes and the bounds of a plain block, worked out by hand;
//! 2. the same block turned by an odd angle, and in a group with `mirror: x` and `mirror: y`: the same volumes;
//! 3. every diagnostic, with the field it stands at, and that its fix mends it;
//! 4. its row of the read sets of 3.2, with `reads_of`;
//! 5. a few edits, each followed by `check_scratch`;
//! 6. [`Catalog::mistakes`], empty.

use std::any::Any;
use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use orbit_base::bundle::{ClearanceKind, EdgeKind, ObligationClass, StairRow, VoidRole};
pub use orbit_base::class::{ClassSpec, Expect};
pub use orbit_base::draw::Symbol2;
pub use orbit_base::rules::RuleDef;

use crate::doc::Record;
use crate::eval::{Anchor, Cx, Eval, Filter, HostForm, Local};
use crate::expr::Expr;
use crate::ids::{InstId, KindRef, MaterialId, Sym};
use crate::kernel::{Cell, ConvexRegion, Region2, Solid};
use crate::num::{from_lattice, Frame, Plane, Rect2, V2, V3};
use crate::types::Type;
use crate::value::{Path2, Value};

pub mod annotate;
pub mod base;
pub mod defined;
pub mod floor;
pub mod glazing;
pub mod opening;
pub mod plan;
pub mod roof;
pub mod site;
pub mod solids;
pub mod stair;
pub mod structure;
pub mod wall;

// ---- Parameters, classes and schemas (2.3) ----

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamSpec {
    pub name: Sym,
    pub ty: Type,
    pub default: DefaultSpec,
    /// outside: error E-RANGE, the block is blocked
    pub hard: Option<(Value, Value)>,
    /// outside: warning W-RANGE-UNUSUAL
    pub soft: Option<(Value, Value)>,
    /// a value list; `any` set admits other values with a warning
    pub choices: Option<Vec<Value>>,
    pub any: bool,
    pub step: Option<Value>,
    /// may be written as a clause
    pub clause: Option<RelWord>,
    /// an enum reported swapped for a mirrored instance (4.2)
    pub handed: bool,
    /// an enum the checker's expectations depend on; copied to InstFacts (12.1)
    pub fact: bool,
    pub since: u16,
    pub doc: Sym,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DefaultSpec {
    Required,
    Value(Value),
    /// chosen by `document.module` (4.8)
    Module {
        metric: Value,
        imperial: Value,
    },
    /// OIL source, evaluated hygienically: built-ins, `self`, `host`, `parent` only
    Expr(Sym),
    /// the kind or the engine computes it; the resolved value is readable under the same name
    Auto,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RelWord {
    On,
    In,
    Against,
    At,
    Along,
    From,
    To,
    Through,
    Under,
    Joins,
    Within,
    Facing,
    Rotated,
    Of,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputSpec {
    pub name: Sym,
    pub ty: Type,
    pub group: OutputGroup,
    /// stage 1, 2 or 5 (3.2)
    pub stage: u8,
    pub doc: Sym,
}

/// outputs in one group are computed together (3.2)
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct OutputGroup(pub u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum AnchorClass {
    Point,
    Edge,
    Face,
}

/// `top_face`; `south`; `south.inside`; `tread[i]`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnchorName {
    Fixed(Sym),
    PerEdge,
    PerEdgeInside,
    Indexed(Sym),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnchorSpec {
    pub name: AnchorName,
    pub class: AnchorClass,
    pub doc: Sym,
}

/// a cell role; `material:` sets primary roles only (4.8)
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleSpec {
    pub name: Sym,
    pub primary: bool,
}

/// what an automatic or declared `under` does to a block (4.5)
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CapMode {
    Trim,
    Resolve,
}

/// Encloses: closes floors, rooms and roof outlines (wall, glazing, a mass that says so). Bounds: rooms only (4.7)
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PlanRole {
    None,
    Encloses,
    Bounds,
}

/// All: a floor or roof. Children: a dormer, whose cover caps only the walls it generates (6.7)
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Covers {
    No,
    All,
    Children,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct KindFlags {
    pub physical: bool,
    pub site: bool,
    pub annotation: bool,
    /// an instance may rightly produce no cells (a railing beside a wall)
    pub may_be_empty: bool,
    pub plan: PlanRole,
    /// blocks with `top: auto` stop under a cover (4.5)
    pub covers: Covers,
    /// made of thin members (glazing, railing): its passage through another block is the prism of each run, and its
    /// cells carry the run's index as `part` (4.5, 12.3)
    pub gross: bool,
    /// drawn dashed on plans cut below it (13.5)
    pub plan_above: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KindSchema {
    pub name: Sym,
    pub class: Sym,
    pub version: u16,
    pub flags: KindFlags,
    /// the kind's own; the class's contract parameters are merged in when registered
    pub params: Vec<ParamSpec>,
    pub outputs: Vec<OutputSpec>,
    pub anchors: Vec<AnchorSpec>,
    /// the keys of `materials` and of rule measurements
    pub roles: Vec<RoleSpec>,
    /// what a cover does to this kind (4.5); an instance may differ (`cap_mode`)
    pub under: CapMode,
    /// the parameter that defaults to `auto` and is resolved under a cover, if any
    pub auto_top: Option<Sym>,
    /// (child key, kind) of everything `expand` may emit
    pub generates: Vec<(Sym, KindRef)>,
    /// obligations beyond the class's (12.3)
    pub expects: Vec<Expect>,
}

/// The half only the engine and the type checker read, keyed by class name in the catalogue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClassParams {
    /// the contract parameters every kind of the class has (8.6)
    pub params: Vec<ParamSpec>,
    pub plan: PlanRole,
}

pub struct Catalog {
    pub version: u16,
    pub kinds: BTreeMap<Sym, Arc<dyn BlockKind>>,
    pub classes: BTreeMap<Sym, ClassSpec>,
    pub class_params: BTreeMap<Sym, ClassParams>,
    /// definitions shipped with the catalogue version, written in OIL (9.4)
    pub prelude: Vec<Record>,
    pub rules: Vec<RuleDef>,
    /// the three multi-block solvers, as trait objects (2.7)
    pub solvers: Solvers,
}

impl Default for PlanRole {
    fn default() -> PlanRole {
        PlanRole::None
    }
}

impl Default for Covers {
    fn default() -> Covers {
        Covers::No
    }
}

/// The one catalogue version there is (10.5, "Versioning").
pub const CATALOG_VERSION: u16 = 1;

impl Catalog {
    /// The catalogue built into the program: the class table, the rule registry, the stub solvers, and whatever the
    /// kind files register. Sections 2.3 and 9.9.
    ///
    /// `Catalog.version` is the version returned, always [`CATALOG_VERSION`], and not the one asked for: a caller compares
    /// it with the version its document pins and, when they differ, opens the document read-only with `E-CATALOG-NEWER`
    /// (10.5).
    pub fn builtin(version: u16) -> Arc<Catalog> {
        let mut cat = Catalog {
            version: CATALOG_VERSION,
            kinds: BTreeMap::new(),
            classes: orbit_base::class::class_table()
                .into_iter()
                .map(|c| (c.name.clone(), c))
                .collect(),
            class_params: BTreeMap::new(),
            prelude: Vec::new(),
            rules: orbit_base::rules::rule_registry(),
            solvers: Solvers {
                plan: Arc::new(StubPlanSolver),
                joints: Arc::new(StubJointSolver),
                roofs: Arc::new(StubRoofSolver),
            },
        };
        base::register(&mut cat);
        defined::register(&mut cat);
        wall::register(&mut cat);
        opening::register(&mut cat);
        glazing::register(&mut cat);
        floor::register(&mut cat);
        plan::register(&mut cat);
        solids::register(&mut cat);
        site::register(&mut cat);
        structure::register(&mut cat);
        roof::register(&mut cat);
        stair::register(&mut cat);
        annotate::register(&mut cat);
        Arc::new(cat)
    }
}

impl Catalog {
    /// What is wrong with the schemas of this catalogue, one sentence each, by kind. "A kind's value names, anchor names and
    /// generated child keys form one namespace, checked when the catalogue is built" (3.1 rule 4), and the other things that
    /// the engine relies on. Empty for a catalogue that may be used; the tests of a kind ask for it.
    pub fn mistakes(&self) -> Vec<String> {
        let mut found = Vec::new();
        for (key, kind) in &self.kinds {
            let s = kind.schema();
            let mut say = |what: String| found.push(format!("`{key}`: {what}"));
            if *key != s.name {
                say(format!("its schema calls it `{}`", s.name));
            }
            let class = self.class_params.get(&s.class).filter(|_| self.classes.contains_key(&s.class));
            if class.is_none() {
                say(format!("there is no class `{}`", s.class));
            }
            let params = || s.params.iter().chain(class.into_iter().flat_map(|c| &c.params));
            let mut names: BTreeMap<&str, &str> = BTreeMap::new();
            for p in &s.params {
                if names.insert(&p.name, "parameters").is_some() {
                    say(format!("two parameters are called `{}`", p.name));
                }
            }
            names.extend(params().map(|p| (&*p.name, "parameters")));
            let mut stages: BTreeMap<OutputGroup, u8> = BTreeMap::new();
            for o in &s.outputs {
                // "An output may share a parameter's name when it is that parameter's resolved value."
                if names.insert(&o.name, "outputs").is_some_and(|other| other != "parameters") {
                    say(format!("two outputs are called `{}`", o.name));
                }
                if !matches!(o.stage, 1 | 2 | 5) {
                    say(format!("the output `{}` is of stage {}, and there are 1, 2 and 5", o.name, o.stage));
                }
                if *stages.entry(o.group).or_insert(o.stage) != o.stage {
                    say(format!("the outputs of group {} are of more than one stage", o.group.0));
                }
            }
            let fixed = s.anchors.iter().filter_map(|a| match &a.name {
                AnchorName::Fixed(n) => Some((&**n, "anchors")),
                _ => None,
            });
            for (name, what) in fixed.chain(s.generates.iter().map(|(n, _)| (&**n, "generated blocks"))) {
                if let Some(other) = names.insert(name, what) {
                    say(format!("`{name}` is among its {other} and among its {what}"));
                }
            }
            for (key, kind) in &s.generates {
                if matches!(kind, KindRef::Builtin(k) if !self.kinds.contains_key(k)) {
                    say(format!("it generates `{key}`, whose kind is not in the catalogue"));
                }
            }
            if let Some(top) = s.auto_top.as_ref().filter(|t| !params().any(|p| p.name == **t)) {
                say(format!("its automatic top `{top}` is none of its parameters"));
            }
            if s.flags.physical && !s.flags.may_be_empty && s.roles.is_empty() {
                say("it has a body and no role for its cells".into());
            }
        }
        found
    }
}

// ---- The kind trait and what its methods return (2.7) ----

pub trait BlockKind: Send + Sync + 'static {
    fn schema(&self) -> &KindSchema;
    /// Stage 0. Sub-blocks this block generates (a stair's rails, a dormer's walls). Reads own parameters only.
    fn expand(&self, cx: &mut Cx) -> Eval<Vec<ChildSpec>> {
        Ok(Vec::new())
    }
    /// Stage 1, 2 or 5 (OutputSpec.stage). One group of outputs.
    fn outputs(&self, cx: &mut Cx, group: OutputGroup) -> Eval<Vec<(Sym, Value)>>;
    /// Stage 1. The nominal plan bounding rectangle in the own frame. Never reads `top`, `height` or the up component of a size.
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2>;
    /// Stage 2. Where the block is in its context. The default resolves the standard relation clauses (4.2, 4.3).
    fn place(&self, cx: &mut Cx) -> Eval<Local> {
        cx.standard_placement()
    }
    /// Stage 2. The nominal vertical extent: the base elevation and, unless the top is `auto`, the top elevation.
    /// Reads own parameters and the `Top` of what the block stands on; never its own plan position, except
    /// when it stands on a sloped face (3.2). The default reads `on`, `base`, `from … to`, `height`, `top`, `size`.
    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        cx.standard_vertical()
    }
    /// Stage 2, memoised per instance. A kind's own typed layout (a stair's flights, a glazing run's bays), read by its
    /// other methods and by its generated children through `cx.layout_of::<T>(inst)`. Default: none.
    fn layout(&self, cx: &mut Cx) -> Eval<Arc<dyn Any + Send + Sync>> {
        Ok(Arc::new(()))
    }
    /// Stage 2. The names of this instance's anchors, and one anchor on demand. Anchors are nominal:
    /// they ignore joins, voids and caps.
    fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>>;
    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor>;
    /// Stage 2. The edges of the plan of a kind with an outline or a path, and the faces along them, in the own frame: what
    /// the anchors "per plan edge, by label" are made from (4.3). A wall says here how far its faces are from its path. It
    /// never reads an elevation. Default: a path without thickness, or a closed `outline` or `profile`.
    fn edges(&self, cx: &mut Cx) -> Eval<Option<EdgeFaces>> {
        cx.standard_edges()
    }
    /// Stage 2. The nominal plan footprint in the world. Never reads `top`. Default: the plan extent, placed.
    fn footprint(&self, cx: &mut Cx) -> Eval<Arc<Region2>> {
        cx.standard_footprint()
    }
    /// Stage 2. For a wall-like kind: its path, face offsets and vertical range (4.6). Reads own parameters only.
    fn member(&self, cx: &mut Cx) -> Eval<Option<PlanMember>> {
        Ok(None)
    }
    /// Stage 2. This instance's cap mode; the default is the schema's (an `extrude` is Trim with `axis: up`, Resolve otherwise).
    fn cap_mode(&self, cx: &mut Cx) -> Eval<CapMode> {
        cx.standard_cap_mode()
    }
    /// Stage 2. The lowest and highest elevation of this block's underside over a plan region, or None when it
    /// does not lie over it. Default: (base, top) of the nominal extent where the footprints overlap.
    fn soffit(&self, cx: &mut Cx, over: &Region2) -> Eval<Option<(f64, f64)>> {
        cx.standard_soffit(over)
    }
    /// Stage 2. A superset of the blocks this one may claim on, from parameters, footprints and elevations.
    fn targets(&self, cx: &mut Cx) -> Eval<Vec<InstId>> {
        cx.standard_targets()
    }
    /// Stage 3. The gross shape, before anything is cut from it.
    fn envelope(&self, cx: &mut Cx) -> Eval<Envelope>;
    /// Stage 3. The region under this block, offered to blocks capped by it. Default: under each envelope cell.
    fn cover(&self, cx: &mut Cx) -> Eval<Vec<ConvexRegion>> {
        cx.standard_cover()
    }
    /// Stage 3. Holes this block makes in others. Reads its own shell and layouts, never another solid.
    fn claims(&self, cx: &mut Cx) -> Eval<Vec<Claim>> {
        cx.standard_claims()
    }
    /// Stage 5. Schedule row, clearance zones, rule facts, handles. May read final solids.
    fn present(&self, cx: &mut Cx) -> Eval<Presentation> {
        Ok(Presentation::default())
    }
    /// Stage 5. The plan symbol for one view; `None` means "project my solids".
    fn symbol(&self, cx: &mut Cx, view: &ViewCx) -> Eval<Option<Symbol2>> {
        Ok(None)
    }
}

/// The plan edges of a block, in its own frame, and how far the faces along each are from the edge. The right of travel is
/// the outside.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EdgeFaces {
    pub path: Arc<Path2>,
    // per edge, to the face on that side; both 0 for the rim of a slab, which has one face
    pub left: Vec<f64>,
    pub right: Vec<f64>,
    /// per edge, what a void in its faces is bounded by (4.4); an edge that is not in the list hosts through to its other face
    pub host: Vec<HostForm>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChildSpec {
    pub key: Sym,
    pub kind: KindRef,
    pub fields: BTreeMap<Sym, Expr>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Part {
    pub solid: Solid,
    pub material: MaterialId,
    pub role: Sym,
    /// the kind's own grouping (a run, a flight), else 0; copied to `CellTag.part`
    pub piece: u16,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize)]
pub struct Envelope {
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Claim {
    pub target: InstId,
    pub region: Vec<ConvexRegion>,
    pub role: VoidRole,
    /// the host face a hosted void lies in; None: no H1 is owed. Margins and fill are the class's,
    /// never the claim's (2.3)
    pub face: Option<Sym>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize)]
pub struct Presentation {
    /// schedule cells, unformatted (13.8)
    pub row: Vec<(Sym, Value)>,
    pub clearances: Vec<Clearance>,
    pub rules: Vec<RuleFact>,
    pub handles: Vec<Handle>,
    /// a stair's layout statement for the proof bundle (12.1), from its `layout`
    pub stair: Option<StairRow>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Clearance {
    pub name: Sym,
    pub kind: ClearanceKind,
    pub cells: Vec<Cell>,
    pub required: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RuleFact {
    pub rule: Sym,
    /// None: the checker measures it (7.2)
    pub measured: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Motion {
    Line(V3),
    Arc { centre: V3, normal: V3 },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Handle {
    pub at: V3,
    pub base: Option<V3>,
    pub motion: Motion,
    pub param: Sym,
    /// parameter change per unit of drag; None: derived from how the instance is positioned (1 from
    /// a fixed edge, 2 when centred)
    pub scale: Option<f64>,
}

/// what a symbol may depend on; the key of the Symbol query
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ViewCx {
    /// plan | roof_plan | site_plan
    pub kind: Sym,
    pub scale: f64,
    /// coarse | medium | fine, from the scale (13.5)
    pub detail: Sym,
    /// cut | above | below: where the instance is relative to the view's cut
    pub state: Sym,
    pub level: Option<InstId>,
    /// the cut elevation, for break lines
    pub cut: Option<f64>,
}

// ---- The multi-block layouts (2.7) ----

/// Stage 2, per instance of a wall-like kind (wall, glazing, parapet, railing), and of a mass with `plan: encloses`
/// or `plan: divider`: what it is in plan.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlanMember {
    pub inst: InstId,
    pub role: PlanRole,
    /// the level it stands on, directly or through its support
    pub level: Option<InstId>,
    // from the block's own `Vertical`; `top` is None while the parameter is `auto` (4.5)
    pub base: f64,
    pub top: Option<f64>,
    pub segs: Vec<MemberSeg>,
    /// a block that closes by its whole footprint: its convex pieces; empty for a path member
    pub mass: Vec<Vec<V2>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MemberSeg {
    pub label: Option<Sym>,
    // the path edge, world
    pub a: V2,
    pub b: V2,
    // distances from the path edge to the two nominal faces
    pub left: f64,
    pub right: f64,
    /// a per-edge override
    pub top: Option<f64>,
    /// the nominal footprint: square at free ends, mitred at the path's own corners
    pub strip: Vec<V2>,
}

/// Stage 2, per level: floors and what encloses them (4.7). Reads members with `PlanRole::Encloses` only.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LevelPlan {
    pub level: InstId,
    /// enclosed regions, in canonical order
    pub regions: Vec<PlanRegion>,
    /// each floor on the level with its resolved outline
    pub floors: Vec<(InstId, Arc<Path2>)>,
    /// per floor: outline sub-ranges that no enclosing member stands on or passes (4.7)
    pub free_edges: Vec<(InstId, Vec<EdgeRun>)>,
    /// (member, segment) with `top: auto` that an automatic floor here covers
    pub interior: Vec<(InstId, u32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlanRegion {
    pub outline: Arc<Path2>,
    pub bounded_by: Vec<(InstId, u32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EdgeRun {
    pub edge: u32,
    pub from: f64,
    pub to: f64,
    /// `west`; `west_1`, `west_2` when an edge is split
    pub name: Sym,
}

/// Stage 2, per level: rooms (4.7). Reads enclosing and bounding members, obstacles and `boundary` lines; never wells.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Rooms {
    pub level: InstId,
    pub pieces: Vec<RoomPiece>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RoomPiece {
    pub outline: Arc<Path2>,
    pub leak: Option<(V2, V2)>,
    pub bounded_by: Vec<InstId>,
}

/// Stage 3, per wall-like instance: how its ends and crossings are cut (4.6). Reads `PlanMember`s and resolved tops.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MemberJoints {
    pub inst: InstId,
    /// per segment, height bands bottom up
    pub segs: Vec<Vec<JointBand>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct JointBand {
    pub z0: f64,
    pub z1: f64,
    // the cutting plane and what is met
    pub start: Option<(Plane, InstId)>,
    pub end: Option<(Plane, InstId)>,
    /// what else is cut out of the segment, by the member it is cut by: where one runs through and splits this one, and at
    /// an end that meets a corner, where one plane does not make the joint
    pub gaps: Vec<(ConvexRegion, InstId)>,
}

/// Stage 2, per roof assembly (keyed by its main roof) and per dormer: 6.1 to 6.7.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RoofLayout {
    // the main roof, then joined roofs in document order
    pub main: InstId,
    pub members: Vec<InstId>,
    pub parts: Vec<RoofPart>,
    /// the union of footprints: the wall line
    pub outline: Arc<Path2>,
    /// the top surface as trimmed by assembly, in plan, one per (part, plane)
    pub faces: Vec<RoofFace>,
    pub plate: f64,
    pub ridge: f64,
    pub eave: f64,
    /// a dormer's layout: its attic polygon (6.7), which bounds its `Room` claim
    pub attic: Option<Vec<V2>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RoofPart {
    pub roof: InstId,
    /// F, extension included (6.4)
    pub footprint: Vec<V2>,
    // convex pieces: overhang strips and corners; run-out strips (6.5)
    pub ring: Vec<Vec<V2>>,
    pub runout: Vec<Vec<V2>>,
    pub edges: Vec<RoofEdge>,
    pub thickness: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RoofEdge {
    pub kind: EdgeKind,
    pub label: Option<Sym>,
    pub a: V2,
    pub b: V2,
    pub plate: f64,
    pub pitch: f64,
    /// second pitch and where it takes over
    pub upper: Option<(f64, f64)>,
    pub overhang: f64,
    /// sub-ranges and the wall or glazing beneath or abutted
    pub over: Vec<(f64, f64, InstId)>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RoofFace {
    pub part: u32,
    /// the edge the plane rises from; None on a flat roof, whose one plane rises from none
    pub edge: Option<u32>,
    pub label: Option<Sym>,
    pub plane: Plane,
    pub frame: Frame,
    /// convex plan pieces
    pub plan: Vec<Vec<V2>>,
}

pub trait PlanSolver: Send + Sync {
    fn level_plan(&self, cx: &mut Cx, level: InstId) -> Eval<LevelPlan>;
    fn rooms(&self, cx: &mut Cx, level: InstId) -> Eval<Rooms>;
}

pub trait JointSolver: Send + Sync {
    fn joints(&self, cx: &mut Cx, member: InstId) -> Eval<MemberJoints>;
}

pub trait RoofSolver: Send + Sync {
    fn layout(&self, cx: &mut Cx, roof: InstId) -> Eval<RoofLayout>;
}

#[derive(Clone)]
pub struct Solvers {
    pub plan: Arc<dyn PlanSolver>,
    pub joints: Arc<dyn JointSolver>,
    pub roofs: Arc<dyn RoofSolver>,
}

// ---- Stub solvers (15.2): something to run against until the packages register theirs ----

/// The blocks of a kind that stand on a level, with the outline each was given.
fn given_outlines(cx: &mut Cx, kind: &str, level: InstId) -> Eval<Vec<(InstId, Arc<Path2>)>> {
    let wanted = Filter { kind: Some(KindRef::Builtin(kind.into())), ..Filter::default() };
    let mut found = Vec::new();
    for i in cx.instances(&wanted)?.iter() {
        if cx.param_of::<InstId>(*i, "on")? != Some(level) {
            continue;
        }
        if let Some(outline) = cx.param_of::<Arc<Path2>>(*i, "outline")? {
            found.push((*i, outline));
        }
    }
    Ok(found)
}

/// A plan solver that returns the outlines given to it: a floor's written `outline`, a space's stated one. Section 15.2.
pub struct StubPlanSolver;

impl PlanSolver for StubPlanSolver {
    fn level_plan(&self, cx: &mut Cx, level: InstId) -> Eval<LevelPlan> {
        let floors = given_outlines(cx, "floor", level)?;
        Ok(LevelPlan { level, regions: Vec::new(), floors, free_edges: Vec::new(), interior: Vec::new() })
    }

    fn rooms(&self, cx: &mut Cx, level: InstId) -> Eval<Rooms> {
        let piece = |(_, outline)| RoomPiece { outline, leak: None, bounded_by: Vec::new() };
        let pieces = given_outlines(cx, "space", level)?.into_iter().map(piece).collect();
        Ok(Rooms { level, pieces })
    }
}

/// A joint solver that butts everything square. Section 15.2.
pub struct StubJointSolver;

impl JointSolver for StubJointSolver {
    fn joints(&self, cx: &mut Cx, member: InstId) -> Eval<MemberJoints> {
        let count = cx.member_of(member)?.map_or(0, |m| m.segs.len());
        let z0 = cx.base_of(member)?;
        let mut segs = Vec::with_capacity(count);
        for (seg, _) in (0u32..).zip(0..count) {
            let z1 = cx.top_of_seg(member, seg)?;
            segs.push(vec![JointBand { z0, z1, start: None, end: None, gaps: Vec::new() }]);
        }
        Ok(MemberJoints { inst: member, segs })
    }
}

/// A roof solver for one rectangle: a flat plane over the extent of what the roof stands `on`, or over its own `outline`, at
/// the highest top of the supports. A roof that `joins` another is blocked: there is no assembly here. Section 15.2.
pub struct StubRoofSolver;

impl RoofSolver for StubRoofSolver {
    fn layout(&self, cx: &mut Cx, roof: InstId) -> Eval<RoofLayout> {
        let alone = cx.param_of::<Value>(roof, "joins")?.is_none();
        if !alone {
            let message = "the catalogue has no roof solver, so roofs cannot be joined".into();
            return Err(cx.block(crate::diag::codes::E_INTERNAL, message));
        }
        // A level that it is `on` gives it a height, by its base, and no plan.
        let levels = cx.instances(&Filter { kind: Some(KindRef::Builtin("level".into())), ..Filter::default() })?;
        let mut on = match cx.param_of::<Value>(roof, "on")? {
            Some(Value::Block(b)) => vec![b],
            Some(Value::List(v)) => v.iter().filter_map(|v| match v {
                Value::Block(b) => Some(*b),
                _ => None,
            }).collect(),
            _ => Vec::new(),
        };
        on.retain(|b| !levels.contains(b));
        let mut plate = f64::NEG_INFINITY;
        let mut over = Region2::default();
        for b in on {
            over = over.union(&*cx.footprint_of(b)?);
            plate = plate.max(cx.top_of(b)?);
        }
        if let Some(outline) = cx.param_of::<Arc<Path2>>(roof, "outline")? {
            over = Region2::from_path(&outline)
                .map_err(|e| cx.block(crate::diag::codes::E_PATH, format!("this roof has no plan: {e}")))?;
        }
        if !plate.is_finite() {
            plate = cx.base_of(roof)?;
        }
        let pts = over.pieces.iter().flatten().map(|p| V2::new(from_lattice(p[0]), from_lattice(p[1])));
        let r = Rect2::from_points(pts);
        if r.is_empty() {
            return Err(cx.block(crate::diag::codes::E_ROOF_OPEN, "this roof has nothing to lie over".into()));
        }
        let ring = vec![r.min, V2::new(r.max.x, r.min.y), r.max, V2::new(r.min.x, r.max.y)];
        let labels = ["south", "east", "north", "west"].map(|l| Some(Sym::from(l)));
        let ends = ring.iter().zip(ring.iter().cycle().skip(1));
        let edges = ends.zip(&labels).map(|((a, b), label)| RoofEdge {
            kind: EdgeKind::Eave,
            label: label.clone(),
            a: *a,
            b: *b,
            plate,
            pitch: 0.0,
            upper: None,
            overhang: 0.0,
            over: Vec::new(),
        });
        let thickness = cx.param_of::<f64>(roof, "thickness")?.unwrap_or(0.3);
        let part = RoofPart {
            roof,
            footprint: ring.clone(),
            ring: Vec::new(),
            runout: Vec::new(),
            edges: edges.collect(),
            thickness,
        };
        let top = plate + thickness;
        let face = RoofFace {
            part: 0,
            edge: None,
            label: None,
            plane: Plane::through(r.min.with_z(top), V3::Z),
            frame: Frame { origin: r.min.with_z(top), ..Frame::WORLD },
            plan: vec![ring.clone()],
        };
        let outline = Path2 {
            fixed: vec![true; 4],
            labels: labels.to_vec(),
            pts: ring,
            closed: true,
            ..Path2::default()
        };
        Ok(RoofLayout {
            main: roof,
            members: vec![roof],
            parts: vec![part],
            outline: Arc::new(outline),
            faces: vec![face],
            plate,
            ridge: top,
            eave: top,
            attic: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_catalogue_assembles() {
        let cat = Catalog::builtin(1);
        assert_eq!(cat.version, 1);
        assert_eq!(Catalog::builtin(7).version, 1);
        assert_eq!(cat.classes.len(), 17);
        assert_eq!(cat.mistakes(), Vec::<String>::new());
        assert!(!cat.rules.is_empty());
        for rule in &cat.rules {
            assert!(
                cat.classes.contains_key(&rule.class),
                "{} is a rule about an unknown class",
                rule.id
            );
        }
    }
}
