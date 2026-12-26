//! Work package: Verification. Implements bundle validation: "the checker validates before it reasons" (12.1).
//!
//! After this pass every plane is finite with a unit normal, every index is in range, every coordinate is in the world and
//! every id names an instance. The checks that follow still use fallible access everywhere: validation is what makes a
//! verdict meaningful, not what keeps the checker from panicking.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::bundle::*;
use orbit_base::class::class_table;
use orbit_base::ids::{InstId, Sym};
use orbit_base::num::{Frame, P3i, Plane, V2, V3};
use orbit_base::rules::rule_registry;

use crate::kinds_gen::{builtin, may_be_empty};
use crate::planes::{finite2, finite3, is_unit, is_valid};

/// The bundle format this checker reads.
pub const FORMAT: u32 = 1;

/// The classes whose kinds have no cells of their own (8.6). A kind of any other class is physical, whatever its row says:
/// a row that calls it not physical would excuse its blocks from having any.
const HOLLOW: [&str; 4] = ["opening", "symbol", "space", "annotation"];

/// A report lists at most this many defects.
const MOST: usize = 32;

struct Walk<'a> {
    bundle: &'a ProofBundle,
    insts: BTreeSet<InstId>,
    profiles: BTreeSet<Sym>,
    defects: Vec<String>,
}

impl Walk<'_> {
    fn need(&mut self, ok: bool, what: impl FnOnce() -> String) {
        if !ok && self.defects.len() < MOST {
            self.defects.push(what());
        }
    }

    fn inst(&mut self, id: InstId, place: &str) {
        let known = self.insts.contains(&id);
        self.need(known, || {
            format!("{place} names an unknown instance {id:?}")
        });
    }

    fn plane(&mut self, p: &Plane, place: &str) {
        self.need(is_valid(p), || {
            format!("{place} has a plane that is not finite with a unit normal")
        });
    }

    fn number(&mut self, x: f64, place: &str) {
        self.need(x.is_finite(), || {
            format!("{place} has a number that is not finite")
        });
    }

    fn length(&mut self, x: f64, place: &str) {
        self.need(x.is_finite() && x >= 0.0, || {
            format!("{place} has a length that is not a finite number from 0 up")
        });
    }

    fn point(&mut self, p: V3, place: &str) {
        self.need(finite3(p), || {
            format!("{place} has a point that is not finite")
        });
    }

    fn plan(&mut self, points: &[V2], place: &str) {
        self.need(points.iter().all(|p| finite2(*p)), || {
            format!("{place} has a point that is not finite")
        });
    }

    fn lattice(&mut self, points: &[P3i], place: &str) {
        self.need(points.iter().all(|p| p.in_world()), || {
            format!("{place} has a vertex outside the world")
        });
    }

    fn index(&mut self, i: usize, len: usize, place: &str, of: &str) {
        self.need(i < len, || format!("{place} names {of} {i} of {len}"));
    }

    fn cell(&mut self, c: &CellRow, place: &str) {
        for p in &c.planes {
            self.plane(p, place);
        }
        self.lattice(&c.verts, place);
        for (plane, ring) in &c.faces {
            self.index(usize::from(*plane), c.planes.len(), place, "plane");
            for v in ring {
                self.index(usize::from(*v), c.verts.len(), place, "vertex");
            }
        }
        self.inst(c.inst, place);
        let materials = self.bundle.materials.len();
        self.index(c.material as usize, materials, place, "material");
    }

    fn address(&mut self, a: CellAddr, place: &str) {
        let b = self.bundle;
        let (list, i, k) = match a {
            CellAddr::Body(i, k) => (b.bodies.get(i as usize).map(|b| b.cells.len()), i, k),
            CellAddr::Shell(i, k) => (b.bodies.get(i as usize).map(|b| b.shell.len()), i, k),
            CellAddr::Dropped(i, k) => (b.bodies.get(i as usize).map(|b| b.dropped.len()), i, k),
            CellAddr::Removed(i, k) => (b.claims.get(i as usize).map(|c| c.removed.len()), i, k),
            CellAddr::Zone(i, k) => (b.clearances.get(i as usize).map(|c| c.cells.len()), i, k),
        };
        self.need(list.is_some_and(|n| (k as usize) < n), || {
            format!("{place} names a cell that does not exist: {a:?} ({i}, {k})")
        });
    }

    fn frame(&mut self, f: &Frame, place: &str) {
        let axes = [f.x, f.y, f.z];
        let square = [(f.x, f.y), (f.y, f.z), (f.z, f.x)]
            .iter()
            .all(|(a, b)| a.dot(*b).abs() <= 1.0e-9);
        let ok = finite3(f.origin) && square && axes.iter().all(|a| is_unit(*a));
        self.need(ok, || {
            format!("{place} has a frame that is not orthonormal")
        });
    }

    fn header(&mut self) {
        let b = self.bundle;
        self.need(b.format == FORMAT, || {
            format!(
                "format {} is not the format {FORMAT} this checker reads",
                b.format
            )
        });
        self.number(b.ground, "the header");
        let classes = class_table();
        let mut names = BTreeSet::new();
        for k in &b.kinds {
            // `group`, `level` and the like have no row in the class table; they have no cells either (E1).
            self.need(
                !k.physical || classes.iter().any(|c| c.name == k.class),
                || format!("kind `{}` has the unknown class `{}`", k.name, k.class),
            );
            let known = builtin(&k.name);
            let of_table = classes.iter().any(|c| c.name == k.class);
            let physical = known.map_or(!HOLLOW.contains(&&*k.class), |b| b.physical);
            self.need(!of_table || k.physical == physical, || {
                format!(
                    "kind `{}` of class `{}` is stated {}physical",
                    k.name,
                    k.class,
                    if k.physical { "" } else { "not " }
                )
            });
            if let Some(b) = known {
                self.need(&*k.class == b.class, || {
                    format!(
                        "built-in kind `{}` is of class `{}`, not `{}`",
                        k.name, b.class, k.class
                    )
                });
            }
            self.need(
                !k.may_be_empty || !k.physical || may_be_empty(&k.name, &k.class),
                || format!("kind `{}` is stated as one that may be empty", k.name),
            );
            self.need(names.insert(&k.name), || {
                format!("kind `{}` has two rows", k.name)
            });
        }
    }

    fn instances(&mut self) {
        let b = self.bundle;
        let mut parents: BTreeMap<InstId, Option<InstId>> = BTreeMap::new();
        for r in &b.instances {
            let place = format!("instance `{}`", r.path);
            self.need(parents.insert(r.inst, r.parent).is_none(), || {
                format!("{place} has two rows")
            });
            self.index(r.kind as usize, b.kinds.len(), &place, "kind");
            if let Some(p) = r.parent {
                self.inst(p, &place);
            }
            for i in &r.bodies {
                self.index(*i as usize, b.bodies.len(), &place, "body");
            }
            for s in &r.storeys {
                self.inst(*s, &place);
            }
            // A misspelt profile has no rows, and would waive every rule without being an opt-out.
            let rules = &*r.facts.rules;
            let known = rules == "none" || self.profiles.contains(rules);
            self.need(known, || {
                format!("{place} follows the unknown rule profile `{rules}`")
            });
            let mut facts = BTreeSet::new();
            for (k, _) in r.facts.facts.iter().filter(|(k, _)| &**k != "tag") {
                self.need(facts.insert(k), || {
                    format!("{place} states the fact `{k}` twice")
                });
            }
        }
        // An instance whose chain of parents never ends would have no ancestry to reason about.
        let mut rooted: BTreeSet<InstId> = BTreeSet::new();
        for r in &b.instances {
            let mut chain = BTreeSet::new();
            let mut at = Some(r.inst);
            while let Some(i) = at {
                if rooted.contains(&i) {
                    break;
                }
                if !chain.insert(i) {
                    self.need(false, || {
                        format!("instance `{}` is its own ancestor", r.path)
                    });
                    break;
                }
                at = parents.get(&i).copied().flatten();
            }
            rooted.append(&mut chain);
        }
    }

    fn bodies(&mut self) {
        let rows = &self.bundle.instances;
        let parents: BTreeMap<InstId, Option<InstId>> =
            rows.iter().map(|r| (r.inst, r.parent)).collect();
        for (i, b) in self.bundle.bodies.iter().enumerate() {
            let place = format!("body {i}");
            self.inst(b.id, &place);
            for m in &b.members {
                self.inst(*m, &place);
            }
            // Its cells are of the blocks it names, or of their descendants: a body cannot pass for another block's.
            let tags: BTreeSet<InstId> = [&b.shell, &b.cells, &b.dropped]
                .into_iter()
                .flatten()
                .map(|c| c.inst)
                .collect();
            for tag in tags {
                let mut at = Some(tag);
                // The chain of parents may be a ring here, which `instances` has reported.
                for _ in 0..=parents.len() {
                    match at {
                        Some(p) if p != b.id && !b.members.contains(&p) => {
                            at = parents.get(&p).copied().flatten();
                        }
                        _ => break,
                    }
                }
                let named = at.is_some_and(|p| p == b.id || b.members.contains(&p));
                self.need(named, || {
                    format!("{place} has cells of {tag:?}, which is of none of its members")
                });
            }
            for (list, name) in [
                (&b.shell, "shell cell"),
                (&b.cells, "cell"),
                (&b.dropped, "dropped cell"),
            ] {
                for (k, c) in list.iter().enumerate() {
                    let place = format!("{name} {k} of body {i}");
                    self.cell(c, &place);
                    self.index(c.parent as usize, b.shell.len(), &place, "shell cell");
                }
            }
            for (k, c) in b.shell.iter().enumerate() {
                self.need(c.parent as usize == k, || {
                    format!("shell cell {k} of body {i} is not its own parent")
                });
            }
            self.lattice(&b.skin_verts, &place);
            for (k, s) in b.skin.iter().enumerate() {
                let place = format!("skin piece {k} of body {i}");
                self.need(is_unit(s.normal), || format!("{place} has no unit normal"));
                for v in &s.ring {
                    self.index(*v as usize, b.skin_verts.len(), &place, "vertex");
                }
                let (cell, face) = (s.source.0 as usize, usize::from(s.source.1));
                self.index(cell, b.cells.len(), &place, "cell");
                let faces = b.cells.get(cell).map_or(0, |c| c.faces.len());
                self.index(face, faces, &place, "face");
            }
        }
    }

    fn claims(&mut self) {
        for (i, c) in self.bundle.claims.iter().enumerate() {
            let place = format!("claim {i}");
            self.inst(c.claimant, &place);
            self.inst(c.target, &place);
            self.need(c.claimant != c.target, || {
                format!("{place} is a block's claim on itself")
            });
            if let Some(f) = &c.face {
                self.inst(f.owner, &place);
                self.frame(&f.frame, &place);
                self.length(f.length, &place);
                match &f.host {
                    HostForm::None => {}
                    HostForm::Slab { thickness } => self.length(*thickness, &place),
                    HostForm::Sloped { thickness, lean } => {
                        self.length(*thickness, &place);
                        self.number(*lean, &place);
                    }
                    HostForm::Framed {
                        bays,
                        depth,
                        mullion,
                    } => {
                        for b in bays {
                            self.number(*b, &place);
                        }
                        self.length(*depth, &place);
                        self.length(*mullion, &place);
                    }
                }
            }
            for p in c.region.iter().flatten() {
                self.plane(p, &place);
            }
            for (k, r) in c.removed.iter().enumerate() {
                self.cell(r, &format!("removed cell {k} of claim {i}"));
            }
        }
    }

    fn layouts(&mut self) {
        let b = self.bundle;
        for (i, r) in b.relations.iter().enumerate() {
            let place = format!("relation {i}");
            self.inst(r.subject, &place);
            self.inst(r.object, &place);
            self.length(r.clear, &place);
        }
        for (i, c) in b.contacts.iter().enumerate() {
            let place = format!("contact {i}");
            self.address(c.a, &place);
            self.address(c.b, &place);
            self.plane(&c.plane, &place);
            self.lattice(&c.polygon, &place);
        }
        for (i, r) in b.roofs.iter().enumerate() {
            let place = format!("roof row {i}");
            self.index(r.body as usize, b.bodies.len(), &place, "body");
            for m in &r.members {
                self.inst(*m, &place);
            }
            self.need(!r.members.is_empty(), || format!("{place} has no members"));
            let n = r.members.len();
            self.need(r.footprints.len() == n && r.extended.len() == n, || {
                format!("{place} does not state a footprint for each member")
            });
            for ring in r
                .footprints
                .iter()
                .chain(r.extended.iter().flatten())
                .chain(&r.attic)
            {
                self.plan(ring, &place);
            }
            for e in &r.edges {
                self.index(e.member as usize, n, &place, "member");
                self.plan(&[e.a, e.b], &place);
                self.number(e.plate, &place);
                if let Some((under, top)) = &e.planes {
                    self.plane(under, &place);
                    self.plane(top, &place);
                }
                for (from, to, inst) in e.over.iter().chain(&e.abuts) {
                    self.number(*from, &place);
                    self.number(*to, &place);
                    self.inst(*inst, &place);
                }
            }
        }
        for (i, s) in b.stairs.iter().enumerate() {
            let place = format!("stair row {i}");
            self.inst(s.stair, &place);
            for f in &s.flights {
                let unit = finite2(f.dir) && (f.dir.dot(f.dir) - 1.0).abs() <= 1.0e-9;
                self.need(unit, || {
                    format!("{place} has a direction that is not a unit")
                });
                self.plan(&[f.arrival.0, f.arrival.1], &place);
                for r in &f.rails {
                    self.inst(*r, &place);
                }
            }
            if let Some((centre, radius, turn)) = s.axis {
                self.plan(&[centre], &place);
                self.length(radius, &place);
                self.need(turn == 1 || turn == -1, || {
                    format!("{place} has a turn that is neither +1 nor -1")
                });
            }
        }
        for (i, c) in b.clearances.iter().enumerate() {
            let place = format!("clearance {i}");
            self.inst(c.owner, &place);
            self.length(c.required, &place);
            match c.kind {
                ClearanceKind::Swing { hinge, angle } => {
                    self.plan(&[hinge], &place);
                    self.number(angle, &place);
                }
                ClearanceKind::Headroom { flight } => {
                    let flights = b
                        .stairs
                        .iter()
                        .filter(|s| s.stair == c.owner)
                        .map(|s| s.flights.len())
                        .max()
                        .unwrap_or(0);
                    self.index(flight as usize, flights, &place, "flight");
                }
                ClearanceKind::Landing
                | ClearanceKind::Approach { .. }
                | ClearanceKind::Declared => {}
            }
            for (k, z) in c.cells.iter().enumerate() {
                self.cell(z, &format!("zone cell {k} of clearance {i}"));
            }
        }
        for (i, l) in b.lines.iter().enumerate() {
            let place = format!("line {i}");
            self.inst(l.owner, &place);
            self.number(l.z, &place);
            self.plan(&l.points, &place);
        }
        for (i, a) in b.attested.iter().enumerate() {
            let place = format!("attested row {i}");
            self.inst(a.subject, &place);
            self.number(a.measured.unwrap_or(0.0), &place);
        }
        for (i, n) in b.narrowed.iter().enumerate() {
            let place = format!("narrowed row {i}");
            self.inst(n.subject, &place);
            if let Some(o) = n.object {
                self.inst(o, &place);
            }
            self.length(n.volume, &place);
        }
    }

    fn evidence(&mut self) {
        let b = self.bundle;
        for (i, row) in b.evidence.iter().enumerate() {
            let place = format!("evidence {i} ({:?})", row.class);
            for s in &row.subjects {
                self.inst(*s, &place);
            }
            match &row.evidence {
                Evidence::Certificates(list) => {
                    for c in list {
                        self.certificate(c, &place);
                    }
                }
                Evidence::Counterexample(c) => match c {
                    Counterexample::Ball {
                        centre,
                        radius,
                        a,
                        b,
                    } => {
                        self.point(*centre, &place);
                        self.length(*radius, &place);
                        self.address(*a, &place);
                        self.address(*b, &place);
                    }
                    Counterexample::Point(p) => self.point(*p, &place),
                    Counterexample::Edge(..) => {}
                    Counterexample::Value { measured, limit } => {
                        self.number(*measured, &place);
                        self.number(*limit, &place);
                    }
                    Counterexample::Missing(list) => {
                        for m in list {
                            self.inst(*m, &place);
                        }
                    }
                },
                Evidence::Nothing => {}
            }
        }
    }

    fn certificate(&mut self, c: &Certificate, place: &str) {
        let b = self.bundle;
        match c {
            Certificate::Data => {}
            Certificate::Planes(rows) => {
                for (x, y, p) in rows {
                    self.address(*x, place);
                    self.address(*y, place);
                    self.plane(p, place);
                }
            }
            Certificate::Cover(rows) => {
                for (surface, pieces) in rows {
                    match surface {
                        Surface::Face(FaceAddr(cell, _)) => self.address(*cell, place),
                        Surface::Skin(body, piece) => {
                            let skin = b.bodies.get(*body as usize).map_or(0, |b| b.skin.len());
                            self.index(*piece as usize, skin, place, "skin piece");
                        }
                    }
                    for p in pieces {
                        self.lattice(p, place);
                    }
                }
            }
            Certificate::Contact(rows) => {
                for r in rows {
                    self.index(*r as usize, b.contacts.len(), place, "contact");
                }
            }
            Certificate::Path(rows) => {
                for (x, y, r) in rows {
                    for CompRef(body, cell) in [x, y] {
                        self.address(CellAddr::Body(*body, *cell), place);
                    }
                    self.index(*r as usize, b.contacts.len(), place, "contact");
                }
            }
        }
    }
}

/// Everything malformed about the bundle, in words; empty for one that can be reasoned about. The drawings in `issued`
/// are validated with D1.
pub fn validate(bundle: &ProofBundle) -> Vec<String> {
    let mut w = Walk {
        bundle,
        insts: bundle.instances.iter().map(|r| r.inst).collect(),
        profiles: rule_registry().into_iter().map(|r| r.profile).collect(),
        defects: Vec::new(),
    };
    w.header();
    w.instances();
    w.bodies();
    w.claims();
    w.layouts();
    w.evidence();
    w.defects
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::fixtures;
    use orbit_base::num::WORLD_MAX;

    fn good() -> ProofBundle {
        fixtures::wall_window(true)
    }

    fn refused(words: &str, spoil: impl FnOnce(&mut ProofBundle)) {
        let mut b = good();
        spoil(&mut b);
        let why = validate(&b);
        assert!(
            why.iter().any(|w| w.contains(words)),
            "{why:?} does not say {words:?}"
        );
    }

    #[test]
    fn every_fixture_base_is_well_formed() {
        for (name, b) in fixtures::accepted() {
            assert_eq!(validate(&b), Vec::<String>::new(), "{name}");
        }
    }

    #[test]
    fn a_plane_scaled_or_not_finite_is_refused_wherever_it_is() {
        for k in [0.5, 2.0, f64::NAN, f64::INFINITY] {
            refused("unit normal", |b| b.bodies[0].cells[0].planes[0].n.x *= k);
            refused("unit normal", |b| {
                b.bodies[0].shell[0].planes[1].n = V3::X * k
            });
            refused("unit normal", |b| {
                b.claims[0].removed[0].planes[0].n = V3::X * k
            });
            refused("unit normal", |b| b.claims[0].region[0][0].n = V3::X * k);
            refused("unit normal", |b| b.bodies[0].skin[0].normal = V3::X * k);
            refused("unit normal", |b| {
                for row in &mut b.evidence {
                    if let Evidence::Certificates(list) = &mut row.evidence {
                        for c in list {
                            if let Certificate::Planes(rows) = c {
                                rows.iter_mut().for_each(|r| r.2.n = V3::X * k);
                            }
                        }
                    }
                }
            });
        }
        refused("unit normal", |b| {
            b.bodies[0].cells[0].planes[0].d = f64::NAN
        });
        refused("not orthonormal", |b| {
            let f = b.claims[0].face.as_mut().unwrap();
            f.frame.x = f.frame.y;
        });
    }

    #[test]
    fn an_index_out_of_range_is_refused_wherever_it_is() {
        refused("plane 99", |b| b.bodies[0].cells[0].faces[0].0 = 99);
        refused("vertex 99", |b| b.bodies[0].cells[0].faces[0].1[0] = 99);
        refused("material 99", |b| b.bodies[0].cells[0].material = 99);
        refused("shell cell 99", |b| b.bodies[0].cells[0].parent = 99);
        refused("vertex 9999", |b| b.bodies[0].skin[0].ring[0] = 9999);
        refused("cell 9999", |b| b.bodies[0].skin[0].source.0 = 9999);
        refused("face 99", |b| b.bodies[0].skin[0].source.1 = 99);
        refused("kind 99", |b| b.instances[0].kind = 99);
        refused("body 99", |b| b.instances[0].bodies = vec![99]);
        refused("cell that does not exist", |b| {
            b.evidence.push(Obligation {
                class: ObligationClass::C1,
                subjects: vec![],
                evidence: Evidence::Counterexample(Counterexample::Ball {
                    centre: V3::ZERO,
                    radius: 1.0,
                    a: CellAddr::Body(0, 999),
                    b: CellAddr::Body(999, 0),
                }),
            });
        });
        for c in [
            Certificate::Contact(vec![5]),
            Certificate::Path(vec![(CompRef(0, 0), CompRef(0, 0), 5)]),
        ] {
            refused("contact 5", |b| {
                b.evidence.push(Obligation {
                    class: ObligationClass::C2,
                    subjects: vec![],
                    evidence: Evidence::Certificates(vec![c]),
                })
            });
        }
        refused("skin piece 999", |b| {
            b.evidence.push(Obligation {
                class: ObligationClass::H1,
                subjects: vec![],
                evidence: Evidence::Certificates(vec![Certificate::Cover(vec![(
                    Surface::Skin(0, 999),
                    vec![],
                )])]),
            })
        });
    }

    #[test]
    fn an_unknown_instance_is_refused_wherever_it_is() {
        let nobody = InstId(0xdead);
        refused("unknown instance", |b| b.bodies[0].id = nobody);
        refused("unknown instance", |b| b.bodies[0].members[0] = nobody);
        refused("unknown instance", |b| b.bodies[0].cells[0].inst = nobody);
        refused("unknown instance", |b| b.claims[0].target = nobody);
        refused("unknown instance", |b| {
            b.evidence[0].subjects = vec![nobody]
        });
        refused("unknown instance", |b| b.instances[0].parent = Some(nobody));
    }

    #[test]
    fn a_vertex_outside_the_world_is_refused() {
        let edge = orbit_base::num::to_lattice(WORLD_MAX);
        refused("outside the world", |b| {
            b.bodies[0].cells[0].verts[0].0[1] = edge + 1
        });
        refused("outside the world", |b| {
            b.bodies[0].skin_verts[0].0[1] = -edge - 1
        });
        let mut b = good();
        b.bodies[0].skin_verts[0].0[1] = edge;
        assert!(validate(&b).is_empty());
    }

    #[test]
    fn the_tables_must_make_sense() {
        refused("format 2", |b| b.format = 2);
        refused("not finite", |b| b.ground = f64::NAN);
        refused("unknown class", |b| b.kinds[0].class = "gizmo".into());
        refused("stated not physical", |b| b.kinds[0].physical = false);
        refused("not `floor`", |b| b.kinds[0].class = "floor".into());
        refused("may be empty", |b| b.kinds[0].may_be_empty = true);
        refused("unknown rule profile `nnoe`", |b| {
            b.instances[0].facts.rules = "nnoe".into()
        });
        refused("two rows", |b| b.kinds.push(b.kinds[0].clone()));
        refused("two rows", |b| b.instances.push(b.instances[0].clone()));
        refused("own ancestor", |b| {
            let id = b.instances[0].inst;
            b.instances[0].parent = Some(id);
        });
        refused("not its own parent", |b| {
            let shell = b.bodies[0].shell[0].clone();
            b.bodies[0].shell.push(shell);
        });
        refused("claim on itself", |b| {
            b.claims[0].target = b.claims[0].claimant
        });
        refused("twice", |b| {
            let f = &mut b.instances[1].facts.facts;
            f.push(("enclosed".into(), "true".into()));
            f.push(("enclosed".into(), "false".into()));
        });
    }

    /// "A defined kind gets the row of its class" (12.3): every class of 8.6, and what a defined kind of it may state.
    #[test]
    fn whether_a_kind_is_physical_is_a_matter_of_its_class() {
        let without_cells = ["opening", "symbol", "space", "annotation"];
        for class in class_table() {
            let with_cells = !without_cells.contains(&&*class.name);
            for physical in [true, false] {
                let mut b = good();
                b.kinds.push(KindRow {
                    name: "my_own".into(),
                    class: class.name.clone(),
                    physical,
                    may_be_empty: false,
                    roles: vec![],
                    expects: vec![],
                });
                let why = validate(&b);
                assert_eq!(
                    why.is_empty(),
                    physical == with_cells,
                    "{}, {physical}: {why:?}",
                    class.name
                );
            }
        }
        refused("`lot` of class `site` is stated physical", |b| {
            b.kinds.push(KindRow {
                name: "lot".into(),
                class: "site".into(),
                ..b.kinds[0].clone()
            })
        });
    }

    /// "The cells of an instance" are those tagged with it or with a descendant (12.1): a body's are of its members.
    #[test]
    fn the_cells_of_a_body_are_of_its_members() {
        let words = "of none of its members";
        let strange = |b: &mut ProofBundle| {
            let other = b.instances[1].inst;
            assert!(b.bodies[0].id != other);
            other
        };
        refused(words, |b| {
            let other = strange(b);
            (b.bodies[0].id, b.bodies[0].members) = (other, vec![other]);
        });
        for list in 0..2 {
            refused(words, |b| {
                let other = strange(b);
                let body = &mut b.bodies[0];
                let cells = [&mut body.shell, &mut body.cells];
                cells.into_iter().nth(list).unwrap()[0].inst = other;
            });
        }
        // A member, and a child of a member, are at home.
        for child in [false, true] {
            let mut b = good();
            let (home, other) = (b.bodies[0].id, strange(&mut b));
            if child {
                b.instances[1].parent = Some(home);
            } else {
                b.bodies[0].members.push(other);
            }
            b.bodies[0].cells[0].inst = other;
            assert_eq!(validate(&b), Vec::<String>::new(), "{child}");
        }
    }

    #[test]
    fn a_lot_is_a_site_block_without_solids() {
        let row = |name: &str| KindRow {
            name: name.into(),
            class: "site".into(),
            physical: false,
            may_be_empty: true,
            roles: vec![],
            expects: vec![],
        };
        let mut b = good();
        b.kinds.push(row("lot"));
        assert_eq!(validate(&b), Vec::<String>::new());
        refused("stated not physical", |b| b.kinds.push(row("terrain")));
        refused("stated not physical", |b| b.kinds.push(row("bog")));
    }

    #[test]
    fn a_ring_of_parents_ends() {
        let mut b = good();
        let (x, y) = (b.instances[0].inst, b.instances[1].inst);
        b.instances[0].parent = Some(y);
        b.instances[1].parent = Some(x);
        assert!(validate(&b).iter().any(|w| w.contains("own ancestor")));
    }

    #[test]
    fn the_list_of_defects_is_bounded() {
        let mut b = good();
        for c in &mut b.bodies[0].cells {
            c.planes.iter_mut().for_each(|p| p.n.x = f64::NAN);
        }
        assert_eq!(validate(&b).len(), MOST);
    }
}
