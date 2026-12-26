//! Work package: Floors, plan, solids, site. Implements `floor` (4.7, 8.2).
//!
//! Pure functions on a resolved outline: a written one comes from [`written_outline`], an automatic one from the level's
//! plan (`kinds::plan::level_plan`). [`Slab`] gives the cells, what the wells take out of them, the area and the anchors;
//! [`guards`] measures what stands along the edges, and [`guard_row`] holds it to the rule `floor.guard` (7.2).

use std::sync::Arc;

use crate::eval::Anchor;
use crate::ids::{InstId, Sym};
use crate::kernel::{settle, Cell, CellTag, ConvexRegion, FaceOrigin, PathError, Region2, Solid};
use crate::kinds::plan::{edges, Edge};
use crate::kinds::stair::plan::{alongside, less, Span};
use crate::kinds::stair::rail::{Standing, WALL_REACH};
use crate::kinds::{AnchorClass, Catalog, EdgeRun};
use crate::num::{Frame, Plane, Rect2, TOL, T_IN, V2, V3};
use crate::units::message_metres;
use crate::value::Path2;
use orbit_base::bundle::{AttestRow, HostForm};
use orbit_base::rules::{rule_registry, Measure};

/// Adds what this file defines to the catalogue (15.2). Nothing yet.
pub fn register(cat: &mut Catalog) {}

// ---- The slab ----

/// `outline:` and `holes:`, read in the block's own frame (4.2), in the world: counter-clockwise there too, mirrored or not,
/// with each label on its own edge. A vertex that is a point already (`Path2::fixed`) is moved by no frame; the holes a path
/// brings with it have no such mark, and are in the world when all its vertices are.
pub fn written_outline(
    frame: &Frame,
    outline: &Path2,
    holes: &[Path2],
) -> Result<Path2, PathError> {
    if !outline.closed || holes.iter().any(|h| !h.closed) {
        return Err(PathError::Open);
    }
    let moved = |p: V2| frame.point(p.with_z(0.0)).xy();
    let is_fixed = |path: &Path2, i: usize| path.fixed.get(i).copied().unwrap_or(false);
    let place = |path: &Path2| -> Vec<V2> {
        let pts = path.pts.iter().enumerate();
        pts.map(|(i, p)| if is_fixed(path, i) { *p } else { moved(*p) })
            .collect()
    };
    let in_world = (0..outline.pts.len()).all(|i| is_fixed(outline, i));
    let inner = |ring: &Vec<V2>| match in_world {
        true => ring.clone(),
        false => ring.iter().map(|p| moved(*p)).collect(),
    };
    Path2 {
        pts: place(outline),
        fixed: vec![true; outline.pts.len()],
        holes: outline
            .holes
            .iter()
            .map(inner)
            .chain(holes.iter().map(place))
            .collect(),
        ..outline.clone()
    }
    .normalise()
}

/// A floor with its outline resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct Slab {
    pub inst: InstId,
    /// the floor's own frame in the world
    pub frame: Frame,
    /// normalised, in the world: one for each part, of which an automatic floor may have several
    pub outline: Vec<Arc<Path2>>,
    /// the elevation of its top
    pub top: f64,
    pub thickness: f64,
}

/// A slab, or a mass of ground, with its voids taken out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cut {
    pub cells: Vec<Cell>,
    /// slivers that nothing beside them could take (5.3)
    pub dropped: Vec<Cell>,
    /// what each void took, in the order of the voids. Where two overlap, the first has it
    pub removed: Vec<Solid>,
}

/// The cells of a shell less some voids. Each void takes what those before it have left.
pub fn cut(shell: Vec<Cell>, voids: &[ConvexRegion]) -> Cut {
    let mut left = Solid { cells: shell };
    let mut removed = Vec::with_capacity(voids.len());
    for v in voids {
        let (kept, taken) = left.subtract_region(v);
        left = kept;
        removed.push(taken);
    }
    let settled = settle(left.cells);
    Cut {
        cells: settled.cells,
        dropped: settled.dropped,
        removed,
    }
}

impl Slab {
    pub fn base(&self) -> f64 {
        self.top - self.thickness
    }

    /// The shell: a prism over each part. The feature of a side face is the number of its edge in `edges`; the bottom and
    /// the top have the next two numbers after the last edge.
    pub fn shell(&self) -> Result<Vec<Cell>, PathError> {
        self.prisms("slab")
    }

    /// The same for anything that stands upright on an outline, its cells in a role of its own.
    pub(in crate::kinds) fn prisms(&self, role: &str) -> Result<Vec<Cell>, PathError> {
        let count = |p: &Path2| p.pts.len() + p.holes.iter().map(Vec::len).sum::<usize>();
        let all: usize = self.outline.iter().map(|p| count(p)).sum();
        let mut before = 0;
        let mut out: Vec<Cell> = Vec::new();
        for part in &self.outline {
            let own = count(part);
            let feature = |f: u32| match f as usize {
                side if side < own => (before + side) as u32,
                end if end < own + 2 => (all + end - own) as u32,
                _ => f,
            };
            for mut cell in Solid::prism(part, self.base(), self.top)?.cells {
                for face in &mut cell.faces {
                    face.origin = FaceOrigin {
                        feature: feature(face.origin.feature),
                        ..face.origin.clone()
                    };
                }
                let index = out.len() as u32;
                let tag = CellTag {
                    inst: self.inst,
                    part: 0,
                    role: role.into(),
                    index,
                };
                out.push(cell.stamped(&tag, index));
            }
            before += own;
        }
        Ok(out)
    }

    /// The slab less some voids: wells, passages, openings. Each takes what those before it have left.
    pub fn cut(&self, voids: &[ConvexRegion]) -> Result<Cut, PathError> {
        Ok(cut(self.shell()?, voids))
    }

    /// The plan area, less the holes of the outline. Wells are not taken off.
    pub fn area(&self) -> f64 {
        let regions = self
            .outline
            .iter()
            .filter_map(|p| Region2::from_path(p).ok());
        regions.map(|r| r.area()).sum()
    }

    /// The least rectangle round the plan along the floor's own axes.
    fn bounds(&self) -> Rect2 {
        let points = self.outline.iter().flat_map(|p| p.pts.iter().copied());
        Rect2::from_points(points.map(|p| self.frame.local_point(p.with_z(self.top)).xy()))
    }

    /// The names of the anchors, those of the free runs (4.7) among them when they are parts of an edge.
    pub fn anchor_names(&self, free: &[EdgeRun]) -> Vec<Sym> {
        let points = ["top_face", "bottom_face", "sw", "se", "ne", "nw", "center"];
        let mut names: Vec<Sym> = points.map(Sym::from).to_vec();
        for e in edges(&self.outline) {
            names.push(e.name.clone());
            names.push(format!("{}.start", e.name).into());
            names.push(format!("{}.end", e.name).into());
        }
        for r in free {
            if !names.contains(&r.name) {
                names.push(r.name.clone());
            }
        }
        names
    }

    /// An anchor of 4.3, in the world. The frames are right-handed whether or not the floor is mirrored. The top has the
    /// floor's own +y for up; so has the underside, whose x runs the other way because it is seen from below. The face of
    /// an edge runs left to right along it. Points are at the base, with the floor's axes.
    pub fn anchor(&self, name: &str, free: &[EdgeRun]) -> Option<Anchor> {
        let up = self.frame.vector(V3::Y);
        let make = |class, at: V3, (x, y, z): (V3, V3, V3), extent, host| Anchor {
            name: name.into(),
            class,
            owner: self.inst,
            frame: Frame {
                origin: at,
                x,
                y,
                z,
            },
            extent,
            host,
        };
        let slab = || HostForm::Slab {
            thickness: self.thickness,
        };
        let point = |p: V2| {
            let axes = (up.cross(V3::Z), up, V3::Z);
            make(
                AnchorClass::Point,
                p.with_z(self.base()),
                axes,
                V2::ZERO,
                HostForm::None,
            )
        };
        let bounds = self.bounds();
        let world = |x: f64, y: f64| self.frame.point(V2::new(x, y).with_z(0.0)).xy();
        let size = bounds.max - bounds.min;
        let middle = (bounds.min + bounds.max) / 2.0;
        // The corner that is lowest along two axes of the world's plan: the bottom left of a level face.
        let low_corner = |x: V3| {
            let left = if self.frame.vector(V3::X).dot(x) > 0.0 {
                bounds.min.x
            } else {
                bounds.max.x
            };
            world(left, bounds.min.y)
        };
        let level = |z: V3, height: f64| {
            let x = up.cross(z);
            let at = low_corner(x).with_z(height);
            Some(make(AnchorClass::Face, at, (x, up, z), size, slab()))
        };
        let face = |e: &Edge, (from, to): Span| {
            let d = (e.b - e.a).normalized()?;
            let axes = (d.with_z(0.0), V3::Z, (-d.perp()).with_z(0.0));
            let at = (e.a + d * from).with_z(self.base());
            let extent = V2::new(to - from, self.thickness);
            Some(make(AnchorClass::Face, at, axes, extent, HostForm::None))
        };
        match name {
            "top_face" => return level(V3::Z, self.top),
            "bottom_face" => return level(-V3::Z, self.base()),
            "sw" => return Some(point(world(bounds.min.x, bounds.min.y))),
            "se" => return Some(point(world(bounds.max.x, bounds.min.y))),
            "ne" => return Some(point(world(bounds.max.x, bounds.max.y))),
            "nw" => return Some(point(world(bounds.min.x, bounds.max.y))),
            "center" => return Some(point(world(middle.x, middle.y))),
            _ => {}
        }
        let edges = edges(&self.outline);
        if let Some(e) = edges.iter().find(|e| *e.name == *name) {
            return face(e, (0.0, (e.b - e.a).length()));
        }
        if let Some(r) = free.iter().find(|r| *r.name == *name) {
            return face(edges.get(r.edge as usize)?, (r.from, r.to));
        }
        // An edge of the floor's own outline starts where it did before a mirror turned the outline round.
        let (label, end) = name.rsplit_once('.')?;
        let e = edges.iter().find(|e| *e.name == *label)?;
        match (end, self.frame.is_reflection()) {
            ("start", false) | ("end", true) => Some(point(e.a)),
            ("end", false) | ("start", true) => Some(point(e.b)),
            _ => None,
        }
    }
}

/// The upright shaft over a convex plan polygon, given in either sense: what a well takes out of a slab, through its whole
/// thickness and with nothing left over of either face. None for a polygon without area.
pub fn shaft(plan: &[V2]) -> Option<ConvexRegion> {
    let next = || plan.iter().zip(plan.iter().cycle().skip(1));
    let first = *plan.first()?;
    let twice: f64 = next().map(|(a, b)| (*a - first).cross(*b - first)).sum();
    if twice.abs() <= T_IN * T_IN {
        return None;
    }
    let planes = next().filter_map(|(a, b)| {
        let out = -(*b - *a).normalized()?.perp() * twice.signum();
        Some(Plane::through(a.with_z(0.0), out.with_z(0.0)))
    });
    Some(ConvexRegion {
        planes: planes.collect(),
    })
}

// ---- What guards the edges ----

/// A well in the floor, for the rule.
#[derive(Clone, Debug, PartialEq)]
pub struct WellEdges {
    /// in the world, in either sense
    pub outline: Vec<V2>,
    /// where a stair arrives on the floor: no guard stands there
    pub arrival: Option<(V2, V2)>,
}

/// Somewhere to land beside the floor: a floor, a terrace, the ground.
#[derive(Clone, Debug, PartialEq)]
pub struct Ground {
    /// convex, in the world
    pub plan: Vec<V2>,
    pub top: f64,
}

/// A stretch along which a floor's edge needs a guard.
#[derive(Clone, Debug, PartialEq)]
pub struct Guarded {
    /// from here to there, with the floor on the left
    pub from: V2,
    pub to: V2,
    /// how far it is down; infinite where nothing is known to lie below
    pub drop: f64,
    /// how high above the floor whatever stands along it reaches; 0 where nothing does
    pub height: f64,
}

/// For `floor.guard` (7.2): "along every free edge of the floor, and every edge of a well in it other than a stair's
/// arrival edge, where the drop exceeds 30 in: a wall, parapet, railing or glazing within 100 mm of the edge". The measure
/// of the rule is the least `height` of the answer.
///
/// `least_drop` is those 30 in. `standing` are walls, parapets, railings and glazing with their real tops, `below` whatever
/// lies lower than the floor. What stands counts from the floor up as far as nothing is left out between, so glazing on a
/// sill wall reaches to its own head. The 100 mm are square to the edge: a guard stands along as much of it as it is long.
/// A gap in it no wider than 100 mm is not one, for guards end 50 mm from a corner (7.7); a wider one is, whole.
pub fn guards(
    slab: &Slab,
    free: &[EdgeRun],
    wells: &[WellEdges],
    standing: &[Standing],
    below: &[Ground],
    least_drop: f64,
) -> Vec<Guarded> {
    let mut lines: Vec<(V2, V2, f64)> = Vec::new();
    let all = edges(&slab.outline);
    for r in free {
        if let Some((e, d)) = all
            .get(r.edge as usize)
            .and_then(|e| Some((e, (e.b - e.a).normalized()?)))
        {
            lines.push((e.a + d * r.from, d, r.to - r.from));
        }
    }
    for w in wells {
        // The way round that has the floor on the left is clockwise.
        let mut ring = w.outline.clone();
        if crate::kinds::stair::plan::area(&ring) > 0.0 {
            ring.reverse();
        }
        for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let Some(d) = (*b - *a).normalized() else {
                continue;
            };
            let arrives = w.arrival.and_then(|(p, q)| {
                let on = |x: V2| d.cross(x - *a).abs() <= TOL;
                let (s, t) = (d.dot(p - *a), d.dot(q - *a));
                (on(p) && on(q)).then_some((s.min(t), s.max(t)))
            });
            let rest = less((0.0, (*b - *a).length()), arrives.as_slice());
            lines.extend(rest.into_iter().map(|(lo, hi)| (*a + d * lo, d, hi - lo)));
        }
    }

    let mut out: Vec<Guarded> = Vec::new();
    for (a, d, length) in lines {
        // Just outside the edge, where a foot would go down.
        let beside = a - d.perp() * (WALL_REACH / 2.0);
        let lands: Vec<(Span, f64)> = below
            .iter()
            .filter(|g| g.top <= slab.top + TOL)
            .filter_map(|g| Some((alongside(beside, d, &g.plan, T_IN)?, g.top)))
            .collect();
        let stands: Vec<(Span, &Standing)> = standing
            .iter()
            .filter(|s| s.high > slab.top + TOL)
            .filter_map(|s| Some((alongside(a, d, &s.plan, WALL_REACH + TOL)?, s)))
            .collect();
        let ends = lands.iter().map(|l| l.0).chain(stands.iter().map(|s| s.0));
        let mut cuts: Vec<f64> = ends.flat_map(|(lo, hi)| [lo, hi]).collect();
        cuts.retain(|c| *c > TOL && *c < length - TOL);
        cuts.extend([0.0, length]);
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|b, a| *b - *a <= TOL);

        // (from, to, drop, height)
        let mut parts: Vec<(f64, f64, f64, f64)> = Vec::new();
        for (lo, hi) in cuts.iter().copied().zip(cuts.iter().copied().skip(1)) {
            let mid = (lo + hi) / 2.0;
            let here = |(from, to): &Span| *from <= mid && mid <= *to;
            let land = lands.iter().filter(|l| here(&l.0)).map(|l| l.1);
            let land = land.fold(f64::NEG_INFINITY, f64::max);
            let beside = stands.iter().filter(|s| here(&s.0)).map(|s| s.1);
            parts.push((lo, hi, slab.top - land, reach_up(slab.top, beside)));
        }
        close_slits(&mut parts);
        // Equal neighbours are one stretch, but not round a corner.
        let first = out.len();
        for (lo, hi, drop, height) in parts.into_iter().filter(|p| p.2 > least_drop + TOL) {
            let (from, to) = (a + d * lo, a + d * hi);
            match out.get_mut(first..).and_then(|own| own.last_mut()) {
                Some(l) if l.to == from && l.drop == drop && l.height == height => l.to = to,
                _ => out.push(Guarded {
                    from,
                    to,
                    drop,
                    height,
                }),
            }
        }
    }
    out
}

/// A stretch no longer than 100 mm along which less stands than on both sides of it, or than beside it at the end of the
/// edge, has the height of the lower side. The stretch is measured whole, however many parts it is in: what cuts it may be
/// a change in the ground below.
fn close_slits(parts: &mut [(f64, f64, f64, f64)]) {
    let own: Vec<(f64, f64, f64)> = parts.iter().map(|p| (p.0, p.1, p.3)).collect();
    for (i, part) in parts.iter_mut().enumerate() {
        loop {
            let higher = |p: &&(f64, f64, f64)| p.2 > part.3 + TOL;
            let before = own.iter().take(i).rev().find(higher);
            let after = own.iter().skip(i + 1).find(higher);
            let from = before.or(own.first()).map_or(part.0, |p| match before {
                Some(_) => p.1,
                None => p.0,
            });
            let to = after.or(own.last()).map_or(part.1, |p| match after {
                Some(_) => p.0,
                None => p.1,
            });
            let sides = [before, after].into_iter().flatten().map(|p| p.2);
            match sides.reduce(f64::min) {
                Some(height) if to - from <= WALL_REACH + TOL => part.3 = height,
                _ => break,
            }
        }
    }
}

/// The row that attests `floor.guard` for a floor under a rule profile (7.2, 12.1): "a wall, parapet, railing or glazing
/// within 100 mm of the edge whose top is at least the guard height above the floor". None under a profile that has no such
/// rule. `measured` is the least height along the edges that need a guard, None where no edge does.
pub fn guard_row(floor: InstId, profile: &str, edges: &[Guarded]) -> Option<AttestRow> {
    let rules = rule_registry();
    let rule = rules
        .iter()
        .find(|r| &*r.profile == profile && r.measure == Measure::FloorGuard)?;
    let asked = rule.limit.metres();
    let lowest = edges
        .iter()
        .fold(None, |least: Option<&Guarded>, g| match least {
            Some(l) if l.height <= g.height => least,
            _ => Some(g),
        });
    let low = |g: &&Guarded| g.height < asked - TOL;
    let holds = !edges.iter().any(|g| low(&g));
    let length: f64 = edges
        .iter()
        .filter(low)
        .map(|g| (g.to - g.from).length())
        .sum();
    let metres = |v: f64| message_metres(v, 3);
    let message = match lowest {
        None => "no edge of the floor needs a guard".to_string(),
        Some(g) if holds => format!("the lowest guard is {} high", metres(g.height)),
        Some(g) => {
            let there = match g.height > TOL {
                true => format!("what stands there is {} high", metres(g.height)),
                false => "nothing stands there".to_string(),
            };
            let at = |p: V2| format!("({}, {})", metres(p.x), metres(p.y));
            format!(
                "{} of the floor's edge has no guard {} high; from {} to {} {there}",
                metres(length),
                metres(asked),
                at(g.from),
                at(g.to),
            )
        }
    };
    Some(AttestRow {
        rule: rule.id.clone(),
        subject: floor,
        measured: lowest.map(|g| g.height),
        holds,
        message,
    })
}

/// How high above a floor some things reach that stand on it or on one another.
fn reach_up<'a>(floor: f64, things: impl Iterator<Item = &'a Standing>) -> f64 {
    let mut things: Vec<&Standing> = things.collect();
    things.sort_by(|a, b| a.low.total_cmp(&b.low));
    let mut top = floor;
    for t in things {
        if t.low <= top + WALL_REACH + TOL {
            top = top.max(t.high);
        }
    }
    top - floor
}
