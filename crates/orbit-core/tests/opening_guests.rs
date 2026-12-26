//! What doors, windows and skylights build in their voids (8.2), how a leaf swings (12.3 L1), and that all of it sits in the
//! wall without touching what it should not.

mod wall_util;

use orbit_core::diag::codes;
use orbit_core::kernel::{check, separate, skin, Cell, Separation};
use orbit_core::kinds::opening::*;
use orbit_core::kinds::ClearanceKind;
use orbit_core::value::FacePos;
use orbit_core::{Frame, TOL, V2, V3};
use wall_util::openings::*;
use wall_util::solids::*;
use wall_util::*;

const WINDOW: [f64; 4] = [0.05; 4];
const DOOR: [f64; 4] = [0.05, 0.05, 0.0, 0.05];

struct Set {
    void: Void,
    guest: Guest,
    body: Vec<Cell>,
}

/// Lays something in the middle of each face of a free wall, as drawn and turned 30 degrees, and checks what every hosted
/// block owes: its host is whole round it, it fills its void, it stands in it, and is in nothing's way.
fn on_both_faces(
    margins: [f64; 4],
    lay: impl Fn(&Host) -> Result<Void, Refusal>,
    build: impl Fn(&Void) -> Result<Guest, Refusal>,
    test: impl Fn(&Set),
) {
    built_both_ways(&[wall(&[(1.0, 2.0), (6.0, 2.0)], 0.2)], &[], |b| {
        for face in ["right", "left"] {
            let side = Wallside::new(b, 0, face);
            let void = side.lay(&[], "guest", &lay).unwrap();
            let guest = build(&void).unwrap();
            let body = cut(&side.cells, &[void.clone()]).body;
            surrounded(&void, &body, margins);
            fills(&void, &guest, margins);
            sits(&void, &guest, &body);
            for p in &guest.parts {
                let want = match &*p.role {
                    "leaf" => LEAF,
                    "glass" => GLASS,
                    _ => FRAME,
                };
                assert_eq!(p.material, want);
            }
            test(&Set { void, guest, body });
        }
    });
}

fn door(spec: DoorSpec, test: impl Fn(&Set)) {
    on_both_faces(
        DOOR,
        |h| spec.void(h, guest_id(0)),
        |v| spec.build(v, &materials()),
        test,
    );
}

fn window(spec: WindowSpec, test: impl Fn(&Set)) {
    on_both_faces(
        WINDOW,
        |h| spec.void(h, guest_id(0)),
        |v| spec.build(v, &materials()),
        test,
    );
}

fn sum(cells: &[Cell]) -> f64 {
    cells.iter().map(Cell::volume).sum()
}

// ---- Windows ----

#[test]
fn a_fixed_window_is_a_frame_round_a_pane() {
    window(WindowSpec::at(&FacePos::Center), |s| {
        let (frame, glass) = (role(&s.guest, "frame"), role(&s.guest, "glass"));
        assert_eq!((s.guest.parts.len(), frame.len(), glass.len()), (2, 4, 1));
        // 100 mm deep in the middle of 200 mm: 1.2² less 1.08², and a pane of 24 mm in it.
        within(sum(frame), (1.44 - 1.08 * 1.08) * 0.1, 1e-5);
        within(sum(glass), 1.08 * 1.08 * 0.024, 1e-5);
        same_box(
            local(&s.void, &glass[0]),
            [[1.96, 3.04], [0.96, 2.04], [-0.112, -0.088]],
        );
        for f in frame {
            let [_, _, z] = local(&s.void, f);
            within(z[0], -0.15, TOL);
            within(z[1], -0.05, TOL);
        }
        // From in front, frame and pane together close the void.
        assert!(s.guest.swing.is_none() && s.guest.clear_width.is_none());
    });
}

#[test]
fn glass_is_inside_the_frame_in_every_style() {
    let at = FacePos::Center;
    for (style, panes, bars) in [
        (WindowStyle::Fixed, 1, 4),
        (WindowStyle::Casement, 1, 8),
        (WindowStyle::DoubleHung, 2, 12),
        (WindowStyle::Slider, 2, 12),
    ] {
        let spec = WindowSpec {
            style,
            ..WindowSpec::at(&at)
        };
        window(spec, |s| {
            let (frame, glass) = (role(&s.guest, "frame"), role(&s.guest, "glass"));
            assert_eq!((glass.len(), frame.len()), (panes, bars), "{style:?}");
            for g in glass {
                let [u, v, z] = local(&s.void, g);
                assert!(u[0] > s.void.u[0] + 0.05 && u[1] < s.void.u[1] - 0.05);
                assert!(v[0] > s.void.v[0] + 0.05 && v[1] < s.void.v[1] - 0.05);
                assert!(z[0] > -0.15 && z[1] < -0.05);
                // Held on all four edges: a hair beyond each there is frame.
                let (mu, mv, mz) = (
                    (u[0] + u[1]) / 2.0,
                    (v[0] + v[1]) / 2.0,
                    (z[0] + z[1]) / 2.0,
                );
                let e = 1e-3;
                for (a, b) in [
                    (u[0] - e, mv),
                    (u[1] + e, mv),
                    (mu, v[0] - e),
                    (mu, v[1] + e),
                ] {
                    let p = s.void.frame.point(V3::new(a, b, mz));
                    assert!(frame.iter().any(|f| inside(f, p)), "{style:?}: free edge");
                }
            }
            // No way through between the sashes.
            for i in 0..40 {
                let t = 0.97 + f64::from(i) * 0.0265;
                for (a, b) in [(1.0 + t, 1.31), (2.13, t)] {
                    let through = |c: &Cell| {
                        let [u, v, _] = local(&s.void, c);
                        u[0] <= a && a <= u[1] && v[0] <= b && b <= v[1]
                    };
                    assert!(
                        guest_cells(&s.guest).iter().any(through),
                        "{style:?}: a gap at {a}, {b}"
                    );
                }
            }
        });
    }
}

#[test]
fn a_window_in_a_thin_wall_is_as_deep_as_the_wall() {
    let at = FacePos::Center;
    let b = build(&[wall(&[(0.0, 0.0), (4.0, 0.0)], 0.06)], &[], 30.0);
    let side = Wallside::new(&b, 0, "right");
    let spec = WindowSpec::at(&at);
    let void = side
        .lay(&[], "window", |h| spec.void(h, guest_id(0)))
        .unwrap();
    let guest = spec.build(&void, &materials()).unwrap();
    for f in role(&guest, "frame") {
        let [_, _, z] = local(&void, f);
        within(z[0], -0.06, TOL);
        within(z[1], 0.0, TOL);
    }
    let [_, _, z] = local(&void, &role(&guest, "glass")[0]);
    within(z[1] - z[0], 0.02, TOL);
}

#[test]
fn a_window_with_a_sill_and_a_casing() {
    let at = FacePos::Center;
    let spec = WindowSpec {
        trim: Trim {
            sill: Some(0.05),
            casing: Some(0.07),
            threshold: None,
        },
        ..WindowSpec::at(&at)
    };
    window(spec, |s| {
        // Two pieces of sill, the frame, three boards in front and four behind.
        let frame = role(&s.guest, "frame");
        assert_eq!(frame.len(), 2 + 4 + 3 + 4);
        same_box(
            local(&s.void, &frame[0]),
            [[1.9, 3.1], [0.9, 0.93], [-0.2, 0.0]],
        );
        // The sill has horns as wide as the casing that stands on it.
        same_box(
            local(&s.void, &frame[1]),
            [[1.83, 3.17], [0.9, 0.93], [0.0, 0.05]],
        );
        let boards = &frame[6..];
        for b in boards {
            let [u, v, z] = local(&s.void, b);
            assert!(z[0] > -TOL || z[1] < -0.2 + TOL, "on the wall, not in it");
            let beside =
                u[1] < 1.9 + TOL || u[0] > 3.1 - TOL || v[0] > 2.1 - TOL || v[1] < 0.9 + TOL;
            assert!(beside, "not over the glass");
        }
    });
}

#[test]
fn a_window_too_small_for_its_frame_is_refused() {
    let at = FacePos::Center;
    let spec = WindowSpec {
        width: 0.12,
        ..WindowSpec::at(&at)
    };
    let b = build(&[wall(&[(0.0, 0.0), (4.0, 0.0)], 0.2)], &[], 0.0);
    let side = Wallside::new(&b, 0, "right");
    let void = side
        .lay(&[], "window", |h| spec.void(h, guest_id(0)))
        .unwrap();
    let e = spec.build(&void, &materials()).unwrap_err();
    assert_eq!(e.code, codes::E_THIN);
    assert!(
        e.message.contains("window") && e.message.contains("glass"),
        "{e}"
    );
}

// ---- Doors ----

#[test]
fn a_single_door_is_a_frame_a_stop_and_a_leaf_in_the_face_it_swings_to() {
    let at = FacePos::Center;
    for (swing, leaf_z, stop_z) in [
        (Swing::In, [-0.2, -0.16], [-0.16, 0.0]),
        (Swing::Out, [-0.04, 0.0], [-0.2, -0.04]),
    ] {
        for (hinge, stop_u) in [(Hinge::Left, [2.938, 2.95]), (Hinge::Right, [2.05, 2.062])] {
            let spec = DoorSpec {
                swing,
                hinge,
                ..DoorSpec::at(&at)
            };
            door(spec, |s| {
                let (frame, leaf) = (role(&s.guest, "frame"), role(&s.guest, "leaf"));
                assert_eq!((frame.len(), leaf.len()), (4, 1));
                same_box(local(&s.void, &leaf[0]), [[2.05, 2.95], [0.0, 2.1], leaf_z]);
                same_box(local(&s.void, &frame[3]), [stop_u, [0.0, 2.1], stop_z]);
                // 848 mm for the default door: from the hinge jamb to the stop, less the leaf that stands open.
                close(s.guest.clear_width.unwrap(), 0.848);
                let jambs = frame.iter().filter_map(|f| {
                    let [u, v, _] = local(&s.void, f);
                    (v[0] < 1.05 && v[1] > 1.05).then_some(u)
                });
                let (l, r): (Vec<_>, Vec<_>) = jambs.partition(|u| u[0] + u[1] < 5.0);
                let left = l.iter().map(|u| u[1]).fold(0.0, f64::max);
                let right = r.iter().map(|u| u[0]).fold(9.0, f64::min);
                within(right - left - 0.04, 0.848, 2.0 * TOL);
            });
        }
    }
}

/// The rules the checker holds a swing zone to (12.3 L1), written again.
#[track_caller]
fn swings(s: &Set, spec: &DoorSpec) {
    let zone = s.guest.swing.as_ref().expect("a zone");
    let ClearanceKind::Swing { hinge, angle } = zone.kind else {
        panic!("{:?}", zone.kind)
    };
    close(angle, std::f64::consts::FRAC_PI_2);
    let leaf = &role(&s.guest, "leaf")[0];
    let [u, v, z] = local(&s.void, leaf);
    let at = s.void.frame.local_point(hinge.with_z(0.0));
    let along = match spec.hinge {
        Hinge::Left => {
            within(at.x, u[0], TOL);
            1.0
        }
        Hinge::Right => {
            within(at.x, u[1], TOL);
            -1.0
        }
    };
    let side = match spec.swing {
        Swing::Out => {
            within(at.z, z[1], TOL);
            1.0
        }
        Swing::In => {
            within(at.z, z[0], TOL);
            -1.0
        }
    };
    // The leaf at every angle up to the right one lies in the wedges.
    let reach = spec.width.hypot(spec.leaf_thickness);
    let up = (v[0] + v[1]) / 2.0;
    let free = |a: f64, b: f64| {
        let p = V3::new(at.x + along * a, up, at.z + side * b);
        let p = s.void.frame.point(p);
        zone.cells
            .iter()
            .any(|c| c.sides().all(|(_, s)| s.distance(p) <= 1e-6))
    };
    for i in 0..=90 {
        let turn = f64::from(i).to_radians();
        for r in [0.01, 0.5, reach] {
            assert!(
                free(r * turn.cos(), r * turn.sin()),
                "not swept at {i} degrees, {r}"
            );
        }
    }
    for c in &zone.cells {
        check::k1(c).unwrap();
        let [_, h, d] = local(&s.void, c);
        within(h[0], v[0], TOL);
        within(h[1], v[1], TOL);
        assert_eq!(c.verts.len(), 6);
        // None goes behind the face the door swings from.
        assert!(if side > 0.0 {
            d[0] >= at.z - TOL
        } else {
            d[1] <= at.z + TOL
        });
        // One corner on the axis, and the outer side no nearer to it than the leaf reaches.
        let plan = plan_points(&s.void, c);
        let far: Vec<V2> = plan
            .iter()
            .copied()
            .filter(|p| (*p - V2::new(at.x, at.z)).length() > 1e-3)
            .collect();
        assert_eq!(far.len(), 4, "two corners stand on the axis");
        let outer = c
            .sides()
            .filter(|(_, p)| p.n.z.abs() < 0.5)
            .map(|(_, p)| p.distance(hinge.with_z(s.void.frame.origin.z + up)))
            .fold(f64::INFINITY, f64::min);
        assert!(-outer >= reach - TOL && -outer < reach + 1e-4, "{outer}");
    }
    check::k2(&zone.cells).unwrap();
    // Nothing of the host or of the door itself stands in it.
    for z in &zone.cells {
        for c in s.body.iter().chain(&guest_cells(&s.guest)) {
            assert!(matches!(separate(z, c), Separation::Apart(_)));
        }
    }
}

#[test]
fn the_leaf_swings_through_a_right_angle_clear_of_everything() {
    let at = FacePos::Center;
    for swing in [Swing::In, Swing::Out] {
        for hinge in [Hinge::Left, Hinge::Right] {
            for trim in [
                Trim::default(),
                Trim {
                    casing: Some(0.07),
                    threshold: Some(0.02),
                    sill: None,
                },
            ] {
                let spec = DoorSpec {
                    swing,
                    hinge,
                    trim,
                    ..DoorSpec::at(&at)
                };
                door(spec, |s| swings(s, &spec));
            }
        }
    }
}

/// Seen from the face it is placed in, `in` is away from the viewer: into the house from outside, out of it from inside.
#[test]
fn swing_in_leads_away_from_the_viewer() {
    let at = FacePos::Center;
    built_both_ways(&[along(rect(8.0, 6.0), 0.2)], &[], |b| {
        for (face, swing, indoors) in [
            ("south", Swing::In, true),
            ("south", Swing::Out, false),
            ("south.inside", Swing::In, false),
            ("south.inside", Swing::Out, true),
        ] {
            let spec = DoorSpec {
                swing,
                ..DoorSpec::at(&at)
            };
            let side = Wallside::new(b, 0, face);
            let void = side
                .lay(&[], "door", |h| spec.void(h, guest_id(0)))
                .unwrap();
            let zone = spec.build(&void, &materials()).unwrap().swing.unwrap();
            let y: Vec<f64> = zone
                .cells
                .iter()
                .flat_map(|c| b.corners(c))
                .map(|p| p.y)
                .collect();
            let in_house = y.iter().all(|y| *y > 0.2 - 1e-4);
            let in_street = y.iter().all(|y| *y < 1e-4);
            assert_eq!(
                (in_house, in_street),
                (indoors, !indoors),
                "{face} {swing:?}"
            );
        }
    });
}

#[test]
fn a_threshold_and_a_casing_belong_to_the_frame() {
    let at = FacePos::Center;
    let spec = DoorSpec {
        trim: Trim {
            casing: Some(0.07),
            threshold: Some(0.02),
            sill: None,
        },
        ..DoorSpec::at(&at)
    };
    door(spec, |s| {
        let frame = role(&s.guest, "frame");
        // Jambs, head, threshold and stop, and three boards on each face.
        assert_eq!(frame.len(), 5 + 6);
        same_box(
            local(&s.void, &frame[3]),
            [[2.05, 2.95], [0.0, 0.02], [-0.2, 0.0]],
        );
        let [_, up, _] = local(&s.void, &role(&s.guest, "leaf")[0]);
        within(up[0], 0.02, TOL);
        for b in &frame[5..] {
            let [_, _, z] = local(&s.void, b);
            assert!(z[0] > -TOL || z[1] < -0.2 + TOL, "on the wall, not in it");
        }
    });
    let cased = DoorSpec {
        style: DoorStyle::Cased,
        ..spec
    };
    door(cased, |s| assert_eq!(role(&s.guest, "frame").len(), 4 + 6));
}

#[test]
fn an_overhead_door_is_a_leaf_of_panels_that_does_not_swing() {
    // Model B: 9 ft by 7 ft.
    let at = FacePos::Center;
    let spec = DoorSpec {
        width: 9.0 * 0.3048,
        tall: Tall::Height(7.0 * 0.3048),
        style: DoorStyle::Overhead,
        ..DoorSpec::at(&at)
    };
    door(spec, |s| {
        let leaf = role(&s.guest, "leaf");
        // 2.134 m makes four panels, with a groove between each two.
        assert_eq!(leaf.len(), 4 + 3);
        assert_eq!(role(&s.guest, "frame").len(), 3);
        assert!(s.guest.swing.is_none());
        close(s.guest.clear_width.unwrap(), 2.7432);
        let ups: Vec<[f64; 2]> = leaf.iter().map(|c| local(&s.void, c)[1]).collect();
        within(ups[0][0], 0.0, TOL);
        within(ups[6][1], 2.1336, TOL);
        for w in ups.windows(2) {
            within(w[1][0], w[0][1], TOL);
        }
        // The grooves are there to be seen: the skin has more upright planes on the front than one.
        let skin = skin(leaf).unwrap();
        let z = |p: &orbit_core::kernel::SkinPiece| {
            let v = skin.verts[p.ring[0] as usize].to_v3();
            (p.normal.dot(s.void.frame.z) > 0.9).then(|| s.void.frame.local_point(v).z)
        };
        let set_back = skin
            .pieces
            .iter()
            .filter_map(z)
            .filter(|z| *z < -0.165)
            .count();
        assert!(set_back >= 3);
    });
}

#[test]
fn a_cased_opening_is_its_frame_and_nothing_else() {
    let at = FacePos::Center;
    let spec = DoorSpec {
        style: DoorStyle::Cased,
        ..DoorSpec::at(&at)
    };
    door(spec, |s| {
        assert_eq!((s.guest.parts.len(), role(&s.guest, "frame").len()), (1, 3));
        assert!(s.guest.swing.is_none());
        close(s.guest.clear_width.unwrap(), 0.9);
        within(
            sum(role(&s.guest, "frame")),
            (1.02 * 2.16 - 0.9 * 2.1) * 0.2,
            1e-5,
        );
    });
}

#[test]
fn doors_that_cannot_be_built() {
    let at = FacePos::Center;
    let b = build(&[wall(&[(0.0, 0.0), (8.0, 0.0)], 0.05)], &[], 0.0);
    let side = Wallside::new(&b, 0, "right");
    let lay = |spec: &DoorSpec| side.lay(&[], "door", |h| spec.void(h, guest_id(0)));
    for width in [0.49, 6.01, f64::NAN] {
        let spec = DoorSpec {
            width,
            ..DoorSpec::at(&at)
        };
        assert_eq!(lay(&spec).unwrap_err().code, codes::E_RANGE);
    }
    for width in [0.5, 6.0] {
        let spec = DoorSpec {
            width,
            ..DoorSpec::at(&at)
        };
        // A leaf of 40 mm leaves 10 mm for the stop in a wall of 50.
        let void = lay(&spec).unwrap();
        spec.build(&void, &materials()).unwrap();
    }
    for style in [DoorStyle::Single, DoorStyle::Overhead] {
        let thick = DoorSpec {
            leaf_thickness: 0.06,
            style,
            ..DoorSpec::at(&at)
        };
        let e = thick
            .build(&lay(&thick).unwrap(), &materials())
            .unwrap_err();
        assert_eq!(e.code, codes::E_THIN);
    }
}

#[test]
fn the_edges_of_a_void_are_anchors() {
    let at = FacePos::Center;
    door(DoorSpec::at(&at), |s| {
        for (name, v) in [("threshold", s.void.v[0]), ("head_edge", s.void.v[1])] {
            let e = s.void.edge(name, v);
            assert_eq!(&*e.name, name);
            assert_eq!(e.owner, guest_id(0));
            let Frame { origin, x, .. } = e.frame;
            let end = s.void.frame.local_point(origin + x * e.extent.x);
            within(end.x, 3.01, 1e-9);
            within(end.y, v, 1e-9);
            within(end.z, 0.0, 1e-9);
        }
    });
}

/// The wider the leaf, the further the polygon round its arc goes past the latch.
#[test]
fn a_casing_keeps_clear_of_a_leaf_of_any_width() {
    let at = FacePos::Center;
    for width in [0.5, 2.0, 4.0] {
        for swing in [Swing::In, Swing::Out] {
            let spec = DoorSpec {
                width,
                swing,
                trim: Trim {
                    casing: Some(0.07),
                    ..Trim::default()
                },
                ..DoorSpec::at(&at)
            };
            door(spec, |s| swings(s, &spec));
        }
    }
}
