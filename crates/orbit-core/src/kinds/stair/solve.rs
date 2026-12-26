//! Work package: Stair. Implements the riser and going solver (7.3), and fitting and pinning (7.6).
//!
//! Everything here is a pure function of numbers: no engine and no kernel. The stair's `layout` reads its parameters,
//! calls [`solve`], and builds zones, solids and railings from the [`Solution`].
//!
//! Coordinates are plan coordinates in the stair's own frame (4.2, 7.1): the origin is the centre of the first riser,
//! +y is the direction of travel at the foot, +x is to the right of it. Elevations are absolute.

use crate::diag::{codes, Diag, Severity};
use crate::ids::Sym;
use crate::kinds::Catalog;
use crate::num::{from_lattice, to_lattice, Rect2, MIN_FEATURE, TOL, T_IN, V2, WORLD_MAX};
use crate::rules::{headroom, Cmp, Measure, RuleDef};
use crate::units::{
    message_metres, message_millimetres, LengthFormat, SlopeFormat, UnitPolicy, UnitSystem,
};

/// Adds what this file defines to the catalogue (15.2). Nothing yet.
pub fn register(cat: &mut Catalog) {}

// ---- Constants of section 7 ----

/// The comfort relation `2R + G` (7.2): its target and its band.
pub const COMFORT_TARGET: f64 = 0.630;
pub const COMFORT_BAND: (f64, f64) = (0.600, 0.640);
/// The largest going the search chooses (7.3 step 2).
pub const GOING_CAP: f64 = 0.355;
/// The strip on each side of a stair that holds its structure and railing (7.1).
pub const SIDE_MARGIN: f64 = 0.060;
/// The default gap between the flights of a U (7.6).
pub const DEFAULT_GAP: f64 = 0.100;
/// The default overhang of a tread in front of the riser below it (7.4). A solid stair has none.
pub const DEFAULT_NOSING: f64 = 0.025;
/// The least riser the search considers under a profile that states none (`irc`): 4 in, the `ibc` minimum. Without a
/// bound no rise would ever be too short for a stair, and 7.10 case 20 says 150 mm is.
pub const LEAST_RISER: f64 = 0.1016;
/// The deepest nosing. It is well inside the side margin, which a landing keeps clear of the walking line along its edges:
/// what is left there between the two is the last piece of the landing's zone (7.5).
pub const MAX_NOSING: f64 = 0.050;
/// How many riser counts the search considers (7.3 step 1).
const CANDIDATES: u32 = 6;
/// More risers than any stair has: a bound on what a pinned `riser_count` can make the solver allocate.
const MAX_RISERS: u32 = 1000;
/// What the solver allows itself beyond a limit. The checker allows `TOL` (7.2); the solver keeps half of it back for
/// the snapping of the built stair, so nothing it chooses can measure as a failure.
const SLACK: f64 = T_IN;

// ---- Rule profiles (7.2) ----

/// The limits one stair is solved under, in metres, read from the rule registry.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub name: Sym,
    /// Whether the stair owes the rules of the profile. False for `none`, which keeps the numbers of `irc` for the
    /// solver, the automatic tread thickness and the well.
    pub owed: bool,
    pub riser_max: f64,
    pub riser_min: Option<f64>,
    pub riser_spread: f64,
    pub going_min: f64,
    pub width_min: f64,
    pub flight_max: f64,
    pub landing_min: f64,
    pub handrail: (f64, f64),
    pub guard_min: f64,
    /// `stair.gap.max`, if the profile has it.
    pub gap_max: Option<f64>,
    pub headroom: f64,
    /// The preferred riser of the search key (7.2).
    pub riser_preferred: f64,
}

impl Profile {
    /// The profile `name` for a stair of this shape. None when the registry lacks a limit the solver needs, which is
    /// so for an unknown profile.
    pub fn from_rules(rules: &[RuleDef], name: &str, shape: Shape) -> Option<Profile> {
        let owed = name != "none";
        let source = if owed { name } else { "irc" };
        // Were two rows to match, the stricter one would govern.
        let limit = |measure: Measure, cmp: Cmp| {
            rules
                .iter()
                .filter(|r| {
                    &*r.profile == source
                        && &*r.class == "stair"
                        && r.measure == measure
                        && r.cmp == cmp
                        && r.when
                            .iter()
                            .all(|(k, v)| &**k == "shape" && &**v == shape.word())
                })
                .map(|r| r.limit.metres())
                .reduce(|a, b| match cmp {
                    Cmp::AtMost => a.min(b),
                    Cmp::AtLeast => a.max(b),
                })
        };
        Some(Profile {
            name: name.into(),
            owed,
            riser_max: limit(Measure::RiserMax, Cmp::AtMost)?,
            riser_min: limit(Measure::RiserMin, Cmp::AtLeast),
            riser_spread: limit(Measure::RiserSpread, Cmp::AtMost)?,
            going_min: limit(Measure::GoingMin, Cmp::AtLeast)?,
            width_min: limit(Measure::StairWidth, Cmp::AtLeast)?,
            flight_max: limit(Measure::FlightRise, Cmp::AtMost)?,
            landing_min: limit(Measure::LandingDepth, Cmp::AtLeast)?,
            handrail: (
                limit(Measure::HandrailHeight, Cmp::AtLeast)?,
                limit(Measure::HandrailHeight, Cmp::AtMost)?,
            ),
            guard_min: limit(Measure::GuardHeight, Cmp::AtLeast)?,
            gap_max: limit(Measure::Gap, Cmp::AtMost),
            headroom: headroom(source, shape.word()).metres(),
            riser_preferred: if source == "ibc" { 0.165 } else { 0.180 },
        })
    }

    /// `width: auto` (7.1): the larger of the module's default (1.0 m; 36 in) and the profile's minimum.
    pub fn auto_width(&self, module: UnitSystem) -> f64 {
        let default = match module {
            UnitSystem::Metric => 1.0,
            UnitSystem::Imperial => 0.9144,
        };
        self.width_min.max(default)
    }

    /// `tread_thickness: auto` (7.4): 50 mm, or on an open-riser stair whose profile limits the gap, whatever leaves an
    /// opening of 100 mm under each tread.
    pub fn auto_tread_thickness(&self, riser: f64, open_risers: bool) -> f64 {
        if open_risers && self.gap_max.is_some() {
            (riser - 0.100).max(0.050)
        } else {
            0.050
        }
    }

    fn least_riser(&self) -> f64 {
        self.riser_min.unwrap_or(LEAST_RISER)
    }
}

// ---- What is asked ----

/// The shapes this solver lays out. A spiral has a solver of its own (7.8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Straight,
    L,
    U,
}

impl Shape {
    pub const ALL: [Shape; 3] = [Shape::Straight, Shape::L, Shape::U];

    pub fn word(self) -> &'static str {
        match self {
            Shape::Straight => "straight",
            Shape::L => "l",
            Shape::U => "u",
        }
    }

    /// Every flight has at least two risers: one riser is a step (7.3).
    fn least_risers(self) -> u32 {
        match self {
            Shape::Straight => 2,
            Shape::L | Shape::U => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Left,
    Right,
}

impl Turn {
    /// The own x direction the stair turns toward.
    pub fn sign(self) -> f64 {
        match self {
            Turn::Left => -1.0,
            Turn::Right => 1.0,
        }
    }
}

/// `within R` (7.6): the rectangle the stair must fit, seen along `facing`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    /// across the direction flight 1 climbs
    pub width: f64,
    /// along it
    pub depth: f64,
    /// It comes from a room's outline, so the approach at the foot must fit in it too.
    pub room: bool,
}

/// `pin:` what `at` locates (7.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    Foot,
    Top,
}

/// What the solver is given. A field that is None is left to the solver.
#[derive(Clone, Debug, PartialEq)]
pub struct StairSpec {
    // two elevations; the stair climbs from the lower to the higher
    pub from: f64,
    pub to: f64,
    pub module: UnitSystem,
    /// how lengths are written in messages; it changes no dimension (4.8)
    pub units: UnitPolicy,
    pub shape: Shape,
    pub turn: Turn,
    pub width: Option<f64>,
    /// between the flights of a U
    pub gap: f64,
    /// `ν`, at most `MAX_NOSING`
    pub nosing: f64,
    pub riser_count: Option<u32>,
    pub riser_height: Option<f64>,
    pub going: Option<f64>,
    /// the exact plan length ([`Solution::plan_length`])
    pub run: Option<f64>,
    /// an upper bound on the plan length
    pub max_run: Option<f64>,
    /// the risers of flight 1; a straight stair has no landing and ignores it
    pub landing_after: Option<u32>,
    pub within: Option<Region>,
}

impl StairSpec {
    /// A straight metric stair between two elevations with nothing pinned.
    pub fn new(from: f64, to: f64) -> StairSpec {
        StairSpec {
            from,
            to,
            module: UnitSystem::Metric,
            units: METRIC_UNITS,
            shape: Shape::Straight,
            turn: Turn::Left,
            width: None,
            gap: DEFAULT_GAP,
            nosing: DEFAULT_NOSING,
            riser_count: None,
            riser_height: None,
            going: None,
            run: None,
            max_run: None,
            landing_after: None,
            within: None,
        }
    }
}

// ---- What is found ----

/// One way to divide the rise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub risers: u32,
    pub riser: f64,
    pub going: f64,
    /// risers of flight 1: all of them on a straight stair
    pub first_flight: u32,
    pub plan_length: f64,
    /// `2R + G` is inside the comfort band
    pub comfortable: bool,
}

/// A line in the vertical plane of a flight: its elevation at `s = 0` and its rise over run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Incline {
    pub z: f64,
    pub slope: f64,
}

impl Incline {
    pub fn level(z: f64) -> Incline {
        Incline { z, slope: 0.0 }
    }

    pub fn at(&self, s: f64) -> f64 {
        self.z + self.slope * s
    }

    /// Where the line has the elevation `z`. Not finite on a level line.
    pub fn reaches(&self, z: f64) -> f64 {
        (z - self.z) / self.slope
    }

    pub fn raised(&self, by: f64) -> Incline {
        Incline {
            z: self.z + by,
            slope: self.slope,
        }
    }
}

/// One flight, in the own frame. Its walking surfaces are `Solution::elevations[first..=first + risers]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flight {
    /// the walking surface it starts from
    pub first: u32,
    pub risers: u32,
    /// the centre of the face of its first riser: `s = 0`, `w = 0`
    pub origin: V2,
    /// the unit direction of travel going up
    pub dir: V2,
    /// `s` at the arrival edge
    pub run: f64,
}

impl Flight {
    /// The point at `s` along the flight and `w` to the right of its centre line.
    pub fn at(&self, s: f64, w: f64) -> V2 {
        self.origin + self.dir * s - self.dir.perp() * w
    }

    /// The treads of the flight as step numbers of the stair, first and count (`tread[i]`, 7.4). The riser that arrives
    /// on a landing or a floor has no tread.
    pub fn treads(&self) -> (u32, u32) {
        (self.first + 1, self.risers.saturating_sub(1))
    }
}

/// The landing of an L or a U, in the own frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landing {
    /// its walking surface: also the risers of flight 1
    pub surface: u32,
    pub rect: Rect2,
}

/// Where the stair went in the rectangle it was fitted to (7.6).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// The own origin, from the rectangle's near left corner seen along `facing`: x across, y along.
    pub foot: V2,
    /// How far the first riser of the longer flight stands in from the near edge, or from the reserved approach. At the
    /// foot of flight 1 it is never less than the nosing, which is part of the stair and lies in front of that riser.
    pub slack: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Solution {
    pub shape: Shape,
    pub turn: Turn,
    pub rise: f64,
    pub risers: u32,
    pub riser: f64,
    pub going: f64,
    /// the overall width `W`
    pub width: f64,
    pub clear_width: f64,
    pub gap: f64,
    pub nosing: f64,
    /// The depth of the approach zones (7.5): the width, and at least the profile's landing minimum.
    pub approach: f64,
    /// the goings of every flight together
    pub run: f64,
    /// The extent of the longer flight along its direction, landing included: what `max_run` bounds. On a straight stair
    /// it equals `run`.
    pub plan_length: f64,
    /// `z_0` to `z_n`, on the lattice
    pub elevations: Vec<f64>,
    pub flights: Vec<Flight>,
    pub landing: Option<Landing>,
    pub fit: Option<Fit>,
    pub comfortable: bool,
    /// of the spec: how lengths are written in messages about this stair
    pub units: UnitPolicy,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Solved {
    pub solution: Solution,
    /// every candidate that fits, best first; the first is the solution
    pub ranked: Vec<Candidate>,
}

/// A rule of the profile the stair will be refuted by. Only what the author pinned can cause one.
#[derive(Clone, Debug, PartialEq)]
pub struct Breach {
    pub rule: &'static str,
    pub measured: f64,
    pub limit: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightNo {
    First,
    Second,
}

/// Why there is no stair, with the numbers.
#[derive(Clone, Debug, PartialEq)]
pub enum Cause {
    /// a parameter with a value no stair can have
    Input(&'static str),
    /// even the fewest risers a stair of this shape has would be lower than the least riser
    TooShort {
        rise: f64,
        risers: u32,
        least_riser: f64,
    },
    /// a flight would climb more than the profile allows between landings
    FlightRise { rise: f64, limit: f64 },
    /// the space is too narrow for the flights
    Width { needed: f64, available: f64 },
    /// A flight is longer, at the least going, than the space leaves for it. `available` is the whole dimension of the
    /// space, which must also hold `landing`, `approach` and the `nosing` in front of the first riser.
    Length {
        flight: FlightNo,
        needed: f64,
        landing: f64,
        approach: f64,
        nosing: f64,
        available: f64,
    },
    /// the rise is not a whole number of risers of the height asked for; the counts on either side of it
    RiserHeight { asked: f64, near: Vec<(u32, f64)> },
    /// no going in range gives the plan length asked for
    Run { asked: f64, nearest: f64 },
}

/// The stair cannot be solved: a diagnostic that has no block yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub code: &'static str,
    pub cause: Cause,
    pub message: String,
    /// Changes that would help. Every one that names a parameter or a size has been tried and gives a stair.
    pub options: Vec<String>,
}

impl Refusal {
    /// The diagnostic of 2.8. The caller adds the subject and the location.
    pub fn into_diag(self) -> Diag {
        let mut message = self.message;
        if !self.options.is_empty() {
            message.push_str("; options: ");
            message.push_str(&self.options.join(", or "));
        }
        diag(self.code, Severity::Error, message)
    }
}

pub(super) fn diag(code: &'static str, severity: Severity, message: String) -> Diag {
    Diag {
        code,
        severity,
        subject: None,
        at: None,
        message,
        notes: Vec::new(),
        fixes: Vec::new(),
    }
}

// ---- The search ----

/// Solves a stair (7.3, 7.6): the chosen solution with every candidate ranked, or a refusal with the numbers and the
/// changes that would help.
pub fn solve(spec: &StairSpec, profile: &Profile) -> Result<Solved, Refusal> {
    let mut spec = spec.clone();
    // Two lines this close are one line in plan (5.2), and the floor between two flights would be no more than a film.
    if (0.0..=T_IN).contains(&spec.gap) {
        spec.gap = 0.0;
    }
    search(&spec, profile).map_err(|cause| refuse(&spec, profile, cause))
}

/// Why one division of the rise was rejected.
enum Reject {
    FlightRise(f64),
    /// how much is missing, and the cause
    Length(f64, Cause),
    Run(f64),
}

/// The dimensions that do not depend on the riser count.
struct Sizes {
    width: f64,
    approach: f64,
    /// along each flight: the depth of the landing it shares, or 0
    landing: f64,
}

fn search(spec: &StairSpec, profile: &Profile) -> Result<Solved, Cause> {
    check_input(spec)?;
    let rise = (spec.to - spec.from).abs();
    let counts = riser_counts(spec, profile, rise)?;
    let sizes = sizes(spec, profile)?;

    let mut ranked = Vec::new();
    let mut rejects = Vec::new();
    for n in counts {
        match divide(spec, profile, &sizes, rise, n) {
            Ok(c) => ranked.push(c),
            Err(r) => rejects.push(r),
        }
    }
    ranked.sort_by_key(|c| key(c, profile));
    match ranked.first() {
        Some(best) => Ok(Solved {
            solution: lay_out(spec, &sizes, rise, best),
            ranked,
        }),
        None => Err(summarise(spec, profile, rise, rejects)),
    }
}

/// The key of 7.3 step 4. The distance is in whole nanometres, so that two risers equally far from the preferred one
/// tie, and the lower count wins, whatever the rounding of the two divisions.
fn key(c: &Candidate, profile: &Profile) -> (bool, i64, u32) {
    let off = (c.riser - profile.riser_preferred).abs();
    (!c.comfortable, (off * 1e9).round() as i64, c.risers)
}

fn check_input(spec: &StairSpec) -> Result<(), Cause> {
    let elevation = |z: f64| z.is_finite() && z.abs() <= WORLD_MAX;
    if !elevation(spec.from) {
        return Err(Cause::Input("from"));
    }
    if !elevation(spec.to) {
        return Err(Cause::Input("to"));
    }
    let length = |v: Option<f64>, least: f64| v.is_none_or(|v| v >= least && v <= WORLD_MAX);
    let region = spec.within;
    for (name, ok) in [
        ("width", length(spec.width, 2.0 * SIDE_MARGIN + MIN_FEATURE)),
        ("gap", length(Some(spec.gap), 0.0)),
        (
            "nosing",
            spec.nosing >= 0.0 && spec.nosing <= MAX_NOSING + SLACK,
        ),
        ("riser_height", length(spec.riser_height, MIN_FEATURE)),
        ("going", length(spec.going, MIN_FEATURE)),
        ("run", length(spec.run, MIN_FEATURE)),
        ("max_run", length(spec.max_run, 0.0)),
        (
            "within",
            length(region.map(|r| r.width), 0.0) && length(region.map(|r| r.depth), 0.0),
        ),
    ] {
        if !ok {
            return Err(Cause::Input(name));
        }
    }
    Ok(())
}

/// The riser counts to consider (7.3 step 1), or the pinned one.
fn riser_counts(spec: &StairSpec, profile: &Profile, rise: f64) -> Result<Vec<u32>, Cause> {
    let fewest = spec.shape.least_risers();
    // Neither a stair nor a step can be built with a riser no solid may have (5.2).
    let possible = |n: u32| n >= fewest && n <= MAX_RISERS && rise / f64::from(n) >= MIN_FEATURE;
    if let Some(n) = spec.riser_count {
        if !possible(n) {
            return Err(Cause::Input("riser_count"));
        }
        if let Some(asked) = spec.riser_height {
            let riser = rise / f64::from(n);
            if (riser - asked).abs() > TOL {
                return Err(Cause::RiserHeight {
                    asked,
                    near: vec![(n, riser)],
                });
            }
        }
        return Ok(vec![n]);
    }
    if let Some(asked) = spec.riser_height {
        let below = (rise / asked).floor();
        let near: Vec<(u32, f64)> = [below, below + 1.0]
            .into_iter()
            .filter(|n| *n <= f64::from(MAX_RISERS))
            .map(|n| n as u32)
            .filter(|n| possible(*n))
            .map(|n| (n, rise / f64::from(n)))
            .collect();
        let exact = near.iter().find(|(_, r)| (r - asked).abs() <= TOL);
        return match exact {
            Some((n, _)) => Ok(vec![*n]),
            None if near.is_empty() => Err(Cause::Input("riser_height")),
            None => Err(Cause::RiserHeight { asked, near }),
        };
    }
    let least_riser = profile.least_riser();
    let first = (rise / (profile.riser_max + SLACK)).ceil() as u32;
    let first = first.max(fewest);
    let counts: Vec<u32> = (first..first.saturating_add(CANDIDATES))
        .filter(|n| rise / f64::from(*n) >= least_riser - SLACK)
        .collect();
    if counts.is_empty() {
        return Err(Cause::TooShort {
            rise,
            risers: fewest,
            least_riser,
        });
    }
    Ok(counts)
}

fn sizes(spec: &StairSpec, profile: &Profile) -> Result<Sizes, Cause> {
    let auto = profile.auto_width(spec.module);
    let width = match (spec.width, spec.within, spec.shape) {
        (Some(w), _, _) => w,
        (None, Some(r), Shape::U) => {
            let width = (r.width - spec.gap) / 2.0;
            if width < profile.width_min - SLACK {
                return Err(Cause::Width {
                    needed: 2.0 * profile.width_min + spec.gap,
                    available: r.width,
                });
            }
            width
        }
        _ => auto,
    };
    let across = across(spec, width);
    if let Some(r) = spec.within {
        if across > r.width + SLACK {
            return Err(Cause::Width {
                needed: across,
                available: r.width,
            });
        }
    }
    Ok(Sizes {
        width,
        approach: width.max(profile.landing_min),
        landing: match spec.shape {
            Shape::Straight => 0.0,
            Shape::L | Shape::U => width,
        },
    })
}

/// The extent of the stair across `facing`, the second leg of an L left out.
fn across(spec: &StairSpec, width: f64) -> f64 {
    match spec.shape {
        Shape::Straight | Shape::L => width,
        Shape::U => 2.0 * width + spec.gap,
    }
}

/// `rise` in `n` risers: the going and the split (7.3 steps 2 and 3, 7.6). The split is the default one when that fits,
/// and otherwise the nearest to it that does; an L in a narrow space has legs of different lengths.
fn divide(
    spec: &StairSpec,
    profile: &Profile,
    sizes: &Sizes,
    rise: f64,
    n: u32,
) -> Result<Candidate, Reject> {
    let half = n.div_ceil(2);
    let splits: Vec<u32> = match (spec.shape, spec.landing_after) {
        (Shape::Straight, _) => vec![n],
        (_, Some(n1)) => vec![n1],
        (Shape::U, None) => vec![half],
        (Shape::L, None) => {
            let mut all: Vec<u32> = (2..=n.saturating_sub(2)).collect();
            all.sort_by_key(|n1| (n1.abs_diff(half), std::cmp::Reverse(*n1)));
            all
        }
    };
    let mut worst: Option<Reject> = None;
    for n1 in splits {
        match try_split(spec, profile, sizes, rise, n, n1) {
            Ok(c) => return Ok(c),
            Err(r) => {
                worst = Some(match worst {
                    Some(w) => nearer(spec, w, r),
                    None => r,
                })
            }
        }
    }
    Err(worst.unwrap_or(Reject::Length(f64::INFINITY, Cause::Input("landing_after"))))
}

fn try_split(
    spec: &StairSpec,
    profile: &Profile,
    sizes: &Sizes,
    rise: f64,
    n: u32,
    n1: u32,
) -> Result<Candidate, Reject> {
    let n2 = n.saturating_sub(n1);
    if spec.shape != Shape::Straight && (n1 < 2 || n2 < 2) {
        return Err(Reject::Length(f64::INFINITY, Cause::Input("landing_after")));
    }
    let riser = rise / f64::from(n);
    let longest = n1.max(n2);
    let counted = spec.riser_count.is_some();
    // A pinned count overrides the search, and the proof reports the flight (7.10 case 15).
    let flight_rise = riser * f64::from(longest);
    if !counted && flight_rise > profile.flight_max + SLACK {
        return Err(Reject::FlightRise(flight_rise));
    }

    // The least going. A stated one is the author's, and so is the one that follows from a count and a run.
    let goings = f64::from(longest.saturating_sub(1));
    let from_run = spec.run.map(|run| (run - sizes.landing) / goings);
    let least = match (spec.going, from_run) {
        (Some(g), _) => g,
        (None, Some(g)) if counted && g >= MIN_FEATURE => g,
        _ => profile.going_min,
    };

    // The room for each flight, and so the largest going.
    let mut cap = f64::INFINITY;
    let mut short: Option<(f64, Cause)> = None;
    for (flight, risers) in [(FlightNo::First, n1), (FlightNo::Second, n2)] {
        let goings = f64::from(risers.saturating_sub(1));
        if risers < 2 {
            continue;
        }
        for (available, approach, nosing) in rooms(spec, sizes, flight) {
            let room = available - sizes.landing - approach - nosing;
            let needed = goings * least;
            if needed > room + SLACK {
                let missing = needed - room;
                if short.as_ref().is_none_or(|(m, _)| missing > *m) {
                    let cause = Cause::Length {
                        flight,
                        needed,
                        landing: sizes.landing,
                        approach,
                        nosing,
                        available,
                    };
                    short = Some((missing, cause));
                }
            }
            cap = cap.min(room / goings);
        }
    }
    if let Some((missing, cause)) = short {
        return Err(Reject::Length(missing, cause));
    }

    let going = match (spec.going, from_run) {
        (going, Some(g)) => {
            let (low, high) = match going {
                Some(stated) => (stated, stated),
                None if counted && g >= MIN_FEATURE => (g, g),
                None => (profile.going_min, GOING_CAP.max(profile.going_min).min(cap)),
            };
            let nearest = g.max(low).min(high);
            if (nearest - g).abs() * goings > SLACK {
                return Err(Reject::Run(goings * nearest + sizes.landing));
            }
            going.unwrap_or(g)
        }
        (Some(g), None) => g,
        // The cap is applied last: within `SLACK` it may be less than the minimum, and the stair must fit.
        (None, None) => (COMFORT_TARGET - 2.0 * riser)
            .min(GOING_CAP)
            .max(profile.going_min)
            .min(cap),
    };
    let comfort = 2.0 * riser + going;
    Ok(Candidate {
        risers: n,
        riser,
        going,
        first_flight: n1,
        plan_length: goings * going + sizes.landing,
        comfortable: comfort >= COMFORT_BAND.0 - SLACK && comfort <= COMFORT_BAND.1 + SLACK,
    })
}

/// The dimensions a flight must fit in, landing included, each with the approach and the nosing reserved in it. The
/// approach of a U is the same for both flights: the one at the foot is beside the arrival edge. The nosing is that of
/// the first tread: flight 2 has its own over the landing, and an arrival edge has none.
fn rooms(spec: &StairSpec, sizes: &Sizes, flight: FlightNo) -> Vec<(f64, f64, f64)> {
    let mut out = Vec::new();
    if let Some(r) = spec.within {
        let approach = if r.room { sizes.approach } else { 0.0 };
        out.push(match (spec.shape, flight) {
            (_, FlightNo::First) => (r.depth, approach, spec.nosing),
            (Shape::L, FlightNo::Second) => (r.width, 0.0, 0.0),
            _ => (r.depth, approach, 0.0),
        });
    }
    out.extend(spec.max_run.map(|m| (m, 0.0, 0.0)));
    out
}

/// The rejection that is closer to being a stair: the one worth telling the author about.
fn nearer(spec: &StairSpec, a: Reject, b: Reject) -> Reject {
    let rank = |r: &Reject| match r {
        Reject::Run(nearest) => (0, (nearest - spec.run.unwrap_or(*nearest)).abs()),
        Reject::Length(missing, _) => (1, *missing),
        Reject::FlightRise(rise) => (2, *rise),
    };
    let ((ka, va), (kb, vb)) = (rank(&a), rank(&b));
    if (kb, vb) < (ka, va) {
        b
    } else {
        a
    }
}

fn summarise(spec: &StairSpec, profile: &Profile, rise: f64, rejects: Vec<Reject>) -> Cause {
    let best = rejects.into_iter().reduce(|a, b| nearer(spec, a, b));
    match best {
        Some(Reject::Length(_, cause)) => cause,
        Some(Reject::Run(nearest)) => Cause::Run {
            asked: spec.run.unwrap_or(nearest),
            nearest,
        },
        Some(Reject::FlightRise(rise)) => Cause::FlightRise {
            rise,
            limit: profile.flight_max,
        },
        // `riser_counts` never returns an empty list.
        None => Cause::TooShort {
            rise,
            risers: spec.shape.least_risers(),
            least_riser: profile.least_riser(),
        },
    }
}

// ---- The layout ----

/// `z_i = z_from + (i·H)/n`, multiplied before dividing and rounded once (7.3). It is done in whole lattice steps, so
/// the last elevation is exactly the upper one, and no two risers differ by more than one step.
fn elevations(from: f64, to: f64, n: u32) -> Vec<f64> {
    let (a, b) = (to_lattice(from), to_lattice(to));
    let (low, high) = (a.min(b), a.max(b));
    let n = i64::from(n.max(1));
    (0..=n)
        .map(|i| from_lattice(low + (2 * i * (high - low) + n) / (2 * n)))
        .collect()
}

fn lay_out(spec: &StairSpec, sizes: &Sizes, rise: f64, c: &Candidate) -> Solution {
    let Candidate {
        risers: n,
        going,
        first_flight: n1,
        ..
    } = *c;
    let w = sizes.width;
    let side = spec.turn.sign();
    let run = |risers: u32| f64::from(risers.saturating_sub(1)) * going;
    let first = Flight {
        first: 0,
        risers: n1,
        origin: V2::ZERO,
        dir: V2::new(0.0, 1.0),
        run: run(n1),
    };
    let n2 = n.saturating_sub(n1);
    let second = |origin, dir| Flight {
        first: n1,
        risers: n2,
        origin,
        dir,
        run: run(n2),
    };
    // The landing's near edge is the arrival edge of flight 1.
    let near = first.run;
    let landing = |x: f64| Landing {
        surface: n1,
        rect: Rect2::from_points([V2::new(-side * w / 2.0, near), V2::new(x, near + w)]),
    };
    let (flights, landing) = match spec.shape {
        Shape::Straight => (vec![first], None),
        Shape::L => {
            let edge = side * w / 2.0;
            let origin = V2::new(edge, near + w / 2.0);
            (
                vec![first, second(origin, V2::new(side, 0.0))],
                Some(landing(edge)),
            )
        }
        Shape::U => {
            let lane = side * (w + spec.gap);
            let origin = V2::new(lane, near);
            (
                vec![first, second(origin, V2::new(0.0, -1.0))],
                Some(landing(lane + side * w / 2.0)),
            )
        }
    };
    Solution {
        units: spec.units,
        shape: spec.shape,
        turn: spec.turn,
        rise,
        risers: n,
        riser: c.riser,
        going,
        width: w,
        clear_width: w - 2.0 * SIDE_MARGIN,
        gap: spec.gap,
        nosing: spec.nosing,
        approach: sizes.approach,
        run: flights.iter().map(|f| f.run).sum(),
        plan_length: c.plan_length,
        elevations: elevations(spec.from, spec.to, n),
        fit: spec.within.map(|r| place_in(spec, sizes, r, near, c)),
        flights,
        landing,
        comfortable: c.comfortable,
    }
}

/// Where the own origin goes in the rectangle (7.6). The landing, or the arrival edge of a straight stair, lies against
/// the far edge. Across, an L stands with its landing in the corner away from its turn, so that its second leg has the
/// whole width; the other shapes are centred.
fn place_in(spec: &StairSpec, sizes: &Sizes, r: Region, near: f64, c: &Candidate) -> Fit {
    let side = spec.turn.sign();
    let half = r.width / 2.0;
    let x = match spec.shape {
        Shape::Straight => half,
        Shape::L => half - side * (half - sizes.width / 2.0),
        Shape::U => half - side * (sizes.width + spec.gap) / 2.0,
    };
    let approach = if r.room { sizes.approach } else { 0.0 };
    let along = match spec.shape {
        Shape::L => near + sizes.landing,
        Shape::Straight | Shape::U => c.plan_length,
    };
    Fit {
        foot: V2::new(x, r.depth - sizes.landing - near),
        slack: (r.depth - along - approach).max(0.0),
    }
}

impl Solution {
    /// The arrival edge in plan, left end first for someone going up, in the own frame.
    pub fn arrival(&self) -> Option<(V2, V2)> {
        let f = self.flights.last()?;
        let w = self.width / 2.0;
        Some((f.at(f.run, -w), f.at(f.run, w)))
    }

    /// The plan rectangle that holds the flights and the landing, in the own frame.
    pub fn extent(&self) -> Rect2 {
        let w = self.width / 2.0;
        let flights = self
            .flights
            .iter()
            .map(|f| Rect2::from_points([f.at(0.0, -w), f.at(f.run, w)]));
        flights
            .chain(self.landing.map(|l| l.rect))
            .fold(Rect2::EMPTY, |r, o| r.union(&o))
    }

    /// The elevation of a walking surface: 0 is the one the stair starts from, `risers` the one it arrives on.
    pub fn elevation(&self, surface: u32) -> Option<f64> {
        self.elevations.get(surface as usize).copied()
    }

    /// The pitch line of a flight (7.4), through its nosings: `z_p(s) = z_from + R + (R/G)·(s + ν)`. The geometry, the
    /// headroom zones, the wells and the railings are all measured from it. The zone of a flight, `h` high, reaches the
    /// underside `z_u` of a slab at `s* = −ν + (z_u − h − R − z_from)·G / R` (7.5), which is `reaches(z_u − h)`.
    pub fn pitch(&self, flight: &Flight) -> Option<Incline> {
        let slope = self.riser / self.going;
        Some(Incline {
            z: self.elevation(flight.first)? + self.riser + slope * self.nosing,
            slope,
        })
    }

    /// The own origin in the frame `at` and `facing` are given in (7.6, "Pinning"). `facing` is a unit vector.
    pub fn origin_for(&self, pin: Pin, at: V2, facing: V2) -> V2 {
        let top = self.flights.last().map_or(V2::ZERO, |f| f.at(f.run, 0.0));
        match pin {
            Pin::Foot => at,
            // own +x is to the right of `facing`, own +y along it
            Pin::Top => at + facing.perp() * top.x - facing * top.y,
        }
    }

    /// The rules of the profile that the built stair will fail, measured as 12.3 does. Under `rules: none` it owes none.
    pub fn breaches(&self, profile: &Profile) -> Vec<Breach> {
        let mut out = Vec::new();
        if !profile.owed {
            return out;
        }
        let mut check = |rule, cmp, measured: f64, limit: f64| {
            let holds = match cmp {
                Cmp::AtMost => measured <= limit + TOL,
                Cmp::AtLeast => measured >= limit - TOL,
            };
            if !holds {
                out.push(Breach {
                    rule,
                    measured,
                    limit,
                });
            }
        };
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for (a, b) in self.elevations.iter().zip(self.elevations.iter().skip(1)) {
            low = low.min(b - a);
            high = high.max(b - a);
        }
        check("stair.riser.max", Cmp::AtMost, high, profile.riser_max);
        if let Some(limit) = profile.riser_min {
            check("stair.riser.min", Cmp::AtLeast, low, limit);
        }
        check(
            "stair.riser.even",
            Cmp::AtMost,
            high - low,
            profile.riser_spread,
        );
        check(
            "stair.going.min",
            Cmp::AtLeast,
            self.going,
            profile.going_min,
        );
        check(
            "stair.width.min",
            Cmp::AtLeast,
            self.width,
            profile.width_min,
        );
        let tallest = self
            .flights
            .iter()
            .filter_map(|f| Some(self.elevation(f.first + f.risers)? - self.elevation(f.first)?))
            .fold(0.0, f64::max);
        check("stair.flight.max", Cmp::AtMost, tallest, profile.flight_max);
        if self.landing.is_some() {
            // Square on an L, and as deep as the width on a U.
            check(
                "stair.landing.min",
                Cmp::AtLeast,
                self.width,
                profile.landing_min,
            );
        }
        out
    }

    /// `W-STAIR-COMFORT` when the chosen candidate is outside the comfort band (7.3 step 5).
    pub fn warning(&self) -> Option<Diag> {
        if self.comfortable {
            return None;
        }
        let say = Words::new(&self.units);
        let (low, high) = COMFORT_BAND;
        Some(diag(
            codes::W_STAIR_COMFORT,
            Severity::Warning,
            format!(
                "{} risers of {} with a going of {}: twice the riser and the going make {}, outside the comfortable {} to {}",
                self.risers,
                say.mm(self.riser),
                say.mm(self.going),
                say.mm(2.0 * self.riser + self.going),
                say.mm(low),
                say.mm(high),
            ),
        ))
    }
}

// ---- Refusals ----

/// What a document that says nothing about units has (8.1).
pub const METRIC_UNITS: UnitPolicy = UnitPolicy {
    primary: LengthFormat {
        system: UnitSystem::Metric,
        metric_m: false,
        round_mm: 1.0,
        inch_den: 16,
        feet_zero: false,
    },
    secondary: None,
    slope: SlopeFormat::Ratio12,
};

/// How messages write lengths (7.3): in metres and millimetres, or in feet and inches in a project that is drawn in them.
/// Only the primary format counts, as a message names a length once.
#[derive(Clone, Copy)]
pub(super) struct Words(LengthFormat);

impl Words {
    pub fn new(units: &UnitPolicy) -> Words {
        Words(units.primary)
    }

    fn imperial(&self) -> bool {
        self.0.system == UnitSystem::Imperial
    }

    /// The same format to 1/64 in, 0.4 mm: for what a sheet's rounding would hide.
    fn fine(&self) -> LengthFormat {
        LengthFormat {
            inch_den: 64,
            ..self.0
        }
    }

    /// The size of a space or a rise: to a centimetre, or to the rounding of the sheets.
    pub fn m(&self, x: f64) -> String {
        if self.imperial() {
            self.0.print_quanta(self.0.quanta(x))
        } else {
            message_metres(x, 2)
        }
    }

    /// The size of a part: to a tenth of a millimetre, or to 1/64 in.
    pub fn mm(&self, x: f64) -> String {
        if self.imperial() {
            self.fine().print_quanta(self.fine().quanta(x))
        } else {
            message_millimetres(x)
        }
    }

    /// A plan length to the millimetre, or to 1/64 in.
    fn exact(&self, x: f64) -> String {
        if self.imperial() {
            self.mm(x)
        } else {
            message_metres(x, 3)
        }
    }

    /// The steps of [`Words::m`] to one metre: whole numbers in metric, so that a rounded length is a round number.
    fn steps(&self) -> f64 {
        if self.imperial() {
            1.0 / self.0.quantum()
        } else {
            100.0
        }
    }

    /// The next length that `m` prints exactly, at least `x`.
    fn round_up(&self, x: f64) -> f64 {
        (x * self.steps() - 1e-6).ceil() / self.steps()
    }

    /// Up for what is needed and down for what there is: the two never print the same.
    fn m_up(&self, x: f64) -> String {
        self.m(self.round_up(x))
    }

    fn m_down(&self, x: f64) -> String {
        self.m((x * self.steps() + 1e-6).floor() / self.steps())
    }

    /// A width as a literal of the language (9.1), and the width it means: no wider than `w`.
    fn literal(&self, w: f64) -> (String, f64) {
        if self.imperial() {
            let q = self.fine().quantum();
            let n = (w / q + 1e-6).floor();
            (self.fine().print_quanta(n as i64), n * q)
        } else {
            // It has no space before its unit.
            (message_millimetres(w).replace(' ', ""), w)
        }
    }
}

fn refuse(spec: &StairSpec, profile: &Profile, cause: Cause) -> Refusal {
    let say = Words::new(&spec.units);
    let rise = (spec.to - spec.from).abs();
    let code = match &cause {
        Cause::Input(_) => codes::E_RANGE,
        Cause::TooShort { .. } => codes::E_STAIR_SHORT,
        _ => codes::E_STAIR_NOFIT,
    };
    let message = match &cause {
        Cause::Input(name) => format!("`{name}` has a value that no stair can have"),
        Cause::TooShort {
            rise,
            risers,
            least_riser,
        } => format!(
            "a rise of {} is too short for a stair of {risers} risers of at least {}; a single step is a `box`, or a floor's `drop`",
            say.m(*rise),
            say.mm(*least_riser),
        ),
        Cause::FlightRise { rise: flight, limit } => format!(
            "rise {} has a flight that climbs {}, and the profile allows {} between landings",
            say.m(rise),
            say.m_up(*flight),
            say.m_down(*limit),
        ),
        Cause::Width { needed, available } => format!(
            "the stair needs a width of {}; {} available",
            say.m_up(*needed),
            say.m_down(*available),
        ),
        Cause::Length {
            flight,
            needed,
            landing,
            approach,
            nosing,
            available,
        } => {
            let what = match (spec.shape, flight) {
                (Shape::Straight, _) => "a run",
                (Shape::U, _) => "a flight length",
                (Shape::L, FlightNo::First) => "a first flight length",
                (Shape::L, FlightNo::Second) => "a second flight length",
            };
            let going = match spec.going {
                Some(_) => "the going it is given",
                None => "the minimum going",
            };
            let mut also = Vec::new();
            if *landing > 0.0 {
                also.push(format!("a landing {} deep", say.m(*landing)));
            }
            if *approach > 0.0 {
                also.push(format!("{} of approach at the foot", say.m(*approach)));
            }
            // A few centimetres: worth a word only when it is what does not fit.
            if *nosing > 0.0 && needed + landing + approach <= available + SLACK {
                also.push(format!("a nosing of {}", say.mm(*nosing)));
            }
            let place = if *approach > 0.0 {
                "the room it is fitted to"
            } else {
                "the space"
            };
            let also = if also.is_empty() {
                String::new()
            } else {
                format!(", and {place} must also hold {}", also.join(" and "))
            };
            format!(
                "rise {} needs {what} of {} at {going}{also}; {} available",
                say.m(rise),
                say.m_up(*needed),
                say.m_down(*available),
            )
        }
        Cause::RiserHeight { asked, near } => {
            let near: Vec<String> = near
                .iter()
                .map(|(n, r)| format!("{n} risers are {}", say.mm(*r)))
                .collect();
            format!(
                "rise {} is not a whole number of risers of {}: {}",
                say.m(rise),
                say.mm(*asked),
                near.join(", "),
            )
        }
        Cause::Run { asked, nearest } => format!(
            "no going in range gives rise {} a plan length of {}; the nearest is {}",
            say.m(rise),
            say.exact(*asked),
            say.exact(*nearest),
        ),
    };
    let options = options(spec, profile, &cause);
    Refusal {
        code,
        cause,
        message,
        options,
    }
}

/// The single changes to `spec` that give a stair, each tried before it is offered. For a rise that is too high there is
/// also the advice to divide it, which is a change to the model and not to this stair.
fn options(spec: &StairSpec, profile: &Profile, cause: &Cause) -> Vec<String> {
    let works = |s: &StairSpec| search(s, profile).is_ok();
    let say = Words::new(&spec.units);
    let mut out = Vec::new();
    if matches!(cause, Cause::Input(_)) {
        return out;
    }
    let shapes: Vec<String> = Shape::ALL
        .into_iter()
        .filter(|s| *s != spec.shape)
        .filter(|s| {
            works(&StairSpec {
                shape: *s,
                ..spec.clone()
            })
        })
        .map(|s| s.word().to_string())
        .collect();
    if !shapes.is_empty() {
        out.push(format!("`shape: {}`", shapes.join("` or `")));
    }

    let mut without = |name: &str, pinned: bool, s: StairSpec| {
        if pinned && works(&s) {
            out.push(format!("leave out `{name}`"));
        }
    };
    let base = || spec.clone();
    without(
        "riser_count",
        spec.riser_count.is_some(),
        StairSpec {
            riser_count: None,
            ..base()
        },
    );
    without(
        "riser_height",
        spec.riser_height.is_some(),
        StairSpec {
            riser_height: None,
            ..base()
        },
    );
    without(
        "going",
        spec.going.is_some(),
        StairSpec {
            going: None,
            ..base()
        },
    );
    without(
        "run",
        spec.run.is_some(),
        StairSpec {
            run: None,
            ..base()
        },
    );
    without(
        "landing_after",
        spec.landing_after.is_some() && spec.shape != Shape::Straight,
        StairSpec {
            landing_after: None,
            ..base()
        },
    );

    // The width that fits a narrower space, or the usual one where a U was given the whole of a wide one.
    let narrower = match (spec.within, spec.shape) {
        (Some(_), Shape::U) => Some(profile.auto_width(spec.module)),
        (Some(r), _) => Some(r.width),
        _ => None,
    };
    let narrower = narrower.map(|w| say.literal(w));
    if let Some((text, w)) = narrower.filter(|(_, w)| *w >= profile.width_min - SLACK) {
        let s = StairSpec {
            width: Some(w),
            ..base()
        };
        if spec.width != Some(w) && works(&s) {
            out.push(format!("`width: {text}`"));
        }
    }

    // A larger space.
    match cause {
        Cause::Length {
            flight,
            needed,
            landing,
            approach,
            nosing,
            available,
        } => {
            let total = say.round_up(needed + landing + approach + nosing);
            let across = spec.shape == Shape::L && *flight == FlightNo::Second;
            if let Some(r) = spec.within {
                let (word, space) = if across {
                    ("wider", Region { width: total, ..r })
                } else {
                    ("longer", Region { depth: total, ..r })
                };
                let s = StairSpec {
                    within: Some(space),
                    ..base()
                };
                if *available < total && works(&s) {
                    let what = if r.room { "room" } else { "space" };
                    out.push(format!("a {word} {what}, {} at least", say.m(total)));
                }
            }
            let s = StairSpec {
                max_run: Some(total),
                ..base()
            };
            if spec.max_run.is_some_and(|m| m < total) && works(&s) {
                out.push(format!("a `max_run` of {} at least", say.m(total)));
            }
        }
        Cause::Width { needed, .. } => {
            let total = say.round_up(*needed);
            if let Some(r) = spec.within {
                let s = StairSpec {
                    within: Some(Region { width: total, ..r }),
                    ..base()
                };
                if works(&s) {
                    let what = if r.room { "room" } else { "space" };
                    out.push(format!("a wider {what}, {} at least", say.m(total)));
                }
            }
        }
        Cause::FlightRise { .. } => {
            out.push("a level between the two, with a stair to it and one from it".into())
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::num::RES;
    use crate::rules::rule_registry;

    fn profile(name: &str, shape: Shape) -> Profile {
        Profile::from_rules(&rule_registry(), name, shape).unwrap()
    }

    #[test]
    fn every_row_of_7_2_reaches_the_profile() {
        let inch = 0.0254;
        for shape in Shape::ALL {
            for (name, owed) in [("irc", true), ("none", false)] {
                let p = profile(name, shape);
                assert_eq!((&*p.name, p.owed), (name, owed));
                assert_eq!(p.riser_max, 0.19685);
                assert_eq!(p.riser_min, None);
                assert_eq!(p.riser_spread, 0.009525);
                assert_eq!(p.going_min, 0.254);
                assert_eq!(p.width_min, 0.9144);
                assert_eq!(p.flight_max, 3.8354);
                assert_eq!(p.landing_min, 0.9144);
                assert_eq!(p.handrail, (0.8636, 0.9652));
                assert_eq!(p.guard_min, 0.9144);
                assert_eq!(p.gap_max, Some(0.1016));
                assert_eq!(p.headroom, 2.032);
                assert_eq!(p.riser_preferred, 0.180);
            }
            let p = profile("ibc", shape);
            assert!(p.owed);
            assert_eq!(p.riser_max, 0.1778);
            assert_eq!(p.riser_min, Some(0.1016));
            assert_eq!(p.riser_spread, 0.009525);
            assert_eq!(p.going_min, 0.2794);
            assert!((p.width_min - 44.0 * inch).abs() < 1e-15);
            assert!((p.flight_max - 144.0 * inch).abs() < 1e-15);
            assert!((p.landing_min - 44.0 * inch).abs() < 1e-15);
            assert_eq!(p.handrail, (0.8636, 0.9652));
            assert!((p.guard_min - 42.0 * inch).abs() < 1e-15);
            assert_eq!(p.gap_max, Some(0.1016));
            assert_eq!(p.headroom, 2.032);
            assert_eq!(p.riser_preferred, 0.165);
        }
        assert_eq!(
            Profile::from_rules(&rule_registry(), "bogus", Shape::Straight),
            None
        );
    }

    #[test]
    fn elevations_end_exactly_on_both_levels() {
        for (from, to, n) in [
            (0.0, 2.7, 15),
            (-3.8, 0.0, 21),
            (3.1, 5.9, 16),
            (1.0 / 3.0, 3.3, 17),
            (2.7, 0.0, 15),
        ] {
            let z = elevations(from, to, n);
            assert_eq!(z.len(), n as usize + 1);
            assert_eq!(to_lattice(z[0]), to_lattice(from.min(to)));
            assert_eq!(to_lattice(z[n as usize]), to_lattice(from.max(to)));
            let r = (to - from).abs() / f64::from(n);
            for w in z.windows(2) {
                assert!((w[1] - w[0] - r).abs() <= 2.0 * RES);
            }
        }
    }

    #[test]
    fn the_key_puts_comfort_first_then_the_preferred_riser_then_fewer_risers() {
        let p = profile("irc", Shape::Straight);
        let c = |riser, risers, comfortable| Candidate {
            risers,
            riser,
            going: 0.27,
            first_flight: risers,
            plan_length: 1.0,
            comfortable,
        };
        let k = |c: &Candidate| key(c, &p);
        assert!(k(&c(0.150, 18, true)) < k(&c(0.180, 15, false)));
        assert!(k(&c(0.182, 15, true)) < k(&c(0.177, 16, true)));
        // 0.180 is not a double: the two distances differ in their last bits and must still tie.
        assert!(k(&c(0.190, 14, true)) < k(&c(0.170, 15, true)));
        assert_eq!(k(&c(0.190, 14, true)).1, k(&c(0.170, 15, true)).1);
    }

    #[test]
    fn lengths_in_a_refusal_never_print_equal_when_one_is_short() {
        let say = Words::new(&METRIC_UNITS);
        let (m_up, m_down) = (|x| say.m_up(x), |x| say.m_down(x));
        assert_eq!(
            (m_up(3.556), m_down(3.556)),
            ("3.56 m".into(), "3.55 m".into())
        );
        assert_eq!((m_up(3.2), m_down(3.2)), ("3.20 m".into(), "3.20 m".into()));
        assert_eq!(
            (m_up(1.0001), m_down(0.9999)),
            ("1.01 m".into(), "0.99 m".into())
        );
    }
}
