//! Work package: Floors, plan, solids, site. Implements `terrain`, `water` and `lot` (8.4) and site yielding (4.5).
//!
//! Pure functions on resolved values. [`SiteMass`] is a mass of ground or water; [`yielding`] gives every claim by which the
//! ground makes room (4.5 rule 6): the seat of each block that enters it, the room over a floor that is set into it, and
//! what one site block leaves to another. `floor::cut` applies them.

use std::sync::Arc;

use crate::diag::{codes, Diag, Severity};
use crate::eval::Anchor;
use crate::ids::{InstId, Sym};
use crate::kernel::{Cell, ConvexRegion, PathError, Solid};
use crate::kinds::floor::{written_outline, Slab};
use crate::kinds::{Catalog, Claim, VoidRole};
use crate::num::{Frame, Plane, FP_BOUND, MIN_FEATURE, TOL, V3};
use crate::units::{message_metres, UnitSystem};
use crate::value::Path2;
use orbit_base::bundle::HostForm;

/// Adds what this file defines to the catalogue (15.2). Nothing yet.
pub fn register(cat: &mut Catalog) {}

/// How high the room over a seated floor is with no storey level above it (4.5 rule 6). In either module: the proof has
/// this number too (12.3).
const ROOM: f64 = 2.7;

// ---- The masses ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ground {
    Terrain,
    Water,
}

impl Ground {
    /// The kind, which is also the one role of its cells.
    pub fn name(self) -> &'static str {
        match self {
            Ground::Terrain => "terrain",
            Ground::Water => "water",
        }
    }
}

/// A `terrain` or a `water`: upright on its outline, level at its top.
#[derive(Clone, Debug, PartialEq)]
pub struct SiteMass {
    pub inst: InstId,
    pub what: Ground,
    /// the own frame in the world; its height is not read
    pub frame: Frame,
    /// normalised, in the world ([`written_outline`])
    pub outline: Arc<Path2>,
    pub top: f64,
    /// a terrain's stated `base`, or [`terrain_base`]; a water's top less its depth
    pub base: f64,
}

/// The base of a terrain that states none: 2 m [6 ft] below the lowest `top` among the site blocks (8.4).
pub fn terrain_base(tops: impl IntoIterator<Item = f64>, module: UnitSystem) -> f64 {
    let below = match module {
        UnitSystem::Metric => 2.0,
        UnitSystem::Imperial => 6.0 * 0.3048,
    };
    tops.into_iter().reduce(f64::min).unwrap_or(0.0) - below
}

impl SiteMass {
    /// `outline` as written, in the own frame.
    pub fn new(
        inst: InstId,
        what: Ground,
        frame: Frame,
        outline: &Path2,
        (base, top): (f64, f64),
    ) -> Result<SiteMass, PathError> {
        Ok(SiteMass {
            inst,
            what,
            frame,
            outline: Arc::new(written_outline(&frame, outline, &[])?),
            top,
            base,
        })
    }

    /// `E-RANGE` for a mass whose base is not below its top.
    pub fn problem(&self, name: &str) -> Option<Diag> {
        if self.base < self.top {
            return None;
        }
        let at = |z: f64| message_metres(z, 3);
        let message = match self.what {
            Ground::Terrain => format!(
                "the base of `{name}`, {}, is not below its top, {}",
                at(self.base),
                at(self.top)
            ),
            Ground::Water => format!("the depth of `{name}` is {}", at(self.top - self.base)),
        };
        Some(Diag {
            code: codes::E_RANGE,
            severity: Severity::Error,
            subject: Some(self.inst),
            at: None,
            message,
            notes: Vec::new(),
            fixes: Vec::new(),
        })
    }

    fn nominal(&self) -> Slab {
        Slab {
            inst: self.inst,
            frame: self.frame,
            outline: vec![self.outline.clone()],
            top: self.top,
            thickness: self.top - self.base,
        }
    }

    /// The shell, its faces numbered as a slab's.
    pub fn shell(&self) -> Result<Vec<Cell>, PathError> {
        self.nominal().prisms(self.what.name())
    }

    pub fn anchor_names(&self) -> Vec<Sym> {
        self.nominal().anchor_names(&[])
    }

    /// An anchor of 4.3: a face for each label, `top_face`, the corners. Nothing is hosted in the ground.
    pub fn anchor(&self, name: &str) -> Option<Anchor> {
        let found = self.nominal().anchor(name, &[])?;
        Some(Anchor {
            host: HostForm::None,
            ..found
        })
    }
}

/// The setback line of a `lot`: its outline moved in.
pub fn setback_line(outline: &Path2, setback: f64) -> Result<Path2, PathError> {
    outline.offset(setback)
}

// ---- Yielding ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Nature {
    Site(Ground),
    Building,
    /// a floor, and where the room over it ends ([`headspace_end`])
    Floor {
        room_to: f64,
    },
}

/// A block that is in the ground, or is the ground.
#[derive(Clone, Debug, PartialEq)]
pub struct InGround {
    pub inst: InstId,
    pub nature: Nature,
    /// its shell; of a `gross` kind the hull of each run, and of any grown by its `clear` (4.5)
    pub cells: Vec<Cell>,
    /// of a site block: the building blocks that lose to it by declaration, a boulder's `through` (4.5 rule 6)
    pub through: Vec<InstId>,
}

/// A claim and who makes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Yielded {
    pub claimant: InstId,
    pub claim: Claim,
}

/// Where the room over a floor ends: the next storey level above its own, or 2.7 m above it. `level` is the elevation of
/// what the floor is on. A floor a step below its level, by a `drop` or on a datum that is no storey (a terrace), belongs to
/// the storey above it (4.1), and that level does not end the room. When a whole room fits below that level, it does.
pub fn headspace_end(top: f64, level: f64, storeys: &[f64]) -> f64 {
    let next = |above: f64| {
        let higher = storeys.iter().copied().filter(|s| *s > above + TOL);
        higher.reduce(f64::min)
    };
    let own = if storeys.iter().any(|s| (s - level).abs() <= TOL) {
        level
    } else {
        // From just below the top, so that a storey level at the top itself is the floor's own.
        match next(top - 2.0 * TOL) {
            Some(s) if s - top >= ROOM - TOL => return s,
            Some(s) => s,
            None => top,
        }
    };
    next(own.max(top)).unwrap_or(top + ROOM)
}

/// The room over a floor (role `Headspace`): the prism over each of its cells from its top up to `room_to`.
pub fn headspace(floor: &[Cell], room_to: f64) -> Vec<ConvexRegion> {
    let over = |c: &Cell| {
        if c.extent(V3::Z).1 + MIN_FEATURE > room_to {
            return None;
        }
        let planes = c.sides().filter_map(|(_, p)| match p.n.z {
            z if z.abs() <= FP_BOUND => Some(*p),
            // The floor's own top, seen from above: the room begins where the seat ends.
            z if z > 0.0 => Some(p.flipped()),
            _ => None,
        });
        let lid = Plane {
            n: V3::Z,
            d: room_to,
        };
        Some(ConvexRegion {
            planes: planes.chain([lid]).collect(),
        })
    };
    floor.iter().filter_map(over).collect()
}

/// The regions that take something from a mass: more than what two blocks in contact seem to share.
fn entering(regions: Vec<ConvexRegion>, mass: &[Cell]) -> Vec<ConvexRegion> {
    let mass = Solid {
        cells: mass.to_vec(),
    };
    let enters = |r: &ConvexRegion| mass.clip(r).cells.iter().any(|c| c.width() > TOL);
    regions.into_iter().filter(enters).collect()
}

/// Which of two site blocks keeps its place: water yields to terrain, and otherwise the later to the earlier.
fn yields_to(mass: (Ground, usize), other: (Ground, usize)) -> bool {
    match (mass.0, other.0) {
        (Ground::Water, Ground::Terrain) => true,
        (Ground::Terrain, Ground::Water) => false,
        _ => mass.1 > other.1,
    }
}

/// Every claim of 4.5 rule 6, given all site blocks and the building blocks near them, in document order. By the block that
/// loses, and for each in document order of those that take from it, which is the order of removal; a floor's seat comes
/// before the room over it. What is claimed on a building block, by a site block that passes it, is a `Passage`.
pub fn yielding(blocks: &[InGround]) -> Vec<Yielded> {
    let regions = |b: &InGround| b.cells.iter().map(ConvexRegion::from).collect::<Vec<_>>();
    let mut out = Vec::new();
    for (i, target) in blocks.iter().enumerate() {
        for (j, taker) in blocks.iter().enumerate().filter(|(j, _)| *j != i) {
            let mut claim = |role, region: Vec<ConvexRegion>| -> bool {
                let region = entering(region, &target.cells);
                let takes = !region.is_empty();
                if takes {
                    out.push(Yielded {
                        claimant: taker.inst,
                        claim: Claim {
                            target: target.inst,
                            region,
                            role,
                            face: None,
                        },
                    });
                }
                takes
            };
            match (target.nature, taker.nature) {
                (Nature::Site(mass), Nature::Site(other)) => {
                    if yields_to((mass, i), (other, j)) {
                        claim(VoidRole::Seat, regions(taker));
                    }
                }
                (Nature::Site(_), building) => {
                    if target.through.contains(&taker.inst) {
                        continue;
                    }
                    let seated = claim(VoidRole::Seat, regions(taker));
                    if let (true, Nature::Floor { room_to }) = (seated, building) {
                        claim(VoidRole::Headspace, headspace(&taker.cells, room_to));
                    }
                }
                (_, Nature::Site(_)) => {
                    if taker.through.contains(&target.inst) {
                        claim(VoidRole::Passage, regions(taker));
                    }
                }
                _ => {}
            }
        }
    }
    out
}
