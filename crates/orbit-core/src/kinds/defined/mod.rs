//! Work package: foundation. Implements the instance mechanics of a definition: parameters, the body as children,
//! one body per material (9.4, 15.2). The files beside this one are the Definitions package's.
//!
//! A definition becomes a kind like any other: [`DefinedKind`] is a [`BlockKind`] whose schema is read from the document by
//! `Run::read_definition`. The engine does the rest: the statements of the body stand at each instance as those of a group
//! do, a parameter has the value of the instance or its default (`eval/defined.rs`), and the blocks of one instance that are
//! of one material are one body (`eval/targets.rs`).
//!
//! What the sections of a definition add goes through [`Sections`], which `sections.rs` implements.

pub mod contract;
pub mod prelude;
pub mod sections;

use std::sync::Arc;

use serde::Serialize;

use crate::diag::{codes, Diag};
use crate::eval::{Anchor, Cx, Eval};
use crate::ids::{RecordId, Sym};
use crate::kinds::base::{extent_anchors, no_anchor};
use crate::kinds::{BlockKind, Catalog, Envelope, KindSchema, OutputGroup, Presentation, Symbol2, ViewCx};
use crate::num::Rect2;
use crate::types::Type;
use crate::value::{Path2, Value};

/// Adds what this directory defines to the catalogue (15.2): the kinds of its other files. A definition of a document is no
/// part of the catalogue.
pub fn register(cat: &mut Catalog) {
    sections::register(cat);
    contract::register(cat);
    prelude::register(cat);
}

/// A `param` of a definition, as a parameter of its blocks.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DefinedParam {
    /// Its id, spelled, is the name of the field that sets it on an instance (2.6).
    pub id: RecordId,
    /// None for one that lost its name to another of the same name
    pub name: Option<Sym>,
    pub ty: Type,
}

/// A named block in the body, "also the kind's roles" (9.4).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DefinedRole {
    pub block: RecordId,
    pub name: Sym,
    /// what `role: frame` on it says
    pub role: Option<Sym>,
}

/// A section of a definition: `void`, `symbol`, `data`, `anchor`, `clearance` or `motion`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SectionRef {
    pub word: Sym,
    pub name: Option<Sym>,
    pub record: RecordId,
}

/// What a definition says of its blocks before any of them is placed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DefinedKind {
    pub def: RecordId,
    /// Its `name` is a mark that becomes the name of the definition where a message is printed. Its `params` are empty: the
    /// definition's own are in `params` beside it, and those of the class are the catalogue's.
    pub(crate) schema: KindSchema,
    /// It is placed `in` a face.
    pub hosted: bool,
    /// in the order of the body
    pub params: Vec<DefinedParam>,
    pub roles: Vec<DefinedRole>,
    pub sections: Vec<SectionRef>,
    /// the fields `void` and `motion` of the definition itself, which say `none`
    pub without: Vec<Sym>,
}

impl DefinedKind {
    /// The parameter that a field names, by `@id` or by name.
    pub fn param(&self, key: &str) -> Option<&DefinedParam> {
        let spelled = |p: &&DefinedParam| p.id.spelled() == key;
        let named = |p: &&DefinedParam| p.name.as_deref() == Some(key);
        if key.starts_with('@') {
            self.params.iter().find(spelled)
        } else {
            self.params.iter().find(named)
        }
    }

    /// Whether it says itself how high it is: with a parameter `height` or `top`.
    pub fn has_height(&self) -> bool {
        self.param("height").is_some() || self.param("top").is_some()
    }

    /// Whether it says `void: none` or `motion: none`.
    pub fn has_no(&self, word: &str) -> bool {
        self.without.iter().any(|w| &**w == word)
    }

    pub fn sections_of<'s>(&'s self, word: &'s str) -> impl Iterator<Item = &'s SectionRef> {
        self.sections.iter().filter(move |s| &*s.word == word)
    }
}

/// The hole that a hosted definition makes in its host.
#[derive(Clone, Debug, PartialEq)]
pub enum DefinedVoid {
    /// "The default is `rect(width, height)` through the host."
    Standard,
    /// `void: none`: "hosts the unit without cutting (a wall light)"
    None,
    /// A closed profile in the plane of the face, x along it and y up it, from the block's origin. With a depth it is a niche.
    Profile { path: Arc<Path2>, depth: Option<f64> },
}

/// What the sections of a definition say of an instance (9.4), and what its class asks of it (8.6). Each method has as its
/// default what holds for a definition without such a section. The Definitions package implements them for
/// [`sections::Parts`] and changes nothing in this file.
///
/// A method reads a field of a section with [`Cx::field_at`], and the statements in one with [`Cx::statements`].
pub trait Sections: Send + Sync {
    /// Stage 1 (it may read parameters, and faces in plan; no height, where it can be helped).
    fn void(&self, cx: &mut Cx, def: &DefinedKind) -> Eval<DefinedVoid> {
        not_yet(cx, def, &["void"])?;
        // `void: none`
        Ok(if def.has_no("void") { DefinedVoid::None } else { DefinedVoid::Standard })
    }

    /// Stage 2: the names of the `anchor` sections.
    fn anchors(&self, _: &mut Cx, _: &DefinedKind) -> Eval<Vec<Sym>> {
        Ok(Vec::new())
    }

    /// Stage 2: one of them.
    fn anchor(&self, _: &mut Cx, _: &DefinedKind, _: &str) -> Eval<Option<Anchor>> {
        Ok(None)
    }

    /// Stage 5: the row with `data`, the `clearance` volumes, and those that follow from `motion`.
    fn present(&self, cx: &mut Cx, def: &DefinedKind) -> Eval<Presentation> {
        not_yet(cx, def, &["anchor", "clearance", "motion"])?;
        Ok(Presentation::default())
    }

    /// Stage 5: the `symbol` section in one view.
    fn symbol(&self, _: &mut Cx, _: &DefinedKind, _: &ViewCx) -> Eval<Option<Symbol2>> {
        Ok(None)
    }

    /// Stage 0: whether the definition gives what its class requires (`E-CLASS-CONTRACT`). It is asked once for the
    /// definition, whether or not a block of it exists; a diagnostic without a place is put at the definition.
    fn contract(&self, _: &DefinedKind, _: &Catalog) -> Vec<Diag> {
        Vec::new()
    }
}

/// A section that nothing evaluates blocks what depends on it, so that no model passes for finished.
fn not_yet(cx: &mut Cx, def: &DefinedKind, words: &[&str]) -> Eval<()> {
    match words.iter().find(|w| def.sections_of(w).next().is_some()) {
        Some(w) => {
            let message = format!("the `{w}` of a definition is not evaluated by this version of the program");
            Err(cx.block(codes::E_INTERNAL, message))
        }
        None => Ok(()),
    }
}

/// The sections as the Definitions package evaluates them.
const PARTS: sections::Parts = sections::Parts;

impl BlockKind for DefinedKind {
    fn schema(&self) -> &KindSchema {
        &self.schema
    }

    fn outputs(&self, _: &mut Cx, _: OutputGroup) -> Eval<Vec<(Sym, Value)>> {
        Ok(Vec::new())
    }

    /// "The union of its children's plan extents" (4.3), also where the definition has parameters `width` and `depth`: those
    /// are what its author calls so.
    fn plan_extent(&self, cx: &mut Cx) -> Eval<Rect2> {
        cx.children_extent()
    }

    fn vertical(&self, cx: &mut Cx) -> Eval<(f64, Option<f64>)> {
        cx.defined_vertical(self)
    }

    fn anchors(&self, cx: &mut Cx) -> Eval<Vec<Sym>> {
        let mut all = cx.standard_anchors()?;
        all.extend(PARTS.anchors(cx, self)?);
        Ok(all)
    }

    fn anchor(&self, cx: &mut Cx, name: &str) -> Eval<Anchor> {
        if let Some(a) = PARTS.anchor(cx, self, name)? {
            return Ok(a);
        }
        match cx.standard_anchor(name)? {
            Some(a) => Ok(a),
            None => Err(no_anchor(cx, &self.schema, name)),
        }
    }

    /// It has no cells of its own: those are its members'.
    fn envelope(&self, _: &mut Cx) -> Eval<Envelope> {
        Ok(Envelope::default())
    }

    fn present(&self, cx: &mut Cx) -> Eval<Presentation> {
        PARTS.present(cx, self)
    }

    fn symbol(&self, cx: &mut Cx, view: &ViewCx) -> Eval<Option<Symbol2>> {
        PARTS.symbol(cx, self, view)
    }
}

impl DefinedKind {
    /// The hole in the host of an instance.
    pub(crate) fn void(&self, cx: &mut Cx) -> Eval<DefinedVoid> {
        PARTS.void(cx, self)
    }

    pub(crate) fn contract(&self, cat: &Catalog) -> Vec<Diag> {
        PARTS.contract(self, cat)
    }

    /// The anchors that every definition has.
    pub(crate) fn standard() -> Vec<crate::kinds::AnchorSpec> {
        extent_anchors()
    }
}
