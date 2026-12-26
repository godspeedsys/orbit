//! The geometric half of the prover against the checker (12.1 to 12.4): a sound model's bundle is accepted, and an
//! unsound one's is refused for the right reason. The two programs share no code but `orbit-base`.

mod prove_kit;

use orbit_base::bundle::*;
use orbit_base::ids::{InstId, KindRef, MaterialId, RecordId};
use orbit_base::num::{Frame, MIN_FEATURE, RES, T_VTX, V3};
use orbit_check::check;
use orbit_core::kernel::{check::is_tiled, check::k1, Cell, ConvexRegion};
use prove_kit::*;
use ObligationClass::{C1, C2, E1, G1, G2, G4, G5, L1, S1};
use Verdict::{Refuted, Undecided};

// ---- one block, and two ----

const ELL: [(f64, f64); 6] = [
    (0.0, 0.0),
    (6.0, 0.0),
    (6.0, 2.5),
    (2.5, 2.5),
    (2.5, 5.0),
    (0.0, 5.0),
];

fn one(f: Frame, cells: Vec<Cell>) -> Kit {
    let mut k = Kit::new(f);
    k.solid("only", "extrude", cells);
    k
}

/// Two boxes on the ground, `gap` apart along x; negative: into each other.
fn two(f: Frame, gap: f64) -> Kit {
    let mut k = Kit::new(f);
    k.solid(
        "left",
        "box",
        cuboid(&f, [0.0, 1.0], [0.0, 1.0], [0.0, 1.0]),
    );
    let x = [1.0 + gap, 2.0 + gap];
    k.solid("right", "box", cuboid(&f, x, [0.25, 1.25], [0.0, 1.5]));
    k
}

fn stacked(f: Frame, z: f64) -> Kit {
    let mut k = Kit::new(f);
    let base = k.solid(
        "base",
        "box",
        cuboid(&f, [0.0, 2.0], [0.0, 2.0], [0.0, 1.0]),
    );
    let upper = k.solid(
        "upper",
        "box",
        cuboid(&f, [0.5, 1.0], [0.5, 1.0], [z, z + 1.0]),
    );
    k.relate(RelationKind::On, upper, base, 0.0);
    k
}

#[test]
fn one_body_is_accepted() {
    let hole: &[(f64, f64)] = &[(1.0, 0.75), (1.0, 1.75), (2.0, 1.75), (2.0, 0.75)];
    let mut frames = upright();
    frames.push(("leaning", leaning()));
    for (frame, f) in frames {
        let bodies = [
            ("a box", cuboid(&f, [0.0, 3.0], [0.0, 0.2], [0.0, 2.4])),
            ("an L", prism(&f, &path(&ELL, &[]), [0.0, 0.25])),
            (
                "an L with a hole",
                prism(&f, &path(&ELL, &[hole]), [0.0, 0.25]),
            ),
        ];
        for (what, cells) in bodies {
            let several = cells.len() > 1;
            assert_eq!(several, what != "a box");
            let mut k = one(f, cells);
            // What leans touches the ground nowhere in particular.
            k.facts.ground = 100.0;
            accepted(&format!("{what}, {frame}"), &k.prove());
        }
    }
}

#[test]
fn two_boxes_apart_and_in_contact_are_accepted() {
    for (frame, f) in upright() {
        // Far, near, half a millimetre (5.2 rule 4: a gap is a gap), a few steps, exactly touching, and touching as two
        // snapped faces do.
        for gap in [20.0, 0.5, 0.0005, 100.0 * RES, 3.0 * RES, 0.0, -3.0 * RES] {
            accepted(&format!("{gap} m apart, {frame}"), &two(f, gap).prove());
        }
    }
}

#[test]
fn a_block_on_a_block_is_borne_through_the_contact_table() {
    for (frame, f) in upright() {
        let b = stacked(f, 1.0).prove();
        accepted(frame, &b);
        // 0.5 m by 0.5 m of contact, in one row or several.
        let area: f64 = b.contacts.iter().map(|c| area(&c.polygon, c.plane.n)).sum();
        assert!((area - 0.25).abs() < 1.0e-4, "{frame}: {area}");
    }
}

/// The area of a polygon seen along `n`.
fn area(ring: &[orbit_base::num::P3i], n: V3) -> f64 {
    let at = |i: usize| ring[i % ring.len()].to_v3() - ring[0].to_v3();
    let twice = (0..ring.len()).fold(V3::ZERO, |sum, i| sum + at(i).cross(at(i + 1)));
    twice.dot(n) / 2.0
}

#[test]
fn an_undeclared_overlap_is_refuted_with_a_ball() {
    for (frame, f) in upright() {
        // Seeded fault: "push a block 1 mm into its neighbour (C1)".
        for depth in [MIN_FEATURE, 0.001, 0.1, 0.9] {
            let what = format!("{depth} m deep, {frame}");
            let b = two(f, -depth).prove();
            let words = ["`left`", "`right`", "interpenetrate", "witness"];
            refused(&what, &b, C1, Refuted, &words);
            assert_eq!(failing(&b), [C1], "{what}");
            // The ball is as large as the overlap allows: half its least dimension.
            let ball = b.evidence.iter().find_map(|o| match &o.evidence {
                Evidence::Counterexample(Counterexample::Ball { radius, .. }) => Some(*radius),
                _ => None,
            });
            let radius = ball.expect("a ball");
            let least = f64::min(depth, 0.75) / 2.0;
            assert!((radius - least).abs() < 4.0 * RES, "{what}: {radius}");
        }
    }
}

/// Seeded fault: "move a wall 100 micrometres into another (undecided)". It lies in the band between `TOL` and `T_SEP`.
#[test]
fn an_overlap_in_the_undecided_band_is_undecided() {
    for (frame, f) in upright() {
        let b = two(f, -100.0e-6).prove();
        // 104 or 105 steps of the lattice.
        let words = ["`left`", "`right`", "measured overlap 0."];
        refused(frame, &b, C1, Undecided, &words);
        assert_eq!(failing(&b), [C1], "{frame}");
    }
}

/// One pair of cells of the two bodies is undecided and the others are not: the checker names the one.
#[test]
fn only_the_undecided_pair_is_left_without_a_certificate() {
    let f = Frame::WORLD;
    let mut k = Kit::new(f);
    k.solid("ell", "extrude", prism(&f, &path(&ELL, &[]), [0.0, 0.25]));
    // On the end of the long leg, 100 micrometres in, and clear of the other cell.
    let x = [6.0 - 100.0e-6, 7.0];
    k.solid("block", "box", cuboid(&f, x, [0.0, 2.5], [0.0, 0.25]));
    // Touches both cells of the L from below nothing but beside them.
    k.solid(
        "long",
        "box",
        cuboid(&f, [0.0, 6.0], [-1.0, 0.0], [0.0, 0.25]),
    );
    let b = k.prove();
    refused("band", &b, C1, Undecided, &["`ell`", "`block`"]);
    assert_eq!(faults(&b).len(), 1);
}

#[test]
fn a_block_in_the_air_is_refuted_twice() {
    for (frame, f) in upright() {
        // 37 mm clear of what it is declared to stand on (the example of 12.3).
        let b = stacked(f, 1.037).prove();
        let words = ["`upper`", "`base`", "37.000 mm clear"];
        refused(frame, &b, C2, Refuted, &words);
        refused(frame, &b, S1, Refuted, &["floating", "`upper`"]);
        assert_eq!(failing(&b), [C2, S1], "{frame}");
    }
}

// ---- a slab with a hole, and voids by role ----

/// The box as shell cells and as the region of its passage.
fn shape(f: &Frame, x: Span, y: Span, z: Span) -> (Vec<Cell>, Vec<ConvexRegion>) {
    let cells = cuboid(f, x, y, z);
    let regions = cells.iter().map(ConvexRegion::from).collect();
    (cells, regions)
}

fn slab(k: &mut Kit, z: Span) -> InstId {
    let cells = prism(&k.f, &path(&ELL, &[]), z);
    k.solid("slab", "extrude", cells)
}

/// The slab was built with a hole, and a block stands in it on the ground: no claim, no relation.
fn block_in_a_hole(f: Frame) -> Kit {
    let mut k = Kit::new(f);
    let hole: &[(f64, f64)] = &[(1.0, 0.75), (1.0, 1.75), (2.0, 1.75), (2.0, 0.75)];
    let cells = prism(&f, &path(&ELL, &[hole]), [0.0, 0.25]);
    k.solid("slab", "extrude", cells);
    k.solid(
        "block",
        "box",
        cuboid(&f, [1.2, 1.6], [0.9, 1.4], [0.0, 2.0]),
    );
    k
}

/// A column through a slab that hangs on it. `wider` is how much more than its shape the column's passage takes.
fn pierced(f: Frame, wider: f64) -> Kit {
    let mut k = Kit::new(f);
    let slab = slab(&mut k, [2.0, 2.25]);
    let (x, y) = ([1.0, 1.3], [0.8, 1.1]);
    let column = k.solid("column", "column", cuboid(&f, x, y, [0.0, 3.0]));
    let hole = region(&f, [x[0], x[1] + wider], y, [0.0, 3.0]);
    k.claim(column, slab, VoidRole::Passage, vec![hole]);
    k.relate(RelationKind::Through, column, slab, 0.0);
    k
}

#[test]
fn a_block_standing_in_a_hole_is_accepted() {
    for (frame, f) in upright() {
        accepted(frame, &block_in_a_hole(f).prove());
    }
}

#[test]
fn a_slab_pierced_by_a_column_is_accepted() {
    for (frame, f) in upright() {
        let b = pierced(f, 0.0).prove();
        accepted(frame, &b);
        assert!(!b.claims[0].removed.is_empty());
        // The slab touches the column on its four sides: 4 × 0.3 m × 0.25 m.
        let area: f64 = b.contacts.iter().map(|c| area(&c.polygon, c.plane.n)).sum();
        assert!((area - 0.3).abs() < 1.0e-3, "{frame}: {area}");
    }
}

#[test]
fn a_void_outside_its_bound_is_refuted() {
    for (frame, f) in upright() {
        // 60 steps wider is over `T_IN` (32), and still less than `TOL`: only G5 can see it.
        for wider in [60.0 * RES, 0.05] {
            let b = pierced(f, wider).prove();
            let words = ["reaches outside what a void of role Passage may take"];
            refused(&format!("{wider} m, {frame}"), &b, G5, Refuted, &words);
            assert_eq!(failing(&b), [G5], "{wider} m, {frame}");
        }
    }
}

/// Seeded fault: "drop a void claim (C1)". The column runs through a slab that never gave way.
#[test]
fn a_passage_nobody_claimed_is_a_collision() {
    for (frame, f) in upright() {
        let mut k = pierced(f, 0.0);
        k.claims.clear();
        let words = ["`slab`", "`column`", "interpenetrate"];
        refused(frame, &k.prove(), C1, Refuted, &words);
    }
}

/// The hole is there and the model does not say what made it: the volume is missing.
#[test]
fn a_hole_nobody_answers_for_is_a_gap_in_the_tiling() {
    for (frame, f) in upright() {
        let mut m = pierced(f, 0.0).model();
        m.claims.clear();
        refused(frame, &m.prove(&[]), G5, Refuted, &["its pieces have"]);
    }
}

/// "A tree through a deck with 15 cm of air round it" (4.5).
fn tree(f: Frame, air: f64, clear: f64) -> Kit {
    let mut k = Kit::new(f);
    let deck = slab(&mut k, [0.0, 0.25]);
    let trunk = k.solid(
        "trunk",
        "extrude",
        cuboid(&f, [1.0, 1.4], [0.8, 1.2], [0.0, 4.0]),
    );
    let (x, y) = ([1.0 - air, 1.4 + air], [0.8 - air, 1.2 + air]);
    let hole = region(&f, x, y, [-air, 4.0 + air]);
    k.claim(trunk, deck, VoidRole::Passage, vec![hole]);
    k.relate(RelationKind::Through, trunk, deck, clear);
    k
}

#[test]
fn a_passage_with_air_round_it() {
    for (frame, f) in upright() {
        accepted(frame, &tree(f, 0.15, 0.15).prove());
        // The hole is right for the 150 mm and the relation asks for 200: too near.
        let near = tree(f, 0.15, 0.2).prove();
        refused(
            frame,
            &near,
            C2,
            Refuted,
            &["is 150.00", "200.000 mm is declared"],
        );
        // The relation asks for 100 and the hole has 150: too much was cut.
        let far = tree(f, 0.15, 0.1).prove();
        refused(frame, &far, G5, Refuted, &["Passage"]);
    }
}

/// A beam that bears 150 mm into a block, in a pocket of its own shape; `deeper` than it is long.
fn pocket(f: Frame, role: VoidRole, kind: RelationKind, deeper: f64) -> Kit {
    let mut k = Kit::new(f);
    let pier = k.solid(
        "pier",
        "box",
        cuboid(&f, [0.0, 1.0], [0.0, 1.0], [0.0, 3.0]),
    );
    let beam = k.solid(
        "beam",
        "beam",
        cuboid(&f, [0.85, 4.0], [0.4, 0.6], [2.0, 2.3]),
    );
    let hole = region(&f, [0.85 - deeper, 4.0], [0.4, 0.6], [2.0, 2.3]);
    k.claim(beam, pier, role, vec![hole]);
    match role {
        // Declared by the block that loses.
        VoidRole::CutBy => k.relate(kind, pier, beam, 0.0),
        _ => k.relate(kind, beam, pier, 0.0),
    }
    k
}

#[test]
fn pockets_and_cuts_are_bounded_by_the_block_that_enters() {
    for (frame, f) in upright() {
        for (role, kind) in [
            (VoidRole::Pocket, RelationKind::Bears),
            (VoidRole::CutBy, RelationKind::CutBy),
        ] {
            let what = format!("{role:?}, {frame}");
            accepted(&what, &pocket(f, role, kind, 0.0).prove());
            let b = pocket(f, role, kind, 0.02).prove();
            refused(&what, &b, G5, Refuted, &["reaches outside"]);
            assert_eq!(failing(&b), [G5], "{what}");
        }
    }
}

/// A floor let into a hillside (4.5 rule 6): its own volume is a `Seat`, and the room over it a `Headspace` up to the
/// next level. `beside` is how far that room reaches past the floor.
fn seated(f: Frame, beside: f64, storey: Option<f64>) -> Kit {
    let mut k = Kit::new(f);
    let ground = k.block("ground", "level");
    k.facts.lines.push(level(ground, 0.0));
    if let Some(z) = storey {
        let upper = k.block("upper", "level");
        k.facts.lines.push(level(upper, z));
    }
    let hill = k.solid(
        "hill",
        "terrain",
        cuboid(&f, [0.0, 10.0], [0.0, 10.0], [-2.0, 4.0]),
    );
    let (x, y) = ([2.0, 6.0], [2.0, 6.0]);
    let (cells, seat) = shape(&f, x, y, [-0.2, 0.0]);
    let floor = k.solid("floor", "floor", cells);
    k.inst(floor).facts.rules = "none".into();
    k.inst(floor).storeys = vec![ground];
    k.claim(floor, hill, VoidRole::Seat, seat);
    let room = region(&f, [x[0], x[1] + beside], y, [0.0, 2.5]);
    k.claim(floor, hill, VoidRole::Headspace, vec![room]);
    k.relate(RelationKind::Seated, floor, hill, 0.0);
    k
}

fn level(owner: InstId, z: f64) -> LineRow {
    LineRow {
        owner,
        what: "level".into(),
        z,
        points: vec![],
        closed: false,
    }
}

#[test]
fn a_floor_let_into_the_ground_takes_its_seat_and_its_headspace() {
    for (frame, f) in upright() {
        accepted(frame, &seated(f, 0.0, Some(2.5)).prove());
        // With no level above, the room may be 2.7 m high.
        accepted(frame, &seated(f, 0.0, None).prove());
        // Seeded fault: "a `Headspace` 300 mm beside its floor".
        let b = seated(f, 0.3, Some(2.5)).prove();
        refused(frame, &b, G5, Refuted, &["role Headspace"]);
        assert_eq!(failing(&b), [G5], "{frame}");
        // Rock is gone above the next level.
        let b = seated(f, 0.0, Some(2.4)).prove();
        refused(frame, &b, G5, Refuted, &["role Headspace"]);
    }
}

/// A railing let through a slab: two posts and a rail, which is one run. A `gross` kind takes the hull of the run, so the
/// slot is clean between the posts. `wider`: past the run's end.
fn railing(f: Frame, wider: f64) -> Kit {
    let mut k = Kit::new(f);
    let slab = slab(&mut k, [0.0, 0.25]);
    let rail = k.block("rail", "railing");
    let post = |x: f64| cuboid(&f, [x, x + 0.04], [1.0, 1.04], [0.0, 1.0]);
    let bar = cuboid(&f, [1.0, 3.04], [1.0, 1.04], [1.0, 1.04]);
    let cells = [post(1.0), post(3.0), bar].concat();
    k.body(vec![Piece {
        part: 1,
        ..piece(rail, cells)
    }]);
    let slot = region(&f, [1.0, 3.04 + wider], [1.0, 1.04], [0.0, 1.04]);
    k.claim(rail, slab, VoidRole::Passage, vec![slot]);
    k.relate(RelationKind::Through, rail, slab, 0.0);
    k
}

#[test]
fn a_kind_of_thin_members_passes_as_the_hull_of_its_run() {
    for (frame, f) in upright() {
        accepted(frame, &railing(f, 0.0).prove());
        let b = railing(f, 0.02).prove();
        refused(frame, &b, G5, Refuted, &["role Passage"]);
        // Were the posts two runs, nothing would let the slot run from one to the other.
        let mut m = railing(f, 0.0).model();
        for body in &mut m.bodies {
            for c in body.shell.iter_mut().chain(&mut body.cells) {
                if c.tag.part == 1 && c.tag.index == 1 {
                    c.tag.part = 2;
                }
            }
        }
        refused(frame, &m.prove(&[]), G5, Refuted, &["role Passage"]);
    }
}

// ---- several blocks in one body ----

/// A slab with its upturned parapet (4.5): the overlap goes to the earlier block, as a claim on the later.
fn fused(f: Frame, claimed: bool, more: f64) -> Kit {
    let mut k = Kit::new(f);
    let slab = k.block("slab", "extrude");
    let parapet = k.block("parapet", "wall");
    let (cells, overlap) = shape(&f, [0.0, 4.0], [0.0, 3.0], [0.0, 0.3]);
    let upstand = cuboid(&f, [0.0, 4.0], [0.0, 0.2], [0.1, 1.2]);
    k.body(vec![piece(slab, cells), piece(parapet, upstand)]);
    if claimed {
        let taken = if more > 0.0 {
            vec![region(&f, [0.0, 4.0], [0.0, 3.0], [0.0, 0.3 + more])]
        } else {
            overlap
        };
        k.claim(slab, parapet, VoidRole::Fuse, taken);
    }
    k.relate(RelationKind::Fuse, parapet, slab, 0.0);
    k
}

#[test]
fn a_fused_body_is_accepted_and_its_overlap_reported() {
    for (frame, f) in upright() {
        let b = fused(f, true, 0.0).prove();
        accepted(frame, &b);
        assert_eq!(b.bodies.len(), 1);
        assert!(b.contacts.is_empty(), "members of one body need no row");
        let narrowed = check(&b).narrowed;
        let fuse = narrowed.iter().find(|n| &*n.what == "fuse").expect("a row");
        // 4 m × 0.2 m × 0.2 m of the parapet lay in the slab.
        assert!((fuse.volume - 0.16).abs() < 1.0e-4, "{}", fuse.volume);
    }
}

/// "Fusion is not an exemption" (12.4), and the seeded fault "move a block of a definition into its same-material sibling
/// (G2, naming both)".
#[test]
fn members_of_one_body_that_overlap_are_refuted() {
    for (frame, f) in upright() {
        let words = ["`slab`", "`parapet`", "interpenetrate"];
        refused(frame, &fused(f, false, 0.0).prove(), G2, Refuted, &words);
        // More than the overlap is gone, and the two no longer touch.
        let b = fused(f, true, 0.05).prove();
        refused(frame, &b, G5, Refuted, &["role Fuse"]);
    }
}

/// A defined table: a stone foot and an oak top, which are two bodies under one id, each cell tagged with the member of
/// the definition that built it.
fn table(f: Frame) -> Kit {
    let mut k = Kit::new(f);
    let table = KindRef::Defined(RecordId(77));
    let row = KindRow {
        name: "table".into(),
        class: "object".into(),
        // Wrong on purpose: the class says whether a defined kind has cells.
        physical: false,
        may_be_empty: true,
        roles: vec!["body".into()],
        expects: vec![],
    };
    k.facts.kinds.insert(table.clone(), row);
    let whole = k.block_of("table", table, "object");
    let foot = k.block("table/foot", "box");
    let top = k.block("table/top", "box");
    k.inst(foot).parent = Some(whole);
    k.inst(top).parent = Some(whole);
    k.inst(top).record = None;
    k.body(vec![piece(
        foot,
        cuboid(&f, [0.4, 0.6], [0.4, 0.6], [0.0, 0.7]),
    )]);
    k.body(vec![Piece {
        material: 2,
        first: 0,
        ..piece(top, cuboid(&f, [0.0, 1.0], [0.0, 1.0], [0.7, 0.74]))
    }]);
    k.relate(RelationKind::On, top, foot, 0.0);
    k
}

#[test]
fn a_definition_of_two_materials_is_two_bodies_of_one_block() {
    for (frame, f) in upright() {
        let k = table(f);
        let mut m = k.model();
        let whole = InstId(1000);
        for body in &mut m.bodies {
            body.id = whole;
            body.members = vec![whole];
        }
        let b = m.prove(&[]);
        accepted(frame, &b);
        let paths: Vec<&str> = b.instances.iter().map(|i| i.path.as_str()).collect();
        assert_eq!(paths, ["table", "table/foot", "table/top"]);
        // Every body with cells of it or of a descendant.
        assert_eq!(b.instances[0].bodies, [0, 1]);
        assert_eq!(b.instances[2].bodies, [1]);
        // A block without a line of its own is where its parent is.
        assert_eq!(b.instances[2].at, b.instances[0].at);
        assert_ne!(b.instances[1].at, b.instances[0].at);
        let made = |i: usize| &*b.materials[b.bodies[i].cells[0].material as usize];
        assert_eq!((made(0), made(1)), ("stone", "oak"));
        let kind = &b.kinds[b.instances[0].kind as usize];
        assert!(kind.name.starts_with("table@"), "{}", kind.name);
        assert!(kind.physical && !kind.may_be_empty);
        // One name, and a row for each body.
        for class in [G1, G2, G5, S1] {
            let rows = b.evidence.iter().filter(|o| o.class == class);
            assert_eq!(rows.filter(|o| o.subjects == [whole]).count(), 2);
        }
    }
}

/// The filing rule of `orbit-check`: `members` names the owner of every cell.
#[test]
fn members_names_the_owner_of_every_cell() {
    let mut m = fused(Frame::WORLD, true, 0.0).model();
    let (slab, parapet) = (InstId(1000), InstId(999));
    m.bodies[0].members = vec![];
    let b = m.prove(&[]);
    assert_eq!(b.bodies[0].id, slab);
    assert_eq!(b.bodies[0].members, [parapet, slab]);
    accepted("members left out", &b);
}

// ---- zones ----

/// A block with 600 mm before it to be kept free, and another that begins `at` metres before it.
fn before(f: Frame, at: f64) -> Kit {
    let mut k = Kit::new(f);
    let desk = k.solid(
        "desk",
        "box",
        cuboid(&f, [0.0, 1.5], [0.0, 0.7], [0.0, 0.75]),
    );
    k.declare_free(desk, [0.0, 1.5], [-0.6, 0.0], [0.0, 2.0]);
    let y = [-at - 0.2, -at];
    k.solid("shelf", "box", cuboid(&f, [0.0, 1.5], y, [0.0, 2.0]));
    k
}

#[test]
fn a_declared_zone_is_free_or_the_block_in_it_is_named() {
    for (frame, f) in upright() {
        for at in [0.6, 0.7, 5.0] {
            accepted(&format!("{at} m, {frame}"), &before(f, at).prove());
        }
        let b = before(f, 0.5).prove();
        refused(frame, &b, L1, Refuted, &["`front`", "`shelf`"]);
        assert_eq!(failing(&b), [L1], "{frame}");
    }
}

// ---- the seams between the two programs ----

/// K1 and G1 read `T_VTX` alike: a vertex 15 steps off its plane is sound for both, one 16 steps off for neither, since a
/// statement holds only with `FP_BOUND` to spare (5.2 rule 6).
#[test]
fn the_kernel_and_the_checker_agree_on_the_last_step() {
    assert_eq!(T_VTX, 16.0 * RES);
    for (steps, sound) in [(0, true), (15, true), (16, false), (17, false)] {
        for sign in [1, -1] {
            let mut m = one(
                Frame::WORLD,
                cuboid(&Frame::WORLD, [0.0, 1.0], [0.0, 1.0], [0.0, 1.0]),
            )
            .model();
            let cell = &mut m.bodies[0].cells[0];
            cell.verts[0].0[2] += sign * steps;
            assert_eq!(k1(cell).is_ok(), sound, "K1, {steps} steps");
            let b = m.prove(&[]);
            let g1 = check(&b).verdicts.into_iter().find(|v| v.0 == G1);
            let proven = g1.map(|v| v.2) == Some(Verdict::Proven);
            assert_eq!(proven, sound, "G1, {steps} steps");
        }
    }
}

/// `FP_BOUND` is a length: taken off a bound on volume it would leave nothing for a crumb of a few millimetres, which then
/// would not even be tiled by itself.
#[test]
fn a_crumb_is_tiled_by_itself() {
    for side in [0.001, 0.003, 0.004, 0.01] {
        let c = cuboid(&turned(30.0), [0.0, side], [0.0, side], [0.0, side]);
        assert_eq!(is_tiled(&c[0], &[&c[0]]), Ok(()), "{side} m");
    }
}

/// The kernel takes a normal for a unit within 1e-9 and the checker within 1e-12 of its square.
#[test]
fn a_normal_that_is_nearly_a_unit_is_made_one() {
    let mut m = pierced(turned(30.0), 0.0).model();
    let stretch = |p: &mut orbit_base::num::Plane| {
        let by = 1.0 + 4.0e-10;
        p.n = p.n * by;
        p.d *= by;
    };
    let own = m.bodies.iter_mut().flat_map(|b| {
        b.skin
            .pieces
            .iter_mut()
            .for_each(|p| p.normal = p.normal * (1.0 + 4.0e-10));
        b.shell.iter_mut().chain(&mut b.cells)
    });
    let taken = m.claims.iter_mut().flat_map(|c| &mut c.removed);
    own.chain(taken)
        .flat_map(|c| &mut c.planes)
        .for_each(stretch);
    accepted("stretched normals", &m.prove(&[]));
}

#[test]
fn a_model_of_nothing_is_accepted() {
    let b = Kit::new(Frame::WORLD).prove();
    accepted("nothing", &b);
    assert!(b.evidence.is_empty());
}

#[test]
fn a_block_that_was_not_evaluated_is_refused() {
    let mut k = two(Frame::WORLD, 0.5);
    let lost = k.block("lost", "box");
    refused("no cells", &k.prove(), E1, Refuted, &["`lost`", "no cells"]);
    k.inst(lost).state = InstState::Blocked;
    refused("blocked", &k.prove(), E1, Refuted, &["`lost`", "blocked"]);
}

/// The same model gives the same bytes, whatever the order its blocks have their ids in.
#[test]
fn the_bundle_is_the_same_each_time() {
    for (_, f) in upright() {
        let k = pierced(f, 0.0);
        assert_eq!(k.prove(), k.prove());
        assert_eq!(k.model().prove(&[]), k.prove());
    }
}

// ---- metamorphic (12.7) ----

/// "Translating a whole model by a lattice vector, rotating it by 30 degrees in plan … changes no verdict": the sound and
/// the unsound ones above, moved.
#[test]
fn moving_a_model_changes_no_verdict() {
    type Build = fn(Frame) -> Kit;
    let models: [(Build, &[ObligationClass]); 7] = [
        (|f| two(f, 0.0), &[]),
        (|f| two(f, -0.01), &[C1]),
        (|f| stacked(f, 1.0), &[]),
        (|f| pierced(f, 0.0), &[]),
        (|f| pierced(f, 0.05), &[G5]),
        (|f| fused(f, true, 0.0), &[]),
        (|f| before(f, 0.5), &[L1]),
    ];
    for (n, (build, fails)) in models.iter().enumerate() {
        for (frame, f) in upright() {
            for by in [V3::ZERO, V3::new(4096.0, -2048.5, 0.0)] {
                let f = Frame {
                    origin: f.origin + by,
                    ..f
                };
                let found = failing(&build(f).prove());
                assert_eq!(found, *fails, "model {n}, {frame}, by {by:?}");
            }
        }
    }
}

/// "… or splitting one cell in two, changes no verdict."
#[test]
fn splitting_a_cell_changes_no_verdict() {
    for (frame, f) in upright() {
        for (gap, fails) in [(0.0, &[][..]), (-0.01, &[C1])] {
            let mut k = Kit::new(f);
            let halves = [
                cuboid(&f, [0.0, 1.0], [0.0, 0.6], [0.0, 1.0]),
                cuboid(&f, [0.0, 1.0], [0.6, 1.0], [0.0, 1.0]),
            ];
            k.solid("left", "box", halves.concat());
            let x = [1.0 + gap, 2.0];
            k.solid("right", "box", cuboid(&f, x, [0.25, 1.25], [0.0, 1.5]));
            assert_eq!(failing(&k.prove()), fails, "{gap}, {frame}");
        }
    }
}

// ---- many models ----

/// A slab on two posts at random places, some of which run through it, turned anyhow. Every overlap is claimed.
fn building(seed: u64) -> Kit {
    let mut d = Dice(seed);
    let mut f = turned(d.within(0.0, 360.0));
    if d.unit() < 0.2 {
        f = Frame::WORLD;
    }
    let mut k = Kit::new(f);
    let slab = slab(&mut k, [2.0, 2.25]);
    // In the L's two legs, on a grid that keeps the posts apart.
    let places = [(0.4, 0.4), (3.0, 0.4), (4.6, 1.2), (0.7, 3.4)];
    for (n, (x, y)) in places.into_iter().enumerate() {
        let (x, y) = (x + d.within(0.0, 0.5), y + d.within(0.0, 0.5));
        let (w, h) = (d.within(0.05, 0.6), d.within(0.05, 0.6));
        let through = d.unit() < 0.6;
        let top = if through { 3.0 } else { 2.0 };
        let (cells, passage) = shape(&f, [x, x + w], [y, y + h], [0.0, top]);
        let post = k.solid(&format!("post#{n}"), "column", cells);
        if through {
            k.claim(post, slab, VoidRole::Passage, passage);
            k.relate(RelationKind::Through, post, slab, 0.0);
        } else {
            k.relate(RelationKind::On, slab, post, 0.0);
        }
    }
    k
}

/// What the checker holds against the models with these numbers, which are all sound. "Undecided verdicts on kernel
/// output are counted; the target is zero" (12.7).
fn sweep(seeds: std::ops::Range<u64>) -> Vec<String> {
    let mut wrong = Vec::new();
    for seed in seeds {
        for fault in faults(&building(seed).prove()) {
            wrong.push(format!("model {seed}: {fault:?}"));
        }
    }
    wrong
}

#[test]
fn random_sound_models_are_accepted() {
    let wrong = sweep(0..60);
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
#[ignore = "a long run of the test above: cargo test --release -p orbit-app --test prove_geometry -- --ignored"]
fn many_random_sound_models_are_accepted() {
    let wrong = sweep(60..20_000);
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

/// Two boxes at random, each in a frame of its own. Whether they overlap, and by how much, is worked out here by trying
/// the axes of two boxes in exact form; the verdict has to agree outside the band between `TOL` and `T_SEP`.
#[test]
fn random_pairs_are_decided_as_the_axes_say() {
    let mut seen = [0usize; 3];
    for seed in 0..300 {
        let mut d = Dice(1_000_000 + seed);
        let mut lean = |z: f64| {
            let f = turned(d.within(0.0, 360.0));
            let (sin, cos) = d.within(-0.5, 0.5).sin_cos();
            Frame {
                origin: V3::new(d.within(-0.8, 0.8), d.within(-0.8, 0.8), z),
                x: f.x,
                y: f.y * cos + f.z * sin,
                z: f.z * cos - f.y * sin,
            }
        };
        let (f, g) = (lean(0.0), lean(0.7));
        let mut size = || [0; 3].map(|_| d.within(0.1, 0.8));
        let (a, b) = (size(), size());
        let axes = |f: &Frame| [f.x, f.y, f.z];
        // Both boxes are given by their middle and half sizes; the overlap along a unit direction is exact.
        let reach = |f: &Frame, s: &[f64; 3], n: V3| -> f64 {
            axes(f).iter().zip(s).map(|(x, h)| x.dot(n).abs() * h).sum()
        };
        let crosses = axes(&f)
            .into_iter()
            .flat_map(|u| axes(&g).map(|v| u.cross(v)));
        let between = g.origin - f.origin;
        let depth = (axes(&f).into_iter().chain(axes(&g)).chain(crosses))
            .filter_map(|n| n.normalized().filter(|_| n.length() > 1.0e-6))
            .map(|n| reach(&f, &a, n) + reach(&g, &b, n) - between.dot(n).abs())
            .fold(f64::INFINITY, f64::min);
        let mut k = Kit::new(Frame::WORLD);
        k.facts.ground = 100.0;
        for (name, f, s) in [("first", &f, &a), ("second", &g, &b)] {
            let span = |h: f64| [-h, h];
            k.solid(name, "box", cuboid(f, span(s[0]), span(s[1]), span(s[2])));
        }
        let b = k.prove();
        let c1 = check(&b)
            .verdicts
            .into_iter()
            .find(|v| v.0 == C1 && v.2 != Verdict::Proven);
        match c1.map(|v| v.2) {
            None => {
                assert!(depth < 80.0 * RES, "{seed}: {depth}");
                seen[0] += 1;
            }
            Some(Refuted) => {
                assert!(depth > 200.0 * RES, "{seed}: {depth}");
                seen[1] += 1;
            }
            // A sharp corner that enters a little has no room for the ball (erratum to 5.2).
            _ => {
                assert!(depth > 60.0 * RES && depth < 0.005, "{seed}: {depth}");
                seen[2] += 1;
            }
        }
    }
    assert!(seen[0] > 50 && seen[1] > 50 && seen[2] < 10, "{seen:?}");
}

/// 1,000 bricks in contact on all sides: the pair set stays near three for each brick and the time in the seconds.
#[test]
fn a_thousand_bricks_are_proved() {
    let f = turned(30.0);
    let mut k = Kit::new(f);
    let at = |i: usize| [i as f64 * 0.25, (i + 1) as f64 * 0.25];
    for (i, j, l) in (0..1000).map(|n| (n / 100, n / 10 % 10, n % 10)) {
        let cells = cuboid(&f, at(i), at(j), at(l));
        k.solid(&format!("brick#{i}{j}{l}"), "box", cells);
    }
    let b = k.prove();
    // Bricks that share a face: 3 × 9 × 10 × 10.
    assert_eq!(b.contacts.len(), 2700);
    accepted("bricks", &b);
}

#[test]
fn materials_without_a_name_are_still_told_apart() {
    let mut k = two(Frame::WORLD, 0.5);
    k.facts.materials.clear();
    let mut m = k.model();
    m.proof.cell_materials = vec![vec![MaterialId(1)], vec![]];
    let b = m.prove(&[]);
    let one = format!("{:032x}", 1);
    assert_eq!(b.materials, ["none".into(), one.as_str().into()]);
    assert_eq!(b.bodies[0].cells[0].material, 1);
    assert_eq!(b.bodies[1].cells[0].material, 0);
    accepted("nameless", &b);
}

/// The skin and the shell of what the prover writes are the model's own, piece for piece.
#[test]
fn nothing_is_left_out_of_a_body() {
    let m = pierced(turned(30.0), 0.0).model();
    let b = m.prove(&[]);
    for (body, row) in m.bodies.iter().zip(&b.bodies) {
        assert_eq!(body.shell.len(), row.shell.len());
        assert_eq!(body.cells.len(), row.cells.len());
        assert_eq!(body.skin.pieces.len(), row.skin.len());
        assert_eq!(body.skin.verts, row.skin_verts);
        for (c, r) in body.cells.iter().zip(&row.cells) {
            assert_eq!((&c.verts, c.parent), (&r.verts, r.parent));
        }
    }
    let g4 = check(&b).verdicts.into_iter().filter(|v| v.0 == G4);
    assert_eq!(g4.count(), m.bodies.len());
}

// ---- slivers and edges ----

/// A bar 50 mm deep and `high` that two posts cut through, half a millimetre apart. What stands between the two cuts is
/// thinner than `MIN_FEATURE` and has no neighbour to go to, so it is dropped.
fn nearly_touching(f: Frame, high: f64) -> Kit {
    let mut k = Kit::new(f);
    let bar = k.solid(
        "bar",
        "extrude",
        cuboid(&f, [0.0, 1.0], [0.0, 0.05], [0.0, high]),
    );
    for (name, x) in [("one", [0.2, 0.5]), ("two", [0.5005, 0.8])] {
        let (cells, passage) = shape(&f, x, [0.0, 0.05], [0.0, 1.0]);
        let post = k.solid(name, "column", cells);
        k.claim(post, bar, VoidRole::Passage, passage);
        k.relate(RelationKind::Through, post, bar, 0.0);
    }
    k
}

#[test]
fn a_dropped_sliver_is_accounted_for() {
    for (frame, f) in upright() {
        // 0.5 mm × 50 mm × 30 mm = 0.75 cm³, under the 1 cm³ a body may lose.
        let b = nearly_touching(f, 0.03).prove();
        assert_eq!(b.bodies[0].dropped.len(), 1, "{frame}");
        accepted(frame, &b);
        let narrowed = check(&b).narrowed;
        let sliver = narrowed.iter().find(|n| &*n.what == "sliver");
        let volume = sliver.expect("a row").volume;
        assert!((volume - 0.75e-6).abs() < 0.02e-6, "{frame}: {volume}");
        // 0.5 mm × 50 mm × 100 mm = 2.5 cm³.
        let b = nearly_touching(f, 0.1).prove();
        refused(frame, &b, G5, Refuted, &["dropped as slivers"]);
    }
}

/// Two boxes that share an edge and no face: nothing collides, and nothing is touched either.
#[test]
fn an_edge_is_no_contact() {
    for (frame, f) in upright() {
        let mut k = Kit::new(f);
        let unit = [0.0, 1.0];
        let first = k.solid("first", "box", cuboid(&f, unit, unit, unit));
        let second = k.solid("second", "box", cuboid(&f, [1.0, 2.0], [1.0, 2.0], unit));
        let b = k.prove();
        assert!(b.contacts.is_empty(), "{frame}: {:?}", b.contacts);
        accepted(frame, &b);
        k.relate(RelationKind::Against, second, first, 0.0);
        refused(frame, &k.prove(), C2, Refuted, &["less than 0.25 cm²"]);
    }
}

// ---- the list of obligations ----

/// Whatever class a block is of and whatever it states, no obligation the checker expects is missing, even when there is
/// nothing to show for it.
#[test]
fn the_list_of_obligations_is_the_checkers() {
    let facts: [&[(&str, &str)]; 6] = [
        &[],
        &[("motion", "hinged")],
        &[("motion", "none")],
        &[("enclosed", "true")],
        &[("enclosed", "false")],
        &[("tag", "exit"), ("tag", "egress")],
    ];
    let expect = |class, when: &[(&str, &str)]| orbit_base::class::Expect {
        class,
        when: (when.iter())
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect(),
    };
    let mut cases = 0;
    for class in orbit_base::class::class_table() {
        for stated in facts {
            for rules in ["irc", "none"] {
                for solid in [true, false] {
                    let mut k = Kit::new(Frame::WORLD);
                    let kind = KindRef::Defined(RecordId(5));
                    let row = KindRow {
                        name: "own".into(),
                        class: class.name.clone(),
                        physical: true,
                        may_be_empty: false,
                        roles: vec![],
                        // The second value of a fact stated twice counts as well.
                        expects: vec![
                            expect(L1, &[("tag", "egress")]),
                            expect(S1, &[]),
                            expect(ObligationClass::F1, &[("motion", "none")]),
                        ],
                    };
                    k.facts.kinds.insert(kind.clone(), row);
                    let id = k.block_of("it", kind, &class.name);
                    let known = &mut k.inst(id).facts;
                    known.rules = rules.into();
                    known.facts = (stated.iter())
                        .map(|(k, v)| ((*k).into(), (*v).into()))
                        .collect();
                    if solid {
                        let f = Frame::WORLD;
                        let cells = cuboid(&f, [0.0, 1.0], [0.0, 1.0], [0.0, 1.0]);
                        k.body(vec![piece(id, cells)]);
                    }
                    let what = format!("{}, {stated:?}, {rules}, {solid}", class.name);
                    nothing_missing(&what, &k.prove());
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 17 * 6 * 2 * 2);
}

#[track_caller]
fn nothing_missing(what: &str, b: &ProofBundle) {
    let bad = faults(b)
        .into_iter()
        .find(|(_, _, _, m)| m.contains("missing obligation") || m.contains("malformed bundle"));
    assert_eq!(bad, None, "{what}");
}

/// The same for a roof row, with a wall listed beneath it and one that only stands against it.
#[test]
fn a_roof_row_has_its_obligations_filed() {
    use ObligationClass::{F1, F2, F3};
    for (enclosed, fact) in [(true, None), (false, None), (false, Some("true"))] {
        let f = Frame::WORLD;
        let mut k = Kit::new(f);
        let wall = k.solid(
            "wall",
            "wall",
            cuboid(&f, [0.0, 4.0], [0.0, 0.2], [0.0, 3.0]),
        );
        let roof = k.solid(
            "roof",
            "roof",
            cuboid(&f, [0.0, 4.0], [0.0, 3.0], [3.0, 3.2]),
        );
        if let Some(v) = fact {
            k.inst(roof).facts.facts = vec![("enclosed".into(), v.into())];
        }
        let mut m = k.model();
        let v = orbit_base::num::V2::new;
        let square = vec![v(0.0, 0.0), v(4.0, 0.0), v(4.0, 3.0), v(0.0, 3.0)];
        m.roofs.push(RoofRow {
            body: 1,
            members: vec![roof],
            enclosed,
            footprints: vec![square.clone()],
            extended: vec![vec![square]],
            attic: None,
            edges: vec![RoofEdgeRow {
                member: 0,
                kind: EdgeKind::Eave,
                a: v(0.0, 0.0),
                b: v(4.0, 0.0),
                plate: 3.0,
                planes: None,
                over: vec![(0.0, 4.0, wall)],
                abuts: vec![],
            }],
        });
        let b = m.prove(&[]);
        nothing_missing("roof", &b);
        let filed = |c| b.evidence.iter().filter(|o| o.class == c).count();
        let closed = usize::from(enclosed || fact.is_some());
        assert_eq!([filed(F1), filed(F2), filed(F3)], [1, closed, 1]);
        // The wall's top, 4 m × 0.2 m, all of it under the roof.
        let bears = b.evidence.iter().find(|o| o.class == F3).expect("a row");
        let Evidence::Certificates(list) = &bears.evidence else {
            panic!("{bears:?}")
        };
        let [Certificate::Contact(rows)] = list.as_slice() else {
            panic!("{list:?}")
        };
        let sum: f64 = (rows.iter())
            .map(|r| &b.contacts[*r as usize])
            .map(|c| area(&c.polygon, c.plane.n))
            .sum();
        assert!((sum - 0.8).abs() < 1.0e-6, "{sum}");
    }
}

/// The budget of section 14 is 60,000 cells in 15 s, evaluation and checking included.
#[test]
#[ignore = "takes a while in a debug build: cargo test --release -p orbit-app --test prove_geometry -- --ignored"]
fn sixty_thousand_cells_are_proved() {
    let f = turned(30.0);
    let mut k = Kit::new(f);
    let span = |i: usize, w: f64| [i as f64 * w, (i + 1) as f64 * w];
    for storey in 0..60 {
        let cells = (0..1000)
            .flat_map(|n| cuboid(&f, span(n / 25, 0.5), span(n % 25, 0.5), span(storey, 0.2)));
        k.solid(&format!("course#{storey}"), "extrude", cells.collect());
    }
    let m = k.model();
    let start = std::time::Instant::now();
    let b = m.prove(&[]);
    let proved = start.elapsed();
    let accepted = check(&b).accepted;
    println!(
        "proved in {proved:?}, checked in {:?}",
        start.elapsed() - proved
    );
    assert!(accepted && proved.as_secs() < 15);
}

/// A bundle that issues drawings owes D1 and carries them.
#[test]
fn an_issued_sheet_is_in_the_bundle() {
    use orbit_base::draw::{Sheet, TitleBlock};
    let sheet = Sheet {
        name: "a1".into(),
        size: "A3".into(),
        size_mm: orbit_base::num::V2::new(420.0, 297.0),
        placed: vec![],
        tables: vec![],
        title: TitleBlock::default(),
        index: vec![],
    };
    let m = two(Frame::WORLD, 0.5).model();
    let b = m.prove(std::slice::from_ref(&sheet));
    assert_eq!(b.issued, [sheet]);
    let d1 = b.evidence.iter().filter(|o| o.class == ObligationClass::D1);
    assert_eq!(d1.count(), 1);
    nothing_missing("a sheet", &b);
}

/// `MIN_FEATURE` is about 1 mm, and a block of that size is as legal as a wall: its cell is tiled by itself wherever it is
/// (12.3 G5). The allowance of the tiling is a thin layer on the cell's surface, however small the cell.
#[test]
fn blocks_of_a_millimetre_and_more_are_accepted() {
    for (name, f) in upright() {
        for away in [0.0, 5000.0] {
            for side in [0.00102, 0.0015, 0.002, 0.003, 0.0033, 0.004] {
                // A contact of `A_MIN` is a square of 5 mm, so a crumb this small has nothing to stand on but the ground.
                let at = [away, away + side];
                let k = one(f, cuboid(&f, at, at, [0.0, side]));
                accepted(&format!("{side} m, {away} m away, {name}"), &k.prove());
            }
        }
    }
}

/// The same crumb with a piece gone is not accepted for being small.
#[test]
fn a_small_cell_that_lost_a_piece_is_refuted() {
    for side in [0.0025, 0.004] {
        let f = turned(30.0);
        let k = one(f, cuboid(&f, [0.0, side], [0.0, side], [0.0, side]));
        let mut m = k.model();
        let half = cuboid(&f, [0.0, side], [0.0, side], [0.0, side / 2.0]);
        let tag = m.bodies[0].cells[0].tag.clone();
        m.bodies[0].cells = vec![half[0].clone().stamped(&tag, 0)];
        let words = ["its pieces have"];
        refused(
            "half",
            &m.prove(&[]),
            ObligationClass::G5,
            Verdict::Refuted,
            &words,
        );
    }
}
