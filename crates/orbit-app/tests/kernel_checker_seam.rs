//! The seam between the kernel (section 5) and the checker (section 12). The two share no code but `orbit-base`; here the
//! kernel builds bodies, this file writes them down as the rows of a proof bundle, and the checker has to accept them and
//! to refute the same rows with something changed.

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{Frame, P3i, Plane, MIN_FEATURE, RES, V2, V3};
use orbit_check::check;
use orbit_core::kernel::check::k4;
use orbit_core::kernel::{
    separate, settle, skin, Cell, CellTag, ConvexRegion, Separation, Skin, Solid,
};
use orbit_core::value::Path2;
use ObligationClass::{C1, G1, G2, G3, G4, G5};

// ---- the prover, by hand ----

/// What the kernel made of one block.
#[derive(Clone)]
struct Built {
    shell: Vec<Cell>,
    cells: Vec<Cell>,
    dropped: Vec<Cell>,
    /// what a claim took out, by the claim's number
    removed: Vec<Vec<Cell>>,
    skin: Skin,
}

/// Numbers the shell cells, as a kind does when it stamps what it built.
fn stamped(cells: Vec<Cell>, inst: InstId) -> Vec<Cell> {
    let tag = CellTag {
        inst,
        role: "body".into(),
        ..CellTag::untagged()
    };
    (0..).zip(cells).map(|(i, c)| c.stamped(&tag, i)).collect()
}

/// A block of these shell cells less these regions, settled and skinned as section 5.4 has it.
fn build(shell: Vec<Cell>, claims: &[ConvexRegion]) -> Built {
    let mut rest = Solid {
        cells: shell.clone(),
    };
    let mut removed = Vec::new();
    for region in claims {
        let (kept, out) = rest.subtract_region(region);
        rest = kept;
        removed.push(out.cells);
    }
    let settled = settle(rest.cells);
    let skin = skin(&settled.cells).expect("a skin");
    Built {
        shell,
        cells: settled.cells,
        dropped: settled.dropped,
        removed,
        skin,
    }
}

fn row(c: &Cell) -> CellRow {
    CellRow {
        planes: c.planes.clone(),
        verts: c.verts.clone(),
        faces: c.faces.iter().map(|f| (f.plane, f.ring.clone())).collect(),
        inst: c.tag.inst,
        part: c.tag.part,
        role: c.tag.role.clone(),
        index: c.tag.index,
        material: 0,
        parent: c.parent,
    }
}

fn rows(cells: &[Cell]) -> Vec<CellRow> {
    cells.iter().map(row).collect()
}

type Named<'a> = (CellAddr, &'a Cell);

/// The certificate for pairs of cells that owe one: the kernel's plane for each pair whose boxes meet, or its ball.
fn apart<'a>(pairs: impl Iterator<Item = (Named<'a>, Named<'a>)>) -> Option<Evidence> {
    let mut planes = Vec::new();
    for ((x, a), (y, b)) in pairs {
        if !a.aabb().grown(128.0 * RES).overlaps(&b.aabb()) {
            continue;
        }
        match separate(a, b) {
            Separation::Apart(p) => planes.push((x, y, p)),
            Separation::Overlap { centre, radius } => {
                let (a, b) = (x, y);
                return Some(Evidence::Counterexample(Counterexample::Ball {
                    centre,
                    radius,
                    a,
                    b,
                }));
            }
            Separation::Undecided => return Some(Evidence::Nothing),
        }
    }
    (!planes.is_empty()).then(|| Evidence::Certificates(vec![Certificate::Planes(planes)]))
}

fn unordered<'a>(list: &[Named<'a>]) -> Vec<(Named<'a>, Named<'a>)> {
    let tail = |i: usize| list.iter().skip(i + 1);
    (list.iter().enumerate())
        .flat_map(|(i, a)| tail(i).map(|b| (*a, *b)))
        .collect()
}

const FIRST: InstId = InstId(1);
const SECOND: InstId = InstId(2);

/// The bundle of these blocks, the first of them `InstId(1)`. They are site blocks, which need no support, so nothing is
/// owed but what the kernel answers for: G1 to G5 and C1. `through` is the claimant, the region and the clearance of the
/// claims on the first block.
fn bundle(blocks: &[Built], through: Option<(InstId, &[ConvexRegion], f64)>) -> ProofBundle {
    let site = KindRow {
        name: "site".into(),
        class: "site".into(),
        physical: true,
        may_be_empty: false,
        roles: vec![],
        expects: vec![],
    };
    let ids: Vec<InstId> = (1..=blocks.len() as u128).map(InstId).collect();
    let mut b = ProofBundle {
        format: 1,
        catalog: 1,
        rules: "irc".into(),
        ground: 0.0,
        kinds: vec![site],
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
    };
    for (i, (id, block)) in ids.iter().zip(blocks).enumerate() {
        b.instances.push(InstRow {
            inst: *id,
            kind: 0,
            parent: None,
            path: format!("block#{}", i + 1),
            at: None,
            state: InstState::Evaluated,
            bodies: vec![i as u32],
            storeys: vec![],
            facts: InstFacts {
                rules: "irc".into(),
                facts: vec![],
            },
        });
        b.bodies.push(BodyRow {
            id: *id,
            members: vec![*id],
            shell: rows(&block.shell),
            cells: rows(&block.cells),
            dropped: rows(&block.dropped),
            skin_verts: block.skin.verts.clone(),
            skin: (block.skin.pieces.iter())
                .map(|p| SkinRow {
                    ring: p.ring.clone(),
                    normal: p.normal,
                    source: p.source,
                })
                .collect(),
        });
    }
    let mut owe = |class, subjects: &[InstId], evidence| {
        b.evidence.push(Obligation {
            class,
            subjects: subjects.to_vec(),
            evidence,
        });
    };
    let data = || Evidence::Certificates(vec![Certificate::Data]);
    let none = || Evidence::Certificates(vec![Certificate::Planes(vec![])]);
    let finals: Vec<Vec<Named>> = (0u32..)
        .zip(blocks)
        .map(|(i, block)| {
            let at = |k| CellAddr::Body(i, k);
            (0..).zip(&block.cells).map(|(k, c)| (at(k), c)).collect()
        })
        .collect();
    for (i, ((id, block), own)) in ids.iter().zip(blocks).zip(&finals).enumerate() {
        for class in [G1, G3, G4] {
            owe(class, &[*id], data());
        }
        owe(
            G2,
            &[*id],
            apart(unordered(own).into_iter()).unwrap_or_else(none),
        );
        let mut all = own.clone();
        let dropped = (0..).map(|k| CellAddr::Dropped(i as u32, k));
        all.extend(dropped.zip(&block.dropped));
        for (n, taken) in (0u32..).zip(&block.removed) {
            all.extend((0..).map(|k| CellAddr::Removed(n, k)).zip(taken));
        }
        let siblings = unordered(&all).into_iter().filter(|(x, y)| {
            let both = matches!((x.0, y.0), (CellAddr::Body(..), CellAddr::Body(..)));
            x.1.parent == y.1.parent && !both
        });
        owe(G5, &[*id], apart(siblings).unwrap_or_else(none));
    }
    for (i, (x, a)) in ids.iter().zip(&finals).enumerate() {
        for (y, b) in ids.iter().zip(&finals).skip(i + 1) {
            let pairs = a.iter().flat_map(|p| b.iter().map(|q| (*p, *q)));
            if let Some(e) = apart(pairs) {
                owe(C1, &[*x, *y], e);
            }
        }
    }
    if let (Some((claimant, regions, clear)), Some(block)) = (through, blocks.first()) {
        for (region, taken) in regions.iter().zip(&block.removed) {
            owe(G5, &[claimant, FIRST], data());
            b.claims.push(ClaimRow {
                claimant,
                target: FIRST,
                role: VoidRole::Passage,
                auto: false,
                face: None,
                region: vec![region.planes.clone()],
                removed: rows(taken),
            });
        }
        b.relations.push(RelationRow {
            kind: RelationKind::Through,
            subject: claimant,
            object: FIRST,
            clear,
            auto: false,
        });
    }
    b
}

// ---- what the checker says ----

const KERNEL: [ObligationClass; 6] = [G1, G2, G3, G4, G5, C1];

/// The verdicts on what the kernel answers for, that are not `Proven`.
fn faults(b: &ProofBundle) -> Vec<(ObligationClass, Verdict, String)> {
    (check(b).verdicts.into_iter())
        .filter(|(c, _, v, _)| KERNEL.contains(c) && *v != Verdict::Proven)
        .map(|(c, _, v, m)| (c, v, m))
        .collect()
}

fn accepted(what: &str, b: &ProofBundle) {
    let report = check(b);
    for body in &b.bodies {
        for class in [G1, G2, G3, G4, G5] {
            let proven = report.verdicts.iter().any(|(c, ids, v, _)| {
                (*c, *v) == (class, Verdict::Proven) && ids.as_slice() == [body.id]
            });
            assert!(
                proven,
                "{what}: {class:?} of {:?}: {:?}",
                body.id,
                faults(b)
            );
        }
    }
    assert_eq!(faults(b), [], "{what}");
}

fn refuted(what: &str, b: &ProofBundle, class: ObligationClass) {
    let found = faults(b);
    assert!(
        found
            .iter()
            .any(|(c, v, _)| (*c, *v) == (class, Verdict::Refuted)),
        "{what}: {class:?} is not refuted: {found:?}"
    );
}

// ---- the bodies ----

fn turned(degrees: f64) -> Frame {
    let (sin, cos) = degrees.to_radians().sin_cos();
    Frame {
        origin: V3::new(1.5, -0.75, 0.0),
        x: V3::new(cos, sin, 0.0),
        y: V3::new(-sin, cos, 0.0),
        z: V3::Z,
    }
}

/// Straight; by 30 degrees; by an angle that is no fraction of a turn; and leaning, with no axis along the world's.
fn frames() -> Vec<(&'static str, Frame)> {
    let odd = std::f64::consts::SQRT_2 * 17.0;
    let flat = turned(odd);
    let (sin, cos) = 0.3f64.sin_cos();
    let leaning = Frame {
        x: flat.x,
        y: flat.y * cos + flat.z * sin,
        z: flat.z * cos - flat.y * sin,
        ..flat
    };
    vec![
        ("straight", Frame::WORLD),
        ("30 degrees", turned(30.0)),
        ("an irrational angle", flat),
        ("leaning", leaning),
    ]
}

fn path(points: &[(f64, f64)], holes: &[&[(f64, f64)]]) -> Path2 {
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

fn prism(f: &Frame, p: &Path2, z0: f64, z1: f64, inst: InstId) -> Vec<Cell> {
    let solid = Solid::prism_in(f, p, z0, z1, None).expect("a prism");
    stamped(solid.cells, inst)
}

fn rect(x: [f64; 2], y: [f64; 2]) -> Path2 {
    path(
        &[(x[0], y[0]), (x[1], y[0]), (x[1], y[1]), (x[0], y[1])],
        &[],
    )
}

fn cuboid(f: &Frame, x: [f64; 2], y: [f64; 2], z: [f64; 2], inst: InstId) -> Vec<Cell> {
    prism(f, &rect(x, y), z[0], z[1], inst)
}

const ELL: [(f64, f64); 6] = [
    (0.0, 0.0),
    (6.0, 0.0),
    (6.0, 2.5),
    (2.5, 2.5),
    (2.5, 5.0),
    (0.0, 5.0),
];

/// A plane given by a point and a direction of a frame.
fn plane_in(f: &Frame, p: V3, n: V3) -> Plane {
    let turn = |v: V3| f.x * v.x + f.y * v.y + f.z * v.z;
    Plane::through(f.origin + turn(p), turn(n))
}

/// The box as a region a claim takes.
fn region(f: &Frame, x: [f64; 2], y: [f64; 2], z: [f64; 2]) -> ConvexRegion {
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

/// A prism whose top falls along the frame's x by `slope`.
fn sloped(f: &Frame, slope: f64) -> Vec<Cell> {
    let n = V3::new(slope, 0.0, 1.0).normalized().expect("a direction");
    let top = plane_in(f, V3::new(0.0, 0.0, 2.0), n);
    let whole = Solid {
        cells: cuboid(f, [0.0, 3.0], [0.0, 2.0], [0.0, 4.0], FIRST),
    };
    whole.clip(&ConvexRegion { planes: vec![top] }).cells
}

/// Each body that is one block, by name.
fn single(f: &Frame) -> Vec<(&'static str, Built)> {
    let hole: &[(f64, f64)] = &[(1.0, 0.75), (1.0, 1.75), (2.0, 1.75), (2.0, 0.75)];
    let slab = prism(f, &path(&ELL, &[hole]), 0.0, 0.25, FIRST);
    vec![
        (
            "a box",
            build(cuboid(f, [0.0, 3.0], [0.0, 0.2], [0.0, 2.4], FIRST), &[]),
        ),
        ("an L-shaped slab with a hole", build(slab, &[])),
        ("a sloped top", build(sloped(f, 0.5), &[])),
        ("a top laid to falls", build(sloped(f, 0.0065), &[])),
    ]
}

/// The L-shaped slab with a post through it: the hole is what the post's claim took. Also the regions of the claim.
fn pierced(f: &Frame) -> ([Built; 2], [ConvexRegion; 1]) {
    let post = cuboid(f, [1.0, 1.3], [0.8, 1.1], [-1.0, 2.0], SECOND);
    let hole = region(f, [0.99, 1.31], [0.79, 1.11], [-1.01, 2.01]);
    let slab = prism(f, &path(&ELL, &[]), 0.0, 0.25, FIRST);
    let claims = [hole];
    ([build(slab, &claims), build(post, &[])], claims)
}

fn two_boxes(f: &Frame, gap: f64) -> [Built; 2] {
    [
        build(cuboid(f, [0.0, 1.0], [0.0, 1.0], [0.0, 1.0], FIRST), &[]),
        build(
            cuboid(f, [1.0 + gap, 2.0 + gap], [0.25, 1.25], [0.1, 1.5], SECOND),
            &[],
        ),
    ]
}

// ---- the kernel's bodies are accepted ----

#[test]
fn bodies_of_one_block_are_accepted() {
    for (frame, f) in frames() {
        for (what, built) in single(&f) {
            let b = bundle(&[built], None);
            accepted(&format!("{what}, {frame}"), &b);
            assert!(check(&b).accepted, "{what}, {frame}");
        }
    }
}

#[test]
fn a_slab_with_a_claimed_hole_is_accepted() {
    for (frame, f) in frames() {
        let (blocks, claims) = pierced(&f);
        assert!(!blocks[0].removed[0].is_empty());
        let b = bundle(&blocks, Some((SECOND, &claims, 0.0105)));
        accepted(&format!("a pierced slab, {frame}"), &b);
    }
}

#[test]
fn two_boxes_in_contact_and_apart_are_accepted() {
    for (frame, f) in frames() {
        for gap in [0.0, 32.0 * RES, 0.5, 20.0] {
            let b = bundle(&two_boxes(&f, gap), None);
            accepted(&format!("two boxes {gap} m apart, {frame}"), &b);
            assert!(check(&b).accepted, "{gap} m, {frame}");
        }
    }
}

/// Two boxes of one block that touch: the common part of their faces is no skin.
#[test]
fn two_boxes_in_one_body_are_accepted() {
    for (frame, f) in frames() {
        let mut cells = cuboid(&f, [0.0, 1.0], [0.0, 1.0], [0.0, 1.0], FIRST);
        cells.extend(cuboid(&f, [1.0, 2.0], [0.25, 1.25], [0.1, 1.5], FIRST));
        let built = build(stamped(cells, FIRST), &[]);
        assert!(built.skin.pieces.len() > 12);
        accepted(
            &format!("two boxes as one, {frame}"),
            &bundle(&[built], None),
        );
    }
}

// ---- and their tampered twins are refuted ----

#[test]
fn a_body_with_something_changed_is_refuted() {
    type Tamper = (&'static str, ObligationClass, fn(&mut BodyRow));
    let tampers: [Tamper; 8] = [
        ("a vertex 20 steps off", G1, |b| {
            b.cells[0].verts[0].0[2] += 20
        }),
        ("a face turned over", G1, |b| {
            b.cells[0].faces[0].1.reverse();
        }),
        ("a face that is another's twice", G1, |b| {
            let again = b.cells[0].faces[0].1.clone();
            b.cells[0].faces[1].1 = again;
        }),
        ("a skin piece missing", G3, |b| {
            b.skin.pop();
        }),
        ("the skin inside out", G4, |b| {
            b.skin.iter_mut().for_each(|p| p.ring.reverse());
        }),
        ("a skin vertex 1 mm off", G4, |b| {
            b.skin_verts[0] = P3i::snap(b.skin_verts[0].to_v3() + V3::new(0.001, 0.001, 0.001));
        }),
        ("a cell both kept and dropped", G5, |b| {
            b.dropped.push(b.cells[0].clone());
        }),
        ("a shell cell that nothing fills", G5, |b| {
            let mut again = b.shell[0].clone();
            again.parent = b.shell.len() as u32;
            b.shell.push(again);
        }),
    ];
    for (frame, f) in frames() {
        for (what, built) in single(&f) {
            let good = bundle(&[built], None);
            for (change, class, tamper) in tampers {
                let mut b = good.clone();
                tamper(&mut b.bodies[0]);
                refuted(&format!("{what}, {frame}, with {change}"), &b, class);
            }
        }
    }
}

#[test]
fn a_hole_larger_than_its_claim_is_refuted() {
    for (frame, f) in frames() {
        let (blocks, claims) = pierced(&f);
        let good = bundle(&blocks, Some((SECOND, &claims, 0.0105)));
        // The post states 5 mm of clearance and the slab gave way by 10.
        let mut b = good.clone();
        b.relations[0].clear = 0.005;
        refuted(&format!("less clearance, {frame}"), &b, G5);
        // Only the lower half of what is gone is accounted for.
        let mut b = good;
        let half = region(&f, [-9.0, 9.0], [-9.0, 9.0], [-9.0, 0.125]);
        let taken = Solid {
            cells: blocks[0].removed[0].clone(),
        };
        b.claims[0].removed = rows(&taken.clip(&half).cells);
        refuted(&format!("half a removed cell, {frame}"), &b, G5);
    }
}

#[test]
fn two_boxes_that_overlap_are_refuted() {
    for (frame, f) in frames() {
        for depth in [MIN_FEATURE, 0.1] {
            let b = bundle(&two_boxes(&f, -depth), None);
            refuted(&format!("{depth} m deep, {frame}"), &b, C1);
        }
        // The certificate of boxes that touch does not serve for boxes that do not.
        let mut b = bundle(&two_boxes(&f, 0.0), None);
        b.bodies[1] = bundle(&two_boxes(&f, -0.1), None).bodies.remove(1);
        assert!(faults(&b).iter().any(|(c, _, _)| *c == C1), "{frame}");
    }
}

// ---- many bodies ----

/// A small generator of its own (splitmix64), so that a failure is found again by its number.
struct Dice(u64);

impl Dice {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn within(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    /// A length in the grid of 50 mm that drawings are made of, and at times one just beside it: near-aligned faces, thin
    /// strips and small faces are where the two programs could read a tolerance differently.
    fn length(&mut self, lo: f64, hi: f64) -> f64 {
        let on = (self.within(lo, hi) / 0.05).round() * 0.05;
        let off = [0.0, 0.0, 0.0, 2.0, 20.0, 40.0, 130.0, 1100.0];
        on + off[(self.unit() * 8.0) as usize] * RES
    }
}

/// A slab or a wall turned anyhow, some with a top at a very low slope, with up to four box-shaped claims at random.
fn random_body(seed: u64) -> Built {
    let mut d = Dice(seed);
    let mut f = turned(d.within(0.0, 360.0));
    if d.unit() < 0.3 {
        f = Frame::WORLD;
    } else if d.unit() < 0.3 {
        let (sin, cos) = d.within(-0.6, 0.6).sin_cos();
        (f.y, f.z) = (f.y * cos + f.z * sin, f.z * cos - f.y * sin);
    }
    let mut shell = if d.unit() < 0.5 {
        prism(&f, &path(&ELL, &[]), 0.0, 0.25, FIRST)
    } else {
        cuboid(&f, [0.0, 6.0], [0.0, 0.2], [0.0, 2.7], FIRST)
    };
    if d.unit() < 0.5 {
        let fall = 10f64.powf(d.within(-5.0, -0.5));
        let n = V3::new(fall, fall * d.within(-1.0, 1.0), 1.0);
        let top = plane_in(&f, V3::new(3.0, 0.1, 0.2), n.normalized().expect("up"));
        let cut = Solid { cells: shell }.clip(&ConvexRegion { planes: vec![top] });
        shell = stamped(settle(cut.cells).cells, FIRST);
    }
    let claims: Vec<ConvexRegion> = (0..(d.unit() * 5.0) as usize)
        .map(|_| {
            let mut span = |lo: f64, hi: f64, most: f64| {
                let a = d.length(lo, hi);
                [a, a + d.length(0.05, most)]
            };
            region(
                &f,
                span(-0.2, 5.5, 2.0),
                span(-0.2, 4.0, 1.5),
                span(-0.2, 1.5, 2.0),
            )
        })
        .collect();
    build(shell, &claims)
}

/// Runs the bodies with these numbers; what the checker holds against them. The claims' own bound (12.3) is not the
/// kernel's, so here a claim has no claimant and only the body's obligations are read.
fn sweep(seeds: std::ops::Range<u64>) -> Vec<String> {
    let mut wrong = Vec::new();
    for seed in seeds {
        let built = random_body(seed);
        // 12.3 lets a body lose 1 cm³ to slivers. Claims at random leave long strips between them that are thinner than
        // the kernel keeps, and such a body is refused for it: rightly, and not for a tolerance read two ways.
        let lost: f64 = built.dropped.iter().map(Cell::volume).sum();
        if built.cells.is_empty() || lost > 1.0e-6 {
            continue;
        }
        let post = build(
            cuboid(
                &Frame::WORLD,
                [100.0, 101.0],
                [0.0, 1.0],
                [0.0, 1.0],
                SECOND,
            ),
            &[],
        );
        let whole = region(&Frame::WORLD, [-50.0, 50.0], [-50.0, 50.0], [-50.0, 50.0]);
        let regions = vec![whole; built.removed.len()];
        let b = bundle(&[built, post], Some((SECOND, &regions, 0.0)));
        for (class, ids, verdict, why) in check(&b).verdicts {
            let own = KERNEL.contains(&class) && ids.as_slice() == [FIRST];
            if own && verdict != Verdict::Proven {
                wrong.push(format!("body {seed}: {class:?} {verdict:?}: {why}"));
            }
        }
    }
    wrong
}

/// A box with a top of two to four planes that part by very small angles. Their edges run along the slivers of 5.5 K1: a
/// vertex there may be far inside the line between its neighbours.
fn grazed(seed: u64) -> Option<Cell> {
    let mut d = Dice(seed);
    let f = turned(d.within(0.0, 360.0));
    let whole = cuboid(&f, [0.0, 6.0], [0.0, 4.0], [0.0, 1.0], FIRST);
    let lean = V3::new(d.within(-0.3, 0.3), d.within(-0.3, 0.3), 1.0);
    let angle = 10f64.powf(d.within(-5.5, -2.0));
    let count = 2 + (d.unit() * 3.0) as usize;
    let tops = (0..count).map(|_| {
        let n = lean + V3::new(d.within(-angle, angle), d.within(-angle, angle), 0.0);
        let at = V3::new(d.within(1.0, 5.0), d.within(1.0, 3.0), 0.5);
        // Near one plane through the middle of the box, whichever point it is given by.
        let z = 0.5 - (lean.x * (at.x - 3.0) + lean.y * (at.y - 2.0));
        plane_in(&f, V3::new(at.x, at.y, z), n.normalized().expect("up"))
    });
    let planes = tops.collect();
    let cut = Solid { cells: whole }.clip(&ConvexRegion { planes });
    cut.cells.into_iter().find(|c| !c.is_sliver())
}

fn grazed_sweep(seeds: std::ops::Range<u64>) -> Vec<String> {
    let mut wrong = Vec::new();
    for seed in seeds {
        let Some(cell) = grazed(seed) else { continue };
        let built = build(stamped(vec![cell], FIRST), &[]);
        // The kernel's own reading of the same skin.
        if let Err(fault) = k4(&built.cells, &built.skin) {
            wrong.push(format!("cell {seed}: {fault}"));
        }
        let b = bundle(&[built], None);
        for (class, verdict, why) in faults(&b) {
            wrong.push(format!("cell {seed}: {class:?} {verdict:?}: {why}"));
        }
    }
    wrong
}

#[test]
fn random_bodies_are_accepted() {
    let mut wrong = sweep(0..400);
    // A piece of skin a few steps across that the lattice turned over.
    wrong.extend(sweep(25_769..25_770));
    wrong.extend(grazed_sweep(0..400));
    // Faces dented beside a nearly coplanar one, and their skin with them.
    wrong.extend(grazed_sweep(5_539..5_540));
    wrong.extend(grazed_sweep(15_646..15_647));
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
#[ignore = "a long run of the test above: cargo test --release -p orbit-app --test kernel_checker_seam -- --ignored"]
fn many_random_bodies_are_accepted() {
    let mut wrong = sweep(400..100_000);
    wrong.extend(grazed_sweep(400..200_000));
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}
