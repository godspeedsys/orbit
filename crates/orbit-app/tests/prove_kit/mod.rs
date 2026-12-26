//! Models built by hand for the tests of the prover: blocks of real kernel cells, cut by claims, settled and skinned as
//! section 5.4 has it, in place of the evaluator.
#![allow(dead_code)]

pub mod build;

use std::collections::BTreeMap;
use std::sync::Arc;

use orbit_base::bundle::*;
use orbit_base::ids::{InstId, KindRef, MaterialId, RecordId, Sym};
use orbit_base::num::{Frame, Plane, V2, V3};
use orbit_check::check;
use orbit_core::eval::{ClaimInfo, InstInfo, Model, ProofFacts, Relation};
use orbit_core::kernel::{settle, skin_with, Body, Cell, CellTag, ConvexRegion, Settled, Solid};
use orbit_core::kinds::{Claim, Clearance, Presentation, RuleFact};
use orbit_core::value::Path2;

pub type Span = [f64; 2];

pub fn turned(degrees: f64) -> Frame {
    let (sin, cos) = degrees.to_radians().sin_cos();
    Frame {
        origin: V3::new(1.5, -0.75, 0.0),
        x: V3::new(cos, sin, 0.0),
        y: V3::new(-sin, cos, 0.0),
        z: V3::Z,
    }
}

/// Straight, by 30 degrees, and by an angle that is no fraction of a turn.
pub fn upright() -> Vec<(&'static str, Frame)> {
    vec![
        ("straight", Frame::WORLD),
        ("30 degrees", turned(30.0)),
        ("an odd angle", turned(std::f64::consts::SQRT_2 * 17.0)),
    ]
}

/// The frame of a mirrored group: the third axis is still up.
pub fn mirrored(f: Frame) -> Frame {
    Frame { x: -f.x, ..f }
}

/// No axis of it is along the world's.
pub fn leaning() -> Frame {
    let flat = turned(24.04);
    let (sin, cos) = 0.3f64.sin_cos();
    Frame {
        x: flat.x,
        y: flat.y * cos + flat.z * sin,
        z: flat.z * cos - flat.y * sin,
        ..flat
    }
}

pub fn path(points: &[(f64, f64)], holes: &[&[(f64, f64)]]) -> Path2 {
    let ring = |r: &[(f64, f64)]| r.iter().map(|(x, y)| V2::new(*x, *y)).collect::<Vec<_>>();
    Path2 {
        pts: ring(points),
        closed: true,
        fixed: vec![false; points.len()],
        labels: vec![None; points.len()],
        holes: holes.iter().map(|h| ring(h)).collect(),
        ends: [None, None],
    }
}

/// A vertical prism of the frame.
pub fn prism(f: &Frame, p: &Path2, z: Span) -> Vec<Cell> {
    let solid = Solid::prism_in(f, p, z[0], z[1], None).expect("a prism");
    solid.cells
}

pub fn cuboid(f: &Frame, x: Span, y: Span, z: Span) -> Vec<Cell> {
    let ring = [(x[0], y[0]), (x[1], y[0]), (x[1], y[1]), (x[0], y[1])];
    prism(f, &path(&ring, &[]), z)
}

/// A plane given by a point and a direction of a frame.
pub fn plane_in(f: &Frame, p: V3, n: V3) -> Plane {
    let turn = |v: V3| f.x * v.x + f.y * v.y + f.z * v.z;
    Plane::through(f.origin + turn(p), turn(n))
}

/// The box as a region a claim takes.
pub fn region(f: &Frame, x: Span, y: Span, z: Span) -> ConvexRegion {
    let (lo, hi) = (V3::new(x[0], y[0], z[0]), V3::new(x[1], y[1], z[1]));
    let sides = [
        (lo, -V3::X),
        (hi, V3::X),
        (lo, -V3::Y),
        (hi, V3::Y),
        (lo, -V3::Z),
        (hi, V3::Z),
    ];
    ConvexRegion {
        planes: sides.iter().map(|(p, n)| plane_in(f, *p, *n)).collect(),
    }
}

/// The class of a kind of section 8, and whether it has cells.
fn class_of(kind: &str) -> (&'static str, bool) {
    match kind {
        "terrain" | "water" => ("site", true),
        "floor" => ("floor", true),
        "railing" => ("railing", true),
        "wall" => ("wall", true),
        "roof" | "dormer_roof" => ("roof", true),
        // `level` has no row in the class table and no cells.
        "level" => ("level", false),
        "opening" => ("opening", false),
        "parapet" => ("wall", true),
        "window" => ("window", true),
        "door" => ("door", true),
        "skylight" => ("skylight", true),
        "glazing" => ("glazing", true),
        "stair" => ("stair", true),
        "stair_rail" => ("railing", true),
        _ => ("object", true),
    }
}

/// A block's cells: the run or flight they belong to, their role, and the material.
#[derive(Clone)]
pub struct Piece {
    pub of: InstId,
    pub part: u16,
    pub role: &'static str,
    pub material: u128,
    /// the index of the first cell; the others count on
    pub first: u32,
    pub cells: Vec<Cell>,
}

pub fn piece(of: InstId, cells: Vec<Cell>) -> Piece {
    Piece {
        of,
        part: 0,
        role: "body",
        material: 1,
        first: 0,
        cells,
    }
}

#[derive(Clone)]
struct Plan {
    id: InstId,
    members: Vec<InstId>,
    shell: Vec<Cell>,
    materials: Vec<MaterialId>,
}

/// A model under construction.
#[derive(Clone)]
pub struct Kit {
    pub f: Frame,
    pub insts: BTreeMap<InstId, InstInfo>,
    pub claims: Vec<ClaimInfo>,
    pub relations: Vec<Relation>,
    pub zones: BTreeMap<InstId, Vec<Clearance>>,
    pub rules: BTreeMap<InstId, Vec<RuleFact>>,
    pub stairs: Vec<StairRow>,
    pub roofs: Vec<RoofRow>,
    pub facts: ProofFacts,
    bodies: Vec<Plan>,
}

impl Kit {
    pub fn new(f: Frame) -> Kit {
        Kit {
            f,
            insts: BTreeMap::new(),
            claims: vec![],
            relations: vec![],
            zones: BTreeMap::new(),
            rules: BTreeMap::new(),
            stairs: vec![],
            roofs: vec![],
            facts: ProofFacts {
                catalog: 1,
                rules: "irc".into(),
                materials: BTreeMap::from([
                    (MaterialId(1), Sym::from("stone")),
                    (MaterialId(2), Sym::from("oak")),
                ]),
                ..ProofFacts::default()
            },
            bodies: vec![],
        }
    }

    /// An instance without cells yet. The ids run against the order of the document, as hashes do.
    pub fn block(&mut self, path: &str, kind: &str) -> InstId {
        let (class, physical) = class_of(kind);
        let reference = KindRef::Builtin(kind.into());
        let row = KindRow {
            name: kind.into(),
            class: class.into(),
            physical,
            may_be_empty: !physical || class == "railing",
            roles: vec![],
            expects: vec![],
        };
        self.facts.kinds.insert(reference.clone(), row);
        self.block_of(path, reference, class)
    }

    pub fn block_of(&mut self, path: &str, kind: KindRef, class: &str) -> InstId {
        let n = self.insts.len() as u128;
        let id = InstId(1000 - n);
        self.facts.order.push(id);
        self.insts.insert(
            id,
            InstInfo {
                kind,
                class: class.into(),
                record: Some(RecordId(n + 1)),
                parent: None,
                path: path.into(),
                state: InstState::Evaluated,
                bodies: vec![],
                storeys: vec![],
                facts: InstFacts {
                    rules: "irc".into(),
                    facts: vec![],
                },
            },
        );
        id
    }

    pub fn inst(&mut self, id: InstId) -> &mut InstInfo {
        self.insts.get_mut(&id).expect("an instance")
    }

    /// One body of these pieces. Its id is the first one's block.
    pub fn body(&mut self, pieces: Vec<Piece>) {
        let (mut shell, mut materials, mut members) = (Vec::new(), Vec::new(), Vec::new());
        for p in &pieces {
            if !members.contains(&p.of) {
                members.push(p.of);
            }
            let tag = CellTag {
                inst: p.of,
                part: p.part,
                role: p.role.into(),
                index: 0,
            };
            for (k, c) in (p.first..).zip(&p.cells) {
                let parent = shell.len() as u32;
                let tag = CellTag {
                    index: k,
                    ..tag.clone()
                };
                shell.push(c.clone().stamped(&tag, parent));
                materials.push(MaterialId(p.material));
            }
        }
        self.bodies.push(Plan {
            id: pieces[0].of,
            members,
            shell,
            materials,
        });
    }

    /// A block that is one body.
    pub fn solid(&mut self, path: &str, kind: &str, cells: Vec<Cell>) -> InstId {
        let id = self.block(path, kind);
        self.body(vec![piece(id, cells)]);
        id
    }

    pub fn claim(
        &mut self,
        claimant: InstId,
        target: InstId,
        role: VoidRole,
        region: Vec<ConvexRegion>,
    ) {
        self.claims.push(ClaimInfo {
            claim: Claim {
                target,
                region,
                role,
                face: None,
            },
            claimant,
            auto: false,
            removed: vec![],
        });
    }

    /// The same, of a guest in a face of its host.
    pub fn host(
        &mut self,
        guest: InstId,
        face: &FaceRow,
        role: VoidRole,
        region: Vec<ConvexRegion>,
    ) {
        self.claim(guest, face.owner, role, region);
        self.claims.last_mut().expect("a claim").claim.face = Some(face.name.clone());
        let key = (face.owner, face.name.clone());
        self.facts.faces.insert(key, face.clone());
    }

    pub fn state(&mut self, inst: InstId, facts: &[(&str, &str)]) {
        let facts = facts.iter().map(|(k, v)| (Sym::from(*k), Sym::from(*v)));
        self.inst(inst).facts.facts.extend(facts);
    }

    /// The body of a block, by its place in the bundle.
    pub fn place_of(&self, inst: InstId) -> u32 {
        let at = self.bodies.iter().position(|b| b.members.contains(&inst));
        at.expect("a body") as u32
    }

    pub fn relate(&mut self, kind: RelationKind, subject: InstId, object: InstId, clear: f64) {
        self.relations.push(Relation {
            kind,
            subject,
            object,
            clear,
            auto: false,
        });
    }

    /// A zone the block declares free, in the kit's frame.
    pub fn declare_free(&mut self, owner: InstId, x: Span, y: Span, z: Span) {
        let zone = Clearance {
            name: "front".into(),
            kind: ClearanceKind::Declared,
            cells: cuboid(&self.f, x, y, z),
            required: 0.0,
        };
        self.zones.entry(owner).or_default().push(zone);
    }

    fn is_within(&self, inst: InstId, ancestor: InstId) -> bool {
        inst == ancestor
            || (self.insts.get(&inst).and_then(|i| i.parent))
                .is_some_and(|p| self.is_within(p, ancestor))
    }

    /// Cuts the claims from their targets in order, settles and skins, and puts it together as the evaluator would.
    pub fn model(&self) -> Model {
        let mut rest: Vec<Vec<Cell>> = self.bodies.iter().map(|b| b.shell.clone()).collect();
        let mut claims = self.claims.clone();
        for c in &mut claims {
            for cells in &mut rest {
                let (mine, mut kept): (Vec<Cell>, Vec<Cell>) = (cells.drain(..))
                    .partition(|cell| self.is_within(cell.tag.inst, c.claim.target));
                let mut mine = Solid { cells: mine };
                for r in &c.claim.region {
                    let (left, out) = mine.subtract_region(r);
                    mine = left;
                    c.removed.extend(out.cells);
                }
                kept.extend(mine.cells);
                *cells = kept;
            }
        }
        let bodies = (self.bodies.iter().zip(rest))
            .map(|(plan, cells)| {
                let Settled { cells, dropped } = settle(cells);
                let material = |c: &Cell| plan.materials[c.parent as usize];
                Body {
                    id: plan.id,
                    members: plan.members.clone(),
                    shell: plan.shell.clone(),
                    skin: skin_with(&cells, material).expect("a skin"),
                    cells,
                    dropped,
                }
            })
            .collect();
        let mut proof = self.facts.clone();
        proof.cell_materials = self.bodies.iter().map(|b| b.materials.clone()).collect();
        // A stair says what it is made of in its presentation, as its kind does.
        let mut presentations: BTreeMap<InstId, Arc<Presentation>> = BTreeMap::new();
        let rows = self.stairs.iter().map(|s| &s.stair);
        for id in self.zones.keys().chain(self.rules.keys()).chain(rows) {
            let shown = Presentation {
                clearances: self.zones.get(id).cloned().unwrap_or_default(),
                rules: self.rules.get(id).cloned().unwrap_or_default(),
                stair: self.stairs.iter().find(|s| s.stair == *id).cloned(),
                ..Presentation::default()
            };
            presentations.insert(*id, Arc::new(shown));
        }
        Model {
            seq: 0,
            insts: self.insts.clone(),
            bodies,
            claims,
            relations: self.relations.clone(),
            roofs: self.roofs.clone(),
            stairs: vec![],
            presentations,
            diags: vec![],
            style: Default::default(),
            proof,
        }
    }

    pub fn prove(&self) -> ProofBundle {
        self.model().prove(&[])
    }
}

// ---- what the checker says ----

pub type Fault = (ObligationClass, Vec<InstId>, Verdict, String);

/// The verdicts that are not `Proven`.
pub fn faults(b: &ProofBundle) -> Vec<Fault> {
    let all = check(b).verdicts.into_iter();
    all.filter(|v| v.2 != Verdict::Proven).collect()
}

#[track_caller]
pub fn accepted(what: &str, b: &ProofBundle) {
    let report = check(b);
    assert_eq!(faults(b), [], "{what}");
    assert!(report.accepted, "{what}");
}

/// The bundle has this verdict of this class, and its message has all of these words.
#[track_caller]
pub fn refused(
    what: &str,
    b: &ProofBundle,
    class: ObligationClass,
    verdict: Verdict,
    words: &[&str],
) {
    let found = faults(b);
    assert!(
        found
            .iter()
            .any(|(c, _, v, m)| (*c, *v) == (class, verdict) && words.iter().all(|w| m.contains(w))),
        "{what}: no {class:?} {verdict:?} with {words:?} in {found:#?}"
    );
    assert!(!check(b).accepted, "{what}");
}

/// The classes with a verdict that is not `Proven`, each once.
pub fn failing(b: &ProofBundle) -> Vec<ObligationClass> {
    let mut out: Vec<_> = faults(b).into_iter().map(|f| f.0).collect();
    out.sort_unstable();
    out.dedup();
    out
}

// ---- random numbers ----

/// A small generator of its own (splitmix64), so that a failure is found again by its number.
pub struct Dice(pub u64);

impl Dice {
    pub fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn within(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
}
