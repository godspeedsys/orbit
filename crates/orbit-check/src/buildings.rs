//! Test support: small whole buildings, each of which owes every class of obligation its blocks bring with them, and the
//! prover that certifies them. `testkit` has the pieces they are made of.

use std::collections::BTreeSet;

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{Frame, P3i, Plane, V3};

use crate::contacts::touch;
use crate::index::Index;
use crate::testkit::fixtures::Expect;
use crate::testkit::{body_of, box_cell, evidence, grid_body, prism_cell, prove, Fate, Kit, Pose};

/// Writes the evidence of every class: that of `prove`, the contact table, and the rows that rest on it.
pub fn certify(b: &mut ProofBundle) {
    use ObligationClass::*;
    prove(b);
    b.contacts.clear();
    let mut rows = Vec::new();
    {
        let ix = Index::new(b);
        let mut all: Vec<(usize, CellAddr)> = Vec::new();
        for (i, body) in b.bodies.iter().enumerate() {
            all.extend((0..body.cells.len()).map(|k| (i, CellAddr::Body(i as u32, k as u32))));
        }
        for (n, (i, x)) in all.iter().enumerate() {
            for (_, y) in all.iter().skip(n + 1).filter(|(j, _)| j != i) {
                let (p, q) = (ix.cell(*x).unwrap(), ix.cell(*y).unwrap());
                if p.bounds.gap(&q.bounds) > 64 {
                    continue;
                }
                if let Some(t) = touch(&ix, *x, *y).filter(|t| t.is_surface()) {
                    let around = t.corners.windows(2).fold(V3::ZERO, |s, w| {
                        s + (w[0] - t.corners[0]).cross(w[1] - t.corners[0])
                    });
                    let n = around.normalized().unwrap();
                    rows.push(ContactRow {
                        a: *x,
                        b: *y,
                        plane: Plane::through(t.corners[0], n),
                        polygon: t.corners.iter().map(|p| P3i::snap(*p)).collect(),
                    });
                }
            }
        }
    }
    b.contacts = rows;
    let mut out: Vec<Obligation> = Vec::new();
    {
        let ix = Index::new(b);
        let mut push = |class, subjects: &[InstId], evidence| {
            out.push(Obligation {
                class,
                subjects: subjects.to_vec(),
                evidence,
            })
        };
        let data = || Evidence::Certificates(vec![Certificate::Data]);
        let between = |x: InstId, y: InstId| {
            let of = |c: CellAddr, i: InstId| ix.is_within(ix.row(c).unwrap().inst, i);
            let list = b
                .contacts
                .iter()
                .enumerate()
                .filter(|(_, c)| (of(c.a, x) && of(c.b, y)) || (of(c.a, y) && of(c.b, x)));
            Evidence::Certificates(vec![Certificate::Contact(
                list.map(|(i, _)| i as u32).collect(),
            )])
        };
        for body in b.bodies.iter().filter(|x| ix.class(x.id) != "site") {
            push(S1, &[body.id], data());
        }
        for r in b.relations.iter().filter(|r| ix.has_cells(r.subject)) {
            push(C2, &[r.subject, r.object], between(r.subject, r.object));
        }
        for c in b.claims.iter().filter(|c| c.face.is_some()) {
            push(H1, &[c.claimant, c.target], data());
        }
        let owners: BTreeSet<InstId> = b.clearances.iter().map(|c| c.owner).collect();
        for owner in owners {
            let mut zones = Vec::new();
            for (i, z) in b
                .clearances
                .iter()
                .enumerate()
                .filter(|(_, z)| z.owner == owner)
            {
                let named = |(k, c)| (CellAddr::Zone(i as u32, k as u32), c);
                zones.extend(z.cells.iter().enumerate().map(named));
            }
            let mut pairs = Vec::new();
            for (i, body) in b.bodies.iter().enumerate() {
                for (k, c) in body.cells.iter().enumerate() {
                    pairs.extend(
                        zones
                            .iter()
                            .map(|z| ((CellAddr::Body(i as u32, k as u32), c), *z)),
                    );
                }
            }
            push(L1, &[owner], evidence(pairs.into_iter()).1);
        }
        for r in b.instances.iter().filter(|r| &*r.facts.rules != "none") {
            let swings = ix.has_fact(r.inst, "motion", "hinged");
            if matches!(ix.class(r.inst), "floor" | "stair") || swings {
                push(R1, &[r.inst], data());
            }
        }
        for r in &b.roofs {
            push(F1, &r.members[..1], data());
            if r.enclosed {
                push(F2, &r.members[..1], data());
            }
            let under: BTreeSet<InstId> =
                r.edges.iter().flat_map(|e| &e.over).map(|o| o.2).collect();
            for u in under {
                push(F3, &[u, r.members[0]], between(u, r.members[0]));
            }
        }
    }
    b.evidence.extend(out);
}

/// A finished building: `Kit::finish` for its instance rows, then all the evidence.
fn done(k: Kit) -> ProofBundle {
    let mut b = k.finish();
    certify(&mut b);
    b
}

/// A body whose shell is its cells.
pub fn loose(mut cells: Vec<CellRow>) -> BodyRow {
    for (i, c) in cells.iter_mut().enumerate() {
        c.parent = i as u32;
    }
    body_of(cells.clone(), cells, vec![])
}

fn tagged(mut c: CellRow, role: &str, index: u32, part: u16) -> CellRow {
    c.role = role.into();
    c.index = index;
    c.part = part;
    c
}

fn facts(k: &mut Kit, inst: InstId, list: &[(&str, &str)]) {
    let row = k.b.instances.iter_mut().find(|r| r.inst == inst).unwrap();
    row.facts.facts = list
        .iter()
        .map(|(a, b)| ((*a).into(), (*b).into()))
        .collect();
}

fn attest(k: &mut Kit, rule: &str, subject: InstId) {
    k.b.attested.push(AttestRow {
        rule: rule.into(),
        subject,
        measured: None,
        holds: true,
        message: String::new(),
    });
}

/// The ground: a site block whose top is at `z`.
fn ground(k: &mut Kit, pose: Pose, z: f64) -> InstId {
    k.solid(
        "ground",
        "site",
        box_cell(pose, [-9., 13.], [-9., 13.], [z - 1., z]),
    )
}

/// The pose whose x is this one's y, y its z and z its x: for profiles across a building that runs along x.
fn across(pose: Pose) -> Pose {
    Pose {
        origin: pose.origin,
        x: pose.y,
        y: pose.z,
        z: pose.x,
    }
}

// --- Support and relations --------------------------------------------------------------------------------------------

/// Blocks one over the other, each `gap` above the last: name, bottom, top.
pub fn stack(pose: Pose, blocks: &[(&str, f64, f64)]) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    for (name, z0, z1) in blocks {
        k.solid(
            name,
            "object",
            box_cell(pose, [0., 1.], [0., 1.], [*z0, *z1]),
        );
    }
    done(k)
}

/// Two steps hung by rods from a slab on a post: the second rod can be left out.
pub fn hung(pose: Pose, both: bool) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    k.solid(
        "post",
        "object",
        box_cell(pose, [0., 0.2], [0., 0.2], [0., 3.]),
    );
    k.solid(
        "lid",
        "object",
        box_cell(pose, [0., 3.], [0., 1.], [3., 3.2]),
    );
    let steps = k.block("plunge", "object");
    let step = |x: f64, i| {
        tagged(
            box_cell(pose, [x, x + 0.3], [0.2, 0.8], [1., 1.05]),
            "tread",
            i,
            1,
        )
    };
    k.body(steps, loose(vec![step(1., 8)]));
    k.body(steps, loose(vec![step(2., 9)]));
    let rods = k.block("rods", "object");
    for x in [1.1, 2.1].into_iter().take(if both { 2 } else { 1 }) {
        k.body(
            rods,
            loose(vec![box_cell(
                pose,
                [x, x + 0.012],
                [0.5, 0.512],
                [1.05, 3.],
            )]),
        );
    }
    done(k)
}

/// A wall of `cuts` pieces on the ground, carrying a slab: what one cell in two pieces changes, and what it does not.
pub fn pieces(pose: Pose, cuts: &[f64]) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    let wall = k.block("shell", "wall");
    k.body(
        wall,
        grid_body(pose, cuts, &[0., 0.2], &[0., 2.], |_, _, _| Fate::Keep).0,
    );
    let slab = k.solid(
        "lid",
        "object",
        box_cell(pose, [0., 1.], [0., 3.], [2., 2.2]),
    );
    k.relate(RelationKind::On, slab, wall, 0.);
    done(k)
}

/// A shelf declared to be against a wall and standing on a foot of its own, `gap` off the wall.
pub fn shelf(pose: Pose, gap: f64) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    let wall = k.solid(
        "big",
        "wall",
        box_cell(pose, [0., 3.], [0., 0.2], [0., 2.5]),
    );
    let shelf = k.solid(
        "stack",
        "object",
        box_cell(pose, [1., 2.], [0.2 + gap, 0.6], [0., 1.]),
    );
    k.relate(RelationKind::Against, shelf, wall, 0.);
    done(k)
}

/// A pipe that passes a slab through a hole `clear` wider than itself on every side, declared 50 mm.
pub fn sleeve(pose: Pose, clear: f64) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    let (lo, hi) = (1. - clear, 1.3 + clear);
    let deck = k.block("deck", "floor");
    attest(&mut k, "floor.guard", deck);
    let lines = [0., lo, hi, 3.];
    let (body, mut removed) = grid_body(pose, &lines, &lines, &[2., 2.2], |i, j, _| {
        if (i, j) == (1, 1) {
            Fate::Removed(0)
        } else {
            Fate::Keep
        }
    });
    k.body(deck, body);
    k.solid(
        "leg",
        "object",
        box_cell(pose, [2.5, 2.7], [2.5, 2.7], [0., 2.]),
    );
    let pipe = k.solid(
        "pipe",
        "object",
        box_cell(pose, [1., 1.3], [1., 1.3], [0., 3.]),
    );
    let region = vec![box_cell(pose, [lo, hi], [lo, hi], [2., 2.2]).planes];
    k.claim(VoidRole::Passage, pipe, deck, removed.remove(0), region);
    k.relate(RelationKind::Through, pipe, deck, 0.05);
    done(k)
}

// --- Hosting ----------------------------------------------------------------------------------------------------------

/// A wall along x from 0 to `end` (its back face ends at `back`), 200 mm thick, with a guest in a void.
#[derive(Clone)]
pub struct Hosted {
    pub class: &'static str,
    /// x from and to, z from and to
    pub void: [f64; 4],
    pub guest: [f64; 4],
    pub end: f64,
    pub back: f64,
    /// a stretch along x of the void where the wall was never built
    pub never: Option<[f64; 2]>,
    /// the hole is cut to half the thickness only
    pub half: bool,
    /// the void ends in the middle of the wall; right with `half`
    pub niche: bool,
    /// a sill on the outer face, wider than the void
    pub horns: bool,
}

impl Default for Hosted {
    fn default() -> Hosted {
        Hosted {
            class: "window",
            void: [1., 2.2, 0.9, 2.1],
            guest: [1., 2.2, 0.9, 2.1],
            end: 4.,
            back: 4.,
            never: None,
            half: false,
            niche: false,
            horns: false,
        }
    }
}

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

/// A ring of four bars with nothing in it.
fn ring(pose: Pose, [x0, x1, z0, z1]: [f64; 4], y: [f64; 2]) -> BodyRow {
    let w = 0.05;
    let (mut body, _) = grid_body(
        pose,
        &[x0, x0 + w, x1 - w, x1],
        &y,
        &[z0, z0 + w, z1 - w, z1],
        |i, _, k| {
            if (i, k) == (1, 1) {
                Fate::Absent
            } else {
                Fate::Keep
            }
        },
    );
    for list in [&mut body.shell, &mut body.cells] {
        list.iter_mut().for_each(|c| c.role = "frame".into());
    }
    body
}

pub fn hosted(pose: Pose, h: Hosted) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    let wall = k.block("shell", "wall");
    let [x0, x1, z0, z1] = h.void;
    let mut xs = vec![0., x0, x1.min(h.end)];
    xs.extend(h.never.into_iter().flatten());
    if x1 < h.end {
        xs.push(h.end);
    }
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    let mut zs = vec![0., z0, z1, 2.7];
    zs.dedup();
    let (mut shell, mut cells, mut removed) = (vec![], vec![], vec![]);
    for (i, x) in xs.windows(2).enumerate() {
        for z in zs.windows(2) {
            // The last piece of the wall ends in its mitre.
            let last = i + 2 == xs.len();
            let back = if last { h.back } else { x[1] };
            let plan = |y0: f64, y1: f64| {
                let end = |y: f64| x[1] + (back - x[1]) * y / 0.2;
                [(x[0], y0), (end(y0), y0), (end(y1), y1), (x[0], y1)]
            };
            let in_void = x[0] >= x0 && x[1] <= x1 && z[0] >= z0 && z[1] <= z1;
            if in_void && h.never.is_some_and(|n| x[0] >= n[0] && x[1] <= n[1]) {
                continue;
            }
            let ys: &[f64] = if h.half { &[0., 0.1, 0.2] } else { &[0., 0.2] };
            for y in ys.windows(2) {
                let mut c = prism_cell(pose, &plan(y[0], y[1]), z[0], z[1]);
                c.parent = shell.len() as u32;
                shell.push(c.clone());
                if in_void && y[0] == 0. {
                    removed.push(c);
                } else {
                    cells.push(c);
                }
            }
        }
    }
    k.body(wall, body_of(shell, cells, vec![]));
    let guest = k.block("front", h.class);
    if h.class == "door" {
        facts(&mut k, guest, &[("motion", "none")]);
    }
    k.body(
        guest,
        ring(
            pose,
            h.guest,
            if h.niche { [0.02, 0.1] } else { [0.05, 0.15] },
        ),
    );
    if h.horns {
        let sill = box_cell(pose, [x0 - 0.05, x1 + 0.05], [-0.03, 0.], [z0 - 0.04, z0]);
        k.body(guest, loose(vec![tagged(sill, "sill", 0, 0)]));
    }
    let (role, deep) = if h.niche {
        (VoidRole::Niche, 0.1)
    } else {
        (VoidRole::Opening, 0.2)
    };
    let region = vec![box_cell(pose, [x0, x1], [0., deep], [z0, z1]).planes];
    let c = k.claim(role, guest, wall, removed, region);
    k.b.claims[c].face = Some(wall_face(pose, wall, HostForm::Slab { thickness: 0.2 }));
    k.relate(RelationKind::In, guest, wall, 0.);
    done(k)
}

/// What is wrong with a glazing run with a door in its middle bay.
#[derive(Clone, Copy, PartialEq)]
pub enum Bay {
    Right,
    /// the mullion on one side of the door is gone from the door's height
    NoMullion,
    /// the pane is still in the door's bay
    Pane,
    /// the void takes the rail above as well, and leaves glass there
    NoRail,
    /// the void stops 100 mm short of the mullion
    Short,
}

pub fn framed(pose: Pose, bay: Bay) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    let run = k.block("ribbon", "glazing");
    let mut xs = vec![-0.025, 0.025, 0.975, 1.025, 1.975, 2.025, 2.975, 3.025];
    let right = if bay == Bay::Short { 1.875 } else { 1.975 };
    if bay == Bay::Short {
        xs.insert(4, right);
    }
    let zs = [0., 0.05, 2.05, 2.1, 2.35, 2.4];
    let (mut shell, mut cells, mut removed) = (vec![], vec![], vec![]);
    for (i, x) in xs.windows(2).enumerate() {
        for (j, z) in zs.windows(2).enumerate() {
            let post = [-0.025, 0.975, 1.975, 2.975].contains(&x[0]);
            let role = if post {
                "mullion"
            } else if j % 2 == 0 && !(bay == Bay::NoRail && x[0] == 1.025 && j == 2) {
                "rail"
            } else {
                "pane"
            };
            if bay == Bay::NoMullion && x[0] == 1.975 && j < 2 {
                continue;
            }
            let mut c = tagged(
                box_cell(pose, [x[0], x[1]], [0., 0.1], [z[0], z[1]]),
                role,
                (i * 5 + j) as u32,
                0,
            );
            c.parent = shell.len() as u32;
            shell.push(c.clone());
            let taken = x[0] == 1.025 && j < 2;
            if taken && !(bay == Bay::Pane && j == 1) {
                removed.push(c);
            } else {
                cells.push(c);
            }
        }
    }
    k.body(run, body_of(shell, cells, vec![]));
    let door = k.block("front", "door");
    facts(&mut k, door, &[("motion", "none")]);
    k.body(door, ring(pose, [1.025, right, 0., 2.05], [0., 0.1]));
    let region = vec![box_cell(pose, [1.025, right], [0., 0.1], [0., 2.05]).planes];
    let c = k.claim(VoidRole::Bay, door, run, removed, region);
    let host = HostForm::Framed {
        bays: vec![0., 1., 2., 3.],
        depth: 0.1,
        mullion: 0.05,
    };
    k.b.claims[c].face = Some(wall_face(pose, run, host));
    k.relate(RelationKind::In, door, run, 0.);
    done(k)
}

// --- Doors ------------------------------------------------------------------------------------------------------------

/// A hinged door in a wall under `ibc`, its leaf flush with the inner face and opening inward.
#[derive(Clone)]
pub struct Hinged {
    /// of the rough opening
    pub width: f64,
    /// degrees covered by the wedges, and degrees stated
    pub covers: f64,
    pub states: f64,
    /// a block standing this far in front of the inner face of the wall
    pub block: Option<f64>,
    /// two leaves that meet in the middle, hinged on either jamb
    pub double: bool,
}

impl Default for Hinged {
    fn default() -> Hinged {
        Hinged {
            width: 1.,
            covers: 90.,
            states: 90.,
            block: None,
            double: false,
        }
    }
}

pub fn hinged(pose: Pose, h: Hinged) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    let wall = k.block("shell", "wall");
    let end = 1. + h.width;
    let (body, mut removed) = grid_body(
        pose,
        &[0., 1., end, 4.],
        &[0., 0.2],
        &[0., 2.1, 2.7],
        |i, _, j| {
            if (i, j) == (1, 0) {
                Fate::Removed(0)
            } else {
                Fate::Keep
            }
        },
    );
    k.body(wall, body);
    let door = k.block("front", "door");
    k.b.instances.last_mut().unwrap().facts.rules = "ibc".into();
    facts(&mut k, door, &[("motion", "hinged")]);
    let (mut frame, _) = grid_body(
        pose,
        &[1., 1.05, end - 0.05, end],
        &[0., 0.2],
        &[0., 2.05, 2.1],
        |i, _, j| {
            if (i, j) == (1, 0) {
                Fate::Absent
            } else {
                Fate::Keep
            }
        },
    );
    for list in [&mut frame.shell, &mut frame.cells] {
        list.iter_mut().for_each(|c| c.role = "frame".into());
    }
    k.body(door, frame);
    // Each leaf by its hinge, the way it runs from there, and its width.
    let inner = h.width - 0.1;
    let hung: Vec<(f64, f64, f64)> = if h.double {
        vec![(1.05, 1., inner / 2.), (end - 0.05, -1., inner / 2.)]
    } else {
        vec![(1.05, 1., inner)]
    };
    for (i, (x, along, wide)) in hung.iter().enumerate() {
        let far = x + along * wide;
        let leaf = box_cell(pose, [x.min(far), x.max(far)], [0.16, 0.2], [0.005, 2.045]);
        k.body(door, loose(vec![tagged(leaf, "leaf", i as u32, 0)]));
    }
    let region = vec![box_cell(pose, [1., end], [0., 0.2], [0., 2.1]).planes];
    let c = k.claim(VoidRole::Opening, door, wall, removed.remove(0), region);
    k.b.claims[c].face = Some(wall_face(pose, wall, HostForm::Slab { thickness: 0.2 }));
    k.relate(RelationKind::In, door, wall, 0.);
    // Three wedges, or more of at most 30 degrees, whose flat outer faces are as far from the hinge as the leaf's far
    // corner.
    let count = ((h.covers / 30.).ceil() as u32).max(3);
    let step = (h.covers / f64::from(count)).to_radians();
    for (x, along, wide) in &hung {
        let radius = wide.hypot(0.04) / (step / 2.).cos() + 1e-5;
        let at = |i: u32| {
            let turn = f64::from(i) * step;
            (x + along * radius * turn.cos(), 0.2 + radius * turn.sin())
        };
        let wedges = (0..count)
            .map(|i| {
                let (a, b) = if *along > 0. { (i, i + 1) } else { (i + 1, i) };
                let mut c = prism_cell(pose, &[(*x, 0.2), at(a), at(b)], 0.005, 2.045);
                c.inst = door;
                c
            })
            .collect();
        k.b.clearances.push(ClearanceRow {
            owner: door,
            name: "swing".into(),
            kind: ClearanceKind::Swing {
                hinge: pose.plan(*x, 0.2),
                angle: h.states.to_radians(),
            },
            cells: wedges,
            required: 0.,
        });
    }
    if let Some(y) = h.block {
        k.solid(
            "chest",
            "object",
            box_cell(pose, [1.2, 1.8], [0.2 + y, 0.6 + y], [0., 1.]),
        );
    }
    done(k)
}

// --- Roofs ------------------------------------------------------------------------------------------------------------

/// What becomes of the middle of the south slope.
#[derive(Clone, Copy, PartialEq)]
pub enum Middle {
    Whole,
    /// a skylight that starts this far up the slope from the wall line
    Skylight(f64),
    /// not built
    Unbuilt,
    /// cut, and no claim says so
    Unclaimed,
}

/// A gable roof of 9:12 on four walls, 5 m by 4 m, plate 2.4 m, 250 mm thick, 450 mm overhang.
#[derive(Clone)]
pub struct House {
    pub middle: Middle,
    /// how much of the west wall's 200 mm reaches the roof, on its south and on its north half; the rest is 100 mm low
    pub west: [f64; 2],
    /// the west wall is not in the list of what stands under its edge
    pub unlisted: bool,
    /// a mass in the attic whose top is this far below the underside of the south slope at y = 1
    pub mass: Option<f64>,
}

impl Default for House {
    fn default() -> House {
        House {
            middle: Middle::Whole,
            west: [0.2, 0.2],
            unlisted: false,
            mass: None,
        }
    }
}

/// Along the slope: its x is the eave's, its y runs up the slope from the wall line, its z out of the roof.
pub fn slope(pose: Pose) -> Pose {
    Pose {
        origin: pose.point(0., 0., 2.7125),
        x: pose.x,
        y: pose.vector(V3::new(0., 0.8, 0.6)),
        z: pose.vector(V3::new(0., -0.6, 0.8)),
    }
}

fn relate_auto(k: &mut Kit, kind: RelationKind, subject: InstId, object: InstId) {
    k.relate(kind, subject, object, 0.);
    k.b.relations.last_mut().unwrap().auto = true;
}

pub fn house(pose: Pose, h: House) -> ProofBundle {
    let mut k = Kit::new();
    let cross = across(pose);
    ground(&mut k, pose, 0.);
    let eave = |k: &mut Kit, name: &str, profile: [(f64, f64); 4]| {
        k.solid(name, "wall", prism_cell(cross, &profile, 0., 5.))
    };
    let south = eave(
        &mut k,
        "south",
        [(0., 0.), (0.2, 0.), (0.2, 2.55), (0., 2.4)],
    );
    let north = eave(
        &mut k,
        "north",
        [(3.8, 0.), (4., 0.), (4., 2.4), (3.8, 2.55)],
    );
    let gable = |k: &mut Kit, name: &str, reach: [f64; 2], x: &dyn Fn(f64) -> f64| {
        let id = k.block(name, "wall");
        let mut lines = vec![0., reach[0], reach[1], 0.2];
        lines.sort_by(f64::total_cmp);
        lines.dedup();
        let mut cells = Vec::new();
        for w in lines.windows(2) {
            let (a, b) = (x(w[0]).min(x(w[1])), x(w[0]).max(x(w[1])));
            for (half, r) in reach.iter().enumerate() {
                let (low, band) = if half == 0 {
                    (
                        [(0.2, 0.), (2., 0.), (2., 3.8), (0.2, 2.45)],
                        [(0.2, 2.45), (2., 3.8), (2., 3.9), (0.2, 2.55)],
                    )
                } else {
                    (
                        [(2., 0.), (3.8, 0.), (3.8, 2.45), (2., 3.8)],
                        [(2., 3.8), (3.8, 2.45), (3.8, 2.55), (2., 3.9)],
                    )
                };
                cells.push(prism_cell(cross, &low, a, b));
                if w[1] <= *r {
                    cells.push(prism_cell(cross, &band, a, b));
                }
            }
        }
        k.body(id, loose(cells));
        id
    };
    let west = gable(&mut k, "west", h.west, &|t| t);
    let east = gable(&mut k, "east", [0.2, 0.2], &|t| 5. - t);

    let (v0, v1) = match h.middle {
        Middle::Skylight(v) => (v, v + 0.8),
        _ => (0.9, 1.7),
    };
    let top = |v: f64| (0.8 * v, 2.7125 + 0.6 * v);
    let low = |v: f64| (0.8 * v + 0.15, 2.5125 + 0.6 * v);
    let (eb, et) = ((-0.45, 2.0625), (-0.45, 2.375));
    let (rb, rt) = ((2., 3.9), (2., 4.2125));
    let rows = [
        [eb, low(v0), top(v0), et],
        [low(v0), low(v1), top(v1), top(v0)],
        [low(v1), rb, rt, top(v1)],
        [rb, (4.45, 2.0625), (4.45, 2.375), rt],
    ];
    let xs = [-0.45, 1.5, 2.5, 5.45];
    let roof = k.block("attic", "roof");
    facts(&mut k, roof, &[("enclosed", "true")]);
    let (mut shell, mut cells, mut removed) = (vec![], vec![], vec![]);
    for (i, x) in xs.windows(2).enumerate() {
        for (j, profile) in rows.iter().enumerate() {
            let hole = (i, j) == (1, 1) && h.middle != Middle::Whole;
            if hole && h.middle == Middle::Unbuilt {
                continue;
            }
            let mut c = prism_cell(cross, profile, x[0], x[1]);
            c.parent = shell.len() as u32;
            shell.push(c.clone());
            if hole {
                removed.push(c);
            } else {
                cells.push(c);
            }
        }
    }
    let body = k.body(roof, body_of(shell, cells, vec![]));
    for w in [south, north, west, east] {
        relate_auto(&mut k, RelationKind::Under, w, roof);
    }
    if matches!(h.middle, Middle::Skylight(_)) {
        let light = k.block("light", "skylight");
        let s = slope(pose);
        let w = 0.05;
        let (mut unit, _) = grid_body(
            s,
            &[1.5, 1.5 + w, 2.5 - w, 2.5],
            &[v0, v0 + w, v1 - w, v1],
            &[-0.25, 0.1],
            |i, j, _| {
                if (i, j) == (1, 1) {
                    Fate::Absent
                } else {
                    Fate::Keep
                }
            },
        );
        for list in [&mut unit.shell, &mut unit.cells] {
            list.iter_mut().for_each(|c| c.role = "frame".into());
        }
        k.body(light, unit);
        let region = vec![box_cell(s, [1.5, 2.5], [v0, v1], [-0.25, 0.]).planes];
        let c = k.claim(VoidRole::Opening, light, roof, removed, region);
        k.b.claims[c].face = Some(FaceRow {
            owner: roof,
            name: "south".into(),
            frame: Frame {
                origin: s.origin,
                x: s.x,
                y: s.y,
                z: s.z,
            },
            length: 5.,
            host: HostForm::Sloped {
                thickness: 0.25,
                lean: 0.1875,
            },
        });
        k.relate(RelationKind::In, light, roof, 0.);
    }
    if let Some(gap) = h.mass {
        let flue = k.solid(
            "flue",
            "object",
            box_cell(pose, [3., 3.4], [1., 1.4], [0., 3.15 - gap]),
        );
        k.relate(RelationKind::Under, flue, roof, 0.);
    }
    let plan = |x: f64, y: f64| pose.plan(x, y);
    let planes = |side: f64| {
        let y = if side > 0. { 0. } else { 4. };
        let n = V3::new(0., -0.6 * side, 0.8);
        (
            pose.plane(V3::new(0., y, 2.4), -n),
            pose.plane(V3::new(0., y, 2.7125), n),
        )
    };
    let edge = |kind, a, b, planes, over| RoofEdgeRow {
        member: 0,
        kind,
        a,
        b,
        plate: 2.4,
        planes,
        over,
        abuts: vec![],
    };
    let gable_under = |w: InstId, from: InstId, to: InstId| {
        let mut list = vec![(0., 0.2, from), (0.2, 3.8, w), (3.8, 4., to)];
        if h.unlisted && w == west {
            list.remove(1);
        }
        list
    };
    let corners = vec![plan(0., 0.), plan(5., 0.), plan(5., 4.), plan(0., 4.)];
    let half = |y0, y1| {
        vec![
            plan(-0.45, y0),
            plan(5.45, y0),
            plan(5.45, y1),
            plan(-0.45, y1),
        ]
    };
    k.b.roofs.push(RoofRow {
        body: body as u32,
        members: vec![roof],
        enclosed: true,
        footprints: vec![corners.clone()],
        extended: vec![vec![half(-0.45, 4.45)]],
        attic: None,
        edges: vec![
            edge(
                EdgeKind::Eave,
                corners[0],
                corners[1],
                Some(planes(1.)),
                vec![(0., 5., south)],
            ),
            edge(
                EdgeKind::Gable,
                corners[1],
                corners[2],
                None,
                gable_under(east, south, north),
            ),
            edge(
                EdgeKind::Eave,
                corners[2],
                corners[3],
                Some(planes(-1.)),
                vec![(0., 5., north)],
            ),
            // Listed from its south end, against the turn of the others: the row does not say which way an edge runs.
            edge(
                EdgeKind::Gable,
                corners[0],
                corners[3],
                None,
                gable_under(west, south, north),
            ),
        ],
    });
    done(k)
}

/// A shed roof, 4 m by 3 m, that rises 1:2 from its south wall to its north one, on four walls or with a glazing run under
/// its high edge. What stands there ends `low` under the roof.
pub fn shed(pose: Pose, low: f64, glazed: bool) -> ProofBundle {
    let mut k = Kit::new();
    let cross = across(pose);
    ground(&mut k, pose, 0.);
    let under = |y: f64| 2.4 + 0.5 * y;
    let block = |k: &mut Kit, name: &str, y: [f64; 2], x: [f64; 2]| {
        let profile = [
            (y[0], 0.),
            (y[1], 0.),
            (y[1], under(y[1])),
            (y[0], under(y[0])),
        ];
        k.solid(name, "wall", prism_cell(cross, &profile, x[0], x[1]))
    };
    let south = block(&mut k, "south", [0., 0.2], [0., 4.]);
    let west = block(&mut k, "west", [0.2, 2.8], [0., 0.2]);
    let east = block(&mut k, "east", [0.2, 2.8], [3.8, 4.]);
    let north = k.block("north", if glazed { "glazing" } else { "wall" });
    // A sill rail, a pane and a head rail; a wall is cut in the same places.
    let y = [2.8, 3.];
    let flat = |z0: f64, z1: f64| box_cell(pose, [0., 4.], y, [z0, z1]);
    let head = [
        (y[0], 3.6),
        (y[1], 3.6),
        (y[1], under(y[1]) - low),
        (y[0], under(y[0]) - low),
    ];
    let cells = vec![
        tagged(flat(0., 0.05), "rail", 0, 0),
        tagged(flat(0.05, 3.6), "pane", 0, 0),
        tagged(prism_cell(cross, &head, 0., 4.), "rail", 1, 0),
    ];
    k.body(north, loose(cells));
    let roof = k.block("lid", "roof");
    facts(&mut k, roof, &[("enclosed", "true")]);
    let profile = [
        (-0.3, under(-0.3)),
        (3.3, under(3.3)),
        (3.3, under(3.3) + 0.25),
        (-0.3, under(-0.3) + 0.25),
    ];
    let body = k.body(roof, loose(vec![prism_cell(cross, &profile, -0.3, 4.3)]));
    let c = [(0., 0.), (4., 0.), (4., 3.), (0., 3.)].map(|(x, y)| pose.plan(x, y));
    let edge = |kind, a: usize, over| RoofEdgeRow {
        member: 0,
        kind,
        a: c[a],
        b: c[(a + 1) % 4],
        plate: 2.4,
        planes: None,
        over,
        abuts: vec![],
    };
    let up = vec![(0., 0.2, south), (0.2, 2.8, east), (2.8, 3., north)];
    let down = vec![(0., 0.2, north), (0.2, 2.8, west), (2.8, 3., south)];
    k.b.roofs.push(RoofRow {
        body: body as u32,
        members: vec![roof],
        enclosed: true,
        footprints: vec![c.to_vec()],
        extended: vec![vec![c.to_vec()]],
        attic: None,
        edges: vec![
            edge(EdgeKind::Eave, 0, vec![(0., 4., south)]),
            edge(EdgeKind::Gable, 1, up),
            edge(EdgeKind::High, 2, vec![(0., 4., north)]),
            edge(EdgeKind::Gable, 3, down),
        ],
    });
    done(k)
}

/// A flat roof between a stone core and a wall: it ends against the core along x = 1, and its east half is `step` higher
/// than its west half. The roof is 200 mm thick; the core is `core` high.
pub fn tray(pose: Pose, core: f64, step: f64, enclosed: bool) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    let mass = k.solid(
        "core",
        "object",
        box_cell(pose, [0., 1.], [-1., 4.], [0., core]),
    );
    let post = k.solid(
        "post",
        "object",
        box_cell(pose, [2., 2.2], [1., 1.2], [0., 2.4]),
    );
    let wall = k.solid(
        "east",
        "wall",
        box_cell(pose, [4.8, 5.], [0., 3.], [0., 2.4 + step]),
    );
    let roof = k.block("lid", "roof");
    facts(
        &mut k,
        roof,
        &[("enclosed", if enclosed { "true" } else { "false" })],
    );
    // Cut at every height at which the other half begins or ends, so that the faces between the halves match.
    let layers = |low: f64, other: f64| {
        let mut z = vec![low, low + 0.2];
        z.extend(
            [other, other + 0.2]
                .iter()
                .filter(|c| **c > low && **c < low + 0.2),
        );
        z.sort_by(f64::total_cmp);
        z
    };
    let mut cells = Vec::new();
    for (x, low, other) in [([1., 3.], 2.4, 2.4 + step), ([3., 5.], 2.4 + step, 2.4)] {
        for z in layers(low, other).windows(2) {
            cells.push(box_cell(pose, x, [-0.3, 3.3], [z[0], z[1]]));
        }
    }
    let body = k.body(roof, loose(cells));
    relate_auto(&mut k, RelationKind::Under, wall, roof);
    relate_auto(&mut k, RelationKind::Under, post, roof);
    let c = [(1., 0.), (5., 0.), (5., 3.), (1., 3.)].map(|(x, y)| pose.plan(x, y));
    let edge = |kind, a, b, over, abuts| RoofEdgeRow {
        member: 0,
        kind,
        a,
        b,
        plate: 2.4,
        planes: None,
        over,
        abuts,
    };
    k.b.roofs.push(RoofRow {
        body: body as u32,
        members: vec![roof],
        enclosed,
        footprints: vec![c.to_vec()],
        extended: vec![vec![c.to_vec()]],
        attic: None,
        edges: vec![
            edge(EdgeKind::Open, c[0], c[1], vec![], vec![]),
            edge(EdgeKind::Eave, c[1], c[2], vec![(0., 3., wall)], vec![]),
            edge(EdgeKind::Open, c[2], c[3], vec![], vec![]),
            edge(EdgeKind::Abut, c[3], c[0], vec![], vec![(0., 3., mass)]),
        ],
    });
    done(k)
}

/// Two slopes that fall to a valley at y = 2, and a skylight in the south one whose hole reaches up to `edge` metres from
/// the valley. The bundle is for H1 alone: nothing carries the roof.
pub fn valley(pose: Pose, edge: f64) -> ProofBundle {
    let mut k = Kit::new();
    let cross = across(pose);
    // Down the slope: v = 0 at y = 0, and the valley at v = 2.5 on the underside plane carried up by the thickness.
    let s = Pose {
        origin: pose.point(0., 0., 4.),
        x: pose.x,
        y: pose.vector(V3::new(0., 0.8, -0.6)),
        z: pose.vector(V3::new(0., 0.6, 0.8)),
    };
    let top = |v: f64| (0.8 * v, 4. - 0.6 * v);
    let low = |v: f64| (0.8 * v - 0.15, 4. - 0.6 * v - 0.2);
    // On the top surface the valley is at y = 2, 2.5 m down the slope.
    let (v1, v0) = (2.5 - edge, 1.5 - edge);
    let rows = [
        [(-0.5, 4.0625), low(v0), top(v0), (-0.5, 4.375)],
        [low(v0), low(v1), top(v1), top(v0)],
        [low(v1), (2., 2.1875), (2., 2.5), top(v1)],
        [(2., 2.1875), (4.5, 4.0625), (4.5, 4.375), (2., 2.5)],
    ];
    let roof = k.block("gully", "roof");
    let (mut shell, mut cells, mut removed) = (vec![], vec![], vec![]);
    for (i, x) in [0., 1.5, 2.5, 5.].windows(2).enumerate() {
        for (j, profile) in rows.iter().enumerate() {
            let mut c = prism_cell(cross, profile, x[0], x[1]);
            c.parent = shell.len() as u32;
            shell.push(c.clone());
            if (i, j) == (1, 1) {
                removed.push(c);
            } else {
                cells.push(c);
            }
        }
    }
    k.body(roof, body_of(shell, cells, vec![]));
    let light = k.block("light", "skylight");
    let unit = ring_flat(s, [1.5, 2.5], [v0, v1], [-0.25, 0.1]);
    k.body(light, unit);
    let region = vec![box_cell(s, [1.5, 2.5], [v0, v1], [-0.25, 0.]).planes];
    let c = k.claim(VoidRole::Opening, light, roof, removed, region);
    k.b.claims[c].face = Some(FaceRow {
        owner: roof,
        name: "south".into(),
        frame: Frame {
            origin: s.origin,
            x: s.x,
            y: s.y,
            z: s.z,
        },
        length: 5.,
        host: HostForm::Sloped {
            thickness: 0.25,
            lean: 0.1875,
        },
    });
    done(k)
}

/// A ring of four bars lying in the pose's x-y plane.
fn ring_flat(pose: Pose, x: [f64; 2], y: [f64; 2], z: [f64; 2]) -> BodyRow {
    let w = 0.05;
    let (mut body, _) = grid_body(
        pose,
        &[x[0], x[0] + w, x[1] - w, x[1]],
        &[y[0], y[0] + w, y[1] - w, y[1]],
        &z,
        |i, j, _| {
            if (i, j) == (1, 1) {
                Fate::Absent
            } else {
                Fate::Keep
            }
        },
    );
    for list in [&mut body.shell, &mut body.cells] {
        list.iter_mut().for_each(|c| c.role = "frame".into());
    }
    body
}

// --- Stairs -----------------------------------------------------------------------------------------------------------

/// Model A's stair (7.10 case 1) from the ground to a deck on four posts: 15 risers of 180 mm, goings of 270 mm, 1 m wide,
/// on stringers, with a handrail on each side and a guard beside its well.
#[derive(Clone)]
pub struct Climb {
    /// of the ground under the foot; None for a hole there
    pub ground: Option<f64>,
    /// how much longer than its zones allow the well is; negative for shorter
    pub longer: f64,
    /// the underside of a beam over the arrival
    pub beam: Option<f64>,
    pub handrail: f64,
    pub guard: f64,
    /// overall width
    pub width: f64,
}

impl Default for Climb {
    fn default() -> Climb {
        Climb {
            ground: Some(0.),
            longer: 0.,
            beam: None,
            handrail: 0.9,
            guard: 1.,
            width: 1.,
        }
    }
}

pub const RISER: f64 = 0.18;
pub const GOING: f64 = 0.27;
pub const NOSE: f64 = 0.025;
pub const HEAD: f64 = 2.032;

/// The pitch line: the height of the plane through the nosings.
pub fn pitch(s: f64) -> f64 {
    RISER + RISER / GOING * (s + NOSE)
}

fn zone_row(owner: InstId, name: &str, kind: ClearanceKind, mut cell: CellRow) -> ClearanceRow {
    cell.inst = owner;
    ClearanceRow {
        owner,
        name: name.into(),
        kind,
        cells: vec![cell],
        required: HEAD,
    }
}

pub fn climb(pose: Pose, c: Climb) -> ProofBundle {
    let mut k = Kit::new();
    let half = c.width / 2.;
    match c.ground {
        Some(z) => {
            ground(&mut k, pose, z);
        }
        // The ground is beside the foot and not under it.
        None => {
            k.solid(
                "ground",
                "site",
                box_cell(pose, [0., 13.], [-9., 13.], [-1., 0.]),
            );
        }
    }
    let low = c.ground.unwrap_or(0.);
    let run = 14. * GOING;
    let start = -NOSE + (2.45 - HEAD - RISER) * GOING / RISER - c.longer;
    let deck = k.block("deck", "floor");
    attest(&mut k, "floor.guard", deck);
    let (body, mut removed) = grid_body(
        pose,
        &[-1.5, start, run, 6.],
        &[-2., -half, half, 2.],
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
    for (i, (x, y)) in [(0.1, -1.9), (5.8, -1.9), (5.8, 1.8), (0.1, 1.8)]
        .iter()
        .enumerate()
    {
        k.solid(
            &format!("post{i}"),
            "object",
            box_cell(pose, [*x, x + 0.1], [*y, y + 0.1], [low, 2.45]),
        );
    }
    let stair = k.block("up", "stair");
    facts(&mut k, stair, &[("shape", "straight"), ("railing", "auto")]);
    attest(&mut k, "stair.gap.max", stair);
    let inner = half - 0.04;
    let treads = (1..15u32)
        .map(|i| {
            let (s, z) = (f64::from(i - 1) * GOING, f64::from(i) * RISER);
            tagged(
                box_cell(pose, [s - NOSE, s + GOING], [-inner, inner], [z - 0.05, z]),
                "tread",
                i,
                1,
            )
        })
        .collect();
    k.body(stair, loose(treads));
    let elevation = pose.elevation();
    // `elevation` looks along the travel from its left: its z is the pose's -y.
    let line = |up: f64| [(-NOSE, pitch(-NOSE) + up), (run, pitch(run) + up)];
    let s_low = (low + 0.25 - RISER) * GOING / RISER - NOSE;
    let [t0, t1] = line(0.05);
    let profile = [(-NOSE, low), (s_low, low), (run, t1.1 - 0.3), t1, t0];
    let sides = [(-half, -inner), (inner, half)];
    let stringers = sides
        .iter()
        .enumerate()
        .map(|(i, (a, b))| {
            tagged(
                prism_cell(elevation, &profile, *a, *b),
                "stringer",
                i as u32,
                1,
            )
        })
        .collect();
    k.body(stair, loose(stringers));
    let mut rails = Vec::new();
    for (name, side) in [("up.rail_left", 1.), ("up.rail_right", -1.)] {
        let rail = k.block(name, "railing");
        k.b.instances.last_mut().unwrap().parent = Some(stair);
        // `elevation` measures across the flight the other way round.
        let (a, b) = (half - 0.035, half - 0.005);
        let (a, b) = if side > 0. { (-b, -a) } else { (a, b) };
        let over = |s0: f64, s1: f64, up0: f64, up1: f64| {
            [
                (s0, pitch(s0) + up0),
                (s1, pitch(s1) + up0),
                (s1, pitch(s1) + up1),
                (s0, pitch(s0) + up1),
            ]
        };
        let top = prism_cell(
            elevation,
            &over(0., run, c.handrail - 0.04, c.handrail),
            a,
            b,
        );
        k.body(rail, loose(vec![tagged(top, "rail", 0, 1)]));
        let posts = [0.1, 1.8, 3.6]
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let p = over(*s, s + 0.03, 0.05, c.handrail - 0.04);
                tagged(prism_cell(elevation, &p, a, b), "post", i as u32, 1)
            })
            .collect();
        k.body(rail, loose(posts));
        rails.push(rail);
    }
    let guard = k.block("up.well_guard", "railing");
    k.b.instances.last_mut().unwrap().parent = Some(stair);
    let y = [half + 0.05, half + 0.08];
    let top = box_cell(pose, [0.5, 3.7], y, [2.7 + c.guard - 0.04, 2.7 + c.guard]);
    k.body(guard, loose(vec![tagged(top, "rail", 0, 1)]));
    let posts = [0.5, 3.67]
        .map(|x| box_cell(pose, [x, x + 0.03], y, [2.7, 2.7 + c.guard - 0.04]))
        .map(|c| tagged(c, "post", 0, 1));
    k.body(guard, loose(posts.to_vec()));

    let clear = half - 0.06;
    let lane = [-clear, clear];
    let flight = [
        (-NOSE, pitch(-NOSE)),
        (run, pitch(run)),
        (run, pitch(run) + HEAD),
        (-NOSE, pitch(-NOSE) + HEAD),
    ];
    k.b.clearances = vec![
        zone_row(
            stair,
            "headroom",
            ClearanceKind::Headroom { flight: 0 },
            prism_cell(elevation, &flight, -clear, clear),
        ),
        zone_row(
            stair,
            "foot",
            ClearanceKind::Approach { top: false },
            box_cell(pose, [-NOSE - 1., -NOSE], lane, [low, low + HEAD]),
        ),
        zone_row(
            stair,
            "arrival",
            ClearanceKind::Approach { top: true },
            box_cell(pose, [run, run + 1.], lane, [2.7, 2.7 + HEAD]),
        ),
    ];
    k.b.stairs.push(StairRow {
        stair,
        flights: vec![FlightRow {
            dir: pose.x.xy(),
            treads: (1, 14),
            from: None,
            to: None,
            arrival: (pose.plan(run, half), pose.plan(run, -half)),
            rails,
        }],
        axis: None,
    });
    let region = vec![box_cell(pose, [start, run], [-half, half], [2.45, 2.7]).planes];
    k.claim(VoidRole::Well, stair, deck, removed.remove(0), region);
    if let Some(z) = c.beam {
        k.solid(
            "beam",
            "object",
            box_cell(pose, [4.2, 4.4], [-1.5, 1.5], [z, z + 0.2]),
        );
        for (i, y) in [-1.5, 1.3].iter().enumerate() {
            k.solid(
                &format!("prop{i}"),
                "object",
                box_cell(pose, [4.2, 4.4], [*y, y + 0.2], [2.7, z]),
            );
        }
    }
    done(k)
}

/// A U stair of two flights of `n` risers each about a landing, between the ground and a deck: for its zones and its
/// measures alone, since nothing carries its treads.
pub fn u_stair(pose: Pose, n: u32, landing_depth: f64) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    let (r, g) = (0.18, 0.27);
    let run = f64::from(n - 1) * g;
    let mid = f64::from(n) * r;
    let top = 2. * mid;
    let stair = k.block("up", "stair");
    facts(&mut k, stair, &[("shape", "u"), ("railing", "none")]);
    attest(&mut k, "stair.gap.max", stair);
    // Flight 2 runs back in the lane beside flight 1: its own pose, with its travel along +x.
    let back = Pose {
        origin: pose.point(run, 1.1, mid),
        x: -pose.x,
        y: -pose.y,
        z: pose.z,
    };
    let mut cells = Vec::new();
    for (part, p) in [(1u16, pose), (2, back)] {
        for i in 1..n {
            let (s, z) = (f64::from(i - 1) * g, f64::from(i) * r);
            let index = u32::from(part - 1) * n + i;
            cells.push(tagged(
                box_cell(p, [s - NOSE, s + g], [-0.5, 0.5], [z - 0.05, z]),
                "tread",
                index,
                part,
            ));
        }
    }
    let landing = box_cell(
        pose,
        [run, run + landing_depth],
        [-0.5, 1.6],
        [mid - 0.1, mid],
    );
    // A thin tread that touched the landing would share part of a face with it: they are bodies apart.
    k.body(stair, loose(cells));
    k.body(stair, loose(vec![tagged(landing, "landing", 0, 0)]));
    let deck = k.block("deck", "floor");
    attest(&mut k, "floor.guard", deck);
    k.body(
        deck,
        loose(vec![box_cell(
            pose,
            [-3., 0.],
            [0.6, 1.6],
            [top - 0.2, top],
        )]),
    );
    let zp = |s: f64| r + r / g * (s + NOSE);
    let profile = [
        (-NOSE, zp(-NOSE)),
        (run, zp(run)),
        (run, zp(run) + HEAD),
        (-NOSE, zp(-NOSE) + HEAD),
    ];
    let lane = [-0.44, 0.44];
    let flight = |p: Pose| prism_cell(p.elevation(), &profile, -0.44, 0.44);
    // Less the nosing along the edge flight 2 leaves by, which is in its own lane alone.
    let up = [mid, mid + HEAD];
    let far = run + landing_depth;
    let mut over = zone_row(
        stair,
        "landing",
        ClearanceKind::Landing,
        box_cell(pose, [run, far], [-0.44, 0.6], up),
    );
    let mut lane2 = box_cell(pose, [run + NOSE, far], [0.6, 1.54], up);
    lane2.inst = stair;
    over.cells.push(lane2);
    let foot = box_cell(pose, [-NOSE - 1., -NOSE], lane, [0., HEAD]);
    let arrival = box_cell(back, [run, run + 1.], lane, [mid, mid + HEAD]);
    k.b.clearances = vec![
        zone_row(
            stair,
            "headroom 1",
            ClearanceKind::Headroom { flight: 0 },
            flight(pose),
        ),
        zone_row(
            stair,
            "headroom 2",
            ClearanceKind::Headroom { flight: 1 },
            flight(back),
        ),
        over,
        zone_row(stair, "foot", ClearanceKind::Approach { top: false }, foot),
        zone_row(
            stair,
            "arrival",
            ClearanceKind::Approach { top: true },
            arrival,
        ),
    ];
    let row = |p: Pose, first: u32, from, to| FlightRow {
        dir: p.x.xy(),
        treads: (first, n - 1),
        from,
        to,
        arrival: (p.plan(run, 0.5), p.plan(run, -0.5)),
        rails: vec![],
    };
    k.b.stairs.push(StairRow {
        stair,
        flights: vec![row(pose, 1, None, Some(0)), row(back, n + 1, Some(0), None)],
        axis: None,
    });
    done(k)
}

/// An L stair: `n` risers, a landing `depth` deep and 1 m wide, and `n` more to the left of the first. For L1 and R1.
pub fn l_stair(pose: Pose, n: u32, depth: f64) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    let run = f64::from(n - 1) * GOING;
    let mid = f64::from(n) * RISER;
    let stair = k.block("up", "stair");
    facts(&mut k, stair, &[("shape", "l"), ("railing", "none")]);
    attest(&mut k, "stair.gap.max", stair);
    // Flight 2 leaves by the left edge of the landing, over its middle.
    let left = Pose {
        origin: pose.point(run + depth / 2., 0.5, mid),
        x: pose.y,
        y: -pose.x,
        z: pose.z,
    };
    let half2 = depth / 2.;
    let mut cells = Vec::new();
    for (part, p, w) in [(1u16, pose, 0.5), (2, left, half2)] {
        for i in 1..n {
            let (s, z) = (f64::from(i - 1) * GOING, f64::from(i) * RISER);
            let index = u32::from(part - 1) * n + i;
            let c = box_cell(p, [s - NOSE, s + GOING], [-w, w], [z - 0.05, z]);
            cells.push(tagged(c, "tread", index, part));
        }
    }
    k.body(stair, loose(cells));
    let landing = box_cell(pose, [run, run + depth], [-0.5, 0.5], [mid - 0.1, mid]);
    k.body(stair, loose(vec![tagged(landing, "landing", 0, 0)]));
    let deck = k.block("deck", "floor");
    attest(&mut k, "floor.guard", deck);
    let slab = box_cell(left, [run, run + 3.], [-half2, half2], [mid - 0.2, mid]);
    k.body(deck, loose(vec![slab]));
    let flight = |p: Pose, w: f64| {
        let profile = [
            (-NOSE, pitch(-NOSE)),
            (run, pitch(run)),
            (run, pitch(run) + HEAD),
            (-NOSE, pitch(-NOSE) + HEAD),
        ];
        prism_cell(p.elevation(), &profile, -w, w)
    };
    let (w1, w2) = (0.44, half2 - 0.06);
    // The landing's zone stops a nosing short of its left edge, where flight 2's begins.
    let over = box_cell(
        pose,
        [run, run + depth],
        [-0.44, 0.5 - NOSE],
        [mid, mid + HEAD],
    );
    let foot = box_cell(pose, [-NOSE - 1., -NOSE], [-w1, w1], [0., HEAD]);
    let long = depth.max(1.);
    let arrival = box_cell(left, [run, run + long], [-w2, w2], [mid, mid + HEAD]);
    k.b.clearances = vec![
        zone_row(
            stair,
            "headroom 1",
            ClearanceKind::Headroom { flight: 0 },
            flight(pose, w1),
        ),
        zone_row(
            stair,
            "headroom 2",
            ClearanceKind::Headroom { flight: 1 },
            flight(left, w2),
        ),
        zone_row(stair, "landing", ClearanceKind::Landing, over),
        zone_row(stair, "foot", ClearanceKind::Approach { top: false }, foot),
        zone_row(
            stair,
            "arrival",
            ClearanceKind::Approach { top: true },
            arrival,
        ),
    ];
    let row = |p: Pose, w: f64, first: u32, from, to| FlightRow {
        dir: p.x.xy(),
        treads: (first, n - 1),
        from,
        to,
        arrival: (p.plan(run, w), p.plan(run, -w)),
        rails: vec![],
    };
    k.b.stairs.push(StairRow {
        stair,
        flights: vec![
            row(pose, 0.5, 1, None, Some(0)),
            row(left, half2, n + 1, Some(0), None),
        ],
        axis: None,
    });
    done(k)
}

/// An object that asks for 1 m of room in front of it, and a block `gap` in front of it.
pub fn cooker(pose: Pose, gap: f64) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    let owner = k.solid(
        "cooker",
        "object",
        box_cell(pose, [0., 0.6], [0., 0.6], [0., 0.9]),
    );
    k.solid(
        "chest",
        "object",
        box_cell(pose, [0., 1.], [-gap - 0.5, -gap], [0., 1.]),
    );
    let mut z = zone_row(
        owner,
        "front",
        ClearanceKind::Declared,
        box_cell(pose, [0., 0.6], [-1., 0.], [0., 2.]),
    );
    z.required = 2.;
    k.b.clearances.push(z);
    done(k)
}

/// A spiral of `n` risers of 225 mm about a 100 mm column, treads of `degrees` in facets of at most 15, with its zones: for
/// L1 and R1 alone. With `rail`, a level piece of handrail 900 mm over the nosing of tread 3 lies along its first facet.
pub fn spiral(pose: Pose, n: u32, degrees: f64, rail: bool) -> ProofBundle {
    let mut k = Kit::new();
    ground(&mut k, pose, 0.);
    let r = 0.225;
    let top = f64::from(n) * r;
    let stair = k.block("coil", "stair");
    facts(&mut k, stair, &[("shape", "spiral"), ("railing", "none")]);
    attest(&mut k, "stair.gap.max", stair);
    let q = (degrees / 15.).ceil() as u32;
    let facet = (degrees / f64::from(q)).to_radians();
    let at = |radius: f64, f: f64| (radius * (f * facet).cos(), radius * (f * facet).sin());
    let wedge = |f: u32, r0: f64, r1: f64, z0: f64, z1: f64| {
        let (a, b) = (f64::from(f), f64::from(f + 1));
        prism_cell(pose, &[at(r0, a), at(r1, a), at(r1, b), at(r0, b)], z0, z1)
    };
    let (mut cells, mut zones) = (Vec::new(), Vec::new());
    for i in 1..=n {
        let z = f64::from(i) * r;
        let platform = i == n;
        let (role, wide) = if platform {
            ("platform", 2 * q)
        } else {
            ("tread", q)
        };
        let mut over = Vec::new();
        for j in 0..wide {
            let f = (i - 1) * q + j;
            cells.push(tagged(wedge(f, 0.1, 0.9, z - 0.05, z), role, i, 1));
            let mut c = wedge(f, 0.1, 0.84, z, z + 1.9812);
            c.inst = stair;
            over.push(c);
        }
        zones.push(ClearanceRow {
            owner: stair,
            name: format!("tread {i}").as_str().into(),
            kind: ClearanceKind::Headroom { flight: 0 },
            cells: over,
            required: 1.9812,
        });
    }
    // One body to a step: consecutive steps would share parts of their faces.
    for i in 1..=n {
        let own: Vec<CellRow> = cells.iter().filter(|c| c.index == i).cloned().collect();
        k.body(stair, loose(own));
    }
    let mut rails = vec![];
    if rail {
        let id = k.block("coil.rail", "railing");
        k.b.instances.last_mut().unwrap().parent = Some(stair);
        let top = 3. * r + 0.9;
        let bar = wedge(2 * q, 0.86, 0.89, top - 0.04, top);
        k.body(id, loose(vec![tagged(bar, "rail", 0, 1)]));
        rails.push(id);
    }
    // The foot of a counter-clockwise spiral that starts along +x is walked toward +y.
    let box_zone = |p: Pose, x, y, z: f64| box_cell(p, x, y, [z, z + 1.9812]);
    let foot = box_zone(pose, [0.1, 0.84], [-1., 0.], 0.);
    let out = f64::from((n - 1) * q + q) * facet;
    let radial = Pose {
        origin: pose.origin,
        x: pose.vector(V3::new(out.cos(), out.sin(), 0.)),
        y: pose.vector(V3::new(-out.sin(), out.cos(), 0.)),
        z: pose.z,
    };
    let arrival = box_zone(radial, [0.9, 1.9], [-0.37, 0.37], top);
    zones.push(zone_row(
        stair,
        "foot",
        ClearanceKind::Approach { top: false },
        foot,
    ));
    zones.push(zone_row(
        stair,
        "arrival",
        ClearanceKind::Approach { top: true },
        arrival,
    ));
    k.b.clearances = zones;
    let deck = k.block("deck", "floor");
    attest(&mut k, "floor.guard", deck);
    let slab = box_cell(radial, [0.9, 3.], [-1., 1.], [top - 0.25, top]);
    k.body(deck, loose(vec![slab]));
    let end = pose.plan(at(0.9, f64::from(n * q)).0, at(0.9, f64::from(n * q)).1);
    k.b.stairs.push(StairRow {
        stair,
        flights: vec![FlightRow {
            dir: pose.y.xy(),
            treads: (1, n - 1),
            from: None,
            to: None,
            arrival: (end, end),
            rails,
        }],
        axis: Some((pose.plan(0., 0.), 0.9, 1)),
    });
    done(k)
}

// --- The fixture files ------------------------------------------------------------------------------------------------

/// The two pairs on oblique geometry that 12.7 asks for: a wall with a window, and a 9:12 slope with a skylight.
pub fn is_filed(name: &str) -> bool {
    !name.contains("-30") || name.starts_with("full-slab-30") || name.starts_with("full-sloped-30")
}

/// Every fixture pair of a whole building: the file's name, the bundle, what it must come to under the full check, and
/// the other classes that fail with it because the same fault breaks them. The turned twins, whose names end in `-30`,
/// have files only where [`is_filed`] says so; the tests build the others afresh.
pub fn all() -> Vec<(String, ProofBundle, Expect, Vec<ObligationClass>)> {
    use crate::testkit::fixtures::{OBLIQUE, STRAIGHT};
    use Expect::{Accepted, Refuted};
    use ObligationClass::*;
    let mut out = Vec::new();
    for (pose, turn) in [(STRAIGHT, ""), (OBLIQUE, "-30")] {
        let mut pair = |name: &str,
                        good: ProofBundle,
                        bad: ProofBundle,
                        class,
                        words: &'static str,
                        also: &[ObligationClass]| {
            out.push((format!("full-{name}{turn}.ok"), good, Accepted, vec![]));
            out.push((
                format!("full-{name}{turn}.bad"),
                bad,
                Refuted(class, words),
                also.to_vec(),
            ));
        };
        let chain = [("a", 0., 1.), ("b", 1., 2.), ("c", 2., 3.)];
        pair(
            "support",
            stack(pose, &chain),
            stack(pose, &[("a", 0., 1.), ("b", 1.5, 2.5)]),
            S1,
            "floating: `b`",
            &[],
        );
        pair(
            "support-hung",
            hung(pose, true),
            hung(pose, false),
            S1,
            "floating: `plunge` tread 9",
            &[],
        );
        pair(
            "support-chain",
            stack(pose, &chain[..2]),
            stack(pose, &[("a", 0., 1.), ("b", 1.5, 2.), ("c", 2., 3.)]),
            S1,
            "floating: `c`",
            &[],
        );
        pair(
            "relation",
            shelf(pose, 0.),
            shelf(pose, 0.037),
            C2,
            "`stack` is declared `against` `big` but is 3",
            &[],
        );
        pair(
            "relation-clear",
            sleeve(pose, 0.05),
            sleeve(pose, 0.04),
            C2,
            "mm from `deck`, and 50.000 mm is declared",
            &[],
        );
        let base = Hosted::default;
        pair(
            "slab",
            hosted(pose, base()),
            hosted(
                pose,
                Hosted {
                    class: "door",
                    void: [3.5, 4.3, 0., 2.1],
                    guest: [3.5, 4.3, 0., 2.1],
                    ..base()
                },
            ),
            H1,
            "does not surround the void",
            &[],
        );
        pair(
            "slab-mitre",
            hosted(
                pose,
                Hosted {
                    void: [2.6, 3.6, 0.9, 2.1],
                    guest: [2.6, 3.6, 0.9, 2.1],
                    back: 3.8,
                    ..base()
                },
            ),
            hosted(
                pose,
                Hosted {
                    void: [2.6, 3.78, 0.9, 2.1],
                    guest: [2.6, 3.78, 0.9, 2.1],
                    back: 3.8,
                    ..base()
                },
            ),
            H1,
            "does not surround the void on the back",
            &[],
        );
        pair(
            "slab-bay",
            hosted(
                pose,
                Hosted {
                    never: Some([1.3, 1.9]),
                    ..base()
                },
            ),
            hosted(
                pose,
                Hosted {
                    half: true,
                    ..base()
                },
            ),
            H1,
            "the hole is not whole on the back",
            &[C1],
        );
        pair(
            "slab-horns",
            hosted(
                pose,
                Hosted {
                    horns: true,
                    ..base()
                },
            ),
            hosted(
                pose,
                Hosted {
                    guest: [0.98, 2.2, 0.9, 2.1],
                    ..base()
                },
            ),
            H1,
            "reaches outside its void",
            &[C1],
        );
        pair(
            "framed",
            framed(pose, Bay::Right),
            framed(pose, Bay::NoMullion),
            H1,
            "no mullion stands beside the void",
            &[],
        );
        pair(
            "framed-emptied",
            framed(pose, Bay::Right),
            framed(pose, Bay::Pane),
            H1,
            "still stands in the bay",
            &[C1],
        );
        let light = |v| {
            house(
                pose,
                House {
                    middle: Middle::Skylight(v),
                    ..House::default()
                },
            )
        };
        pair(
            "sloped",
            light(0.9),
            light(1.45),
            H1,
            "does not surround the void on the back",
            &[],
        );
        let door = Hinged::default;
        pair(
            "swing",
            hinged(
                pose,
                Hinged {
                    block: Some(1.),
                    ..door()
                },
            ),
            hinged(
                pose,
                Hinged {
                    block: Some(0.5),
                    ..door()
                },
            ),
            L1,
            "the zone `swing` meets `chest`",
            &[],
        );
        pair(
            "swing-angle",
            hinged(pose, door()),
            hinged(
                pose,
                Hinged {
                    covers: 60.,
                    ..door()
                },
            ),
            L1,
            "covers 60.0 degrees of the 90.0",
            &[],
        );
        // Folded back flat on the wall: the last wedge ends on the plane of the face, beyond the hinge.
        let back = |covers: f64| {
            let states = 180.;
            hinged(
                pose,
                Hinged {
                    covers,
                    states,
                    ..door()
                },
            )
        };
        pair(
            "swing-back",
            back(180.),
            back(150.),
            L1,
            "covers 150.0 degrees of the 180.0",
            &[],
        );
        pair(
            "door-clear",
            hinged(
                pose,
                Hinged {
                    width: 0.96,
                    ..door()
                },
            ),
            hinged(
                pose,
                Hinged {
                    width: 0.94,
                    ..door()
                },
            ),
            R1,
            "door.clear.min: the clear width measures 800.0 mm",
            &[],
        );
        let stair = Climb::default;
        pair(
            "clearance",
            cooker(pose, 1.),
            cooker(pose, 0.98),
            L1,
            "the zone `front` meets `chest`",
            &[],
        );
        pair(
            "stair-headroom",
            climb(
                pose,
                Climb {
                    beam: Some(2.7 + HEAD),
                    ..stair()
                },
            ),
            climb(
                pose,
                Climb {
                    beam: Some(2.7 + HEAD - 0.001),
                    ..stair()
                },
            ),
            L1,
            "available 2.031 m, required 2.032 m",
            &[],
        );
        pair(
            "stair-well",
            climb(pose, stair()),
            climb(
                pose,
                Climb {
                    longer: -0.01,
                    ..stair()
                },
            ),
            L1,
            "meets `deck`",
            &[],
        );
        pair(
            "stair-foot",
            climb(pose, stair()),
            climb(
                pose,
                Climb {
                    ground: Some(-0.02),
                    ..stair()
                },
            ),
            R1,
            "riser 1 measures 200.0 mm",
            &[],
        );
        pair(
            "roof-hole",
            house(pose, House::default()),
            house(
                pose,
                House {
                    middle: Middle::Unbuilt,
                    ..House::default()
                },
            ),
            F1,
            "no part of the roof was built over",
            &[F2],
        );
        pair(
            "roof-gable",
            house(pose, House::default()),
            house(
                pose,
                House {
                    west: [0., 0.2],
                    ..House::default()
                },
            ),
            F2,
            "is open between `west` and the roof",
            &[],
        );
        pair(
            "roof-high",
            shed(pose, 0., true),
            shed(pose, 0.02, true),
            F2,
            "is open between `north` and the roof",
            &[F3],
        );
        pair(
            "roof-bearing",
            house(
                pose,
                House {
                    west: [0.12, 0.12],
                    ..House::default()
                },
            ),
            house(
                pose,
                House {
                    west: [0.08, 0.08],
                    ..House::default()
                },
            ),
            F3,
            "less than half",
            &[],
        );
        pair(
            "roof-abutment",
            tray(pose, 3., 0., true),
            tray(pose, 2.5, 0., true),
            F2,
            "is not covered by what it abuts",
            &[],
        );
        pair(
            "roof-cliff",
            tray(pose, 3., 0.1, true),
            tray(pose, 3., 0.5, true),
            F2,
            "a cliff",
            &[],
        );
    }
    // The skylight across a valley, which 12.7 wants refuted; its twin for H1 is `full-sloped.ok`.
    out.push((
        "full-sloped-valley.bad".into(),
        valley(STRAIGHT, 0.05),
        Refuted(H1, "does not surround the void on the face"),
        vec![E1, S1, F1],
    ));
    out
}
