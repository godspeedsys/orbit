//! What the tests of the stair solids share: a stair built with its floors, walls, rails and guards round it, and a small
//! prover that writes the bundle an engine would. It uses the kernel alone, so the checker is an independent judge.
#![allow(dead_code)]

use std::collections::BTreeMap;

use orbit_base::bundle::*;
use orbit_check::check;
use orbit_core::ids::{InstId, MaterialId};
use orbit_core::kernel::{contact, separate, settle, skin, Cell, CellTag, Separation, Solid};
use orbit_core::kinds::stair::flight::*;
use orbit_core::kinds::stair::plan::{common_area, corners, polygon_to_world, to_own};
use orbit_core::kinds::stair::rail::*;
use orbit_core::kinds::stair::rail_solids::*;
use orbit_core::kinds::stair::solids::*;
use orbit_core::kinds::stair::solve::*;
use orbit_core::kinds::stair::zones::*;
use orbit_core::kinds::{Clearance, Envelope};
use orbit_core::num::{Frame, Rect2, TOL, V2, V3};
use orbit_core::rules::rule_registry;
use orbit_core::units::UnitSystem;
use orbit_core::value::Path2;

pub const EAST: V2 = V2::new(1.0, 0.0);
pub const NORTH: V2 = V2::new(0.0, 1.0);
pub const STAIR: InstId = InstId(100);
pub const RAILS: [InstId; 2] = [InstId(101), InstId(102)];
/// The guard of the first floor crossed; the next follow it.
pub const GUARD: u128 = 110;
const GROUND: InstId = InstId(1);
const DECK: u128 = 10;
const OBJECT: u128 = 200;
const MATERIALS: [&str; 4] = ["earth", "timber", "steel", "concrete"];

pub fn profile(name: &str, shape: Shape) -> Profile {
    Profile::from_rules(&rule_registry(), name, shape).unwrap()
}

pub fn form(support: Support, open_risers: bool) -> Form {
    Form {
        support,
        open_risers,
        tread_thickness: None,
    }
}

pub fn build(name: &str, spec: &StairSpec, form: &Form) -> StairLayout {
    let p = profile(name, spec.shape);
    let s = solve(spec, &p).unwrap_or_else(|r| panic!("{r:?}")).solution;
    layout(&s, form, &p).unwrap_or_else(|d| panic!("{d:?}"))
}

pub fn shaped(shape: Shape, turn: Turn, support: Support, rise: f64) -> StairSpec {
    let plain = StairSpec::new(0.0, rise);
    StairSpec {
        shape,
        turn,
        nosing: if support == Support::Solid {
            0.0
        } else {
            plain.nosing
        },
        ..plain
    }
}

pub fn slab(top: f64, thickness: f64) -> Slab {
    Slab {
        top,
        underside: top - thickness,
    }
}

pub fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect2 {
    Rect2::from_points([V2::new(x0, y0), V2::new(x1, y1)])
}

pub fn material(role: &str, support: Support) -> MaterialId {
    let name = default_material(role, support);
    let at = MATERIALS.iter().position(|m| *m == name).unwrap();
    MaterialId(at as u128)
}

/// Everything round a stair, before it is built.
#[derive(Clone)]
pub struct Site {
    pub layout: StairLayout,
    pub frame: Frame,
    pub rules: &'static str,
    /// the floors, all of which reach beyond the stair on every side
    pub slabs: Vec<Slab>,
    /// in the own frame; each stands on the ground or on a floor
    pub walls: Vec<Standing>,
    pub mount: [Mount; 2],
    pub infill: Infill,
    pub guards: bool,
    /// the site's top; None: there is no ground
    pub ground: Option<f64>,
    /// how far the floors reach, when not 2 m beyond everything
    pub floors: Option<Rect2>,
    /// what the other stairs of its shaft have cut, and where they stand
    pub openings: Vec<Standing>,
    pub others: Vec<Standing>,
    /// other things that stand there, in the world; each is one block
    pub things: Vec<Solid>,
    /// `rail: { height: }`, and the module whose default it is without
    pub rail: Option<f64>,
    pub module: UnitSystem,
    /// added to the ids of the stair and its children, so that a bundle can hold more than one
    pub ids: u128,
}

impl Site {
    /// The stair in its own frame turned to `facing`, under one floor 250 mm thick, with both rails and the guard.
    pub fn new(layout: StairLayout, at: V2, facing: V2) -> Site {
        let frame = layout.frame(Pin::Foot, at, facing);
        Site {
            frame,
            rules: "irc",
            slabs: vec![slab(layout.arrival_level(), 0.25)],
            walls: Vec::new(),
            mount: [Mount::Auto; 2],
            infill: Infill::usual(layout.support),
            guards: true,
            ground: Some(layout.base()),
            floors: None,
            openings: Vec::new(),
            others: Vec::new(),
            things: Vec::new(),
            rail: None,
            module: UnitSystem::Metric,
            ids: 0,
            layout,
        }
    }

    pub fn id(&self, of: InstId) -> InstId {
        InstId(of.0 + self.ids)
    }

    pub fn heights(&self) -> Heights {
        let p = profile(self.rules, self.layout.solution.shape);
        Heights::new(self.rail, &p, self.module)
    }
}

pub struct Guard {
    pub well: Well,
    pub plan: WellGuard,
    pub built: BuiltRail,
}

/// The same with everything built.
pub struct House {
    pub site: Site,
    pub crossings: Vec<Crossing>,
    pub stair: Envelope,
    pub runs: [Vec<RailRun>; 2],
    pub rails: [BuiltRail; 2],
    pub guards: Vec<Guard>,
    pub zones: Vec<Clearance>,
}

impl House {
    pub fn new(site: Site) -> House {
        let l = &site.layout;
        let of = |role: &str| material(role, l.support);
        let place = |inst| Place {
            frame: &site.frame,
            inst: site.id(inst),
            material: &of,
        };
        let crossings = l.crossings(&site.slabs);
        let others = Others {
            openings: &site.openings,
            standing: &site.others,
        };
        let stair = l
            .structure_among(&place(STAIR), &crossings, &others)
            .unwrap();
        let beside = Beside {
            above: &crossings,
            walls: &site.walls,
        };
        let h = site.heights();
        let runs = [0, 1].map(|i| l.stair_rail(RailSide::BOTH[i], site.mount[i], &h, &site.walls));
        let rails = [0, 1].map(|i| {
            l.railing(&place(RAILS[i]), &runs[i], site.infill, &beside)
                .unwrap()
        });
        let guards = crossings
            .iter()
            .filter(|_| site.guards)
            .filter_map(|c| c.well.clone())
            .enumerate()
            .map(|(i, well)| {
                let plan = l.well_guard(&well, &h, &site.walls, &site.others);
                let id = InstId(GUARD + i as u128);
                let built = l
                    .railing(&place(id), &plan.runs, Infill::Balusters, &beside)
                    .unwrap();
                Guard { well, plan, built }
            })
            .collect();
        let zones = l.clearances(&place(STAIR)).unwrap();
        House {
            crossings,
            stair,
            runs,
            rails,
            guards,
            zones,
            site,
        }
    }

    pub fn envelopes(&self) -> impl Iterator<Item = &Envelope> {
        let rails = self.rails.iter().map(|r| &r.envelope);
        let guards = self.guards.iter().map(|g| &g.built.envelope);
        [&self.stair].into_iter().chain(rails).chain(guards)
    }

    /// Every cell the stair and its railings build.
    pub fn cells(&self) -> Vec<Cell> {
        self.envelopes().flat_map(cells).collect()
    }

    pub fn of(&self, role: &str) -> Vec<Cell> {
        let mut out = self.cells();
        out.retain(|c| &*c.tag.role == role);
        out
    }

    fn upright(&self, plan: &[V2], z0: f64, z1: f64, inst: InstId) -> Vec<Cell> {
        let path = Path2 {
            pts: plan.to_vec(),
            closed: true,
            ..Path2::default()
        };
        let mut level = self.site.frame;
        level.origin.z = 0.0;
        let tag = CellTag {
            inst,
            part: 0,
            role: "solid".into(),
            index: 0,
        };
        let s = Solid::prism_in(&level, &path, z0, z1, None).unwrap();
        let cells = s.cells.into_iter().enumerate();
        cells.map(|(i, c)| c.stamped(&tag, i as u32)).collect()
    }

    /// How far the floors reach: 2 m beyond the stair, its approaches and its guards.
    pub fn floor_plan(&self) -> Rect2 {
        if let Some(stated) = self.site.floors {
            return stated;
        }
        let zones = self.site.layout.zones.iter().flat_map(|z| &z.cells);
        let points = zones.flat_map(|c| corners(&c.rect));
        let r = Rect2::from_points(points.chain(self.site.layout.outline.iter().copied()));
        let by = V2::new(2.0, 2.0);
        Rect2 {
            min: r.min - by,
            max: r.max + by,
        }
    }

    /// What the posts of the floors stand on.
    fn foot(&self) -> f64 {
        self.site.ground.unwrap_or(self.site.layout.base())
    }

    pub fn bundle(&self) -> ProofBundle {
        self.bundle_with(&[])
    }

    /// This house with the stairs of others in it. The site, the floors and the walls are this one's; every stair has a
    /// well in the floors it crosses.
    pub fn bundle_with(&self, more: &[&House]) -> ProofBundle {
        let houses: Vec<&House> = [self].into_iter().chain(more.iter().copied()).collect();
        let mut b = Bundler::new(self.site.rules, self.foot());
        let plan = self.floor_plan();
        if let Some(z) = self.site.ground {
            // Under what stands beyond the floors too.
            let walls = self.site.walls.iter().flat_map(|w| w.plan.iter().copied());
            let things = self.site.things.iter().flat_map(|s| &s.cells);
            let things = things.flat_map(|c| &c.verts);
            let things = things.map(|v| to_own(&self.site.frame, v.to_v3().xy()));
            let site = corners(&plan).into_iter().chain(walls).chain(things);
            let site = Rect2::from_points(site);
            let c = self.upright(&corners(&site), z - 1.0, z, GROUND);
            b.block(GROUND, "site", None, "ground");
            b.body(GROUND, vec![(0, c.clone())], c);
        }
        // The floors, each on four posts of its own from the ground.
        let mut objects = 0;
        for (i, s) in self.site.slabs.iter().enumerate() {
            let id = InstId(DECK + i as u128);
            let shell = self.upright(&corners(&plan), s.underside, s.top, id);
            let mut kept = Solid {
                cells: shell.clone(),
            };
            b.block(id, "floor", None, &format!("deck{i}"));
            b.attest("floor.guard", id, None, true);
            for h in &houses {
                let well = h.crossings.iter().find(|c| c.slab == *s);
                let Some(w) = well.and_then(|c| c.well.as_ref()) else {
                    continue;
                };
                let region = w.region(&h.site.frame);
                let mut removed = Vec::new();
                for r in &region {
                    let (k, out) = kept.subtract_region(r);
                    kept = k;
                    removed.extend(out.cells);
                }
                b.b.claims.push(ClaimRow {
                    claimant: h.site.id(STAIR),
                    target: id,
                    role: VoidRole::Well,
                    auto: true,
                    face: None,
                    region: region.into_iter().map(|r| r.planes).collect(),
                    removed: removed.iter().map(|c| row(c, 3)).collect(),
                });
            }
            // As after every cut (5.3).
            let settled = settle(kept.cells);
            assert!(settled.dropped.is_empty());
            b.body(id, vec![(3, settled.cells)], shell);
            for c in corners(&plan) {
                let to = |v: f64, mid: f64| if v < mid { v + 0.2 } else { v - 0.2 };
                let mid = plan.center();
                // Side by side with those of the other floors.
                let by = V2::new(if c.x < mid.x { 0.2 } else { -0.2 }, 0.0) * i as f64;
                let post =
                    Rect2::from_points([c + by, V2::new(to(c.x, mid.x), to(c.y, mid.y)) + by]);
                let mut z0 = self.foot();
                for lower in self.site.slabs.iter().filter(|o| o.top < s.underside) {
                    z0 = z0.max(lower.top);
                }
                b.object(
                    OBJECT + objects,
                    self.upright(&corners(&post), z0, s.underside, InstId(OBJECT + objects)),
                );
                objects += 1;
            }
        }
        for w in &self.site.walls {
            let id = OBJECT + objects;
            b.object(id, self.upright(&w.plan, w.low, w.high, InstId(id)));
            objects += 1;
        }

        for s in &self.site.things {
            let id = InstId(OBJECT + objects);
            let tag = CellTag {
                inst: id,
                part: 0,
                role: "solid".into(),
                index: 0,
            };
            let cells = s
                .cells
                .iter()
                .zip(0..)
                .map(|(c, i)| c.clone().stamped(&tag, i));
            b.object(id.0, cells.collect());
            objects += 1;
        }
        for h in houses {
            h.add_stair(&mut b);
        }
        b.finish()
    }

    /// The stair, its rails, its guards, its row and its zones.
    fn add_stair(&self, b: &mut Bundler) {
        let l = &self.site.layout;
        let stair = self.site.id(STAIR);
        let name = ["up", "next"][usize::from(self.site.ids > 0)];
        b.block(stair, "stair", None, name);
        let railed = self.runs.iter().any(|r| !r.is_empty());
        b.facts(
            stair,
            &[
                ("shape", l.solution.shape.word()),
                ("railing", if railed { "auto" } else { "none" }),
            ],
        );
        let gaps = self.rails.iter().filter_map(|r| r.gap);
        let gap = gaps.chain(l.riser_gap()).fold(0.0, f64::max);
        b.attest("stair.gap.max", stair, Some(gap), gap <= CLEAR + TOL);
        b.envelope(stair, &self.stair);
        let rails = RAILS.map(|id| self.site.id(id));
        for ((id, r), side) in rails.into_iter().zip(&self.rails).zip(["left", "right"]) {
            b.block(id, "railing", Some(stair), &format!("{name}.rail_{side}"));
            b.envelope(id, &r.envelope);
        }
        for (i, g) in self.guards.iter().enumerate() {
            let id = self.site.id(InstId(GUARD + i as u128));
            b.block(id, "railing", Some(stair), &format!("{name}.well_guard{i}"));
            b.envelope(id, &g.built.envelope);
        }
        b.b.stairs
            .push(l.stair_row(&self.site.frame, stair, &rails));
        b.b.clearances
            .extend(self.zones.iter().map(|z| ClearanceRow {
                owner: stair,
                name: z.name.clone(),
                kind: z.kind,
                cells: z.cells.iter().map(|c| row(c, 0)).collect(),
                required: z.required,
            }));
    }
}

pub fn cells(e: &Envelope) -> Vec<Cell> {
    let all = e.parts.iter().flat_map(|p| p.solid.cells.iter().cloned());
    all.collect()
}

pub fn row(c: &Cell, material: u32) -> CellRow {
    CellRow {
        planes: c.planes.clone(),
        verts: c.verts.clone(),
        faces: c.faces.iter().map(|f| (f.plane, f.ring.clone())).collect(),
        inst: c.tag.inst,
        part: c.tag.part,
        role: c.tag.role.clone(),
        index: c.tag.index,
        material,
        parent: c.parent,
    }
}

type Found<'a> = (CellAddr, &'a Cell);

fn planes<'a>(pairs: impl Iterator<Item = (Found<'a>, Found<'a>)>) -> Evidence {
    let mut rows = Vec::new();
    for ((a, x), (b, y)) in pairs {
        if !x.aabb().grown(3.0 * TOL).overlaps(&y.aabb()) {
            continue;
        }
        match separate(x, y) {
            Separation::Apart(p) => rows.push((a, b, p)),
            Separation::Overlap { centre, radius } if radius > 0.000_13 => {
                return Evidence::Counterexample(Counterexample::Ball {
                    centre,
                    radius,
                    a,
                    b,
                })
            }
            _ => return Evidence::Nothing,
        }
    }
    Evidence::Certificates(vec![Certificate::Planes(rows)])
}

struct Bundler {
    b: ProofBundle,
    /// the cells of each body
    solids: Vec<Vec<Cell>>,
}

impl Bundler {
    fn new(rules: &str, ground: f64) -> Bundler {
        let b = ProofBundle {
            format: 1,
            catalog: 1,
            rules: rules.into(),
            ground,
            kinds: vec![],
            materials: MATERIALS.iter().map(|m| (*m).into()).collect(),
            instances: vec![],
            bodies: vec![],
            claims: vec![],
            relations: vec![],
            contacts: vec![],
            roofs: vec![],
            stairs: vec![],
            clearances: vec![],
            lines: vec![],
            attested: vec![],
            issued: vec![],
            narrowed: vec![],
            evidence: vec![],
        };
        Bundler { b, solids: vec![] }
    }

    fn block(&mut self, inst: InstId, class: &str, parent: Option<InstId>, path: &str) {
        let kinds = &mut self.b.kinds;
        let kind = kinds.iter().position(|k| &*k.name == class);
        let kind = kind.unwrap_or_else(|| {
            kinds.push(KindRow {
                name: class.into(),
                class: class.into(),
                physical: true,
                may_be_empty: class == "railing",
                roles: vec![],
                expects: vec![],
            });
            kinds.len() - 1
        });
        self.b.instances.push(InstRow {
            inst,
            kind: kind as u32,
            parent,
            path: path.into(),
            at: None,
            state: InstState::Evaluated,
            bodies: vec![],
            storeys: vec![],
            facts: InstFacts {
                rules: self.b.rules.clone(),
                facts: vec![],
            },
        });
    }

    fn facts(&mut self, inst: InstId, list: &[(&str, &str)]) {
        let row = self.b.instances.iter_mut().find(|r| r.inst == inst);
        let list = list.iter().map(|(a, b)| ((*a).into(), (*b).into()));
        row.unwrap().facts.facts = list.collect();
    }

    fn attest(&mut self, rule: &str, subject: InstId, measured: Option<f64>, holds: bool) {
        self.b.attested.push(AttestRow {
            rule: rule.into(),
            subject,
            measured,
            holds,
            message: String::new(),
        });
    }

    fn object(&mut self, id: u128, c: Vec<Cell>) {
        self.block(InstId(id), "object", None, &format!("object{id}"));
        self.body(InstId(id), vec![(3, c.clone())], c);
    }

    fn body(&mut self, id: InstId, cells: Vec<(u32, Vec<Cell>)>, shell: Vec<Cell>) {
        let with = |(m, list): &(u32, Vec<Cell>)| -> Vec<CellRow> {
            list.iter().map(|c| row(c, *m)).collect()
        };
        let rows: Vec<CellRow> = cells.iter().flat_map(with).collect();
        let solid: Vec<Cell> = cells.into_iter().flat_map(|c| c.1).collect();
        let s = skin(&solid).unwrap();
        let material = rows[0].material;
        self.b.bodies.push(BodyRow {
            id,
            members: vec![id],
            shell: shell.iter().map(|c| row(c, material)).collect(),
            cells: rows,
            dropped: vec![],
            skin_verts: s.verts,
            skin: s
                .pieces
                .into_iter()
                .map(|p| SkinRow {
                    ring: p.ring,
                    normal: p.normal,
                    source: p.source,
                })
                .collect(),
        });
        self.solids.push(solid);
    }

    /// One body for each material of the block.
    fn envelope(&mut self, id: InstId, e: &Envelope) {
        let mut by: BTreeMap<u128, Vec<Cell>> = BTreeMap::new();
        for p in &e.parts {
            let list = by.entry(p.material.0).or_default();
            list.extend(p.solid.cells.iter().cloned());
        }
        for (m, mut list) in by {
            for (i, c) in list.iter_mut().enumerate() {
                c.parent = i as u32;
            }
            self.body(id, vec![(m as u32, list.clone())], list);
        }
    }

    fn finish(mut self) -> ProofBundle {
        use ObligationClass::*;
        for r in &mut self.b.instances {
            let holds = |b: &BodyRow| b.cells.iter().any(|c| c.inst == r.inst);
            let bodies = self.b.bodies.iter().enumerate();
            r.bodies = bodies
                .filter(|(_, b)| holds(b))
                .map(|(i, _)| i as u32)
                .collect();
            if r.bodies.is_empty() {
                r.state = InstState::Empty;
            }
        }
        let named: Vec<Vec<Found>> = self
            .solids
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let name = |k: usize| CellAddr::Body(i as u32, k as u32);
                s.iter().enumerate().map(|(k, c)| (name(k), c)).collect()
            })
            .collect();
        let mut out = Vec::new();
        let mut push = |class, subjects: &[InstId], evidence| {
            out.push(Obligation {
                class,
                subjects: subjects.to_vec(),
                evidence,
            })
        };
        let data = || Evidence::Certificates(vec![Certificate::Data]);
        for (body, own) in self.b.bodies.iter().zip(&named) {
            for class in [G1, G3, G4] {
                push(class, &[body.id], data());
            }
            let pairs = own
                .iter()
                .enumerate()
                .flat_map(|(i, a)| own.iter().skip(i + 1).map(|b| (*a, *b)));
            push(G2, &[body.id], planes(pairs));
            if body.id != GROUND {
                push(S1, &[body.id], data());
            }
        }
        let mut contacts = Vec::new();
        for (i, x) in self.b.bodies.iter().enumerate() {
            for (j, y) in self.b.bodies.iter().enumerate().skip(i + 1) {
                let pairs = || {
                    let all = named[i].iter();
                    all.flat_map(|a| named[j].iter().map(|b| (*a, *b)))
                };
                let e = planes(pairs());
                if e != Evidence::Certificates(vec![Certificate::Planes(vec![])]) {
                    push(C1, &[x.id, y.id], e);
                }
                contacts.extend(pairs().filter_map(|((a, x), (b, y))| {
                    let c = contact(x, y)?;
                    Some(ContactRow {
                        a,
                        b,
                        plane: c.plane,
                        polygon: c.ring,
                    })
                }));
            }
        }
        // What the wells took from each floor lies outside what is left of it.
        let claims = &self.b.claims;
        let gone: Vec<Vec<Cell>> = claims.iter().map(|c| self.gone(c)).collect();
        for (n, c) in claims.iter().enumerate() {
            let i = self.b.bodies.iter().position(|b| b.id == c.target).unwrap();
            let own = &named[i];
            let out: Vec<Found> = gone[n]
                .iter()
                .enumerate()
                .map(|(k, c)| (CellAddr::Removed(n as u32, k as u32), c))
                .collect();
            let pairs = out.iter().enumerate().flat_map(|(k, a)| {
                let rest = own.iter().chain(out.iter().skip(k + 1));
                rest.map(move |b| (*a, *b))
            });
            push(G5, &[c.target], planes(pairs));
            push(G5, &[c.claimant, c.target], data());
        }
        let cut: Vec<InstId> = claims.iter().map(|c| c.target).collect();
        for body in self.b.bodies.iter().filter(|b| !cut.contains(&b.id)) {
            let none = Certificate::Planes(vec![]);
            push(G5, &[body.id], Evidence::Certificates(vec![none]));
        }
        let zones: Vec<Vec<Cell>> = self
            .b
            .clearances
            .iter()
            .map(|c| rebuilt(&c.cells))
            .collect();
        for stair in self.b.stairs.iter().map(|s| s.stair) {
            let zones = zones.iter().enumerate().flat_map(|(i, z)| {
                let name = move |k: usize| CellAddr::Zone(i as u32, k as u32);
                z.iter().enumerate().map(move |(k, c)| (name(k), c))
            });
            let clearances = &self.b.clearances;
            let mine = zones.filter(|(at, _)| match at {
                CellAddr::Zone(i, _) => clearances[*i as usize].owner == stair,
                _ => false,
            });
            let zones: Vec<Found> = mine.collect();
            let solid = named.iter().flatten();
            let pairs = solid.flat_map(|a| zones.iter().map(|z| (*a, *z)));
            push(L1, &[stair], planes(pairs));
        }
        if &*self.b.rules != "none" {
            for s in &self.b.stairs {
                push(R1, &[s.stair], data());
            }
            for r in self
                .b
                .instances
                .iter()
                .filter(|r| r.path.starts_with("deck"))
            {
                push(R1, &[r.inst], data());
            }
        }
        self.b.evidence = out;
        self.b.contacts = contacts;
        self.b
    }

    fn gone(&self, c: &ClaimRow) -> Vec<Cell> {
        rebuilt(&c.removed)
    }
}

fn rebuilt(rows: &[CellRow]) -> Vec<Cell> {
    let origin = orbit_core::kernel::FaceOrigin::CUT;
    rows.iter()
        .map(|r| Cell {
            planes: r.planes.clone(),
            verts: r.verts.clone(),
            faces: r
                .faces
                .iter()
                .map(|(p, ring)| orbit_core::kernel::CellFace {
                    plane: *p,
                    ring: ring.clone(),
                    origin: origin.clone(),
                })
                .collect(),
            tag: CellTag {
                inst: r.inst,
                part: r.part,
                role: r.role.clone(),
                index: r.index,
            },
            parent: r.parent,
        })
        .collect()
}

/// What the checker does not accept, in words.
pub fn refused(b: &ProofBundle) -> Vec<String> {
    let r = check(b);
    let mut out: Vec<String> = r
        .verdicts
        .iter()
        .filter(|v| v.2 != Verdict::Proven)
        .map(|(class, who, v, why)| format!("{class:?} {who:?} {v:?}: {why}"))
        .collect();
    if out.is_empty() && !r.accepted {
        out.push("not accepted".into());
    }
    out
}

#[track_caller]
pub fn assert_accepted(h: &House) {
    let no = refused(&h.bundle());
    assert!(no.is_empty(), "{}", no.join("\n"));
}

/// The area two cells touch in; 0 when they do not.
pub fn touching(a: &Cell, b: &Cell) -> f64 {
    contact(a, b).map_or(0.0, |c| c.area)
}

pub fn world(site: &Site, plan: &[V2]) -> Vec<V2> {
    polygon_to_world(&site.frame, plan)
}

pub fn shares(a: &Rect2, b: &Rect2) -> bool {
    common_area(a, b) > 1e-6
}

/// The highest and the lowest point of a cell.
pub fn upright_extent(c: &Cell) -> (f64, f64) {
    c.extent(V3::Z)
}

/// A random site: a legal stair of any style in any direction, perhaps mirrored, under the floor it arrives on and
/// perhaps through another, perhaps with a wall close to one side.
pub mod random {
    use super::*;
    use proptest::prelude::*;

    #[derive(Clone, Debug)]
    pub struct Any {
        pub rules: &'static str,
        pub spec: StairSpec,
        pub form: Form,
        deck: f64,
        /// where another floor is as a part of the rise, and its thickness
        between: Option<(f64, f64)>,
        facing: f64,
        mirrored: bool,
        infill: Infill,
        /// on the right or the left, how far from the stair, from where to where as parts of the length
        wall: Option<(bool, f64, f64, f64)>,
        /// how far beyond the floors, on that side, there is another as high as the house
        outer: Option<f64>,
        /// a stated rail height that is legal both on a flight and on a guard, where the profile has one
        rail: Option<f64>,
        imperial: bool,
    }

    impl Any {
        /// None: this one is no legal stair.
        pub fn site(&self) -> Option<Site> {
            let p = profile(self.rules, self.spec.shape);
            let s = solve(&self.spec, &p).ok()?.solution;
            // What the author pinned may break a rule: that is for R1 to say, and no legal stair.
            if !s.breaches(&p).is_empty() {
                return None;
            }
            let l = layout(&s, &self.form, &p).unwrap();
            let dir = V2::new(self.facing.cos(), self.facing.sin());
            let mut site = Site::new(l, V2::new(11.7, -4.3), dir);
            site.rules = self.rules;
            site.infill = self.infill;
            // Under `ibc` a guard is higher than a handrail may be.
            site.rail = self.rail.filter(|_| self.rules == "irc");
            if self.imperial {
                site.module = UnitSystem::Imperial;
            }
            if self.mirrored {
                site.frame.x = -site.frame.x;
            }
            let (z0, z1) = (site.layout.base(), site.layout.arrival_level());
            let deck = slab(z1, self.deck.min((z1 - z0) / 2.0));
            site.slabs = vec![deck];
            if let Some((at, thick)) = self.between {
                let mid = slab(z0 + at * (z1 - z0), thick);
                // Room for a storey and its guard between the two. A floor at the height of what carries the landing, but
                // below the landing itself, is in no zone, so 7.5 cuts no well for it and the two collide: see
                // `a_floor_at_the_height_of_a_landings_structure_is_refuted`.
                let landing = site.layout.landing.as_ref();
                let beside = landing.is_some_and(|l| {
                    mid.top > l.top - 0.5 && mid.underside < l.top + site.layout.solution.riser
                });
                if mid.underside > z0 + 0.1 && mid.top < deck.underside - 1.2 && !beside {
                    site.slabs.push(mid);
                }
            }
            if let Some((right, off, a, b)) = self.wall {
                let o = Rect2::from_points(site.layout.outline.iter().copied());
                let len = o.size().y + 1.0;
                let (y0, y1) = (o.min.y + a.min(b) * len, o.min.y + a.max(b) * len + 0.2);
                let x = if right {
                    (o.max.x + off, o.max.x + off + 0.1)
                } else {
                    (o.min.x - off - 0.1, o.min.x - off)
                };
                // From each floor to the next, as walls are built.
                let mut low = z0;
                let mut slabs = site.slabs.clone();
                slabs.sort_by(|a, b| a.top.total_cmp(&b.top));
                let wall = rect(x.0, y0, x.1, y1);
                let mut zones = site.layout.zones.iter().flat_map(|z| &z.cells);
                if zones.any(|z| shares(&z.rect, &wall)) {
                    return Some(site);
                }
                let plan = corners(&wall).to_vec();
                for s in slabs {
                    site.walls.push(Standing {
                        plan: plan.clone(),
                        low,
                        high: s.underside,
                    });
                    low = s.top;
                }
                site.walls.push(Standing {
                    plan,
                    low,
                    high: low + 2.4,
                });
                if let Some(past) = self.outer {
                    // The floors reach 2 m beyond the stair and its zones, as `House::floor_plan` has it.
                    let zones = site.layout.zones.iter().flat_map(|z| &z.cells);
                    let whole = zones.fold(o, |all, z| all.union(&z.rect));
                    let x = if right {
                        whole.max.x + 2.0 + past
                    } else {
                        whole.min.x - 2.2 - past
                    };
                    site.walls.push(Standing {
                        plan: corners(&rect(x, whole.min.y, x + 0.2, whole.max.y)).to_vec(),
                        low: z0,
                        high: z1 + 2.4,
                    });
                }
            }
            Some(site)
        }
    }

    pub fn any_site() -> impl Strategy<Value = Any> {
        let spec = (
            (-5.0f64..5.0, 0.42f64..3.6),
            (0usize..3, any::<bool>(), 0usize..2),
            proptest::option::weighted(0.4, 0.92f64..1.6),
            (
                0.0f64..0.4,
                prop_oneof![Just(0.0), Just(0.025), 0.0f64..=0.05],
            ),
            proptest::option::weighted(0.3, 2u32..14),
            proptest::option::weighted(0.3, 0.255f64..0.32),
        );
        let rest = (
            (0usize..3, any::<bool>(), 0usize..4),
            (
                0.1f64..0.5,
                proptest::option::of((0.1f64..0.9, 0.1f64..0.3)),
            ),
            (-3.0f64..3.0, any::<bool>()),
            proptest::option::of((
                any::<bool>(),
                prop_oneof![Just(0.0), 0.0f64..0.25],
                0.0f64..1.0,
                0.0f64..1.0,
            )),
            (
                proptest::option::of(0.0f64..3.0),
                proptest::option::weighted(
                    0.4,
                    prop_oneof![Just(0.9144), Just(0.9652), 0.9144f64..0.9652],
                ),
                any::<bool>(),
            ),
        );
        (spec, rest).prop_map(|(spec, rest)| {
            let ((from, rise), (shape, left, rules), width, (gap, nosing), after, going) = spec;
            let ((support, open, infill), (deck, between), (facing, mirrored), wall, more) = rest;
            let (outer, rail, imperial) = more;
            let support = Support::ALL[support];
            let turn = if left { Turn::Left } else { Turn::Right };
            let plain = shaped(Shape::ALL[shape], turn, support, 1.0);
            Any {
                rules: ["irc", "ibc"][rules],
                spec: StairSpec {
                    from,
                    to: from + rise,
                    width,
                    gap,
                    nosing: if support == Support::Solid {
                        0.0
                    } else {
                        nosing
                    },
                    landing_after: after,
                    going,
                    ..plain
                },
                form: form(support, open),
                deck,
                between,
                facing,
                mirrored,
                infill: Infill::ALL[infill],
                wall,
                outer,
                rail,
                imperial,
            }
        })
    }
}
