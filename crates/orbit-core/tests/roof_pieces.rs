//! The piece rule of 6.3 on whole outlines: which pieces, which edges, which wings, and what is refused.

#[path = "roof_util.rs"]
mod roof_util;
use roof_util::*;

use orbit_core::diag::codes;
use orbit_core::kinds::roof::part::Remedy;
use orbit_core::kinds::roof::pieces::{PieceRole, MAX_REFLEX};
use orbit_core::kinds::roof::shapes::{RoofShape, RoofSpec};
use orbit_core::kinds::EdgeKind;
use orbit_core::V2;

#[test]
fn roof_6_3_pieces_of_rectilinear_outlines_are_the_maximal_rectangles() {
    let counts = [2, 2, 3, 3, 3, 2, 3, 4];
    for ((name, o), n) in rectilinear().iter().zip(counts) {
        let o = outline(o, 3.0);
        assert_eq!(maximal_rectangles(&points(&o)).len(), n, "{name}");
        pieces_are_the_maximal_rectangles(name, &o);
    }
}

#[test]
fn roof_6_3_a_hip_over_a_rectilinear_outline_is_the_distance_in_the_maximum_norm() {
    for (name, o) in rectilinear() {
        let o = outline(&o, 3.0);
        let poly = points(&o);
        let all = parts(&o, &spec(RoofShape::Hip, 0.5));
        for q in samples(&poly, 0.0, 60)
            .into_iter()
            .filter(|q| in_polygon(&poly, *q))
        {
            let (got, want) = (under(&all, q.x, q.y), 3.0 + 0.5 * max_norm(&poly, q));
            assert!(
                (got - want).abs() < 1e-9,
                "{name} at {q:?}: {got} against {want}"
            );
        }
        no_step(&all, &poly, 0.5);
    }
}

#[test]
fn roof_6_3_outline_edges_keep_their_labels_and_the_rest_is_open() {
    let o = labelled(
        &L,
        &["south", "east", "inner", "neck", "north", "west"],
        3.0,
    );
    let all = parts(&o, &spec(RoofShape::Hip, 0.75));
    let bar = all
        .iter()
        .find(|p| p.footprint.contains(&v(12.0, 0.0)))
        .unwrap();
    let kinds: Vec<(&str, EdgeKind)> = bar
        .edges
        .iter()
        .map(|e| (e.label.as_deref().unwrap(), e.kind))
        .collect();
    let at = kinds.iter().position(|k| k.0 == "south").unwrap();
    let kinds: Vec<_> = kinds
        .iter()
        .cycle()
        .skip(at)
        .take(kinds.len())
        .copied()
        .collect();
    assert_eq!(
        kinds,
        [
            ("south", EdgeKind::Eave),
            ("east", EdgeKind::Eave),
            ("inner", EdgeKind::Eave),
            ("inner", EdgeKind::Open),
            ("west", EdgeKind::Eave),
        ]
    );
    // The open stretch has the pitch and plate of the edge whose line it is on, but no strip; the west one ends where
    // the piece does.
    let open = bar.edges.iter().find(|e| e.kind == EdgeKind::Open).unwrap();
    assert_eq!((open.a, open.b), (v(4.0, 5.0), v(0.0, 5.0)));
    assert_eq!((open.pitch, open.plate), (0.75, 3.0));
    let west = edge(bar, "west");
    assert_eq!((west.a, west.b), (v(0.0, 5.0), v(0.0, 0.0)));
    // Four strips and four corners: the one at (0,5) is made, since it lies on the outline.
    assert_eq!(bar.ring.len(), 8);
    has_polygon(
        &bar.ring,
        &[(0.0, 5.0), (0.0, 5.3), (-0.3, 5.3), (-0.3, 5.0)],
    );
}

#[test]
fn roof_6_3_edges_on_different_lines_may_differ() {
    // Different pitches on different lines are no conflict: the L with a steep south side.
    let mut o = outline(&L, 3.0);
    o[0].set.pitch = Some(1.0);
    o[2].set.plate = Some(3.4);
    let all = parts(&o, &spec(RoofShape::Hip, 0.75));
    close(under(&all, 8.0, 0.5), 3.5);
    close(under(&all, 8.0, 4.9), 3.4 + 0.075);
}

#[test]
fn roof_6_3_edges_on_one_line_that_face_opposite_ways_do_not_conflict() {
    // The Z: the top of the lower bar and the bottom of the upper one are both on y = 4, with different plates.
    let z = &rectilinear()[3].1;
    let mut o = outline(z, 3.0);
    assert_eq!((o[2].at, o[6].at), (v(8.0, 4.0), v(5.0, 4.0)));
    o[2].set.plate = Some(3.5);
    let all = parts(&o, &spec(RoofShape::Hip, 0.75));
    assert_eq!(all.len(), 3);
    close(under(&all, 12.0, 4.1), 3.575);
    close(under(&all, 1.0, 3.9), 3.075);
}

#[test]
fn roof_6_3_a_side_split_into_collinear_edges_is_one_side() {
    // The south wall in two segments, and a vertex in the middle of the west side.
    let o = [
        (6.0, 0.0),
        (12.0, 0.0),
        (12.0, 5.0),
        (4.0, 5.0),
        (4.0, 10.0),
        (0.0, 10.0),
        (0.0, 3.0),
        (0.0, 0.0),
    ];
    let o = outline(&o, 3.0);
    pieces_are_the_maximal_rectangles("split L", &o);
    for p in parts(&o, &spec(RoofShape::Hip, 0.75)) {
        assert_eq!(p.footprint.len(), 4);
        assert_eq!(p.surfaces().slopes.len(), 4);
    }
    // On a convex outline too, where the first edge starts mid-side.
    let o = outline(
        &[(6.0, 0.0), (12.0, 0.0), (12.0, 5.0), (0.0, 5.0), (0.0, 0.0)],
        3.0,
    );
    let p = part(&o, &spec(RoofShape::Hip, 0.75));
    assert_eq!(
        (p.footprint.len(), p.edges.len(), p.surfaces().slopes.len()),
        (4, 5, 4)
    );
    assert_eq!(p.ring.len(), 9);
}

#[test]
fn roof_6_3_more_than_eight_inside_corners_are_too_complex() {
    // A stair of n steps has n − 1 inside corners.
    let stair = |n: usize| {
        let mut o = vec![(0.0, 0.0), (n as f64, 0.0)];
        for i in 0..n {
            o.push(((n - i) as f64, (i + 1) as f64));
            if i + 1 < n {
                o.push(((n - i - 1) as f64, (i + 1) as f64));
            }
        }
        o.push((0.0, n as f64));
        o
    };
    let fits = outline(&stair(MAX_REFLEX + 1), 3.0);
    assert_eq!(
        parts(&fits, &spec(RoofShape::Hip, 0.5)).len(),
        MAX_REFLEX + 1
    );
    pieces_are_the_maximal_rectangles("nine steps", &fits);
    let e = build(
        &outline(&stair(MAX_REFLEX + 2), 3.0),
        &spec(RoofShape::Hip, 0.5),
    )
    .unwrap_err();
    assert_eq!(e.code, codes::E_ROOF_COMPLEX);
    assert_eq!(e.remedies, [Remedy::ExplicitParts]);
    assert!(e.message.contains("9 inside corners"), "{e}");
    // A roof of one plane is never divided, so it is not refused.
    for shape in [RoofShape::Flat, RoofShape::Shed] {
        assert!(build(&outline(&stair(MAX_REFLEX + 2), 3.0), &RoofSpec::new(shape)).is_ok());
    }
}

#[test]
fn roof_6_3_a_gable_on_a_t_and_a_u_has_the_wings_a_builder_expects() {
    let gable = spec(RoofShape::Gable, 0.75);
    // T: the bar is 12 by 4 and the stem 4 by 9, so the bar, the larger, is the main part.
    let t = build(&outline(&rectilinear()[1].1, 3.0), &gable).unwrap();
    assert_eq!(t.len(), 2);
    has_polygon(
        &[t[0].part.footprint.clone()],
        &[(0.0, 5.0), (12.0, 5.0), (12.0, 9.0), (0.0, 9.0)],
    );
    has_polygon(
        &[t[1].part.footprint.clone()],
        &[(4.0, 0.0), (8.0, 0.0), (8.0, 5.0), (4.0, 5.0)],
    );
    assert_eq!(t[1].role, PieceRole::Wing { into: v(0.0, 1.0) });
    // The main eave beneath the stem is open between two stretches of eave.
    let south: Vec<EdgeKind> = t[0]
        .part
        .edges
        .iter()
        .filter(|e| e.a.y == 5.0 && e.b.y == 5.0)
        .map(|e| e.kind)
        .collect();
    assert_eq!(south, [EdgeKind::Eave, EdgeKind::Open, EdgeKind::Eave]);

    // U: the base is the main part, both arms are wings.
    let u = build(&outline(&rectilinear()[2].1, 3.0), &gable).unwrap();
    assert_eq!(u.len(), 3);
    assert_eq!(u[0].role, PieceRole::Main);
    let wings: Vec<Vec<V2>> = u[1..].iter().map(|p| p.part.footprint.clone()).collect();
    has_polygon(&wings, &[(0.0, 5.0), (3.0, 5.0), (3.0, 8.0), (0.0, 8.0)]);
    has_polygon(
        &wings,
        &[(10.0, 5.0), (14.0, 5.0), (14.0, 9.0), (10.0, 9.0)],
    );
    for w in &u[1..] {
        assert_eq!(w.role, PieceRole::Wing { into: v(0.0, -1.0) });
        assert_eq!(edges_of(&w.part, EdgeKind::Eave).len(), 2);
        assert_eq!(edges_of(&w.part, EdgeKind::Gable).len(), 1);
        assert_eq!(edges_of(&w.part, EdgeKind::Open).len(), 1);
    }
    // Main and wings share no area and leave none out.
    let whole: f64 = u.iter().map(|p| area(&p.part.footprint)).sum();
    close(whole, area(&points(&outline(&rectilinear()[2].1, 3.0))));
}

#[test]
fn roof_6_3_a_gable_refuses_what_is_not_a_main_part_with_wings() {
    let gable = spec(RoofShape::Gable, 0.75);
    // The H is a post with a bar on it, but the far post does not touch the main part. The wings of the stepped
    // outline would lie in each other. The Z's upper bar runs past the end of the lower one.
    for (i, why) in [
        (4, "does not meet"),
        (3, "past the end"),
        (7, "another wing"),
        (5, "both sides"),
    ] {
        let (name, o) = &rectilinear()[i];
        let e = build(&outline(o, 3.0), &gable).unwrap_err();
        assert_eq!(e.code, codes::E_ROOF_GABLE_COMPLEX, "{name}");
        assert!(e.message.contains(why), "{name}: {e}");
        assert_eq!(e.remedies.first(), Some(&Remedy::Hip));
        assert_eq!(e.remedies.last(), Some(&Remedy::ExplicitParts));
    }
}

#[test]
fn roof_6_3_overrides_shape_a_wing_and_an_end() {
    // A hipped east end on the main part, a wing with its own overhang.
    let mut o = outline(&L, 3.0);
    o[1].set.kind = Some(EdgeKind::Eave);
    o[4].set.overhang = Some(0.9);
    let all = build(&o, &spec(RoofShape::Gable, 0.75)).unwrap();
    close(all[0].part.surfaces().under(v(11.9, 2.5)), 3.075);
    close(all[0].part.surfaces().under(v(0.1, 2.5)), 3.0 + 0.75 * 2.5);
    assert!(all[1].part.covers(v(2.0, 10.89)) && !all[1].part.covers(v(2.0, 10.91)));
}

#[test]
fn roof_6_2_a_percentage_break_is_one_height_over_the_whole_assembly() {
    // Gambrel on the L: 35% of half the main part's 5 m. Mansard: 20% of the shortest half-span, 2 m.
    let g = build(&outline(&L, 3.0), &RoofSpec::new(RoofShape::Gambrel)).unwrap();
    for p in &g {
        for e in p.part.edges.iter().filter(|e| e.bears_plane()) {
            let (s, b) = e.upper.unwrap();
            close(s, 7.0 / 12.0);
            close(b, 0.35 * 2.5);
        }
    }
    let m = parts(&outline(&L, 3.0), &RoofSpec::new(RoofShape::Mansard));
    for e in m.iter().flat_map(|p| &p.edges) {
        close(e.upper.unwrap().1, 0.2 * 2.0);
    }
}

#[test]
fn roof_5_3_an_outline_that_is_not_normalised_is_refused() {
    let cases: [(&str, &[(f64, f64)]); 6] = [
        ("two edges", &[(0.0, 0.0), (4.0, 0.0)]),
        (
            "clockwise",
            &[(0.0, 0.0), (0.0, 4.0), (4.0, 4.0), (4.0, 0.0)],
        ),
        (
            "a bow tie",
            &[(0.0, 0.0), (4.0, 4.0), (4.0, 0.0), (0.0, 4.0)],
        ),
        (
            "a short edge",
            &[(0.0, 0.0), (4.0, 0.0), (4.0, 0.0005), (0.0, 4.0)],
        ),
        ("a fold", &[(0.0, 0.0), (4.0, 0.0), (2.0, 0.0), (2.0, 4.0)]),
        ("no number", &[(0.0, 0.0), (f64::NAN, 0.0), (2.0, 4.0)]),
    ];
    for (name, o) in cases {
        for shape in [RoofShape::Hip, RoofShape::Flat] {
            let e = build(&outline(o, 3.0), &RoofSpec::new(shape)).unwrap_err();
            assert_eq!(e.code, codes::E_PATH, "{name}: {e}");
        }
    }
}

/// A 12 m by 5 m house whose south wall has a vertex `k` off the straight line at its middle.
fn kinked(k: f64) -> Vec<orbit_core::kinds::roof::shapes::OutlineEdge> {
    outline(
        &[(0.0, 0.0), (6.0, k), (12.0, 0.0), (12.0, 5.0), (0.0, 5.0)],
        3.0,
    )
}

#[test]
fn roof_6_3_a_gable_takes_a_kinked_wall_for_one_eave() {
    // Up to about T_IN over the length both pieces are the same rectangle, and there is no wing.
    for k in [1e-7, 2e-6, 5e-6, 1e-5] {
        let all = build(&kinked(k), &spec(RoofShape::Gable, 0.75)).unwrap();
        assert_eq!(all.len(), 1, "{k}");
        let south: f64 = edges_of(&all[0].part, EdgeKind::Eave)
            .iter()
            .filter(|(_, a, b)| a.y.max(b.y) < 1.0)
            .map(|(_, a, b)| (*b - *a).length())
            .sum();
        within(south, 12.0, 1e-6);
    }
    // A bend that can be seen leaves no rectangle.
    let e = build(&kinked(0.01), &spec(RoofShape::Gable, 0.75)).unwrap_err();
    assert_eq!(e.code, codes::E_ROOF_GABLE_COMPLEX);
}

#[test]
fn roof_6_3_a_kinked_wall_of_a_gable_has_one_pitch_and_one_plate() {
    let s = spec(RoofShape::Gable, 0.75);
    let mut o = kinked(5e-6);
    o[0].set.pitch = Some(0.5);
    let e = build(&o, &s).unwrap_err();
    assert_eq!(e.code, codes::E_ROOF_EDGE_CONFLICT, "{e}");
    o[1].set.pitch = Some(0.5);
    assert_eq!(build(&o, &s).unwrap().len(), 1);
}

#[test]
fn roof_6_2_a_sliver_of_a_piece_does_not_lower_the_break_of_a_mansard() {
    // One corner of the L 3 mm out of line gives pieces millimetres wide; the break stays at 20% of 2 m.
    let mansard = RoofSpec::new(RoofShape::Mansard);
    for (i, dx) in [(3, 0.003), (3, -0.003), (4, 0.003), (4, -0.003)] {
        let mut l = L;
        l[i].0 += dx;
        for e in parts(&outline(&l, 3.0), &mansard)
            .iter()
            .flat_map(|p| &p.edges)
        {
            within(e.upper.unwrap().1, 0.2 * 2.0, 0.001);
        }
    }
}

#[test]
fn roof_6_3_ties_between_rectangles_go_by_position() {
    // Two arms of 10 m by 4 m: both have their low corner at the origin, and the centre of the one along x is lower.
    let l = [
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0, 4.0),
        (4.0, 4.0),
        (4.0, 10.0),
        (0.0, 10.0),
    ];
    for start in 0..l.len() {
        let mut l = l.to_vec();
        l.rotate_left(start);
        let all = build(&outline(&l, 3.0), &spec(RoofShape::Gable, 0.75)).unwrap();
        assert!(matches!(all[0].role, PieceRole::Main));
        has_polygon(
            &[all[0].part.footprint.clone()],
            &[(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (0.0, 4.0)],
        );
    }
}
