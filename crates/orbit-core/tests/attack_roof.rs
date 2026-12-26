//! Adversarial tests of the roof track (section 6). Expected values are computed here from the spec's own statements,
//! never by calling the code under test for them.
//!
//! Written by the reviewer of the track. Under "Finding" are those that failed when they were written: the hips over
//! outlines with a slight bend or slightly out of square (`E-INTERNAL`), the gable beside a kink of a few micrometres (an
//! eave without its overhang), the main part of a gable that depended on the starting vertex, and the empty faces under a
//! turned frame. `roof_outlines.rs` takes the first further, on random outlines.

use orbit_core::diag::codes;
use orbit_core::kinds::roof::dormer::{dormer_layout, DormerSpec};
use orbit_core::kinds::roof::layout::{assemble, sloped_area, Assembled, RoofMember};
use orbit_core::kinds::roof::part::{shell_at, RoofError};
use orbit_core::kinds::roof::shapes::{OutlineEdge, Pitch, RoofShape, RoofSpec};
use orbit_core::kinds::roof::skylight::{place_skylight, FaceRect, InTheWay};
use orbit_core::kinds::{EdgeKind, RoofFace, RoofLayout};
use orbit_core::{Frame, InstId, V2, V3};

fn v(x: f64, y: f64) -> V2 {
    V2::new(x, y)
}

fn outline(points: &[(f64, f64)], plate: f64) -> Vec<OutlineEdge> {
    points
        .iter()
        .map(|p| OutlineEdge::new(None, v(p.0, p.1), plate))
        .collect()
}

fn spec(shape: RoofShape, pitch: f64) -> RoofSpec {
    RoofSpec {
        pitch: Some(Pitch::Slope(pitch)),
        ..RoofSpec::new(shape)
    }
}

fn member(points: &[(f64, f64)], plate: f64, s: RoofSpec) -> RoofMember {
    RoofMember::new(InstId(1), "r", outline(points, plate), s)
}

fn pairs<T>(items: &[T]) -> impl Iterator<Item = (&T, &T)> {
    items.iter().zip(items.iter().cycle().skip(1))
}

fn poly(points: &[(f64, f64)]) -> Vec<V2> {
    points.iter().map(|p| v(p.0, p.1)).collect()
}

/// Inside a simple polygon, by the winding number.
fn in_polygon(poly: &[V2], q: V2) -> bool {
    let turn: f64 = pairs(poly)
        .map(|(a, b)| {
            let (p, r) = (*a - q, *b - q);
            p.cross(r).atan2(p.dot(r))
        })
        .sum();
    turn.abs() > std::f64::consts::PI
}

/// The distance from a point to a rectilinear outline in the maximum norm.
fn max_norm(poly: &[V2], q: V2) -> f64 {
    pairs(poly)
        .map(|(a, b)| {
            let gap = |q: f64, a: f64, b: f64| (a.min(b) - q).max(q - a.max(b)).max(0.0);
            gap(q.x, a.x, b.x).max(gap(q.y, a.y, b.y))
        })
        .fold(f64::INFINITY, f64::min)
}

/// Positive inside, negative outside.
fn signed_max_norm(poly: &[V2], q: V2) -> f64 {
    let d = max_norm(poly, q);
    if in_polygon(poly, q) {
        d
    } else {
        -d
    }
}

fn grid(poly: &[V2], beyond: f64, n: usize) -> Vec<V2> {
    let (mut lo, mut hi) = (v(f64::MAX, f64::MAX), v(f64::MIN, f64::MIN));
    for p in poly {
        lo = v(lo.x.min(p.x), lo.y.min(p.y));
        hi = v(hi.x.max(p.x), hi.y.max(p.y));
    }
    let (lo, size) = (lo - v(beyond, beyond), hi - lo + v(beyond, beyond) * 2.0);
    let at = |i: usize| (i as f64 + 0.4871) / n as f64;
    (0..n * n)
        .map(|k| lo + v(size.x * at(k % n), size.y * at(k / n)))
        .collect()
}

const L: [(f64, f64); 6] = [
    (0.0, 0.0),
    (12.0, 0.0),
    (12.0, 5.0),
    (4.0, 5.0),
    (4.0, 10.0),
    (0.0, 10.0),
];

fn shapes() -> Vec<(&'static str, Vec<(f64, f64)>)> {
    let o = |p: &[(i32, i32)]| p.iter().map(|(x, y)| (*x as f64, *y as f64)).collect();
    vec![
        ("L", L.to_vec()),
        (
            "T",
            o(&[
                (4, 0),
                (8, 0),
                (8, 5),
                (12, 5),
                (12, 9),
                (0, 9),
                (0, 5),
                (4, 5),
            ]),
        ),
        (
            "U",
            o(&[
                (0, 0),
                (14, 0),
                (14, 9),
                (10, 9),
                (10, 5),
                (3, 5),
                (3, 8),
                (0, 8),
            ]),
        ),
        (
            "Z",
            o(&[
                (0, 0),
                (8, 0),
                (8, 4),
                (13, 4),
                (13, 9),
                (5, 9),
                (5, 4),
                (0, 4),
            ]),
        ),
        (
            "H",
            o(&[
                (0, 0),
                (4, 0),
                (4, 4),
                (9, 4),
                (9, 0),
                (12, 0),
                (12, 11),
                (9, 11),
                (9, 7),
                (4, 7),
                (4, 11),
                (0, 11),
            ]),
        ),
        (
            "plus",
            o(&[
                (4, 0),
                (8, 0),
                (8, 4),
                (12, 4),
                (12, 7),
                (8, 7),
                (8, 11),
                (4, 11),
                (4, 7),
                (0, 7),
                (0, 4),
                (4, 4),
            ]),
        ),
        (
            "notched",
            o(&[
                (0, 0),
                (12, 0),
                (12, 8),
                (7, 8),
                (7, 6),
                (5, 6),
                (5, 8),
                (0, 8),
            ]),
        ),
        (
            "stepped",
            o(&[
                (0, 0),
                (12, 0),
                (12, 3),
                (9, 3),
                (9, 5),
                (6, 5),
                (6, 7),
                (3, 7),
                (3, 9),
                (0, 9),
            ]),
        ),
    ]
}

fn show(r: &Result<Assembled, RoofError>) -> String {
    match r {
        Ok(a) => format!(
            "ok parts={} faces={} notes={:?}",
            a.layout.parts.len(),
            a.layout.faces.len(),
            a.notes.iter().map(|n| n.code).collect::<Vec<_>>()
        ),
        Err(e) => format!("{e}"),
    }
}

fn area(p: &[V2]) -> f64 {
    pairs(p).map(|(a, b)| a.x * b.y - a.y * b.x).sum::<f64>() / 2.0
}

fn perimeter(p: &[V2]) -> f64 {
    pairs(p).map(|(a, b)| (*b - *a).length()).sum()
}

/// The distance from a point to the boundary of a convex counter-clockwise polygon: negative outside it.
fn depth_in(piece: &[V2], q: V2) -> f64 {
    pairs(piece)
        .map(|(a, b)| (*b - *a).cross(q - *a) / (*b - *a).length())
        .fold(f64::INFINITY, f64::min)
}

/// 6.3, hip: "the assembly's underside is `plate + s·D(x, y)`, with `D` the largest distance from the point to the
/// boundary of a piece that contains it".
fn hip_under(pieces: &[Vec<V2>], plate: f64, s: f64, q: V2) -> f64 {
    plate
        + s * pieces
            .iter()
            .map(|p| depth_in(p, q))
            .fold(f64::MIN, f64::max)
}

// ---- Finding: a hip over an outline with a slight bend, or slightly out of square, is E-INTERNAL ----

/// A 12 m by 5 m house whose south wall bends inward by `k` at its middle. It has one reflex vertex, so by the piece
/// rule of 6.3 two pieces: the outline on the inner side of each of the two south edge lines.
fn bent(k: f64) -> (Vec<(f64, f64)>, Vec<Vec<V2>>) {
    let outline = vec![(0.0, 0.0), (6.0, k), (12.0, 0.0), (12.0, 5.0), (0.0, 5.0)];
    let pieces = vec![
        vec![v(0.0, 0.0), v(12.0, 2.0 * k), v(12.0, 5.0), v(0.0, 5.0)],
        vec![v(0.0, 2.0 * k), v(12.0, 0.0), v(12.0, 5.0), v(0.0, 5.0)],
    ];
    (outline, pieces)
}

fn check_bent(k: f64) -> Result<(), String> {
    let (pts, pieces) = bent(k);
    let built = assemble(&[member(&pts, 3.0, spec(RoofShape::Hip, 0.75))]);
    let a = built.map_err(|e| format!("bend of {k} m: {e}"))?;
    let outline = poly(&pts);
    for q in grid(&outline, 0.0, 23) {
        if !in_polygon(&outline, q) {
            continue;
        }
        let want = hip_under(&pieces, 3.0, 0.75, q);
        match shell_at(&a.layout.parts, q) {
            Some((u, _)) if (u - want).abs() <= 1e-6 => {}
            got => {
                return Err(format!(
                    "bend of {k} m: at {q:?} the underside is {got:?}, not {want}"
                ))
            }
        }
    }
    Ok(())
}

/// The control: with a bend of half a metre the code agrees with the piece rule, so the oracle is the right one.
#[test]
fn a_hip_over_a_wall_with_a_clear_bend_follows_the_piece_rule() {
    for k in [0.25, 0.5, 1.0] {
        check_bent(k).unwrap();
    }
}

/// 6.3 gives every outline with at most 8 reflex vertices its pieces and refuses none of them; 2.8 keeps `E-INTERNAL`
/// for bugs. A wall 1 mm, 1 cm or 2 cm out of straight over 12 m is an ordinary surveyed outline.
#[test]
fn a_hip_over_a_wall_with_a_slight_bend_is_a_roof() {
    let failed: Vec<String> = [2e-5, 1e-4, 1e-3, 5e-3, 1e-2, 2e-2]
        .into_iter()
        .filter_map(|k| check_bent(k).err())
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The same on rectilinear plans with one corner a few millimetres off: the T, the H and the plus of 6.3.
#[test]
fn a_hip_over_an_outline_slightly_out_of_square_is_a_roof() {
    let mut failed = Vec::new();
    for (name, pts) in shapes() {
        for corner in 0..pts.len() {
            for off in [(0.002, 0.0), (0.0, 0.002), (0.004, -0.003)] {
                let mut moved = pts.clone();
                moved[corner].0 += off.0;
                moved[corner].1 += off.1;
                let outline = poly(&moved);
                match assemble(&[member(&moved, 3.0, spec(RoofShape::Hip, 0.75))]) {
                    Ok(a) => {
                        // Whatever the pieces are, the roof covers every point inside the walls.
                        let bare = grid(&outline, 0.0, 29)
                            .into_iter()
                            .filter(|q| {
                                in_polygon(&outline, *q) && shell_at(&a.layout.parts, *q).is_none()
                            })
                            .count();
                        if bare > 0 {
                            failed.push(format!(
                                "{name}, corner {corner} moved by {off:?}: {bare} points bare"
                            ));
                        }
                    }
                    Err(e) => failed.push(format!("{name}, corner {corner} moved by {off:?}: {e}")),
                }
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} outlines refused:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

/// A free outline of eight walls with two inside corners: one of 245 degrees, and one of 180.04 degrees, where a wall
/// 18 m long bends by 0.04 degrees (6 mm out of straight). Found by a random search over outlines of this kind, of which
/// about one in fifty is refused in this way.
#[test]
fn a_hip_over_a_free_outline_with_two_inside_corners_is_a_roof() {
    let pts = [
        (9.773455607106378, 0.8252403169708664),
        (4.005698373231668, 6.943423784257389),
        (-5.784161897480631, 8.736458922337562),
        (-3.890996367256049, 2.068927800964335),
        (-9.848025177478124, -3.0122443865973736),
        (-6.505879311203042, -9.61747323657294),
        (2.7194127661093574, -5.174754760429109),
        (10.246910100678267, -1.5557086318727522),
    ];
    assert!(area(&poly(&pts)) > 0.0, "counter-clockwise");
    let built = assemble(&[member(&pts, 3.0, spec(RoofShape::Hip, 0.5))]);
    assert!(built.is_ok(), "{}", show(&built));
}

// ---- Finding: a gable beside a kink of a few micrometres loses the overhang of half its eave ----

/// The south wall has a vertex 2 µm or 5 µm off the straight line: more than `T_ON` apart at the far end, so two lines,
/// yet both pieces are rectangles within `T_IN` (6.3). Either answer of 6.3 is acceptable: one gable part with its eave
/// and overhang along the whole wall, or `E-ROOF-GABLE-COMPLEX`. A roof whose eave has no overhang over half the wall
/// is neither (6.1: every eave edge has its strip).
#[test]
fn a_gable_beside_a_kink_of_a_few_micrometres_keeps_its_eave_or_is_refused() {
    let mut failed = Vec::new();
    for k in [2e-6, 5e-6] {
        let (pts, _) = bent(k);
        match assemble(&[member(&pts, 3.0, spec(RoofShape::Gable, 0.75))]) {
            Err(e) => assert_eq!(e.code, codes::E_ROOF_GABLE_COMPLEX, "{e}"),
            Ok(a) => {
                // 150 mm outside the wall, in the middle of the 300 mm overhang: the eave plane, 0.75 x 0.15 below the plate.
                for x in [1.0, 3.0, 5.0, 7.0, 9.0, 11.0] {
                    match shell_at(&a.layout.parts, v(x, -0.15)) {
                        Some((u, _)) if (u - 2.8875).abs() <= 1e-4 => {}
                        got => failed.push(format!(
                            "kink of {k} m: under the eave at x = {x} there is {got:?}"
                        )),
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

// ---- Finding: the main part of a gable depends on the vertex the outline starts at ----

/// An L with two equal arms, 10 m by 4 m each. Both rectangles have the same span and the same area, so 6.3 decides by
/// position. Whatever that picks, it is a property of the plan: the same walls listed from another corner are the same
/// house. With the bar along x as the main part the ridge passes over (0.5, 2) at plate + 0.75 x 2 and the west end is a
/// gable; with the bar along y the west side is an eave and the underside there is at plate + 0.75 x 0.5.
#[test]
fn the_main_part_of_a_gable_does_not_depend_on_where_the_outline_starts() {
    let l = [
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0, 4.0),
        (4.0, 4.0),
        (4.0, 10.0),
        (0.0, 10.0),
    ];
    let mut seen = Vec::new();
    for start in 0..l.len() {
        let mut pts = l.to_vec();
        pts.rotate_left(start);
        let a = assemble(&[member(&pts, 3.0, spec(RoofShape::Gable, 0.75))]).unwrap();
        let under = |q: V2| shell_at(&a.layout.parts, q).unwrap().0;
        let (west, south) = (under(v(0.5, 2.0)), under(v(2.0, 0.5)));
        for u in [west, south] {
            assert!((u - 4.5).abs() < 1e-9 || (u - 3.375).abs() < 1e-9, "{u}");
        }
        seen.push((start, west, south));
    }
    let first = seen[0];
    assert!(
        seen.iter()
            .all(|s| (s.1 - first.1).abs() < 1e-9 && (s.2 - first.2).abs() < 1e-9),
        "the underside at (0.5, 2) and at (2, 0.5), by starting vertex: {seen:?}"
    );
}

// ---- Finding: empty faces appear when the roof is turned ----

fn turned_frame(deg: f64, mirror: bool) -> Frame {
    let (sin, cos) = deg.to_radians().sin_cos();
    Frame {
        origin: V3::new(3.3, -7.7, 0.0),
        x: V3::new(cos, sin, 0.0),
        y: V3::new(-sin, cos, 0.0) * if mirror { -1.0 } else { 1.0 },
        z: V3::Z,
    }
}

/// 2.7: `faces` is the top surface as trimmed, one entry per (part, plane); 5.2: a residue narrower than `T_IN` is not a
/// piece; 6.3: a house in a rotated group decomposes exactly as it does unrotated. A hip over the L has two pieces, the
/// 12 by 5 bar and the 4 by 10 bar. The first shows its four planes. Of the second, the south plane is the first's own
/// south plane and the earlier part has it, which leaves west, north and east: seven faces, in any frame.
#[test]
fn no_face_is_empty_and_their_number_does_not_depend_on_the_frame() {
    let mut failed = Vec::new();
    let mut check = |what: String, a: &Assembled| {
        let empty: Vec<usize> = (0..a.layout.faces.len())
            .filter(|i| a.layout.faces[*i].plan.iter().map(|p| area(p)).sum::<f64>() < 1e-6)
            .collect();
        if a.layout.faces.len() != 7 || !empty.is_empty() {
            failed.push(format!(
                "{what}: {} faces, of no area: {empty:?}",
                a.layout.faces.len()
            ));
        }
    };
    for deg in [0.0, 1.0, 30.0, 45.0, 60.0, 89.0, 90.0, 133.7, 180.0, 270.0] {
        for mirror in [false, true] {
            let m = RoofMember {
                frame: turned_frame(deg, mirror),
                ..member(&L, 3.0, spec(RoofShape::Hip, 0.75))
            };
            check(
                format!("frame turned {deg} degrees, mirrored: {mirror}"),
                &assemble(&[m]).unwrap(),
            );
        }
        // and with the outline itself drawn at that angle
        let (sin, cos) = deg.to_radians().sin_cos();
        let drawn: Vec<(f64, f64)> = L
            .iter()
            .map(|p| (p.0 * cos - p.1 * sin, p.0 * sin + p.1 * cos))
            .collect();
        check(
            format!("outline drawn at {deg} degrees"),
            &assemble(&[member(&drawn, 3.0, spec(RoofShape::Hip, 0.75))]).unwrap(),
        );
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

// ---- Regression tests: these pass ----

/// 6.3: on a rectilinear outline the hip's underside is `plate + s·D` with `D` the distance to the outline in the maximum
/// norm, "over the walls as well as inside them", so through the overhang too; and the roof ends where the overhang does.
#[test]
fn hip_undersides_are_the_max_norm_distance_over_walls_and_overhangs() {
    for (name, pts) in shapes() {
        let outline = poly(&pts);
        for o in [0.3, 1.0, 2.5] {
            let s = 0.75;
            let a = assemble(&[member(
                &pts,
                3.0,
                RoofSpec {
                    overhang: Some(o),
                    ..spec(RoofShape::Hip, s)
                },
            )])
            .unwrap();
            for q in grid(&outline, o + 0.5, 67) {
                let d = signed_max_norm(&outline, q);
                let got = shell_at(&a.layout.parts, q);
                if d > -o + 1e-4 {
                    let (u, t) =
                        got.unwrap_or_else(|| panic!("{name}, overhang {o}: no roof at {q:?}"));
                    assert!(
                        (u - 3.0 - s * d).abs() < 1e-9,
                        "{name}, overhang {o}: underside {u} at {q:?}"
                    );
                    assert!(
                        (t - u - 0.25 * 1.25).abs() < 1e-9,
                        "{name}: the shell is T·sqrt(1 + s²) thick at {q:?}"
                    );
                } else if d < -o - 1e-4 {
                    assert!(
                        got.is_none(),
                        "{name}, overhang {o}: roof beyond the overhang at {q:?}"
                    );
                }
            }
            assert!(
                a.notes.is_empty(),
                "{name}: {:?}",
                a.notes.iter().map(|n| n.code).collect::<Vec<_>>()
            );
        }
    }
}

/// 6.2: a mansard is a hip with two pitches per eave, 36:12 then 3:12, breaking at 20% of the shortest half-span, at one
/// height for the whole assembly. The shortest spans of the eight outlines, read off their plans.
#[test]
fn mansards_follow_both_pitches_on_rectilinear_outlines() {
    let spans = [
        ("L", 4.0),
        ("T", 4.0),
        ("U", 3.0),
        ("Z", 3.0),
        ("H", 3.0),
        ("plus", 3.0),
        ("notched", 5.0),
        ("stepped", 3.0),
    ];
    for ((name, pts), (same, span)) in shapes().into_iter().zip(spans) {
        assert_eq!(name, same);
        let outline = poly(&pts);
        let b = 0.2 * span / 2.0;
        for upper in [0.25, 0.0] {
            let s = RoofSpec {
                upper_pitch: Some(upper),
                ..RoofSpec::new(RoofShape::Mansard)
            };
            let a = assemble(&[member(&pts, 3.0, s)]).unwrap();
            for q in grid(&outline, 0.0, 67)
                .into_iter()
                .filter(|q| in_polygon(&outline, *q))
            {
                let d = max_norm(&outline, q);
                let want = 3.0 + (3.0 * d).min(3.0 * b + upper * (d - b));
                let (u, _) = shell_at(&a.layout.parts, q).unwrap();
                assert!(
                    (u - want).abs() < 1e-9,
                    "{name}, upper pitch {upper}: {u} at {q:?}, not {want}"
                );
            }
        }
    }
}

/// 6.9: `area` is the sloped area of the top surface, `ridge` and `eave` its highest and lowest points. The plan of the
/// top surface is the outline grown by the overhang with square corners: area + o x perimeter + 4 o² on a rectilinear
/// outline (each convex corner adds o², each reflex one takes it away, and there are four more of the first).
#[test]
fn areas_ridges_and_eaves_from_first_principles() {
    let widest = [
        ("L", 5.0),
        ("T", 4.0),
        ("U", 5.0),
        ("Z", 5.0),
        ("H", 4.0),
        ("plus", 4.0),
        ("notched", 6.0),
        ("stepped", 6.0),
    ];
    let (s, o, t) = (0.75, 0.3, 0.25);
    let secant = (1.0f64 + s * s).sqrt();
    for ((name, pts), (same, width)) in shapes().into_iter().zip(widest) {
        assert_eq!(name, same);
        let outline = poly(&pts);
        let plan = area(&outline) + o * perimeter(&outline) + 4.0 * o * o;
        for shape in [RoofShape::Flat, RoofShape::Shed, RoofShape::Hip] {
            let a = assemble(&[member(&pts, 3.0, spec(shape, s))]).unwrap();
            let want = if shape == RoofShape::Flat {
                plan
            } else {
                plan * secant
            };
            assert!(
                (sloped_area(&a.layout) - want).abs() < 1e-6,
                "{shape:?} {name}: {} not {want}",
                sloped_area(&a.layout)
            );
            assert!((a.layout.plate - 3.0).abs() < 1e-12);
        }
        let a = assemble(&[member(&pts, 3.0, spec(RoofShape::Hip, s))]).unwrap();
        assert!(
            (a.layout.ridge - (3.0 + s * width / 2.0 + t * secant)).abs() < 1e-9,
            "{name}: ridge {}",
            a.layout.ridge
        );
        assert!(
            (a.layout.eave - (3.0 - s * o + t * secant)).abs() < 1e-9,
            "{name}: eave {}",
            a.layout.eave
        );
        assert_eq!(
            a.layout.outline.pts.len(),
            pts.len(),
            "{name}: the outline is the wall line"
        );
        assert!(
            (area(&a.layout.outline.pts) - area(&outline)).abs() < 1e-6,
            "{name}"
        );
    }
}

/// Near the edge of the world (5.2, `WORLD_MAX` 8192 m) a roof is the roof it is at the origin.
#[test]
fn a_roof_far_from_the_origin_is_the_same_roof() {
    for (name, pts) in shapes() {
        let outline = poly(&pts);
        for off in [
            v(8000.0, -8000.0),
            v(-8179.0, 8170.0),
            v(1234.567, 7890.123),
        ] {
            let moved: Vec<(f64, f64)> = pts.iter().map(|p| (p.0 + off.x, p.1 + off.y)).collect();
            let a = assemble(&[member(&moved, 3.0, spec(RoofShape::Hip, 0.75))]).unwrap();
            for q in grid(&outline, 0.6, 41) {
                let d = signed_max_norm(&outline, q);
                let got = shell_at(&a.layout.parts, q + off);
                if d > -0.3 + 1e-3 {
                    let (u, _) =
                        got.unwrap_or_else(|| panic!("{name} at {off:?}: no roof at {q:?}"));
                    assert!(
                        (u - 3.0 - 0.75 * d).abs() < 1e-7,
                        "{name} at {off:?}: {u} at {q:?}"
                    );
                } else if d < -0.3 - 1e-3 {
                    assert!(got.is_none(), "{name} at {off:?}: roof at {q:?}");
                }
            }
        }
    }
}

fn labelled_rect(w: f64, d: f64, plate: f64) -> Vec<OutlineEdge> {
    let mut o = outline(&[(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)], plate);
    for (e, l) in o.iter_mut().zip(["south", "east", "north", "west"]) {
        e.label = Some(std::sync::Arc::from(l));
    }
    o
}

fn face<'a>(l: &'a RoofLayout, label: &str) -> &'a RoofFace {
    l.faces
        .iter()
        .find(|f| f.label.as_deref() == Some(label))
        .expect("a face of that label")
}

/// A wing 4 m wide to the south of a 12 m by 8 m gable, joined to it: its closing edge is `open`.
fn with_wing(wing_pitch: f64) -> Vec<RoofMember> {
    let main = RoofMember::new(
        InstId(1),
        "main",
        labelled_rect(12.0, 8.0, 3.0),
        RoofSpec {
            ridge_dir: Some(v(1.0, 0.0)),
            ..spec(RoofShape::Gable, 0.5)
        },
    );
    let mut o = outline(&[(4.0, 0.0), (4.0, -3.0), (8.0, -3.0), (8.0, 0.0)], 3.0);
    o[3].set.kind = Some(EdgeKind::Open);
    let wing = RoofMember {
        joins: Some(InstId(1)),
        ..RoofMember::new(
            InstId(2),
            "wing",
            o,
            RoofSpec {
                ridge_dir: Some(v(0.0, 1.0)),
                ..spec(RoofShape::Gable, wing_pitch)
            },
        )
    };
    vec![main, wing]
}

/// 6.4: a joined part runs on into its host to where its ridge dies into the host's slope, on the top surface or on the
/// underside, whichever is further. Host 6:12, wing 0.9, both 250 mm thick: the underside ridge of the wing, 1.8 m above
/// the plate, meets the host's underside 3.6 m in; its top ridge, 1.8 + 0.25·sqrt(1.81) up, meets the host's top
/// (0.25·sqrt(1.25) above its underside) 3.714 m in.
#[test]
fn a_steeper_wing_is_extended_to_where_its_top_ridge_dies() {
    let a = assemble(&with_wing(0.9)).unwrap();
    let (wing_shell, host_shell) = (0.25 * 1.81f64.sqrt(), 0.25 * 1.25f64.sqrt());
    let reach = (1.8 + wing_shell - host_shell) / 0.5;
    assert!((reach - 3.71366).abs() < 1e-4);
    let end = a
        .layout
        .parts
        .iter()
        .filter(|p| p.roof == InstId(2))
        .flat_map(|p| &p.footprint)
        .map(|q| q.y)
        .fold(f64::MIN, f64::max);
    assert!(
        (end - reach).abs() < 1e-6,
        "the wing ends {end} m inside its host, not {reach}"
    );
    let at = |y: f64| shell_at(&a.layout.parts, v(6.0, y)).unwrap();
    let close = |got: (f64, f64), want: (f64, f64)| {
        (got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9
    };
    // under the wing's ridge: the wing is the higher shell on both surfaces
    assert!(close(at(3.0), (4.8, 4.8 + wing_shell)), "{:?}", at(3.0));
    // between the two meeting lines: the host's underside, the wing's top
    assert!(close(at(3.7), (4.85, 4.8 + wing_shell)), "{:?}", at(3.7));
    // beyond: the host alone
    assert!(
        close(at(3.75), (4.875, 4.875 + host_shell)),
        "{:?}",
        at(3.75)
    );
    // The wing's eaves, 0.9 x 0.3 below the plate at their edge, arrive lower than the host's, 0.5 x 0.3 below: the step
    // of 6.11 case 8, at both inside corners, and nothing else to report.
    let codes: Vec<&str> = a.notes.iter().map(|n| n.code).collect();
    assert_eq!(
        codes,
        [codes::N_ROOF_EAVE_STEP; 2],
        "{:?}",
        a.notes.iter().map(|n| &n.message).collect::<Vec<_>>()
    );
}

/// 6.8: a skylight lies at least 100 mm inside its roof plane on the top surface, and its projection on the underside,
/// `T·s` further up the slope, as well. On a 12:12 gable 8 m across, 250 mm thick, with 300 mm overhangs, the slope is
/// 4·sqrt(2) long from the wall line to the ridge and runs 0.3·sqrt(2) below the wall line.
#[test]
fn skylight_margins_at_the_ridge_the_eave_and_the_rakes() {
    let l = assemble(&[RoofMember::new(
        InstId(1),
        "r",
        labelled_rect(10.0, 8.0, 3.0),
        spec(RoofShape::Gable, 1.0),
    )])
    .unwrap()
    .layout;
    let south = face(&l, "south");
    let place = |u: f64, v0: f64| {
        place_skylight(
            &l,
            south,
            &FaceRect {
                u,
                v: v0,
                width: 0.78,
                height: 1.18,
            },
            &InTheWay::default(),
        )
        .map_err(|e| e.code)
    };
    let off = Err(codes::E_SKYLIGHT_OFF_FACE);
    let root2 = 2f64.sqrt();
    let highest = 4.0 * root2 - 0.25 - 0.1 - 1.18;
    assert_eq!(place(4.0, highest - 0.001), Ok(()));
    assert_eq!(place(4.0, highest + 0.001), off);
    let lowest = -0.3 * root2 + 0.1;
    assert_eq!(place(4.0, lowest + 0.001), Ok(()));
    assert_eq!(place(4.0, lowest - 0.001), off);
    assert_eq!(place(-0.2 + 0.001, 1.0), Ok(()));
    assert_eq!(place(-0.2 - 0.001, 1.0), off);
    assert_eq!(place(10.2 - 0.78 - 0.001, 1.0), Ok(()));
    assert_eq!(place(10.2 - 0.78 + 0.001, 1.0), off);
}

/// The same beside a valley: the wing of `with_wing` at 6:12 dies into the main slope at (6, 2), and its valleys run
/// there from (4, 0) and (8, 0). A skylight whose four corners are on the main slope but which straddles the wing's
/// ridge is not on the plane; one wholly above the point where the ridge dies is.
#[test]
fn a_skylight_does_not_straddle_a_valley() {
    let l = assemble(&with_wing(0.5)).unwrap().layout;
    let south = face(&l, "south");
    let secant = 1.25f64.sqrt();
    // by plan coordinates: x along the eave, y up the slope in plan
    let place = |x: (f64, f64), y: (f64, f64)| {
        let rect = FaceRect {
            u: x.0,
            v: y.0 * secant,
            width: x.1 - x.0,
            height: (y.1 - y.0) * secant,
        };
        place_skylight(&l, south, &rect, &InTheWay::default()).map_err(|e| e.code)
    };
    let off = Err(codes::E_SKYLIGHT_OFF_FACE);
    assert_eq!(
        place((5.0, 7.0), (1.5, 2.5)),
        off,
        "all four corners are on the main slope, the middle is on the wing"
    );
    assert_eq!(place((5.0, 7.0), (2.3, 3.0)), Ok(()));
    assert_eq!(
        place((5.0, 7.0), (1.95, 3.0)),
        off,
        "the end of the wing's ridge is inside it"
    );
    assert_eq!(place((0.5, 3.0), (1.0, 2.0)), Ok(()));
    // Beside the valley through (4, 0), which runs at 45 degrees in plan (x - y = 4). The margin ring is the rectangle
    // grown by 100 mm on its four sides (12.3 H1, clause 3), so its corner, 100 mm further along the eave and 100 mm
    // further down the slope (0.1/sqrt(1.25) in plan), is what reaches the valley first: x + 0.1 - (0.3 - 0.0894) <= 4.
    assert_eq!(place((2.0, 4.10), (0.3, 1.0)), Ok(()));
    assert_eq!(place((2.0, 4.12), (0.3, 1.0)), off);
}

/// 6.7 on a 9:12 host 8 m across, 250 mm thick, plate 3 m, with a dormer 1.5 m wide, 150 mm thick, 600 mm back: the host's
/// top at the front line is 3 + 0.45 + 0.3125 = 3.7625, so the plate is 3.7625 + face and the top ridge 0.5625 + 0.1875
/// above it. It dies where the host's top reaches that height; the attic ends where the undersides meet. The host's top
/// ridge is at 6.3125: a face of 1.8 m puts the dormer's ridge level with it.
#[test]
fn a_dormer_by_the_numbers_and_at_the_ridge() {
    let l = assemble(&[RoofMember::new(
        InstId(1),
        "r",
        labelled_rect(10.0, 8.0, 3.0),
        spec(RoofShape::Gable, 0.75),
    )])
    .unwrap()
    .layout;
    let south = face(&l, "south");
    let dormer = |at: f64, facing: f64| {
        let s = DormerSpec {
            width: 1.5,
            setback: 0.6,
            face: facing,
            pitch: Some(0.75),
            overhang: 0.15,
            thickness: 0.15,
            wall_thickness: 0.15,
            ..DormerSpec::new(InstId(5), "d", at)
        };
        dormer_layout(&l, south, &s)
    };
    let d = dormer(5.0, 1.0).unwrap();
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    assert!(near(d.roof.plate, 4.7625), "plate {}", d.roof.plate);
    assert!(near(d.roof.ridge, 5.5125), "ridge {}", d.roof.ridge);
    assert!(near(d.dies, (5.5125 - 3.3125) / 0.75), "dies {}", d.dies);
    assert!(
        near(d.attic_ends, (4.7625 + 0.5625 - 3.0) / 0.75),
        "attic {}",
        d.attic_ends
    );
    assert!(near(d.base, 3.0 + 0.75 * 0.75 + 0.3125), "base {}", d.base);
    assert!(near(d.root, 3.7625), "root {}", d.root);
    assert!(dormer(5.0, 1.67).is_ok());
    for facing in [1.8, 1.81, 2.5] {
        assert_eq!(
            dormer(5.0, facing).unwrap_err().code,
            codes::E_DORMER_ABOVE_RIDGE,
            "face {facing}"
        );
    }
    // 6.7: its footprint may not leave the plane it is placed in
    for at in [-1.0, 0.0, 10.0, 11.0] {
        assert_eq!(
            dormer(at, 1.0).unwrap_err().code,
            codes::E_DORMER_OFF_FACE,
            "at {at}"
        );
    }
}

/// Numbers that are no pitch, thickness, overhang or elevation are refused with `E-RANGE`; none of them panics.
#[test]
fn numbers_that_mean_nothing_are_refused() {
    let rect = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    for shape in [
        RoofShape::Shed,
        RoofShape::Gable,
        RoofShape::Hip,
        RoofShape::Gambrel,
        RoofShape::Mansard,
    ] {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0] {
            let pitch = assemble(&[member(&rect, 3.0, spec(shape, bad))]);
            assert_eq!(
                pitch.as_ref().map(|_| ()).map_err(|e| e.code),
                Err(codes::E_RANGE),
                "{shape:?} pitch {bad}"
            );
            let thick = assemble(&[member(
                &rect,
                3.0,
                RoofSpec {
                    thickness: bad,
                    ..RoofSpec::new(shape)
                },
            )]);
            assert_eq!(
                thick.as_ref().map(|_| ()).map_err(|e| e.code),
                Err(codes::E_RANGE),
                "{shape:?} thickness {bad}"
            );
            if bad != 0.0 {
                let over = assemble(&[member(
                    &rect,
                    3.0,
                    RoofSpec {
                        overhang: Some(bad),
                        ..RoofSpec::new(shape)
                    },
                )]);
                assert_eq!(
                    over.as_ref().map(|_| ()).map_err(|e| e.code),
                    Err(codes::E_RANGE),
                    "{shape:?} overhang {bad}"
                );
            }
            if !bad.is_finite() {
                let plate = assemble(&[member(&rect, bad, RoofSpec::new(shape))]);
                assert_eq!(
                    plate.as_ref().map(|_| ()).map_err(|e| e.code),
                    Err(codes::E_RANGE),
                    "{shape:?} plate {bad}"
                );
            }
        }
    }
}
