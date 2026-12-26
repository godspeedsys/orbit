//! What the wall tests share: walls written in a few words, a turn of the whole plan, and measures of what the joints build
//! that do not use the solver.
#![allow(dead_code)]

pub mod frames;
pub mod openings;
pub mod solids;

use orbit_core::kernel::{separate, Cell, Region2, Separation};
use orbit_core::kinds::wall::joints::{band_solid, EndFace, JoinClass, Jointed, Junctions};
use orbit_core::kinds::wall::members::{
    seg_tops, EdgeChange, FaceId, Justify, MemberSpec, PathMember,
};
use orbit_core::kinds::{JointBand, MemberJoints, PlanRole};
use orbit_core::value::Path2;
use orbit_core::{to_lattice, Frame, InstId, Plane, Sym, V2, V3};

pub fn v(x: f64, y: f64) -> V2 {
    V2::new(x, y)
}

#[track_caller]
pub fn close(got: f64, want: f64) {
    within(got, want, 1e-9);
}

#[track_caller]
pub fn within(got: f64, want: f64, tol: f64) {
    assert!((got - want).abs() <= tol, "got {got}, want {want}");
}

#[track_caller]
pub fn same_point(got: V2, want: V2) {
    assert!((got - want).length() <= 1e-9, "got {got:?}, want {want:?}");
}

pub fn path(points: &[(f64, f64)], closed: bool, labels: &[&str]) -> Path2 {
    let label = |i: usize| {
        labels
            .get(i)
            .filter(|l| !l.is_empty())
            .map(|l| Sym::from(*l))
    };
    Path2 {
        pts: points.iter().map(|p| v(p.0, p.1)).collect(),
        closed,
        fixed: vec![false; points.len()],
        labels: (0..points.len()).map(label).collect(),
        ..Path2::default()
    }
}

/// `rect(w, d)`: its edges are south, east, north, west.
pub fn rect(w: f64, d: f64) -> Path2 {
    let points = [(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)];
    path(&points, true, &["south", "east", "north", "west"])
}

pub fn inst(i: usize) -> InstId {
    InstId(i as u128 + 1)
}

pub fn turned(p: V2, degrees: f64) -> V2 {
    let (s, c) = degrees.to_radians().sin_cos();
    v(p.x * c - p.y * s, p.x * s + p.y * c)
}

/// A wall as a test writes it.
#[derive(Clone, Debug)]
pub struct Wall {
    pub path: Path2,
    pub thickness: f64,
    pub justify: Justify,
    pub base: f64,
    pub top: f64,
    pub edges: Vec<(Sym, EdgeChange)>,
    pub class: JoinClass,
    pub built: Option<f64>,
    /// the owner of the face an end was given on, a point on it, and its normal
    pub ends: [Option<(usize, V2, V2)>; 2],
    /// a mass has these pieces and no path
    pub mass: Vec<Vec<V2>>,
}

/// An open path, centred, from 0 to 2.7 m.
pub fn wall(points: &[(f64, f64)], thickness: f64) -> Wall {
    along(path(points, false, &[]), thickness)
}

pub fn along(path: Path2, thickness: f64) -> Wall {
    Wall {
        justify: Justify::default_for(path.closed, false),
        path,
        thickness,
        base: 0.0,
        top: 2.7,
        edges: Vec::new(),
        class: JoinClass::Wall,
        built: None,
        ends: [None, None],
        mass: Vec::new(),
    }
}

pub fn mass(points: &[(f64, f64)]) -> Wall {
    Wall {
        mass: vec![points.iter().map(|p| v(p.0, p.1)).collect()],
        class: JoinClass::Mass,
        ..wall(&[(0.0, 0.0), (1.0, 0.0)], 0.2)
    }
}

impl Wall {
    pub fn from_to(self, base: f64, top: f64) -> Wall {
        Wall { base, top, ..self }
    }

    pub fn just(self, justify: Justify) -> Wall {
        Wall { justify, ..self }
    }

    pub fn class(self, class: JoinClass) -> Wall {
        Wall { class, ..self }
    }

    pub fn edge(mut self, name: &str, thickness: Option<f64>, top: Option<f64>) -> Wall {
        self.edges
            .push((name.into(), EdgeChange { thickness, top }));
        self
    }

    /// An end given on a face of the wall with the index `owner`.
    pub fn on_face(mut self, end: usize, owner: usize, at: (f64, f64), out: (f64, f64)) -> Wall {
        let out = v(out.0, out.1);
        self.ends[end] = Some((owner, v(at.0, at.1), out / out.length()));
        self
    }

    pub fn member(&self, i: usize) -> PathMember {
        let mut out = PathMember::new(&MemberSpec {
            inst: inst(i),
            role: PlanRole::Encloses,
            level: None,
            path: &self.path,
            frame: Frame::WORLD,
            thickness: self.thickness,
            justify: self.justify,
            edges: &self.edges,
            base: self.base,
            top: Some(self.top),
        })
        .expect("a sound wall");
        if !self.mass.is_empty() {
            out.member.segs.clear();
            out.member.mass = self.mass.clone();
        }
        out
    }

    pub fn jointed<'a>(&self, m: &'a PathMember) -> Jointed<'a> {
        Jointed {
            member: &m.member,
            class: self.class,
            tops: seg_tops(&m.member, |_| self.top),
            built: self.built,
            ends: self.ends.map(|e| {
                e.map(|(owner, at, n)| EndFace {
                    owner: inst(owner),
                    plane: Plane::through(at.with_z(0.0), n.with_z(0.0)),
                })
            }),
        }
    }

    pub fn turned(&self, degrees: f64) -> Wall {
        let turn = |p: &V2| turned(*p, degrees);
        let mut out = self.clone();
        out.path.pts = self.path.pts.iter().map(turn).collect();
        out.mass = self
            .mass
            .iter()
            .map(|m| m.iter().map(turn).collect())
            .collect();
        out.ends = self
            .ends
            .map(|e| e.map(|(o, at, n)| (o, turn(&at), turn(&n))));
        out
    }
}

/// Walls with their joints, solved with the whole plan turned about the origin. What is asked of it, and what it answers,
/// is in the plan as written.
pub struct Plan {
    pub degrees: f64,
    pub walls: Vec<PathMember>,
    pub joints: Vec<MemberJoints>,
    /// the cells of each wall
    pub cells: Vec<Vec<Cell>>,
    pub crossings: Vec<Vec<orbit_core::kinds::wall::joints::Crossing>>,
    pub near: Vec<Vec<orbit_core::kinds::wall::joints::NearWall>>,
}

pub fn plan(walls: &[Wall]) -> Plan {
    plan_at(walls, 0.0)
}

pub fn plan_at(walls: &[Wall], degrees: f64) -> Plan {
    let walls: Vec<Wall> = walls.iter().map(|w| w.turned(degrees)).collect();
    let members: Vec<PathMember> = walls.iter().enumerate().map(|(i, w)| w.member(i)).collect();
    let jointed: Vec<Jointed> = walls
        .iter()
        .zip(&members)
        .map(|(w, m)| w.jointed(m))
        .collect();
    let all = Junctions::new(&jointed);
    let joints: Vec<MemberJoints> = (0..walls.len()).map(|i| all.joints(i)).collect();
    let cells = members
        .iter()
        .zip(&joints)
        .map(|(m, j)| {
            let segs = m.member.segs.iter().zip(&j.segs);
            segs.flat_map(|(s, bands)| bands.iter().flat_map(|b| band_solid(s, b).cells))
                .collect()
        })
        .collect();
    let crossings = (0..walls.len()).map(|i| all.crossings(i)).collect();
    let near = (0..walls.len()).map(|i| all.near(i)).collect();
    Plan {
        degrees,
        walls: members,
        joints,
        cells,
        crossings,
        near,
    }
}

/// A plane as `x·n = d` in the plan as written, with what is met there.
pub type Met = Option<((f64, f64), f64, usize)>;

impl Plan {
    pub fn bands(&self, wall: usize, seg: usize) -> &[JointBand] {
        &self.joints[wall].segs[seg]
    }

    #[track_caller]
    pub fn band(&self, wall: usize, seg: usize) -> &JointBand {
        let [band] = self.bands(wall, seg) else {
            panic!("not one band: {:#?}", self.bands(wall, seg));
        };
        band
    }

    #[track_caller]
    pub fn check_plane(&self, got: &Plane, n: (f64, f64), d: f64) {
        let n = v(n.0, n.1);
        let (n, d) = (n / n.length(), d / n.length());
        let want = turned(n, self.degrees);
        assert!(
            (got.n - want.with_z(0.0)).length() < 1e-9 && (got.d - d).abs() < 1e-9,
            "got {got:?}, want {want:?} at {d}"
        );
    }

    /// Checks one end of a band: `n·x = d`, whatever the length of `n`, met by the wall with the index given.
    #[track_caller]
    pub fn check(&self, got: &Option<(Plane, InstId)>, want: Met) {
        match (got, want) {
            (None, None) => {}
            (Some((plane, met)), Some((n, d, by))) => {
                self.check_plane(plane, n, d);
                assert_eq!(*met, inst(by));
            }
            _ => panic!("got {got:?}, want {want:?}"),
        }
    }

    /// Checks that a segment has one band, without gaps, between these ends.
    #[track_caller]
    pub fn ends(&self, wall: usize, seg: usize, start: Met, end: Met) {
        let band = self.band(wall, seg);
        self.check(&band.start, start);
        self.check(&band.end, end);
        assert!(band.gaps.is_empty(), "{:?}", band.gaps);
    }

    pub fn volume(&self, wall: usize) -> f64 {
        self.cells[wall].iter().map(Cell::volume).sum()
    }

    pub fn total(&self) -> f64 {
        (0..self.cells.len()).map(|w| self.volume(w)).sum()
    }

    /// No two cells, of one wall or of two, share volume.
    #[track_caller]
    pub fn check_disjoint(&self) {
        let cells: Vec<(usize, &Cell)> = self
            .cells
            .iter()
            .enumerate()
            .flat_map(|(w, c)| c.iter().map(move |c| (w, c)))
            .collect();
        for (i, (w, a)) in cells.iter().enumerate() {
            for (x, b) in &cells[i + 1..] {
                assert!(
                    matches!(separate(a, b), Separation::Apart(_)),
                    "walls {w} and {x} share volume: {:?}",
                    separate(a, b)
                );
            }
        }
    }

    /// The plan of what stands at a height, wall by wall.
    pub fn at(&self, z: f64) -> Region2 {
        self.section(z, 0..self.cells.len())
    }

    pub fn section(&self, z: f64, walls: impl IntoIterator<Item = usize>) -> Region2 {
        let cells = walls
            .into_iter()
            .flat_map(|w| self.cells[w].clone())
            .collect();
        orbit_core::kernel::Solid { cells }.section(&Plane::through(V3::Z * z, V3::Z))
    }

    /// The nominal strips as laid out before any joint.
    pub fn strips(&self) -> Vec<Vec<V2>> {
        let segs = self.walls.iter().flat_map(|w| &w.member.segs);
        segs.map(|s| s.strip.clone()).collect()
    }

    pub fn covers(&self, z: f64, x: f64, y: f64) -> bool {
        self.at(z).contains(turned(v(x, y), self.degrees))
    }
}

/// A convex polygon as a region.
pub fn region(ring: &[V2]) -> Region2 {
    let ring = ring
        .iter()
        .map(|p| [to_lattice(p.x), to_lattice(p.y)])
        .collect();
    Region2 { pieces: vec![ring] }
}

/// The area of a polygon by the shoelace formula.
pub fn shoelace(ring: &[V2]) -> f64 {
    let next = ring.iter().cycle().skip(1);
    ring.iter().zip(next).map(|(a, b)| a.cross(*b)).sum::<f64>() / 2.0
}

/// Runs a test on the plan as written and on the plan turned 30 degrees.
pub fn both_ways(walls: &[Wall], test: impl Fn(&Plan)) {
    for degrees in [0.0, 30.0] {
        let plan = plan_at(walls, degrees);
        plan.check_disjoint();
        test(&plan);
    }
}

// ---- Areas of convex polygons, worked out here and not by the kernel ----

fn next(ring: &[V2]) -> impl Iterator<Item = (V2, V2)> + '_ {
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
}

/// The convex hull of some points, counter-clockwise. A ring of lattice points is convex only to within a step or two, and
/// the line of an edge a few steps long then passes through the polygon further on; the edges of the hull never do.
pub fn hull(points: &[V2]) -> Vec<V2> {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let half = |points: &mut dyn Iterator<Item = &V2>| {
        let mut out: Vec<V2> = Vec::new();
        for v in points {
            while let [.., a, b] = out.as_slice() {
                if (*b - *a).cross(*v - *b) > 0.0 {
                    break;
                }
                out.pop();
            }
            out.push(*v);
        }
        out.pop();
        out
    };
    let mut out = half(&mut p.iter());
    out.extend(half(&mut p.iter().rev()));
    out
}

/// The part of a convex polygon to the left of the line from `a` to `b`.
fn left_of(ring: &[V2], a: V2, b: V2) -> Vec<V2> {
    let side = |v: V2| (b - a).cross(v - a);
    let mut out = Vec::new();
    for (p, q) in next(ring) {
        let (s, t) = (side(p), side(q));
        if s >= 0.0 {
            out.push(p);
        }
        if s * t < 0.0 {
            out.push(p + (q - p) * (s / (s - t)));
        }
    }
    out
}

/// What two convex polygons have in common.
pub fn common(a: &[V2], b: &[V2]) -> Vec<V2> {
    next(&hull(b)).fold(a.to_vec(), |rest, (p, q)| left_of(&rest, p, q))
}

/// What some convex polygons leave of others, as convex polygons.
pub fn less(rings: &[Vec<V2>], covers: &[Vec<V2>]) -> Vec<Vec<V2>> {
    let mut out = rings.to_vec();
    for cover in covers {
        let mut rest = Vec::new();
        for ring in out {
            if shoelace(&common(&ring, cover)) <= 0.0 {
                rest.push(ring);
                continue;
            }
            let mut inside = ring;
            for (a, b) in next(&hull(cover)) {
                rest.push(left_of(&inside, b, a));
                inside = left_of(&inside, a, b);
            }
        }
        rest.retain(|r| shoelace(r) > 0.0);
        out = rest;
    }
    out
}

pub fn area(rings: &[Vec<V2>]) -> f64 {
    rings.iter().map(|r| shoelace(r)).sum()
}

/// The pieces of a region, in metres.
pub fn rings(r: &Region2) -> Vec<Vec<V2>> {
    let at = |p: &[i64; 2]| v(p[0] as f64 * orbit_core::RES, p[1] as f64 * orbit_core::RES);
    r.pieces
        .iter()
        .map(|p| p.iter().map(at).collect())
        .collect()
}
