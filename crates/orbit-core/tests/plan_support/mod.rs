//! What the plan and floor tests share: members made the way a wall makes them, plans turned as a whole, and the checks on
//! outlines. Expected values are computed here from the numbers of a case and never taken from the solver.
#![allow(dead_code)]

use std::sync::Arc;

use orbit_core::ids::{InstId, Sym};
use orbit_core::kernel::Region2;
use orbit_core::kinds::plan::{
    level_plan, FloorOnLevel, FloorOutline, LevelInput, LevelSolved, MemberOpening,
};
use orbit_core::kinds::{MemberSeg, PlanMember, PlanRole};
use orbit_core::num::{T_IN, V2};
use orbit_core::value::Path2;

pub const GROUND: InstId = InstId(1000);
pub const LOFT: InstId = InstId(1001);

pub fn v(x: f64, y: f64) -> V2 {
    V2::new(x, y)
}

/// A turn about the origin and a move after it: every case is run in several.
#[derive(Clone, Copy, Debug)]
pub struct Turn {
    pub name: &'static str,
    pub by: f64,
    pub to: V2,
}

pub const TURNS: [Turn; 4] = [
    Turn {
        name: "as drawn",
        by: 0.0,
        to: V2::new(0.0, 0.0),
    },
    Turn {
        name: "off the lattice",
        by: 0.0,
        to: V2::new(0.1234567, -7.7654321),
    },
    Turn {
        name: "30 degrees",
        by: std::f64::consts::FRAC_PI_6,
        to: V2::new(3.7, -2.1),
    },
    Turn {
        name: "oblique and far",
        by: 1.234,
        to: V2::new(-812.3, 433.7),
    },
];

impl Turn {
    pub fn of(&self, p: V2) -> V2 {
        let (s, c) = self.by.sin_cos();
        V2::new(p.x * c - p.y * s, p.x * s + p.y * c) + self.to
    }

    pub fn back(&self, p: V2) -> V2 {
        let (s, c) = self.by.sin_cos();
        let q = p - self.to;
        V2::new(q.x * c + q.y * s, q.y * c - q.x * s)
    }
}

/// Which side of its path the body of a wall is on (4.6).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Body {
    /// the outside, the right of travel, is the path
    Left,
    Center,
    Right,
}

/// A wall as a test writes it.
#[derive(Clone, Debug)]
pub struct WallSpec {
    pub inst: u128,
    pub pts: Vec<V2>,
    pub labels: Vec<Option<&'static str>>,
    pub closed: bool,
    pub thickness: f64,
    pub body: Body,
    pub base: f64,
    pub top: Option<f64>,
    pub level: InstId,
    pub role: PlanRole,
}

pub fn wall(inst: u128, pts: &[(f64, f64)]) -> WallSpec {
    WallSpec {
        inst,
        pts: pts.iter().map(|(x, y)| v(*x, *y)).collect(),
        labels: vec![None; pts.len()],
        closed: false,
        thickness: 0.2,
        body: Body::Center,
        base: 0.0,
        top: None,
        level: GROUND,
        role: PlanRole::Encloses,
    }
}

/// A closed wall along `rect(w, d, at: (x, y))`, its outside on the path, labelled as `rect` labels it.
pub fn shell(inst: u128, x: f64, y: f64, w: f64, d: f64) -> WallSpec {
    WallSpec {
        labels: ["south", "east", "north", "west"].map(Some).to_vec(),
        closed: true,
        body: Body::Left,
        ..wall(inst, &[(x, y), (x + w, y), (x + w, y + d), (x, y + d)])
    }
}

/// A closed wall along any counter-clockwise outline.
pub fn ring(inst: u128, pts: &[(f64, f64)]) -> WallSpec {
    WallSpec {
        closed: true,
        body: Body::Left,
        ..wall(inst, pts)
    }
}

impl WallSpec {
    pub fn top(self, top: f64) -> WallSpec {
        WallSpec {
            top: Some(top),
            ..self
        }
    }

    pub fn base(self, base: f64) -> WallSpec {
        WallSpec { base, ..self }
    }

    pub fn thick(self, thickness: f64) -> WallSpec {
        WallSpec { thickness, ..self }
    }

    pub fn body(self, body: Body) -> WallSpec {
        WallSpec { body, ..self }
    }

    pub fn on(self, level: InstId, at: f64) -> WallSpec {
        WallSpec {
            level,
            base: at,
            ..self
        }
    }

    pub fn labels(self, labels: &[&'static str]) -> WallSpec {
        WallSpec {
            labels: labels.iter().map(|l| Some(*l)).collect(),
            ..self
        }
    }

    pub fn bounds(self) -> WallSpec {
        WallSpec {
            role: PlanRole::Bounds,
            ..self
        }
    }

    /// The member of 4.6: strips square at free ends and mitred at the path's own corners.
    pub fn member(&self, turn: &Turn) -> PlanMember {
        let (left, right) = match self.body {
            Body::Left => (self.thickness, 0.0),
            Body::Center => (self.thickness / 2.0, self.thickness / 2.0),
            Body::Right => (0.0, self.thickness),
        };
        let n = self.pts.len();
        let count = if self.closed { n } else { n - 1 };
        let at = |i: usize| turn.of(self.pts[i % n]);
        let dir = |i: usize| (at(i + 1) - at(i)).normalized().unwrap();
        // The corner of the two offset lines at vertex i, or the square end of a free one.
        let corner = |i: usize, off: f64| {
            let free = !self.closed && (i == 0 || i == n - 1);
            if free {
                let d = if i == 0 { dir(0) } else { dir(n - 2) };
                return at(i) + d.perp() * off;
            }
            let (u, w) = (dir((i + n - 1) % n), dir(i % n));
            at(i) + (u.perp() + w.perp()) * (off / (1.0 + u.dot(w)))
        };
        let segs = (0..count).map(|i| MemberSeg {
            label: self.labels[i].map(Sym::from),
            a: at(i),
            b: at(i + 1),
            left,
            right,
            top: None,
            strip: vec![
                corner(i, -right),
                corner(i + 1, -right),
                corner(i + 1, left),
                corner(i, left),
            ],
        });
        PlanMember {
            inst: InstId(self.inst),
            role: self.role,
            level: Some(self.level),
            base: self.base,
            top: self.top,
            segs: segs.collect(),
            mass: Vec::new(),
        }
    }
}

/// A mass that encloses, by one convex piece.
pub fn mass(inst: u128, pts: &[(f64, f64)], base: f64, top: f64, turn: &Turn) -> PlanMember {
    PlanMember {
        inst: InstId(inst),
        role: PlanRole::Encloses,
        level: Some(GROUND),
        base,
        top: Some(top),
        segs: Vec::new(),
        mass: vec![pts.iter().map(|(x, y)| turn.of(v(*x, *y))).collect()],
    }
}

pub fn members(walls: &[WallSpec], turn: &Turn) -> Vec<PlanMember> {
    walls.iter().map(|w| w.member(turn)).collect()
}

pub fn path(pts: &[(f64, f64)], turn: &Turn) -> Path2 {
    Path2 {
        pts: pts.iter().map(|(x, y)| turn.of(v(*x, *y))).collect(),
        closed: true,
        fixed: vec![true; pts.len()],
        labels: vec![None; pts.len()],
        ..Path2::default()
    }
}

/// `rect(w, d)` with its low corner at (x, y), labelled.
pub fn rect(x: f64, y: f64, w: f64, d: f64, turn: &Turn) -> Path2 {
    Path2 {
        labels: ["south", "east", "north", "west"]
            .map(|l| Some(Sym::from(l)))
            .to_vec(),
        ..path(&[(x, y), (x + w, y), (x + w, y + d), (x, y + d)], turn)
    }
}

pub fn auto(inst: u128, top: f64) -> FloorOnLevel {
    FloorOnLevel {
        inst: InstId(inst),
        top,
        thickness: 0.25,
        outline: FloorOutline::Auto { at: None },
    }
}

pub fn auto_at(inst: u128, top: f64, at: (f64, f64), turn: &Turn) -> FloorOnLevel {
    FloorOnLevel {
        outline: FloorOutline::Auto {
            at: Some(turn.of(v(at.0, at.1))),
        },
        ..auto(inst, top)
    }
}

pub fn written(inst: u128, top: f64, path: Path2) -> FloorOnLevel {
    FloorOnLevel {
        outline: FloorOutline::Written(Arc::new(path)),
        ..auto(inst, top)
    }
}

/// The plan of the lowest level, at 0, under a loft at 2.7 m.
pub fn on_ground(
    members: &[PlanMember],
    openings: &[MemberOpening],
    floors: &[FloorOnLevel],
) -> LevelSolved {
    level_plan(&LevelInput {
        level: GROUND,
        elevation: 0.0,
        storeys: &[0.0, 2.7],
        members,
        openings,
        floors,
    })
}

/// The plan of the loft, at 2.7 m.
pub fn on_loft(
    members: &[PlanMember],
    openings: &[MemberOpening],
    floors: &[FloorOnLevel],
) -> LevelSolved {
    level_plan(&LevelInput {
        level: LOFT,
        elevation: 2.7,
        storeys: &[0.0, 2.7],
        members,
        openings,
        floors,
    })
}

/// The parts of a floor, in order.
pub fn parts(solved: &LevelSolved, floor: u128) -> Vec<Arc<Path2>> {
    let own = solved
        .plan
        .floors
        .iter()
        .filter(|(i, _)| *i == InstId(floor));
    own.map(|(_, p)| p.clone()).collect()
}

pub fn area_of(path: &Path2) -> f64 {
    Region2::from_path(path)
        .expect("an outline is a region")
        .area()
}

/// Whether two rings are the same corners in the same order, wherever they start.
pub fn same_ring(found: &[V2], want: &[V2]) -> bool {
    found.len() == want.len()
        && (0..want.len()).any(|k| {
            let from = found.iter().cycle().skip(k);
            from.zip(want).all(|(p, q)| (*p - *q).length() <= T_IN)
        })
}

/// That an outline has exactly these corners, counter-clockwise, and these holes, clockwise.
#[track_caller]
pub fn is_outline(turn: &Turn, found: &Path2, contour: &[(f64, f64)], holes: &[&[(f64, f64)]]) {
    let there =
        |r: &[(f64, f64)]| -> Vec<V2> { r.iter().map(|(x, y)| turn.of(v(*x, *y))).collect() };
    let back: Vec<V2> = found.pts.iter().map(|p| turn.back(*p)).collect();
    assert!(found.closed, "{}", turn.name);
    assert!(
        same_ring(&found.pts, &there(contour)),
        "{}: the contour is {back:.4?} and not {contour:?}",
        turn.name
    );
    assert_eq!(found.holes.len(), holes.len(), "{}: holes", turn.name);
    for h in holes {
        assert!(
            found.holes.iter().any(|f| same_ring(f, &there(h))),
            "{}: no hole {h:?} in {:?}",
            turn.name,
            found.holes
        );
    }
}

pub fn labels(path: &Path2) -> Vec<&str> {
    path.labels
        .iter()
        .map(|l| l.as_deref().unwrap_or("-"))
        .collect()
}
