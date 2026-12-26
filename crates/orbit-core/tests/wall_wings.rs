//! Wings (4.6): the path that leaves a face, the walls along it, and the opening behind them.

mod wall_util;

use orbit_core::diag::codes;
use orbit_core::eval::Anchor;
use orbit_core::kinds::opening::Span;
use orbit_core::kinds::wall::joints::JoinClass;
use orbit_core::kinds::wall::members::Justify;
use orbit_core::kinds::wall::wing::WingSpec;
use orbit_core::value::{FacePos, Path2};
use orbit_core::V2;
use wall_util::openings::*;
use wall_util::solids::*;
use wall_util::*;

const RIGHT: f64 = std::f64::consts::FRAC_PI_2;

fn shell() -> Wall {
    along(rect(8.0, 6.0), 0.2).from_to(0.0, 3.0)
}

fn spec<'a>(face: &'a Anchor, at: &'a FacePos, width: f64, depth: f64) -> WingSpec<'a> {
    WingSpec {
        face,
        reversed: false,
        mirrored: false,
        at,
        width,
        depth,
        angle: RIGHT,
    }
}

/// The corners of a path in the plan as written.
fn corners(p: &Path2, degrees: f64) -> Vec<V2> {
    p.pts.iter().map(|q| turned(*q, -degrees)).collect()
}

#[track_caller]
fn runs(p: &Path2, degrees: f64, want: [(f64, f64); 4]) {
    for (got, want) in corners(p, degrees).iter().zip(want) {
        same_point(*got, v(want.0, want.1));
    }
}

#[test]
fn a_wing_leaves_the_face_projects_and_returns() {
    let at = FacePos::Left(1.0);
    built_both_ways(&[shell()], &[], |b| {
        // The left end of a face, seen from outside: west on the south face, south on the east face, and so on round.
        let rows = [
            ("south", [(1.0, 0.0), (1.0, -1.5), (4.0, -1.5), (4.0, 0.0)]),
            ("east", [(8.0, 1.0), (9.5, 1.0), (9.5, 4.0), (8.0, 4.0)]),
            ("north", [(7.0, 6.0), (7.0, 7.5), (4.0, 7.5), (4.0, 6.0)]),
            ("west", [(0.0, 5.0), (-1.5, 5.0), (-1.5, 2.0), (0.0, 2.0)]),
        ];
        for (name, want) in rows {
            let (face, _) = b.face(0, name);
            let p = spec(&face, &at, 3.0, 1.5).path().unwrap();
            runs(&p, b.plan.degrees, want);
            assert!(!p.closed);
            assert_eq!(p.fixed, [true; 4]);
            let labels: Vec<_> = p.labels.iter().map(|l| l.as_deref()).collect();
            assert_eq!(labels, [Some("near"), Some("outer"), Some("far"), None]);
            // "Both its ends lie on the face and say so."
            for end in &p.ends {
                let end = end.as_ref().unwrap();
                assert_eq!((end.owner, &*end.name), (inst(0), name));
            }
        }
    });
}

#[test]
fn a_canted_bay_narrows_with_its_angle() {
    let at = FacePos::Center;
    built_both_ways(&[shell()], &[], |b| {
        let (face, _) = b.face(0, "south");
        for degrees in [45.0, 60.0, 75.0, 90.0] {
            let angle = f64::to_radians(degrees);
            let p = WingSpec {
                angle,
                ..spec(&face, &at, 3.0, 0.9)
            }
            .path()
            .unwrap();
            // "whose outer edge is `width − 2·depth / tan(a)` long"
            within(
                (p.pts[2] - p.pts[1]).length(),
                3.0 - 1.8 / angle.tan(),
                1e-9,
            );
            within((p.pts[3] - p.pts[0]).length(), 3.0, 1e-9);
            let side = p.pts[1] - p.pts[0];
            within(side.length(), 0.9 / angle.sin(), 1e-9);
        }
    });
}

#[test]
fn wings_that_cannot_be() {
    let b = build(&[shell()], &[], 0.0);
    let (face, _) = b.face(0, "south");
    let (center, left) = (FacePos::Center, FacePos::At(1.0));
    let canted = WingSpec {
        angle: 45f64.to_radians(),
        ..spec(&face, &center, 3.0, 1.5)
    };
    let rows = [
        (canted, "meet before"),
        (spec(&face, &center, 0.0, 1.0), "width"),
        (spec(&face, &center, 3.0, -1.0), "depth"),
        (spec(&face, &left, 3.0, 1.0), "along `south`"),
        (
            WingSpec {
                angle: 0.0,
                ..canted
            },
            "angle",
        ),
    ];
    for (w, word) in rows {
        let e = w.path().unwrap_err();
        assert_eq!(e.code, codes::E_RANGE);
        assert!(e.message.contains(word), "{e}");
    }
    let narrow = spec(&face, &center, 0.4, 1.0);
    assert!(narrow.path().is_ok());
    assert_eq!(
        narrow.mouth([0.2, 0.2], 0.0, 3.0).unwrap_err().code,
        codes::E_RANGE
    );
}

#[test]
fn the_mouth_is_between_the_inside_faces_over_the_height_they_share() {
    let b = build(&[shell()], &[], 0.0);
    let (face, _) = b.face(0, "south");
    let at = FacePos::Left(1.0);
    let w = spec(&face, &at, 3.0, 1.5);
    // (base, top) of the wing under a host from 0 to 3 m
    for (base, top, sill, height) in [
        (0.0, 3.0, 0.0, Span::Full),
        (0.0, 4.0, 0.0, Span::Full),
        (0.0, 2.4, 0.0, Span::Length(2.4)),
        (0.5, 2.5, 0.5, Span::Length(2.0)),
        (-1.0, 2.0, 0.0, Span::Length(2.0)),
    ] {
        let m = w.mouth([0.2, 0.3], base, top).unwrap();
        assert_eq!((m.sill, m.height), (sill, height));
        close(m.width, 2.5);
        assert!(matches!(m.at, FacePos::At(u) if (u - 2.45).abs() < 1e-9));
    }
    // A side at 45 degrees cuts the face over its thickness times √2.
    let canted = WingSpec {
        angle: 45f64.to_radians(),
        ..spec(&face, &at, 4.0, 1.0)
    };
    let m = canted.mouth([0.2, 0.2], 0.0, 3.0).unwrap();
    within(m.width, 4.0 - 0.4 * 2f64.sqrt(), 1e-9);
}

/// A bay built: its walls T-join the host, and with the mouth cut the two are one room.
#[test]
fn an_open_wing_is_one_room_with_its_host() {
    let at = FacePos::Left(1.0);
    for (top, angle) in [(3.0, 90.0), (2.4, 90.0), (3.0, 60.0)] {
        for degrees in [0.0, 30.0] {
            let angle = f64::to_radians(angle);
            // The path is asked for in the plan as written, which `build` then turns.
            let (face, _) = build(&[shell()], &[], 0.0).face(0, "south");
            let w = WingSpec {
                angle,
                ..spec(&face, &at, 3.0, 1.5)
            };
            let bay = Wall {
                justify: Justify::default_for(false, true),
                ..along(w.path().unwrap(), 0.2)
            }
            .from_to(0.0, top)
            .on_face(0, 0, (1.0, 0.0), (0.0, -1.0))
            .on_face(1, 0, (4.0, 0.0), (0.0, -1.0));
            assert_eq!(bay.class, JoinClass::Wall);
            let b = build(&[shell(), bay], &[], degrees);
            // Between the outline drawn and the same moved in by 200 mm, less the strip the host stands on: the outer face
            // is `width − 2·depth·cot a` long, and each inside corner turns by the angle.
            let (cot, area) = (1.0 / angle.tan(), |w: f64, d: f64, c: f64| d * (w - c * d));
            let inner = area(3.0 - 0.4 / angle.sin(), 1.3, cot);
            within(
                b.solids[1].volume(),
                (area(3.0, 1.5, cot) - inner) * top,
                1e-4,
            );

            let side = Wallside::new(&b, 0, "south");
            let mouth = w.mouth([0.2, 0.2], 0.0, top).unwrap();
            let void = side
                .lay(&[], "opening", |h| mouth.opening().void(h, guest_id(0)))
                .expect("the side walls stand beside it");
            let wide = 3.0 - 0.4 / angle.sin();
            within(void.rough_width(), wide, 1e-9);
            within(void.rough_height(), top, 1e-5);
            let done = cut(&side.cells, &[void]);
            within(volume(&done.removed[0]), wide * 0.2 * top, 1e-4);
        }
    }
}

/// "Through the host's whole built height, cap included, when it is not" below the host's: one attic with the wing's.
#[test]
fn the_mouth_of_a_wing_as_tall_as_its_host_goes_through_the_cap() {
    let house = along(rect(8.0, 6.0), 0.2).from_to(0.0, 3.6);
    built_both_ways(&[house], &[gable(8.0, 6.0, 3.6, 0.75, 0.45)], |b| {
        let side = Wallside::new(b, 0, "south");
        let at = FacePos::Center;
        let w = spec(&side.face, &at, 3.0, 1.0);
        let mouth = w.mouth([0.2, 0.2], 0.0, 3.6).unwrap();
        let void = side
            .lay(&[], "opening", |h| mouth.opening().void(h, guest_id(0)))
            .unwrap();
        // The eave wall is 3.75 high on its inner face.
        within(void.rough_height(), 3.75, 1e-5);
        let done = cut(&side.cells, &[void]);
        within(volume(&done.removed[0]), 2.6 * 0.2 * 3.675, 1e-4);
    });
}

#[test]
fn windows_go_in_the_faces_of_a_wing_by_their_labels() {
    let (face, _) = build(&[shell()], &[], 0.0).face(0, "south");
    let at = FacePos::Left(1.0);
    let bay = Wall {
        justify: Justify::Outside,
        ..along(spec(&face, &at, 3.0, 1.5).path().unwrap(), 0.2)
    }
    .from_to(0.0, 3.0);
    built_both_ways(&[bay], &[], |b| {
        let at = FacePos::Center;
        let side = Wallside::new(b, 0, "outer");
        close(side.face.extent.x, 3.0);
        let spec = orbit_core::kinds::opening::WindowSpec::at(&at);
        let void = side
            .lay(&[], "window", |h| spec.void(h, guest_id(0)))
            .unwrap();
        let middle = turned(
            void.frame.origin.xy() + void.frame.x.xy() * 1.5,
            -b.plan.degrees,
        );
        same_point(middle, v(2.5, -1.5));
    });
}
