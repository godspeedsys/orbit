//! Runs of glazing for the tests: a plan of walls and runs with their joints, and the guests laid in a run in the order the
//! engine will do it (4.4): voids first, then the run that knows them, then the cut.

use orbit_core::eval::Anchor;
use orbit_core::kernel::{check, Cell};
use orbit_core::kinds::glazing::{Glazing, GlazingSolid, GlazingSpec, Hole};
use orbit_core::kinds::opening::{Host, Refusal, Void};
use orbit_core::kinds::wall::joints::JoinClass;
use orbit_core::kinds::wall::members::WallSide;
use orbit_core::kinds::PlanMember;
use orbit_core::V3;

use super::openings::local;
use super::solids::*;
use super::*;

/// A run as a test writes it. Its wall is as thick as the mullions are deep.
#[derive(Clone, Debug)]
pub struct Run {
    pub wall: Wall,
    pub sill: f64,
    pub bays: f64,
    pub rails: Vec<f64>,
    pub mullion: f64,
    pub posts: bool,
}

/// The metric defaults of 8.2 on a path 2.7 m high, seen from the right of its travel.
pub fn glass(points: &[(f64, f64)]) -> Run {
    glass_along(path(points, false, &[]))
}

pub fn glass_along(path: Path2) -> Run {
    Run {
        wall: along(path, 0.1)
            .just(Justify::Center)
            .class(JoinClass::Glazing),
        sill: 0.0,
        bays: 1.2,
        rails: Vec::new(),
        mullion: 0.05,
        posts: true,
    }
}

impl Run {
    pub fn bays(self, bays: f64) -> Run {
        Run { bays, ..self }
    }
    pub fn rails(self, rails: &[f64]) -> Run {
        Run {
            rails: rails.to_vec(),
            ..self
        }
    }
    pub fn no_posts(self) -> Run {
        Run {
            posts: false,
            ..self
        }
    }
    pub fn sill(self, sill: f64) -> Run {
        Run { sill, ..self }
    }
    pub fn from_to(self, base: f64, top: f64) -> Run {
        Run {
            wall: self.wall.from_to(base, top),
            ..self
        }
    }

    pub fn lay(&self, member: &PathMember) -> Result<Glazing, Refusal> {
        Glazing::new(&GlazingSpec {
            run: member,
            sill: self.sill,
            bays: self.bays,
            rails: &self.rails,
            mullion: self.mullion,
            corner_posts: self.posts,
        })
    }
}

/// Runs, and after them walls: run `i` has the index `i`, wall `j` the index `runs + j`.
pub struct Glazed {
    pub plan: Plan,
    pub walls: Built,
    pub runs: Vec<Run>,
    pub glazing: Vec<Glazing>,
    pub solids: Vec<GlazingSolid>,
}

pub fn glazed(runs: &[Run], walls: &[Wall], degrees: f64) -> Glazed {
    let stands = |r: &Run| {
        let (base, top) = (r.wall.base + r.sill, r.wall.top);
        r.wall.clone().from_to(base, top)
    };
    let mut all: Vec<Wall> = runs.iter().map(stands).collect();
    all.extend(walls.iter().cloned());
    let plan = plan_at(&all, degrees);
    let glazing: Vec<Glazing> = runs
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let g = r.lay(&r.wall.turned(degrees).member(i)).expect("a run");
            assert_eq!(g.standing(), plan.walls[i].member);
            g
        })
        .collect();
    let mut out = Glazed {
        walls: build(walls, &[], degrees),
        plan,
        runs: runs.to_vec(),
        glazing,
        solids: Vec::new(),
    };
    out.solids = (0..runs.len())
        .map(|i| out.solid(i, &[]).unwrap())
        .collect();
    let mut cells: Vec<Cell> = Vec::new();
    for s in &out.solids {
        check_cells(&s.cells);
        cells.extend(s.cells.iter().cloned());
    }
    // The solids of the walls: those of the joint solver, which knows the runs beside them.
    for w in runs.len()..all.len() {
        cells.extend(out.plan.cells[w].iter().cloned());
    }
    check::k2(&cells).expect("runs and walls are disjoint");
    out
}

pub fn glazed_both_ways(runs: &[Run], walls: &[Wall], test: impl Fn(&Glazed)) {
    for degrees in [0.0, 30.0] {
        let g = glazed(runs, walls, degrees);
        assert!(g.solids.iter().all(|s| s.dropped.is_empty()));
        test(&g);
    }
}

/// A run with its guests.
pub struct Hosted {
    pub face: Anchor,
    pub voids: Vec<Void>,
    pub shell: Vec<Cell>,
    pub body: Vec<Cell>,
    pub removed: Vec<Vec<Cell>>,
}

/// How a guest is laid.
pub type Lay<'a> = &'a dyn Fn(&Host) -> Result<Void, Refusal>;

impl Glazed {
    pub fn solid(&self, run: usize, holes: &[Hole]) -> Result<GlazingSolid, Refusal> {
        let others: Vec<&PlanMember> = (0..self.runs.len())
            .filter(|i| *i != run)
            .map(|i| &self.plan.walls[i].member)
            .collect();
        let top = self.runs[run].wall.top;
        self.glazing[run].solid(&[top], &self.plan.joints[run], &others, holes)
    }

    /// A face of a run, whether its path runs from right to left there, and which it is.
    pub fn face(&self, run: usize, name: &str) -> (Anchor, bool, FaceId) {
        let id = self.plan.walls[run].find_face(name).expect("a face");
        let top = self.runs[run].wall.top;
        let face = self.glazing[run].face_anchor(id, top).unwrap();
        (face, id.side == WallSide::Left, id)
    }

    /// Lays guests in a face of a run and cuts them out. `floor`: the elevation a door stands on.
    pub fn host(
        &self,
        run: usize,
        name: &str,
        floor: f64,
        guests: &[Lay],
    ) -> Result<Hosted, Refusal> {
        let (face, reversed, id) = self.face(run, name);
        let ask = |built: &[Cell], voids: &[Void], ask: &dyn Fn(&Host) -> Result<Void, Refusal>| {
            ask(&Host {
                face: &face,
                reversed,
                mirrored: false,
                floor,
                built,
                voids,
                joined: &[],
            })
        };
        let voids: Result<Vec<Void>, Refusal> =
            guests.iter().map(|lay| ask(&[], &[], lay)).collect();
        let voids = voids?;
        let holes: Vec<Hole> = voids
            .iter()
            .map(|v| self.glazing[run].hole(id, v).unwrap())
            .collect();
        let solid = self.solid(run, &holes)?;
        assert!(solid.dropped.is_empty());
        check_cells(&solid.cells);
        for (i, void) in voids.iter().enumerate() {
            ask(&solid.cells, &voids[..i], &|h| {
                h.admit(void, "guest").map(|()| void.clone())
            })?;
        }
        let done = cut(&solid.cells, &voids);
        for (void, removed) in voids.iter().zip(&done.removed) {
            framed(&face, void, &solid.cells, &done.body, removed);
        }
        Ok(Hosted {
            face,
            voids,
            shell: solid.cells,
            body: done.body,
            removed: done.removed,
        })
    }

    /// The bounds of the cells of a role in the frame of a segment: from its start along it, from its right face to its
    /// left one, and up.
    pub fn boxes(&self, run: usize, seg: usize, role: &str) -> Vec<[[f64; 2]; 3]> {
        self.boxes_of(run, seg, &self.solids[run].cells, role)
    }

    pub fn boxes_of(
        &self,
        run: usize,
        seg: usize,
        cells: &[Cell],
        role: &str,
    ) -> Vec<[[f64; 2]; 3]> {
        let s = &self.plan.walls[run].member.segs[seg];
        let u = (s.b - s.a) / (s.b - s.a).length();
        let of = |c: &&Cell| *c.tag.role == *role && usize::from(c.tag.part) == seg;
        let mut out: Vec<[[f64; 2]; 3]> = cells
            .iter()
            .filter(of)
            .map(|c| {
                let bounds = |f: &dyn Fn(V3) -> f64| {
                    let at = c.verts.iter().map(|p| f(p.to_v3()));
                    [
                        at.clone().fold(f64::INFINITY, f64::min),
                        at.fold(f64::NEG_INFINITY, f64::max),
                    ]
                };
                [
                    bounds(&|p| (p.xy() - s.a).dot(u)),
                    bounds(&|p| (p.xy() - s.a).dot(u.perp()) + s.right),
                    bounds(&|p| p.z),
                ]
            })
            .collect();
        out.sort_by(|a, b| {
            let key = |b: &[[f64; 2]; 3]| ((b[0][0] * 1e4).round(), (b[2][0] * 1e4).round());
            key(a).partial_cmp(&key(b)).unwrap()
        });
        out
    }

    /// All that two or more runs are made of.
    pub fn all(&self) -> Vec<Cell> {
        self.solids.iter().flat_map(|s| s.cells.clone()).collect()
    }
}

/// H1 for the framed form, as 12.3 has it and by points: the void is as deep as the members and runs from mullion to
/// mullion; nothing stands in it, and nothing outside it was taken; on both sides a mullion stands the whole height, and
/// over it a rail runs across.
#[track_caller]
pub fn framed(face: &Anchor, void: &Void, shell: &[Cell], body: &[Cell], removed: &[Cell]) {
    let orbit_core::eval::HostForm::Framed {
        bays,
        depth,
        mullion,
    } = &face.host
    else {
        panic!("not framed")
    };
    close(void.depth, *depth);
    let half = mullion / 2.0;
    let on_line = |x: f64| bays.iter().any(|b| (b - x).abs() < 1e-6);
    assert!(on_line(void.u[0] - half) && on_line(void.u[1] + half));
    let foot = shell
        .iter()
        .map(|c| local(void, c)[1][0])
        .fold(f64::INFINITY, f64::min);
    for c in removed {
        let [u, v, _] = local(void, c);
        assert!(u[0] >= void.u[0] - 1e-5 && u[1] <= void.u[1] + 1e-5);
        assert!(v[0] >= void.v[0] - 1e-5 && v[1] <= void.v[1] + 1e-5);
    }
    let role_at = |u: f64, v: f64, z: f64| {
        let p = void.frame.point(V3::new(u, v, z));
        let hit = body.iter().find(|c| openings::inside(c, p));
        hit.map(|c| c.tag.role.to_string())
    };
    let up = [void.v[0].max(foot), void.v[1]];
    let e = 1.0e-3;
    for i in 0..=20 {
        let t = f64::from(i) / 20.0;
        let along = |[a, b]: [f64; 2], off: f64| a + off + t * (b - a - 2.0 * off);
        for z in [-e, -depth / 2.0, -depth + e] {
            for u in [void.u[0] - e, void.u[0] - mullion + e] {
                assert_eq!(role_at(u, along(up, e), z).as_deref(), Some("mullion"));
            }
            for u in [void.u[1] + e, void.u[1] + mullion - e] {
                assert_eq!(role_at(u, along(up, e), z).as_deref(), Some("mullion"));
            }
            for v in [void.v[1] + e, void.v[1] + 0.009] {
                assert_eq!(role_at(along(void.u, e), v, z).as_deref(), Some("rail"));
            }
            for j in 0..=20 {
                let v = up[0] + e + f64::from(j) / 20.0 * (up[1] - up[0] - 2.0 * e);
                assert_eq!(role_at(along(void.u, e), v, z), None);
            }
        }
    }
}
