//! Work package: Drawings. Implements hidden-line removal (13.4), in object space, over the convex pieces of the skins.
//!
//! A `Look` is a direction with what is in front of it cut away; a `Scene` is what there is to see in it: the pieces that
//! face the viewer, as polygons in the view plane with the planes they lie in, and the edges that may be drawn. Every
//! question about an edge is answered by stretches of it. For each polygon under it `Over` says along which stretch, and
//! to which side of the edge the polygon goes on; from that follow where the edge is hidden, where it is a silhouette, and
//! where it is no edge at all because the same plane of the same material goes on beyond it.
//!
//! Depth is compared by the distance of the edge from the plane of the piece, and not along the line of sight: a vertex may
//! be `T_VTX` from its plane, which on a steep face is any length along the line of sight.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use orbit_base::draw::Pen;

use crate::draw::source::DrawModel;
use crate::draw::stroke::{along, cleaned, common, without, Index, Stretches, Stroke};
use crate::draw::view::{View, ViewError};
use crate::ids::{InstId, MaterialId};
use crate::kernel::poly::{clip_ring, pairs, ring_width};
use crate::kernel::{skin_with, Cell, EdgeClass, Skin, Solid};
use crate::num::{from_lattice, Plane, Rect2, TOL, T_IN, T_ON, T_SEP, T_VTX, V2, V3};

/// A piece faces the viewer when the cosine between its normal and the line of sight is more than this. Below it a face of
/// 10 m is seen 10 micrometres wide, less than two points must be apart to be two.
const FACING: f64 = 1.0e-6;

/// Two pieces are in one plane when the sine of the angle between them is at most this and one of them is within `TOL` of
/// the plane of the other.
const SKEW: f64 = 1.0e-4;

/// A direction to look in.
#[derive(Clone, Debug)]
pub(crate) struct Look {
    pub origin: V3,
    // the axes of the drawing
    pub x: V3,
    pub y: V3,
    /// Toward the viewer. Of a view it is `x × y`; what is over a plan is looked at from below, on the same axes.
    pub toward: V3,
    /// Only what is beyond this plane is seen, its normal being `toward`.
    pub near: Option<Plane>,
    /// The same for site bodies, where it is not the same (13.2).
    pub near_site: Option<Plane>,
    /// How far beyond `near` one sees.
    pub depth: Option<f64>,
}

impl Look {
    /// What a view looks at: beyond its cut, or, for the site in an elevation, beyond the plane where the building begins.
    pub fn of(view: &View) -> Look {
        let p = &view.projection;
        Look {
            origin: p.origin,
            x: p.x,
            y: p.y,
            toward: p.x.cross(p.y),
            near: p.cut,
            near_site: p.cut.or(view.profile),
            depth: view.depth,
        }
    }

    pub fn flat(&self, p: V3) -> V2 {
        let v = p - self.origin;
        V2::new(v.dot(self.x), v.dot(self.y))
    }

    /// How far a point is beyond what one can see, on either end: at most zero for what is seen. Affine, both of them.
    fn beyond(&self, site: bool) -> [Option<(Plane, f64)>; 2] {
        let near = if site { self.near_site } else { self.near };
        let far = self.near.zip(self.depth).map(|(p, d)| (p.flipped(), d));
        [near.map(|p| (p, 0.0)), far]
    }

    fn clip(&self, ring: &[V3], site: bool) -> Vec<V3> {
        self.beyond(site)
            .into_iter()
            .flatten()
            .fold(ring.to_vec(), |ring, (plane, d)| {
                clip_ring(&ring, |p| plane.distance(p) - d - T_VTX)
            })
    }

    fn clip_edge(&self, a: V3, b: V3, site: bool) -> Option<(V3, V3)> {
        let (mut from, mut to) = (0.0f64, 1.0f64);
        for (plane, d) in self.beyond(site).into_iter().flatten() {
            let (da, db) = (plane.distance(a) - d, plane.distance(b) - d);
            if da > T_VTX && db > T_VTX {
                return None;
            }
            if da > T_VTX {
                from = from.max(da / (da - db));
            } else if db > T_VTX {
                to = to.min(da / (da - db));
            }
        }
        let at = |t: f64| {
            if t <= 0.0 {
                a
            } else if t >= 1.0 {
                b
            } else {
                a + (b - a) * t
            }
        };
        (to > from).then(|| (at(from), at(to)))
    }
}

/// What is done with an instance in a scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Role {
    /// Its edges are drawn, and it hides what is behind it.
    Seen,
    /// It hides what is behind it, and something else is drawn in its place: a symbol.
    Hides,
}

/// A piece that faces the viewer, or a cell cut by the plane of the view.
#[derive(Clone, Debug)]
pub(crate) struct Piece {
    /// counter-clockwise, in view coordinates
    ring: Vec<V2>,
    /// The sides of the ring as (outward normal, offset). Each has the whole ring behind it: a side of a few lattice steps
    /// may point anywhere, and would cut a corner off.
    sides: Vec<(V2, f64)>,
    /// out of the body
    normal: V3,
    /// the corners in space, before anything was cut off
    pts: Vec<V3>,
    material: MaterialId,
    pub inst: InstId,
    pub site: bool,
    /// It lies in the plane of the view, and everything else that is under it is behind it.
    in_front: bool,
    /// It hides what is behind it.
    opaque: bool,
}

/// An edge that may be drawn.
struct Edge {
    a: V3,
    b: V3,
    /// the pieces beside it that face the viewer, by number
    fronts: Vec<usize>,
    site: bool,
    src: InstId,
}

/// How a polygon lies under a line.
struct Over {
    exact: Option<(f64, f64)>,
    grown: (f64, f64),
    // It goes on to this side of the line all along the stretch.
    left: bool,
    right: bool,
}

/// A stretch as `Stretches` takes it: as it is, and as it would be of a polygon `TOL` larger.
type Hidden = (Option<(f64, f64)>, (f64, f64));

/// A line in space, seen.
struct Ray {
    a: V3,
    b: V3,
    p: V2,
    q: V2,
    length: f64,
}

impl Ray {
    fn new(look: &Look, a: V3, b: V3) -> Option<Ray> {
        let (p, q) = (look.flat(a), look.flat(b));
        let length = (q - p).length();
        (length > T_SEP).then_some(Ray { a, b, p, q, length })
    }

    fn at(&self, t: f64) -> V2 {
        along(self.p, self.q, self.length, t)
    }

    fn bounds(&self) -> Rect2 {
        Rect2::from_points([self.p, self.q])
    }
}

impl Piece {
    fn bounds(&self) -> Rect2 {
        Rect2::from_points(self.ring.iter().copied())
    }

    fn over(&self, r: &Ray) -> Option<Over> {
        let (mut from, mut to) = (0.0f64, r.length);
        let (mut lo, mut hi) = (0.0f64, r.length);
        for (n, d) in &self.sides {
            let (da, db) = (n.dot(r.p) - d, n.dot(r.q) - d);
            if da > TOL && db > TOL {
                return None;
            }
            let cross = |level: f64| r.length * (da - level) / (da - db);
            if da > TOL {
                from = from.max(if db < 0.0 { cross(0.0) } else { r.length });
                lo = lo.max(cross(TOL));
            } else if db > TOL {
                to = to.min(if da < 0.0 { cross(0.0) } else { 0.0 });
                hi = hi.min(cross(TOL));
            }
        }
        if hi <= lo {
            return None;
        }
        // Convex as it is, the polygon has the triangle between the stretch and any one of its corners in it.
        let u = (r.q - r.p) / r.length;
        let aside = self.ring.iter().map(|v| u.cross(*v - r.p));
        let (low, high) = aside.fold((0.0f64, 0.0f64), |(l, h), d| (l.min(d), h.max(d)));
        Some(Over {
            exact: (to > from).then_some((from, to)),
            grown: (lo, hi),
            left: high > TOL,
            right: low < -TOL,
        })
    }

    /// What this hides of a line that lies under it as `over` says. A line does not pass through the inside of a piece, but
    /// it does pass the plane of one along its border, where bodies are in contact: the corner of a wall behind a lower
    /// one. Then only what is behind the plane is hidden.
    fn hides(&self, r: &Ray, over: &Over) -> Option<Hidden> {
        let whole = Some((over.exact, over.grown));
        if self.in_front {
            return whole;
        }
        let at = |t: f64| self.height(r.a + (r.b - r.a) * (t / r.length));
        let (lo, hi) = over.exact.unwrap_or(over.grown);
        let (from, to) = (at(lo), at(hi));
        if from.max(to) <= TOL || from.min(to) >= -TOL {
            return whole.filter(|_| (from + to) / 2.0 < -TOL);
        }
        // Where it is at a height, of a line that is higher at one end than at the other.
        let level = |h: f64| lo + (hi - lo) * (from - h) / (from - to);
        let behind = |(a, b): (f64, f64), h: f64| {
            let (a, b) = if from < to {
                (a, b.min(level(h)))
            } else {
                (a.max(level(h)), b)
            };
            (b > a).then_some((a, b))
        };
        let grown = behind(over.grown, TOL)?;
        Some((over.exact.and_then(|e| behind(e, 0.0)), grown))
    }

    /// How far a point is out from the plane of the piece.
    fn height(&self, p: V3) -> f64 {
        self.pts.first().map_or(0.0, |o| self.normal.dot(p - *o))
    }

    fn holds(&self, p: V2) -> bool {
        self.sides.iter().all(|(n, d)| n.dot(p) <= *d)
    }

    /// Whether this and another piece read as one surface where they meet.
    fn is_one_with(&self, o: &Piece) -> bool {
        let level = |a: &Piece, b: &Piece| b.pts.iter().all(|p| a.height(*p).abs() <= TOL);
        self.material == o.material
            && self.site == o.site
            && self.in_front == o.in_front
            && self.normal.dot(o.normal) > 0.0
            && self.normal.cross(o.normal).length() <= SKEW
            && (level(self, o) || level(o, self))
    }
}

/// The sides of a ring that runs counter-clockwise.
fn sides(ring: &[V2]) -> Vec<(V2, f64)> {
    pairs(ring)
        .filter_map(|(a, b)| {
            let n = -(b - a).normalized()?.perp();
            let far = ring.iter().map(|p| n.dot(*p)).max_by(f64::total_cmp)?;
            Some((n, far))
        })
        .collect()
}

/// What can be seen of a model in one direction.
pub(crate) struct Scene {
    look: Look,
    pieces: Vec<Piece>,
    edges: Vec<Edge>,
    index: Index,
}

impl Scene {
    /// `role` says what is done with an instance; None leaves it out. With `see_through` what is transparent hides nothing
    /// (13.2).
    pub fn new(
        model: &DrawModel,
        look: Look,
        see_through: bool,
        role: impl Fn(InstId) -> Option<Role>,
    ) -> Result<Scene, ViewError> {
        let mut scene = Scene {
            look,
            pieces: Vec::new(),
            edges: Vec::new(),
            index: Index::new(std::iter::empty()),
        };
        let clear: BTreeSet<MaterialId> = model
            .materials
            .iter()
            .filter(|(_, m)| see_through && m.transparent)
            .map(|(id, _)| *id)
            .collect();
        for (b, body) in model.bodies.iter().enumerate() {
            // What is drawn otherwise has a skin of its own.
            let mut groups: BTreeMap<(Role, bool), Vec<usize>> = BTreeMap::new();
            for (c, cell) in body.cells.iter().enumerate() {
                let inst = cell.tag.inst;
                if let Some(role) = role(inst) {
                    let site = model.is_site(inst);
                    groups.entry((role, site)).or_default().push(c);
                }
            }
            for ((role, site), of) in groups {
                let cells: Vec<&Cell> = of.iter().filter_map(|c| body.cells.get(*c)).collect();
                let skin = if of.len() == body.cells.len() {
                    Cow::Borrowed(&body.skin)
                } else {
                    // Where a cell came from is not needed any more, so its number finds its material.
                    let numbered: Vec<Cell> = cells
                        .iter()
                        .zip(0u32..)
                        .map(|(c, parent)| Cell {
                            parent,
                            ..(*c).clone()
                        })
                        .collect();
                    let own: Vec<MaterialId> =
                        of.iter().map(|c| model.material_of(b, *c)).collect();
                    let made = skin_with(&numbered, |c| {
                        own.get(c.parent as usize).copied().unwrap_or_default()
                    });
                    Cow::Owned(made.map_err(|error| ViewError::Skin {
                        body: body.id,
                        error,
                    })?)
                };
                let insts: Vec<InstId> = cells.iter().map(|c| c.tag.inst).collect();
                scene.add_skin(&skin, &insts, body.id, (role, site), &clear);
                for (cell, c) in cells.into_iter().zip(&of) {
                    let material = model.material_of(b, *c);
                    scene.add_section(cell, material, site, !clear.contains(&material));
                }
            }
        }
        scene.index = Index::new(scene.pieces.iter().map(Piece::bounds));
        Ok(scene)
    }

    fn add_skin(
        &mut self,
        skin: &Skin,
        insts: &[InstId],
        src: InstId,
        (role, site): (Role, bool),
        clear: &BTreeSet<MaterialId>,
    ) {
        let point = |v: u32| skin.verts.get(v as usize).copied().unwrap_or_default();
        // The pieces beside each edge that is drawn: the number of the piece when it is seen, and whether it is turned to
        // the viewer at all.
        let mut beside: BTreeMap<(u32, u32), Vec<(Option<usize>, bool)>> = BTreeMap::new();
        if role == Role::Seen {
            let ends = skin.edges.iter().map(|e| (e.a.min(e.b), e.a.max(e.b)));
            beside.extend(ends.map(|e| (e, Vec::new())));
        }
        for p in &skin.pieces {
            let turned = p.normal.dot(self.look.toward) > FACING;
            let mut number = None;
            if turned {
                let pts: Vec<V3> = p.ring.iter().map(|v| point(*v).to_v3()).collect();
                let seen = self.look.clip(&pts, site);
                let ring: Vec<V2> = seen.iter().map(|q| self.look.flat(*q)).collect();
                number = self.add_piece(Piece {
                    ring,
                    sides: Vec::new(),
                    normal: p.normal,
                    pts,
                    material: p.material,
                    inst: insts.get(p.source.0 as usize).copied().unwrap_or(src),
                    site,
                    in_front: false,
                    opaque: !clear.contains(&p.material),
                });
            }
            for (a, b) in pairs(&p.ring) {
                if let Some(of) = beside.get_mut(&(a.min(b), a.max(b))) {
                    of.push((number, turned));
                }
            }
        }
        for e in &skin.edges {
            let Some(of) = beside.get(&(e.a.min(e.b), e.a.max(e.b))) else {
                continue;
            };
            let fronts: Vec<usize> = of.iter().filter_map(|(n, _)| *n).collect();
            // "Smooth-group edges only where one adjacent piece faces front and the other back."
            let is_drawn = match e.class {
                EdgeClass::Crease => true,
                EdgeClass::Smooth => of.iter().any(|(_, turned)| !turned),
            };
            if fronts.is_empty() || !is_drawn {
                continue;
            }
            let (a, b) = (point(e.a).to_v3(), point(e.b).to_v3());
            if let Some((a, b)) = self.look.clip_edge(a, b, site) {
                self.edges.push(Edge {
                    a,
                    b,
                    fronts,
                    site,
                    src,
                });
            }
        }
    }

    /// Adds a piece, unless it is seen as a line. Its ring may run either way round: from below, all do the other way.
    fn add_piece(&mut self, mut p: Piece) -> Option<usize> {
        p.ring.dedup();
        let solid: Vec<V3> = p.ring.iter().map(|q| q.with_z(0.0)).collect();
        let o = *solid.first()?;
        let twice: f64 = pairs(&solid).map(|(a, b)| (a - o).cross(b - o).z).sum();
        if twice < 0.0 {
            p.ring.reverse();
        }
        let solid: Vec<V3> = p.ring.iter().map(|q| q.with_z(0.0)).collect();
        if p.ring.len() < 3 || ring_width(&solid, V3::Z) <= T_IN {
            return None;
        }
        p.sides = sides(&p.ring);
        self.pieces.push(p);
        Some(self.pieces.len() - 1)
    }

    /// "The poche regions of 13.3 are added as occluders lying in the plane": the section of one cell, which is convex. Of
    /// the site in an elevation, it is that by the plane where the building begins.
    fn add_section(&mut self, cell: &Cell, material: MaterialId, site: bool, opaque: bool) {
        let near = if site {
            self.look.near_site
        } else {
            self.look.near
        };
        let Some(plane) = near else { return };
        let (lo, hi) = cell.extent(plane.n);
        if hi <= plane.d || lo > plane.d + T_ON {
            return;
        }
        let one = Solid {
            cells: vec![cell.clone()],
        };
        let (x, y) = crate::kernel::poly::plane_axes(plane.n);
        for ring in one.section(&plane).pieces {
            let pts: Vec<V3> = ring
                .iter()
                .map(|[u, v]| x * from_lattice(*u) + y * from_lattice(*v) + plane.n * plane.d)
                .collect();
            self.add_piece(Piece {
                ring: pts.iter().map(|p| self.look.flat(*p)).collect(),
                sides: Vec::new(),
                normal: plane.n,
                pts,
                material,
                inst: cell.tag.inst,
                site,
                in_front: true,
                opaque,
            });
        }
    }

    /// The pieces under a line, with how they lie there.
    fn under<'a>(&'a self, r: &'a Ray) -> impl Iterator<Item = (usize, &'a Piece, Over)> {
        let near = self.index.near(&r.bounds()).into_iter();
        near.filter_map(move |i| {
            let p = self.pieces.get(i)?;
            Some((i, p, p.over(r)?))
        })
    }

    /// Every edge as it is seen, inside a rectangle or a little beyond it. "A visible segment is drawn with the `Outline` pen
    /// when a point just to one side of it is covered by no occluder, otherwise `Medium`"; a stretch of an edge of the
    /// building that only the site hides is drawn with the `Hidden` pen (13.2).
    pub fn strokes(&self, frame: &Rect2) -> Vec<Stroke> {
        let mut out = Vec::new();
        for e in &self.edges {
            let Some(r) = Ray::new(&self.look, e.a, e.b) else {
                continue;
            };
            let (p, q) = (r.bounds().min, r.bounds().max);
            let apart = p.x > frame.max.x || p.y > frame.max.y;
            if !(apart || q.x < frame.min.x || q.y < frame.min.y) {
                self.edge(e, &r, &mut out);
            }
        }
        out
    }

    fn edge(&self, e: &Edge, r: &Ray, out: &mut Vec<Stroke>) {
        let [mut by_building, mut by_site, mut left, mut right, mut seam] =
            std::array::from_fn(|_| Stretches::default());
        let fronts: Vec<(&Piece, Over)> = e
            .fronts
            .iter()
            .filter_map(|i| self.pieces.get(*i))
            .filter_map(|p| Some((p, p.over(r)?)))
            .collect();
        for (i, p, over) in self.under(r) {
            let own = e.fronts.contains(&i);
            if let Some((exact, grown)) = p.hides(r, &over).filter(|_| p.opaque && !own) {
                let hidden = if p.site {
                    &mut by_site
                } else {
                    &mut by_building
                };
                hidden.add(exact, grown);
            }
            // The same surface, going on beyond the edge: "stacked walls of one material show no seam".
            let goes_on = !own
                && fronts.iter().any(|(f, of)| {
                    let across = (of.left && !of.right && over.right && !over.left)
                        || (of.right && !of.left && over.left && !over.right);
                    across && f.is_one_with(p)
                });
            if goes_on {
                seam.add(over.exact, over.grown);
            }
            if p.opaque || own {
                if over.left {
                    left.add(over.exact, over.grown);
                }
                if over.right {
                    right.add(over.exact, over.grown);
                }
            }
        }

        let mut push = |of: &[(f64, f64)], pen: Pen| {
            let strokes = of.iter().filter(|(from, to)| to - from > T_SEP);
            out.extend(strokes.map(|(from, to)| Stroke::new(r.at(*from), r.at(*to), pen, e.src)));
        };
        by_building.extend(&seam);
        let mut all = by_building.clone();
        all.extend(&by_site);
        let visible = all.gaps(r.length);
        let mut open = left.gaps(r.length);
        open.extend(right.gaps(r.length));
        open.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let open = cleaned(open, r.length);
        push(&common(&visible, &open), Pen::Outline);
        push(&without(&visible, &open), Pen::Medium);
        if !e.site {
            let buried = without(&by_building.gaps(r.length), &by_site.gaps(r.length));
            push(&buried, Pen::Hidden);
        }
    }

    /// The parts of a line in space that pieces of some sort hide.
    pub fn hidden(&self, a: V3, b: V3, by: impl Fn(&Piece) -> bool) -> Vec<(V2, V2)> {
        let Some(r) = Ray::new(&self.look, a, b) else {
            return Vec::new();
        };
        let mut of = Stretches::default();
        for (_, p, over) in self.under(&r) {
            if let Some((exact, grown)) = p.hides(&r, &over).filter(|_| p.opaque && by(p)) {
                of.add(exact, grown);
            }
        }
        without(&[(0.0, r.length)], &of.gaps(r.length))
            .into_iter()
            .map(|(from, to)| (r.at(from), r.at(to)))
            .collect()
    }

    /// Whether a piece of some sort is over a point, between it and the viewer.
    pub fn covers(&self, at: V3, by: impl Fn(&Piece) -> bool) -> bool {
        let p = self.look.flat(at);
        let near = self.index.near(&Rect2::from_points([p]));
        near.into_iter()
            .filter_map(|i| self.pieces.get(i))
            .any(|q| q.opaque && by(q) && q.holds(p) && (q.in_front || q.height(at) < -TOL))
    }
}

/// The hidden-line view of a model: what is beyond the cut of a view, or all there is where it has none. `symbols` are the
/// instances drawn as something else, which hide what is behind them all the same.
pub(crate) fn scene(
    model: &DrawModel,
    view: &View,
    symbols: &BTreeSet<InstId>,
    of: impl Fn(InstId) -> bool,
) -> Result<Scene, ViewError> {
    Scene::new(model, Look::of(view), view.see_through, |inst| {
        let role = if symbols.contains(&inst) {
            Role::Hides
        } else {
            Role::Seen
        };
        (view.shown.contains(&inst) && of(inst)).then_some(role)
    })
}
