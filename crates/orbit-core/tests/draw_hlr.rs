//! Hidden-line removal (13.4). The expected segments are worked out by hand from the dimensions of the boxes, in the frame
//! they are built in, and the random scenes are checked against a ray cast that shares nothing with the code under test.

mod draw_util;

use draw_util::*;
use orbit_base::draw::Pen::{self, Above, Hidden, Medium, Outline};
use orbit_base::draw::{Drawing, Prim2};
use orbit_core::draw::view::{ElevationSite, View, ViewDef, ViewKind};
use orbit_core::kernel::Solid;
use orbit_core::num::{Frame, RES, TOL, V2, V3};
use orbit_core::value::ShapeExpr;
use orbit_core::{InstId, MaterialId};
use proptest::prelude::*;

const FRAMES: [f64; 4] = [0.0, 30.0, 90.0, 201.7];
const A: InstId = InstId(1);
const B: InstId = InstId(2);
const C: InstId = InstId(3);

type P = (f64, f64, f64);

/// Segments given by points of the frame the scene is built in.
struct Expected<'a> {
    frame: &'a Frame,
    view: View,
    segs: Vec<Seg>,
}

impl<'a> Expected<'a> {
    fn new(f: &'a Fixture, def: &ViewDef) -> Expected<'a> {
        Expected {
            frame: &f.frame,
            view: f.resolve(def),
            segs: Vec::new(),
        }
    }

    fn line(&mut self, pen: Pen, src: InstId, a: P, b: P) -> &mut Self {
        let at = |(x, y, z): P| self.view.project(self.frame.point(V3::new(x, y, z)));
        self.segs.push((pen, src, at(a), at(b)));
        self
    }

    /// In the plane y = 0, as (x, z).
    fn face(&mut self, pen: Pen, src: InstId, a: (f64, f64), b: (f64, f64)) -> &mut Self {
        self.line(pen, src, (a.0, 0.0, a.1), (b.0, 0.0, b.1))
    }

    #[track_caller]
    fn check(&self, d: &Drawing, what: &str) {
        assert_segs(&segs(d), &self.segs, what);
    }
}

fn boxes(turn: f64, of: &[([f64; 3], [f64; 3], MaterialId)]) -> Fixture {
    let mut f = Fixture::empty(turned(turn));
    for (i, (lo, hi, m)) in of.iter().enumerate() {
        let solid = block(&f.frame, *lo, *hi);
        f.add(InstId(i as u128 + 1), "solid", "object", vec![(solid, *m)]);
    }
    f
}

/// Looking north, at the south side.
fn north(f: &Fixture) -> ViewDef {
    f.elevation((0.0, 1.0), ElevationSite::Profile)
}

#[test]
fn a_box_behind_a_box_shows_exactly_its_visible_segments() {
    for turn in FRAMES {
        let f = boxes(
            turn,
            &[
                ([0.0, 0.0, 0.0], [2.0, 1.0, 2.0], BRICK),
                ([1.0, 3.0, 1.0], [4.0, 4.0, 3.0], BRICK),
            ],
        );
        let def = north(&f);
        let mut e = Expected::new(&f, &def);
        // The one in front, whole. Where the other goes on beside it the edge is no silhouette.
        e.face(Outline, A, (0.0, 0.0), (0.0, 2.0))
            .face(Outline, A, (0.0, 0.0), (2.0, 0.0))
            .face(Outline, A, (2.0, 0.0), (2.0, 1.0))
            .face(Medium, A, (2.0, 1.0), (2.0, 2.0))
            .face(Outline, A, (0.0, 2.0), (1.0, 2.0))
            .face(Medium, A, (1.0, 2.0), (2.0, 2.0));
        // The one behind, less its lower left corner.
        e.face(Outline, B, (1.0, 2.0), (1.0, 3.0))
            .face(Outline, B, (1.0, 3.0), (4.0, 3.0))
            .face(Outline, B, (4.0, 1.0), (4.0, 3.0))
            .face(Outline, B, (2.0, 1.0), (4.0, 1.0));
        let d = drawing(&f, &def);
        e.check(&d, &format!("{turn}"));
        // From the other side the second is in front, and the first is what loses a corner.
        let def = f.elevation((0.0, -1.0), ElevationSite::Profile);
        let hidden = |s: &Seg| s.1 == A && s.0 == Medium;
        let d = drawing(&f, &def);
        assert!(!segs(&d).iter().any(hidden), "{turn}");
        let whole: f64 = segs(&d)
            .iter()
            .filter(|s| s.1 == A)
            .map(|s| (s.2 - s.3).length())
            .sum();
        close(whole, 8.0 - 2.0, "the first box less a corner of 1 x 1");
    }
}

#[test]
fn a_box_seen_through_a_hole_in_a_wall() {
    for turn in FRAMES {
        let mut f = Fixture::empty(turned(turn));
        let wall = block(&f.frame, [0.0, 0.0, 0.0], [6.0, 0.3, 3.0]);
        let (wall, _) = wall.subtract(&block(&f.frame, [2.0, -0.1, 1.0], [4.0, 0.4, 2.0]));
        let behind = block(&f.frame, [3.0, 2.0, 0.5], [5.0, 3.0, 1.5]);
        f.add(A, "wall", "wall", vec![(wall, BRICK)]);
        f.add(B, "solid", "object", vec![(behind, TIMBER)]);
        let def = north(&f);
        let mut e = Expected::new(&f, &def);
        e.face(Outline, A, (0.0, 0.0), (6.0, 0.0))
            .face(Outline, A, (6.0, 0.0), (6.0, 3.0))
            .face(Outline, A, (0.0, 3.0), (6.0, 3.0))
            .face(Outline, A, (0.0, 0.0), (0.0, 3.0));
        // The hole, 2 to 4 by 1 to 2: the box is behind the right half of its lower half.
        e.face(Outline, A, (2.0, 1.0), (2.0, 2.0))
            .face(Outline, A, (2.0, 2.0), (4.0, 2.0))
            .face(Outline, A, (4.0, 1.5), (4.0, 2.0))
            .face(Medium, A, (4.0, 1.0), (4.0, 1.5))
            .face(Outline, A, (2.0, 1.0), (3.0, 1.0))
            .face(Medium, A, (3.0, 1.0), (4.0, 1.0));
        // And of the box only what is in the hole.
        e.face(Outline, B, (3.0, 1.0), (3.0, 1.5))
            .face(Outline, B, (3.0, 1.5), (4.0, 1.5));
        e.check(&drawing(&f, &def), &format!("{turn}"));
    }
}

#[test]
fn an_edge_between_coplanar_faces_of_one_material_is_not_drawn() {
    for turn in FRAMES {
        let low = [0.0, 0.0, 0.0];
        // One wall on another, flush: one rectangle.
        let stacked = |m, y: f64| {
            let above = ([0.0, y, 1.0], [2.0, 0.3 + y, 2.0], m);
            boxes(turn, &[(low, [2.0, 0.3, 1.0], BRICK), above])
        };
        let f = stacked(BRICK, 0.0);
        let def = north(&f);
        let mut e = Expected::new(&f, &def);
        for (src, z) in [(A, 0.0), (B, 1.0)] {
            e.face(Outline, src, (0.0, z), (0.0, z + 1.0)).face(
                Outline,
                src,
                (2.0, z),
                (2.0, z + 1.0),
            );
        }
        e.face(Outline, A, (0.0, 0.0), (2.0, 0.0))
            .face(Outline, B, (0.0, 2.0), (2.0, 2.0));
        e.check(&drawing(&f, &def), "stacked walls of one material");
        // Within the tolerance of a contact they are still flush.
        let f = stacked(BRICK, 0.5 * TOL);
        e.check(&drawing(&f, &north(&f)), "within the tolerance");
        // Another material, or a step of 10 mm, and there is a line, once: of the wall that stands forward, where one does.
        for (m, y, src) in [(CONCRETE, 0.0, A), (BRICK, 0.01, A), (BRICK, -0.01, B)] {
            let f = stacked(m, y);
            let mut with = Expected::new(&f, &def);
            with.segs = e.segs.clone();
            with.face(Medium, src, (0.0, 1.0), (2.0, 1.0));
            with.check(&drawing(&f, &north(&f)), &format!("{m:?} {y}"));
        }
    }
}

#[test]
fn a_seam_ends_where_the_other_wall_does() {
    for turn in FRAMES {
        // A wall 1 m high beside one of 2 m, flush in front.
        let f = boxes(
            turn,
            &[
                ([0.0, 0.0, 0.0], [2.0, 0.3, 1.0], BRICK),
                ([2.0, 0.0, 0.0], [5.0, 0.5, 2.0], BRICK),
            ],
        );
        let def = north(&f);
        let mut e = Expected::new(&f, &def);
        e.face(Outline, A, (0.0, 0.0), (0.0, 1.0))
            .face(Outline, A, (0.0, 0.0), (2.0, 0.0))
            .face(Outline, A, (0.0, 1.0), (2.0, 1.0))
            .face(Outline, B, (2.0, 0.0), (5.0, 0.0))
            .face(Outline, B, (5.0, 0.0), (5.0, 2.0))
            .face(Outline, B, (2.0, 2.0), (5.0, 2.0))
            .face(Outline, B, (2.0, 1.0), (2.0, 2.0));
        e.check(&drawing(&f, &def), "from the front");
        // From behind, the higher wall stands 0.2 m proud, and all of its edge is there.
        let def = f.elevation((0.0, -1.0), ElevationSite::Profile);
        let mut e = Expected::new(&f, &def);
        e.face(Outline, A, (0.0, 0.0), (0.0, 1.0))
            .face(Outline, A, (0.0, 0.0), (2.0, 0.0))
            .face(Outline, A, (0.0, 1.0), (2.0, 1.0))
            .face(Outline, B, (2.0, 0.0), (5.0, 0.0))
            .face(Outline, B, (5.0, 0.0), (5.0, 2.0))
            .face(Outline, B, (2.0, 2.0), (5.0, 2.0))
            .face(Outline, B, (2.0, 1.0), (2.0, 2.0))
            .face(Medium, B, (2.0, 0.0), (2.0, 1.0));
        e.check(&drawing(&f, &def), "from behind");
    }
}

#[test]
fn site_against_a_building_keeps_its_seam() {
    // "Rubble masonry stays distinct from a rubble cliff" where they are flush (13.3).
    let mut f = Fixture::empty(turned(30.0));
    let left = block(&f.frame, [0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
    let right = block(&f.frame, [1.0, 0.0, 0.0], [2.0, 1.0, 1.0]);
    f.add(A, "wall", "wall", vec![(left, EARTH)]);
    f.add(B, "mass", "site", vec![(right, EARTH)]);
    let d = drawing(&f, &f.elevation((0.0, 1.0), ElevationSite::Full));
    let mut e = Expected::new(&f, &north(&f));
    e.face(Medium, A, (1.0, 0.0), (1.0, 1.0));
    let joint = e.segs[0];
    let found = segs(&d).into_iter().any(|s| {
        s.0 == joint.0 && ((s.2 - joint.2).length() < 1e-4 || (s.2 - joint.3).length() < 1e-4)
    });
    assert!(found, "{d:?}");
}

/// The south elevation of the house, by hand. The brick is on the plane where the building begins, with the door in it; the
/// slab's edge is under it, the ground at -0.1 hides the lower 0.15 m of that; and the slope of the roof rises from the top
/// of the wall to the ridge.
fn south(e: &mut Expected) {
    // Silhouettes: against the sky, and the slab's ends over the ground.
    for x in [0.0, 8.0] {
        e.face(Outline, SHELL, (x, 0.0), (x, 2.7))
            .face(Outline, ROOF, (x, 2.7), (x, 4.2))
            .face(Outline, FLOOR, (x, -0.1), (x, 0.0))
            .face(Hidden, FLOOR, (x, -0.25), (x, -0.1));
    }
    e.face(Outline, ROOF, (0.0, 4.2), (8.0, 4.2));
    // The eave lies on the top of the wall: one line, of the wall, whose id is the lower.
    e.face(Medium, SHELL, (0.0, 2.7), (8.0, 2.7));
    // The foot of the wall and the top of the slab, one line; in the door it is the slab's alone.
    e.face(Medium, SHELL, (0.0, 0.0), (1.0, 0.0))
        .face(Medium, FLOOR, (1.0, 0.0), (1.9, 0.0))
        .face(Medium, SHELL, (1.9, 0.0), (8.0, 0.0));
    // The door. The north wall is behind all of it, and the window in that is to the right of what one sees.
    e.face(Medium, SHELL, (1.0, 0.0), (1.0, 2.1))
        .face(Medium, SHELL, (1.9, 0.0), (1.9, 2.1))
        .face(Medium, SHELL, (1.0, 2.1), (1.9, 2.1));
    // The slab's underside is buried.
    e.face(Hidden, FLOOR, (0.0, -0.25), (8.0, -0.25));
}

#[test]
fn the_south_elevation_of_the_house() {
    for turn in FRAMES {
        let h = house(turned(turn));
        let def = north(&h);
        let mut e = Expected::new(&h, &def);
        south(&mut e);
        e.check(&drawing(&h, &def), &format!("{turn}"));
    }
}

#[test]
fn what_an_elevation_shows_of_the_site() {
    let h = house(turned(0.0));
    let of = |site| drawing(&h, &h.elevation((0.0, 1.0), site));
    // Without the site nothing is buried: the slab stands clear, and there is no ground line.
    let d = of(ElevationSite::None);
    assert!(d.prims.iter().all(|p| matches!(p, Prim2::Line { .. })));
    assert!(segs(&d).iter().all(|s| s.0 != Hidden && s.1 != GROUND));
    let bottom = (V2::new(0.0, -0.25), V2::new(8.0, -0.25));
    let is_bottom = |s: &Seg| (s.2 - bottom.0).length() < 1e-4 && (s.3 - bottom.1).length() < 1e-4;
    assert!(segs(&d).iter().any(|s| is_bottom(s) && s.0 == Outline));
    // Whole, the ground is a solid in front of the slab: its own front edge at grade, from end to end of the view.
    let d = of(ElevationSite::Full);
    let grade = segs(&d)
        .into_iter()
        .filter(|s| s.1 == GROUND && s.0 != Hidden)
        .filter(|s| (s.2.y + 0.1).abs() < 1e-4 && (s.3.y + 0.1).abs() < 1e-4)
        .map(|s| (s.3 - s.2).length());
    close(grade.sum(), 12.0, "the edge of the ground");
    assert!(segs(&d).iter().any(|s| is_bottom(s) && s.0 == Hidden));
}

#[test]
fn a_cliff_behind_is_drawn_and_a_boulder_in_front_is_not() {
    for turn in FRAMES {
        let mut f = boxes(turn, &[([0.0, 0.0, 0.0], [2.0, 1.0, 2.0], BRICK)]);
        let cliff = block(&f.frame, [1.0, 3.0, 0.0], [5.0, 6.0, 4.0]);
        let boulder = block(&f.frame, [-1.0, -3.0, 0.0], [1.0, -2.0, 1.0]);
        f.add(B, "mass", "site", vec![(cliff, EARTH)]);
        f.add(C, "boulders", "site", vec![(boulder, EARTH)]);
        let d = drawing(&f, &unbounded(north(&f)));
        let drawn: Vec<InstId> = segs(&d).iter().map(|s| s.1).collect();
        assert!(
            drawn.contains(&A) && drawn.contains(&B) && !drawn.contains(&C),
            "{turn}"
        );
        // The cliff rises 2 m over the house and shows 3 m beside it, to its foot.
        let cliff = segs(&d).into_iter().filter(|s| s.1 == B);
        let length: f64 = cliff.map(|s| (s.3 - s.2).length()).sum();
        close(length, 2.0 + 4.0 + 4.0 + 3.0, "the cliff");
        assert!(
            segs(&d).iter().all(|s| s.0 != Hidden),
            "nothing of it is buried"
        );
    }
}

#[test]
fn what_the_building_hides_is_not_dashed_though_the_site_hides_it_too() {
    // A footing in the ground behind another one.
    let mut f = boxes(
        0.0,
        &[
            ([0.0, 0.0, -1.0], [4.0, 1.0, 1.0], CONCRETE),
            ([1.0, 2.0, -0.5], [2.0, 3.0, 0.5], CONCRETE),
        ],
    );
    let ground = block(&f.frame, [-9.0, -9.0, -2.0], [9.0, 0.0, 0.0]);
    f.add(C, "terrain", "site", vec![(ground, EARTH)]);
    let d = drawing(&f, &north(&f));
    assert!(segs(&d).iter().all(|s| s.1 != B), "{:?}", segs(&d));
    let mut e = Expected::new(&f, &north(&f));
    for x in [0.0, 4.0] {
        e.face(Outline, A, (x, 0.0), (x, 1.0))
            .face(Hidden, A, (x, -1.0), (x, 0.0));
    }
    e.face(Outline, A, (0.0, 1.0), (4.0, 1.0))
        .face(Hidden, A, (0.0, -1.0), (4.0, -1.0));
    e.check(&d, "the first footing");
}

#[test]
fn a_faceted_column_is_two_lines_and_not_sixteen() {
    for turn in [0.0, 5.0, 11.25, 30.0] {
        let mut f = Fixture::empty(turned(turn));
        let (r, h, facets) = (0.25, 3.0, 16);
        let column = Solid::from_shape(&ShapeExpr::Cylinder { r, h, facets }, &f.frame).unwrap();
        f.add(A, "column", "column", vec![(column, TIMBER)]);
        // Looking along the world's y, so that the facets stand at another angle in every frame.
        let facing = V2::new(0.0, 1.0);
        let site = ElevationSite::Profile;
        let def = ViewDef::new(VIEW, "e", ViewKind::Elevation { facing, site });
        let got = segs(&drawing(&f, &def));
        let upright = |s: &&Seg| (s.2.x - s.3.x).abs() < 1e-4;
        assert_eq!(got.iter().filter(upright).count(), 2, "{turn}: {got:?}");
        // The rims are level lines from one to the other, each drawn once.
        assert_eq!(got.len(), 4, "{turn}: {got:?}");
        // The widest pair of the 16 corners, as they stand.
        let corner = |i: i32| turn.to_radians() + f64::from(i) * std::f64::consts::TAU / 16.0;
        let wide = (0..16).map(|i| r * corner(i).cos()).fold(0.0, f64::max);
        for s in got.iter().filter(|s| !upright(s)) {
            close((s.3 - s.2).length(), 2.0 * wide, "a rim");
        }
    }
}

#[test]
fn glass_is_opaque_unless_the_view_sees_through() {
    for turn in FRAMES {
        let f = boxes(
            turn,
            &[
                ([0.0, 0.0, 0.0], [2.0, 0.02, 2.0], GLASS),
                ([0.5, 1.0, 0.5], [1.5, 2.0, 1.5], TIMBER),
            ],
        );
        let def = north(&f);
        let mut e = Expected::new(&f, &def);
        let square = |e: &mut Expected, pen, src, a: f64, b: f64| {
            e.face(pen, src, (a, a), (b, a))
                .face(pen, src, (b, a), (b, b))
                .face(pen, src, (a, b), (b, b))
                .face(pen, src, (a, a), (a, b));
        };
        square(&mut e, Outline, A, 0.0, 2.0);
        e.check(&drawing(&f, &def), "opaque");
        let through = ViewDef {
            see_through: true,
            ..def.clone()
        };
        // Nothing opaque is beside the box.
        square(&mut e, Outline, B, 0.5, 1.5);
        e.check(&drawing(&f, &through), "seen through");
    }
}

#[test]
fn a_section_shows_what_is_beyond_it_as_far_as_its_depth() {
    for turn in FRAMES {
        let f = boxes(
            turn,
            &[
                // Cut by the plane at y = 1.
                ([0.0, 0.0, 0.0], [1.0, 2.0, 1.0], BRICK),
                // In front of it.
                ([1.5, 0.0, 0.0], [2.0, 0.9, 3.0], BRICK),
                // Beyond it, partly behind the first.
                ([0.5, 3.0, 0.5], [2.5, 6.0, 2.0], TIMBER),
                // Further still.
                ([3.0, 8.0, 0.0], [4.0, 9.0, 1.0], TIMBER),
            ],
        );
        let far = InstId(4);
        let def = |depth| {
            let mut def = f.section((0.0, 1.0), (4.0, 1.0), (0.0, 1.0));
            if let ViewKind::Section { depth: d, .. } = &mut def.kind {
                *d = depth;
            }
            unbounded(def)
        };
        let mut e = Expected::new(&f, &def(None));
        // The first one's own edges beyond the cut lie under its outline, which is drawn `Cut`.
        e.face(Outline, C, (0.5, 1.0), (0.5, 2.0))
            .face(Outline, C, (0.5, 2.0), (2.5, 2.0))
            .face(Outline, C, (2.5, 0.5), (2.5, 2.0))
            .face(Outline, C, (1.0, 0.5), (2.5, 0.5));
        let near = e.segs.clone();
        for (a, b) in [((3.0, 0.0), (4.0, 0.0)), ((3.0, 1.0), (4.0, 1.0))] {
            e.face(Outline, far, a, b);
        }
        for x in [3.0, 4.0] {
            e.face(Outline, far, (x, 0.0), (x, 1.0));
        }
        e.check(&drawing(&f, &def(None)), "to the far side");
        // A depth that ends inside the third box: it is seen as before, with no line where it is left.
        e.segs = near;
        e.check(&drawing(&f, &def(Some(3.0))), "to 3 m");
        e.segs.clear();
        e.check(&drawing(&f, &def(Some(1.5))), "to 1.5 m");
    }
}

#[test]
fn a_poche_outline_over_a_projected_edge_stays_cut() {
    // The sill of the window at the cut: its edges beside the jambs are the walls' outlines, and only the two along the wall
    // are left to draw. Nothing is drawn twice.
    for turn in FRAMES {
        let h = house(turned(turn));
        let def = h.plan_at(1.2);
        let mut e = Expected::new(&h, &def);
        let line = |e: &mut Expected, src, a: (f64, f64), b: (f64, f64)| {
            e.line(Medium, src, (a.0, a.1, 0.0), (b.0, b.1, 0.0));
        };
        line(&mut e, SHELL, (2.0, 4.7), (3.8, 4.7));
        line(&mut e, SHELL, (2.0, 5.0), (3.8, 5.0));
        // The edge of the slab in the door. Round the rest of the house it is under the walls' outline.
        line(&mut e, FLOOR, (1.0, 0.0), (1.9, 0.0));
        // The stair: its outline, and three nosings.
        for i in 0..5 {
            let y = 1.0 + 0.27 * f64::from(i);
            line(&mut e, STAIR, (6.0, y), (6.9, y));
        }
        line(&mut e, STAIR, (6.0, 1.0), (6.0, 2.08));
        line(&mut e, STAIR, (6.9, 1.0), (6.9, 2.08));
        // The eave overhead lies over the outside of the walls and of the slab, so no dashed line is left of it.
        e.check(&drawing(&h, &def), &format!("{turn}"));
    }
}

#[test]
fn nothing_is_drawn_outside_the_extent() {
    let h = house(turned(0.0));
    let frame = path(&[(1.5, -1.0), (6.5, -1.0), (6.5, 3.0), (1.5, 3.0)]);
    let def = ViewDef {
        extent: Some(frame),
        ..north(&h)
    };
    let d = drawing(&h, &def);
    let got = segs(&d);
    assert!(!got.is_empty());
    for (_, _, a, b) in &got {
        for p in [a, b] {
            assert!(p.x > 1.5 - TOL && p.x < 6.5 + TOL && p.y > -1.0 - TOL && p.y < 3.0 + TOL);
        }
    }
    // The top of the wall from side to side of the frame.
    let top = (V2::new(1.5, 2.7), V2::new(6.5, 2.7));
    assert!(got
        .iter()
        .any(|s| (s.2 - top.0).length() < 1e-4 && (s.3 - top.1).length() < 1e-4));
}

#[test]
fn the_edges_of_a_step_of_the_lattice_are_one_line() {
    // Two boxes of different materials whose tops miss one another by a few lattice steps read as one height.
    let f = boxes(
        0.0,
        &[
            ([0.0, 0.0, 0.0], [1.0, 1.0, 1.0], BRICK),
            ([0.0, 1.5, 0.0], [1.0, 2.0, 1.0 + 8.0 * RES], TIMBER),
        ],
    );
    let got = segs(&drawing(&f, &north(&f)));
    assert_eq!(got.len(), 4, "{got:?}");
    assert!(got.iter().all(|s| s.1 == A));
}

// ---- The same scene turned about the line of sight ----

/// Turns a frame about the world's y, the line of sight of an elevation that faces north.
fn about_y(f: &Frame, degrees: f64) -> Frame {
    let (s, c) = degrees.to_radians().sin_cos();
    let t = |v: V3| V3::new(c * v.x - s * v.z, v.y, s * v.x + c * v.z);
    Frame {
        origin: t(f.origin),
        x: t(f.x),
        y: t(f.y),
        z: t(f.z),
    }
}

/// Some solids that hide one another, in a frame: a wall with a hole, a column, a leaning slab, and two boxes in contact.
fn still_life(frame: Frame) -> Fixture {
    let mut f = Fixture::empty(frame);
    let at = f.frame;
    let wall = block(&at, [0.0, 0.0, 0.0], [4.0, 0.3, 3.0]);
    let (wall, _) = wall.subtract(&block(&at, [1.0, -0.1, 0.8], [2.5, 0.4, 2.2]));
    f.add(A, "wall", "wall", vec![(wall, BRICK)]);
    let foot = Frame {
        origin: at.point(V3::new(2.0, 1.0, -0.5)),
        ..at
    };
    let shape = ShapeExpr::Cylinder {
        r: 0.3,
        h: 4.0,
        facets: 12,
    };
    let column = Solid::from_shape(&shape, &foot).unwrap();
    f.add(B, "column", "column", vec![(column, TIMBER)]);
    let (s, c) = 25f64.to_radians().sin_cos();
    let leaning = Frame {
        origin: at.point(V3::new(-0.5, 2.0, 0.4)),
        x: at.vector(V3::new(c, 0.0, s)),
        y: at.y,
        z: at.vector(V3::new(-s, 0.0, c)),
    };
    let slab = block(&leaning, [0.0, 0.0, 0.0], [6.0, 1.0, 0.2]);
    f.add(C, "beam", "beam", vec![(slab, CONCRETE)]);
    let low = block(&at, [3.0, -1.0, 0.0], [5.0, 0.0, 1.0]);
    let high = block(&at, [3.5, -1.0, 1.0], [4.5, -0.2, 1.7]);
    f.add(InstId(4), "solid", "object", vec![(low, BRICK)]);
    f.add(InstId(5), "solid", "object", vec![(high, BRICK)]);
    f
}

#[test]
fn a_scene_turned_about_the_line_of_sight_gives_the_same_segments_turned() {
    let looking_north = |f: &Fixture| {
        let facing = V2::new(0.0, 1.0);
        let site = ElevationSite::Profile;
        let def = ViewDef::new(VIEW, "e", ViewKind::Elevation { facing, site });
        segs(&drawing(f, &unbounded(def)))
    };
    let from_above = |f: &Fixture| {
        segs(&drawing(
            f,
            &unbounded(ViewDef::new(VIEW, "s", ViewKind::SitePlan)),
        ))
    };
    let spun = |segs: Vec<Seg>, degrees: f64| -> Vec<Seg> {
        let (s, c) = degrees.to_radians().sin_cos();
        let t = |p: V2| V2::new(c * p.x - s * p.y, s * p.x + c * p.y);
        segs.into_iter()
            .map(|(n, i, a, b)| (n, i, t(a), t(b)))
            .collect()
    };
    let straight = still_life(Frame::WORLD);
    assert!(looking_north(&straight).len() > 20);
    for degrees in [30.0, -30.0, 90.0, 137.0] {
        let turned = still_life(about_y(&Frame::WORLD, degrees));
        let expected = spun(looking_north(&straight), degrees);
        assert_segs(&looking_north(&turned), &expected, &format!("{degrees}"));

        // Looking down: the frame turns about the world's z.
        let (s, c) = degrees.to_radians().sin_cos();
        let about_z = Frame {
            x: V3::new(c, s, 0.0),
            y: V3::new(-s, c, 0.0),
            ..Frame::WORLD
        };
        let expected = spun(from_above(&straight), degrees);
        assert_segs(
            &from_above(&still_life(about_z)),
            &expected,
            &format!("{degrees}, down"),
        );
    }
}

#[test]
fn an_edge_that_passes_a_plane_along_its_border_is_hidden_from_there() {
    // A post 3 m high against the back of a block 1 m high, both leaning, seen from above: the corner of the post that
    // stands on the block's back face goes under the top of the block 1 m up.
    let f = {
        let mut f = Fixture::empty(about_y(&Frame::WORLD, 30.0));
        let block_ = block(&f.frame, [0.0, -1.0, 0.0], [5.0, 0.0, 1.0]);
        let post = block(&f.frame, [1.0, 0.0, 0.0], [2.0, 1.0, 3.0]);
        f.add(A, "solid", "object", vec![(block_, BRICK)]);
        f.add(B, "solid", "object", vec![(post, TIMBER)]);
        f
    };
    let def = unbounded(ViewDef::new(VIEW, "s", ViewKind::SitePlan));
    let view = f.resolve(&def);
    let at = |x: f64, y: f64, z: f64| view.project(f.frame.point(V3::new(x, y, z)));
    // The two solids share the line y = 0, and each draws the part of it where it is the one in front: the post what is
    // over the block, from its top corner down to z = 1, and the block the rest, to the foot of its end.
    let on_line = |s: &Seg| s.2.y.abs() < 1e-4 && s.3.y.abs() < 1e-4;
    let got: Vec<Seg> = segs(&drawing(&f, &def))
        .into_iter()
        .filter(on_line)
        .collect();
    let of = |src| {
        let own = got.iter().filter(|s| s.1 == src);
        let ends: Vec<f64> = own.flat_map(|s| [s.2.x, s.3.x]).collect();
        ends.into_iter()
            .fold((f64::MAX, f64::MIN), |(l, h), x| (l.min(x), h.max(x)))
    };
    let parting = at(2.0, 0.0, 1.0).x;
    close(parting, 2.0 * 30f64.to_radians().cos() - 0.5, "by hand");
    let (post, block_) = (of(B), of(A));
    close(post.0, at(1.0, 0.0, 3.0).x, "the top of the post");
    close(post.1, parting, "where the post goes under");
    close(block_.0, parting, "where the block begins");
    close(block_.1, at(5.0, 0.0, 0.0).x, "the foot of the block");
}

#[test]
fn how_the_cells_divide_a_solid_does_not_show() {
    let f = still_life(about_y(&Frame::WORLD, 17.0));
    let split = f.split();
    for def in [north(&f), ViewDef::new(VIEW, "s", ViewKind::SitePlan)] {
        assert_segs(
            &segs(&drawing(&split, &def)),
            &segs(&drawing(&f, &def)),
            "split",
        );
    }
}

// ---- Against a ray cast ----

struct Case {
    frame: Frame,
    boxes: Vec<([f64; 3], [f64; 3])>,
}

/// The distances along a ray at which it is in a box, in the frame of the box.
fn in_box((lo, hi): &([f64; 3], [f64; 3]), p: V3, u: V3, grown: f64) -> Option<(f64, f64)> {
    let (mut from, mut to) = (f64::NEG_INFINITY, f64::INFINITY);
    for (i, (p, u)) in [(p.x, u.x), (p.y, u.y), (p.z, u.z)].into_iter().enumerate() {
        let (l, h) = (lo[i] - grown, hi[i] + grown);
        if u.abs() < 1e-9 {
            if p < l || p > h {
                return None;
            }
            continue;
        }
        let (a, b) = ((l - p) / u, (h - p) / u);
        from = from.max(a.min(b));
        to = to.min(a.max(b));
    }
    (to > from).then_some((from, to))
}

impl Case {
    /// The twelve edges of a box with whether a face beside each looks along `u`.
    fn edges(&self, i: usize, u: V3) -> Vec<(V3, V3, bool)> {
        let (lo, hi) = self.boxes[i];
        let end = |axis: usize, high: bool| if high { hi[axis] } else { lo[axis] };
        let u = [u.x, u.y, u.z];
        let mut out = Vec::new();
        for along in 0..3 {
            let (s, t) = ((along + 1) % 3, (along + 2) % 3);
            for (hs, ht) in [(false, false), (false, true), (true, false), (true, true)] {
                let point = |high: bool| {
                    let mut p = [0.0; 3];
                    p[along] = end(along, high);
                    p[s] = end(s, hs);
                    p[t] = end(t, ht);
                    V3::new(p[0], p[1], p[2])
                };
                let looks = |axis: usize, high: bool| if high { u[axis] } else { -u[axis] } > 1e-6;
                out.push((point(false), point(true), looks(s, hs) || looks(t, ht)));
            }
        }
        out
    }

    /// Whether another box is between a point of box `i` and the viewer: None when it is a matter of millimetres.
    fn is_hidden(&self, i: usize, p: V3, u: V3) -> Option<bool> {
        let others = || self.boxes.iter().enumerate().filter(|(j, _)| *j != i);
        let meets = |grown: f64| {
            others().any(|(_, b)| in_box(b, p, u, grown).is_some_and(|(_, to)| to > 0.0))
        };
        match (meets(-0.002), meets(0.002)) {
            (true, _) => Some(true),
            (_, false) => Some(false),
            _ => None,
        }
    }
}

fn check_against_rays(case: &Case) {
    let mut f = Fixture::empty(case.frame);
    for (i, (lo, hi)) in case.boxes.iter().enumerate() {
        let solid = block(&f.frame, *lo, *hi);
        f.add(
            InstId(i as u128 + 1),
            "solid",
            "object",
            vec![(solid, BRICK)],
        );
    }
    let facing = V2::new(0.0, 1.0);
    let site = ElevationSite::Profile;
    let def = unbounded(ViewDef::new(
        VIEW,
        "e",
        ViewKind::Elevation { facing, site },
    ));
    let view = f.resolve(&def);
    let drawn = segs(&drawing(&f, &def));
    let toward = case.frame.local_vector(-V3::Y);
    let flat = |p: V3| view.project(case.frame.point(p));
    let off = |p: V2, a: V2, b: V2| {
        let l = (b - a).dot(b - a);
        let t = if l > 0.0 {
            ((p - a).dot(b - a) / l).clamp(0.0, 1.0)
        } else {
            0.0
        };
        ((p - a - (b - a) * t).length(), t)
    };

    // Whatever is seen of an edge is drawn.
    for i in 0..case.boxes.len() {
        for (a, b, faces) in case.edges(i, toward).into_iter().filter(|e| e.2) {
            assert!(faces);
            for k in 0..9 {
                let p = a + (b - a) * ((f64::from(k) + 0.5) / 9.0);
                if (flat(b) - flat(a)).length() > 1e-3
                    && case.is_hidden(i, p, toward) == Some(false)
                {
                    let near = drawn.iter().any(|s| off(flat(p), s.2, s.3).0 < 3e-4);
                    assert!(
                        near,
                        "box {i}: {p:?} is seen at {:?} and not drawn",
                        flat(p)
                    );
                }
            }
        }
    }
    // Whatever is drawn is seen, of an edge of the box it says it is of.
    for (pen, src, a, b) in &drawn {
        let i = src.0 as usize - 1;
        for k in 0..5 {
            let p = *a + (*b - *a) * ((f64::from(k) + 0.5) / 5.0);
            let is_of = |(c, d, faces): &(V3, V3, bool)| {
                let (away, t) = off(p, flat(*c), flat(*d));
                *faces && away < 3e-4 && case.is_hidden(i, *c + (*d - *c) * t, toward) != Some(true)
            };
            let edges = case.edges(i, toward);
            assert!(
                edges.iter().any(is_of),
                "{pen:?} of box {i} at {p:?} is not seen"
            );
        }
        // It is an outline just when to one side of it there is nothing, however far behind. Not to be judged beside
        // another edge, where a face is seen less than a few millimetres wide: anything over the rounding of a corner.
        let along = (*b - *a) / (*b - *a).length();
        let mid = (*a + *b) / 2.0;
        let is_crowded = (0..case.boxes.len())
            .flat_map(|i| case.edges(i, toward))
            .map(|(c, d, _)| off(mid, flat(c), flat(d)).0)
            .any(|away| away > 5e-6 && away < 7e-3);
        if is_crowded {
            continue;
        }
        let v = &view.projection;
        let is_covered = |side: f64, grown: f64| {
            let q = mid + along.perp() * side;
            let world = v.origin + v.x * q.x + v.y * q.y;
            let p = case.frame.local_point(world);
            case.boxes
                .iter()
                .any(|b| in_box(b, p, toward, grown).is_some())
        };
        let sides = [0.004, -0.004].map(|s| (is_covered(s, -0.002), is_covered(s, 0.002)));
        if sides.iter().all(|(sure, _)| *sure) {
            assert_eq!(*pen, Medium, "{a:?} {b:?}");
        } else if sides.iter().any(|(_, perhaps)| !perhaps) {
            assert_eq!(*pen, Outline, "{a:?} {b:?}");
        }
    }
}

/// Up to eight boxes, one in each cell of a grid of 2 x 2 x 2, 2 m apart, so that none meets another.
fn case(sizes: &[([f64; 3], [f64; 3], bool)], angles: [f64; 3]) -> Case {
    let boxes = sizes
        .iter()
        .enumerate()
        .filter(|(_, s)| s.2)
        .map(|(i, (at, size, _))| {
            let cell = [i % 2, (i / 2) % 2, i / 4].map(|k| k as f64 * 2.0);
            let lo: [f64; 3] = std::array::from_fn(|k| cell[k] + at[k] * 0.9);
            let hi: [f64; 3] = std::array::from_fn(|k| lo[k] + 0.05 + size[k] * 0.95);
            (lo, hi)
        });
    let boxes = boxes.collect();
    let mut frame = turned(angles[0]);
    frame = about_y(&frame, angles[1]);
    // And about the world's x.
    let (s, c) = angles[2].to_radians().sin_cos();
    let t = |v: V3| V3::new(v.x, c * v.y - s * v.z, s * v.y + c * v.z);
    let frame = Frame {
        origin: V3::ZERO,
        x: t(frame.x),
        y: t(frame.y),
        z: t(frame.z),
    };
    Case { frame, boxes }
}

fn sizes() -> impl Strategy<Value = Vec<([f64; 3], [f64; 3], bool)>> {
    let one = prop::array::uniform3(0.0..1.0f64);
    prop::collection::vec((one.clone(), one, prop::bool::weighted(0.8)), 8)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn random_boxes_are_drawn_as_a_ray_sees_them(
        sizes in sizes(),
        angles in prop::array::uniform3(-180.0..180.0f64),
    ) {
        check_against_rays(&case(&sizes, angles));
    }

    /// Square to the sheet, most faces are seen edge on.
    #[test]
    fn upright_boxes_are_drawn_as_a_ray_sees_them(sizes in sizes(), quarter in 0u8..4) {
        check_against_rays(&case(&sizes, [90.0 * f64::from(quarter), 0.0, 0.0]));
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 20_000, failure_persistence: None, ..ProptestConfig::default() })]

    /// The two above for longer: `cargo test --release -p orbit-core --test draw_hlr -- --ignored`.
    #[test]
    #[ignore]
    fn sweep(sizes in sizes(), angles in prop::array::uniform3(-180.0..180.0f64), quarter in 0u8..4) {
        check_against_rays(&case(&sizes, angles));
        check_against_rays(&case(&sizes, [90.0 * f64::from(quarter), 0.0, 0.0]));
    }
}

// ---- Golden drawings, as text ----

#[test]
fn golden_views_of_the_house() {
    let h = house(turned(0.0));
    let around = house(turned(30.0));
    for (name, f, def) in [
        ("elevation_south", &h, north(&h)),
        (
            "elevation_east",
            &h,
            h.elevation((-1.0, 0.0), ElevationSite::Profile),
        ),
        (
            "elevation_north_full",
            &h,
            h.elevation((0.0, -1.0), ElevationSite::Full),
        ),
        (
            "section_long",
            &h,
            h.section((0.0, 1.5), (8.0, 1.5), (0.0, 1.0)),
        ),
        (
            "section_cross_30",
            &around,
            around.section((2.5, 0.0), (2.5, 5.0), (-1.0, 0.0)),
        ),
        ("plan_ground", &h, h.plan_at(1.2)),
        ("plan_ground_30", &around, around.plan_at(1.2)),
    ] {
        golden_text(name, &drawing(f, &def));
    }
}

#[test]
fn what_is_above_a_plan_is_dashed_only_there() {
    let h = house(turned(0.0));
    for def in [north(&h), h.section((2.5, 0.0), (2.5, 5.0), (-1.0, 0.0))] {
        assert!(segs(&drawing(&h, &def)).iter().all(|s| s.0 != Above));
    }
}

#[test]
fn neither_the_order_of_the_bodies_nor_their_cells_show_in_any_view() {
    for turn in [0.0, 30.0] {
        let h = house(turned(turn));
        let mut reversed = h.clone();
        reversed.bodies.reverse();
        reversed.cell_materials.reverse();
        let split = h.split();
        for def in [
            north(&h),
            h.elevation((-1.0, 0.0), ElevationSite::Full),
            h.section((2.5, 0.0), (2.5, 5.0), (-1.0, 0.0)),
            h.section((0.0, 1.5), (8.0, 1.5), (0.0, 1.0)),
            h.plan_at(1.2),
            h.plan_at(3.0),
            ViewDef::new(VIEW, "r", ViewKind::RoofPlan),
            ViewDef::new(VIEW, "s", ViewKind::SitePlan),
        ] {
            let what = format!("{turn} {:?}", def.kind);
            let d = drawing(&h, &def);
            assert_eq!(dump(&d), dump(&drawing(&h, &def)), "{what}: twice the same");
            assert_segs(&segs(&drawing(&reversed, &def)), &segs(&d), &what);
            assert_segs(&segs(&drawing(&split, &def)), &segs(&d), &what);
        }
    }
}
