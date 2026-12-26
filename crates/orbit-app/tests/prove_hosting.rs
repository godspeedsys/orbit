//! H1 (12.3) from the prover to the checker, in the three forms of a host: a slab, a slope and a frame.

mod prove_kit;

use orbit_base::bundle::ObligationClass::{C2, F1, G5, H1, S1};
use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{Frame, Plane, TOL, V3};
use orbit_core::eval::Anchor;
use orbit_core::kernel::Cell;
use orbit_core::kinds::roof::shapes::{RoofShape, RoofSpec};
use orbit_core::kinds::roof::skylight::{place_skylight, FaceRect, InTheWay};
use orbit_core::kinds::AnchorClass;
use orbit_core::prove::hosting;
use prove_kit::build::*;
use prove_kit::*;

const LONG: f64 = 4.0;
const HIGH: f64 = 2.7;

/// What fills the hole in the wall.
#[derive(Clone)]
struct Case {
    kind: &'static str,
    /// the void on the face, along it and up it
    void: [Span; 2],
    /// how much the guest is smaller than its void on every side; negative when it is larger
    slack: f64,
}

/// 1.2 m by 1.2 m, 1 m from the wall's end and 0.9 m up.
fn window() -> Case {
    Case {
        kind: "window",
        void: [[1.0, 2.2], [0.9, 2.1]],
        slack: 0.0,
    }
}

struct Built {
    k: Kit,
    wall: InstId,
    guest: InstId,
}

/// A wall 4 m long, 2.7 m high and 200 mm thick with a guest in it.
fn wall_with(f: Frame, c: &Case) -> Built {
    let mut k = Kit::new(f);
    let wall = k.solid(
        "shell",
        "wall",
        cuboid(&f, [0., LONG], [0., THICK], [0., HIGH]),
    );
    let face = front_face(
        &k,
        wall,
        0.0,
        0.0,
        LONG,
        HostForm::Slab { thickness: THICK },
    );
    let [x, y] = c.void;
    let small = |s: Span| [s[0] + c.slack, s[1] - c.slack];
    let made = framed_pane(&face, small(x), small(y), [-0.15, -0.05], 0.05);
    let id = guest(&mut k, "front", c.kind, made);
    if c.kind == "door" {
        k.state(id, &[("motion", "none")]);
    }
    k.host(id, &face, VoidRole::Opening, vec![hole(&face, x, y, THICK)]);
    k.relate(RelationKind::In, id, wall, 0.0);
    Built { k, wall, guest: id }
}

fn row(b: &ProofBundle, guest: InstId, host: InstId) -> &Evidence {
    let row = b
        .evidence
        .iter()
        .find(|o| o.class == H1 && o.subjects == [guest, host]);
    &row.expect("a row").evidence
}

type Cover = Vec<(Surface, Vec<Vec<orbit_base::num::P3i>>)>;

fn cover(e: &Evidence) -> &Cover {
    match e {
        Evidence::Certificates(list) => match list.as_slice() {
            [Certificate::Cover(c)] => c,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

fn area(ring: &[orbit_base::num::P3i]) -> f64 {
    let at = |i: usize| ring[i % ring.len()].to_v3();
    let fan = (0..ring.len()).map(|i| (at(i) - at(0)).cross(at(i + 1) - at(0)));
    fan.fold(V3::ZERO, |s, v| s + v).length() / 2.0
}

#[test]
fn a_window_in_a_wall_is_accepted() {
    for (name, f) in upright() {
        let b = wall_with(f, &window());
        let p = b.k.prove();
        accepted(name, &p);
        // The hole, 1.44 m² on each side of the wall, was the claim's; and the ring round it is built: 50 mm at the
        // sides and at the top, 50 mm at the foot (the margins of a window, 2.3).
        let shown = cover(row(&p, b.guest, b.wall));
        let of = |skin: bool| -> f64 {
            let kind = |s: &Surface| matches!(s, Surface::Skin(..)) == skin;
            let own = shown.iter().filter(|(s, _)| kind(s));
            own.flat_map(|(_, rings)| rings).map(|r| area(r)).sum()
        };
        assert!((of(false) - 2.0 * 1.2 * 1.2).abs() < 1e-3, "{}", of(false));
        let ring = 1.3 * 1.3 - 1.2 * 1.2;
        assert!((of(true) - 2.0 * ring).abs() < 1e-3, "{}", of(true));
    }
}

/// The table of 12.3 for the slab form: where the void may be, by the margins of its class.
#[test]
fn a_void_keeps_the_margins_of_its_class() {
    let mm = 0.001;
    let door = |x: Span| ("door", [x, [0.0, 2.1]]);
    let window = |x: Span, y: Span| ("window", [x, y]);
    let cases = [
        ("a door on the floor", door([1., 1.9]), true),
        ("a door 50 mm from the end", door([0.05, 0.95]), true),
        ("a door 48 mm from the end", door([0.048, 0.948]), false),
        (
            "a door 48 mm under the top",
            ("door", [[1., 1.9], [0., HIGH - 48. * mm]]),
            false,
        ),
        (
            "a window 50 mm from each end",
            window([0.05, 3.95], [0.05, 2.65]),
            true,
        ),
        (
            "too near the left end",
            window([0.048, 1.], [1., 2.]),
            false,
        ),
        (
            "too near the right end",
            window([3., 3.952], [1., 2.]),
            false,
        ),
        ("too near the floor", window([1., 2.], [0.048, 2.]), false),
        ("too near the top", window([1., 2.], [1., 2.652]), false),
        (
            "a tenth of a millimetre too near",
            window([0.0495, 1.], [1., 2.]),
            false,
        ),
    ];
    for (what, (kind, void), sound) in cases {
        for (name, f) in upright() {
            let c = Case {
                kind,
                void,
                slack: 0.0,
            };
            let b = wall_with(f, &c);
            let p = b.k.prove();
            let what = format!("{what}, {name}");
            if sound {
                accepted(&what, &p);
                continue;
            }
            assert_eq!(failing(&p), [H1], "{what}");
            refused(
                &what,
                &p,
                H1,
                Verdict::Refuted,
                &["does not surround the void", "`shell`"],
            );
            // The point shown is outside the void and on the plane of a face, where there is no wall.
            let Evidence::Counterexample(Counterexample::Point(at)) = row(&p, b.guest, b.wall)
            else {
                panic!("{what}: {:?}", row(&p, b.guest, b.wall))
            };
            let at = f.local_point(*at);
            let on = at.y.abs() < TOL || (at.y - THICK).abs() < TOL;
            assert!(on, "{what}: {at:?}");
            let out = |v: f64, s: Span| v < s[0] || v > s[1];
            assert!(
                out(at.x, [0., LONG]) || out(at.z, [0., HIGH]),
                "{what}: {at:?}"
            );
        }
    }
}

/// The fault the task of this package names: the void leaves the wall altogether.
#[test]
fn a_window_that_leaves_its_wall_is_refuted() {
    for (name, f) in upright() {
        for x in [[3.5, 4.7], [-0.4, 0.8]] {
            let c = Case {
                void: [x, [0.9, 2.1]],
                ..window()
            };
            let b = wall_with(f, &c);
            let p = b.k.prove();
            refused(
                name,
                &p,
                H1,
                Verdict::Refuted,
                &["does not surround the void"],
            );
            let shown = row(&p, b.guest, b.wall);
            assert!(matches!(
                shown,
                Evidence::Counterexample(Counterexample::Point(_))
            ));
        }
    }
}

/// Clause 4: "every guest cell lies inside the void" and fills it, to 5 mm.
#[test]
fn a_guest_fits_its_void() {
    for (slack, sound, words) in [
        (0.002, false, ""),
        (0.010, false, "fill"),
        (-0.010, false, "reaches outside its void"),
        (0.0, true, ""),
    ] {
        let f = turned(30.0);
        let c = Case { slack, ..window() };
        let p = wall_with(f, &c).k.prove();
        if sound {
            accepted("a window that fits", &p);
        } else if words.is_empty() {
            // Loose in its hole: whole and surrounded all the same, but nothing carries it.
            assert_eq!(failing(&p), [C2, S1]);
        } else if words == "fill" {
            assert_eq!(failing(&p), [G5, C2, S1]);
            refused(
                "too narrow",
                &p,
                G5,
                Verdict::Refuted,
                &["does not fill its void"],
            );
        } else {
            refused("too wide", &p, H1, Verdict::Refuted, &[words]);
        }
    }
}

/// Two windows that share a part of the wall: the second finds a hole where it wanted wall.
#[test]
fn a_hole_somebody_else_made_is_not_the_guests() {
    for (name, f) in upright() {
        let Built { mut k, wall, .. } = wall_with(f, &window());
        let slab = HostForm::Slab { thickness: THICK };
        let face = front_face(&k, wall, 0.0, 0.0, LONG, slab);
        let (x, y) = ([2.0, 3.2], [0.9, 2.1]);
        let made = framed_pane(&face, x, y, [-0.15, -0.05], 0.05);
        let second = guest(&mut k, "second", "window", made);
        k.host(
            second,
            &face,
            VoidRole::Opening,
            vec![hole(&face, x, y, THICK)],
        );
        k.relate(RelationKind::In, second, wall, 0.0);
        let p = k.prove();
        // 200 mm of 1.2 m is gone already, 2400 cm².
        let words = ["the hole is not whole on the face of `shell`", "2400.0 cm²"];
        refused(name, &p, H1, Verdict::Refuted, &words);
        let Evidence::Counterexample(Counterexample::Point(at)) = row(&p, second, wall) else {
            panic!("a point")
        };
        let at = f.local_point(*at);
        assert!(
            at.x > 2.0 && at.x < 2.2 && at.z > 0.9 && at.z < 2.1,
            "{at:?}"
        );
    }
}

/// A niche ends inside its host, and only its face is asked for.
#[test]
fn a_niche_is_surrounded_on_its_face_only() {
    for (name, f) in upright() {
        for (deep, x, words) in [
            (0.1, [1.0, 2.0], None),
            (THICK, [1.0, 2.0], Some("deep in a host")),
            // "Those edges have zero margin": nothing is owed where a bare opening runs out of its wall.
            (0.1, [3.5, 4.2], None),
        ] {
            let mut k = Kit::new(f);
            let long = cuboid(&f, [0., LONG], [0., THICK], [0., HIGH]);
            let wall = k.solid("shell", "wall", long);
            let slab = HostForm::Slab { thickness: THICK };
            let face = front_face(&k, wall, 0.0, 0.0, LONG, slab);
            let niche = k.block("shelf", "opening");
            let taken = vec![hole(&face, x, [1.0, 1.5], deep)];
            k.host(niche, &face, VoidRole::Niche, taken);
            k.relate(RelationKind::In, niche, wall, 0.0);
            let p = k.prove();
            let Some(words) = words else {
                accepted(name, &p);
                for (_, rings) in cover(row(&p, niche, wall)) {
                    let on = |q: &orbit_base::num::P3i| f.local_point(q.to_v3()).y.abs() < TOL;
                    assert!(rings.iter().flatten().all(on), "{name}: only the front");
                }
                continue;
            };
            refused(name, &p, H1, Verdict::Refuted, &[words]);
        }
    }
}

/// A door whose threshold is let into the slab under the wall takes that by a `Support` claim, and is owed no wall below.
#[test]
fn a_door_may_go_on_through_the_floor_under_its_wall() {
    for (name, f) in upright() {
        let mut k = Kit::new(f);
        let slab = k.solid(
            "slab",
            "floor",
            cuboid(&f, [-1., 5.], [-1., 1.], [-0.25, 0.]),
        );
        k.rules.insert(
            slab,
            vec![orbit_core::kinds::RuleFact {
                rule: "floor.guard".into(),
                measured: Some(1.0),
            }],
        );
        k.facts.ground = -0.25;
        let wall = k.solid(
            "shell",
            "wall",
            cuboid(&f, [0., LONG], [0., THICK], [0., HIGH]),
        );
        let form = HostForm::Slab { thickness: THICK };
        let face = front_face(&k, wall, 0.0, 0.0, LONG, form);
        let (x, y) = ([1.0, 1.9], [-0.02, 2.1]);
        let made = framed_pane(&face, x, y, [-0.15, -0.05], 0.05);
        let door = guest(&mut k, "front", "door", made);
        k.state(door, &[("motion", "none")]);
        k.claim(
            door,
            slab,
            VoidRole::Support,
            vec![hole(&face, x, y, THICK)],
        );
        k.host(
            door,
            &face,
            VoidRole::Opening,
            vec![hole(&face, x, y, THICK)],
        );
        k.relate(RelationKind::In, door, wall, 0.0);
        k.relate(RelationKind::On, wall, slab, 0.0);
        accepted(name, &k.prove());
        // Without the claim the door stands in the slab.
        k.claims.remove(0);
        assert!(!failing(&k.prove()).is_empty(), "{name}");
    }
}

// ---- the framed form ----

const MULLION: f64 = 0.05;
const DEEP: f64 = 0.1;
const HEAD: f64 = 2.05;

/// What is wrong with a run of three bays with a door in the middle one.
#[derive(Clone, Copy, PartialEq)]
enum Bay {
    Sound,
    /// the post on the right of the door starts over its head
    NoMullion,
    /// nothing crosses the bay over the door
    NoRail,
    /// the void ends 100 mm before the post
    Short,
}

/// A glazing run 3 m long: posts on the bay lines, a rail at the foot, one over 2.05 m and one at the top, and panes.
fn run_with(f: Frame, bay: Bay) -> Built {
    let mut k = Kit::new(f);
    let run = k.block("ribbon", "glazing");
    let half = MULLION / 2.0;
    let (mut posts, mut rails, mut panes) = (vec![], vec![], vec![]);
    let y = [0., DEEP];
    for i in 0..4 {
        let from = if bay == Bay::NoMullion && i == 2 {
            HEAD
        } else {
            0.0
        };
        let i = f64::from(i);
        posts.extend(cuboid(&f, [i - half, i + half], y, [from, 2.4]));
    }
    for i in 0..3 {
        let x = [f64::from(i) + half, f64::from(i + 1) - half];
        let gone = bay == Bay::NoRail && i == 1;
        rails.extend(cuboid(&f, x, y, [0., 0.05]));
        if !gone {
            rails.extend(cuboid(&f, x, y, [HEAD, HEAD + 0.05]));
        }
        rails.extend(cuboid(&f, x, y, [2.35, 2.4]));
        let glass = [0.04, 0.06];
        let low = if gone { 2.35 } else { HEAD };
        panes.extend(cuboid(&f, x, glass, [0.05, low]));
        if !gone {
            panes.extend(cuboid(&f, x, glass, [HEAD + 0.05, 2.35]));
        }
    }
    let of = |role, cells: Vec<Cell>| Piece {
        role,
        ..piece(run, cells)
    };
    k.body(vec![
        of("mullion", posts),
        of("rail", rails),
        of("pane", panes),
    ]);
    let host = HostForm::Framed {
        bays: vec![0., 1., 2., 3.],
        depth: DEEP,
        mullion: MULLION,
    };
    let face = front_face(&k, run, 0.0, 0.0, 3.0, host);
    let right = if bay == Bay::Short { 1.875 } else { 2.0 - half };
    let (x, y) = ([1.0 + half, right], [0.0, HEAD]);
    let made = framed_pane(&face, x, y, [-DEEP, 0.0], 0.05);
    let door = guest(&mut k, "front", "door", made);
    k.state(door, &[("motion", "none")]);
    k.host(door, &face, VoidRole::Bay, vec![hole(&face, x, y, DEEP)]);
    k.relate(RelationKind::In, door, run, 0.0);
    Built {
        k,
        wall: run,
        guest: door,
    }
}

#[test]
fn a_door_in_a_bay_of_glazing_is_accepted() {
    for (name, f) in upright() {
        let b = run_with(f, Bay::Sound);
        let p = b.k.prove();
        accepted(name, &p);
        // Shown by the inner faces of the two posts and the underside of the rail, over the depth of the members.
        let shown = cover(row(&p, b.guest, b.wall));
        let total: f64 = shown.iter().flat_map(|(_, r)| r).map(|r| area(r)).sum();
        assert_eq!(shown.len(), 3);
        assert!((total - DEEP * (2.0 * HEAD + 0.95)).abs() < 1e-3, "{total}");
    }
}

#[test]
fn a_bay_without_its_frame_is_refuted() {
    for (name, f) in upright() {
        for (bay, words, shown) in [
            (Bay::NoMullion, "no mullion stands beside the void", true),
            (Bay::NoRail, "no rail crosses the bay above the void", true),
            (Bay::Short, "does not run from mullion to mullion", false),
        ] {
            let b = run_with(f, bay);
            let p = b.k.prove();
            refused(name, &p, H1, Verdict::Refuted, &[words]);
            if shown {
                let missing = Counterexample::Missing(vec![b.wall]);
                let e = row(&p, b.guest, b.wall);
                assert_eq!(*e, Evidence::Counterexample(missing), "{name}: {words}");
            }
        }
    }
}

// ---- the sloped form ----

/// A gable house with a skylight 780 by 980 mm in its first slope, whose lower edge is `v` up from the wall line.
fn skylit(f: Frame, v: f64) -> (Built, bool) {
    let mut k = Kit::new(f);
    let spec = RoofSpec {
        ridge_dir: Some(v2(1.0, 0.0)),
        ..RoofSpec::new(RoofShape::Gable)
    };
    let plan = [(0., 0.), (8., 0.), (8., 5.), (0., 5.)];
    let h = house(&mut k, &plan, HIGH, spec, |_, cells| cells);
    let plane = h
        .layout
        .faces
        .iter()
        .find(|r| r.edge == Some(0))
        .expect("a slope");
    let rect = FaceRect {
        u: 3.0,
        v,
        width: 0.78,
        height: 0.98,
    };
    let placed = place_skylight(&h.layout, plane, &rect, &InTheWay::default()).is_ok();
    let face = hosting::face_row(&Anchor {
        name: "south".into(),
        class: AnchorClass::Face,
        owner: h.roof,
        frame: plane.frame,
        extent: v2(8.0, 3.0),
        host: hosting::sloped(&h.layout.parts[plane.part as usize], plane),
    });
    let (x, y) = ([3.0, 3.78], [v, v + 0.98]);
    let made = framed_pane(&face, x, y, [-0.25, 0.05], 0.05);
    let light = guest(&mut k, "light", "skylight", made);
    k.host(
        light,
        &face,
        VoidRole::Opening,
        vec![hole(&face, x, y, 0.25)],
    );
    k.relate(RelationKind::In, light, h.roof, 0.0);
    let built = Built {
        k,
        wall: h.roof,
        guest: light,
    };
    (built, placed)
}

/// The slope from the wall line to the ridge is 2.5 m in plan at 9 in 12, and the top is 250 mm out along the normal, so it
/// is 3.125 m long on the underside. On the top it ends 250 mm × 9/12 sooner, counted from the same foot.
#[test]
fn a_skylight_in_a_slope_is_accepted() {
    for (name, f) in upright() {
        let (b, placed) = skylit(f, 1.0);
        assert!(placed);
        let p = b.k.prove();
        accepted(name, &p);
        // F1 counts the hole as claimed.
        assert!(p.evidence.iter().any(|o| o.class == F1));
        let shown = cover(row(&p, b.guest, b.wall));
        let gone = shown
            .iter()
            .filter(|(s, _)| !matches!(s, Surface::Skin(..)));
        let gone: f64 = gone.flat_map(|(_, r)| r).map(|r| area(r)).sum();
        assert!((gone - 2.0 * 0.78 * 0.98).abs() < 1e-3, "{gone}");
    }
}

/// The solver of the roof and the checker agree on how near a skylight may come to the ridge: 100 mm (6.8).
#[test]
fn a_skylight_by_the_ridge_is_refuted_as_its_layout_says() {
    let f = turned(30.0);
    let mut sound = 0;
    for i in 0..20 {
        let v = 1.0 + 0.0637 * f64::from(i);
        let (b, placed) = skylit(f, v);
        let p = b.k.prove();
        assert_eq!(
            !failing(&p).contains(&H1),
            placed,
            "at {v}: {:?}",
            faults(&p)
        );
        sound += u32::from(placed);
    }
    assert!((3..20).contains(&sound), "{sound}");
}

/// "The shaft never lands on a wall head."
#[test]
fn a_skylight_over_a_wall_is_refuted() {
    for (name, f) in upright() {
        let p = skylit(f, 0.15).0.k.prove();
        refused(
            name,
            &p,
            H1,
            Verdict::Refuted,
            &["carried on 100 mm below the roof, meets `shell`"],
        );
    }
}

/// "The underside lags by T·s": with a vertical shaft in place of one square to the slope.
#[test]
fn the_row_of_a_slope_says_how_far_it_leans() {
    let (b, _) = skylit(turned(30.0), 1.0);
    let row = b.k.facts.faces.values().next().expect("a row");
    let HostForm::Sloped { thickness, lean } = &row.host else {
        panic!("{:?}", row.host)
    };
    assert!((thickness - 0.25).abs() < 1e-9 && (lean - 0.25 * 0.75).abs() < 1e-9);
    // x along the eave, y up the slope, z out of the roof.
    let f = &row.frame;
    assert!(f.x.z.abs() < 1e-9 && f.y.z > 0.0 && (f.z.z - 0.8).abs() < 1e-9);
    assert!((f.x.cross(f.y) - f.z).length() < 1e-9);
}

// ---- what is stated is not taken on trust ----

#[test]
fn a_false_cover_is_found_out() {
    let b = wall_with(turned(30.0), &window());
    let good = b.k.prove();
    type Change = fn(&mut Cover);
    let spoil: [(&str, Change); 4] = [
        ("a piece beside its surface", |c| {
            c[0].1[0][0].0[2] += 1 << 21
        }),
        ("a piece turned over", |c| c[0].1[0].reverse()),
        ("a piece off the plane", |c| {
            c[0].1[0].iter_mut().for_each(|p| p.0[1] += 1 << 12);
        }),
        ("a piece of two corners", |c| c[0].1[0].truncate(2)),
    ];
    for (what, change) in spoil {
        let mut p = good.clone();
        for o in p.evidence.iter_mut().filter(|o| o.class == H1) {
            if let Evidence::Certificates(list) = &mut o.evidence {
                if let [Certificate::Cover(c)] = list.as_mut_slice() {
                    change(c);
                }
            }
        }
        refused(what, &p, H1, Verdict::Undecided, &[]);
    }
}

/// A claim whose region is wider than the hole that was cut for it.
#[test]
fn a_hole_smaller_than_its_claim_is_refuted() {
    let b = wall_with(turned(30.0), &window());
    let mut m = b.k.model();
    let side: &mut Plane = &mut m.claims[0].claim.region[0].planes[1];
    side.d += 0.02;
    let p = m.prove(&[]);
    refused(
        "a hole",
        &p,
        H1,
        Verdict::Refuted,
        &["the hole is not whole"],
    );
    // The window does not fill the wider void either (12.7, "widen a window's void 20 mm beyond its frame").
    assert_eq!(failing(&p), [G5, H1]);
    let words = ["`front` does not fill its void", "along the right edge"];
    refused("a hole", &p, G5, Verdict::Refuted, &words);
}

/// Random windows in random walls: H1 holds when 50 mm is left on every side, and otherwise not.
#[test]
fn random_windows_hold_or_not_by_their_margins() {
    let mut dice = Dice(3);
    let (mut held, mut fell) = (0, 0);
    for i in 0..80 {
        let f = turned(dice.within(0.0, 360.0));
        let span = |dice: &mut Dice, end: f64| {
            let from = dice.within(0.0, 0.4);
            [from, dice.within(end - 0.4, end)]
        };
        let void = [span(&mut dice, LONG), span(&mut dice, HIGH)];
        let least = [void[0][0], LONG - void[0][1], void[1][0], HIGH - void[1][1]];
        let least = least.into_iter().fold(1.0, f64::min);
        // Within the rounding of the lattice either answer is right.
        if (least - 0.05).abs() < 1e-3 {
            continue;
        }
        let p = wall_with(f, &Case { void, ..window() }).k.prove();
        if least > 0.05 {
            accepted(&format!("{i}: {void:?}"), &p);
            held += 1;
        } else {
            assert!(failing(&p).contains(&H1), "{i}: {void:?}");
            fell += 1;
        }
    }
    assert!(held > 10 && fell > 10, "{held} and {fell}");
}

// ---- voids without a margin ----

/// The pieces of the bundle's covers that are no polygon: fewer than three corners apart, or no area.
fn degenerate(b: &ProofBundle) -> usize {
    let covers = b.evidence.iter().filter_map(|o| match &o.evidence {
        Evidence::Certificates(list) => Some(list),
        _ => None,
    });
    let rows = covers.flatten().filter_map(|c| match c {
        Certificate::Cover(rows) => Some(rows),
        _ => None,
    });
    let pieces = rows.flatten().flat_map(|(_, pieces)| pieces);
    let flat = |p: &&Vec<orbit_base::num::P3i>| {
        let corners: std::collections::BTreeSet<_> = p.iter().collect();
        corners.len() < 3 || area(p) <= 1.0e-9
    };
    pieces.filter(flat).count()
}

/// An `opening` has no margins (4.4), so no ring is owed round it and none is stated: a piece of a cover is a polygon or it
/// is left out. The first two are openings whose ring came out as one point several times over.
#[test]
fn an_opening_states_no_piece_of_its_empty_ring() {
    let rect = |x: Span, y: Span| vec![(x[0], y[0]), (x[1], y[0]), (x[1], y[1]), (x[0], y[1])];
    let slope = 3.0f64.sqrt();
    // Round a circle of 600 mm, 1.4 m up.
    let triangle = vec![
        (2.0 - 0.6 * slope, 0.8),
        (2.0 + 0.6 * slope, 0.8),
        (2.0, 2.6),
    ];
    let cases = [
        (mirrored(turned(30.0)), rect([1.0, 2.0], [0.8, 1.75])),
        (Frame::WORLD, triangle),
        // The whole height of the wall, and the whole of it.
        (turned(30.0), rect([1.0, 2.0], [0.0, HIGH])),
        (mirrored(turned(30.0)), rect([0.0, LONG], [0.0, HIGH])),
    ];
    for (f, profile) in cases {
        let mut k = Kit::new(f);
        let host = HostForm::Slab { thickness: THICK };
        let cells = cuboid(&f, [0., LONG], [0., THICK], [0., HIGH]);
        let wall = k.solid("shell", "wall", cells);
        let face = front_face(&k, wall, 0.0, 0.0, LONG, host);
        let id = k.block("hole", "opening");
        let void = prism(&face.frame, &path(&profile, &[]), [-THICK, 0.0]);
        let planes = void[0].planes.clone();
        let region = orbit_core::kernel::ConvexRegion { planes };
        k.host(id, &face, VoidRole::Opening, vec![region]);
        let b = k.prove();
        assert_eq!(degenerate(&b), 0, "{profile:?}");
        // Nothing of the skin is stated, and the whole hole is.
        let shown = cover(row(&b, id, wall));
        assert!(shown.iter().all(|(s, _)| !matches!(s, Surface::Skin(..))));
        let hole: f64 = shown.iter().flat_map(|(_, r)| r).map(|r| area(r)).sum();
        let next = profile.iter().cycle().skip(1);
        let twice = profile.iter().zip(next).map(|(p, q)| p.0 * q.1 - q.0 * p.1);
        assert!((hole - twice.sum::<f64>()).abs() < 1e-3, "{hole}");
        // Of a wall that is all opening nothing is left to stand.
        if hole < 2.0 * LONG * HIGH - 1.0 {
            accepted(&format!("{profile:?}"), &b);
        }
    }
}

/// A sweep of guests with every combination of margins, in upright, mirrored and turned frames: a bare opening has none, a
/// door has none at its foot, on the floor or above it, and a window has them all round.
#[test]
fn random_guests_with_and_without_margins_are_accepted() {
    let mut dice = Dice(2024);
    for i in 0..400 {
        let f = turned([0.0, 30.0, 45.0, dice.within(0.0, 360.0)][i / 3 % 4]);
        let f = if i % 2 == 0 { mirrored(f) } else { f };
        // At multiples of 50 mm as people draw them, and anywhere.
        let round = i % 5 != 0;
        let mut at = |lo: f64, hi: f64| {
            let v = dice.within(lo, hi);
            if round {
                (v * 20.0).round() / 20.0
            } else {
                v
            }
        };
        let (x, y) = (at(0.1, 2.5), at(0.1, 1.2));
        let void = [[x, x + at(0.3, 1.2)], [y, y + at(0.3, 1.2)]];
        let kind = ["opening", "door", "window"][i % 3];
        let b = match kind {
            "opening" => {
                let mut k = Kit::new(f);
                let host = HostForm::Slab { thickness: THICK };
                let cells = cuboid(&f, [0., LONG], [0., THICK], [0., HIGH]);
                let wall = k.solid("shell", "wall", cells);
                let face = front_face(&k, wall, 0.0, 0.0, LONG, host);
                let id = k.block("hole", "opening");
                let void = hole(&face, void[0], void[1], THICK);
                k.host(id, &face, VoidRole::Opening, vec![void]);
                k.prove()
            }
            _ => {
                let slack = 0.0;
                wall_with(f, &Case { kind, void, slack }).k.prove()
            }
        };
        accepted(&format!("{i}: {kind} {void:?}"), &b);
        assert_eq!(degenerate(&b), 0, "{i}: {kind} {void:?}");
    }
}

/// 12.7: "a skylight across a valley (refuted)". Its ring is on two planes, and the hole goes through both.
#[test]
fn a_skylight_across_a_valley_is_refuted() {
    // The wing is 4 m wide, so its ridge meets the slope of the main roof 2 m up from the inner corner at (4, 5), and the
    // valley runs in plan from there to (2, 3).
    let ell = [
        (0., 0.),
        (12., 0.),
        (12., 5.),
        (4., 5.),
        (4., 10.),
        (0., 10.),
    ];
    for (name, f) in upright() {
        for (middle, sound) in [((8.0, 3.9), true), ((3.0, 4.0), false)] {
            let mut k = Kit::new(f);
            let spec = RoofSpec::new(RoofShape::Gable);
            let h = house(&mut k, &ell, HIGH, spec, |_, cells| cells);
            let north = |n: V3| n.dot(f.y) > 0.5;
            let plane = h.layout.faces.iter().find(|r| north(r.plane.n));
            let plane = plane.expect("a slope");
            // The middle of the skylight on that plane.
            let p = f.point(V3::new(middle.0, middle.1, 0.0));
            let n = plane.plane.n;
            let up = -plane.plane.distance(p) / n.z;
            let q = plane.frame.local_point(p + V3::Z * up);
            let (x, y) = ([q.x - 0.39, q.x + 0.39], [q.y - 0.49, q.y + 0.49]);
            let face = hosting::face_row(&Anchor {
                name: "north".into(),
                class: AnchorClass::Face,
                owner: h.roof,
                frame: plane.frame,
                extent: v2(12.0, 3.0),
                host: hosting::sloped(&h.layout.parts[plane.part as usize], plane),
            });
            let made = framed_pane(&face, x, y, [-0.25, 0.05], 0.05);
            let light = guest(&mut k, "light", "skylight", made);
            let void = hole(&face, x, y, 0.25);
            k.host(light, &face, VoidRole::Opening, vec![void]);
            k.relate(RelationKind::In, light, h.roof, 0.0);
            let b = k.prove();
            if sound {
                accepted(name, &b);
            } else {
                refused(name, &b, H1, Verdict::Refuted, &[]);
            }
        }
    }
}
