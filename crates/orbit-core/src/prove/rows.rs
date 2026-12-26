//! Work package: Verification. The rows that restate the model (12.1): kinds, materials, instances, bodies with their
//! cells and skin, relations, clearances. The rows of claims are in `tiling`.
//!
//! What the checker takes on trust it takes from here (12.2), so nothing is decided or repaired on the way, with three
//! exceptions that only make the statement well formed: `members` names the owner of every cell of a body, a plane
//! whose normal is a unit only to within the kernel's 1e-9 is scaled to the 1e-12 the checker asks for, and the
//! row of a defined kind takes from its class whether it has cells (12.3).

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::bundle::{
    BodyRow, CellRow, ClearanceRow, InstRow, KindRow, NarrowRow, ProofBundle, RelationRow, SkinRow,
};
use orbit_base::class::class_table;
use orbit_base::draw::Sheet;
use orbit_base::ids::Loc;

use crate::eval::Model;
use crate::ids::{InstId, KindRef, MaterialId, Sym};
use crate::kernel::{Body, Cell};
use crate::kinds::KindSchema;
use crate::num::Plane;
use crate::prove::cells::{place, Cells};
use crate::prove::{stairs, tiling};

/// The bundle format this prover writes.
pub const FORMAT: u32 = 1;

/// The classes whose kinds have no cells of their own (8.6).
const HOLLOW: [&str; 4] = ["opening", "symbol", "space", "annotation"];

/// The bundle without its evidence and its contacts.
pub fn bundle(cells: &Cells, issued: &[Sheet]) -> ProofBundle {
    let model = cells.model;
    let facts = &model.proof;
    let tables = Tables::of(cells);
    ProofBundle {
        format: FORMAT,
        catalog: facts.catalog,
        rules: facts.rules.clone(),
        ground: facts.ground,
        kinds: tables
            .kinds
            .iter()
            .map(|(k, c)| kind(model, k, c))
            .collect(),
        materials: tables
            .materials
            .iter()
            .map(|m| material(model, m))
            .collect(),
        instances: instances(cells, &tables),
        bodies: (model.bodies.iter().enumerate())
            .map(|(i, b)| body(cells, &tables, place(i), b))
            .collect(),
        claims: (model.claims.iter())
            .map(|c| tiling::claim(cells, &tables, c))
            .collect(),
        relations: model.relations.iter().map(relation).collect(),
        contacts: Vec::new(),
        roofs: model.roofs.clone(),
        stairs: stairs::rows(cells),
        clearances: clearances(cells),
        lines: facts.lines.clone(),
        attested: (facts.attested.iter().cloned())
            .chain(stairs::attested(cells))
            .collect(),
        issued: issued.to_vec(),
        narrowed: (facts.narrowed.iter())
            .map(|n| NarrowRow {
                reported: true,
                ..n.clone()
            })
            .collect(),
        evidence: Vec::new(),
    }
}

/// The tables that other rows name by index: the kinds and the materials in use.
pub struct Tables {
    kinds: BTreeMap<KindRef, Sym>,
    materials: Vec<MaterialId>,
}

impl Tables {
    fn of(cells: &Cells) -> Tables {
        let model = cells.model;
        let used: BTreeSet<MaterialId> = (model.bodies.iter().enumerate())
            .flat_map(|(i, b)| (0..b.shell.len()).map(move |k| (place(i), place(k))))
            .map(|(i, k)| made_of(model, i, k))
            // A zone is of no material, and its cells need one that exists.
            .chain(
                [MaterialId(0)]
                    .into_iter()
                    .filter(|_| !cells.zones.is_empty()),
            )
            .collect();
        Tables {
            kinds: (model.insts.values())
                .map(|i| (i.kind.clone(), i.class.clone()))
                .collect(),
            materials: used.into_iter().collect(),
        }
    }

    /// The index of the material of a body's shell cell, which its children share.
    fn material(&self, model: &Model, body: Option<u32>, parent: u32) -> u32 {
        let id = body.map_or(MaterialId(0), |i| made_of(model, i, parent));
        self.materials.binary_search(&id).map_or(0, place)
    }
}

fn made_of(model: &Model, body: u32, shell: u32) -> MaterialId {
    let of_body = model.proof.cell_materials.get(body as usize);
    let id = of_body.and_then(|list| list.get(shell as usize));
    id.copied().unwrap_or(MaterialId(0))
}

fn material(model: &Model, id: &MaterialId) -> Sym {
    let name = model.proof.materials.get(id);
    name.cloned().unwrap_or_else(|| match id {
        MaterialId(0) => "none".into(),
        other => format!("{:032x}", other.0).into(),
    })
}

/// The row of a kind, from its schema: what the engine puts in `ProofFacts.kinds`.
pub fn kind_row(schema: &KindSchema) -> KindRow {
    KindRow {
        name: schema.name.clone(),
        class: schema.class.clone(),
        physical: schema.flags.physical,
        may_be_empty: schema.flags.may_be_empty,
        roles: schema.roles.iter().map(|r| r.name.clone()).collect(),
        expects: schema.expects.clone(),
    }
}

/// The row of a kind in use. "A defined kind gets the row of its class" (12.3), and so does one the engine gave no row.
/// The names of rows must differ, and two definitions in different scopes may share one or take a built-in's, so a
/// defined kind is written with the id of its record.
fn kind(model: &Model, kind: &KindRef, class: &Sym) -> KindRow {
    let stated = model.proof.kinds.get(kind);
    if let (KindRef::Builtin(_), Some(row)) = (kind, stated) {
        return row.clone();
    }
    let class = stated.map_or(class, |r| &r.class);
    let known = class_table().iter().any(|c| c.name == *class);
    let physical = known && !HOLLOW.contains(&&**class);
    KindRow {
        name: match kind {
            KindRef::Builtin(name) => name.clone(),
            KindRef::Defined(id) => {
                let name = stated.map_or("", |r| &*r.name);
                format!("{name}{}", id.spelled()).into()
            }
        },
        class: class.clone(),
        physical,
        may_be_empty: !physical || &**class == "railing",
        roles: stated.map_or(Vec::new(), |r| r.roles.clone()),
        expects: stated.map_or(Vec::new(), |r| r.expects.clone()),
    }
}

/// Every instance, blocked and hidden ones included, in document order.
fn instances(cells: &Cells, tables: &Tables) -> Vec<InstRow> {
    let model = cells.model;
    let mut order: Vec<InstId> = Vec::with_capacity(model.insts.len());
    let mut listed = BTreeSet::new();
    for id in model.proof.order.iter().chain(model.insts.keys()) {
        if listed.insert(*id) {
            order.push(*id);
        }
    }
    let row = |id: InstId| {
        let info = model.insts.get(&id)?;
        let kind = tables.kinds.keys().position(|k| *k == info.kind)?;
        // A generated block is where the block that made it was written.
        let line = cells.lineage(id);
        let record = line.iter().find_map(|i| model.insts.get(i)?.record);
        Some(InstRow {
            inst: id,
            kind: place(kind),
            parent: info.parent,
            path: info.path.clone(),
            at: record.map(|record| Loc {
                record,
                field: None,
                tokens: None,
            }),
            state: info.state,
            bodies: cells.bodies_of(id),
            storeys: info.storeys.clone(),
            facts: info.facts.clone(),
        })
    };
    order.into_iter().filter_map(row).collect()
}

/// The same plane with a normal whose length is one to the last digits (12.1).
pub(crate) fn unit(p: &Plane) -> Plane {
    let square = p.n.dot(p.n);
    if (square - 1.0).abs() <= 1.0e-13 {
        return *p;
    }
    let length = square.sqrt();
    Plane {
        n: p.n / length,
        d: p.d / length,
    }
}

pub(crate) fn cell(c: &Cell, inst: InstId, material: u32, parent: u32) -> CellRow {
    CellRow {
        planes: c.planes.iter().map(unit).collect(),
        verts: c.verts.clone(),
        faces: (c.faces.iter())
            .map(|f| (f.plane, f.ring.clone()))
            .collect(),
        inst,
        part: c.tag.part,
        role: c.tag.role.clone(),
        index: c.tag.index,
        material,
        parent,
    }
}

/// A cell cut from a shell cell of a body: it is of its parent's material.
pub(crate) fn child(cells: &Cells, tables: &Tables, body: Option<u32>, c: &Cell) -> CellRow {
    let material = tables.material(cells.model, body, c.parent);
    cell(c, c.tag.inst, material, c.parent)
}

fn body(cells: &Cells, tables: &Tables, index: u32, b: &Body) -> BodyRow {
    let children = |list: &[Cell]| -> Vec<CellRow> {
        list.iter()
            .map(|c| child(cells, tables, Some(index), c))
            .collect()
    };
    let shell = (b.shell.iter().enumerate())
        .map(|(k, c)| {
            let k = place(k);
            cell(
                c,
                c.tag.inst,
                tables.material(cells.model, Some(index), k),
                k,
            )
        })
        .collect();
    let normal = |n| unit(&Plane { n, d: 0.0 }).n;
    BodyRow {
        id: b.id,
        members: members(cells, b),
        shell,
        cells: children(&b.cells),
        dropped: children(&b.dropped),
        skin_verts: b.skin.verts.clone(),
        skin: (b.skin.pieces.iter())
            .map(|p| SkinRow {
                ring: p.ring.clone(),
                normal: normal(p.normal),
                source: p.source,
            })
            .collect(),
    }
}

/// The body's members, and after them the owner of every cell that is of none of them nor of a descendant. That a cell is
/// of the body's `id` is not enough: the checker looks for the two blocks of a `Fuse` among the members alone.
fn members(cells: &Cells, b: &Body) -> Vec<InstId> {
    let mut out = b.members.clone();
    let mut known: BTreeSet<InstId> = out.iter().copied().collect();
    let tags: BTreeSet<InstId> = [&b.shell, &b.cells, &b.dropped]
        .into_iter()
        .flatten()
        .map(|c| c.tag.inst)
        .collect();
    for tag in tags {
        let line = cells.lineage(tag);
        if !line.iter().any(|i| known.contains(i)) {
            known.insert(tag);
            out.push(tag);
        }
    }
    out
}

fn relation(r: &crate::eval::Relation) -> RelationRow {
    RelationRow {
        kind: r.kind,
        subject: r.subject,
        object: r.object,
        clear: r.clear,
        auto: r.auto,
    }
}

/// The zones of every block's presentation. A zone is a shape and no part of a body: its cells are its owner's.
fn clearances(cells: &Cells) -> Vec<ClearanceRow> {
    (cells.zones.iter())
        .map(|(owner, zone)| ClearanceRow {
            owner: *owner,
            name: zone.name.clone(),
            kind: zone.kind,
            cells: (zone.cells.iter().enumerate())
                .map(|(k, c)| cell(c, *owner, 0, place(k)))
                .collect(),
            required: zone.required,
        })
        .collect()
}
