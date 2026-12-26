//! Parapets on floors and flat roofs (4.7, 8.2): along free edges and along listed ones, their corners, gaps and joints.
//! Every test runs on the plan as drawn and turned 30 degrees.

mod wall_util;

use orbit_core::diag::codes;
use orbit_core::eval::Anchor;
use orbit_core::kernel::{check, skin, Cell, Region2, Skin, SkinPiece, Solid};
use orbit_core::kinds::opening::{Host, OpeningSpec, Refusal, Span};
use orbit_core::kinds::wall::joints::{JoinClass, Jointed, Junctions};
use orbit_core::kinds::wall::members::{seg_tops, PathMember, WallSide};
use orbit_core::kinds::wall::parapet::{Parapet, ParapetSpec, RimEdge, RimEdges};
use orbit_core::kinds::wall::{wall_solid, WallShape};
use orbit_core::kinds::{EdgeRun, PlanRole};
use orbit_core::value::{FacePos, Path2};
use orbit_core::{Frame, Plane, V2, V3};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use wall_util::openings::guest_id;
use wall_util::solids::*;
use wall_util::*;

const T: f64 = 0.15;
const H: f64 = 0.9;
const TOP: f64 = 3.0;

fn turned_path(p: &Path2, degrees: f64) -> Path2 {
    let turn = |pts: &[V2]| pts.iter().map(|p| turned(*p, degrees)).collect();
    Path2 {
        pts: turn(&p.pts),
        holes: p.holes.iter().map(|h| turn(h)).collect(),
        ..p.clone()
    }
}

fn run(edge: u32, from: f64, to: f64, name: &str) -> EdgeRun {
    EdgeRun {
        edge,
        from,
        to,
        name: name.into(),
    }
}

/// The slab under the parapets: 6 by 4 m, its edges south, east, north, west.
fn tray() -> Path2 {
    rect(6.0, 4.0)
}

/// All of a rectangle's edges.
fn all_round(w: f64, d: f64) -> Vec<EdgeRun> {
    vec![
        run(0, 0.0, w, "south"),
        run(1, 0.0, d, "east"),
        run(2, 0.0, w, "north"),
        run(3, 0.0, d, "west"),
    ]
}

fn on<'a>(outline: &'a Path2, degrees: f64, edges: RimEdges<'a>) -> ParapetSpec<'a> {
    let axis = turned(v(1.0, 0.0), degrees);
    ParapetSpec {
        frame: Frame {
            x: axis.with_z(0.0),
            y: axis.perp().with_z(0.0),
            ..Frame::WORLD
        },
        ..ParapetSpec::on(inst(0), outline, TOP, edges)
    }
}

/// The solid of a parapet beside walls, which have the indices from 1.
fn solid(p: &Parapet, walls: &[(Wall, f64)]) -> Vec<Cell> {
    let members: Vec<PathMember> = walls
        .iter()
        .enumerate()
        .map(|(i, (w, deg))| w.turned(*deg).member(i + 1))
        .collect();
    let mut all = vec![Jointed {
        member: &p.run.member,
        class: JoinClass::Parapet,
        tops: seg_tops(&p.run.member, |_| 0.0),
        built: None,
        ends: [None, None],
    }];
    all.extend(walls.iter().zip(&members).map(|((w, _), m)| Jointed {
        member: &m.member,
        class: w.class,
        tops: seg_tops(&m.member, |_| w.top),
        built: None,
        ends: [None, None],
    }));
    let joints = Junctions::new(&all).joints(0);
    let out = wall_solid(&WallShape {
        member: &p.run.member,
        joints: &joints,
        tops: &seg_tops(&p.run.member, |_| 0.0),
        cover: &[],
        outside: None,
        inside: None,
    });
    assert!(out.dropped.is_empty());
    let cells: Vec<Cell> = out.cells().cloned().collect();
    check_cells(&cells);
    assert!(cells
        .iter()
        .all(|c| &*c.tag.role == "core" || c.tag.role.is_empty()));
    cells
}

fn each_way(outline: &Path2, runs: &[EdgeRun], test: impl Fn(&Parapet, &Path2, f64)) {
    for degrees in [0.0, 30.0] {
        let outline = turned_path(outline, degrees);
        let p = Parapet::new(&on(&outline, degrees, RimEdges::Free(runs))).unwrap();
        test(&p, &outline, degrees);
    }
}

fn names(p: &Parapet) -> Vec<String> {
    let n = p.run.member.segs.len();
    (0..n).map(|i| p.run.edge_name(i).to_string()).collect()
}

fn plan_of(cells: &[Cell], z: f64) -> Region2 {
    let cells = cells.to_vec();
    Solid { cells }.section(&Plane::through(V3::Z * z, V3::Z))
}

// ---- Free edges ----

#[test]
fn a_parapet_round_a_rectangle_is_a_closed_ring() {
    each_way(&tray(), &all_round(6.0, 4.0), |p, outline, _| {
        assert_eq!(names(p), ["south", "east", "north", "west"]);
        close(p.length(), 20.0);
        assert_eq!(p.run.member.role, PlanRole::Bounds);
        let cells = solid(p, &[]);
        assert_eq!(cells.len(), 4);
        // Its outer face is over the slab's edge, and the ring is 150 mm wide.
        within(volume(&cells), (6.0 * 4.0 - 5.7 * 3.7) * H, 1e-5);
        let slab = Region2::from_path(outline).unwrap();
        assert!(plan_of(&cells, 3.5).subtract(&slab).area() < 1e-5);
        for c in &cells {
            within(c.aabb().min.z, TOP, 1e-5);
            within(c.aabb().max.z, TOP + H, 1e-5);
        }
    });
}

#[test]
fn a_parapet_with_one_gap_in_its_free_edges() {
    // Something stands on the west edge, which runs from the north, between 1.5 and 2.7 m.
    let mut runs = all_round(6.0, 4.0);
    runs[3] = run(3, 0.0, 1.5, "west_1");
    runs.push(run(3, 2.7, 4.0, "west_2"));
    each_way(&tray(), &runs, |p, _, degrees| {
        // One path from the gap round to the gap.
        assert_eq!(names(p), ["west_2", "south", "east", "north", "west_1"]);
        close(p.length(), 20.0 - 1.2);
        let cells = solid(p, &[]);
        let ring = 6.0 * 4.0 - 5.7 * 3.7;
        within(volume(&cells), (ring - 1.2 * T) * H, 1e-5);
        let plan = plan_of(&cells, 3.5);
        let at = |x: f64, y: f64| plan.contains(turned(v(x, y), degrees));
        for (y, there) in [
            (3.0, true),
            (2.51, true),
            (2.49, false),
            (1.31, false),
            (1.29, true),
        ] {
            assert_eq!(at(0.075, y), there, "{y}");
        }
        // Its ends are square, and each run has a face of its own name; `west` alone is both.
        let face = |n: &str| p.run.find_face(n);
        assert_eq!(face("west_1").unwrap().seg, 4);
        assert_eq!(face("west_2").unwrap().seg, 0);
        let miss = face("west").unwrap_err();
        assert!(miss.several);
        assert_eq!(miss.fits, ["west_2".into(), "west_1".into()]);
    });
}

#[test]
fn a_face_is_known_by_the_label_of_its_edge_and_looks_out() {
    each_way(&tray(), &all_round(6.0, 4.0), |p, _, degrees| {
        for (name, out, length) in [
            ("south", (0.0, -1.0), 6.0),
            ("east", (1.0, 0.0), 4.0),
            ("north", (0.0, 1.0), 6.0),
            ("west", (-1.0, 0.0), 4.0),
        ] {
            let id = p.run.find_face(name).unwrap();
            assert_eq!(id.side, WallSide::Right);
            let a = p.run.face_anchor(id, TOP + H).unwrap();
            same_point(a.frame.z.xy(), turned(v(out.0, out.1), degrees));
            close(a.frame.origin.z, TOP);
            close(a.extent.x, length);
            close(a.extent.y, H);
        }
    });
    // Without labels a compass word means an outer face, though the path is open.
    let bare = path(&[(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)], true, &[]);
    let two = [run(0, 0.0, 6.0, "e0"), run(1, 0.0, 4.0, "e1")];
    each_way(&bare, &two, |p, _, _| {
        assert_eq!(p.run.find_face("south").unwrap().seg, 0);
        assert_eq!(p.run.find_face("east").unwrap().seg, 1);
        assert!(p.run.find_face("north").is_err());
        assert!(p.run.find_face("west").is_err());
    });
}

#[test]
fn free_edges_that_do_not_meet_are_runs_of_one_parapet() {
    let runs = [run(0, 0.0, 6.0, "south"), run(2, 1.0, 4.0, "north")];
    each_way(&tray(), &runs, |p, _, _| {
        assert_eq!(names(p), ["south", "north"]);
        let cells = solid(p, &[]);
        assert_eq!(cells.len(), 2);
        within(volume(&cells), (6.0 + 3.0) * T * H, 1e-5);
    });
}

#[test]
fn two_edges_that_meet_at_the_first_corner_of_the_outline_are_mitred() {
    // West ends where south begins, though south is the first edge and west the last.
    let runs = [run(0, 0.0, 6.0, "south"), run(3, 0.0, 4.0, "west")];
    each_way(&tray(), &runs, |p, _, _| {
        assert_eq!(names(p), ["west", "south"]);
        let cells = solid(p, &[]);
        within(volume(&cells), (10.0 - T) * T * H, 1e-5);
    });
}

#[test]
fn a_free_part_too_short_for_the_parapet_is_left_out() {
    let runs = [
        run(0, 0.0, 6.0, "south"),
        run(2, 0.0, 0.1, "north_1"),
        run(2, 3.0, 3.16, "north_2"),
    ];
    each_way(&tray(), &runs, |p, _, _| {
        assert_eq!(names(p), ["south", "north_2"]);
        assert_eq!(p.left_out, [runs[1].clone()]);
    });
    // A whole edge that short is a part of the outline's shape.
    let cut = path(
        &[(0.0, 0.0), (5.9, 0.0), (6.0, 0.1), (6.0, 4.0), (0.0, 4.0)],
        true,
        &["south", "corner", "east", "north", "west"],
    );
    let c = 0.1 * 2f64.sqrt();
    let runs = [
        run(0, 0.0, 5.9, "south"),
        run(1, 0.0, c, "corner"),
        run(2, 0.0, 3.9, "east"),
    ];
    each_way(&cut, &runs, |p, _, _| {
        assert_eq!(names(p), ["south", "corner", "east"]);
        solid(p, &[]);
    });
}

#[test]
fn a_parapet_round_a_hole_stands_on_the_slab() {
    // Edges 4 to 7 are those of the hole, 2 by 1 m, which runs clockwise.
    let mut outline = tray();
    outline.holes = vec![vec![v(2.0, 1.0), v(2.0, 2.0), v(4.0, 2.0), v(4.0, 1.0)]];
    let runs = [
        run(4, 0.0, 1.0, "e4"),
        run(5, 0.0, 2.0, "e5"),
        run(6, 0.0, 1.0, "e6"),
        run(7, 0.0, 2.0, "e7"),
    ];
    each_way(&outline, &runs, |p, outline, degrees| {
        let cells = solid(p, &[]);
        within(volume(&cells), (2.3 * 1.3 - 2.0) * H, 1e-5);
        let slab = Region2::from_path(outline).unwrap();
        assert!(plan_of(&cells, 3.5).subtract(&slab).area() < 1e-5);
        // The outside is the side of the hole: the west side of it looks east.
        let west = p.run.face_anchor(p.run.find_face("e4").unwrap(), TOP + H);
        same_point(west.unwrap().frame.z.xy(), turned(v(1.0, 0.0), degrees));
    });
}

#[test]
fn runs_that_stop_short_of_a_corner_keep_off_one_another() {
    // Something stands on the corner itself: 40 mm of the south edge and 90 mm of the west one are taken. The south run
    // keeps its place, and the west one ends where the south one's strip does, 150 mm from the corner.
    let runs = [run(0, 0.04, 6.0, "south"), run(3, 0.0, 3.91, "west")];
    each_way(&tray(), &runs, |p, _, degrees| {
        assert_eq!(names(p), ["south", "west"]);
        let segs = &p.run.member.segs;
        same_point(segs[0].a, turned(v(0.04, 0.0), degrees));
        same_point(segs[1].b, turned(v(0.0, T), degrees));
        let cells = solid(p, &[]);
        within(volume(&cells), (5.96 + 3.85) * T * H, 1e-5);
    });
}

#[test]
fn listed_edges_that_run_into_one_another_are_refused() {
    // The part of the west edge ends 50 mm from the corner, inside the strip of the south one.
    let part = path(&[(0.0, 4.0), (0.0, 0.05)], false, &["west"]);
    let e = listed(&[RimEdge::Label("south"), RimEdge::Path(&part)]).unwrap_err();
    assert_eq!(e.code, codes::E_PATH);
    // And so are two opposite edges of a slab that is not as wide as both.
    let narrow = rect(6.0, 0.25);
    let list = [RimEdge::Label("south"), RimEdge::Label("north")];
    let e = Parapet::new(&on(&narrow, 0.0, RimEdges::Listed(&list))).unwrap_err();
    assert_eq!(e.code, codes::E_PATH);
    assert!(e.message.contains("150.0 mm"), "{}", e.message);
}

// ---- Listed edges ----

fn listed(list: &[RimEdge]) -> Result<Parapet, Refusal> {
    Parapet::new(&on(&tray(), 0.0, RimEdges::Listed(list)))
}

#[test]
fn listed_edges_are_whole_edges_in_the_order_of_the_outline() {
    // Model C: `edges: [west, south, east]`, 850 mm high and 180 mm thick.
    use RimEdge::Label;
    let list = [Label("west"), Label("south"), Label("east")];
    for degrees in [0.0, 30.0] {
        let outline = turned_path(&tray(), degrees);
        let spec = ParapetSpec {
            height: 0.85,
            thickness: 0.18,
            ..on(&outline, degrees, RimEdges::Listed(&list))
        };
        let p = Parapet::new(&spec).unwrap();
        assert_eq!(names(&p), ["west", "south", "east"]);
        // Two corners are shared: each takes one square of 180 mm off the sum of the lengths.
        let plan = (14.0 - 2.0 * 0.18) * 0.18;
        within(volume(&solid(&p, &[])), plan * 0.85, 1e-5);
    }
}

#[test]
fn a_part_of_an_edge_is_listed_as_a_path() {
    // `outline.edge(south, from: 0, to: 2m)` goes on from the west edge.
    let part = path(&[(0.0, 0.0), (2.0, 0.0)], false, &["south"]);
    let p = listed(&[RimEdge::Path(&part), RimEdge::Label("west")]).unwrap();
    assert_eq!(names(&p), ["west", "south"]);
    within(volume(&solid(&p, &[])), (6.0 - T) * T * H, 1e-5);
}

#[test]
fn what_cannot_be_a_parapet_is_refused() {
    use RimEdge::{Label, Path};
    let code = |list: &[RimEdge]| listed(list).unwrap_err().code;
    let e = listed(&[Label("front")]).unwrap_err();
    assert_eq!(e.code, codes::E_ANCHOR);
    assert!(
        e.message.contains("`south`, `east`, `north`, `west`"),
        "{}",
        e.message
    );
    assert_eq!(code(&[]), codes::E_PATH);
    let part = path(&[(1.0, 0.0), (2.0, 0.0)], false, &[]);
    assert_eq!(code(&[Label("south"), Path(&part)]), codes::E_PATH);
    let outline = tray();
    let refuse = |spec: ParapetSpec| Parapet::new(&spec).unwrap_err().code;
    let runs = all_round(6.0, 4.0);
    let base = on(&outline, 0.0, RimEdges::Free(&runs));
    assert_eq!(
        refuse(ParapetSpec {
            height: 0.0,
            ..base
        }),
        codes::E_RANGE
    );
    assert_eq!(
        refuse(ParapetSpec {
            thickness: 0.0,
            ..base
        }),
        codes::E_THIN
    );
    // Two metres from either side leave nothing of a slab four metres deep.
    assert_eq!(
        refuse(ParapetSpec {
            thickness: 2.0,
            ..base
        }),
        codes::E_PATH
    );
    let none = on(&outline, 0.0, RimEdges::Free(&[]));
    assert_eq!(refuse(none), codes::E_PATH);
}

// ---- With what is round it ----

#[test]
fn a_parapet_and_its_slab_are_one_body() {
    each_way(&tray(), &all_round(6.0, 4.0), |p, outline, _| {
        let slab = Solid::prism(outline, TOP - 0.3, TOP).unwrap();
        let mut body = solid(p, &[]);
        body.extend(slab.cells);
        check_cells(&body);
        // No face is left between the two: the skin is that of a tray.
        let skin = skin(&body).unwrap();
        let area: f64 = skin.pieces.iter().map(|p| piece_area(&skin, p)).sum();
        let sides = 2.0 * 10.0 * (0.3 + H) + 2.0 * (5.7 + 3.7) * H;
        within(area, 2.0 * 24.0 + sides, 1e-4);
    });
}

fn piece_area(skin: &Skin, p: &SkinPiece) -> f64 {
    let at = |i: &u32| skin.verts[*i as usize].to_v3();
    let ring: Vec<V3> = p.ring.iter().map(at).collect();
    let next = ring.iter().cycle().skip(1);
    let twice = ring
        .iter()
        .zip(next)
        .fold(V3::ZERO, |s, (a, b)| s + (*a - ring[0]).cross(*b - ring[0]));
    twice.length() / 2.0
}

#[test]
fn a_gap_for_steps_is_an_opening_of_full_height() {
    each_way(&tray(), &all_round(6.0, 4.0), |p, _, _| {
        let id = p.run.find_face("west").unwrap();
        let face: Anchor = p.run.face_anchor(id, TOP + H).unwrap();
        let cells = solid(p, &[]);
        let host = Host {
            face: &face,
            reversed: false,
            mirrored: false,
            floor: TOP,
            built: &cells,
            voids: &[],
            joined: &[],
        };
        let spec = OpeningSpec {
            at: &FacePos::At(1.0),
            width: Span::Length(1.2),
            height: Span::Full,
            sill: None,
            profile: None,
            depth: None,
        };
        let void = spec.void(&host, guest_id(0)).unwrap();
        host.admit(&void, "opening").unwrap();
        let done = cut(&cells, &[void]);
        within(volume(&done.removed[0]), 1.2 * T * H, 1e-5);
    });
}

#[test]
fn a_parapet_butts_what_rises_past_its_ends() {
    // A tall wall 200 mm thick stands across both ends of the south edge, its middle on the slab's corners.
    let across = |x: f64| wall(&[(x, -1.0), (x, 1.0)], 0.2).from_to(0.0, 6.0);
    let runs = [run(0, 0.0, 6.0, "south")];
    each_way(&tray(), &runs, |p, _, degrees| {
        let cells = solid(p, &[(across(0.0), degrees), (across(6.0), degrees)]);
        within(volume(&cells), 5.8 * T * H, 1e-5);
    });
    // One that ends under the slab changes nothing.
    let low = |x: f64| wall(&[(x, -1.0), (x, 1.0)], 0.2).from_to(0.0, TOP);
    each_way(&tray(), &runs, |p, _, degrees| {
        let cells = solid(p, &[(low(0.0), degrees), (low(6.0), degrees)]);
        within(volume(&cells), 6.0 * T * H, 1e-5);
    });
}

// ---- Any outline ----

fn cases(n: u32) -> ProptestConfig {
    let set: Option<u32> = std::env::var("ORBIT_WALL_CASES")
        .ok()
        .and_then(|n| n.parse().ok());
    ProptestConfig {
        cases: set.unwrap_or(n),
        rng_seed: set.map_or(RngSeed::Fixed(47), |_| RngSeed::Random),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(cases(60))]

    /// A convex outline with any parts of its edges free: the parapet lies on the slab, over the free parts and no others,
    /// and its corners are neither open nor doubled.
    #[test]
    fn free_parts_of_any_outline(
        n in 3usize..9,
        r in 2.0..6.0f64,
        t in 0.05..0.3f64,
        parts in prop::collection::vec((0.0..1.0f64, 0.0..1.0f64, any::<bool>()), 9),
        degrees in 0.0..360.0f64,
    ) {
        let at = |i: usize| {
            let a = (i as f64) * std::f64::consts::TAU / n as f64;
            (r * a.cos(), r * a.sin())
        };
        let points: Vec<(f64, f64)> = (0..n).map(at).collect();
        let outline = turned_path(&path(&points, true, &[]), degrees);
        let side = 2.0 * r * (std::f64::consts::PI / n as f64).sin();
        let mut runs = Vec::new();
        for i in 0..n {
            let (a, b, whole) = parts[i];
            let (from, to) = if whole { (0.0, side) } else { (a.min(b) * side, a.max(b) * side) };
            runs.push(run(i as u32, from, to, &format!("e{i}")));
        }
        let spec = ParapetSpec { thickness: t, ..on(&outline, degrees, RimEdges::Free(&runs)) };
        let Ok(p) = Parapet::new(&spec) else {
            // Only when every part was too short once it was clear of the corners.
            prop_assert!(runs.iter().all(|r| r.to - r.from < 5.0 * t));
            return Ok(());
        };
        let cells = solid(&p, &[]);
        check::k2(&cells).unwrap();
        let slab = Region2::from_path(&outline).unwrap();
        let plan = plan_of(&cells, TOP + 0.5);
        // At the 60 degrees of a triangle a square end that reaches the corner alone goes over the other edge.
        let over = if n == 3 { 3.0 * t * t / 60f64.to_radians().tan() } else { 0.0 };
        prop_assert!(plan.subtract(&slab).area() < 1e-4 + over);
        // A corner that two runs reach takes a kite of t squared by the tangent of half the turn off their length.
        let kite = t * t * (std::f64::consts::PI / n as f64).tan();
        let segs = &p.run.member.segs;
        let meets = |a: V2| segs.iter().filter(|s| (s.b - a).length() < 1e-6).count();
        let corners = segs.iter().map(|s| meets(s.a)).sum::<usize>() as f64;
        // An end that stops less than 10 mm short of another run is brought up to it (4.6 rule 1, `T_SNAP`).
        let snapped = n as f64 * 0.01 * t;
        let more = plan.area() - (p.length() * t - corners * kite);
        prop_assert!(more > -1e-4 && more < snapped + 1e-4, "{}", more);
        prop_assert!(p.left_out.iter().all(|r| r.to - r.from < 5.0 * t));
        prop_assert_eq!(p.left_out.len() + p.run.member.segs.len(), n);
    }
}
