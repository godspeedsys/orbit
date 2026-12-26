//! Work package: Renderer and CLI. Implements picking (11.1): a ray against cells through an R-tree, with no GPU.
//!
//! There are two pickers. `Model::pick` is the exact one of the specification, against the cells. `Scene::pick` meets
//! what is drawn, for a scene that has no model behind it.

use rstar::{RTree, RTreeObject, SelectionFunction, AABB};

use crate::eval::Model;
use crate::ids::InstId;
use crate::kernel::Cell;
use crate::num::{Aabb, FP_BOUND, TOL, V3};
use crate::scene::Scene;

/// `t` is the distance along the ray in metres, whatever the length of the direction it was given with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub inst: InstId,
    pub point: V3,
    pub t: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Ray {
    origin: V3,
    /// unit
    dir: V3,
}

impl Ray {
    fn new(origin: V3, dir: V3) -> Option<Ray> {
        let finite = origin.dot(origin).is_finite();
        let dir = dir.normalized().filter(|_| finite)?;
        Some(Ray { origin, dir })
    }

    fn at(&self, t: f64) -> V3 {
        self.origin + self.dir * t
    }

    /// Where the ray enters the intersection of the half-spaces n·x <= d, given as (n, d): 0 when it starts inside.
    fn enter(&self, planes: impl IntoIterator<Item = (V3, f64)>) -> Option<f64> {
        let (mut t0, mut t1) = (0.0f64, f64::INFINITY);
        for (n, d) in planes {
            let above = n.dot(self.origin) - d;
            let rate = n.dot(self.dir);
            if rate.abs() < 1e-12 {
                if above > FP_BOUND {
                    return None;
                }
            } else if rate < 0.0 {
                t0 = t0.max(-above / rate);
            } else {
                t1 = t1.min(-above / rate);
            }
        }
        (t0 <= t1).then_some(t0)
    }

    fn enter_box(&self, b: &Aabb) -> Option<f64> {
        self.enter([
            (V3::X, b.max.x),
            (-V3::X, -b.min.x),
            (V3::Y, b.max.y),
            (-V3::Y, -b.min.y),
            (V3::Z, b.max.z),
            (-V3::Z, -b.min.z),
        ])
    }

    /// Where the ray crosses a triangle, from either side.
    fn cross_triangle(&self, [a, b, c]: [V3; 3]) -> Option<f64> {
        let (e1, e2) = (b - a, c - a);
        let p = self.dir.cross(e2);
        let det = e1.dot(p);
        // Relative to the triangle's size, so a small triangle is not mistaken for one seen edge on.
        if det.abs() <= 1e-12 * e1.length() * e2.length() {
            return None;
        }
        let s = self.origin - a;
        let q = s.cross(e1);
        let (u, v) = (s.dot(p) / det, self.dir.dot(q) / det);
        // A little beyond the sides, so a ray through the diagonal of a quad does not slip between its triangles.
        let slack = 1e-6;
        let t = e2.dot(q) / det;
        (u >= -slack && v >= -slack && u + v <= 1.0 + slack && t >= 0.0).then_some(t)
    }
}

struct Entry<'a> {
    bounds: Aabb,
    cell: &'a Cell,
    /// (body, cell): decides between two cells met at the same point
    order: (usize, usize),
}

impl RTreeObject for Entry<'_> {
    type Envelope = AABB<[f64; 3]>;

    fn envelope(&self) -> Self::Envelope {
        let (a, b) = (self.bounds.min, self.bounds.max);
        AABB::from_corners([a.x, a.y, a.z], [b.x, b.y, b.z])
    }
}

impl<'a> SelectionFunction<Entry<'a>> for Ray {
    fn should_unpack_parent(&self, envelope: &AABB<[f64; 3]>) -> bool {
        let ([ax, ay, az], [bx, by, bz]) = (envelope.lower(), envelope.upper());
        let bounds = Aabb {
            min: V3::new(ax, ay, az),
            max: V3::new(bx, by, bz),
        };
        self.enter_box(&bounds).is_some()
    }
}

/// An index over the cells of a model, for as many rays as one likes.
pub struct Picker<'a> {
    tree: RTree<Entry<'a>>,
}

impl<'a> Picker<'a> {
    pub fn new(model: &'a Model) -> Picker<'a> {
        let cells = model.bodies.iter().enumerate().flat_map(|(b, body)| {
            let cells = body.cells.iter().enumerate();
            cells.map(move |(c, cell)| Entry {
                bounds: cell.aabb().grown(TOL),
                cell,
                order: (b, c),
            })
        });
        // A cell is a bounded polytope (K1). Fewer than four planes bound nothing.
        let cells = cells.filter(|e| !e.bounds.is_empty() && e.cell.planes.len() >= 4);
        Picker {
            tree: RTree::bulk_load(cells.collect()),
        }
    }

    /// The nearest cell the ray meets. A ray that starts inside a cell meets that cell at once.
    pub fn pick(&self, origin: V3, dir: V3) -> Option<Hit> {
        let ray = Ray::new(origin, dir)?;
        self.tree
            .locate_with_selection_function(ray)
            .filter_map(|e| {
                let t = ray.enter(e.cell.planes.iter().map(|p| (p.n, p.d)))?;
                Some((t, e))
            })
            .min_by(|(t, a), (u, b)| t.total_cmp(u).then(a.order.cmp(&b.order)))
            .map(|(t, e)| Hit {
                inst: e.cell.tag.inst,
                point: ray.at(t),
                t,
            })
    }
}

impl Model {
    /// The nearest instance a ray meets: "a ray against cells through an R-tree, returning the instance". Section
    /// 11.1. The index is built for the call; many rays at one model go through a [`Picker`].
    pub fn pick(&self, origin: V3, dir: V3) -> Option<Hit> {
        Picker::new(self).pick(origin, dir)
    }
}

impl Scene {
    /// The nearest item whose triangles a ray meets, by index into `items`. The first item wins a tie.
    pub fn pick(&self, origin: V3, dir: V3) -> Option<(usize, Hit)> {
        let ray = Ray::new(origin, dir)?;
        let world = |[x, y, z]: [f32; 3]| self.origin + V3::new(x.into(), y.into(), z.into());
        let mut best: Option<(usize, Hit)> = None;
        for (i, item) in self.items.iter().enumerate() {
            // Grown by the rounding of f32 positions at the far end of the world.
            if ray.enter_box(&item.bounds.grown(1e-3)).is_none() {
                continue;
            }
            for triangle in self.triangles(item) {
                let Some(t) = ray.cross_triangle(triangle.map(world)) else {
                    continue;
                };
                if best.as_ref().is_none_or(|(_, h)| t < h.t) {
                    let hit = Hit {
                        inst: item.inst,
                        point: ray.at(t),
                        t,
                    };
                    best = Some((i, hit));
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::MaterialId;
    use crate::kernel::Body;
    use crate::num::Plane;
    use crate::scene::tests::{body, box_cell, box_item, info, model};
    use crate::scene::Material;
    use proptest::prelude::*;

    fn v(x: f64, y: f64, z: f64) -> V3 {
        V3::new(x, y, z)
    }

    fn row_of_boxes() -> Model {
        let one = |i: u32| {
            let x = f64::from(i) * 3.0;
            let id = u128::from(i) + 1;
            let cell = box_cell(InstId(id), v(x, 0., 0.), v(x + 1., 1., 1.));
            body(id, vec![cell], MaterialId(1))
        };
        let names = (1..=20).map(|i| (i, info("b", None))).collect();
        model(names, (0..20).map(one).collect())
    }

    #[test]
    fn picks_the_nearest_from_either_end() {
        let m = row_of_boxes();
        let hit = m.pick(v(-5., 0.5, 0.5), V3::X).unwrap();
        assert_eq!(
            (hit.inst, hit.t, hit.point),
            (InstId(1), 5.0, v(0., 0.5, 0.5))
        );
        let hit = m.pick(v(100., 0.5, 0.5), -V3::X).unwrap();
        assert_eq!((hit.inst, hit.t), (InstId(20), 42.0));
    }

    #[test]
    fn t_is_metres_whatever_the_length_of_the_direction() {
        let hit = row_of_boxes()
            .pick(v(6.5, 0.5, 11.), v(0., 0., -250.))
            .unwrap();
        assert_eq!((hit.inst, hit.t), (InstId(3), 10.0));
    }

    #[test]
    fn misses_and_bad_rays_are_none() {
        let m = row_of_boxes();
        for (o, d) in [
            (v(-5., 0.5, 2.0), V3::X),  // above
            (v(-5., 0.5, 0.5), -V3::X), // behind
            (v(2., -5., 0.5), V3::Y),   // between two boxes
            (V3::ZERO, V3::ZERO),       // no direction
            (v(f64::NAN, 0., 0.), V3::X),
            (V3::ZERO, v(f64::INFINITY, 0., 0.)),
        ] {
            assert_eq!(m.pick(o, d), None, "{o:?} {d:?}");
            assert_eq!(m.scene().pick(o, d), None, "{o:?} {d:?}");
        }
        assert_eq!(model(vec![], vec![]).pick(V3::ZERO, V3::X), None);
    }

    #[test]
    fn a_ray_that_starts_inside_a_cell_meets_it_at_once() {
        let hit = row_of_boxes().pick(v(3.5, 0.5, 0.5), V3::X).unwrap();
        assert_eq!((hit.inst, hit.t), (InstId(2), 0.0));
    }

    #[test]
    fn cells_of_two_members_tell_their_instances_apart() {
        let cells = vec![
            box_cell(InstId(1), V3::ZERO, v(1., 1., 1.)),
            box_cell(InstId(2), v(1., 0., 0.), v(2., 1., 1.)),
        ];
        let b: Body = body(1, cells, MaterialId(1));
        let m = model(vec![], vec![b]);
        assert_eq!(m.pick(v(0.5, 0.5, 5.), -V3::Z).unwrap().inst, InstId(1));
        assert_eq!(m.pick(v(1.5, 0.5, 5.), -V3::Z).unwrap().inst, InstId(2));
        // on the seam both are met at the same point: the first cell wins
        assert_eq!(m.pick(v(1.0, 0.5, 5.), -V3::Z).unwrap().inst, InstId(1));
    }

    #[test]
    fn an_oblique_cell_is_met_on_its_slope_and_not_on_its_box() {
        // the box with its upper east half cut away by the plane x + z = 1
        let mut cell = box_cell(InstId(1), V3::ZERO, v(1., 1., 1.));
        let h = std::f64::consts::FRAC_1_SQRT_2;
        cell.planes.push(Plane {
            n: v(h, 0., h),
            d: h,
        });
        let m = model(vec![], vec![body(1, vec![cell], MaterialId(1))]);
        let hit = m.pick(v(0.75, 0.5, 5.), -V3::Z).unwrap();
        assert!((hit.point.z - 0.25).abs() < 1e-12);
        assert_eq!(
            m.pick(v(2., 0.5, 0.9), v(-1., 0., 1.)),
            None,
            "passes through the box only"
        );
    }

    #[test]
    fn a_cell_without_planes_is_never_met() {
        let mut cell = box_cell(InstId(1), V3::ZERO, v(1., 1., 1.));
        cell.planes.clear();
        let m = model(vec![], vec![body(1, vec![cell], MaterialId(1))]);
        assert_eq!(m.pick(v(-1., 0.5, 0.5), V3::X), None);
    }

    #[test]
    fn scene_pick_finds_the_item_and_its_index() {
        let m = Material::unknown(MaterialId(1));
        let items = vec![
            box_item(5, v(0., 0., 0.), v(1., 1., 1.), &m),
            box_item(6, v(0., 0., 3.), v(1., 1., 4.), &m),
        ];
        let s = Scene::assemble(vec![m], items, vec![]);
        let (i, hit) = s.pick(v(0.5, 0.5, 9.), -V3::Z).unwrap();
        assert_eq!((i, hit.inst, hit.t), (1, InstId(6), 5.0));
        // from inside a box the far side is met, because a scene is a set of surfaces
        let (i, hit) = s.pick(v(0.5, 0.5, 0.5), -V3::Z).unwrap();
        assert_eq!((i, hit.t), (0, 0.5));
    }

    proptest! {
        /// The R-tree finds what testing every cell finds, and the drawn triangles agree with the cells.
        #[test]
        fn index_and_scene_agree_with_brute_force(
            boxes in prop::collection::vec(
                (prop::array::uniform3(-20i32..20), prop::array::uniform3(1i32..8)), 1..40),
            from in prop::array::uniform3(-1.0..1.0f64),
            to in prop::array::uniform3(-25.0..25.0f64),
        ) {
            let bodies = boxes.iter().enumerate().map(|(i, ([x, y, z], [a, b, c]))| {
                let lo = v((*x).into(), (*y).into(), (*z).into());
                let hi = lo + v((*a).into(), (*b).into(), (*c).into());
                body(i as u128, vec![box_cell(InstId(i as u128), lo, hi)], MaterialId(1))
            }).collect();
            let m = model(vec![], bodies);
            let from = v(from[0], from[1], from[2]).normalized();
            prop_assume!(from.is_some());
            let origin = from.unwrap() * 100.0; // outside every box
            let dir = v(to[0], to[1], to[2]) - origin;
            let ray = Ray::new(origin, dir).unwrap();
            let all = m.bodies.iter().flat_map(|b| &b.cells);
            let brute = all.filter_map(|c| ray.enter(c.planes.iter().map(|p| (p.n, p.d)))).min_by(f64::total_cmp);
            let hit = m.pick(origin, dir);
            prop_assert_eq!(hit.map(|h| h.t), brute);
            let drawn = m.scene().pick(origin, dir).map(|(_, h)| h.t);
            match (brute, drawn) {
                (Some(t), Some(u)) => prop_assert!((t - u).abs() < 1e-3),
                (None, None) => {}
                // Only a ray that grazes an edge may be read differently.
                (t, u) => {
                    let clear = |d: f64| m.bodies.iter().flat_map(|b| &b.cells)
                        .filter_map(|c| ray.enter(c.planes.iter().map(|p| (p.n, p.d + d)))).count();
                    prop_assert!(clear(1e-3) != clear(-1e-3), "{t:?} {u:?}");
                }
            }
        }
    }
}
