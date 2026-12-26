//! Test support: small bodies and bundles built by hand, and a prover just strong enough for them. It shares nothing with
//! `orbit-core`; what it builds is what the fixture files under `tests/fixtures` hold.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{P3i, Plane, TOL, T_SEP, V2, V3};

/// Where a hand-built piece stands: an origin and three square axes.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub origin: V3,
    pub x: V3,
    pub y: V3,
    pub z: V3,
}

/// cos 30°
const C30: f64 = 0.866_025_403_784_438_6;

impl Pose {
    pub const fn at(x: f64, y: f64, z: f64) -> Pose {
        Pose {
            origin: V3::new(x, y, z),
            x: V3::X,
            y: V3::Y,
            z: V3::Z,
        }
    }

    pub const fn turned(cos: f64, sin: f64, x: f64, y: f64, z: f64) -> Pose {
        Pose {
            origin: V3::new(x, y, z),
            x: V3::new(cos, sin, 0.0),
            y: V3::new(-sin, cos, 0.0),
            z: V3::Z,
        }
    }

    /// Turned 30 degrees in plan: no edge lies on a lattice line and no three lattice points are collinear.
    pub const fn turned30(x: f64, y: f64, z: f64) -> Pose {
        Pose::turned(C30, 0.5, x, y, z)
    }

    pub fn angled(angle: f64, x: f64, y: f64, z: f64) -> Pose {
        Pose::turned(angle.cos(), angle.sin(), x, y, z)
    }

    pub fn point(&self, x: f64, y: f64, z: f64) -> V3 {
        self.origin + self.vector(V3::new(x, y, z))
    }

    pub fn vector(&self, v: V3) -> V3 {
        self.x * v.x + self.y * v.y + self.z * v.z
    }

    pub fn plan(&self, x: f64, y: f64) -> V2 {
        self.point(x, y, 0.0).xy()
    }

    /// The plane through a local point with a local unit normal.
    pub fn plane(&self, p: V3, n: V3) -> Plane {
        Plane::through(self.point(p.x, p.y, p.z), self.vector(n))
    }

    /// The pose whose x runs along this one's x, y up, and z across to the right of travel: for profiles in elevation.
    pub fn elevation(&self) -> Pose {
        Pose {
            origin: self.origin,
            x: self.x,
            y: self.z,
            z: self.x.cross(self.z),
        }
    }
}

/// The convex prism over a counter-clockwise polygon in the pose's x-y plane. Its faces are the sides in order, then the
/// bottom, then the top.
pub fn prism_cell(pose: Pose, plan: &[(f64, f64)], z0: f64, z1: f64) -> CellRow {
    let n = plan.len();
    let mut verts = Vec::new();
    for z in [z0, z1] {
        verts.extend(plan.iter().map(|(x, y)| P3i::snap(pose.point(*x, *y, z))));
    }
    let (mut planes, mut faces) = (Vec::new(), Vec::new());
    for (i, (x, y)) in plan.iter().enumerate() {
        let (u, v) = plan[(i + 1) % n];
        let out = V2::new(v - y, x - u).normalized().unwrap();
        planes.push(pose.plane(V3::new(*x, *y, z0), out.with_z(0.0)));
        let (a, b) = (i as u16, ((i + 1) % n) as u16);
        faces.push((i as u16, vec![a, b, b + n as u16, a + n as u16]));
    }
    planes.push(pose.plane(V3::new(0., 0., z0), -V3::Z));
    planes.push(pose.plane(V3::new(0., 0., z1), V3::Z));
    faces.push((n as u16, (0..n as u16).rev().collect()));
    faces.push((n as u16 + 1, (n as u16..2 * n as u16).collect()));
    CellRow {
        planes,
        verts,
        faces,
        inst: InstId(1),
        part: 0,
        role: "body".into(),
        index: 0,
        material: 0,
        parent: 0,
    }
}

/// A box. Its faces are -x, +x, -y, +y, -z, +z.
pub fn box_cell(pose: Pose, x: [f64; 2], y: [f64; 2], z: [f64; 2]) -> CellRow {
    let mut verts = Vec::new();
    for c in z {
        for b in y {
            for a in x {
                verts.push(P3i::snap(pose.point(a, b, c)));
            }
        }
    }
    let (lo, hi) = (V3::new(x[0], y[0], z[0]), V3::new(x[1], y[1], z[1]));
    let planes = [
        (lo, -V3::X),
        (hi, V3::X),
        (lo, -V3::Y),
        (hi, V3::Y),
        (lo, -V3::Z),
        (hi, V3::Z),
    ]
    .map(|(p, n)| pose.plane(p, n))
    .to_vec();
    let rings: [[u16; 4]; 6] = [
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 2, 3, 1],
        [4, 5, 7, 6],
    ];
    CellRow {
        planes,
        verts,
        faces: rings
            .iter()
            .enumerate()
            .map(|(i, r)| (i as u16, r.to_vec()))
            .collect(),
        inst: InstId(1),
        part: 0,
        role: "body".into(),
        index: 0,
        material: 0,
        parent: 0,
    }
}

/// A body from its cells. The skin is every face that no other cell has in reverse, so cells must meet face to face.
pub fn body_of(shell: Vec<CellRow>, cells: Vec<CellRow>, dropped: Vec<CellRow>) -> BodyRow {
    let ring = |c: &CellRow, f: &(u16, Vec<u16>)| -> Vec<P3i> {
        f.1.iter().map(|i| c.verts[usize::from(*i)]).collect()
    };
    let mut owners: BTreeMap<BTreeSet<P3i>, u32> = BTreeMap::new();
    for c in &cells {
        for f in &c.faces {
            *owners.entry(ring(c, f).into_iter().collect()).or_default() += 1;
        }
    }
    let mut skin_verts: Vec<P3i> = Vec::new();
    let mut skin = Vec::new();
    for (i, c) in cells.iter().enumerate() {
        for (k, f) in c.faces.iter().enumerate() {
            let points = ring(c, f);
            if owners[&points.iter().copied().collect::<BTreeSet<_>>()] > 1 {
                continue;
            }
            let ring = points
                .iter()
                .map(|p| {
                    let at = skin_verts.iter().position(|q| q == p);
                    at.unwrap_or_else(|| {
                        skin_verts.push(*p);
                        skin_verts.len() - 1
                    }) as u32
                })
                .collect();
            skin.push(SkinRow {
                ring,
                normal: c.planes[usize::from(f.0)].n,
                source: (i as u32, k as u16),
            });
        }
    }
    BodyRow {
        id: InstId(1),
        members: vec![InstId(1)],
        shell,
        cells,
        dropped,
        skin_verts,
        skin,
    }
}

/// What becomes of one box of a grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fate {
    Keep,
    /// taken by the claim with this number
    Removed(usize),
    Dropped,
    /// never there: every box is then a shell cell of its own
    Absent,
}

/// A box cut into boxes along the given lines, numbered with the last axis fastest. Returns the body and, per claim, the
/// cells it removed.
pub fn grid_body(
    pose: Pose,
    xs: &[f64],
    ys: &[f64],
    zs: &[f64],
    fate: impl Fn(usize, usize, usize) -> Fate,
) -> (BodyRow, Vec<Vec<CellRow>>) {
    let (mut shell, mut cells, mut dropped) = (Vec::new(), Vec::new(), Vec::new());
    let mut removed: Vec<Vec<CellRow>> = Vec::new();
    let boxes = || {
        let (x, y, z) = (0..xs.len() - 1, 0..ys.len() - 1, 0..zs.len() - 1);
        x.flat_map(move |i| {
            let z = z.clone();
            y.clone()
                .flat_map(move |j| z.clone().map(move |k| (i, j, k)))
        })
    };
    let split = boxes().any(|(i, j, k)| fate(i, j, k) == Fate::Absent);
    if !split {
        let ends = |v: &[f64]| [v[0], v[v.len() - 1]];
        shell.push(box_cell(pose, ends(xs), ends(ys), ends(zs)));
    }
    for (i, j, k) in boxes() {
        let mut cell = box_cell(
            pose,
            [xs[i], xs[i + 1]],
            [ys[j], ys[j + 1]],
            [zs[k], zs[k + 1]],
        );
        let what = fate(i, j, k);
        if split && what != Fate::Absent {
            cell.parent = shell.len() as u32;
            shell.push(cell.clone());
        }
        match what {
            Fate::Keep => cells.push(cell),
            Fate::Dropped => dropped.push(cell),
            Fate::Absent => {}
            Fate::Removed(n) => {
                if removed.len() <= n {
                    removed.resize(n + 1, Vec::new());
                }
                removed[n].push(cell);
            }
        }
    }
    (body_of(shell, cells, dropped), removed)
}

fn retag(cells: &mut [CellRow], inst: InstId) {
    cells.iter_mut().for_each(|c| c.inst = inst);
}

/// A bundle under construction.
pub struct Kit {
    pub b: ProofBundle,
}

impl Kit {
    pub fn new() -> Kit {
        Kit {
            b: ProofBundle {
                format: 1,
                catalog: 1,
                rules: "irc".into(),
                ground: 0.0,
                kinds: vec![],
                materials: vec!["stone".into()],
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
            },
        }
    }

    /// An instance; its kind is named like its class.
    pub fn block(&mut self, path: &str, class: &str) -> InstId {
        let kind = match self.b.kinds.iter().position(|k| &*k.name == class) {
            Some(i) => i,
            None => {
                self.b.kinds.push(KindRow {
                    name: class.into(),
                    class: class.into(),
                    physical: !matches!(class, "symbol" | "annotation" | "space" | "opening"),
                    may_be_empty: class == "railing",
                    roles: vec![],
                    expects: vec![],
                });
                self.b.kinds.len() - 1
            }
        };
        let inst = InstId(self.b.instances.len() as u128 + 1);
        self.b.instances.push(InstRow {
            inst,
            kind: kind as u32,
            parent: None,
            path: path.into(),
            at: None,
            state: InstState::Evaluated,
            bodies: vec![],
            storeys: vec![],
            facts: InstFacts {
                rules: "irc".into(),
                facts: vec![],
            },
        });
        inst
    }

    /// Adds a body built for one instance; every cell is tagged with it.
    pub fn body(&mut self, id: InstId, mut body: BodyRow) -> usize {
        body.id = id;
        body.members = vec![id];
        for list in [&mut body.shell, &mut body.cells, &mut body.dropped] {
            retag(list, id);
        }
        self.b.bodies.push(body);
        self.b.bodies.len() - 1
    }

    /// One convex cell as a whole block.
    pub fn solid(&mut self, path: &str, class: &str, cell: CellRow) -> InstId {
        let id = self.block(path, class);
        self.body(id, body_of(vec![cell.clone()], vec![cell], vec![]));
        id
    }

    pub fn claim(
        &mut self,
        role: VoidRole,
        claimant: InstId,
        target: InstId,
        mut removed: Vec<CellRow>,
        region: Vec<Vec<Plane>>,
    ) -> usize {
        retag(&mut removed, target);
        self.b.claims.push(ClaimRow {
            claimant,
            target,
            role,
            auto: false,
            face: None,
            region,
            removed,
        });
        self.b.claims.len() - 1
    }

    pub fn relate(&mut self, kind: RelationKind, subject: InstId, object: InstId, clear: f64) {
        self.b.relations.push(RelationRow {
            kind,
            subject,
            object,
            clear,
            auto: false,
        });
    }

    /// Fills in the instance rows and writes the evidence.
    pub fn finish(mut self) -> ProofBundle {
        for r in &mut self.b.instances {
            r.bodies = (0..self.b.bodies.len() as u32)
                .filter(|i| {
                    let b = &self.b.bodies[*i as usize];
                    b.shell.iter().chain(&b.cells).any(|c| c.inst == r.inst)
                })
                .collect();
        }
        prove(&mut self.b);
        self.b
    }
}

fn near(a: &CellRow, b: &CellRow) -> bool {
    (0..3).all(|k| {
        let end = |c: &CellRow| {
            let v = c.verts.iter().map(|v| v.0[k]);
            (v.clone().min().unwrap(), v.max().unwrap())
        };
        let ((a0, a1), (b0, b1)) = (end(a), end(b));
        a0 - 64 <= b1 + 64 && b0 - 64 <= a1 + 64
    })
}

/// A plane of one of the two cells that separates them, or else a ball in both.
fn settle(a: (CellAddr, &CellRow), b: (CellAddr, &CellRow)) -> Result<Plane, Counterexample> {
    let extent = |n: V3, c: &CellRow| {
        c.verts
            .iter()
            .map(|v| n.dot(v.to_v3()))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
                (lo.min(t), hi.max(t))
            })
    };
    let (_, best) = (a.1.planes.iter().map(|p| p.n))
        .chain(b.1.planes.iter().map(|p| -p.n))
        .map(|n| {
            let (top, low) = (extent(n, a.1).1, extent(n, b.1).0);
            (top - low, Plane { n, d: top })
        })
        .min_by(|p, q| p.0.total_cmp(&q.0))
        .map(|(o, p)| (o, (o, p)))
        .unwrap();
    if best.0 < TOL - 1e-9 {
        return Ok(best.1);
    }
    let centroid =
        |c: &CellRow| c.verts.iter().fold(V3::ZERO, |s, v| s + v.to_v3()) / c.verts.len() as f64;
    let depth = |c: V3| {
        a.1.planes
            .iter()
            .chain(&b.1.planes)
            .map(|p| (p.distance(c), p.n))
            .max_by(|p, q| p.0.total_cmp(&q.0))
            .unwrap()
    };
    let (mut c, mut step) = ((centroid(a.1) + centroid(b.1)) * 0.5, 0.5);
    let mut found = (c, depth(c).0);
    while step > 1e-7 {
        let (d, n) = depth(c);
        if d < found.1 {
            found = (c, d);
        }
        c -= n * step;
        step *= 0.998;
    }
    Err(Counterexample::Ball {
        centre: found.0,
        radius: (-found.1 - 1e-8).max(0.0),
        a: a.0,
        b: b.0,
    })
}

type Named<'a> = Vec<(CellAddr, &'a CellRow)>;

pub fn evidence<'a>(
    pairs: impl Iterator<Item = ((CellAddr, &'a CellRow), (CellAddr, &'a CellRow))>,
) -> (usize, Evidence) {
    let mut rows = Vec::new();
    for (a, b) in pairs.filter(|(a, b)| near(a.1, b.1)) {
        match settle(a, b) {
            Ok(p) => rows.push((a.0, b.0, p)),
            Err(ball) => {
                let enough =
                    matches!(ball, Counterexample::Ball { radius, .. } if radius > T_SEP / 2.0);
                let e = if enough {
                    Evidence::Counterexample(ball)
                } else {
                    Evidence::Nothing
                };
                return (1, e);
            }
        }
    }
    (
        rows.len(),
        Evidence::Certificates(vec![Certificate::Planes(rows)]),
    )
}

fn unordered<'a>(
    list: &'a Named<'a>,
) -> impl Iterator<Item = ((CellAddr, &'a CellRow), (CellAddr, &'a CellRow))> {
    list.iter()
        .enumerate()
        .flat_map(|(i, a)| list.iter().skip(i + 1).map(|b| (*a, *b)))
}

/// Writes the evidence for G1 to G5 and C1, replacing whatever was there.
pub fn prove(b: &mut ProofBundle) {
    use ObligationClass::*;
    let mut out = Vec::new();
    let mut push = |class, subjects: &[InstId], evidence| {
        out.push(Obligation {
            class,
            subjects: subjects.to_vec(),
            evidence,
        });
    };
    let data = || Evidence::Certificates(vec![Certificate::Data]);
    let finals: Vec<Named> = b
        .bodies
        .iter()
        .enumerate()
        .map(|(i, body)| {
            let named = |(k, c)| (CellAddr::Body(i as u32, k as u32), c);
            body.cells.iter().enumerate().map(named).collect()
        })
        .collect();
    for (i, body) in b.bodies.iter().enumerate() {
        for class in [G1, G3, G4] {
            push(class, &[body.id], data());
        }
        push(G2, &[body.id], evidence(unordered(&finals[i])).1);
        let mut all = finals[i].clone();
        for (k, c) in body.dropped.iter().enumerate() {
            all.push((CellAddr::Dropped(i as u32, k as u32), c));
        }
        for (n, claim) in b.claims.iter().enumerate() {
            for (k, c) in claim.removed.iter().enumerate() {
                if body.shell.iter().any(|s| s.inst == c.inst) {
                    all.push((CellAddr::Removed(n as u32, k as u32), c));
                }
            }
        }
        let siblings = unordered(&all).filter(|(x, y)| {
            let both = matches!((x.0, y.0), (CellAddr::Body(..), CellAddr::Body(..)));
            x.1.parent == y.1.parent && !both
        });
        push(G5, &[body.id], evidence(siblings).1);
    }
    for c in &b.claims {
        push(G5, &[c.claimant, c.target], data());
    }
    for (i, x) in b.bodies.iter().enumerate() {
        for (j, y) in b.bodies.iter().enumerate().skip(i + 1) {
            let pairs = finals[i]
                .iter()
                .flat_map(|a| finals[j].iter().map(|b| (*a, *b)));
            let (n, e) = evidence(pairs);
            if n > 0 {
                push(C1, &[x.id, y.id], e);
            }
        }
    }
    b.evidence = out;
}

/// The fixture bundles. Each function takes `true` for the bundle that must be accepted and `false` for its twin.
pub mod fixtures {
    use super::*;
    use orbit_base::num::{Frame, RES};

    pub const STRAIGHT: Pose = Pose::at(0.0, 0.0, 0.0);
    pub const OBLIQUE: Pose = Pose::turned30(1.5, -0.75, 0.0);

    /// Two boxes on either side of x = 1; the second starts at `1 - overlap`.
    pub fn boxes(pose: Pose, overlap: f64) -> ProofBundle {
        let mut k = Kit::new();
        k.solid(
            "left",
            "object",
            box_cell(pose, [0., 1.], [0., 1.], [0., 1.]),
        );
        let at = 1. - overlap;
        k.solid(
            "right",
            "object",
            box_cell(pose, [at, at + 1.], [0.2, 0.9], [0., 1.]),
        );
        k.finish()
    }

    fn slab_region(pose: Pose, x: [f64; 2], y: [f64; 2], z: [f64; 2]) -> Vec<Vec<Plane>> {
        vec![box_cell(pose, x, y, z).planes]
    }

    /// The outer face of a wall that runs along the pose's x with its outside toward -y.
    fn wall_face(pose: Pose, owner: InstId, host: HostForm) -> FaceRow {
        FaceRow {
            owner,
            name: "south".into(),
            frame: Frame {
                origin: pose.origin,
                x: pose.x,
                y: pose.z,
                z: -pose.y,
            },
            length: 4.0,
            host,
        }
    }

    /// A window's frame: a ring of four bars and a pane, `x` wide and `z` high.
    fn window_unit(pose: Pose, x: [f64; 2], z: [f64; 2]) -> BodyRow {
        let w = 0.05;
        let mut body = grid_body(
            pose,
            &[x[0], x[0] + w, x[1] - w, x[1]],
            &[0.05, 0.15],
            &[z[0], z[0] + w, z[1] - w, z[1]],
            |i, _, k| {
                if (i, k) == (1, 1) {
                    Fate::Absent
                } else {
                    Fate::Keep
                }
            },
        )
        .0;
        for list in [&mut body.shell, &mut body.cells] {
            list.iter_mut().for_each(|c| c.role = "frame".into());
        }
        body
    }

    /// A wall with a window: the void runs from x = 1 to `cut`, the claim says 2.2, the frame is `gap` short of it.
    pub fn window_in_wall(pose: Pose, cut: f64, gap: f64) -> ProofBundle {
        let mut k = Kit::new();
        let wall = k.block("shell", "wall");
        let (body, mut removed) = grid_body(
            pose,
            &[0., 1., cut, 4.],
            &[0., 0.2],
            &[0., 0.9, 2.1, 2.7],
            |i, _, k| {
                if (i, k) == (1, 1) {
                    Fate::Removed(0)
                } else {
                    Fate::Keep
                }
            },
        );
        k.body(wall, body);
        let window = k.block("window#1", "window");
        k.body(
            window,
            window_unit(pose, [1. + gap, 2.2 - gap], [0.9 + gap, 2.1 - gap]),
        );
        let region = slab_region(pose, [1., 2.2], [0., 0.2], [0.9, 2.1]);
        let c = k.claim(VoidRole::Opening, window, wall, removed.remove(0), region);
        k.b.claims[c].face = Some(wall_face(pose, wall, HostForm::Slab { thickness: 0.2 }));
        k.finish()
    }

    pub fn wall_window(ok: bool) -> ProofBundle {
        window_in_wall(STRAIGHT, if ok { 2.2 } else { 2.4 }, 0.0)
    }

    /// A floor with a square hole of the given side centred on a 300 mm column, under each role with that bound.
    pub fn pierced(pose: Pose, role: VoidRole, hole: f64, clear: f64) -> ProofBundle {
        let mut k = Kit::new();
        let (lo, hi) = (1.15 - hole / 2., 1.15 + hole / 2.);
        let class = if role == VoidRole::Seat {
            "site"
        } else {
            "floor"
        };
        let slab = k.block("deck", class);
        let (body, mut removed) = grid_body(
            pose,
            &[0., lo, hi, 3.],
            &[0., lo, hi, 3.],
            &[2.45, 2.7],
            |i, j, _| {
                if (i, j) == (1, 1) {
                    Fate::Removed(0)
                } else {
                    Fate::Keep
                }
            },
        );
        k.body(slab, body);
        let post = k.solid(
            "post",
            "object",
            box_cell(pose, [1., 1.3], [1., 1.3], [0., 4.]),
        );
        let region = slab_region(pose, [lo, hi], [lo, hi], [2.45, 2.7]);
        k.claim(role, post, slab, removed.remove(0), region);
        match role {
            VoidRole::CutBy => k.relate(RelationKind::CutBy, slab, post, clear),
            VoidRole::Pocket => k.relate(RelationKind::Bears, post, slab, clear),
            VoidRole::Seat => k.relate(RelationKind::Seated, post, slab, clear),
            _ => k.relate(RelationKind::Through, post, slab, clear),
        }
        k.finish()
    }

    /// Three mullions of a glazing run pass a floor through one slot. In the twin each is a run of its own.
    pub fn gross_passage(pose: Pose, one_run: bool) -> ProofBundle {
        let mut k = Kit::new();
        let slab = k.block("tray", "floor");
        let (body, mut removed) = grid_body(
            pose,
            &[0., 0.5, 2.55, 3.],
            &[0., 1., 1.05, 3.],
            &[2.45, 2.7],
            |i, j, _| {
                if (i, j) == (1, 1) {
                    Fate::Removed(0)
                } else {
                    Fate::Keep
                }
            },
        );
        k.body(slab, body);
        let ribbon = k.block("ribbon", "glazing");
        let mut posts = Vec::new();
        for i in 0..3u16 {
            let x = 0.5 + f64::from(i);
            let mut c = box_cell(pose, [x, x + 0.05], [1., 1.05], [2., 3.5]);
            c.role = "mullion".into();
            c.index = u32::from(i);
            c.part = if one_run { 0 } else { i };
            c.parent = u32::from(i);
            posts.push(c);
        }
        k.body(ribbon, body_of(posts.clone(), posts, vec![]));
        let region = slab_region(pose, [0.5, 2.55], [1., 1.05], [2.45, 2.7]);
        k.claim(VoidRole::Passage, ribbon, slab, removed.remove(0), region);
        k.finish()
    }

    /// A slab set into a ledge: its seat, and the room above it up to x = `edge`.
    pub fn headspace(pose: Pose, edge: f64, storey: f64) -> ProofBundle {
        let mut k = Kit::new();
        let ledge = k.block("ledge", "site");
        let wide = edge > 3.;
        let (body, removed) = grid_body(
            pose,
            &[0., 1., 3., 3.3, 4.],
            &[0., 1., 3., 4.],
            &[-1., -0.25, 0., 2.],
            |i, j, k| match (i, j, k) {
                (1, 1, 1) => Fate::Removed(0),
                (1, 1, 2) => Fate::Removed(1),
                (2, 1, 2) if wide => Fate::Removed(1),
                _ => Fate::Keep,
            },
        );
        k.body(ledge, body);
        let slab = k.solid(
            "slab",
            "floor",
            box_cell(pose, [1., 3.], [1., 3.], [-0.25, 0.]),
        );
        for (i, (cells, z)) in removed.into_iter().zip([[-0.25, 0.], [0., 2.]]).enumerate() {
            let (role, x) = [(VoidRole::Seat, 3.), (VoidRole::Headspace, edge)][i];
            let region = slab_region(pose, [1., x], [1., 3.], z);
            k.claim(role, slab, ledge, cells, region);
        }
        k.relate(RelationKind::Seated, slab, ledge, 0.);
        for (name, z) in [("ground", 0.0), ("loft", storey)] {
            let owner = k.block(name, "annotation");
            k.b.lines.push(LineRow {
                owner,
                what: "level".into(),
                z,
                points: vec![],
                closed: false,
            });
        }
        k.finish()
    }

    /// A door in a glazing run that stands on a sill wall: the void goes on through the sill, there up to x = `cut`.
    pub fn support(pose: Pose, cut: f64) -> ProofBundle {
        let mut k = Kit::new();
        let mid = |i: usize, z: usize| {
            if (i, z) == (1, 0) {
                Fate::Removed(0)
            } else {
                Fate::Keep
            }
        };
        let sill = k.block("sill", "wall");
        let (body, mut below) = grid_body(
            pose,
            &[0., 1., cut, 3.],
            &[0., 0.2],
            &[0., 0.5],
            |i, _, z| mid(i, z),
        );
        k.body(sill, body);
        let ribbon = k.block("ribbon", "glazing");
        let (body, mut bay) = grid_body(
            pose,
            &[0., 1., 2., 3.],
            &[0.05, 0.15],
            &[0.5, 2.1, 2.5],
            |i, _, z| mid(i, z),
        );
        k.body(ribbon, body);
        let door = k.solid(
            "front",
            "door",
            box_cell(pose, [1., 2.], [0.05, 0.15], [0., 2.1]),
        );
        let region = slab_region(pose, [1., 2.], [0.05, 0.15], [0., 2.1]);
        let c = k.claim(VoidRole::Bay, door, ribbon, bay.remove(0), region);
        let host = HostForm::Framed {
            bays: vec![0., 1., 2., 3.],
            depth: 0.1,
            mullion: 0.05,
        };
        k.b.claims[c].face = Some(wall_face(pose, ribbon, host));
        let region = slab_region(pose, [1., cut], [0., 0.2], [0., 0.5]);
        k.claim(VoidRole::Support, door, sill, below.remove(0), region);
        k.finish()
    }

    /// A dormer on a roof: the attic it opens in the host (to x = `attic`), and what the host takes back from the dormer
    /// (up to z = `top`; the host's top surface is at 3.3).
    pub fn dormer(pose: Pose, attic: f64, top: f64) -> ProofBundle {
        let mut k = Kit::new();
        let host = k.block("big", "roof");
        let (body, mut room) = grid_body(
            pose,
            &[0., 2.2, attic, 6.],
            &[0., 1.2, 4.8, 6.],
            &[3., 3.3],
            |i, j, _| {
                if (i, j) == (1, 1) {
                    Fate::Removed(0)
                } else {
                    Fate::Keep
                }
            },
        );
        let host_body = k.body(host, body);
        let dormer = k.block("d1", "roof");
        let (body, mut lost) =
            grid_body(pose, &[1.9, 4.1], &[1., 5.], &[3., top, 4.4], |_, _, z| {
                if z == 0 {
                    Fate::Removed(0)
                } else {
                    Fate::Keep
                }
            });
        let dormer_body = k.body(dormer, body);
        let region = slab_region(pose, [2.2, attic], [1.2, 4.8], [3., 3.3]);
        k.claim(VoidRole::Room, dormer, host, room.remove(0), region);
        let region = slab_region(pose, [1.9, 4.1], [1., 5.], [3., top]);
        k.claim(VoidRole::Yield, host, dormer, lost.remove(0), region);
        let rect = |x: [f64; 2], y: [f64; 2]| {
            [(x[0], y[0]), (x[1], y[0]), (x[1], y[1]), (x[0], y[1])]
                .map(|(x, y)| pose.plan(x, y))
                .to_vec()
        };
        let edge = |a: (f64, f64), b: (f64, f64), under: Plane, over: Plane| RoofEdgeRow {
            member: 0,
            kind: EdgeKind::Eave,
            a: pose.plan(a.0, a.1),
            b: pose.plan(b.0, b.1),
            plate: 3.0,
            planes: Some((under, over)),
            over: vec![],
            abuts: vec![],
        };
        let flat = |z: f64, up: f64| pose.plane(V3::new(0., 0., z), V3::Z * up);
        k.b.roofs.push(RoofRow {
            body: host_body as u32,
            members: vec![host],
            enclosed: false,
            footprints: vec![rect([0., 6.], [0., 6.])],
            extended: vec![vec![rect([0., 6.], [0., 6.])]],
            attic: None,
            edges: vec![edge((0., 0.), (6., 0.), flat(3., -1.), flat(3.3, 1.))],
        });
        // The dormer's two undersides, as cell faces: pointing out of the shell, so down.
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let lean = |x: f64, side: f64, z: f64, up: f64| {
            pose.plane(V3::new(x, 0., z), V3::new(-side * h, 0., h) * up)
        };
        k.b.roofs.push(RoofRow {
            body: dormer_body as u32,
            members: vec![dormer],
            enclosed: false,
            footprints: vec![rect([2., 4.], [1., 5.])],
            extended: vec![vec![rect([2., 4.], [1., 5.])]],
            attic: Some(rect([2.2, 3.8], [1.2, 4.8])),
            edges: vec![
                edge(
                    (2., 5.),
                    (2., 1.),
                    lean(2., 1., 3.3, -1.),
                    lean(2., 1., 3.6, 1.),
                ),
                edge(
                    (4., 1.),
                    (4., 5.),
                    lean(4., -1., 3.3, -1.),
                    lean(4., -1., 3.6, 1.),
                ),
            ],
        });
        k.finish()
    }

    /// A slab with an upturned parapet fused to it: the overlap goes from the parapet, up to z = `cut`.
    pub fn fused(pose: Pose, cut: f64) -> ProofBundle {
        let mut k = Kit::new();
        let slab = k.block("tray", "floor");
        let rim = k.block("rim", "wall");
        let cell = |inst, parent, x, z| CellRow {
            inst,
            parent,
            ..box_cell(pose, x, [0., 2.], z)
        };
        let shell = vec![
            cell(slab, 0, [0., 3.], [0., 0.2]),
            cell(rim, 1, [2.8, 3.], [0., 1.]),
        ];
        let cells = vec![
            cell(slab, 0, [0., 2.8], [0., 0.2]),
            cell(slab, 0, [2.8, 3.], [0., 0.2]),
            cell(rim, 1, [2.8, 3.], [cut, 1.]),
        ];
        let mut body = body_of(shell, cells, vec![]);
        body.id = slab;
        body.members = vec![slab, rim];
        k.b.bodies.push(body);
        let mut lost = cell(rim, 1, [2.8, 3.], [0., cut]);
        lost.parent = 1;
        let region = slab_region(pose, [2.8, 3.], [0., 2.], [0., cut]);
        k.claim(VoidRole::Fuse, slab, rim, vec![lost], region);
        k.relate(RelationKind::Fuse, rim, slab, 0.);
        k.finish()
    }

    /// Two posts and a rail of one definition, in one body; in the twin the rail runs into the second post.
    pub fn definition(pose: Pose, ok: bool) -> ProofBundle {
        let mut k = Kit::new();
        let gate = k.block("gate", "object");
        let end = if ok { 2. } else { 2.05 };
        let parts = [
            ("gate.a", [0., 0.1], [0., 1.]),
            ("gate.rail", [0.1, end], [0.4, 0.5]),
            ("gate.b", [2., 2.1], [0., 1.]),
        ];
        // Each post is cut where the rail meets it, so that the cells meet face to face.
        let (mut shell, mut cells) = (Vec::new(), Vec::new());
        for (i, (name, x, z)) in parts.into_iter().enumerate() {
            let id = k.block(name, "object");
            k.b.instances.last_mut().unwrap().parent = Some(gate);
            let cell = |z| CellRow {
                inst: id,
                parent: i as u32,
                ..box_cell(pose, x, [0., 0.1], z)
            };
            shell.push(cell(z));
            if z == [0., 1.] {
                cells.extend([[0., 0.4], [0.4, 0.5], [0.5, 1.]].map(cell));
            } else {
                cells.push(cell(z));
            }
        }
        let mut body = body_of(shell, cells, vec![]);
        body.id = gate;
        body.members = k.b.instances.iter().map(|r| r.inst).collect();
        k.b.bodies.push(body);
        k.finish()
    }

    /// The straight stair of 7.5: 15 risers of 180 mm, goings of 270 mm, a 1 m width, and the well it cuts in the deck,
    /// `longer` than the formula allows.
    pub fn stair_well(pose: Pose, longer: f64) -> ProofBundle {
        let (r, g, nose, head) = (0.18, 0.27, 0.025, 2.032);
        let run = 14. * g;
        let start = -nose + (2.45 - head - r) * g / r - longer;
        let mut k = Kit::new();
        let deck = k.block("deck", "floor");
        let (body, mut removed) = grid_body(
            pose,
            &[-1., start, run, 5.],
            &[-2., -0.5, 0.5, 2.],
            &[2.45, 2.7],
            |i, j, _| {
                if (i, j) == (1, 1) {
                    Fate::Removed(0)
                } else {
                    Fate::Keep
                }
            },
        );
        k.body(deck, body);
        let stair = k.block("up", "stair");
        let treads: Vec<CellRow> = (1..15u32)
            .map(|i| {
                let (s, z) = (f64::from(i - 1) * g, f64::from(i) * r);
                CellRow {
                    role: "tread".into(),
                    index: i,
                    part: 1,
                    parent: i - 1,
                    ..box_cell(pose, [s - nose, s + g], [-0.44, 0.44], [z - 0.05, z])
                }
            })
            .collect();
        k.body(stair, body_of(treads.clone(), treads, vec![]));
        let zp = |s: f64| r + r / g * (s + nose);
        let zone = |z0: f64, z1: f64, zs: [f64; 2], up: [f64; 2]| {
            let profile = [
                (z0, zs[0]),
                (z1, zs[1]),
                (z1, zs[1] + up[1]),
                (z0, zs[0] + up[0]),
            ];
            let mut c = prism_cell(pose.elevation(), &profile, -0.44, 0.44);
            c.inst = stair;
            c
        };
        let row = |name: &str, kind, cell| ClearanceRow {
            owner: stair,
            name: name.into(),
            kind,
            cells: vec![cell],
            required: head,
        };
        k.b.clearances = vec![
            row(
                "headroom",
                ClearanceKind::Headroom { flight: 0 },
                zone(-nose, run, [zp(-nose), zp(run)], [head, head]),
            ),
            row(
                "arrival",
                ClearanceKind::Approach { top: true },
                zone(run, run + 1., [2.7, 2.7], [head, head]),
            ),
        ];
        k.b.stairs.push(StairRow {
            stair,
            flights: vec![FlightRow {
                dir: pose.x.xy(),
                treads: (1, 14),
                from: None,
                to: None,
                arrival: (pose.plan(run, 0.5), pose.plan(run, -0.5)),
                rails: vec![],
            }],
            axis: None,
        });
        let region = slab_region(pose, [start, run], [-0.5, 0.5], [2.45, 2.7]);
        k.claim(VoidRole::Well, stair, deck, removed.remove(0), region);
        k.finish()
    }

    /// The directions of a 24-gon's corners, from square roots alone.
    pub fn compass24() -> Vec<(f64, f64)> {
        let (c, s) = (
            (6f64.sqrt() + 2f64.sqrt()) / 4.,
            (6f64.sqrt() - 2f64.sqrt()) / 4.,
        );
        let quarter = [
            (1., 0.),
            (c, s),
            (C30, 0.5),
            (0.5f64.sqrt(), 0.5f64.sqrt()),
            (0.5, C30),
            (s, c),
        ];
        (0..24)
            .map(|k| {
                let (x, y) = quarter[k % 6];
                [(x, y), (-y, x), (-x, -y), (y, -x)][k / 6]
            })
            .collect()
    }

    /// A spiral of radius 900 mm with 15 degree facets, in a well circumscribed about the given radius. The floor is a
    /// slab and the plug that the well takes out whole.
    pub fn spiral_well(pose: Pose, radius: f64) -> ProofBundle {
        let mut k = Kit::new();
        let deck = k.block("deck", "floor");
        // The apothem of a 24-gon is cos 7.5 degrees of its circumradius.
        let half = ((1. + (6f64.sqrt() + 2f64.sqrt()) / 4.) / 2.).sqrt();
        let around = |r: f64| -> Vec<(f64, f64)> {
            compass24().iter().map(|(x, y)| (x * r, y * r)).collect()
        };
        let plug = CellRow {
            parent: 1,
            ..prism_cell(pose, &around(radius / half), 2.45, 2.7)
        };
        let rest = box_cell(pose, [2., 4.], [-2., 2.], [2.45, 2.7]);
        k.body(
            deck,
            body_of(vec![rest.clone(), plug.clone()], vec![rest], vec![]),
        );
        let stair = k.block("coil", "stair");
        let ring = around(0.9);
        let inner = around(0.1);
        let treads: Vec<CellRow> = (0..2)
            .map(|i| CellRow {
                role: "tread".into(),
                index: 1,
                parent: i as u32,
                ..prism_cell(
                    pose,
                    &[inner[i], ring[i], ring[i + 1], inner[i + 1]],
                    0.2,
                    0.25,
                )
            })
            .collect();
        k.body(stair, body_of(treads.clone(), treads, vec![]));
        k.b.stairs.push(StairRow {
            stair,
            flights: vec![],
            axis: Some((pose.plan(0., 0.), 0.9, 1)),
        });
        let region = vec![plug.planes.clone()];
        k.claim(VoidRole::Well, stair, deck, vec![plug], region);
        k.finish()
    }

    /// What a fixture file must come to.
    #[derive(Clone, Debug)]
    pub enum Expect {
        Accepted,
        /// not accepted, and this class ends so with these words
        Refuted(ObligationClass, &'static str),
        Undecided(ObligationClass, &'static str),
        /// refused by the reader
        Unreadable(&'static str),
    }

    fn edited(mut b: ProofBundle, change: impl FnOnce(&mut ProofBundle)) -> ProofBundle {
        change(&mut b);
        b
    }

    /// Every fixture file: its name, its bundle and what it must come to.
    pub fn all() -> Vec<(String, ProofBundle, Expect)> {
        use Expect::{Accepted, Refuted, Undecided};
        use ObligationClass::*;
        let mut out = Vec::new();
        let step = |n: i32| f64::from(n) * RES;
        for (pose, turn) in [(STRAIGHT, ""), (OBLIQUE, "-30")] {
            let mut pair = |name: &str, good: ProofBundle, bad: ProofBundle, why: Expect| {
                out.push((format!("{name}{turn}.ok"), good, Accepted));
                out.push((format!("{name}{turn}.bad"), bad, why));
            };
            let hits = Refuted(C1, "interpenetrate");
            pair(
                "boxes-apart",
                boxes(pose, -0.01),
                boxes(pose, 0.01),
                hits.clone(),
            );
            pair("boxes-touching", boxes(pose, 0.), boxes(pose, 0.001), hits);
            // One lattice step of overlap is contact (12.2). 65 steps are past `TOL` and short of a witness.
            pair(
                "boxes-lattice-step",
                boxes(pose, step(1)),
                boxes(pose, step(80)),
                Undecided(C1, "no certificate"),
            );
            pair(
                "wall-window",
                window_in_wall(pose, 2.2, 0.),
                window_in_wall(pose, 2.4, 0.),
                Refuted(G5, "outside the region of its claim"),
            );
            pair(
                "window-fill",
                window_in_wall(pose, 2.2, 0.005),
                window_in_wall(pose, 2.2, 0.02),
                Refuted(G5, "does not fill its void"),
            );
            pair(
                "definition",
                definition(pose, true),
                definition(pose, false),
                Refuted(G2, "`gate.rail`"),
            );
        }
        // One pair for each role of the bounds table, on oblique geometry.
        {
            use VoidRole::*;
            let pose = OBLIQUE;
            let mut pair =
                |name: &str, good: ProofBundle, bad: ProofBundle, words: &'static str| {
                    out.push((format!("{name}-30.ok"), good, Accepted));
                    out.push((format!("{name}-30.bad"), bad, Refuted(G5, words)));
                };
            pair(
                "role-passage",
                pierced(pose, Passage, 0.3, 0.),
                pierced(pose, Passage, 0.35, 0.),
                "role Passage",
            );
            pair(
                "role-passage-clear",
                pierced(pose, Passage, 0.6, 0.15),
                pierced(pose, Passage, 0.6, 0.1),
                "role Passage",
            );
            pair(
                "role-passage-gross",
                gross_passage(pose, true),
                gross_passage(pose, false),
                "role Passage",
            );
            pair(
                "role-pocket",
                pierced(pose, Pocket, 0.3, 0.),
                pierced(pose, Pocket, 0.35, 0.),
                "role Pocket",
            );
            pair(
                "role-cut-by",
                pierced(pose, CutBy, 0.3, 0.),
                pierced(pose, CutBy, 0.35, 0.),
                "role CutBy",
            );
            pair(
                "role-seat",
                pierced(pose, Seat, 0.3, 0.),
                pierced(pose, Seat, 0.35, 0.),
                "role Seat",
            );
            pair(
                "role-headspace",
                headspace(pose, 3., 2.7),
                headspace(pose, 3.3, 2.7),
                "role Headspace",
            );
            pair(
                "role-support",
                support(pose, 2.),
                support(pose, 2.2),
                "role Support",
            );
            pair(
                "role-room",
                dormer(pose, 3.8, 3.3),
                dormer(pose, 4., 3.3),
                "role Room",
            );
            pair(
                "role-yield",
                dormer(pose, 3.8, 3.3),
                dormer(pose, 3.8, 3.4),
                "role Yield",
            );
            pair(
                "role-fuse",
                fused(pose, 0.2),
                fused(pose, 0.25),
                "role Fuse",
            );
            pair(
                "role-well",
                stair_well(pose, 0.),
                stair_well(pose, 0.3),
                "role Well",
            );
            pair(
                "role-well-spiral",
                spiral_well(pose, 0.95),
                spiral_well(pose, 1.),
                "role Well",
            );
        }
        // Tampered twins of accepted bundles above.
        let mut bad = |name: &str, bundle: ProofBundle, why: Expect| {
            out.push((format!("{name}.bad"), bundle, why))
        };
        let touching = || boxes(OBLIQUE, 0.);
        let certificate =
            |b: &mut ProofBundle, change: &dyn Fn(&mut (CellAddr, CellAddr, Plane))| {
                for row in b.evidence.iter_mut().filter(|r| r.class == C1) {
                    if let Evidence::Certificates(list) = &mut row.evidence {
                        for c in list {
                            if let Certificate::Planes(rows) = c {
                                rows.iter_mut().for_each(change);
                            }
                        }
                    }
                }
            };
        bad(
            "tampered-plane-tilted",
            edited(touching(), |b| {
                certificate(b, &|r| {
                    r.2.n = Pose::turned30(0., 0., 0.).vector(V3::new(0.8, 0.6, 0.))
                });
            }),
            Undecided(C1, "certificate rejected"),
        );
        bad(
            "tampered-plane-moved",
            edited(touching(), |b| certificate(b, &|r| r.2.d += 0.01)),
            Undecided(C1, "does not lie between"),
        );
        bad(
            "tampered-plane-scaled",
            edited(touching(), |b| certificate(b, &|r| r.2.n = r.2.n * 0.5)),
            Refuted(E1, "malformed bundle"),
        );
        bad(
            "tampered-cells-swapped",
            edited(touching(), |b| {
                certificate(b, &|r| std::mem::swap(&mut r.0, &mut r.1))
            }),
            Undecided(C1, "certificate rejected"),
        );
        bad(
            "missing-obligation",
            edited(touching(), |b| b.evidence.retain(|r| r.class != G2)),
            Refuted(E1, "missing obligation: G2 of `left`"),
        );
        bad(
            "missing-collision-row",
            edited(touching(), |b| b.evidence.retain(|r| r.class != C1)),
            Refuted(E1, "missing obligation: C1 of `left` and `right`"),
        );
        bad(
            "flipped-face",
            edited(touching(), |b| b.bodies[0].cells[0].faces[1].1.reverse()),
            Refuted(G1, "wound clockwise"),
        );
        let ell = [(0., 0.), (2., 0.), (2., 1.), (1., 1.), (1., 2.), (0., 2.)];
        let mut k = Kit::new();
        k.solid("ell", "object", prism_cell(OBLIQUE, &ell, 0., 1.));
        bad("non-convex-cell", k.finish(), Refuted(G1, "above plane"));
        bad(
            "vertex-off-its-planes",
            edited(touching(), |b| b.bodies[0].cells[0].verts[7].0[2] += 20),
            Refuted(G1, "above plane"),
        );
        bad(
            "vertex-outside-the-world",
            edited(touching(), |b| {
                b.bodies[0].cells[0].verts[7].0[2] = (1 << 33) + 1
            }),
            Refuted(E1, "outside the world"),
        );
        // The vertex is given half a step in the file itself: see `write`.
        bad(
            "off-lattice-vertex",
            touching(),
            Expect::Unreadable("invalid type: floating point"),
        );
        out
    }

    pub fn accepted() -> Vec<(String, ProofBundle)> {
        all()
            .into_iter()
            .filter(|(_, _, e)| matches!(e, Expect::Accepted))
            .map(|(n, b, _)| (n, b))
            .collect()
    }
}
