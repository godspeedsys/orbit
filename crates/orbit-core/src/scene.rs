//! Work package: Renderer and CLI. Implements 11.1: the scene, the only place `f32` appears.
//!
//! A scene is assembled from one [`ItemMesh`] per instance (`Scene::assemble`), which is where the batching, the
//! contiguous ranges and the shift to the origin happen. `Model::scene` fills the item meshes from the bodies' skins;
//! fixtures and tests fill them from hand-written solids (`ItemMesh::push_solid`).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub use orbit_base::draw::Hatch;

use crate::eval::Model;
use crate::ids::{InstId, KindRef, MaterialId, RecordId, Sym};
use crate::kernel::{Body, EdgeClass};
use crate::num::{Aabb, V3};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    /// f64; every f32 position is relative to it
    pub origin: V3,
    pub bounds: Aabb,
    pub materials: Vec<Material>,
    /// one per material
    pub batches: Vec<MeshBatch>,
    /// crease edges as line segments, grouped by item
    pub edges: Vec<[[f32; 3]; 2]>,
    /// every boundary edge of every skin piece, grouped by item: the wireframe
    pub outlines: Vec<[[f32; 3]; 2]>,
    /// one per instance: filters, picking, highlighting
    pub items: Vec<SceneItem>,
    pub views: Vec<NamedView>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct MeshBatch {
    pub material: MaterialId,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneItem {
    pub inst: InstId,
    pub record: Option<RecordId>,
    pub name: String,
    pub kind: Sym,
    pub class: Sym,
    pub storeys: Vec<InstId>,
    pub tags: Vec<Sym>,
    pub bounds: Aabb,
    /// (batch, first index, index count): an item's triangles are contiguous
    pub mesh: Vec<(u32, u32, u32)>,
    /// first edge segment, count
    pub lines: (u32, u32),
    /// first outline segment, count
    pub wire: (u32, u32),
}

/// Colours are sRGB with straight alpha, as the text writes them (`#A9C8D8`); the renderer converts them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub id: MaterialId,
    pub name: Sym,
    pub color: [f32; 4],
    pub cut_color: [f32; 4],
    pub hatch: Hatch,
    pub edges: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NamedView {
    pub name: Sym,
    pub eye: V3,
    pub target: V3,
    pub ortho_height: Option<f64>,
}

impl Material {
    /// A material with the defaults of 8.1: no hatch, edges drawn, and as cut colour the colour with each channel
    /// multiplied by 0.6.
    pub fn new(id: MaterialId, name: &str, color: [f32; 4]) -> Material {
        let [r, g, b, a] = color;
        Material {
            id,
            name: name.into(),
            color,
            cut_color: [r * 0.6, g * 0.6, b * 0.6, 1.0],
            hatch: Hatch::None,
            edges: true,
        }
    }

    /// What stands in for a material nobody described: a neutral grey.
    pub fn unknown(id: MaterialId) -> Material {
        Material::new(id, "unknown", [0.75, 0.75, 0.75, 1.0])
    }

    pub fn is_transparent(&self) -> bool {
        self.color[3] < 1.0
    }
}

/// One convex polygon of an item: a ring counter-clockwise seen from outside, with one normal per vertex.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneFace {
    pub ring: Vec<V3>,
    pub normals: Vec<V3>,
    pub material: MaterialId,
}

impl SceneFace {
    pub fn flat(ring: Vec<V3>, normal: V3, material: MaterialId) -> SceneFace {
        let normals = vec![normal; ring.len()];
        SceneFace {
            ring,
            normals,
            material,
        }
    }
}

/// The geometry and labels of one instance, in world coordinates, before it is batched.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemMesh {
    pub inst: InstId,
    pub record: Option<RecordId>,
    pub name: String,
    pub kind: Sym,
    pub class: Sym,
    pub storeys: Vec<InstId>,
    pub tags: Vec<Sym>,
    pub faces: Vec<SceneFace>,
    pub creases: Vec<[V3; 2]>,
    pub outlines: Vec<[V3; 2]>,
}

/// Why a hand-written solid is not one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MeshError {
    #[error("a face names vertex {0}, which does not exist")]
    Vertex(usize),
    #[error("face {0} has no area")]
    Degenerate(usize),
}

impl ItemMesh {
    pub fn new(inst: InstId, name: &str, kind: &str, class: &str) -> ItemMesh {
        ItemMesh {
            inst,
            record: None,
            name: name.to_string(),
            kind: kind.into(),
            class: class.into(),
            storeys: Vec::new(),
            tags: Vec::new(),
            faces: Vec::new(),
            creases: Vec::new(),
            outlines: Vec::new(),
        }
    }

    /// Adds a closed surface given by its vertices and its convex faces, each a ring counter-clockwise seen from outside. The
    /// normals come from the rings; an edge is a crease unless the faces beside it are coplanar. Nothing is added when
    /// the result is an error.
    pub fn push_solid(
        &mut self,
        verts: &[V3],
        rings: &[&[usize]],
        material: &Material,
    ) -> Result<(), MeshError> {
        let vertex = |i: usize| verts.get(i).copied().ok_or(MeshError::Vertex(i));
        let mut faces = Vec::new();
        let mut edges: BTreeMap<(usize, usize), ([V3; 2], Vec<V3>)> = BTreeMap::new();
        for (f, ring) in rings.iter().enumerate() {
            let pts = ring
                .iter()
                .map(|&i| vertex(i))
                .collect::<Result<Vec<V3>, _>>()?;
            let normal = ring_normal(&pts).ok_or(MeshError::Degenerate(f))?;
            for ((&a, &b), seg) in ring_edges(ring).zip(ring_edges(&pts)) {
                edges
                    .entry((a.min(b), a.max(b)))
                    .or_insert_with(|| ([*seg.0, *seg.1], Vec::new()))
                    .1
                    .push(normal);
            }
            faces.push(SceneFace::flat(pts, normal, material.id));
        }
        self.faces.append(&mut faces);
        for (seg, normals) in edges.into_values() {
            self.outlines.push(seg);
            let flat = matches!(normals.as_slice(), [n, m] if n.dot(*m) > 1.0 - 1e-9);
            if material.edges && !flat {
                self.creases.push(seg);
            }
        }
        Ok(())
    }

    pub fn bounds(&self) -> Aabb {
        Aabb::from_points(self.faces.iter().flat_map(|f| f.ring.iter().copied()))
    }
}

/// The consecutive pairs of a ring, the closing one included.
fn ring_edges<T>(ring: &[T]) -> impl Iterator<Item = (&T, &T)> {
    ring.iter().zip(ring.iter().cycle().skip(1))
}

/// The unit normal of a planar ring, by Newell's sum; None when it has no area.
fn ring_normal(ring: &[V3]) -> Option<V3> {
    let first = *ring.first()?;
    ring_edges(ring)
        .fold(V3::ZERO, |n, (a, b)| {
            n + (*a - first).cross(*b - first) * 0.5
        })
        .normalized()
}

/// The vertex to fan a convex ring from: the one that leaves the fewest triangles without area. A conforming skin has
/// vertices in the middle of straight edges (5.4), and a fan that starts at the end of such an edge would span it with
/// one long side, leaving a crack along the neighbour that has the vertex.
fn fan_apex(ring: &[V3]) -> usize {
    let n = ring.len();
    let flat = |a: V3, b: V3, c: V3| {
        let (u, v) = (b - a, c - a);
        u.cross(v).length() <= 1e-9 * (u.length() * v.length()).max(f64::MIN_POSITIVE)
    };
    let slivers = |apex: usize| {
        let mut turned = ring.iter().cycle().skip(apex).take(n);
        let Some(&a) = turned.next() else { return 0 };
        let rest: Vec<V3> = turned.copied().collect();
        rest.windows(2)
            .filter(|w| matches!(w, [b, c] if flat(a, *b, *c)))
            .count()
    };
    (0..n).min_by_key(|&a| slivers(a)).unwrap_or(0)
}

fn rel(p: V3, origin: V3) -> [f32; 3] {
    let d = p - origin;
    [d.x as f32, d.y as f32, d.z as f32]
}

impl Scene {
    /// Batches the items by material and moves them to an origin at the centre of their bounds, rounded to whole
    /// metres: near it the lattice of 2.1 is exact in `f32`. Batches stand in the order of `materials` and only for
    /// materials that have triangles; a face of a material that is not listed gets `Material::unknown`. An item without
    /// faces is left out: there is nothing to draw, pick or bound.
    pub fn assemble(
        mut materials: Vec<Material>,
        items: Vec<ItemMesh>,
        views: Vec<NamedView>,
    ) -> Scene {
        let items: Vec<(Aabb, ItemMesh)> = items
            .into_iter()
            .map(|i| (i.bounds(), i))
            .filter(|(b, _)| !b.is_empty())
            .collect();
        let mut bounds = items.iter().fold(Aabb::EMPTY, |b, (ib, _)| b.union(ib));
        if bounds.is_empty() {
            // Infinite bounds cannot be written out (2.1).
            bounds = Aabb {
                min: V3::ZERO,
                max: V3::ZERO,
            };
        }
        let c = (bounds.min + bounds.max) * 0.5;
        let origin = V3::new(c.x.round(), c.y.round(), c.z.round());

        let mut slots: BTreeMap<MaterialId, usize> = BTreeMap::new();
        for (i, m) in materials.iter().enumerate() {
            slots.entry(m.id).or_insert(i);
        }
        let used: BTreeSet<MaterialId> = items
            .iter()
            .flat_map(|(_, i)| i.faces.iter().map(|f| f.material))
            .collect();
        for id in &used {
            slots.entry(*id).or_insert_with(|| {
                materials.push(Material::unknown(*id));
                materials.len() - 1
            });
        }
        let mut order: Vec<(usize, MaterialId)> = used
            .iter()
            .filter_map(|id| slots.get(id).map(|s| (*s, *id)))
            .collect();
        order.sort_unstable();
        let mut batches: Vec<MeshBatch> = order
            .iter()
            .map(|(_, id)| MeshBatch {
                material: *id,
                ..MeshBatch::default()
            })
            .collect();

        let (mut edges, mut outlines, mut out) = (Vec::new(), Vec::new(), Vec::new());
        let segment = |s: &[V3; 2]| s.map(|p| rel(p, origin));
        for (item_bounds, item) in items {
            let mut mesh = Vec::new();
            for (b, batch) in batches.iter_mut().enumerate() {
                let first = batch.indices.len();
                let id = batch.material;
                for face in item.faces.iter().filter(|f| f.material == id) {
                    batch.push_fan(face, origin);
                }
                let count = batch.indices.len() - first;
                if count > 0 {
                    mesh.push((b as u32, first as u32, count as u32));
                }
            }
            let lines = (edges.len() as u32, item.creases.len() as u32);
            edges.extend(item.creases.iter().map(segment));
            let wire = (outlines.len() as u32, item.outlines.len() as u32);
            outlines.extend(item.outlines.iter().map(segment));
            out.push(SceneItem {
                inst: item.inst,
                record: item.record,
                name: item.name,
                kind: item.kind,
                class: item.class,
                storeys: item.storeys,
                tags: item.tags,
                bounds: item_bounds,
                mesh,
                lines,
                wire,
            });
        }
        Scene {
            origin,
            bounds,
            materials,
            batches,
            edges,
            outlines,
            items: out,
            views,
        }
    }

    pub fn material(&self, id: MaterialId) -> Option<&Material> {
        self.materials.iter().find(|m| m.id == id)
    }

    /// The triangles of an item, relative to `origin`.
    pub fn triangles<'a>(
        &'a self,
        item: &'a SceneItem,
    ) -> impl Iterator<Item = [[f32; 3]; 3]> + 'a {
        item.mesh.iter().flat_map(move |&(b, first, count)| {
            let batch = self.batches.get(b as usize);
            let range = first as usize..first as usize + count as usize;
            let indices = batch.and_then(|b| b.indices.get(range)).unwrap_or(&[]);
            indices.chunks_exact(3).filter_map(move |t| {
                let at = |i: &u32| batch?.positions.get(*i as usize).copied();
                match t {
                    [a, b, c] => Some([at(a)?, at(b)?, at(c)?]),
                    _ => None,
                }
            })
        })
    }
}

impl MeshBatch {
    fn push_fan(&mut self, face: &SceneFace, origin: V3) {
        let n = face.ring.len();
        if n < 3 || face.normals.len() != n {
            return;
        }
        let base = self.positions.len() as u32;
        let apex = fan_apex(&face.ring);
        let turned = face.ring.iter().zip(&face.normals).cycle().skip(apex);
        for (p, normal) in turned.take(n) {
            self.positions.push(rel(*p, origin));
            self.normals.push(rel(*normal, V3::ZERO));
        }
        for i in 1..n as u32 - 1 {
            self.indices.extend([base, base + i, base + i + 1]);
        }
    }
}

/// What a scene shows that a `Model` does not carry (2.7): the described materials, the names of definitions, which
/// instances are `hidden`, the authored `tags`, and the `camera` blocks.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SceneStyle {
    pub materials: Vec<Material>,
    /// instances left out, with everything below them
    pub hidden: BTreeSet<InstId>,
    /// the name of each definition, for the `kind` of its instances
    pub definitions: BTreeMap<RecordId, Sym>,
    /// the `tags` of each block as the document has them (8.1), for `tag(...)` selectors. The facts of an instance
    /// hold only those that a rule names (12.1).
    pub tags: BTreeMap<InstId, Vec<Sym>>,
    pub views: Vec<NamedView>,
}

impl Model {
    /// The render-ready output: triangles from the bodies' skins, crease and outline segments, and one item per
    /// instance that is not hidden. Section 11.1.
    pub fn scene(&self) -> Scene {
        self.scene_with(&self.style)
    }

    /// `scene`, with what the model does not carry given beside it.
    pub fn scene_with(&self, style: &SceneStyle) -> Scene {
        let plain: BTreeSet<MaterialId> = style
            .materials
            .iter()
            .filter(|m| !m.edges)
            .map(|m| m.id)
            .collect();
        let mut items: BTreeMap<InstId, ItemMesh> = BTreeMap::new();
        for body in &self.bodies {
            add_body(body, &plain, &mut items, |inst| {
                self.item_label(inst, style)
            });
        }
        let items = items
            .into_iter()
            .filter(|(inst, _)| !self.is_hidden(*inst, &style.hidden))
            .map(|(_, item)| item)
            .collect();
        Scene::assemble(style.materials.clone(), items, style.views.clone())
    }

    fn item_label(&self, inst: InstId, style: &SceneStyle) -> ItemMesh {
        let Some(info) = self.insts.get(&inst) else {
            return ItemMesh::new(inst, "", "", "");
        };
        let kind = match &info.kind {
            KindRef::Builtin(name) => name.clone(),
            KindRef::Defined(id) => style
                .definitions
                .get(id)
                .cloned()
                .unwrap_or_else(|| "defined".into()),
        };
        ItemMesh {
            record: info.record,
            storeys: info.storeys.clone(),
            tags: style.tags.get(&inst).cloned().unwrap_or_default(),
            ..ItemMesh::new(inst, &info.path, &kind, &info.class)
        }
    }

    /// Whether the instance or one of its ancestors is in the set.
    fn is_hidden(&self, inst: InstId, hidden: &BTreeSet<InstId>) -> bool {
        let up = |i: &InstId| self.insts.get(i).and_then(|info| info.parent);
        std::iter::successors(Some(inst), up)
            .take(self.insts.len() + 1)
            .any(|i| hidden.contains(&i))
    }
}

/// What meets along one edge of a skin.
#[derive(Default)]
struct Beside {
    insts: BTreeSet<InstId>,
    /// some piece beside it is of a material that draws its edges
    drawn: bool,
}

/// Adds the skin of a body to the items of the members that built its cells. An edge between two members goes to both,
/// so that leaving one out of a view does not open the outline of the other; within an item it is there once.
fn add_body(
    body: &Body,
    plain: &BTreeSet<MaterialId>,
    items: &mut BTreeMap<InstId, ItemMesh>,
    label: impl Fn(InstId) -> ItemMesh,
) {
    let skin = &body.skin;
    let vert = |i: u32| skin.verts.get(i as usize).map(|p| p.to_v3());
    let mut beside: BTreeMap<(u32, u32), Beside> = BTreeMap::new();
    let mut shared: BTreeMap<(InstId, u16, u32), Vec<V3>> = BTreeMap::new();
    let mut faces = Vec::new();
    for piece in &skin.pieces {
        let (cell, face) = piece.source;
        let Some(cell) = body.cells.get(cell as usize) else {
            continue;
        };
        let inst = cell.tag.inst;
        let smooth = cell.faces.get(face as usize).and_then(|f| f.origin.smooth);
        let Some(ring) = piece
            .ring
            .iter()
            .map(|&i| vert(i))
            .collect::<Option<Vec<V3>>>()
        else {
            continue;
        };
        for (&a, &b) in ring_edges(&piece.ring) {
            let e = beside.entry((a.min(b), a.max(b))).or_default();
            e.insts.insert(inst);
            e.drawn |= !plain.contains(&piece.material);
        }
        if let Some(group) = smooth {
            for &v in &piece.ring {
                // Each direction once, however many pieces of one facet meet at the vertex.
                let normals = shared.entry((inst, group, v)).or_default();
                if !normals.iter().any(|n| n.dot(piece.normal) > 1.0 - 1e-9) {
                    normals.push(piece.normal);
                }
            }
        }
        faces.push((piece, inst, smooth, ring));
    }
    for (piece, inst, smooth, ring) in faces {
        let normal = |v: &u32| {
            smooth
                .and_then(|g| shared.get(&(inst, g, *v)))
                .and_then(|ns| ns.iter().fold(V3::ZERO, |s, n| s + *n).normalized())
                .unwrap_or(piece.normal)
        };
        let face = SceneFace {
            normals: piece.ring.iter().map(normal).collect(),
            ring,
            material: piece.material,
        };
        let item = items.entry(inst).or_insert_with(|| label(inst));
        item.faces.push(face);
    }
    let creases: BTreeSet<(u32, u32)> = skin
        .edges
        .iter()
        .filter(|e| e.class == EdgeClass::Crease)
        .map(|e| (e.a.min(e.b), e.a.max(e.b)))
        .collect();
    for ((a, b), e) in &beside {
        let (Some(pa), Some(pb)) = (vert(*a), vert(*b)) else {
            continue;
        };
        for inst in &e.insts {
            if let Some(item) = items.get_mut(inst) {
                item.outlines.push([pa, pb]);
                if e.drawn && creases.contains(&(*a, *b)) {
                    item.creases.push([pa, pb]);
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::eval::{InstFacts, InstInfo, InstState};
    use crate::kernel::{Cell, CellFace, CellTag, FaceOrigin, Skin, SkinEdge, SkinPiece};
    use crate::num::{P3i, Plane};
    use proptest::prelude::*;

    /// The faces of a box whose vertices are numbered x + 2y + 4z: west, east, south, north, bottom, top.
    pub const BOX_RINGS: [&[usize]; 6] = [
        &[0, 4, 6, 2],
        &[1, 3, 7, 5],
        &[0, 1, 5, 4],
        &[2, 6, 7, 3],
        &[0, 2, 3, 1],
        &[4, 5, 7, 6],
    ];
    const NORMALS: [V3; 6] = [
        V3::new(-1.0, 0.0, 0.0),
        V3::X,
        V3::new(0.0, -1.0, 0.0),
        V3::Y,
        V3::new(0.0, 0.0, -1.0),
        V3::Z,
    ];

    pub fn box_verts(a: V3, b: V3) -> Vec<V3> {
        (0..8)
            .map(|i| {
                V3::new(
                    if i & 1 == 0 { a.x } else { b.x },
                    if i & 2 == 0 { a.y } else { b.y },
                    if i & 4 == 0 { a.z } else { b.z },
                )
            })
            .collect()
    }

    pub fn box_item(id: u128, a: V3, b: V3, m: &Material) -> ItemMesh {
        let mut item = ItemMesh::new(InstId(id), &format!("box{id}"), "box", "object");
        item.push_solid(&box_verts(a, b), &BOX_RINGS, m).unwrap();
        item
    }

    pub fn box_cell(inst: InstId, a: V3, b: V3) -> Cell {
        let verts = box_verts(a, b);
        let planes = NORMALS.iter().zip(BOX_RINGS);
        Cell {
            planes: planes
                .map(|(n, r)| Plane {
                    n: *n,
                    d: n.dot(verts[r[0]]),
                })
                .collect(),
            verts: verts.iter().map(|v| P3i::snap(*v)).collect(),
            faces: BOX_RINGS
                .iter()
                .enumerate()
                .map(|(i, r)| CellFace {
                    plane: i as u16,
                    ring: r.iter().map(|v| *v as u16).collect(),
                    origin: FaceOrigin {
                        feature: 0,
                        smooth: None,
                        finish: None,
                    },
                })
                .collect(),
            tag: CellTag {
                inst,
                part: 0,
                role: "body".into(),
                index: 0,
            },
            parent: 0,
        }
    }

    /// A body of cells that do not touch, so its skin is the skins of its cells.
    pub fn body(id: u128, cells: Vec<Cell>, material: MaterialId) -> Body {
        let mut skin = Skin::default();
        for (c, cell) in cells.iter().enumerate() {
            let base = skin.verts.len() as u32;
            skin.verts.extend(&cell.verts);
            let mut edges = BTreeSet::new();
            for (f, face) in cell.faces.iter().enumerate() {
                let ring: Vec<u32> = face.ring.iter().map(|v| base + *v as u32).collect();
                edges.extend(ring_edges(&ring).map(|(a, b)| (*a.min(b), *a.max(b))));
                skin.pieces.push(SkinPiece {
                    ring,
                    normal: NORMALS[f],
                    material,
                    source: (c as u32, f as u16),
                });
            }
            skin.edges.extend(edges.iter().map(|&(a, b)| SkinEdge {
                a,
                b,
                class: EdgeClass::Crease,
            }));
        }
        Body {
            id: InstId(id),
            members: cells.iter().map(|c| c.tag.inst).collect(),
            shell: cells.clone(),
            cells,
            dropped: Vec::new(),
            skin,
        }
    }

    pub fn info(path: &str, parent: Option<u128>) -> InstInfo {
        InstInfo {
            kind: KindRef::Builtin("box".into()),
            class: "object".into(),
            record: Some(RecordId(7)),
            parent: parent.map(InstId),
            path: path.into(),
            state: InstState::Evaluated,
            bodies: vec![],
            storeys: vec![InstId(90)],
            facts: InstFacts {
                rules: "none".into(),
                facts: vec![
                    ("shape".into(), "x".into()),
                    ("tag".into(), "egress".into()),
                ],
            },
        }
    }

    pub fn model(insts: Vec<(u128, InstInfo)>, bodies: Vec<Body>) -> Model {
        Model {
            seq: 0,
            insts: insts.into_iter().map(|(i, x)| (InstId(i), x)).collect(),
            bodies,
            claims: vec![],
            relations: vec![],
            roofs: vec![],
            stairs: vec![],
            presentations: BTreeMap::new(),
            diags: vec![],
            style: SceneStyle::default(),
            proof: Default::default(),
        }
    }

    fn red() -> Material {
        Material::new(MaterialId(1), "red", [1.0, 0.0, 0.0, 1.0])
    }
    fn glass() -> Material {
        Material::new(MaterialId(2), "glass", [0.6, 0.8, 0.8, 0.35])
    }
    fn v(x: f64, y: f64, z: f64) -> V3 {
        V3::new(x, y, z)
    }

    /// Every index and range of the scene is in bounds, and the items tile the batches and the segment lists.
    pub fn assert_well_formed(s: &Scene) {
        let mut next = vec![0u32; s.batches.len()];
        let (mut line, mut wire) = (0, 0);
        for item in &s.items {
            for &(b, first, count) in &item.mesh {
                assert_eq!(first, next[b as usize], "ranges are contiguous");
                assert!(count > 0 && count % 3 == 0);
                next[b as usize] += count;
            }
            assert_eq!((item.lines.0, item.wire.0), (line, wire));
            line += item.lines.1;
            wire += item.wire.1;
        }
        assert_eq!(
            (line as usize, wire as usize),
            (s.edges.len(), s.outlines.len())
        );
        for (batch, n) in s.batches.iter().zip(next) {
            assert_eq!(batch.indices.len(), n as usize);
            assert_eq!(batch.positions.len(), batch.normals.len());
            assert!(batch
                .indices
                .iter()
                .all(|i| (*i as usize) < batch.positions.len()));
            assert_eq!(
                s.materials
                    .iter()
                    .filter(|m| m.id == batch.material)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn material_defaults_of_8_1() {
        let m = Material::new(MaterialId(1), "m", [1.0, 0.5, 0.0, 0.35]);
        assert_eq!(m.cut_color, [0.6, 0.3, 0.0, 1.0]);
        assert!(m.edges && m.hatch == Hatch::None && m.is_transparent());
        assert!(!Material::unknown(MaterialId(1)).is_transparent());
    }

    #[test]
    fn a_box_is_twelve_triangles_twelve_edges() {
        let s = Scene::assemble(
            vec![red()],
            vec![box_item(1, v(0., 0., 0.), v(2., 3., 4.), &red())],
            vec![],
        );
        assert_well_formed(&s);
        assert_eq!((s.batches.len(), s.items.len()), (1, 1));
        assert_eq!(s.batches[0].indices.len(), 36);
        assert_eq!((s.edges.len(), s.outlines.len()), (12, 12));
        assert_eq!(
            s.bounds,
            Aabb {
                min: v(0., 0., 0.),
                max: v(2., 3., 4.)
            }
        );
        assert_eq!(s.origin, v(1.0, 2.0, 2.0)); // 1.5 rounds away from zero
                                                // every triangle is wound counter-clockwise about its normal
        let b = &s.batches[0];
        for t in b.indices.chunks(3) {
            let p = |i: u32| {
                let [x, y, z] = b.positions[i as usize];
                v(x.into(), y.into(), z.into())
            };
            let n = b.normals[t[0] as usize];
            let turn = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            assert!(turn.dot(v(n[0].into(), n[1].into(), n[2].into())) > 0.0);
        }
    }

    #[test]
    fn batches_follow_the_material_order_and_skip_unused_ones() {
        let items = vec![
            box_item(1, v(0., 0., 0.), v(1., 1., 1.), &glass()),
            box_item(2, v(2., 0., 0.), v(3., 1., 1.), &red()),
        ];
        let unused = Material::new(MaterialId(9), "unused", [0.0; 4]);
        let s = Scene::assemble(vec![red(), unused, glass()], items, vec![]);
        assert_well_formed(&s);
        let ids: Vec<_> = s.batches.iter().map(|b| b.material.0).collect();
        assert_eq!(ids, [1, 2]);
        assert_eq!(s.items[0].mesh, [(1, 0, 36)]);
        assert_eq!(s.items[1].mesh, [(0, 0, 36)]);
        assert_eq!(s.materials.len(), 3);
    }

    #[test]
    fn a_face_of_an_undescribed_material_is_drawn_grey() {
        let s = Scene::assemble(
            vec![],
            vec![box_item(1, V3::ZERO, v(1., 1., 1.), &red())],
            vec![],
        );
        assert_well_formed(&s);
        assert_eq!(
            s.material(MaterialId(1)),
            Some(&Material::unknown(MaterialId(1)))
        );
    }

    #[test]
    fn the_empty_scene_can_be_written_out() {
        let empty = ItemMesh::new(InstId(1), "group", "group", "");
        let s = Scene::assemble(vec![red()], vec![empty], vec![]);
        assert!(s.items.is_empty() && s.batches.is_empty());
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Scene>(&json).unwrap(), s);
    }

    #[test]
    fn far_from_the_origin_a_lattice_step_survives() {
        let a = v(8000.0, -8000.0, 100.0);
        let b = a + v(1.0 + crate::num::RES, 1.0, 1.0);
        let s = Scene::assemble(vec![red()], vec![box_item(1, a, b, &red())], vec![]);
        let xs = s.batches[0].positions.iter().map(|p| p[0]);
        let (lo, hi) = xs.fold((f32::MAX, f32::MIN), |(l, h), x| (l.min(x), h.max(x)));
        assert_eq!(f64::from(hi - lo), 1.0 + crate::num::RES);
    }

    #[test]
    fn push_solid_refuses_what_is_no_solid() {
        let mut item = ItemMesh::new(InstId(1), "x", "box", "object");
        let verts = box_verts(V3::ZERO, v(1., 1., 1.));
        assert_eq!(
            item.push_solid(&verts, &[&[0, 1, 8]], &red()),
            Err(MeshError::Vertex(8))
        );
        assert_eq!(
            item.push_solid(&verts, &[&[0, 1, 5], &[0, 1, 0]], &red()),
            Err(MeshError::Degenerate(1))
        );
        assert!(item.faces.is_empty() && item.outlines.is_empty());
    }

    #[test]
    fn coplanar_faces_share_an_outline_but_no_crease() {
        // the box with its top in two halves
        let mut verts = box_verts(V3::ZERO, v(2., 1., 1.));
        verts.extend([v(1., 0., 1.), v(1., 1., 1.)]);
        let rings: [&[usize]; 7] = [
            &[0, 4, 6, 2],
            &[1, 3, 7, 5],
            &[0, 1, 5, 8, 4],
            &[2, 6, 9, 7, 3],
            &[0, 2, 3, 1],
            &[4, 8, 9, 6],
            &[8, 5, 7, 9],
        ];
        let mut item = ItemMesh::new(InstId(1), "x", "box", "object");
        item.push_solid(&verts, &rings, &red()).unwrap();
        // 12 edges of the box, two of them split, and the seam
        assert_eq!((item.outlines.len(), item.creases.len()), (15, 14));
    }

    #[test]
    fn a_material_without_edges_keeps_its_outlines() {
        let plain = Material {
            edges: false,
            ..red()
        };
        let item = box_item(1, V3::ZERO, v(1., 1., 1.), &plain);
        assert_eq!((item.outlines.len(), item.creases.len()), (12, 0));
    }

    #[test]
    fn a_fan_avoids_spanning_a_vertex_on_a_straight_edge() {
        // a square with a vertex in the middle of its first edge: only a fan from that vertex has no flat triangle
        let ring = [
            v(0., 0., 0.),
            v(1., 0., 0.),
            v(2., 0., 0.),
            v(2., 2., 0.),
            v(0., 2., 0.),
        ];
        assert_eq!(fan_apex(&ring), 1);
        let square = [v(0., 0., 0.), v(2., 0., 0.), v(2., 2., 0.), v(0., 2., 0.)];
        assert_eq!(fan_apex(&square), 0);
    }

    #[test]
    fn model_scene_labels_and_ranges() {
        let bodies = vec![
            body(
                1,
                vec![box_cell(InstId(1), V3::ZERO, v(1., 1., 1.))],
                MaterialId(1),
            ),
            body(
                2,
                vec![box_cell(InstId(2), v(3., 0., 0.), v(4., 1., 1.))],
                MaterialId(2),
            ),
        ];
        let m = model(
            vec![
                (1, info("a", None)),
                (2, info("g.b", None)),
                (3, info("level", None)),
            ],
            bodies,
        );
        let s = m.scene();
        assert_well_formed(&s);
        assert_eq!(s.items.len(), 2, "an instance without geometry has no item");
        let b = &s.items[1];
        assert_eq!(
            (b.name.as_str(), &*b.kind, &*b.class),
            ("g.b", "box", "object")
        );
        assert_eq!(
            (b.record, b.storeys.as_slice()),
            (Some(RecordId(7)), &[InstId(90)][..])
        );
        assert_eq!((s.edges.len(), s.outlines.len()), (24, 24));
    }

    #[test]
    fn model_scene_leaves_out_a_hidden_block_and_what_is_below_it() {
        let bodies = vec![
            body(
                1,
                vec![box_cell(InstId(1), V3::ZERO, v(1., 1., 1.))],
                MaterialId(1),
            ),
            body(
                2,
                vec![box_cell(InstId(2), v(3., 0., 0.), v(4., 1., 1.))],
                MaterialId(1),
            ),
        ];
        let m = model(
            vec![
                (1, info("a", None)),
                (2, info("g.b", Some(3))),
                (3, info("g", None)),
            ],
            bodies,
        );
        let style = SceneStyle {
            hidden: [InstId(3)].into(),
            ..SceneStyle::default()
        };
        let s = m.scene_with(&style);
        assert_eq!(s.items.iter().map(|i| i.inst.0).collect::<Vec<_>>(), [1]);
        assert_eq!(s.bounds.max.x, 1.0);
    }

    /// The facts of `info` have the tag `egress`, as 12.1 puts it there for a rule; a selector asks for what the author
    /// wrote.
    #[test]
    fn model_scene_takes_the_authored_tags_and_not_those_of_the_facts() {
        let cell = |i: u128| {
            box_cell(
                InstId(i),
                v(i as f64 * 3.0, 0., 0.),
                v(i as f64 * 3.0 + 1.0, 1., 1.),
            )
        };
        let m = model(
            vec![(1, info("a", None)), (2, info("b", None))],
            vec![
                body(1, vec![cell(1)], MaterialId(1)),
                body(2, vec![cell(2)], MaterialId(1)),
            ],
        );
        let tags: Vec<Sym> = vec!["stone".into(), "egress".into()];
        let style = SceneStyle {
            tags: [(InstId(1), tags.clone())].into(),
            ..SceneStyle::default()
        };
        let s = m.scene_with(&style);
        assert_eq!(s.items[0].tags, tags);
        assert!(s.items[1].tags.is_empty());
        assert!(m.scene().items.iter().all(|i| i.tags.is_empty()));
    }

    #[test]
    fn model_scene_survives_a_cycle_of_parents() {
        let m = model(
            vec![(1, info("a", Some(2))), (2, info("b", Some(1)))],
            vec![],
        );
        assert!(!m.is_hidden(InstId(1), &[InstId(5)].into()));
    }

    #[test]
    fn model_scene_names_a_defined_kind_from_the_style() {
        let mut i = info("w", None);
        i.kind = KindRef::Defined(RecordId(5));
        let m = model(
            vec![(1, i)],
            vec![body(
                1,
                vec![box_cell(InstId(1), V3::ZERO, v(1., 1., 1.))],
                MaterialId(1),
            )],
        );
        assert_eq!(&*m.scene().items[0].kind, "defined");
        let style = SceneStyle {
            definitions: [(RecordId(5), "casement".into())].into(),
            ..Default::default()
        };
        assert_eq!(&*m.scene_with(&style).items[0].kind, "casement");
    }

    /// Two members of one body, side by side: the skin of the pair has no face between them.
    fn joined() -> Body {
        let cells = vec![
            box_cell(InstId(1), V3::ZERO, v(1., 1., 1.)),
            box_cell(InstId(2), v(1., 0., 0.), v(2., 1., 1.)),
        ];
        let mut b = body(1, cells, MaterialId(1));
        // weld the second cell's west vertices to the first cell's east ones
        let weld = |i: u32| match i {
            8 => 1,
            10 => 3,
            12 => 5,
            14 => 7,
            i => i,
        };
        b.skin
            .pieces
            .retain(|p| p.source != (0, 1) && p.source != (1, 0));
        for p in &mut b.skin.pieces {
            p.ring.iter_mut().for_each(|i| *i = weld(*i));
        }
        let mut edges: BTreeMap<(u32, u32), SkinEdge> = BTreeMap::new();
        for e in &b.skin.edges {
            let (a, c) = (weld(e.a), weld(e.b));
            // the four edges between the members join coplanar pieces: interior, not listed as creases
            if ![(1, 3), (1, 5), (3, 7), (5, 7)].contains(&(a, c)) {
                edges.insert(
                    (a, c),
                    SkinEdge {
                        a,
                        b: c,
                        class: e.class,
                    },
                );
            }
        }
        b.skin.edges = edges.into_values().collect();
        b
    }

    #[test]
    fn an_edge_between_two_members_is_in_the_outline_of_both() {
        let m = model(
            vec![(1, info("a", None)), (2, info("b", None))],
            vec![joined()],
        );
        let s = m.scene();
        assert_well_formed(&s);
        assert_eq!(
            s.items.iter().map(|i| i.wire.1).collect::<Vec<_>>(),
            [12, 12]
        );
        assert_eq!(
            s.items.iter().map(|i| i.lines.1).collect::<Vec<_>>(),
            [8, 8]
        );
        assert_eq!(s.batches[0].indices.len(), 60, "five faces each");
    }

    #[test]
    fn smooth_edges_are_not_creases_and_share_a_normal() {
        let mut b = body(
            1,
            vec![box_cell(InstId(1), V3::ZERO, v(1., 1., 1.))],
            MaterialId(1),
        );
        // the south and east faces belong to one smooth group; they share the edge 1-5
        for f in [1, 2] {
            b.cells[0].faces[f].origin.smooth = Some(0);
        }
        for e in &mut b.skin.edges {
            if (e.a, e.b) == (1, 5) {
                e.class = EdgeClass::Smooth;
            }
        }
        let s = model(vec![(1, info("a", None))], vec![b]).scene();
        assert_eq!((s.edges.len(), s.outlines.len()), (11, 12));
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let averaged = s.batches[0]
            .normals
            .iter()
            .filter(|n| (n[0] - h).abs() < 1e-6 && (n[1] + h).abs() < 1e-6 && n[2] == 0.0);
        assert_eq!(averaged.count(), 4, "two vertices, on two faces");
    }

    #[test]
    fn a_material_without_edges_draws_no_creases_in_a_model() {
        let m = model(
            vec![(1, info("a", None))],
            vec![body(
                1,
                vec![box_cell(InstId(1), V3::ZERO, v(1., 1., 1.))],
                MaterialId(1),
            )],
        );
        let style = SceneStyle {
            materials: vec![Material {
                edges: false,
                ..red()
            }],
            ..Default::default()
        };
        let s = m.scene_with(&style);
        assert_eq!((s.edges.len(), s.outlines.len()), (0, 12));
    }

    #[test]
    fn a_broken_skin_does_not_panic() {
        let mut b = body(
            1,
            vec![box_cell(InstId(1), V3::ZERO, v(1., 1., 1.))],
            MaterialId(1),
        );
        b.skin.pieces[0].ring[0] = 99;
        b.skin.pieces[1].source = (9, 9);
        b.skin.pieces[2].source = (0, 99);
        let s = model(vec![], vec![b]).scene();
        assert_well_formed(&s);
        assert_eq!(s.batches[0].indices.len(), 24);
    }

    proptest! {
        #[test]
        fn assembled_scenes_are_well_formed(
            boxes in prop::collection::vec(
                (0u128..4, prop::array::uniform3(-50.0..50.0f64), prop::array::uniform3(0.01..9.0f64)), 0..12)
        ) {
            let items: Vec<ItemMesh> = boxes.iter().enumerate().map(|(i, (m, [x, y, z], [a, b, c]))| {
                let m = Material::new(MaterialId(*m), "m", [1.0; 4]);
                box_item(i as u128, v(*x, *y, *z), v(x + a, y + b, z + c), &m)
            }).collect();
            let s = Scene::assemble(vec![red()], items.clone(), vec![]);
            assert_well_formed(&s);
            prop_assert_eq!(s.items.len(), boxes.len());
            for (item, mesh) in s.items.iter().zip(&items) {
                prop_assert_eq!(s.triangles(item).count(), 12);
                for p in s.triangles(item).flatten() {
                    let p = s.origin + v(p[0].into(), p[1].into(), p[2].into());
                    let b = mesh.bounds().grown(1e-4);
                    let point = Aabb { min: p, max: p };
                    prop_assert!(b.overlaps(&point));
                }
            }
        }
    }
}
