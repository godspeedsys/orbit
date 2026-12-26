//! Work package: foundation. The blocks of a definition (9.4), as far as every definition has them: what the definition says
//! of its blocks (`Definition`), the values of its parameters at one of them (3.1 rule 2), what `host` is (3.1 rule 2), which
//! blocks inside it have the material that the instance names, and its vertical extent.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::diag::codes;
use crate::doc::{keys, PathStep, RecordKind};
use crate::eval::funcs::builtin_material;
use crate::eval::nodes::{Control, KindInput};
use crate::eval::param::world_path;
use crate::eval::query::BodyRef;
use crate::eval::run::{out, Out, Run};
use crate::eval::{AnchorRef, Eval, HostForm, Query};
use crate::ids::{InstId, KindRef, MaterialId, RecordId, Sym};
use crate::kinds::defined::{DefinedKind, DefinedParam, DefinedRole, SectionRef};
use crate::kinds::{CapMode, Covers, KindFlags, KindSchema, PlanRole, RoleSpec};
use crate::lang::expr::resolve::plain;
use crate::lang::expr::text::read_id;
use crate::num::{TOL, V3};
use crate::types::Type;
use crate::value::Value;

/// What `host` names before the values of the host block: "first the face's" (3.1 rule 2).
const OF_FACE: [&str; 5] = ["thickness", "width", "height", "base", "top"];

/// The materials of 8.1 that light goes through.
const CLEAR: [&str; 2] = ["glass", "water"];

/// A statement of a section, at one of the places that the loops and conditions round it make.
#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    /// the place that its fields are evaluated at
    pub at: InstId,
    pub record: RecordId,
    pub kind: RecordKind,
}

/// Whether a type admits the word `auto`.
fn may_be_auto(t: &Type) -> bool {
    match t {
        Type::Or(t, words) => words.iter().any(|w| &**w == "auto") || may_be_auto(t),
        _ => false,
    }
}

impl Run<'_> {
    /// What a definition says of its blocks.
    pub fn definition(&self, def: RecordId) -> Eval<Arc<DefinedKind>> {
        self.get::<DefinedKind>(Query::Definition(def))
    }

    /// The definition that an instance is of, as a kind.
    pub fn defined_kind(&self, inst: InstId) -> Eval<Option<Arc<DefinedKind>>> {
        self.defined_by(inst)?.map(|def| self.definition(def)).transpose()
    }

    /// The query `Definition(record)`. Everything in it is read as an input, so what the checker says of the parameters of
    /// this definition, which it reads from the document directly, is covered by a read of this.
    pub fn read_definition(&self, def: RecordId) -> Eval<Out> {
        let word = |key: &str| self.field(def, key);
        let class = word(keys::CLASS)?.unwrap_or_else(|| "object".into());
        let hosted = word(keys::HOST)?.is_some();
        let mut without = Vec::new();
        for key in ["void", "motion"] {
            if word(key)?.is_some_and(|text| text.trim() == "none") {
                without.push(Sym::from(key));
            }
        }
        let scope = self.get::<BTreeMap<Sym, Vec<RecordId>>>(Query::Scope(Some(def)))?;
        let names = &self.checker.names;
        let mut params = Vec::new();
        let mut sections = Vec::new();
        for r in self.get::<Vec<RecordId>>(Query::Children(BodyRef::Of(def)))?.iter() {
            let name = (*self.get::<Option<Sym>>(Query::Name(*r))?).clone();
            match self.kind_input(*r)? {
                Some(RecordKind::Param) => {
                    let ty = self.checked(*r)?.ty.clone().unwrap_or(Type::Record(Vec::new()));
                    let name = name.filter(|n| names.member(def, n) == Some(*r));
                    params.push(DefinedParam { id: *r, name, ty });
                }
                Some(RecordKind::Section(word)) => sections.push(SectionRef { word, name, record: *r }),
                _ => {}
            }
        }
        let mut roles = Vec::new();
        for (name, _) in scope.iter() {
            let Some(id) = names.member(def, name) else { continue };
            if matches!(self.kind_input(id)?, Some(RecordKind::Block(_))) {
                roles.push(DefinedRole { block: id, name: name.clone(), role: self.field(id, "role")? });
            }
        }
        let height = |p: &&DefinedParam| matches!(p.name.as_deref(), Some("height" | "top")) && may_be_auto(&p.ty);
        let auto_top = params.iter().find(height).map(|p| Sym::from(p.id.spelled()));
        let mut seen = BTreeSet::new();
        let words = roles.iter().flat_map(|r| std::iter::once(&r.name).chain(&r.role));
        let schema = KindSchema {
            name: self.label(def).into(),
            version: 1,
            flags: KindFlags {
                // What the checker calls physical: all but a drawing.
                physical: &*class != "symbol",
                may_be_empty: &*class == "opening",
                plan: self.cat.class_params.get(&class).map_or(PlanRole::None, |c| c.plan),
                covers: Covers::No,
                ..KindFlags::default()
            },
            class,
            params: Vec::new(),
            outputs: Vec::new(),
            anchors: DefinedKind::standard(),
            roles: words
                .filter(|w| seen.insert((*w).clone()))
                .map(|w| RoleSpec { name: w.clone(), primary: true })
                .collect(),
            under: CapMode::Resolve,
            auto_top,
            generates: Vec::new(),
            expects: Vec::new(),
        };
        Ok(out(DefinedKind { def, schema, hosted, params, roles, sections, without }))
    }

    /// Blocked when an instance of a definition makes no blocks: when the definition contains itself, or is deleted, by the
    /// diagnostic that says so.
    pub fn expands(&self, inst: InstId, def: RecordId) -> Eval<()> {
        if self.kind_input(def)?.is_some() {
            return self.no_mistake(def, None);
        }
        if let Some(r) = self.record_of(inst) {
            self.no_mistake(r, None)?;
        }
        Err(self.fail(codes::E_REF_DANGLING, format!("`{}` is of a definition that is not there", self.path_of(inst))))
    }

    /// The instances of definitions round a block, the outermost first.
    pub fn defined_around(&self, inst: InstId) -> Eval<Vec<InstId>> {
        let mut found = Vec::new();
        let mut at = self.parent_of(inst);
        while let Some(i) = at {
            if self.defined_by(i)?.is_some() {
                found.push(i);
            }
            at = self.parent_of(i);
        }
        found.reverse();
        Ok(found)
    }

    /// The blocks that a block stands for where it is cut, fused or passed through: itself, or for a group or an instance of a
    /// definition the physical blocks in it that have cells of their own.
    pub fn leaves(&self, inst: InstId) -> Eval<Vec<InstId>> {
        if !self.is_composed(inst)? {
            return Ok(vec![inst]);
        }
        let mut found = Vec::new();
        for child in self.children_of(inst)?.iter() {
            // One that cannot say what it is has no cells.
            let Ok(kind) = self.behaviour(*child) else { continue };
            if self.is_composed(*child)? {
                found.extend(self.leaves(*child)?);
            } else if kind.schema().flags.physical {
                found.push(*child);
                found.extend(self.leaves_made_by(*child)?);
            }
        }
        Ok(found)
    }

    /// The physical blocks that a block of a built-in kind generates.
    fn leaves_made_by(&self, inst: InstId) -> Eval<Vec<InstId>> {
        let mut found = Vec::new();
        for child in self.children_of(inst)?.iter() {
            if self.is_composed(*child)? {
                found.extend(self.leaves(*child)?);
            } else if self.schema(*child)?.flags.physical {
                found.push(*child);
                found.extend(self.leaves_made_by(*child)?);
            }
        }
        Ok(found)
    }

    // ---- Parameters ----

    /// The key under which the parameter of a block is known: for one that its definition declares, its id.
    pub fn own_param(&self, inst: InstId, name: &str) -> Eval<Option<DefinedParam>> {
        Ok(self.defined_kind(inst)?.and_then(|k| k.param(name).cloned()))
    }

    /// The name of a parameter in a message: one that a definition declares goes by its id.
    pub fn said_key(&self, key: &str) -> String {
        read_id(key).map_or_else(|| key.to_string(), |id| self.label(id))
    }

    /// The value of a parameter of the definition at an instance, as the body reads it: "for a parameter of type `T | auto` …
    /// the resolved value" (3.1 rule 2), and for a height an elevation (2.2).
    pub fn resolved(&self, inst: InstId, id: RecordId) -> Eval<Out> {
        let kind = self.defined_kind(inst)?;
        let Some((kind, p)) = kind.as_ref().and_then(|k| Some((k, k.params.iter().find(|p| p.id == id)?))) else {
            return Err(self.internal("a parameter of another definition is asked for".into()));
        };
        let key = p.id.spelled();
        let given = self.param(inst, &key)?;
        let physical = kind.schema.flags.physical;
        let name = p.name.as_deref().filter(|_| physical).unwrap_or("");
        let kept = |v: &Option<Value>| matches!(v, Some(Value::Length(_)));
        match name {
            "base" => return Ok(out(Value::Elev(self.base(inst)?))),
            "top" => return Ok(out(Value::Elev(self.top(inst)?))),
            "sill" if kind.hosted => return Ok(out(Value::Elev(self.base(inst)?))),
            "head" if kind.hosted => return Ok(out(Value::Elev(self.top(inst)?))),
            // What the author states is known without asking how high it stands.
            "height" if !kept(&given) || self.states_top(inst, kind)? => {
                return Ok(out(Value::Length(self.top(inst)? - self.base(inst)?)));
            }
            _ => {}
        }
        match given {
            Some(Value::Length(h)) if *plain(&p.ty) == Type::Height => Ok(out(Value::Elev(self.base(inst)? + h))),
            // What was written outside is read outside; a default, like a `let`, where it is used.
            Some(v) if self.is_given(inst, &key)? => self.world_value(inst, &key, v).map(out),
            Some(v) => Ok(out(v)),
            None => {
                let (what, name) = (self.path_of(inst), self.label(id));
                let message = format!("`{what}` leaves `{name}` to `auto`, and nothing gives it a value");
                Err(self.fail(codes::E_REF_ABSENT, message))
            }
        }
    }

    /// Whether another parameter than `height` gives the top.
    fn states_top(&self, inst: InstId, kind: &DefinedKind) -> Eval<bool> {
        Ok(self.param_if(inst, if kind.hosted { "head" } else { "top" })?.is_some())
    }

    /// A parameter or a `let` of a definition as others read it, `w1.depth`: a point or a path that was written in the body is
    /// in the instance's own frame.
    pub fn seen_outside(&self, inst: InstId, id: RecordId) -> Eval<Value> {
        let v = (*self.get::<Value>(Query::Let(inst, id))?).clone();
        let point = |p: &DefinedParam| p.id == id && *plain(&p.ty) == Type::Point;
        if let (Value::Vec(p, n), true) = (&v, self.defined_kind(inst)?.is_some_and(|k| k.params.iter().any(point))) {
            let up = if *n > 2 { self.base(inst)? } else { 0.0 };
            return Ok(Value::Point(self.plan_frame(inst)?.point(*p) + V3::Z * up));
        }
        self.from_own_frame(inst, v)
    }

    fn from_own_frame(&self, inst: InstId, v: Value) -> Eval<Value> {
        Ok(match v {
            Value::Path(p) if p.fixed.len() < p.pts.len() || p.fixed.iter().any(|f| !f) => {
                Value::Path(Arc::new(world_path(&p, &self.plan_frame(inst)?)))
            }
            Value::List(all) if all.iter().any(|v| matches!(v, Value::Path(_))) => {
                Value::List(all.iter().map(|v| self.from_own_frame(inst, v.clone())).collect::<Eval<Vec<_>>>()?.into())
            }
            v => v,
        })
    }

    // ---- Heights ----

    /// The vertical extent of an instance. A definition that says how high it is takes part in the vertical rule like any
    /// other block; "any other definition keeps its height under whatever is above" (9.4), and has that of its blocks.
    pub fn defined_vertical(&self, inst: InstId, kind: &DefinedKind) -> Eval<(f64, Option<f64>)> {
        if kind.hosted || kind.has_height() {
            return self.standard_vertical(inst);
        }
        for name in ["height", "top"] {
            if self.param_if(inst, name)?.is_none() {
                continue;
            }
            // The space that its class has it state (8.6).
            let class = self.cat.class_params.get(&kind.schema.class);
            if class.is_some_and(|c| c.params.iter().any(|p| &*p.name == name)) {
                return self.standard_vertical(inst);
            }
            let message = format!("`{}` has no parameter `{name}`, so its blocks are as high as they are", kind.schema.name);
            self.field_diag(inst, name, codes::W_PARAM_UNKNOWN, message);
        }
        let base = self.standing_base(inst)?;
        let mut top = base;
        for child in self.children_of(inst)?.iter() {
            if self.is_placed(*child)? {
                // A blocked child is left out, so that one mistake does not take its neighbours away.
                top = self.top(*child).map_or(top, |z| top.max(z));
            }
        }
        Ok((base, Some(top)))
    }

    /// The block whose automatic top decides how a block and a cover meet (4.5 rule 3): the outermost definition round it that
    /// has one, for its blocks are only its parts; else the block itself.
    pub fn meets_as(&self, inst: InstId) -> Eval<InstId> {
        for d in self.defined_around(inst)? {
            if self.schema(d)?.auto_top.is_some() {
                return Ok(d);
            }
        }
        Ok(inst)
    }

    // ---- `host` ----

    /// The face that `host` means at a place: that of the nearest block outward that is placed `in` one.
    pub fn host_of(&self, from: InstId) -> Eval<Option<(InstId, AnchorRef)>> {
        let mut at = self.block_of(from);
        while let Some(b) = at {
            if let Some(face) = self.face_named(b, "in")? {
                return Ok(Some((b, face)));
            }
            at = self.parent_of(b);
        }
        Ok(None)
    }

    /// `host.name`: first the face's `thickness width height base top`, then the host block's values. A width reads no
    /// height, and a height no place.
    pub fn of_host(&self, face: &AnchorRef, name: &str) -> Eval<Option<Value>> {
        if !OF_FACE.contains(&name) {
            return Ok(None);
        }
        Ok(Some(match name {
            "thickness" => match self.face_plan(face)?.host {
                HostForm::Slab { thickness } | HostForm::Sloped { thickness, .. } => Value::Length(thickness),
                HostForm::Framed { depth, .. } => Value::Length(depth),
                HostForm::None => {
                    let message = format!("nothing can be put in `{}.{}`", self.path_of(face.owner), face.name);
                    return Err(self.fail(codes::E_RELATION, message));
                }
            },
            "width" => Value::Length(self.face_plan(face)?.width),
            "height" => Value::Length(self.face_height(face)?),
            "base" => Value::Elev(self.base_line(face)?),
            _ => Value::Elev(self.base_line(face)? + self.face_height(face)? * self.rise_of(face)?),
        }))
    }

    /// How far a face rises for each metre up it.
    fn rise_of(&self, face: &AnchorRef) -> Eval<f64> {
        if self.face_plan(face)?.standard {
            return Ok(1.0);
        }
        Ok(self.anchor(face.owner, &face.name)?.frame.y.z)
    }

    // ---- Materials ----

    /// The material that an instance gives to a block inside its definition (9.4): `materials: {frame: oak}` to the block of
    /// that name or role, and `material: oak` to each that is not transparent. The outermost instance that says something has
    /// the last word. None when no one does.
    pub fn imposed(&self, inst: InstId, own: MaterialId) -> Eval<Option<MaterialId>> {
        let clear = || self.is_clear(own);
        for d in self.defined_around(inst)? {
            let Some(kind) = self.defined_kind(d)? else { continue };
            // A definition that has a parameter of that name says itself what becomes of it.
            let field = |name: &str| if kind.param(name).is_some() { Ok(None) } else { self.param_if(d, name) };
            let by_role = field("materials")?;
            if let Some(Value::Record(by_role)) = &by_role {
                let way = self.way_down(d, inst);
                let role = |r: &DefinedRole| {
                    let deep = way.iter().position(|w| *w == r.block)?;
                    let named = r.role.iter().chain([&r.name]).find_map(|w| by_role.get(w));
                    match named {
                        Some(Value::Material(m)) => Some((*m, deep + 1 == way.len())),
                        _ => None,
                    }
                };
                if let Some((m, itself)) = kind.roles.iter().find_map(role) {
                    // What is named itself is of that material; the parts of an instance that is named, as for `material`.
                    if itself || !clear()? {
                        return Ok(Some(m));
                    }
                }
            }
            if let Some(Value::Material(m)) = field("material")? {
                if !clear()? {
                    return Ok(Some(m));
                }
            }
        }
        Ok(None)
    }

    /// The records of the blocks from one, which is left out, down to another in it.
    fn way_down(&self, from: InstId, to: InstId) -> Vec<RecordId> {
        let Some(node) = self.node(to) else { return Vec::new() };
        let mut way: Vec<RecordId> = node
            .outward()
            .take_while(|n| n.id != from)
            .filter_map(|n| match n.step() {
                Some(PathStep::Record(r)) => Some(*r),
                _ => None,
            })
            .collect();
        way.reverse();
        way
    }

    /// A role is primary unless the block's own material is transparent.
    fn is_clear(&self, m: MaterialId) -> Eval<bool> {
        if CLEAR.iter().any(|name| builtin_material(name) == m) {
            return Ok(true);
        }
        let inst = InstId(m.0);
        if self.node(inst).is_none() {
            return Ok(false);
        }
        let share = match self.param_if(inst, "opacity")? {
            Some(Value::Number(x) | Value::Percent(x)) => x,
            Some(Value::Int(x)) => x as f64,
            _ => 1.0,
        };
        let solid = !matches!(self.param_if(inst, "color")?, Some(Value::Color([_, _, _, a])) if a < u8::MAX);
        Ok(share < 1.0 - TOL || !solid)
    }

    /// The materials of a block's roles: what decides which blocks of an instance are one body.
    pub fn made_of(&self, inst: InstId) -> Eval<BTreeSet<MaterialId>> {
        let schema = self.schema(inst)?;
        schema.roles.iter().map(|r| self.material(inst, &r.name)).collect()
    }

    // ---- Sections ----

    /// The statements in a section at an instance, those of its loops and conditions at the places they make. `view` is what a
    /// condition in a `symbol` may ask for.
    pub fn section(&self, inst: InstId, section: RecordId, view: Option<&crate::kinds::ViewCx>) -> Eval<Vec<Statement>> {
        let at = self.step_to(inst, section)?;
        let mut found = Vec::new();
        self.section_in(at, BodyRef::Of(section), view, &mut found)?;
        Ok(found)
    }

    fn section_in(
        &self,
        at: InstId,
        body: BodyRef,
        view: Option<&crate::kinds::ViewCx>,
        found: &mut Vec<Statement>,
    ) -> Eval<()> {
        for r in self.get::<Vec<RecordId>>(Query::Children(body))?.iter() {
            let Some(kind) = self.kind_input(*r)? else { continue };
            if !matches!(kind, RecordKind::For | RecordKind::If) {
                found.push(Statement { at, record: *r, kind });
                continue;
            }
            // What depends on the view cannot be kept with a query that knows of none.
            let control = match view {
                Some(_) => Arc::new(self.control_in(at, *r, view)?),
                None => self.control(at, *r)?,
            };
            match &*control {
                Control::Loop(items) => {
                    for i in 0..items.len() as i64 {
                        let place = self.step_in(at, PathStep::Iter(*r, i))?;
                        self.section_in(place, BodyRef::Of(*r), view, found)?;
                    }
                }
                Control::Arm(taken) => {
                    let place = self.step_in(at, PathStep::Arm(*r, *taken))?;
                    let body = if *taken { BodyRef::Of(*r) } else { BodyRef::Else(*r) };
                    self.section_in(place, body, view, found)?;
                }
            }
            if found.len() > self.limits.instances {
                return Err(self.too_many(*r));
            }
        }
        Ok(())
    }

    /// Whether a value is declared in a section, where it may depend on the view.
    pub fn in_section(&self, r: RecordId) -> Eval<bool> {
        let mut at = Some(r);
        for _ in 0..=self.doc.records.len() {
            let Some(id) = at else { break };
            let found = self.get::<Option<KindInput>>(Query::KindOf(id))?;
            let Some(k) = &*found else { break };
            if matches!(k.kind, RecordKind::Section(_)) {
                return Ok(true);
            }
            at = k.parent;
        }
        Ok(false)
    }

    // ---- `defaults` (4.8) ----

    /// Whether a `defaults` block reaches nothing because every block of its kind stands behind the boundary of a definition:
    /// the input `DefaultsReach`.
    pub fn stops_at_boundary(&self, r: RecordId) -> bool {
        let live = |id: &RecordId| self.doc.records.get(id).filter(|r| !r.deleted);
        let Some(RecordKind::Defaults(kind)) = live(&r).map(|r| &r.kind) else { return false };
        let mut behind = false;
        let mut seen: BTreeSet<RecordId> = BTreeSet::new();
        // The statements that a `defaults` is for: those of its body, and what is in them.
        let mut open: Vec<(Option<RecordId>, bool)> = vec![(live(&r).and_then(|r| r.parent), false)];
        while let Some((of, inside)) = open.pop() {
            for id in self.doc.children(of) {
                let Some(r) = live(id) else { continue };
                match &r.kind {
                    RecordKind::Block(k) => {
                        if self.makes(k, kind, &mut BTreeSet::new()) {
                            if !inside {
                                return false;
                            }
                            behind = true;
                        }
                        if let KindRef::Defined(def) = k {
                            if seen.insert(*def) {
                                open.push((Some(*def), true));
                            }
                        }
                    }
                    RecordKind::Group | RecordKind::For | RecordKind::If | RecordKind::Else => open.push((Some(*id), inside)),
                    _ => {}
                }
            }
        }
        behind
    }

    /// Whether a block of a built-in kind is, or generates, one of another.
    fn makes(&self, kind: &KindRef, wanted: &KindRef, seen: &mut BTreeSet<KindRef>) -> bool {
        if kind == wanted {
            return true;
        }
        let KindRef::Builtin(name) = kind else { return false };
        let schema = self.cat.kinds.get(name).map(|k| k.schema());
        seen.insert(kind.clone())
            && schema.is_some_and(|s| s.generates.iter().any(|(_, k)| self.makes(k, wanted, seen)))
    }
}
