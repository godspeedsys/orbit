//! Where hosted blocks lie in a face (4.3), what they take from their host, and what is refused (4.4, 12.3 H1).

mod wall_util;

use std::sync::Arc;

use orbit_core::diag::codes;
use orbit_core::eval::HostForm;
use orbit_core::kernel::Cell;
use orbit_core::kinds::opening::*;
use orbit_core::kinds::VoidRole;
use orbit_core::value::{FacePos, Path2};
use orbit_core::V3;
use wall_util::openings::*;
use wall_util::solids::*;
use wall_util::*;

const WINDOW: [f64; 4] = [0.05; 4];
const DOOR: [f64; 4] = [0.05, 0.05, 0.0, 0.05];

/// A free wall, 5 m by 2.7 m by 200 mm.
fn free() -> Wall {
    wall(&[(1.0, 2.0), (6.0, 2.0)], 0.2)
}

fn shell() -> Wall {
    along(rect(8.0, 6.0), 0.2)
}

fn each_face(walls: &[Wall], faces: &[&str], test: impl Fn(&Built, &Wallside, &str)) {
    built_both_ways(walls, &[], |b| {
        for face in faces {
            test(b, &Wallside::new(b, 0, face), face);
        }
    });
}

fn window<'a>(at: &'a FacePos, w: f64, sill: f64, h: f64) -> WindowSpec<'a> {
    WindowSpec {
        width: w,
        tall: Tall::Height(h),
        sill: Some(Up::Length(sill)),
        ..WindowSpec::at(at)
    }
}

// ---- Positions (4.3) ----

#[test]
fn every_row_of_the_table_of_positions() {
    use FacePos::*;
    let w = 1.2;
    // On a face 5 m long and 2.7 m high: the centre, as seen on the side the path runs to the right on, and on the other.
    let rows: Vec<(FacePos, f64, f64)> = vec![
        (Center, 2.5, 2.5),
        (At(1.7), 1.7, 1.7),
        (Left(1.0), 1.6, 1.6),
        (Right(1.0), 3.4, 3.4),
        (Start(1.0), 1.6, 3.4),
        (End(1.0), 3.4, 1.6),
        (Spread(0, 2), 1.25, 1.25),
        (Spread(2, 5), 2.5, 2.5),
        (Offset(Arc::new(Left(1.0)), 0.3), 1.9, 1.9),
        (Offset(Arc::new(Center), -0.3), 2.2, 2.2),
    ];
    each_face(&[free()], &["right", "left"], |b, side, face| {
        for (pos, right, left) in &rows {
            let want = if face == "right" { right } else { left };
            let (u, up) = position(pos, w, &side.face, side.reversed).unwrap();
            close(u, *want);
            assert_eq!(up, None);
        }
        // The foot of a point, wherever it is in front of the face.
        let p = turned(v(2.0, -7.0), b.plan.degrees).with_z(1.0);
        let (u, _) = position(&From(p, 0.25), w, &side.face, side.reversed).unwrap();
        close(u, if face == "right" { 1.25 } else { 4.25 });
    });
}

#[test]
fn a_position_may_say_how_far_up_as_well() {
    use FacePos::*;
    each_face(&[free()], &["right"], |_, side, _| {
        let at = |p: &FacePos| position(p, 1.0, &side.face, false).unwrap();
        assert_eq!(at(&Uv(Arc::new(At(2.0)), 1.1, false)), (2.0, Some(1.1)));
        let (u, up) = at(&Uv(Arc::new(Left(0.5)), 0.5, true));
        close(u, 1.0);
        close(up.unwrap(), 1.35);
        // Moving along the face keeps the height.
        let (u, up) = at(&Offset(Arc::new(Uv(Arc::new(At(2.0)), 1.1, false)), 0.5));
        assert_eq!((u, up), (2.5, Some(1.1)));
    });
}

#[test]
fn positions_that_are_none() {
    each_face(&[free()], &["right"], |_, side, _| {
        let code = |p: FacePos| position(&p, 1.0, &side.face, false).unwrap_err().code;
        assert_eq!(code(FacePos::Spread(3, 3)), codes::E_RANGE);
        assert_eq!(code(FacePos::Spread(0, 0)), codes::E_RANGE);
        assert_eq!(code(FacePos::Bay(2)), codes::E_ANCHOR);
    });
}

// ---- What a void takes ----

#[test]
fn a_wall_with_a_window_is_the_gross_wall_less_the_void() {
    for (walls, faces, gross) in [
        (free(), vec!["right", "left"], 5.0 * 0.2 * 2.7),
        (shell(), vec!["south", "east.inside"], 5.44 * 2.7),
    ] {
        each_face(&[walls], &faces, |_, side, _| {
            let at = FacePos::Left(1.0);
            let void = side
                .lay(&[], "window", |h| WindowSpec::at(&at).void(h, guest_id(0)))
                .unwrap();
            // The defaults of 8.2: 1.2 by 1.2, the sill at 900 mm.
            close(void.u[0], 1.0);
            close(void.u[1], 2.2);
            close(void.v[0], 0.9);
            close(void.v[1], 2.1);
            close(void.rough_width(), 1.2);
            close(void.rough_height(), 1.2);
            assert_eq!(void.margins, WINDOW);
            let done = cut(&side.cells, &[void.clone()]);
            within(volume(&done.removed[0]), 1.2 * 1.2 * 0.2, 1e-5);
            within(volume(&done.body), gross - 1.2 * 1.2 * 0.2, 1e-4);
            surrounded(&void, &done.body, WINDOW);
            let claim = void.claim(inst(0), side.face.name.clone());
            assert_eq!((claim.role, claim.region.len()), (VoidRole::Opening, 1));
            assert_eq!(claim.face, Some(side.face.name.clone()));
        });
    }
}

#[test]
fn a_void_never_reaches_the_opposite_wall() {
    each_face(&[shell()], &["south"], |b, side, _| {
        let at = FacePos::Center;
        let void = side
            .lay(&[], "window", |h| WindowSpec::at(&at).void(h, guest_id(0)))
            .unwrap();
        let done = cut(&side.cells, &[void]);
        for c in &done.removed[0] {
            for p in b.corners(c) {
                assert!(p.y < 0.2 + 1e-5);
            }
        }
    });
}

#[test]
fn a_door_goes_down_to_the_floor() {
    each_face(&[free(), shell()], &["right", "left"], |_, side, _| {
        let at = FacePos::Center;
        let void = side
            .lay(&[], "door", |h| DoorSpec::at(&at).void(h, guest_id(0)))
            .unwrap();
        // The leaf and a frame on both sides and over it (8.2): 900 + 2 · 60 by 2100 + 60.
        close(void.rough_width(), 1.02);
        close(void.rough_height(), 2.16);
        close(void.v[0], 0.0);
        assert_eq!(void.margins, DOOR);
        let done = cut(&side.cells, &[void.clone()]);
        within(
            volume(&done.body),
            5.0 * 0.2 * 2.7 - 1.02 * 2.16 * 0.2,
            1e-4,
        );
        surrounded(&void, &done.body, DOOR);
    });
}

#[test]
fn heights_are_from_the_foot_of_the_face_or_absolute() {
    let w = free().from_to(1.0, 4.0);
    each_face(&[w], &["right"], |_, side, _| {
        let at = FacePos::Center;
        let up = |sill, tall, at: &FacePos| {
            let spec = WindowSpec {
                sill,
                tall,
                ..WindowSpec::at(at)
            };
            side.lay(&[], "window", |h| spec.void(h, guest_id(0)))
                .map(|v| v.v)
        };
        let is = |got: Result<[f64; 2], Refusal>, a: f64, b: f64| {
            let got = got.unwrap();
            close(got[0], a);
            close(got[1], b);
        };
        is(up(Some(Up::Length(0.5)), Tall::Height(1.0), &at), 0.5, 1.5);
        is(up(Some(Up::Elev(2.25)), Tall::Height(1.0), &at), 1.25, 2.25);
        is(
            up(Some(Up::Length(0.5)), Tall::Head(Up::Elev(3.0)), &at),
            0.5,
            2.0,
        );
        is(up(None, Tall::Head(Up::Length(2.1)), &at), 0.9, 2.1);
        // `v` is the middle of the guest: of the nominal height of the face, 3 m, where it is a percentage.
        let half = FacePos::Uv(Arc::new(FacePos::Center), 0.5, true);
        is(up(None, Tall::Height(1.0), &half), 1.0, 2.0);
        is(up(None, Tall::Head(Up::Length(2.1)), &half), 0.9, 2.1);
        let both = up(Some(Up::Length(0.5)), Tall::Height(1.0), &half).unwrap_err();
        assert_eq!(both.code, codes::E_PARAM_BOTH);
        let upside_down = up(Some(Up::Length(2.0)), Tall::Head(Up::Length(1.0)), &at);
        assert_eq!(upside_down.unwrap_err().code, codes::E_RANGE);
    });
}

#[test]
fn a_door_stands_on_the_floor_and_not_on_a_raised_host() {
    // The host stands 400 mm up on another wall. Its door reaches down to the floor, below the foot of the face.
    let low = free().from_to(0.0, 0.4);
    let high = free().from_to(0.4, 3.0);
    built_both_ways(&[high, low], &[], |b| {
        let side = Wallside::new(b, 0, "right");
        let at = FacePos::Center;
        let void = side.with(&[], |h| {
            let on_floor = Host {
                floor: 0.0,
                joined: &[],
                ..*h
            };
            let void = DoorSpec::at(&at).void(&on_floor, guest_id(0)).unwrap();
            on_floor.admit(&void, "door").unwrap();
            void
        });
        close(void.v[0], -0.4);
        close(void.v[1], 1.76);
        let done = cut(&side.cells, &[void]);
        within(volume(&done.removed[0]), 1.02 * 1.76 * 0.2, 1e-5);
    });
}

#[test]
fn an_opening_may_take_the_whole_wall() {
    let opening = |at, width, height| OpeningSpec {
        at,
        width,
        height,
        sill: None,
        profile: None,
        depth: None,
    };
    let at = FacePos::Center;
    each_face(&[free()], &["right", "left"], |_, side, _| {
        let lay = |w, h| {
            side.lay(&[], "opening", |host| {
                opening(&at, w, h).void(host, guest_id(0))
            })
        };
        let all = lay(Span::Full, Span::Full).unwrap();
        close(all.rough_width(), 5.0);
        within(all.rough_height(), 2.7, 1e-6);
        assert!(cut(&side.cells, &[all]).body.is_empty());
        let part = lay(Span::Length(2.0), Span::Full).unwrap();
        let done = cut(&side.cells, &[part]);
        within(volume(&done.body), 3.0 * 0.2 * 2.7, 1e-4);
        assert_eq!(done.body.len(), 2, "nothing is left over it");
        // From end to end and below the top, a lintel stays.
        let low = lay(Span::Full, Span::Length(2.0)).unwrap();
        within(
            volume(&cut(&side.cells, &[low]).body),
            5.0 * 0.2 * 0.7,
            1e-4,
        );
    });
}

#[test]
fn an_opening_of_full_height_takes_the_cap_too() {
    let house = shell().from_to(0.0, 3.6);
    built_both_ways(&[house], &[gable(8.0, 6.0, 3.6, 0.75, 0.45)], |b| {
        let side = Wallside::new(b, 0, "west");
        let at = FacePos::Center;
        let spec = OpeningSpec {
            at: &at,
            width: Span::Length(2.0),
            height: Span::Full,
            sill: None,
            profile: None,
            depth: None,
        };
        let void = side
            .lay(&[], "opening", |h| spec.void(h, guest_id(0)))
            .unwrap();
        within(void.rough_height(), 5.85, 1e-5);
        let done = cut(&side.cells, &[void]);
        // 1 m on either side of the ridge: the mean height is 5.85 − 0.375.
        within(volume(&done.removed[0]), 2.0 * 0.2 * 5.475, 1e-4);
    });
}

#[test]
fn a_niche_ends_in_the_wall() {
    each_face(&[free()], &["right", "left"], |_, side, _| {
        let at = FacePos::Center;
        let spec = |depth| OpeningSpec {
            at: &at,
            width: Span::Length(0.6),
            height: Span::Length(0.4),
            sill: Some(Up::Length(1.2)),
            profile: None,
            depth: Some(depth),
        };
        let void = side
            .lay(&[], "opening", |h| spec(0.08).void(h, guest_id(0)))
            .unwrap();
        assert_eq!(void.claim(inst(0), "right".into()).role, VoidRole::Niche);
        let done = cut(&side.cells, &[void.clone()]);
        within(volume(&done.removed[0]), 0.6 * 0.4 * 0.08, 1e-5);
        // It opens to the face it was placed in.
        for c in &done.removed[0] {
            let [_, _, z] = local(&void, c);
            within(z[0], -0.08, 1e-5);
            within(z[1], 0.0, 1e-5);
        }
        for deep in [0.0, 0.2, 0.3] {
            let e = side
                .lay(&[], "opening", |h| spec(deep).void(h, guest_id(0)))
                .unwrap_err();
            assert_eq!(e.code, codes::E_RANGE);
        }
    });
}

/// 4.4, "clear of other voids", and 12.3 H1: a niche reaches from its face to its own back and no further. In a wall 300 mm
/// thick two of them back to back share volume when their depths add up to more than that.
#[test]
fn niches_in_the_two_faces_are_held_apart_by_their_depths() {
    let thick = wall(&[(1.0, 2.0), (6.0, 2.0)], 0.3);
    both_faces(&[thick], |own, other| {
        let at = FacePos::Center;
        let spec = |depth| OpeningSpec {
            at: &at,
            width: Span::Length(0.6),
            height: Span::Length(0.6),
            sill: Some(Up::Length(1.0)),
            profile: None,
            depth,
        };
        for (first, second, fits) in [
            (Some(0.08), Some(0.08), true),
            (Some(0.2), Some(0.09), true),
            // Back to back with nothing between them they still share nothing.
            (Some(0.15), Some(0.15), true),
            (Some(0.2), Some(0.11), false),
            (Some(0.25), Some(0.25), false),
            // A hole right through is in the way of any niche, and the other way round.
            (None, Some(0.08), false),
            (Some(0.08), None, false),
        ] {
            let there = own
                .lay(&[], "opening", |h| spec(first).void(h, guest_id(0)))
                .unwrap();
            let got = other.lay(&[there.clone()], "opening", |h| {
                spec(second).void(h, guest_id(1))
            });
            assert_eq!(got.is_ok(), fits, "{first:?} against {second:?}: {got:?}");
            match got {
                Ok(void) => {
                    let done = cut(&own.cells, &[there, void]);
                    for (removed, depth) in done.removed.iter().zip([first, second]) {
                        within(volume(removed), 0.6 * 0.6 * depth.unwrap(), 1e-5);
                    }
                }
                Err(e) => assert_eq!(e.code, codes::E_OPENING_OVERLAP),
            }
            // In one face they overlap whatever their depths.
            let same = own.lay(&[there_again(own, &spec(first))], "opening", |h| {
                spec(second).void(h, guest_id(1))
            });
            assert_eq!(same.unwrap_err().code, codes::E_OPENING_OVERLAP);
        }
        // A window needs 50 mm of wall beside it on both faces, so a niche in the back may not come nearer either.
        let window = |u: f64| {
            let at = FacePos::At(u);
            other.lay(&[there_again(own, &spec(Some(0.08)))], "window", |h| {
                WindowSpec::at(&at).void(h, guest_id(1))
            })
        };
        // The niche takes 2.2 to 2.8 m of 5 m, from either end; the window is 1.2 m wide.
        assert_eq!(
            window(2.8 + 0.6 + 0.049).unwrap_err().code,
            codes::E_OPENING_OVERLAP
        );
        assert!(window(2.8 + 0.6 + 0.051).is_ok());
    });
}

fn there_again(side: &Wallside, spec: &OpeningSpec) -> Void {
    side.lay(&[], "opening", |h| spec.void(h, guest_id(0)))
        .unwrap()
}

/// Runs a test with either face of a wall as the first, as the wall is written and turned 30 degrees.
fn both_faces(walls: &[Wall], test: impl Fn(&Wallside, &Wallside)) {
    for degrees in [0.0, 30.0] {
        let b = build(walls, &[], degrees);
        let (right, left) = (Wallside::new(&b, 0, "right"), Wallside::new(&b, 0, "left"));
        test(&right, &left);
        test(&left, &right);
    }
}

#[test]
fn a_profile_is_placed_by_its_origin() {
    // An L, so that it takes two convex pieces, its origin at the inner corner.
    let l = path(
        &[
            (0.0, 0.0),
            (0.0, 0.8),
            (-0.5, 0.8),
            (-0.5, -0.5),
            (0.7, -0.5),
            (0.7, 0.0),
        ],
        true,
        &[],
    );
    // And a circle, by its middle.
    let round: Vec<(f64, f64)> = (0..24)
        .map(|i| {
            let p = turned(v(0.3, 0.0), 15.0 * f64::from(i));
            (p.x, p.y)
        })
        .collect();
    let circle = path(&round, true, &[]);
    let of_circle = 12.0 * 0.09 * 15f64.to_radians().sin();
    each_face(&[free()], &["right", "left"], |_, side, _| {
        let lay = |profile: &Path2, at: &FacePos, sill| {
            let spec = OpeningSpec {
                at,
                width: Span::Full,
                height: Span::Full,
                sill,
                profile: Some(profile),
                depth: None,
            };
            side.lay(&[], "opening", |h| spec.void(h, guest_id(0)))
        };
        let at = FacePos::At(2.0);
        let void = lay(&l, &at, Some(Up::Length(1.0))).unwrap();
        within(void.u[0], 1.5, 1e-6);
        within(void.u[1], 2.7, 1e-6);
        within(void.v[0], 0.5, 1e-6);
        within(void.v[1], 1.8, 1e-6);
        assert!(void.region().len() >= 2);
        let area = 0.5 * 1.3 + 0.7 * 0.5;
        within(
            volume(&cut(&side.cells, &[void]).removed[0]),
            area * 0.2,
            1e-5,
        );
        let up = FacePos::Uv(Arc::new(FacePos::At(2.0)), 1.5, false);
        let void = lay(&circle, &up, None).unwrap();
        within(
            volume(&cut(&side.cells, &[void]).removed[0]),
            of_circle * 0.2,
            1e-5,
        );
        assert_eq!(
            lay(&circle, &up, Some(Up::Length(1.0))).unwrap_err().code,
            codes::E_PARAM_BOTH
        );
        let open = path(&round, false, &[]);
        assert_eq!(lay(&open, &up, None).unwrap_err().code, codes::E_PATH);
    });
}

// ---- What is refused ----

fn refused(side: &Wallside, voids: &[Void], spec: &WindowSpec) -> Refusal {
    side.lay(voids, "window", |h| spec.void(h, guest_id(1)))
        .expect_err("a window that may not be there")
}

#[test]
fn a_window_that_leaves_the_wall_is_refused() {
    each_face(&[free()], &["right", "left"], |_, side, face| {
        // (position, sill, height), and what the message has to name
        let rows: Vec<(FacePos, f64, f64, &[&str])> = vec![
            (
                FacePos::At(0.3),
                0.9,
                1.2,
                &["300.0 mm past the left end", "5.000 m long"],
            ),
            (FacePos::At(4.9), 0.9, 1.2, &["500.0 mm past the right end"]),
            (
                FacePos::Left(0.02),
                0.9,
                1.2,
                &["20.0 mm from the left end", "needs 50.0 mm"],
            ),
            (
                FacePos::Right(0.03),
                0.9,
                1.2,
                &["30.0 mm from the right end"],
            ),
            (
                FacePos::Center,
                1.48,
                1.2,
                &["less than 50.0 mm", "top edge"],
            ),
            (FacePos::Center, 2.0, 1.2, &["top edge"]),
            (FacePos::Center, 0.02, 1.2, &["bottom edge"]),
            (FacePos::Center, 3.0, 1.2, &["has no wall"]),
        ];
        for (at, sill, high, words) in &rows {
            let e = refused(side, &[], &window(at, 1.2, *sill, *high));
            assert_eq!(e.code, codes::E_OPENING_OFF_FACE);
            assert!(
                e.message.contains(&format!("`{}`", side.face.name)),
                "{face}: {e}"
            );
            for w in *words {
                assert!(e.message.contains(w), "{w}: {e}");
            }
            assert_eq!(e.diag().code, e.code);
        }
        // At the margins themselves it is fine.
        for (at, sill) in [(FacePos::Left(0.05), 0.05), (FacePos::Right(0.05), 1.45)] {
            side.lay(&[], "window", |h| {
                window(&at, 1.2, sill, 1.2).void(h, guest_id(0))
            })
            .unwrap();
        }
    });
}

#[test]
fn a_window_across_a_corner_is_refused_on_either_face() {
    each_face(&[shell()], &["south", "west"], |_, side, _| {
        // Far enough from the corner outside, and across the wall round the corner inside.
        let e = refused(side, &[], &window(&FacePos::Left(0.1), 1.2, 0.9, 1.2));
        assert_eq!(e.code, codes::E_OPENING_OFF_FACE);
        assert!(e.message.contains("the back"), "{e}");
        let ok = FacePos::Left(0.25);
        side.lay(&[], "window", |h| {
            window(&ok, 1.2, 0.9, 1.2).void(h, guest_id(0))
        })
        .unwrap();
    });
    each_face(&[shell()], &["south.inside"], |_, side, _| {
        // An inside face ends at the inside corner.
        close(side.face.extent.x, 7.6);
        let e = refused(side, &[], &window(&FacePos::Left(0.02), 1.2, 0.9, 1.2));
        assert!(e.message.contains("left end"), "{e}");
    });
}

#[test]
fn a_window_across_a_joint_is_refused() {
    // A partition meets the inside of the free wall in the middle.
    let t = wall(&[(3.5, 5.0), (3.5, 2.0)], 0.1);
    built_both_ways(&[free(), t], &[], |b| {
        for face in ["right", "left"] {
            let side = Wallside::new(b, 0, face);
            let e = refused(&side, &[], &window(&FacePos::Center, 1.2, 0.9, 1.2));
            assert_eq!(e.code, codes::E_OPENING_OFF_FACE);
            assert!(e.message.contains("across the joint"), "{e}");
            // Beside it there is room, and nothing else is asked for: the partition does not cut the face.
            for at in [FacePos::Left(1.2), FacePos::Right(1.2)] {
                side.lay(&[], "window", |h| {
                    window(&at, 1.2, 0.9, 1.2).void(h, guest_id(0))
                })
                .unwrap();
            }
        }
    });
    // One that runs through takes the wall itself away there.
    let through = wall(&[(3.5, 5.0), (3.5, -1.0)], 0.3);
    built_both_ways(&[free(), through], &[], |b| {
        let side = Wallside::new(b, 0, "right");
        let e = refused(&side, &[], &window(&FacePos::Center, 1.2, 0.9, 1.2));
        assert_eq!(e.code, codes::E_OPENING_OFF_FACE);
    });
}

#[test]
fn a_window_over_another_opening_is_refused() {
    each_face(&[free()], &["right"], |b, side, _| {
        let back = Wallside::new(b, 0, "left");
        let at = FacePos::Left(1.0);
        let first = side
            .lay(&[], "window", |h| WindowSpec::at(&at).void(h, guest_id(0)))
            .unwrap();
        let taken = [first];
        // The first takes 1.0 to 2.2 from the left, 0.9 to 2.1 up; from the other side 2.8 to 4.0.
        let rows = [
            (side, FacePos::Left(1.5), 0.9, "overlaps"),
            (side, FacePos::Left(2.0), 0.3, "overlaps"),
            (side, FacePos::Left(2.22), 0.9, "too near"),
            (&back, FacePos::Left(3.0), 0.9, "overlaps"),
            (&back, FacePos::Left(1.58), 0.9, "too near"),
        ];
        for (from, at, sill, word) in rows {
            let e = refused(from, &taken, &window(&at, 1.2, sill, 1.2));
            assert_eq!(e.code, codes::E_OPENING_OVERLAP);
            assert!(e.message.contains(word), "{e}");
        }
        for (from, at) in [(side, FacePos::Left(2.25)), (&back, FacePos::Left(1.55))] {
            let second = from
                .lay(&taken, "window", |h| {
                    window(&at, 1.2, 0.9, 1.2).void(h, guest_id(1))
                })
                .unwrap();
            let done = cut(&side.cells, &[taken[0].clone(), second]);
            within(volume(&done.body), 5.0 * 0.2 * 2.7 - 2.0 * 0.288, 1e-4);
        }
    });
    // Openings ask for no margin and may stand side by side; a window beside one may not.
    each_face(&[free()], &["right"], |_, side, _| {
        let opening = |at| OpeningSpec {
            at,
            width: Span::Length(1.0),
            height: Span::Length(2.0),
            sill: None,
            profile: None,
            depth: None,
        };
        let (a, b) = (FacePos::Left(1.0), FacePos::Left(2.0));
        let first = side
            .lay(&[], "opening", |h| opening(&a).void(h, guest_id(0)))
            .unwrap();
        let both = [
            first.clone(),
            side.lay(&[first.clone()], "opening", |h| {
                opening(&b).void(h, guest_id(1))
            })
            .unwrap(),
        ];
        within(volume(&cut(&side.cells, &both).body), 2.7 - 0.8, 1e-4);
        let e = refused(side, &[first], &window(&b, 1.2, 0.9, 1.2));
        assert!(e.message.contains("too near"), "{e}");
    });
}

#[test]
fn a_window_in_another_wall_of_the_shell_is_not_in_the_way() {
    built_both_ways(&[shell()], &[], |b| {
        let at = FacePos::Center;
        let mut voids = Vec::new();
        for face in ["south", "north", "east", "west"] {
            let side = Wallside::new(b, 0, face);
            let next = side.lay(&voids, "window", |h| {
                WindowSpec::at(&at).void(h, guest_id(voids.len()))
            });
            voids.push(next.unwrap());
        }
        let done = cut(&b.cells(0), &voids);
        within(volume(&done.body), 5.44 * 2.7 - 4.0 * 0.288, 1e-4);
    });
}

/// Model A's west window: "a window in a gable wall may sit wholly above the wall's nominal top".
#[test]
fn a_window_may_lie_in_the_cap_of_a_gable_wall_and_has_to_stay_under_its_slopes() {
    let house = shell().from_to(0.0, 3.6);
    built_both_ways(&[house], &[gable(8.0, 6.0, 3.6, 0.75, 0.45)], |b| {
        let side = Wallside::new(b, 0, "west");
        let sill = |z, at: &FacePos| {
            let spec = WindowSpec {
                width: 0.9,
                tall: Tall::Height(1.1),
                sill: Some(Up::Elev(z)),
                ..WindowSpec::at(at)
            };
            side.lay(&[], "window", |h| spec.void(h, guest_id(0)))
        };
        let void = sill(3.6, &FacePos::Center).unwrap();
        let done = cut(&side.cells, &[void.clone()]);
        surrounded(&void, &done.body, WINDOW);
        // With the margins its corners are 500 mm from the ridge, where the wall is 5.475 high.
        assert!(sill(5.475 - 1.15 - 1e-3, &FacePos::Center).is_ok());
        for refused in [
            sill(5.475 - 1.15 + 1e-3, &FacePos::Center),
            sill(3.6, &FacePos::At(1.2)),
        ] {
            assert_eq!(refused.unwrap_err().code, codes::E_OPENING_OFF_FACE);
        }
    });
}

#[test]
fn a_face_that_hosts_nothing_refuses_a_guest_and_a_framed_one_refuses_a_part_of_a_bay() {
    each_face(&[free()], &["right"], |_, side, _| {
        // A run of glazing hosts whole bays: `glazing_guests` has the rest of that.
        for (host, code) in [
            (HostForm::None, codes::E_ANCHOR),
            (
                HostForm::Framed {
                    bays: vec![0.0, 5.0],
                    depth: 0.1,
                    mullion: 0.05,
                },
                codes::E_RANGE,
            ),
        ] {
            let mut other = Wallside {
                face: side.face.clone(),
                reversed: false,
                mirrored: false,
                cells: side.cells.clone(),
                joined: Vec::new(),
            };
            other.face.host = host;
            let e = refused(&other, &[], &WindowSpec::at(&FacePos::Center));
            assert_eq!(e.code, code);
        }
    });
}

#[test]
fn a_hole_in_a_floor_is_an_opening_in_its_top_face() {
    // The frame of a floor's top: x east, y north, z up. The hole is drawn in plan.
    each_face(&[free()], &["right"], |b, side, _| {
        let slab = {
            let ring = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];
            let ring: Vec<(f64, f64)> = ring
                .iter()
                .map(|p| turned(v(p.0, p.1), b.plan.degrees))
                .map(|p| (p.x, p.y))
                .collect();
            orbit_core::kernel::Solid::prism(&path(&ring, true, &[]), -0.3, 0.0).unwrap()
        };
        let x = turned(v(1.0, 0.0), b.plan.degrees);
        let mut top = side.face.clone();
        top.frame = orbit_core::Frame {
            origin: V3::ZERO,
            x: x.with_z(0.0),
            y: x.perp().with_z(0.0),
            z: V3::Z,
        };
        top.extent = v(4.0, 3.0);
        top.host = HostForm::Slab { thickness: 0.3 };
        let cells: Vec<Cell> = slab.cells;
        let floor = Wallside {
            face: top,
            reversed: false,
            mirrored: false,
            cells,
            joined: Vec::new(),
        };
        let square = path(
            &[(-0.2, -0.2), (0.2, -0.2), (0.2, 0.2), (-0.2, 0.2)],
            true,
            &[],
        );
        let at = |x: f64, y: f64| FacePos::Uv(Arc::new(FacePos::At(x)), y, false);
        let lay = |at: &FacePos| {
            let spec = OpeningSpec {
                at,
                width: Span::Full,
                height: Span::Full,
                sill: None,
                profile: Some(&square),
                depth: None,
            };
            floor.lay(&[], "opening", |h| spec.void(h, guest_id(0)))
        };
        let void = lay(&at(1.0, 2.0)).unwrap();
        let done = cut(&floor.cells, &[void]);
        within(volume(&done.body), 0.3 * (12.0 - 0.16), 1e-4);
        assert_eq!(
            lay(&at(6.0, 2.0)).unwrap_err().code,
            codes::E_OPENING_OFF_FACE
        );
    });
}
