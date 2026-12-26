//! Hosted blocks and wings in a mirrored group (4.2 rule 3): what is built in the copy is the reflection of the original,
//! the block written the same in both.

mod wall_util;

use std::sync::Arc;

use orbit_core::kernel::Cell;
use orbit_core::kinds::opening::*;
use orbit_core::kinds::wall::members::FaceId;
use orbit_core::kinds::wall::wing::WingSpec;
use orbit_core::kinds::ClearanceKind;
use orbit_core::value::{FacePos, Path2};
use orbit_core::{RES, V2, V3};
use wall_util::frames::glass;
use wall_util::openings::*;
use wall_util::solids::*;
use wall_util::*;

/// What `mirror: x` makes of a path (4.2 rule 2): reflected across x = 0 and reversed, "so its outside is still on the
/// right of travel, and labels stay with their edges".
fn mirrored(p: &Path2) -> Path2 {
    let mut out = p.clone();
    out.pts = p.pts.iter().rev().map(|q| v(-q.x, q.y)).collect();
    let edges = if p.closed {
        p.pts.len()
    } else {
        p.pts.len() - 1
    };
    out.labels[..edges].reverse();
    if p.closed {
        // The edge from the last point to the first stays the last: of a, b, c, d reversed the first edge is that of c.
        out.labels.rotate_left(1);
    }
    out
}

fn image(w: &Wall) -> Wall {
    Wall {
        path: mirrored(&w.path),
        ..w.clone()
    }
}

fn flip(p: V3) -> V3 {
    V3::new(-p.x, p.y, p.z)
}

/// The corners of a cell in an order that does not depend on how it was made.
fn corners(c: &Cell, map: impl Fn(V3) -> V3) -> Vec<V3> {
    c.verts.iter().map(|p| map(p.to_v3())).collect()
}

/// Every cell of one list has its reflection in the other, corner by corner to within the lattice.
#[track_caller]
fn reflected(a: &[Cell], b: &[Cell]) {
    assert_eq!(a.len(), b.len());
    let same = |a: &Cell, b: &Cell| {
        let (a, b) = (corners(a, flip), corners(b, |p| p));
        let near = |p: &V3, of: &[V3]| of.iter().any(|q| (*p - *q).length() < 4.0 * RES);
        a.len() == b.len() && a.iter().all(|p| near(p, &b)) && b.iter().all(|p| near(p, &a))
    };
    for c in a {
        assert!(
            b.iter().any(|d| same(c, d)),
            "no reflection of {:?}",
            corners(c, flip)
        );
    }
}

/// A wall that is not along an axis, 5 m by 2.7 m by 200 mm, drawn from left to right as its right side sees it.
fn slanted() -> Wall {
    wall(&[(1.0, 2.0), (5.0, 5.0)], 0.2)
}

/// Runs a test on each face of a wall and the same face of its mirror image, whose guests are mirrored with it.
fn in_both(w: &Wall, faces: &[&str], test: impl Fn(&Wallside, &Wallside)) {
    let (a, b) = (build(&[w.clone()], &[], 0.0), build(&[image(w)], &[], 0.0));
    reflected(&a.cells(0), &b.cells(0));
    for face in faces {
        let (one, mut two) = (Wallside::new(&a, 0, face), Wallside::new(&b, 0, face));
        assert_eq!(one.reversed, two.reversed);
        two.mirrored = true;
        test(&one, &two);
    }
}

fn mark(side: &Wallside, u: f64) -> V3 {
    side.face.frame.point(V3::new(u, 1.0, 0.0))
}

#[test]
fn every_position_reads_from_the_other_end() {
    use FacePos::*;
    let w = 1.2;
    in_both(&slanted(), &["right", "left"], |one, two| {
        let ask =
            |s: &Wallside, p: &FacePos| position_of(p, w, &s.face, s.reversed, s.mirrored).unwrap();
        let foot = mark(one, 1.7);
        let nested = |p: FacePos| Offset(Arc::new(p), 0.3);
        let rows = [
            Center,
            At(1.7),
            Left(1.0),
            Right(1.0),
            Start(1.0),
            End(1.0),
            Spread(0, 3),
            nested(Left(0.5)),
            nested(End(0.5)),
            Uv(Arc::new(Left(0.5)), 0.25, true),
        ];
        for pos in rows {
            let ((u, v), (x, y)) = (ask(one, &pos), ask(two, &pos));
            assert_eq!(v, y);
            assert!(
                (flip(mark(one, u)) - mark(two, x)).length() < 1e-9,
                "{pos:?}"
            );
        }
        // A point has gone through the mirror itself; the distance from it runs the other way.
        let (u, _) = ask(one, &From(foot, 0.4));
        let (x, _) = ask(two, &From(flip(foot), 0.4));
        assert!((flip(mark(one, u)) - mark(two, x)).length() < 1e-9);
        // By hand: the near jamb is 1 m from the other end of the 5 m.
        close(ask(two, &Left(1.0)).0, 5.0 - 1.6);
        // Seen by a guest outside the mirror the face is like any other.
        close(
            position_of(&Left(1.0), w, &two.face, two.reversed, false)
                .unwrap()
                .0,
            1.6,
        );
    });
}

/// The guest and what its void takes, in the original and in the copy.
#[track_caller]
fn same_guest(
    one: &Wallside,
    two: &Wallside,
    void: impl Fn(&Host) -> Result<Void, Refusal>,
    guest: impl Fn(&Void) -> Guest,
) {
    let (a, b) = (
        one.lay(&[], "guest", &void).unwrap(),
        two.lay(&[], "guest", &void).unwrap(),
    );
    // "Anchors of a mirrored block are ordinary right-handed face frames", and so is that of the void.
    assert!(!b.frame.is_reflection());
    let (cut_a, cut_b) = (cut(&one.cells, &[a.clone()]), cut(&two.cells, &[b.clone()]));
    reflected(&cut_a.removed[0], &cut_b.removed[0]);
    let (g, h) = (guest(&a), guest(&b));
    let cells = guest_cells(&h);
    check_cells(&cells);
    reflected(&guest_cells(&g), &cells);
    for (p, q) in g.parts.iter().zip(&h.parts) {
        assert_eq!((&p.role, p.material), (&q.role, q.material));
        reflected(&p.solid.cells, &q.solid.cells);
    }
    assert_eq!(g.clear_width, h.clear_width);
    assert_eq!(g.swing.is_some(), h.swing.is_some());
    if let (Some(s), Some(t)) = (&g.swing, &h.swing) {
        reflected(&s.cells, &t.cells);
        let hinge = |k: &ClearanceKind| match k {
            ClearanceKind::Swing { hinge, .. } => *hinge,
            _ => panic!("no swing"),
        };
        let (p, q) = (hinge(&s.kind), hinge(&t.kind));
        assert!((V2::new(-p.x, p.y) - q).length() < 1e-9);
    }
}

#[test]
fn a_door_is_hinged_on_the_other_side() {
    let at = FacePos::Left(1.0);
    in_both(&slanted(), &["right", "left"], |one, two| {
        for hinge in [Hinge::Left, Hinge::Right] {
            for swing in [Swing::In, Swing::Out] {
                for style in [DoorStyle::Single, DoorStyle::Overhead, DoorStyle::Cased] {
                    let door = DoorSpec {
                        hinge,
                        swing,
                        style,
                        ..DoorSpec::at(&at)
                    };
                    same_guest(
                        one,
                        two,
                        |h| door.void(h, guest_id(0)),
                        |v| door.build(v, &materials()).unwrap(),
                    );
                }
            }
        }
        // Written `hinge: left`, the leaf of the copy hangs on the right of who looks at its face.
        let door = DoorSpec::at(&at);
        let void = two.lay(&[], "door", |h| door.void(h, guest_id(0))).unwrap();
        close(void.u[1], 4.0);
        let swing = door.build(&void, &materials()).unwrap().swing.unwrap();
        let ClearanceKind::Swing { hinge, .. } = swing.kind else {
            panic!()
        };
        within(
            void.frame.local_point(hinge.with_z(0.0)).x,
            4.0 - 0.06,
            1e-9,
        );
    });
}

#[test]
fn a_window_and_its_sashes_are_the_mirror_image() {
    let at = FacePos::Start(0.7);
    in_both(&slanted(), &["right", "left"], |one, two| {
        use WindowStyle::*;
        for style in [Fixed, Casement, DoubleHung, Slider] {
            let trim = Trim {
                sill: Some(0.05),
                casing: Some(0.07),
                threshold: None,
            };
            let window = WindowSpec {
                style,
                trim,
                ..WindowSpec::at(&at)
            };
            same_guest(
                one,
                two,
                |h| window.void(h, guest_id(0)),
                |v| window.build(v, &materials()).unwrap(),
            );
        }
    });
}

#[test]
fn a_profile_is_turned_over() {
    // An L with nothing symmetrical about it.
    let l = path(
        &[
            (0.0, 0.0),
            (0.9, 0.0),
            (0.9, 0.3),
            (0.4, 0.3),
            (0.4, 1.1),
            (0.0, 1.1),
        ],
        true,
        &[],
    );
    let at = FacePos::At(1.2);
    in_both(&slanted(), &["right", "left"], |one, two| {
        for depth in [None, Some(0.08)] {
            let opening = OpeningSpec {
                at: &at,
                width: Span::Length(1.0),
                height: Span::Length(1.0),
                sill: Some(Up::Length(0.8)),
                profile: Some(&l),
                depth,
            };
            same_guest(
                one,
                two,
                |h| opening.void(h, guest_id(0)),
                |_| Guest::default(),
            );
        }
        let full = OpeningSpec {
            at: &at,
            width: Span::Length(1.0),
            height: Span::Full,
            sill: None,
            profile: None,
            depth: None,
        };
        same_guest(
            one,
            two,
            |h| full.void(h, guest_id(0)),
            |_| Guest::default(),
        );
    });
}

/// "`bay(i)`: the i-th bay from the left": in the copy from the right, and a guest of two bays goes on to the left.
#[test]
fn bays_are_counted_from_the_other_end() {
    let run = glass(&[(1.0, 0.0), (7.0, 0.0)]);
    let lay = |points: &Path2, name: &str, mirrored: bool, at: &FacePos, width: f64| {
        let wall = Wall {
            path: points.clone(),
            ..run.wall.clone()
        };
        let m = wall.member(0);
        let glazing = wall_util::frames::Run {
            wall,
            ..run.clone()
        }
        .lay(&m)
        .unwrap();
        let id: FaceId = m.find_face(name).unwrap();
        let face = glazing.face_anchor(id, 2.7).unwrap();
        let host = Host {
            face: &face,
            reversed: name == "left",
            mirrored,
            floor: 0.0,
            built: &[],
            voids: &[],
            joined: &[],
        };
        let window = WindowSpec {
            width,
            ..WindowSpec::at(at)
        };
        let void = window.void(&host, guest_id(0)).unwrap();
        let fitted = WindowSpec::at(at).fitted(&host).unwrap().width;
        (
            [void.u[0], void.u[1]].map(|u| face.frame.point(V3::X * u)),
            fitted,
            void.u,
        )
    };
    for name in ["right", "left"] {
        // Bays of 1.2 m with mullions of 50 mm: one takes 1.15 m, two 2.35 m. Half way between two places it is the one on
        // the left that is taken, so in the copy the one on the right.
        for (at, width) in [
            (FacePos::Bay(1), 1.15),
            (FacePos::Bay(1), 2.35),
            (FacePos::At(2.4), 1.15),
        ] {
            let (a, wide, _) = lay(&run.wall.path, name, false, &at, width);
            let (b, wide_b, u) = lay(&mirrored(&run.wall.path), name, true, &at, width);
            for (p, q) in a.iter().zip(b.iter().rev()) {
                assert!((flip(*p) - *q).length() < 1e-9, "{at:?} {width}");
            }
            close(wide, wide_b);
            if width == 1.15 {
                // The second bay from the right end of 6 m.
                close(u[0], 3.625);
                close(u[1], 4.775);
            }
        }
    }
}

#[test]
fn a_wing_keeps_the_names_of_its_sides() {
    let shell = along(rect(8.0, 6.0), 0.2).from_to(0.0, 3.0);
    let at = FacePos::Left(1.0);
    let (a, b) = (
        build(&[shell.clone()], &[], 0.0),
        build(&[image(&shell)], &[], 0.0),
    );
    for name in ["south", "east", "north", "west"] {
        let (one, two) = (a.face(0, name).0, b.face(0, name).0);
        assert!((flip(one.frame.point(V3::X * one.extent.x)) - two.frame.origin).length() < 1e-9);
        for degrees in [90.0f64, 60.0] {
            let spec = |face, mirrored| WingSpec {
                face,
                reversed: false,
                mirrored,
                at: &at,
                width: 3.0,
                depth: 1.0,
                angle: degrees.to_radians(),
            };
            let (p, q) = (
                spec(&one, false).path().unwrap(),
                spec(&two, true).path().unwrap(),
            );
            let want = mirrored(&p);
            for (got, want) in q.pts.iter().zip(&want.pts) {
                same_point(*got, *want);
            }
            assert_eq!(q.labels, want.labels);
            // The near wall 200 mm thick, the far one 300 mm: the mouth is the reflection as well.
            let mouth = |s: WingSpec| {
                let m = s.mouth([0.2, 0.3], 0.0, 3.0).unwrap();
                let FacePos::At(u) = m.at else { panic!() };
                (u, m.width)
            };
            let ((u, w), (x, y)) = (mouth(spec(&one, false)), mouth(spec(&two, true)));
            close(w, y);
            close(one.extent.x - u, x);
        }
    }
}
