//! Members of path kinds (2.7, 4.6), and their faces, names and frames (4.2, 4.3).

mod wall_util;

use orbit_core::diag::codes;
use orbit_core::eval::HostForm;
use orbit_core::kernel::PathError;
use orbit_core::kinds::stair::rail::Standing;
use orbit_core::kinds::wall::members::*;
use orbit_core::kinds::{AnchorClass, PlanRole};
use orbit_core::value::Path2;
use orbit_core::{Frame, V2, V3};
use wall_util::*;

fn spec(path: &Path2) -> MemberSpec<'_> {
    MemberSpec {
        inst: inst(0),
        role: PlanRole::Encloses,
        level: Some(inst(9)),
        path,
        frame: Frame::WORLD,
        thickness: 0.2,
        justify: Justify::default_for(path.closed, false),
        edges: &[],
        base: 0.0,
        top: Some(2.7),
    }
}

fn made(path: &Path2) -> PathMember {
    PathMember::new(&spec(path)).unwrap()
}

#[track_caller]
fn strip(m: &PathMember, seg: usize, want: [(f64, f64); 4]) {
    let got = &m.member.segs[seg].strip;
    assert_eq!(got.len(), 4);
    for (g, w) in got.iter().zip(want) {
        same_point(*g, v(w.0, w.1));
    }
}

#[track_caller]
fn face(m: &PathMember, name: &str, seg: usize, side: WallSide) {
    let got = m.find_face(name).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((got.seg, got.side), (seg, side), "{name}");
}

// ---- Paths, thickness and justification ----

#[test]
fn justify_says_where_the_body_lies() {
    // Travel east along y = 0: the left is north, the right (the outside) is south.
    let p = path(&[(0.0, 0.0), (5.0, 0.0)], false, &[]);
    for (justify, south, north) in [
        (Justify::Outside, 0.0, 0.2),
        (Justify::Center, -0.1, 0.1),
        (Justify::Inside, -0.2, 0.0),
        (Justify::Left, 0.0, 0.2),
        (Justify::Right, -0.2, 0.0),
    ] {
        let m = PathMember::new(&MemberSpec {
            justify,
            ..spec(&p)
        })
        .unwrap();
        strip(
            &m,
            0,
            [(0.0, south), (5.0, south), (5.0, north), (0.0, north)],
        );
        assert_eq!(Justify::from_word(justify.name()), Some(justify));
    }
    assert_eq!(Justify::from_word("middle"), None);
}

#[test]
fn the_default_justification() {
    assert_eq!(Justify::default_for(true, false), Justify::Outside);
    assert_eq!(Justify::default_for(false, true), Justify::Outside);
    assert_eq!(Justify::default_for(false, false), Justify::Center);
}

#[test]
fn a_rectangle_is_mitred_at_its_corners() {
    let m = made(&rect(8.0, 6.0));
    assert!(m.closed);
    strip(&m, 0, [(0.0, 0.0), (8.0, 0.0), (7.8, 0.2), (0.2, 0.2)]);
    strip(&m, 1, [(8.0, 0.0), (8.0, 6.0), (7.8, 5.8), (7.8, 0.2)]);
    strip(&m, 2, [(8.0, 6.0), (0.0, 6.0), (0.2, 5.8), (7.8, 5.8)]);
    strip(&m, 3, [(0.0, 6.0), (0.0, 0.0), (0.2, 0.2), (0.2, 5.8)]);
    let labels: Vec<_> = m
        .member
        .segs
        .iter()
        .map(|s| s.label.as_deref().unwrap())
        .collect();
    assert_eq!(labels, ["south", "east", "north", "west"]);
    assert_eq!(
        (m.member.base, m.member.top, m.member.level),
        (0.0, Some(2.7), Some(inst(9)))
    );
    // 8 × 6 less 7.6 × 5.6
    within(footprint(&m.member).area(), 48.0 - 42.56, 1e-4);
}

#[test]
fn a_clockwise_outline_is_the_same_wall() {
    let backward = path(
        &[(0.0, 0.0), (0.0, 6.0), (8.0, 6.0), (8.0, 0.0)],
        true,
        &["west", "north", "east", "south"],
    );
    assert_eq!(
        made(&backward).member.segs,
        made(&rect(8.0, 6.0)).member.segs
    );
}

#[test]
fn an_open_path_ends_square_and_turns_with_a_mitre() {
    // Model C's ribbon: east, then north; centred.
    let m = made(&path(&[(3.4, 1.4), (11.6, 1.4), (11.6, 6.8)], false, &[]));
    assert!(!m.closed);
    strip(&m, 0, [(3.4, 1.3), (11.7, 1.3), (11.5, 1.5), (3.4, 1.5)]);
    strip(&m, 1, [(11.7, 1.3), (11.7, 6.8), (11.5, 6.8), (11.5, 1.5)]);
}

#[test]
fn a_mitre_at_sixty_degrees() {
    // Body on the left, a left turn of 60 degrees: the inner faces meet 0.2 · tan 30° short of the corner.
    let (s, c) = (3f64.sqrt() / 2.0, 0.5);
    let m = PathMember::new(&MemberSpec {
        justify: Justify::Left,
        ..spec(&path(
            &[(0.0, 0.0), (4.0, 0.0), (4.0 + 4.0 * c, 4.0 * s)],
            false,
            &[],
        ))
    })
    .unwrap();
    let back = 0.2 / 3f64.sqrt();
    strip(
        &m,
        0,
        [(0.0, 0.0), (4.0, 0.0), (4.0 - back, 0.2), (0.0, 0.2)],
    );
    same_point(m.member.segs[1].strip[3], v(4.0 - back, 0.2));
    same_point(m.member.segs[1].strip[0], v(4.0, 0.0));
}

#[test]
fn edges_change_one_segment() {
    // `edges: { north: { top: 2.4m }, west: { thickness: 30cm } }`
    let edges = [
        (
            "north".into(),
            EdgeChange {
                top: Some(2.4),
                thickness: None,
            },
        ),
        (
            "west".into(),
            EdgeChange {
                thickness: Some(0.3),
                top: None,
            },
        ),
    ];
    let p = rect(8.0, 6.0);
    let m = PathMember::new(&MemberSpec {
        edges: &edges,
        ..spec(&p)
    })
    .unwrap();
    let tops: Vec<_> = m.member.segs.iter().map(|s| s.top).collect();
    assert_eq!(tops, [None, None, Some(2.4), None]);
    assert_eq!(
        seg_tops(&m.member, |_| unreachable!()),
        [2.7, 2.7, 2.4, 2.7]
    );
    // The mitre runs from the outer corner to where the 0.2 m and the 0.3 m face lines meet.
    strip(&m, 3, [(0.0, 6.0), (0.0, 0.0), (0.3, 0.2), (0.3, 5.8)]);
    strip(&m, 0, [(0.0, 0.0), (8.0, 0.0), (7.8, 0.2), (0.3, 0.2)]);
}

#[test]
fn edges_may_be_named_by_compass_or_index_and_must_exist() {
    let p = path(&[(3.4, 1.4), (11.6, 1.4), (11.6, 6.8)], false, &[]);
    let thick = EdgeChange {
        thickness: Some(0.4),
        top: None,
    };
    for (name, seg) in [("south", 0), ("west", 1), ("e1", 1)] {
        let edges = [(name.into(), thick)];
        let m = PathMember::new(&MemberSpec {
            edges: &edges,
            ..spec(&p)
        })
        .unwrap();
        close(m.member.segs[seg].left + m.member.segs[seg].right, 0.4);
        close(
            m.member.segs[1 - seg].left + m.member.segs[1 - seg].right,
            0.2,
        );
    }
    for name in ["southwest", "e2", "front", "south.inside"] {
        let edges = [(name.into(), thick)];
        let e = PathMember::new(&MemberSpec {
            edges: &edges,
            ..spec(&p)
        })
        .unwrap_err();
        assert_eq!(e.diag().code, codes::E_ANCHOR, "{name}");
    }
}

#[test]
fn a_turn_below_one_degree_is_square_to_the_path() {
    // Half a degree at x = 4, the second edge 0.3 m thick: a mitre would run 0.1 / sin 0.5° = 11 m along the wall.
    let (s, c) = 0.5f64.to_radians().sin_cos();
    let edges = [(
        "b".into(),
        EdgeChange {
            thickness: Some(0.3),
            top: None,
        },
    )];
    let p = path(
        &[(0.0, 0.0), (4.0, 0.0), (4.0 + 4.0 * c, 4.0 * s)],
        false,
        &["a", "b"],
    );
    let m = PathMember::new(&MemberSpec {
        edges: &edges,
        justify: Justify::Left,
        ..spec(&p)
    })
    .unwrap();
    // The joint makes a quarter of a degree with the square of either edge.
    let lean = 0.25f64.to_radians().tan();
    same_point(m.member.segs[0].strip[1], v(4.0, 0.0));
    same_point(m.member.segs[0].strip[2], v(4.0 - 0.2 * lean, 0.2));
    let across = m.member.segs[1].strip[3] - v(4.0, 0.0);
    // Left of a left turn is the inside: the second edge starts further on there.
    close(across.dot(v(c, s)), 0.3 * lean);
    close(across.dot(v(-s, c)), 0.3);
}

#[test]
fn collinear_segments_of_two_thicknesses_meet_square() {
    let edges = [(
        "b".into(),
        EdgeChange {
            thickness: Some(0.3),
            top: None,
        },
    )];
    let p = path(&[(0.0, 0.0), (4.0, 0.0), (9.0, 0.0)], false, &["a", "b"]);
    let m = PathMember::new(&MemberSpec {
        edges: &edges,
        ..spec(&p)
    })
    .unwrap();
    strip(&m, 0, [(0.0, -0.1), (4.0, -0.1), (4.0, 0.1), (0.0, 0.1)]);
    strip(
        &m,
        1,
        [(4.0, -0.15), (9.0, -0.15), (9.0, 0.15), (4.0, 0.15)],
    );
}

#[test]
fn a_mitre_of_two_thicknesses_that_does_not_fit_gives_way_to_a_square_joint() {
    // Two degrees at the end of a segment 1 m long: the mitre would need 0.1 / sin 2° = 2.9 m.
    let (s, c) = 2f64.to_radians().sin_cos();
    let edges = [(
        "b".into(),
        EdgeChange {
            thickness: Some(0.3),
            top: None,
        },
    )];
    let p = path(
        &[(0.0, 0.0), (1.0, 0.0), (1.0 + 4.0 * c, 4.0 * s)],
        false,
        &["a", "b"],
    );
    let m = PathMember::new(&MemberSpec {
        edges: &edges,
        justify: Justify::Left,
        ..spec(&p)
    })
    .unwrap();
    let lean = 1f64.to_radians().tan();
    same_point(m.member.segs[0].strip[2], v(1.0 - 0.2 * lean, 0.2));
}

#[test]
fn a_jog_shorter_than_the_wall_is_thick_is_fine() {
    // Two opposite turns: the short piece is a parallelogram.
    let m = PathMember::new(&MemberSpec {
        justify: Justify::Left,
        ..spec(&path(
            &[(0.0, 0.0), (5.0, 0.0), (5.0, 0.1), (9.0, 0.1)],
            false,
            &[],
        ))
    })
    .unwrap();
    strip(&m, 1, [(5.0, 0.0), (5.0, 0.1), (4.8, 0.3), (4.8, 0.2)]);
}

#[test]
fn a_path_that_leaves_a_face_no_length_is_refused() {
    // A bay 0.3 m wide in a wall 0.2 m thick turned inward on both sides: 0.3 − 2 · 0.2 is less than nothing.
    let p = path(
        &[(0.0, 0.0), (0.3, 0.0), (0.3, 3.0), (0.0, 3.0)],
        true,
        &["south", "east", "north", "west"],
    );
    let e = PathMember::new(&spec(&p)).unwrap_err();
    assert_eq!(
        e,
        MemberError::Short {
            edge: "south".into(),
            thickness: 0.2
        }
    );
    let d = e.diag();
    assert_eq!(d.code, codes::E_PATH);
    assert_eq!(
        d.message,
        "south is too short for the corners at its ends: at a thickness of 200.0 mm one of its faces has no length left"
    );
}

#[test]
fn a_bad_path_or_thickness_is_refused() {
    let bow = path(&[(0.0, 0.0), (4.0, 4.0), (4.0, 0.0), (0.0, 4.0)], true, &[]);
    let e = PathMember::new(&spec(&bow)).unwrap_err();
    assert!(
        matches!(e, MemberError::Path(PathError::SelfIntersection { .. })),
        "{e:?}"
    );
    assert_eq!(e.diag().code, codes::E_PATH);
    let p = rect(8.0, 6.0);
    for thickness in [0.0, -0.2, 0.0005, f64::NAN] {
        let e = PathMember::new(&MemberSpec {
            thickness,
            ..spec(&p)
        })
        .unwrap_err();
        assert_eq!(e.diag().code, codes::E_THIN, "{thickness}");
    }
}

#[test]
fn an_open_path_whose_ends_nearly_meet() {
    let gap = |x: f64| {
        made(&path(
            &[(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0), (0.0, x)],
            false,
            &[],
        ))
        .nearly_closed()
    };
    close(gap(0.15).unwrap(), 0.15);
    assert_eq!(gap(0.25), None);
    assert_eq!(made(&rect(8.0, 6.0)).nearly_closed(), None);
}

// ---- Names ----

#[test]
fn labels_name_the_right_of_travel_and_inside_the_other() {
    let m = made(&rect(8.0, 6.0));
    for (i, name) in ["south", "east", "north", "west"].into_iter().enumerate() {
        face(&m, name, i, WallSide::Right);
        face(&m, &format!("{name}.inside"), i, WallSide::Left);
    }
    assert_eq!(
        m.face_names().iter().map(|n| &**n).collect::<Vec<_>>(),
        [
            "south",
            "south.inside",
            "east",
            "east.inside",
            "north",
            "north.inside",
            "west",
            "west.inside"
        ]
    );
    // `shell.front` on a rectangle lists what there is (9.5).
    let miss = m.find_face("front").unwrap_err();
    assert!(!miss.several);
    assert_eq!(miss.fits, m.face_names());
    assert!(m.find_face("southeast").is_err(), "no face looks that way");
    assert!(
        m.find_face("right").is_err(),
        "four segments have no one right"
    );
    assert_eq!(m.only_face(), None);
}

#[test]
fn on_an_open_path_a_compass_word_names_the_face_that_looks_that_way() {
    // `drive_wall`, drawn from south to north and the other way.
    let up = made(&path(&[(15.0, 9.0), (15.0, 14.0)], false, &[]));
    let down = made(&path(&[(15.0, 14.0), (15.0, 9.0)], false, &[]));
    face(&up, "west", 0, WallSide::Left);
    face(&up, "west.inside", 0, WallSide::Right);
    face(&up, "east", 0, WallSide::Right);
    face(&down, "west", 0, WallSide::Right);
    face(&down, "east", 0, WallSide::Left);
    for m in [&up, &down] {
        let west = m.face_anchor(m.find_face("west").unwrap(), 3.1).unwrap();
        same_point(west.frame.z.xy(), v(-1.0, 0.0));
        close(west.frame.origin.x, 14.9);
        assert!(m.find_face("north").is_err());
    }
}

#[test]
fn on_a_closed_path_only_outside_faces_answer_to_a_compass_word() {
    let m = made(&path(
        &[(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)],
        true,
        &[],
    ));
    face(&m, "south", 0, WallSide::Right);
    face(&m, "north", 2, WallSide::Right);
    face(&m, "north.inside", 2, WallSide::Left);
}

#[test]
fn a_compass_word_that_fits_two_faces_is_refused_with_both() {
    // An L has two faces to the north.
    let l = [
        (0.0, 0.0),
        (12.0, 0.0),
        (12.0, 5.0),
        (4.0, 5.0),
        (4.0, 10.0),
        (0.0, 10.0),
    ];
    let m = made(&path(&l, true, &[]));
    let miss = m.find_face("north").unwrap_err();
    assert!(miss.several);
    assert_eq!(
        miss.fits,
        ["e2".into(), "e4".into()] as [orbit_core::Sym; 2]
    );
    assert_eq!(
        miss.to_string(),
        "`north` names more than one face; the choices are `e2`, `e4`"
    );
    let miss = m.find_face("north.inside").unwrap_err();
    assert_eq!(
        miss.fits,
        ["e2.inside".into(), "e4.inside".into()] as [orbit_core::Sym; 2]
    );
    face(&m, "south", 0, WallSide::Right);
}

#[test]
fn a_label_wins_over_a_compass_word() {
    // The edge labelled `north` lies to the south.
    let m = made(&path(
        &[(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)],
        true,
        &["north"],
    ));
    face(&m, "north", 0, WallSide::Right);
    face(&m, "south", 0, WallSide::Right);
}

#[test]
fn a_normal_may_be_twenty_two_and_a_half_degrees_off() {
    let at = |degrees: f64| {
        // Travel at this angle looks to its right at 90 degrees less.
        let to = turned(v(5.0, 0.0), degrees);
        made(&path(&[(0.0, 0.0), (to.x, to.y)], false, &[]))
    };
    face(&at(22.4), "south", 0, WallSide::Right);
    assert!(at(22.4).find_face("southeast").is_err());
    assert!(at(22.6).find_face("south").is_err());
    face(&at(22.6), "southeast", 0, WallSide::Right);
    face(&at(22.6), "northwest", 0, WallSide::Left);
    // On the line between the two, both do.
    face(&at(22.5), "south", 0, WallSide::Right);
    face(&at(22.5), "southeast", 0, WallSide::Right);
}

#[test]
fn compass_words_are_read_in_the_own_frame() {
    // A group turned 90 degrees: its north is the world's west.
    let frame = Frame {
        x: V3::Y,
        y: -V3::X,
        ..Frame::WORLD
    };
    let p = path(&[(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)], true, &[]);
    let m = PathMember::new(&MemberSpec { frame, ..spec(&p) }).unwrap();
    face(&m, "north", 3, WallSide::Right);
    // Mirrored left to right: the face that looks to the world's west is the block's east.
    let frame = Frame {
        x: -V3::X,
        ..Frame::WORLD
    };
    let m = PathMember::new(&MemberSpec { frame, ..spec(&p) }).unwrap();
    face(&m, "east", 3, WallSide::Right);
    face(&m, "north", 2, WallSide::Right);
    // The faces themselves are ordinary right-handed frames.
    let f = m
        .face_anchor(m.find_face("east").unwrap(), 2.7)
        .unwrap()
        .frame;
    assert!(!f.is_reflection());
}

#[test]
fn index_names_are_accepted_and_told_apart() {
    let m = made(&path(
        &[(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)],
        true,
        &["south"],
    ));
    for (name, seg, by_index) in [("e0", 0, true), ("e3", 3, true), ("south", 0, false)] {
        let f = m.find_face(name).unwrap();
        assert_eq!((f.seg, f.by_index), (seg, by_index), "{name}");
    }
    for name in ["e4", "e", "e01", "e+1", "e-1"] {
        assert!(m.find_face(name).is_err(), "{name}");
    }
}

#[test]
fn edges_that_share_a_label_are_numbered_in_path_order() {
    // The parts of a west edge with a gap in it.
    let p = path(
        &[(0.0, 6.0), (0.0, 4.0), (0.0, 2.0), (0.0, 0.0)],
        false,
        &["west", "gap", "west"],
    );
    let m = made(&p);
    face(&m, "west_1", 0, WallSide::Right);
    face(&m, "west_2", 2, WallSide::Right);
    assert_eq!(
        m.find_face("west").unwrap_err().fits,
        ["west_1".into(), "west_2".into()] as [orbit_core::Sym; 2]
    );
    let edges = [(
        "west".into(),
        EdgeChange {
            thickness: Some(0.3),
            top: None,
        },
    )];
    let m = PathMember::new(&MemberSpec {
        edges: &edges,
        ..spec(&p)
    })
    .unwrap();
    let t: Vec<f64> = m.member.segs.iter().map(|s| s.left + s.right).collect();
    assert_eq!(t, [0.3, 0.2, 0.3]);
}

#[test]
fn a_single_segment_has_a_right_and_a_left() {
    let m = made(&path(&[(0.0, 0.0), (5.0, 0.0)], false, &[]));
    face(&m, "right", 0, WallSide::Right);
    face(&m, "left", 0, WallSide::Left);
    assert!(m.face_names().contains(&"left".into()));
    let only = m.only_face().unwrap();
    assert_eq!((only.seg, only.side), (0, WallSide::Right));
}

#[test]
fn a_wing_is_named_by_near_outer_and_far() {
    // `wing(main.south, …, 4m, 1.2m)`: out, along, and back; its body lies inside.
    let p = path(
        &[(2.0, 0.0), (2.0, -1.2), (6.0, -1.2), (6.0, 0.0)],
        false,
        &["near", "outer", "far"],
    );
    let m = PathMember::new(&MemberSpec {
        justify: Justify::Outside,
        ..spec(&p)
    })
    .unwrap();
    strip(&m, 1, [(2.0, -1.2), (6.0, -1.2), (5.8, -1.0), (2.2, -1.0)]);
    let near = m.face_anchor(m.find_face("near").unwrap(), 2.7).unwrap();
    same_point(near.frame.z.xy(), v(-1.0, 0.0));
    face(&m, "south", 1, WallSide::Right);
    // The outside of `near` and the inside of `far` both look west.
    let miss = m.find_face("west").unwrap_err();
    assert_eq!(
        miss.fits,
        ["near".into(), "far.inside".into()] as [orbit_core::Sym; 2]
    );
}

// ---- Frames ----

#[test]
fn a_face_frame_is_the_elevation_of_the_face() {
    let p = rect(8.0, 6.0);
    let m = PathMember::new(&MemberSpec {
        base: 0.5,
        ..spec(&p)
    })
    .unwrap();
    // (name, bottom-left corner seen from outside, left to right, toward the viewer, width)
    for (name, at, x, z, width) in [
        ("south", (0.0, 0.0), (1.0, 0.0), (0.0, -1.0), 8.0),
        ("east", (8.0, 0.0), (0.0, 1.0), (1.0, 0.0), 6.0),
        ("north", (8.0, 6.0), (-1.0, 0.0), (0.0, 1.0), 8.0),
        ("west", (0.0, 6.0), (0.0, -1.0), (-1.0, 0.0), 6.0),
        ("south.inside", (7.8, 0.2), (-1.0, 0.0), (0.0, 1.0), 7.6),
        ("east.inside", (7.8, 5.8), (0.0, -1.0), (-1.0, 0.0), 5.6),
        ("north.inside", (0.2, 5.8), (1.0, 0.0), (0.0, -1.0), 7.6),
        ("west.inside", (0.2, 0.2), (0.0, 1.0), (1.0, 0.0), 5.6),
    ] {
        let a = m.face_anchor(m.find_face(name).unwrap(), 2.7).unwrap();
        assert_eq!(&*a.name, name);
        assert_eq!((a.class, a.owner), (AnchorClass::Face, inst(0)));
        assert!(
            (a.frame.origin - V3::new(at.0, at.1, 0.5)).length() < 1e-9,
            "{name}"
        );
        same_point(a.frame.x.xy(), v(x.0, x.1));
        same_point(a.frame.z.xy(), v(z.0, z.1));
        assert_eq!(a.frame.y, V3::Z);
        assert!(
            (a.frame.x.cross(a.frame.y) - a.frame.z).length() < 1e-12,
            "{name} is left-handed"
        );
        close(a.extent.x, width);
        close(a.extent.y, 2.2);
        let HostForm::Slab { thickness } = a.host else {
            panic!("{:?}", a.host);
        };
        close(thickness, 0.2);
    }
}

#[test]
fn the_faces_of_a_centred_open_path() {
    let m = made(&path(&[(3.4, 1.4), (11.6, 1.4), (11.6, 6.8)], false, &[]));
    let of = |name: &str| m.face_anchor(m.find_face(name).unwrap(), 2.7).unwrap();
    // Between the free end and the corner on that side.
    close(of("south").extent.x, 8.3);
    close(of("north").extent.x, 8.1);
    close(of("east").extent.x, 5.5);
    close(of("west").extent.x, 5.3);
    same_point(of("north").frame.origin.xy(), v(11.5, 1.5));
}

#[test]
fn a_face_plane_contains_its_face() {
    for degrees in [0.0, 30.0, 137.0] {
        let turn = |p: (f64, f64)| {
            let q = turned(v(p.0, p.1), degrees);
            (q.x, q.y)
        };
        let l = [(0.0, 0.0), (6.0, 0.0), (6.0, 3.0)].map(turn);
        let m = made(&path(&l, false, &[]));
        for (i, s) in m.member.segs.iter().enumerate() {
            for side in [WallSide::Right, WallSide::Left] {
                let plane = face_plane(s, side);
                let (a, b) = face_ends(s, side).unwrap();
                close(plane.distance(a.with_z(1.0)), 0.0);
                close(plane.distance(b.with_z(2.0)), 0.0);
                let id = FaceId {
                    seg: i,
                    side,
                    by_index: false,
                };
                assert!((m.face_anchor(id, 2.7).unwrap().frame.z - plane.n).length() < 1e-12);
            }
        }
    }
}

#[test]
fn named_vertices() {
    let m = made(&rect(8.0, 6.0));
    let at = |m: &PathMember, n: &str| m.find_vertex(n);
    assert_eq!(at(&m, "east.start"), Some(V2::new(8.0, 0.0)));
    assert_eq!(at(&m, "east.end"), Some(V2::new(8.0, 6.0)));
    assert_eq!(at(&m, "start"), None, "a closed path has no start");
    assert_eq!(at(&m, "east.middle"), None);
    let open = made(&path(&[(0.0, 0.0), (5.0, 0.0), (5.0, 2.0)], false, &[]));
    assert_eq!(at(&open, "start"), Some(V2::new(0.0, 0.0)));
    assert_eq!(at(&open, "end"), Some(V2::new(5.0, 2.0)));
    assert_eq!(at(&open, "e1.start"), Some(V2::new(5.0, 0.0)));
}

// ---- What other packages read ----

#[test]
fn the_resolved_top_of_each_segment_reaches_the_stairs() {
    let edges = [(
        "north".into(),
        EdgeChange {
            top: Some(2.4),
            thickness: None,
        },
    )];
    let p = rect(8.0, 6.0);
    let m = PathMember::new(&MemberSpec {
        top: None,
        edges: &edges,
        ..spec(&p)
    })
    .unwrap();
    // What the rule of 4.5 made of `auto`, segment by segment.
    let auto = [2.7, 3.1, 9.9, 2.9];
    assert_eq!(seg_tops(&m.member, |i| auto[i]), [2.7, 3.1, 2.4, 2.9]);
    let tops = seg_tops(&m.member, |i| auto[i]);
    let standing = Standing::of_member(&m.member, |i| i.map_or(0.0, |i| tops[i]));
    let high: Vec<f64> = standing.iter().map(|s| s.high).collect();
    assert_eq!(high, tops);
}

#[test]
fn plan_bounds_are_measured_in_any_frame() {
    let m = made(&path(&[(1.0, 1.0), (6.0, 1.0)], false, &[]));
    let b = plan_bounds(&m.member, &Frame::WORLD);
    same_point(b.min, v(1.0, 0.9));
    same_point(b.max, v(6.0, 1.1));
    let frame = Frame {
        origin: V3::new(1.0, 1.0, 5.0),
        x: V3::Y,
        y: -V3::X,
        z: V3::Z,
    };
    let b = plan_bounds(&m.member, &frame);
    same_point(b.min, v(-0.1, -5.0));
    same_point(b.max, v(0.1, 0.0));
}

/// 4.3: "the corners and centre of the plan bounding box in the block's own frame, at its base". An L from 0.5 to 2.7 m whose
/// own frame stands at (2, 1), turned by 90 degrees: its east is north, its north west.
#[test]
fn the_corners_and_the_top_of_the_box_round_a_wall() {
    let p = path(&[(2.0, 1.0), (2.0, 5.0), (-1.0, 5.0)], false, &[]);
    let frame = Frame {
        origin: V3::new(2.0, 1.0, 0.5),
        x: V3::Y,
        y: -V3::X,
        z: V3::Z,
    };
    let made = |frame| {
        PathMember::new(&MemberSpec {
            frame,
            base: 0.5,
            ..spec(&p)
        })
        .unwrap()
    };
    // The body, 200 mm thick, takes x from -1 to 2.1 and y from 1 to 5.1.
    let rows = [
        ("sw", (2.1, 1.0)),
        ("se", (2.1, 5.1)),
        ("ne", (-1.0, 5.1)),
        ("nw", (-1.0, 1.0)),
        ("center", (0.55, 3.05)),
    ];
    let right_handed = |f: &Frame| (f.x.cross(f.y) - f.z).length() < 1e-12;
    let m = made(frame);
    for (name, (x, y)) in rows {
        let a = m.plan_anchor(name, 2.7).unwrap();
        assert!(
            (a.frame.origin - V3::new(x, y, 0.5)).length() < 1e-9,
            "{name}: {:?}",
            a.frame
        );
        assert_eq!(
            (&*a.name, a.class, a.extent),
            (name, AnchorClass::Point, V2::ZERO)
        );
        assert_eq!((a.frame.x, a.frame.y, a.frame.z), (V3::Y, -V3::X, V3::Z));
    }
    let top = m.plan_anchor("top_face", 2.7).unwrap();
    assert!((top.frame.origin - V3::new(2.1, 1.0, 2.7)).length() < 1e-9);
    same_point(top.extent, v(4.1, 3.1));
    assert!(top.frame.z == V3::Z && right_handed(&top.frame) && top.class == AnchorClass::Face);
    // From below the bottom left is the corner at the north end, and its x still runs to the own east.
    let foot = m.plan_anchor("bottom_face", 2.7).unwrap();
    assert!((foot.frame.origin - V3::new(-1.0, 1.0, 0.5)).length() < 1e-9);
    same_point(foot.extent, v(4.1, 3.1));
    assert!(foot.frame.z == -V3::Z && right_handed(&foot.frame));
    assert_eq!(m.plan_anchor("front", 2.7), None);

    // A mirrored block has a reflected frame, whose x runs south here: `sw` is at its low x, and the anchor is right-handed.
    let m = made(Frame { x: -V3::Y, ..frame });
    let sw = m.plan_anchor("sw", 2.7).unwrap();
    assert!((sw.frame.origin - V3::new(2.1, 5.1, 0.5)).length() < 1e-9);
    assert!(right_handed(&sw.frame));
    let top = m.plan_anchor("top_face", 2.7).unwrap();
    assert!(
        right_handed(&top.frame) && (top.frame.origin - V3::new(2.1, 1.0, 2.7)).length() < 1e-9
    );
}

#[test]
fn the_top_path_runs_along_the_middle_of_the_body() {
    let p = path(&[(0.0, 0.0), (6.0, 0.0), (6.0, 3.0)], false, &[]);
    let m = PathMember::new(&MemberSpec {
        justify: Justify::Outside,
        ..spec(&p)
    })
    .unwrap();
    let a = m.top_path(1, 2.4).unwrap();
    // The body lies 200 mm to the left of the way north, which is west.
    assert!((a.frame.origin - V3::new(5.9, 0.0, 2.4)).length() < 1e-9);
    assert_eq!(
        (a.class, a.frame.x, a.frame.z),
        (AnchorClass::Edge, V3::Y, V3::Z)
    );
    close(a.extent.x, 3.0);
    assert_eq!(m.top_path(2, 2.4), None);
}

#[test]
fn what_a_path_is_warned_of() {
    let nearly = [(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0), (0.0, 0.15)];
    let w = made(&path(&nearly, false, &[])).open_warning().unwrap();
    assert_eq!(
        (w.code, w.severity),
        (codes::W_PATH_OPEN, orbit_core::diag::Severity::Warning)
    );
    assert!(w.message.contains("150.0 mm"), "{}", w.message);
    assert_eq!(made(&path(&nearly, true, &[])).open_warning(), None);

    let m = made(&path(
        &[(0.0, 0.0), (5.0, 0.0), (5.0, 3.0)],
        false,
        &["front_wall"],
    ));
    let w = m.index_warning(m.find_face("e1.inside").unwrap()).unwrap();
    assert_eq!(w.code, codes::W_EDGE_INDEX);
    assert!(w.message.contains("`e1`"));
    assert_eq!(m.index_warning(m.find_face("front_wall").unwrap()), None);
}

/// 4.2: "a block placed by a tuple `on B` that lands outside `B`'s plan bounds, when `B`'s own origin is outside them too".
#[test]
fn a_place_measured_from_an_origin_that_lies_outside() {
    // `rect(20m, 14m, at: (4m, 2m))` against the same outline from the origin.
    let away = plan_bounds(
        &made(&path(
            &[(4.0, 2.0), (24.0, 2.0), (24.0, 16.0), (4.0, 16.0)],
            true,
            &[],
        ))
        .member,
        &Frame::WORLD,
    );
    let here = plan_bounds(&made(&rect(20.0, 14.0)).member, &Frame::WORLD);
    let w = outside_warning("yard", &away, v(1.0, 4.0)).unwrap();
    assert_eq!(w.code, codes::W_ON_OUTSIDE);
    assert!(w.message.contains("yard.sw"));
    // Inside it, on its edge, and off a block whose origin is its corner.
    assert_eq!(outside_warning("yard", &away, v(5.0, 4.0)), None);
    assert_eq!(outside_warning("yard", &away, v(4.0, 2.0)), None);
    assert_eq!(outside_warning("yard", &here, v(-1.0, 4.0)), None);
}
