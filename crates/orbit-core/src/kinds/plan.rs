//! Work package: Floors, plan, solids, site. Implements the plan solver: level plans and rooms (4.7, 13.6).
//!
//! Pure functions on what the engine gathers: the `PlanMember`s near a level, the openings in them, the floors on the
//! level, and for rooms the obstacles and `boundary` lines as well. Everything is in the world, in metres. Nothing here
//! reads another block's solid, a resolved automatic top or a stair well (3.2).
//!
//! - [`level_plan`] gives the `LevelPlan` of 2.7 and, for each floor it could not give an outline, the reason.
//! - [`rooms`] gives the `Rooms` of 2.7; [`room_at`] says what a seed point is in, and the gap where it is outside.
//! - [`free_edges`] gives the parts of an outline that nothing stands on or passes, for a parapet of any height.

mod field;
mod leak;
mod strips;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::diag::{codes, Diag, Severity};
use crate::ids::{InstId, Sym};
use crate::kernel::{PathError, Region2};
use crate::kinds::{
    Catalog, EdgeRun, LevelPlan, MemberSeg, PlanMember, PlanRegion, PlanRole, RoomPiece, Rooms,
};
use crate::num::{Rect2, MIN_FEATURE, TOL, T_IN, T_SNAP, V2};
use crate::units::message_metres;
use crate::value::Path2;

use field::{centre, faces, flat, frame_of, number, outlines, region, sides_of, Face, Field};
use leak::Web;
pub(in crate::kinds) use strips::clip;
use strips::{
    area, box_of, common, less, merged, near, perimeter, pierce, reach_of, shared, side_of, sides,
    walls, Span, Wall,
};

/// Puts the plan solver in `cat.solvers.plan`, in place of the stub (15.2). Nothing yet.
pub fn register(cat: &mut Catalog) {}

/// The nominal height of a member with no stated top and no storey level above it: 2.7 m [9 ft] (4.5 rule 2). The two
/// module values differ by 43 mm, which no test in this file can tell apart.
const NOMINAL_HEIGHT: f64 = 2.7;

/// What a floor's `thickness` is when it says nothing (4.7), for the regions of a level that has no automatic floor.
const NOMINAL_SLAB: f64 = 0.25;

/// How far above a floor something must reach to take the edge it stands on: the height of a parapet that says nothing
/// (8.2).
pub const PARAPET_HEIGHT: f64 = 0.9;

/// The band above a floor in which rooms are closed (13.6 step 2).
const ROOM_BAND: Span = (0.1, 1.0);

/// The widest gap across which a place counts as a room that leaks, when nobody asks about a point in it.
const WIDEST_LEAK: f64 = 3.0;

// ---- What the solver is given ----

/// An `opening` in a segment of a member. Doors and windows are not openings: they are closed (4.7).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MemberOpening {
    pub member: InstId,
    pub seg: u32,
    /// along the segment's path edge, from its start `a`
    pub from: f64,
    pub to: f64,
    pub bottom: f64,
    /// None: through the whole height of its host as built (`height: full`)
    pub top: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FloorOutline {
    /// closed, with the holes of the floor, in the world
    Written(Arc<Path2>),
    /// fitted to the walls; `at` as written, in the world
    Auto { at: Option<V2> },
}

/// A floor on the level.
#[derive(Clone, Debug, PartialEq)]
pub struct FloorOnLevel {
    pub inst: InstId,
    /// the elevation of its top: the level's, less its `drop`
    pub top: f64,
    pub thickness: f64,
    pub outline: FloorOutline,
}

pub struct LevelInput<'a> {
    pub level: InstId,
    pub elevation: f64,
    /// the elevations of the storey levels, this one's among them if it is one, in any order
    pub storeys: &'a [f64],
    /// in document order. Those that only bound rooms are passed over
    pub members: &'a [PlanMember],
    pub openings: &'a [MemberOpening],
    /// in document order
    pub floors: &'a [FloorOnLevel],
}

/// A block that is in the way of a room without closing one: a chimney, a column, a boulder (4.7).
#[derive(Clone, Debug, PartialEq)]
pub struct Obstacle {
    pub inst: InstId,
    pub plan: Region2,
    pub base: f64,
    pub top: f64,
}

/// A `boundary` block: a line across an open plan.
#[derive(Clone, Debug, PartialEq)]
pub struct Boundary {
    pub inst: InstId,
    pub path: Path2,
}

pub struct RoomInput<'a> {
    pub level: InstId,
    pub elevation: f64,
    pub storeys: &'a [f64],
    /// enclosing and bounding members, in document order, less those placed by a room (4.7)
    pub members: &'a [PlanMember],
    pub openings: &'a [MemberOpening],
    pub obstacles: &'a [Obstacle],
    pub boundaries: &'a [Boundary],
}

// ---- What it answers ----

#[derive(Clone, Debug, PartialEq)]
pub struct LevelSolved {
    /// `floors` has one entry for each part of a floor: a floor that takes several regions apart from one another has
    /// several, one after the other. `EdgeRun.edge` counts through them: the edges of the first part's contour, those of
    /// its holes, then the next part's.
    pub plan: LevelPlan,
    /// one for each floor that has no outline
    pub problems: Vec<FloorProblem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FloorProblem {
    pub floor: InstId,
    pub why: NoOutline,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NoOutline {
    /// `E-FLOOR-DUP`: an earlier automatic floor without an `at` has the same regions
    Duplicate { first: InstId },
    /// `E-FLOOR-DUP`: the `at` of an earlier floor is in the same region
    SameRegion {
        first: InstId,
        /// a wall between the two that says no top, which a floor runs over
        over: Option<InstId>,
    },
    /// `E-FLOOR-OUTLINE`: every region belongs to other floors
    NothingLeft,
    /// `E-FLOOR-OUTLINE`: nothing encloses it
    Open {
        /// the members that stop below the floor, and by how much; the closest first
        short: Vec<(InstId, f64)>,
        gap: Option<(V2, V2)>,
    },
    /// `E-FLOOR-OUTLINE`: walls enclose regions, but the floor's `at` is in none of them
    Elsewhere {
        /// the wall that it is in
        wall: Option<InstId>,
    },
    /// `E-PATH`: the written outline is not one, or a fitted one came to nothing
    Path(PathError),
}

impl FloorProblem {
    /// The diagnostic of the floor. What to do is in the notes; a `Fix` needs the ops of the records it changes.
    pub fn diag(&self, name: impl Fn(InstId) -> String) -> Diag {
        let floor = name(self.floor);
        let outline = "or state the floor's `outline:`".to_string();
        let (code, message, notes) = match &self.why {
            NoOutline::Duplicate { first } => (
                codes::E_FLOOR_DUP,
                format!(
                    "`{floor}` and `{}` are both fitted to the same walls",
                    name(*first)
                ),
                vec![
                    "give each an `at` in the region it is to fill".to_string(),
                    outline,
                ],
            ),
            NoOutline::SameRegion { first, over } => {
                let mut message = format!(
                    "the `at` of `{floor}` is in the same region as that of `{}`",
                    name(*first)
                );
                let mut notes = vec![outline];
                if let Some(wall) = over.map(&name) {
                    message += &format!(": a floor runs over `{wall}`, which has no `top`");
                    notes.insert(
                        0,
                        format!("state the `top` of `{wall}`, so that it divides them"),
                    );
                }
                (codes::E_FLOOR_DUP, message, notes)
            }
            NoOutline::Elsewhere { wall } => (
                codes::E_FLOOR_OUTLINE,
                match wall.map(&name) {
                    Some(wall) => format!("the `at` of `{floor}` is in `{wall}`, and in no region"),
                    None => format!("the `at` of `{floor}` is in none of the regions of its level"),
                },
                vec![
                    "move the `at` between the walls that are to enclose the floor".to_string(),
                    outline,
                ],
            ),
            NoOutline::NothingLeft => (
                codes::E_FLOOR_OUTLINE,
                format!(
                    "nothing is left for `{floor}`: other floors fill every region of its level"
                ),
                vec!["state its `outline:`".to_string()],
            ),
            NoOutline::Open { short, gap } => {
                let mut message = format!("no walls enclose `{floor}`");
                const NAMED: usize = 4;
                let list: Vec<String> = short
                    .iter()
                    .take(NAMED)
                    .map(|(m, by)| {
                        format!("`{}` stops {} below it", name(*m), message_metres(*by, 3))
                    })
                    .collect();
                if !list.is_empty() {
                    message += &format!(": {}", list.join(", "));
                }
                if short.len() > NAMED {
                    message += &format!(" and {} more fall short", short.len() - NAMED);
                }
                if let Some((a, b)) = gap {
                    message += &format!("; there is a gap of {}", gap_text(*a, *b));
                }
                (
                    codes::E_FLOOR_OUTLINE,
                    message,
                    vec!["close the walls".to_string(), outline],
                )
            }
            NoOutline::Path(e) => (
                codes::E_PATH,
                format!("the outline of `{floor}` is not a region: {e}"),
                Vec::new(),
            ),
        };
        Diag {
            code,
            severity: Severity::Error,
            subject: Some(self.floor),
            at: None,
            message,
            notes: notes.into_iter().map(|n| (None, n)).collect(),
            fixes: Vec::new(),
        }
    }
}

/// `1.200 m from (3.000, 0.100) to (4.200, 0.100)`.
pub fn gap_text(a: V2, b: V2) -> String {
    let at = |p: V2| format!("({}, {})", message_metres(p.x, 3), message_metres(p.y, 3));
    format!(
        "{} from {} to {}",
        message_metres((b - a).length(), 3),
        at(a),
        at(b)
    )
}

// ---- Heights ----

/// The next storey level above an elevation.
fn next_storey(storeys: &[f64], above: f64) -> Option<f64> {
    let higher = storeys.iter().copied().filter(|s| *s > above + TOL);
    higher.fold(None, |m: Option<f64>, s| Some(m.map_or(s, |m| m.min(s))))
}

fn stated(m: &PlanMember, seg: Option<&MemberSeg>) -> Option<f64> {
    seg.and_then(|s| s.top).or(m.top)
}

/// Where a member ends, by the level rule of 4.5 when it does not say: at the next storey level above its base. A cover
/// may stop it sooner; that is a fact of the cover's, which the layouts of a level do not read (3.2).
fn nominal_top(m: &PlanMember, seg: Option<&MemberSeg>, storeys: &[f64]) -> f64 {
    let level = || next_storey(storeys, m.base).unwrap_or(m.base + NOMINAL_HEIGHT);
    stated(m, seg).unwrap_or_else(level)
}

fn overlap(a: Span, b: Span) -> bool {
    a.1.min(b.1) - a.0.max(b.0) > MIN_FEATURE
}

/// The ranges of a wall that some openings take.
fn holes(
    wall: &Wall,
    openings: &[MemberOpening],
    open: impl Fn(&MemberOpening) -> bool,
) -> Vec<Span> {
    let own = openings
        .iter()
        .filter(|o| o.member == wall.inst && o.seg == wall.part && wall.run.is_some());
    own.filter(|o| open(o))
        .map(|o| (o.from.min(o.to), o.from.max(o.to)))
        .collect()
}

// ---- Level plans ----

/// Convex, and disjoint.
type Pieces = Vec<Vec<V2>>;

/// What encloses what for one or more floors of the level. Rule 4 of 4.7 is decided place by place: ground that walls from
/// below enclose has a floor between them (rules 1 to 3), and other ground that walls standing on the level enclose, with
/// those from below or without, has a floor that runs out under them. A cellar under half of a house, a retaining wall
/// along one side of it, or a wall of its own in the garden so takes nothing from the rest of the slab.
struct Enclosure {
    /// in canonical order
    places: Vec<Place>,
    /// by floor of the level: the place that its `at` is in
    seats: Vec<Option<usize>>,
    /// covered stretches of walls with an automatic top, and the place whose floor runs over them
    covered: Vec<(Wall, usize)>,
    /// the faces that outlines run along
    lines: Vec<Face>,
    ground: Ground,
}

/// The walls of a level with the free ground between them.
struct Ground {
    walls: Vec<Wall>,
    field: Field,
    /// by wall: where it is against which group of the field
    contacts: Vec<Vec<(Edge2, usize)>>,
    /// what a floor under walls gives way to: walls from below, and the floor between them
    through: Vec<Vec<V2>>,
}

type Edge2 = (V2, V2);

struct Place {
    /// whether a floor runs out under the walls round it (rule 4)
    under: bool,
    groups: Vec<usize>,
    /// inside the walls
    pieces: Pieces,
    /// those round it, by index
    walls: Vec<usize>,
    bounded_by: Vec<(InstId, u32)>,
}

/// What becomes of a stretch of a wall with an automatic top.
#[derive(Clone, Copy, PartialEq)]
enum Fate {
    /// the outside is on one side of it, or it is part of a wall where it is
    Bounds,
    /// between two enclosed groups
    Between(usize, usize),
    /// other walls hide its sides, and it goes the way of what it continues
    Hidden,
}

/// Which floor says that some ground is its own.
#[derive(Clone, Copy, PartialEq)]
enum Claimed {
    /// the floor with this index, by its `at`
    At(usize),
    /// the written outline with this index, which covers all of it
    Written(usize),
}

/// What lies between two groups of the ground under a slab, the weakest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Divide {
    /// an opening down to the floor: they are one region
    Mouth,
    /// a wall with no top, of a block that nowhere has the outside beside it
    Partition,
    /// one of a block that is an outer wall elsewhere, as that between a house and its garage
    Outer,
}

/// What the floors of a level say of the ground they take.
struct Asked<'a> {
    floors: &'a [FloorOnLevel],
    /// the written outlines that are regions
    written: &'a [Region2],
}

/// The stretches of a wall, in order, by what is on its two sides.
fn stretches(wall: &Wall, field: &Field) -> Vec<(Span, Fate)> {
    let (Some(run), Some((from, to))) = (&wall.run, wall.extent()) else {
        return Vec::new();
    };
    // What the field shows beside each edge, as ranges along the run.
    let mut beside: Vec<(Span, Option<bool>, usize)> = Vec::new();
    for ring in &wall.rings {
        for (p, q) in sides(ring) {
            let side = side_of(run, (p, q));
            let at = |t: f64| match (q - p).normalized() {
                Some(d) => run.along(p + d * t),
                None => run.along(p),
            };
            for ((lo, hi), group) in field.touching((p, q)) {
                let (s, t) = (at(lo), at(hi));
                beside.push(((s.min(t), s.max(t)), side, group));
            }
        }
    }
    let mut cuts: Vec<f64> = beside
        .iter()
        .flat_map(|((lo, hi), ..)| [*lo, *hi])
        .collect();
    cuts.extend([from, to]);
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|b, a| *b - *a < MIN_FEATURE);
    // The last cut is the end itself, not what came a hair before it.
    if let Some(last) = cuts.last_mut() {
        *last = to;
    }

    let spans = cuts.iter().copied().zip(cuts.iter().copied().skip(1));
    let mut out: Vec<(Span, Fate)> = spans
        .map(|(lo, hi)| {
            let mid = (lo + hi) / 2.0;
            let seen = |want: Option<bool>| {
                beside
                    .iter()
                    .filter(move |((a, b), side, _)| *side == want && *a <= mid && mid <= *b)
                    .map(|(.., g)| *g)
            };
            let (left, right) = (seen(Some(true)).next(), seen(Some(false)).next());
            let sides = seen(Some(true)).chain(seen(Some(false)));
            let open_side = sides.into_iter().any(|g| field.is_outside(g));
            // An end is square to the run, or at a mitre; it touches the stretch it closes.
            let open_end = beside.iter().any(|((a, b), side, g)| {
                side.is_none()
                    && field.is_outside(*g)
                    && *a <= hi + MIN_FEATURE
                    && *b >= lo - MIN_FEATURE
            });
            let fate = match (left, right) {
                _ if open_side => Fate::Bounds,
                (Some(l), Some(r)) => Fate::Between(l, r),
                _ if open_end => Fate::Bounds,
                _ => Fate::Hidden,
            };
            ((lo, hi), fate)
        })
        .collect();

    // A hidden stretch belongs to the outer wall when it continues it, and to the partition otherwise. A wall that shows
    // nothing on either side anywhere is part of the masonry.
    let shown = out.iter().any(|(_, f)| *f != Fate::Hidden);
    let touches_ground = beside.iter().any(|(.., g)| !field.is_outside(*g));
    let fates: Vec<Fate> = out.iter().map(|(_, f)| *f).collect();
    for (i, (_, fate)) in out.iter_mut().enumerate() {
        if *fate != Fate::Hidden {
            continue;
        }
        let known = |f: &&Fate| **f != Fate::Hidden;
        let before = fates.iter().take(i).rev().find(known);
        let after = fates.iter().skip(i + 1).find(known);
        let bounds = [before, after]
            .iter()
            .flatten()
            .any(|f| **f == Fate::Bounds);
        if bounds || (!shown && !touches_ground) {
            *fate = Fate::Bounds;
        }
    }
    out
}

impl Enclosure {
    fn new(input: &LevelInput, top: f64, thickness: f64, asked: &Asked) -> Enclosure {
        let slab = (top - thickness, top);
        let reaches = |m: &PlanMember, seg: Option<&MemberSeg>| {
            m.role == PlanRole::Encloses
                && m.base < top - TOL
                && match stated(m, seg) {
                    Some(t) => t >= slab.0 - TOL,
                    None => next_storey(input.storeys, m.base)
                        .is_none_or(|s| s >= input.elevation - TOL),
                }
        };
        let stands = |m: &PlanMember, seg: Option<&MemberSeg>| {
            m.role == PlanRole::Encloses && m.level == Some(input.level) && !reaches(m, seg)
        };
        // Rules 1 to 3, from the walls that reach the floor from below alone: what stands on a floor divides nothing of it.
        let (between, mut places, covered) =
            Ground::between(walls(input.members, reaches), input.openings, slab);
        let mut lines = faces(&between.walls);
        let at = |f: &FloorOnLevel| match f.outline {
            FloorOutline::Auto { at } => at,
            FloorOutline::Written(_) => None,
        };
        // By floor: whether its place is one under walls, and the group that is in it.
        let mut seats: Vec<Option<(bool, usize)>> = asked
            .floors
            .iter()
            .map(|f| Some((false, between.field.at(at(f)?)?)))
            .map(|s| s.filter(|(_, g)| places.iter().any(|p| p.groups.contains(g))))
            .collect();
        let covered: Vec<(Wall, Option<usize>)> = covered
            .into_iter()
            .map(|(w, p)| (w, between.field.at(p)))
            .collect();

        // Rule 4, wherever that leaves ground which walls standing on the level enclose.
        let on_level = input.members.iter().any(|m| {
            let mut segs = m.segs.iter();
            segs.any(|s| stands(m, Some(s))) || (!m.mass.is_empty() && stands(m, None))
        });
        let mut ground = between;
        if on_level {
            let below = |w: &Wall| {
                let same = |v: &Wall| {
                    (v.inst, v.part, v.run.is_some()) == (w.inst, w.part, w.run.is_some())
                };
                ground.walls.iter().any(same)
            };
            let mut all = walls(input.members, |m, seg| reaches(m, seg) || stands(m, seg));
            let below: Vec<bool> = all.iter().map(below).collect();
            for (w, _) in all.iter_mut().zip(&below).filter(|(_, b)| **b) {
                pass(w, input.openings, slab);
            }
            let floors = places.iter().flat_map(|p| p.pieces.iter().cloned());
            let under = Ground::under(all, &below, floors.collect());
            let seeds: Vec<Option<usize>> = asked
                .floors
                .iter()
                .zip(&seats)
                .map(|(f, s)| match s {
                    Some(_) => None,
                    None => under.group_at(at(f)?),
                })
                .collect();
            for (seat, g) in seats.iter_mut().zip(&seeds) {
                *seat = seat.or(g.map(|g| (true, g)));
            }
            places.extend(under.regions(input, &below, &seeds, asked));
            lines.extend(faces(&under.walls));
            ground = under;
        }
        places.sort_by_key(Place::order);
        let find = |under: bool, group: usize| {
            places
                .iter()
                .position(|p| p.under == under && p.groups.contains(&group))
        };
        Enclosure {
            seats: seats
                .iter()
                .map(|s| s.and_then(|(u, g)| find(u, g)))
                .collect(),
            covered: covered
                .into_iter()
                .filter_map(|(w, g)| Some((w, find(false, g?)?)))
                .collect(),
            places,
            lines,
            ground,
        }
    }

    /// What a floor over a place fills, for every place. Between walls that is the place. Under walls it goes out to their
    /// outer faces; a wall between two places goes to the one that comes first in `order`, so no two overlap.
    fn fills(&self, order: &[usize]) -> Vec<Pieces> {
        let mut out: Vec<Pieces> = self.places.iter().map(|p| p.pieces.clone()).collect();
        let mut before: Pieces = Vec::new();
        for i in order {
            let Some(place) = self.places.get(*i).filter(|p| p.under) else {
                continue;
            };
            let others = self.places.iter().enumerate();
            let others = others.filter(|(j, p)| j != i && p.under);
            let theirs = others.flat_map(|(_, p)| &p.pieces).chain(&before);
            let filled = self.ground.filled(place, theirs);
            before.extend(filled.iter().cloned());
            if let Some(o) = out.get_mut(*i) {
                *o = filled;
            }
        }
        out
    }

    /// Why the `at` of a floor is in none of the places, or, without one, why there are none.
    fn why_not(&self, input: &LevelInput, floor: &FloorOnLevel, at: Option<V2>) -> NoOutline {
        let walls = &self.ground.walls;
        let on = at.and_then(|p| {
            let over = |w: &&Wall| w.rings.iter().any(|r| strips::holds(r, p, 0.0));
            walls.iter().find(over).map(|w| w.inst)
        });
        let gap = self.ground.gap(at.filter(|_| on.is_none()));
        match (at, on) {
            (Some(_), on) if !self.places.is_empty() && (on.is_some() || gap.is_none()) => {
                NoOutline::Elsewhere { wall: on }
            }
            _ => NoOutline::Open {
                short: falling_short(input, floor),
                gap,
            },
        }
    }

    /// The first wall that a floor over a place runs over on the way from one point to another.
    fn crossed(&self, place: usize, from: V2, to: V2) -> Option<InstId> {
        let own = self.covered.iter().filter(|(_, p)| *p == place);
        let mut walls = own.map(|(w, _)| w);
        walls
            .find(|w| w.rings.iter().any(|r| strips::meets(r, from, to)))
            .map(|w| w.inst)
    }
}

/// Lets a floor through the openings of a wall that are as high as it is thick, and only through those.
fn pass(wall: &mut Wall, openings: &[MemberOpening], slab: Span) {
    let holes = holes(wall, openings, |o| {
        o.bottom <= slab.0 + TOL && o.top.is_none_or(|t| t >= slab.1 - TOL)
    });
    pierce(wall, &holes);
}

impl Ground {
    fn new(walls: Vec<Wall>, field: Field, through: Vec<Vec<V2>>) -> Ground {
        Ground {
            contacts: contacts(&walls, &field),
            walls,
            field,
            through,
        }
    }

    /// Rules 1 to 3: the floor fits between the walls that bound it and runs over the others. With the places between, and
    /// the stretches that are run over, each with a point in it.
    fn between(
        mut all: Vec<Wall>,
        openings: &[MemberOpening],
        slab: Span,
    ) -> (Ground, Vec<Place>, Vec<(Wall, V2)>) {
        for w in &mut all {
            pass(w, openings, slab);
        }
        let Some(frame) = frame_of(all.iter().flat_map(|w| &w.rings)) else {
            return (
                Ground::new(all, Field::empty(), Vec::new()),
                Vec::new(),
                Vec::new(),
            );
        };
        let first = Field::new(frame, all.iter().flat_map(|w| &w.rings), &[]);
        let fates: Vec<Vec<(Span, Fate)>> = all
            .iter()
            .map(|w| match w.auto {
                true => stretches(w, &first),
                false => Vec::new(),
            })
            .collect();
        let bounding = |stays: &dyn Fn(Fate) -> bool| -> Vec<Wall> {
            all.iter()
                .zip(&fates)
                .map(|(w, f)| {
                    let mut w = w.clone();
                    if w.auto {
                        let kept: Vec<Span> = f
                            .iter()
                            .filter(|(_, f)| stays(*f))
                            .map(|(s, _)| *s)
                            .collect();
                        w.rings = w.within(&merged(kept, MIN_FEATURE));
                    }
                    w
                })
                .collect()
        };
        // Every place that was enclosed must still be, whatever a floor covers.
        let hearts: Vec<V2> = first
            .enclosed()
            .into_iter()
            .filter_map(|g| centre(&first.of(g).cloned().collect::<Vec<_>>()))
            .collect();
        let holds = |field: &Field| {
            let mut at = hearts.iter().map(|p| field.at(*p));
            at.all(|g| g.is_some_and(|g| !field.is_outside(g)))
        };
        let tries: [&dyn Fn(Fate) -> bool; 3] = [
            &|f| f == Fate::Bounds,
            &|f| !matches!(f, Fate::Between(..)),
            &|_| true,
        ];
        let mut found = None;
        for stays in tries {
            let kept = bounding(stays);
            let field = Field::new(frame, kept.iter().flat_map(|w| &w.rings), &[]);
            let sound = holds(&field);
            found = Some((kept, field, stays));
            if sound {
                break;
            }
        }
        let Some((kept, field, stays)) = found else {
            return (
                Ground::new(all, Field::empty(), Vec::new()),
                Vec::new(),
                Vec::new(),
            );
        };
        let mut covered = Vec::new();
        for (w, f) in all.iter().zip(&fates) {
            for (span, _) in f.iter().filter(|(_, f)| !stays(*f)) {
                let rings = w.within(&[*span]);
                if let Some(c) = centre(&rings) {
                    covered.push((Wall { rings, ..w.clone() }, c));
                }
            }
        }
        let ground = Ground::new(kept, field, Vec::new());
        let groups = ground.field.enclosed().into_iter();
        let places = groups.map(|g| ground.place(vec![g], false)).collect();
        (ground, places, covered)
    }

    /// The ground among the walls that stand on the level and those `below` it, where there is no floor between them yet.
    fn under(all: Vec<Wall>, below: &[bool], floors: Pieces) -> Ground {
        let Some(frame) = frame_of(all.iter().flat_map(|w| &w.rings)) else {
            return Ground::new(all, Field::empty(), floors);
        };
        let rings = all.iter().flat_map(|w| &w.rings);
        let field = Field::new(frame, rings.chain(&floors), &[]);
        let risen = all.iter().zip(below).filter(|(_, b)| **b);
        let mut through: Pieces = risen.flat_map(|(w, _)| w.rings.clone()).collect();
        through.extend(floors);
        Ground::new(all, field, through)
    }

    fn place(&self, groups: Vec<usize>, under: bool) -> Place {
        let against = |i: &usize| {
            let contacts = self.contacts.get(*i).into_iter().flatten();
            contacts.into_iter().any(|(_, g)| groups.contains(g))
        };
        let walls: Vec<usize> = (0..self.walls.len()).filter(against).collect();
        let round = walls.iter().filter_map(|i| self.walls.get(*i));
        Place {
            under,
            pieces: groups
                .iter()
                .flat_map(|g| self.field.of(*g).cloned())
                .collect(),
            bounded_by: round.map(|w| (w.inst, w.part)).collect(),
            walls,
            groups,
        }
    }

    /// The enclosed group that a point on the lowest floor is in: that of the ground it is on, or, on a wall, of the place
    /// beside it that a slab under that wall belongs to.
    fn group_at(&self, p: V2) -> Option<usize> {
        let enclosed = self.field.enclosed();
        if let Some(g) = self.field.at(p).filter(|g| enclosed.contains(g)) {
            return Some(g);
        }
        let mut rings = self.walls.iter().flat_map(|w| &w.rings);
        if !rings.any(|r| strips::holds(r, p, T_IN)) {
            return None;
        }
        let far = |g: &usize| {
            let edges = self.field.of(*g).flat_map(|r| sides(r));
            let off = edges.map(|(a, b)| (strips::nearest(p, a, b) - p).length());
            // In whole millimetres: on the middle of a wall both sides are as near.
            libm::round(off.fold(f64::INFINITY, f64::min) * 1000.0) as i64
        };
        let mut near: Vec<(i64, (i64, i64), usize)> = enclosed
            .iter()
            .map(|g| (far(g), order(self.field.of(*g)), *g))
            .collect();
        near.sort_unstable();
        let holds = |g: usize| {
            let filled = self.filled(&self.place(vec![g], true), std::iter::empty());
            filled.iter().any(|r| strips::holds(r, p, T_IN))
        };
        near.first().map(|n| n.2).filter(|g| holds(*g))
    }

    /// The regions of rule 4. What lies between two rooms does not divide a slab when it is an opening down to the floor or
    /// a wall with no top, but for this: "two automatic floors … with the fix that gives each an `at` (a garage slab with
    /// its own `drop` beside the main slab)" (rule 5). So ground that a floor has asked for, and ground that a written
    /// outline covers, is not joined with another's through a wall. Ground nobody has asked for goes with what is behind
    /// a partition before it goes with what is behind an outer wall, and by the longest wall between.
    fn regions(
        &self,
        input: &LevelInput,
        below: &[bool],
        seeds: &[Option<usize>],
        asked: &Asked,
    ) -> Vec<Place> {
        let enclosed = self.field.enclosed();
        let mut claimed: Vec<Option<Claimed>> = vec![None; self.field.outside.len()];
        for (i, g) in seeds.iter().enumerate() {
            if let Some(c) = g.and_then(|g| claimed.get_mut(g)).filter(|c| c.is_none()) {
                *c = Some(Claimed::At(i));
            }
        }
        if !asked.written.is_empty() {
            for g in &enclosed {
                let pieces: Pieces = self.field.of(*g).cloned().collect();
                let over = asked.written.iter().position(|w| is_covered(&pieces, w));
                if let Some(c) = claimed.get_mut(*g).filter(|c| c.is_none()) {
                    *c = over.map(Claimed::Written);
                }
            }
        }
        // A floor that takes what the others leave has a claim too, on the far side of the outer walls.
        let rest = asked
            .floors
            .iter()
            .any(|f| f.outline == FloorOutline::Auto { at: None });

        let own = self.walls.iter().zip(below).filter(|(_, b)| !**b);
        let fates: Vec<(&Wall, Vec<(Span, Fate)>)> =
            own.map(|(w, _)| (w, stretches(w, &self.field))).collect();
        // Along its side, that is: the end of a partition may come to light in the face of an outer wall.
        let has_outside = |(w, contacts): &(&Wall, &Vec<(Edge2, usize)>)| {
            let along = |e| w.run.as_ref().is_none_or(|r| side_of(r, e).is_some());
            let mut contacts = contacts.iter();
            contacts.any(|(e, g)| self.field.is_outside(*g) && along(*e))
        };
        let outer: BTreeSet<InstId> = self
            .walls
            .iter()
            .zip(&self.contacts)
            .filter(has_outside)
            .map(|(w, _)| w.inst)
            .collect();
        let mut between: BTreeMap<(Divide, usize, usize), f64> = BTreeMap::new();
        for (w, f) in &fates {
            let holes = holes(w, input.openings, |o| {
                let up_to = o.top.is_none_or(|t| t > input.elevation + MIN_FEATURE);
                o.bottom <= input.elevation + ROOM_BAND.0 && up_to
            });
            for (span, fate) in f {
                let Fate::Between(a, b) = *fate else { continue };
                let what = if holes.iter().any(|h| overlap(*h, *span)) {
                    Divide::Mouth
                } else if !w.auto {
                    continue;
                } else if outer.contains(&w.inst) {
                    Divide::Outer
                } else {
                    Divide::Partition
                };
                *between.entry((what, a.min(b), a.max(b))).or_default() += span.1 - span.0;
            }
        }
        let mut joins: Vec<(Divide, i64, usize, usize)> = between
            .into_iter()
            .map(|((d, a, b), l)| (d, -libm::round(l * 1000.0) as i64, a, b))
            .collect();
        joins.sort_unstable();

        let mut one: Vec<usize> = (0..claimed.len()).collect();
        for (what, _, a, b) in joins {
            let (Some(a), Some(b)) = (one.get(a).copied(), one.get(b).copied()) else {
                continue;
            };
            let of = |g: usize| claimed.get(g).copied().flatten();
            let (p, q) = (of(a), of(b));
            let may = what == Divide::Mouth
                || p == q
                || match p.or(q) {
                    Some(Claimed::At(_)) => {
                        (p.is_none() || q.is_none()) && !(rest && what == Divide::Outer)
                    }
                    _ => false,
                };
            if a == b || !may {
                continue;
            }
            one.iter_mut().filter(|g| **g == b).for_each(|g| *g = a);
            if let Some(c) = claimed.get_mut(a) {
                *c = p.or(q);
            }
        }
        let mut found: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for g in enclosed {
            if let Some(root) = one.get(g) {
                found.entry(*root).or_default().push(g);
            }
        }
        found.into_values().map(|g| self.place(g, true)).collect()
    }

    /// A place and the walls round it out to their outer faces, less what is `through` and less `theirs`; but not what of
    /// the walls runs on elsewhere: a garden wall in line with the house.
    fn filled<'a>(&'a self, place: &Place, theirs: impl Iterator<Item = &'a Vec<V2>>) -> Pieces {
        let round: Vec<(usize, &Wall, Rect2)> = place
            .walls
            .iter()
            .filter_map(|i| {
                let w = self.walls.get(*i)?;
                Some((*i, w, box_of(w.rings.iter().flatten())))
            })
            .collect();
        let mut rings: Pieces = Vec::new();
        for (i, w, own) in &round {
            let others = round
                .iter()
                .filter(|(j, _, b)| j != i && near(own, b, T_SNAP));
            let others: Vec<&Vec<V2>> = others.flat_map(|(_, o, _)| &o.rings).collect();
            rings.extend(w.within(&self.beside(*i, place, &others)));
        }
        let Some(frame) = frame_of(rings.iter().chain(&place.pieces)) else {
            return Vec::new();
        };
        // What the outside does not reach once the walls stand there.
        let around = Field::new(frame, &rings, &[]);
        let out = (0..around.outside.len()).filter(|g| around.is_outside(*g));
        let mut out: Pieces = out.flat_map(|g| around.of(g).cloned()).collect();
        let taken = self.through.iter().chain(theirs);
        out.extend(taken.filter(|r| near(&frame, &box_of(*r), 0.0)).cloned());
        Field::new(frame, &out, &[]).pieces
    }

    /// The stretches of a wall that a place lies against, each out to the far side of the walls that meet it there.
    fn beside(&self, index: usize, place: &Place, others: &[&Vec<V2>]) -> Vec<Span> {
        let (Some(wall), Some(contacts)) = (self.walls.get(index), self.contacts.get(index)) else {
            return Vec::new();
        };
        let Some(run) = &wall.run else {
            return Vec::new();
        };
        let mut found: Vec<Span> = contacts
            .iter()
            .filter(|(_, g)| place.groups.contains(g))
            .map(|((p, q), _)| (run.along(*p), run.along(*q)))
            .map(|(s, t)| (s.min(t), s.max(t)))
            .collect();
        let mut joints: Vec<Span> = wall
            .rings
            .iter()
            .flat_map(|r| others.iter().map(move |o| common(o, r, T_IN)))
            .filter_map(|r| reach_of(&r, |p| run.along(p)))
            .collect();
        // Each joint that a stretch comes up to takes it on to its other side, where the next may be.
        while let Some(i) = joints.iter().position(|j| {
            let near = |s: &Span| j.0 <= s.1 + T_SNAP && s.0 <= j.1 + T_SNAP;
            found.iter().any(near)
        }) {
            found.push(joints.swap_remove(i));
        }
        merged(found, T_SNAP)
    }

    /// The gap through which a floor leaks: round the point it was given, or else round most of the ground.
    fn gap(&self, at: Option<V2>) -> Option<(V2, V2)> {
        let rings: Vec<Vec<V2>> = self.walls.iter().flat_map(|w| w.rings.clone()).collect();
        if let Some(p) = at {
            return Web::new(rings, f64::INFINITY)
                .gaps_round(p)
                .first()
                .copied();
        }
        [WIDEST_LEAK, f64::INFINITY].iter().find_map(|widest| {
            let web = Web::new(rings.clone(), *widest);
            let mut found: Vec<((V2, V2), f64)> = Vec::new();
            for piece in &self.field.pieces {
                let Some(gap) = web.gaps_round(strips::middle(piece)).first().copied() else {
                    continue;
                };
                match found.iter_mut().find(|(g, _)| leak::same(g, &gap)) {
                    Some((_, a)) => *a += area(piece),
                    None => found.push((gap, area(piece))),
                }
            }
            let largest = found
                .into_iter()
                .reduce(|a, b| if b.1 > a.1 { b } else { a });
            largest.map(|(g, _)| g)
        })
    }
}

/// Where each wall is against the ground: the parts of its edges, and the group there. An end that was drawn on to the far
/// face of another wall comes to light there, but it is that wall that closes the ground.
fn contacts(walls: &[Wall], field: &Field) -> Vec<Vec<(Edge2, usize)>> {
    let is_end = |w: &Wall, e| w.run.as_ref().is_some_and(|r| side_of(r, e).is_none());
    let boxes: Vec<Rect2> = walls
        .iter()
        .map(|w| box_of(w.rings.iter().flatten()))
        .collect();
    let of = |(index, wall): (usize, &Wall)| {
        let mut out = Vec::new();
        for (p, q) in wall.rings.iter().flat_map(|r| sides(r)) {
            let Some(d) = (q - p).normalized() else {
                continue;
            };
            let touching = field.touching((p, q));
            if touching.is_empty() {
                continue;
            }
            let mut theirs: Vec<Span> = Vec::new();
            if is_end(wall, (p, q)) {
                let own = box_of(&[p, q]);
                let others = walls.iter().zip(&boxes).enumerate();
                let others = others.filter(|(j, (_, b))| *j != index && near(&own, b, T_IN));
                for (_, (w, _)) in others {
                    let edges = w.rings.iter().flat_map(|r| sides(r));
                    let long = edges.filter(|e| !is_end(w, *e));
                    theirs.extend(long.filter_map(|e| shared((p, q), e, T_IN)));
                }
            }
            for (span, group) in touching {
                let own = less(span, &theirs).into_iter();
                out.extend(own.map(|(lo, hi)| ((p + d * lo, p + d * hi), group)));
            }
        }
        out
    };
    walls.iter().enumerate().map(of).collect()
}

/// Where some ground stands among others: by its lowest corner, then the leftmost, in whole millimetres.
fn order<'a>(pieces: impl IntoIterator<Item = &'a Vec<V2>>) -> (i64, i64) {
    let mm = |v: f64| libm::round(v * 1000.0) as i64;
    let points = pieces.into_iter().flatten();
    let least = points.map(|p| (mm(p.y), mm(p.x))).min();
    least.unwrap_or((i64::MAX, i64::MAX))
}

impl Place {
    fn order(&self) -> (i64, i64) {
        order(&self.pieces)
    }
}

/// Whether a written outline covers some ground, but for what rounding leaves.
fn is_covered(pieces: &[Vec<V2>], over: &Region2) -> bool {
    let left = region(pieces).subtract(over);
    let edge: f64 = pieces.iter().map(|p| perimeter(p)).sum();
    left.area() <= edge * T_SNAP
}

/// What a floor has been given so far.
enum Share {
    Written(Arc<Path2>),
    /// which enclosure, and which places in it
    Places(usize, Vec<usize>),
    None(NoOutline),
}

/// The plan of a level by the rules of 4.7: what is enclosed, the outline of each floor, where the floors' edges are free,
/// and which walls they run over.
pub fn level_plan(input: &LevelInput) -> LevelSolved {
    let written: Vec<Result<Arc<Path2>, PathError>> = input
        .floors
        .iter()
        .filter_map(|f| match &f.outline {
            FloorOutline::Written(p) => Some(match p.closed {
                true => p.normalise().map(Arc::new),
                false => Err(PathError::Open),
            }),
            FloorOutline::Auto { .. } => None,
        })
        .collect();
    let regions: Vec<Region2> = written
        .iter()
        .flatten()
        .filter_map(|p| Region2::from_path(p).ok())
        .collect();
    let asked = Asked {
        floors: input.floors,
        written: &regions,
    };
    // Floors that the same walls reach share an enclosure; the slab's own faces decide which those are.
    let mut found: Vec<((f64, f64), Enclosure)> = Vec::new();
    let mut enclosure = |top: f64, thickness: f64| -> usize {
        let key = (top, thickness);
        found
            .iter()
            .position(|(k, _)| *k == key)
            .unwrap_or_else(|| {
                found.push((key, Enclosure::new(input, top, thickness, &asked)));
                found.len() - 1
            })
    };
    let kept: Vec<Option<usize>> = input
        .floors
        .iter()
        .map(|f| match f.outline {
            FloorOutline::Auto { .. } => Some(enclosure(f.top, f.thickness)),
            FloorOutline::Written(_) => None,
        })
        .collect();
    // The level's own regions are those of the floor that takes what is left, or of the first that is fitted at all.
    let anywhere = |f: &FloorOnLevel| f.outline == FloorOutline::Auto { at: None };
    let main = input.floors.iter().position(anywhere);
    let main = main.and_then(|i| kept.get(i).copied().flatten());
    let main = main.or_else(|| kept.iter().copied().flatten().next());
    let main = main.unwrap_or_else(|| enclosure(input.elevation, NOMINAL_SLAB));

    // First the floors that say what they take, then the one that takes the rest.
    let seat = |e: &Enclosure, floor: usize| e.seats.get(floor).copied().flatten();
    let mut taken: Vec<(usize, V2)> = Vec::new();
    let mut shares: Vec<Option<Share>> = Vec::new();
    let mut paths = written.iter();
    for (i, (f, index)) in input.floors.iter().zip(&kept).enumerate() {
        let own = index.and_then(|k| Some((k, &found.get(k)?.1)));
        let share = match (&f.outline, own) {
            (FloorOutline::Auto { at: Some(at) }, Some((k, e))) => Some(match seat(e, i) {
                None => Share::None(e.why_not(input, f, Some(*at))),
                Some(p) => {
                    let mut before = taken.iter();
                    match before.find(|(j, _)| seat(e, *j) == Some(p)) {
                        Some((j, q)) => Share::None(NoOutline::SameRegion {
                            first: input.floors.get(*j).map_or(f.inst, |g| g.inst),
                            over: e.crossed(p, *q, *at),
                        }),
                        None => {
                            taken.push((i, *at));
                            Share::Places(k, vec![p])
                        }
                    }
                }
            }),
            (FloorOutline::Written(_), _) => paths.next().map(|p| match p {
                Ok(p) => Share::Written(p.clone()),
                Err(e) => Share::None(NoOutline::Path(e.clone())),
            }),
            _ => None,
        };
        shares.push(share);
    }
    let mut first: Option<usize> = None;
    for (i, ((f, k), share)) in input.floors.iter().zip(&kept).zip(&mut shares).enumerate() {
        let (None, Some((index, e))) = (&share, k.and_then(|k| Some((k, &found.get(k)?.1)))) else {
            continue;
        };
        if let Some(first) = first.and_then(|i| input.floors.get(i)) {
            let first = first.inst;
            *share = Some(Share::None(NoOutline::Duplicate { first }));
            continue;
        }
        first = Some(i);
        let is_free = |(i, p): &(usize, &Place)| {
            let asked = taken.iter().any(|(j, _)| seat(e, *j) == Some(*i));
            !asked && !regions.iter().any(|w| is_covered(&p.pieces, w))
        };
        let places = e.places.iter().enumerate();
        let free: Vec<usize> = places.filter(is_free).map(|(i, _)| i).collect();
        *share = Some(if !free.is_empty() {
            Share::Places(index, free)
        } else if e.places.is_empty() {
            Share::None(e.why_not(input, f, None))
        } else {
            Share::None(NoOutline::NothingLeft)
        });
    }

    // A wall between two floors stands on the higher; between equals, on the one that is written first. Each floor asks this
    // of its own enclosure, so the answer goes by the floors and not by where the regions lie.
    // By enclosure: the pieces of each place.
    let mut filled: Vec<Vec<Pieces>> = Vec::new();
    for (_, e) in &found {
        let owner = |p: usize| {
            let asked = taken.iter().find(|(j, _)| seat(e, *j) == Some(p));
            asked.map(|(j, _)| *j).or(first).unwrap_or(usize::MAX)
        };
        let mut order: Vec<(f64, usize, usize)> = (0..e.places.len())
            .map(|p| {
                let floor = owner(p);
                let top = input.floors.get(floor).map_or(input.elevation, |f| f.top);
                // One that fits between the walls has no use for what is under them.
                let own = kept.get(floor).copied().flatten();
                let under = own.and_then(|k| found.get(k)).is_none_or(|(_, e)| {
                    let mut places = e.places.iter();
                    match seat(e, floor) {
                        Some(p) => places.nth(p).is_some_and(|p| p.under),
                        None => places.any(|p| p.under),
                    }
                });
                (if under { top } else { f64::NEG_INFINITY }, floor, p)
            })
            .collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        let order: Vec<usize> = order.into_iter().map(|(.., p)| p).collect();
        filled.push(e.fills(&order));
    }

    let mut plan = LevelPlan {
        level: input.level,
        regions: Vec::new(),
        floors: Vec::new(),
        free_edges: Vec::new(),
        interior: Vec::new(),
    };
    if let (Some((_, e)), Some(fills)) = (found.get(main), filled.get(main)) {
        for (place, fill) in e.places.iter().zip(fills) {
            let paths = outlines(fill, &e.lines).into_iter();
            plan.regions.extend(paths.map(|p| PlanRegion {
                outline: Arc::new(p),
                bounded_by: place.bounded_by.clone(),
            }));
        }
    }
    let mut problems = Vec::new();
    for (f, share) in input.floors.iter().zip(shares) {
        let parts: Vec<Arc<Path2>> = match share {
            Some(Share::Written(p)) => vec![p],
            Some(Share::Places(i, own)) => {
                let (Some((_, e)), Some(fills)) = (found.get(i), filled.get(i)) else {
                    continue;
                };
                for (w, _) in e.covered.iter().filter(|(_, p)| own.contains(p)) {
                    if !plan.interior.contains(&(w.inst, w.part)) {
                        plan.interior.push((w.inst, w.part));
                    }
                }
                let pieces = own.iter().filter_map(|p| fills.get(*p)).flatten();
                let found = outlines(pieces, &e.lines);
                if found.is_empty() {
                    let why = NoOutline::Path(PathError::Vanished);
                    problems.push(FloorProblem { floor: f.inst, why });
                    continue;
                }
                found.into_iter().map(Arc::new).collect()
            }
            Some(Share::None(why)) => {
                problems.push(FloorProblem { floor: f.inst, why });
                continue;
            }
            None => continue,
        };
        let band = (f.top, f.top + PARAPET_HEIGHT);
        let free = free_edges(&parts, band, input.members, input.storeys);
        plan.free_edges.push((f.inst, free));
        plan.floors.extend(parts.into_iter().map(|p| (f.inst, p)));
    }
    let place =
        |(inst, seg): &(InstId, u32)| (input.members.iter().position(|m| m.inst == *inst), *seg);
    plan.interior.sort_by_key(place);
    LevelSolved { plan, problems }
}

/// The members that stop below a floor, and by how much, the closest first.
fn falling_short(input: &LevelInput, floor: &FloorOnLevel) -> Vec<(InstId, f64)> {
    let underside = floor.top - floor.thickness;
    let mut short: Vec<(InstId, f64)> = Vec::new();
    for m in input.members {
        if m.role != PlanRole::Encloses || m.base >= floor.top - TOL {
            continue;
        }
        let segs = m.segs.iter().map(Some);
        let whole = (!m.mass.is_empty()).then_some(None);
        let lowest = segs
            .chain(whole)
            .map(|s| nominal_top(m, s, input.storeys))
            .fold(f64::INFINITY, f64::min);
        if lowest < underside - TOL {
            short.push((m.inst, underside - lowest));
        }
    }
    short.sort_by(|a, b| a.1.total_cmp(&b.1));
    short
}

// ---- Free edges ----

/// An edge of an outline, of its contour or of a hole, with the ground on its left.
#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    /// its label, or `e` and its number; a label that several edges carry gives `west_1`, `west_2`
    pub name: Sym,
    pub a: V2,
    pub b: V2,
    pub hole: bool,
}

/// The edges of a floor's outlines in the order `EdgeRun.edge` counts them: each contour, then its holes.
pub fn edges(outlines: &[Arc<Path2>]) -> Vec<Edge> {
    let mut names: Vec<Option<Sym>> = Vec::new();
    let mut out: Vec<Edge> = Vec::new();
    for path in outlines {
        let labels = path.labels.iter().cloned().chain(std::iter::repeat(None));
        let contour = sides(&path.pts).zip(labels).map(|(e, l)| (e, l, false));
        let holes = path.holes.iter().flat_map(|h| sides(h));
        for ((a, b), label, hole) in contour.chain(holes.map(|e| (e, None, true))) {
            let name = label.unwrap_or_else(|| format!("e{}", out.len()).into());
            names.push(Some(name.clone()));
            out.push(Edge { name, a, b, hole });
        }
    }
    let in_order: Vec<f64> = (0..names.len()).map(|i| i as f64).collect();
    number(&mut names, &in_order);
    for (e, name) in out.iter_mut().zip(names.into_iter().flatten()) {
        e.name = name;
    }
    out
}

/// The parts of some outlines that no enclosing member stands on or passes within `T_SNAP` of, on either side, at some
/// height of `band`: for a parapet, from the floor it stands on to its top. The edges are those of [`edges`]. A run has the
/// name of its edge; of an edge that is left in several parts, `west_1`, `west_2` along it.
pub fn free_edges(
    outlines: &[Arc<Path2>],
    band: (f64, f64),
    members: &[PlanMember],
    storeys: &[f64],
) -> Vec<EdgeRun> {
    let standing = walls(members, |m, seg| {
        m.role == PlanRole::Encloses && overlap((m.base, nominal_top(m, seg, storeys)), band)
    });
    let rings: Vec<&Vec<V2>> = standing.iter().flat_map(|w| &w.rings).collect();
    let mut runs: Vec<EdgeRun> = Vec::new();
    let all = edges(outlines);
    for (edge, Edge { name, a, b, .. }) in (0u32..).zip(&all) {
        let (a, b) = (*a, *b);
        let Some(d) = (b - a).normalized() else {
            continue;
        };
        let reach = T_SNAP + T_IN;
        let mut taken: Vec<Span> = rings
            .iter()
            .filter_map(|r| {
                let near = clip(r, |p| reach - d.cross(p - a));
                let near = clip(&near, |p| reach + d.cross(p - a));
                reach_of(&near, |p| d.dot(p - a))
            })
            .collect();
        // Two parts of one floor may lie against one another.
        let against = all.iter().filter(|e| (e.b - e.a).dot(d) < 0.0);
        taken.extend(against.filter_map(|e| shared((a, b), (e.a, e.b), T_IN)));
        let free = less((0.0, (b - a).length()), &taken);
        let wide = free.into_iter().filter(|(lo, hi)| hi - lo > T_SNAP);
        runs.extend(wide.map(|(from, to)| EdgeRun {
            edge,
            from,
            to,
            name: name.clone(),
        }));
    }
    let mut names: Vec<Option<Sym>> = runs.iter().map(|r| Some(r.name.clone())).collect();
    let in_order: Vec<f64> = (0..names.len()).map(|i| i as f64).collect();
    number(&mut names, &in_order);
    for (r, name) in runs.iter_mut().zip(names.into_iter().flatten()) {
        r.name = name;
    }
    runs
}

// ---- Rooms ----

/// The walls and lines that close the rooms of a level.
struct Closed {
    walls: Vec<Wall>,
    lines: Vec<(V2, V2)>,
}

fn closing(input: &RoomInput) -> Closed {
    let (low, high) = (input.elevation + ROOM_BAND.0, input.elevation + ROOM_BAND.1);
    let mut all = walls(input.members, |m, seg| {
        m.role != PlanRole::None
            && overlap((m.base, nominal_top(m, seg, input.storeys)), (low, high))
    });
    for w in &mut all {
        let holes = holes(w, input.openings, |o| {
            o.bottom <= low + TOL && o.top.is_none_or(|t| t > low + MIN_FEATURE)
        });
        pierce(w, &holes);
    }
    for o in input.obstacles {
        if overlap((o.base, o.top), (low, high)) {
            let pieces = (0u32..).zip(flat(&o.plan));
            all.extend(pieces.filter_map(|(i, p)| Wall::of_piece(o.inst, i, &p)));
        }
    }
    let mut lines = Vec::new();
    for b in input.boundaries {
        let count = b.path.pts.len().saturating_sub(usize::from(!b.path.closed));
        for (i, (p, q)) in sides(&b.path.pts).take(count).enumerate() {
            let Some(d) = (q - p).normalized() else {
                continue;
            };
            // The ends reach what is within `T_SNAP` of them, as the end of a wall does.
            let on = |is_end: bool| {
                d * if is_end && !b.path.closed {
                    T_SNAP
                } else {
                    0.0
                }
            };
            lines.push((p - on(i == 0), q + on(i + 1 == count)));
        }
    }
    Closed { walls: all, lines }
}

impl Closed {
    fn rings(&self) -> impl Iterator<Item = &Vec<V2>> {
        self.walls.iter().flat_map(|w| &w.rings)
    }

    /// Everything that closes, as nodes for the search for leaks.
    fn web(&self, widest: f64) -> Web {
        let lines = self.lines.iter().map(|(p, q)| vec![*p, *q]);
        Web::new(self.rings().cloned().chain(lines).collect(), widest)
    }

    fn field(&self) -> Option<Field> {
        let ends: Vec<Vec<V2>> = self.lines.iter().map(|(p, q)| vec![*p, *q]).collect();
        let frame = frame_of(self.rings().chain(&ends))?;
        Some(Field::new(frame, self.rings(), &self.lines))
    }
}

/// The rooms of a level (4.7, 13.6), in canonical order, and after them the places that would be rooms but for a gap of
/// less than 3 m, each with that gap as its `leak`: a yard between two wings is one too. Only a piece without a leak is a
/// room.
pub fn rooms(input: &RoomInput) -> Rooms {
    let closed = closing(input);
    let mut out = Rooms {
        level: input.level,
        pieces: Vec::new(),
    };
    let Some(field) = closed.field() else {
        return out;
    };
    let mut lines = faces(&closed.walls);
    lines.extend(closed.lines.iter().flat_map(|l| sides_of(*l)));
    let piece = |field: &Field, lines: &[Face], group: usize, leak: Option<(V2, V2)>| {
        let own: Vec<&Vec<V2>> = field.of(group).collect();
        let edges: Vec<(V2, V2)> = own.iter().flat_map(|p| sides(p)).collect();
        let along = |e: (V2, V2)| {
            let mut spans = edges.iter().filter_map(|f| shared(e, *f, T_IN));
            spans.any(|(lo, hi)| hi - lo > MIN_FEATURE)
        };
        let mut bounded_by: Vec<InstId> = Vec::new();
        let round = closed.walls.iter();
        let round = round.filter(|w| w.rings.iter().flat_map(|r| sides(r)).any(along));
        for inst in round.map(|w| w.inst).chain(
            input
                .boundaries
                .iter()
                .filter(|b| sides(&b.path.pts).any(along))
                .map(|b| b.inst),
        ) {
            if !bounded_by.contains(&inst) {
                bounded_by.push(inst);
            }
        }
        let paths = outlines(own.iter().copied(), lines).into_iter();
        paths
            .map(|p| RoomPiece {
                outline: Arc::new(p),
                leak,
                bounded_by: bounded_by.clone(),
            })
            .collect::<Vec<RoomPiece>>()
    };
    let mut rooms: Vec<RoomPiece> = field
        .enclosed()
        .into_iter()
        .flat_map(|g| piece(&field, &lines, g, None))
        .collect();
    in_order(&mut rooms);

    // The places that leak. Every piece of the outside is asked what gap would close it in.
    let web = closed.web(WIDEST_LEAK);
    let mut gaps: Vec<(V2, V2)> = Vec::new();
    for (p, g) in field.pieces.iter().zip(&field.group) {
        if field.is_outside(*g) {
            for gap in web.gaps_round(strips::middle(p)) {
                if !gaps.iter().any(|h| leak::same(h, &gap)) {
                    gaps.push(gap);
                }
            }
        }
    }
    let with = |gaps: &[(V2, V2)]| {
        let lines: Vec<(V2, V2)> = closed.lines.iter().chain(gaps).copied().collect();
        field.with_lines(&lines)
    };
    // The groups on the two sides of a gap that has been closed.
    let on_sides = |shut: &Field, (p, q): (V2, V2)| -> Vec<usize> {
        let sides = [(p, q), (q, p)].into_iter();
        let mut on: Vec<usize> = sides
            .flat_map(|e| shut.touching(e))
            .filter(|((lo, hi), _)| hi - lo > MIN_FEATURE)
            .map(|(_, g)| g)
            .collect();
        on.sort_unstable();
        on.dedup();
        on
    };
    let mut leaking: Vec<RoomPiece> = Vec::new();
    if !gaps.is_empty() {
        // A gap between two such places divides one.
        let shut = with(&gaps);
        gaps.retain(|g| on_sides(&shut, *g).iter().any(|g| shut.is_outside(*g)));
        let shut = with(&gaps);
        lines.extend(gaps.iter().flat_map(|l| sides_of(*l)));
        for g in shut.enclosed() {
            let widest = gaps
                .iter()
                .filter(|gap| on_sides(&shut, **gap).contains(&g))
                .copied()
                .reduce(|a, b| {
                    if (b.1 - b.0).length() > (a.1 - a.0).length() {
                        b
                    } else {
                        a
                    }
                });
            // The rooms proper are enclosed by no gap.
            if let Some(gap) = widest {
                leaking.extend(piece(&shut, &lines, g, Some(gap)));
            }
        }
    }
    in_order(&mut leaking);
    out.pieces = rooms;
    out.pieces.extend(leaking);
    out
}

fn in_order(rooms: &mut [RoomPiece]) {
    let mm = |v: f64| libm::round(v * 1000.0) as i64;
    rooms.sort_by_key(|r| r.outline.pts.first().map(|p| (mm(p.y), mm(p.x))));
}

/// What a seed point is in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SeedIn {
    /// the room with this index in `Rooms.pieces`
    Room(usize),
    /// the footprint of a wall or an obstacle
    Wall(InstId),
    /// `E-SPACE-OPEN`: the outside, which comes in through this gap. None when nothing goes round the point
    Outside(Option<(V2, V2)>),
}

/// What a `space` with this seed is (13.6): of the gaps in the walls round it, the nearest to the seed is named.
pub fn room_at(input: &RoomInput, rooms: &Rooms, seed: V2) -> SeedIn {
    let closed = closing(input);
    let mut round = closed.walls.iter();
    if let Some(w) = round.find(|w| w.rings.iter().any(|r| strips::holds(r, seed, -T_IN))) {
        return SeedIn::Wall(w.inst);
    }
    let room = rooms.pieces.iter().position(|p| {
        p.leak.is_none() && Region2::from_path(&p.outline).is_ok_and(|r| r.contains(seed))
    });
    match room {
        Some(i) => SeedIn::Room(i),
        None => SeedIn::Outside(closed.web(f64::INFINITY).gaps_round(seed).first().copied()),
    }
}

/// The net area of a room (13.6): its outline less its holes, the wells and floor holes in it, and the footprints of blocks
/// that the room itself placed (4.7). Where two of these overlap they count once.
pub fn net_area(room: &Path2, out: &[Region2]) -> Result<f64, PathError> {
    let whole = Region2::from_path(room)?;
    let left = out.iter().fold(whole, |left, r| left.subtract(r));
    Ok(left.area())
}

/// `E-SPACE-OPEN`, with the gap.
pub fn open_space(space: InstId, name: &str, gap: Option<(V2, V2)>) -> Diag {
    let message = match gap {
        Some((a, b)) => format!(
            "`{name}` is open to the outside through a gap of {}",
            gap_text(a, b)
        ),
        None => format!("nothing encloses `{name}`"),
    };
    let notes = [
        "close it with a wall, or with a `boundary` where the plan is open",
        "or state the space's `outline:`",
    ];
    Diag {
        code: codes::E_SPACE_OPEN,
        severity: Severity::Error,
        subject: Some(space),
        at: None,
        message,
        notes: notes.iter().map(|n| (None, n.to_string())).collect(),
        fixes: Vec::new(),
    }
}
