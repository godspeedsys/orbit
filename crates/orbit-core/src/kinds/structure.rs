//! Work package: Floors, plan, solids, site. Implements `column`, `beam` and `chimney` (8.2).
//!
//! Pure functions on resolved values. [`Column`] and [`Chimney`] stand on a plan section centred on their own frame;
//! [`Beam`] spans two points or faces. `cover` has what a floor or a roof above does to them (4.5): the automatic top, the
//! trimming under a cover, and the passage a block claims in a cover that it rises through.

mod cover;

use std::f64::consts::TAU;
use std::sync::Arc;

pub use cover::{automatic_top, capped, Cover, Heights, Meets, Top};

use crate::diag::{codes, Diag, Severity};
use crate::eval::Anchor;
use crate::ids::{InstId, Sym};
use crate::kernel::{Cell, CellTag, ConvexRegion, FaceOrigin, PathError, Solid};
use crate::kinds::floor::{written_outline, Slab};
use crate::kinds::{AnchorClass, Catalog, Claim, VoidRole};
use crate::num::{Frame, Plane, MIN_FEATURE, TOL, V2, V3};
use crate::units::{message_metres, UnitSystem};
use crate::value::Path2;
use orbit_base::bundle::HostForm;

/// Adds what this file defines to the catalogue (15.2). Nothing yet.
pub fn register(cat: &mut Catalog) {}

/// The four sides of a rectangular extent, in the order `rect` draws them: `front` is the +y side and `right` the +x side.
const SIDES: [&str; 4] = ["back", "right", "front", "left"];

/// A beam meets a face it ends on at more than this sine; below it, it runs along the face.
const ALONG: f64 = 1.0e-2;

/// The height of a block with no stated top and no cover over it: 2.7 m [9 ft] (4.5 rule 2).
pub fn nominal_height(module: UnitSystem) -> f64 {
    match module {
        UnitSystem::Metric => 2.7,
        UnitSystem::Imperial => 9.0 * 0.3048,
    }
}

// ---- What cannot be built ----

#[derive(Clone, Debug, PartialEq)]
pub enum Misfit {
    /// `E-PATH`, or `E-THIN` for a size below `MIN_FEATURE`
    Path(PathError),
    /// `E-RANGE`: the top is not above the base
    Upside { base: f64, top: f64 },
    /// `E-RANGE`: too few facets to make a round section, or too many
    Facets(u32),
    /// `E-RANGE`: the flue leaves no wall round it; the most it can be
    Flue { flue: f64, most: f64 },
    /// `E-RANGE`: the cap is as high as the chimney
    Cap { cap: f64, height: f64 },
    /// `E-SPAN-MISS`: the beam has no length between its ends, or runs along a face it should end on
    Span,
    /// `E-UNDER-SLOPED`: a top that must be level is under a cover that is not
    Sloped { low: f64, high: f64 },
    /// `E-UNDER-PARTIAL`: the cover does not lie over the whole block
    Partial,
}

impl From<PathError> for Misfit {
    fn from(e: PathError) -> Misfit {
        Misfit::Path(e)
    }
}

impl Misfit {
    pub fn diag(&self, inst: InstId, name: &str) -> Diag {
        let m = |x: f64| message_metres(x, 3);
        let (code, message) = match self {
            Misfit::Path(PathError::Thin) => (
                codes::E_THIN,
                format!("`{name}` is thinner than {}", m(MIN_FEATURE)),
            ),
            Misfit::Path(e) => (codes::E_PATH, format!("the section of `{name}`: {e}")),
            Misfit::Upside { base, top } => (
                codes::E_RANGE,
                format!("the top of `{name}`, {}, is not above its base, {}", m(*top), m(*base)),
            ),
            Misfit::Facets(n) => (
                codes::E_RANGE,
                format!("`{name}` has {n} facets; a round section has from 3 to {FACETS_MAX}"),
            ),
            Misfit::Flue { flue, most } => (
                codes::E_RANGE,
                format!(
                    "the flue of `{name}` is {} wide and leaves no wall round it; it can be {} at most",
                    m(*flue),
                    m(*most)
                ),
            ),
            Misfit::Cap { cap, height } => (
                codes::E_RANGE,
                format!(
                    "the cap of `{name}` is {} high, and the whole chimney {}",
                    m(*cap),
                    m(*height)
                ),
            ),
            Misfit::Span => (
                codes::E_SPAN_MISS,
                format!("`{name}` does not run from one of its ends to the other"),
            ),
            Misfit::Sloped { low, high } => (
                codes::E_UNDER_SLOPED,
                format!(
                    "what `{name}` is under is not level: its underside runs from {} to {}",
                    m(*low),
                    m(*high)
                ),
            ),
            Misfit::Partial => (
                codes::E_UNDER_PARTIAL,
                format!("`{name}` is not wholly under the block it is to carry"),
            ),
        };
        Diag {
            code,
            severity: Severity::Error,
            subject: Some(inst),
            at: None,
            message,
            notes: Vec::new(),
            fixes: Vec::new(),
        }
    }
}

/// The most facets a section may have: rings are indexed by 16 bits, and finer ones are thinner than the kernel keeps.
const FACETS_MAX: u32 = 128;

/// A shell and what it does to the covers over it.
#[derive(Clone, Debug, PartialEq)]
pub struct Raised {
    pub top: Top,
    /// the shell cells
    pub cells: Vec<Cell>,
    /// slivers that the cover left of it and nothing beside them could take
    pub dropped: Vec<Cell>,
    /// the passage through each cover it rises above, in the order of the covers (`N-AUTO-CUT`)
    pub through: Vec<Claim>,
}

/// The level a `Resolve` block's top is set to by a declared `under` (4.5): the cover must lie over all of it, level.
pub fn level_top(plan: &Path2, cover: &Cover) -> Result<f64, Misfit> {
    let h = cover.underside(plan)?.filter(|h| h.whole);
    let h = h.ok_or(Misfit::Partial)?;
    if h.high - h.low > TOL {
        let (low, high) = (h.low, h.high);
        return Err(Misfit::Sloped { low, high });
    }
    Ok(h.high)
}

fn tagged(cells: Vec<Cell>, inst: InstId, part: u16, role: &str, from: usize) -> Vec<Cell> {
    let tag = |i: usize| CellTag {
        inst,
        part,
        role: role.into(),
        index: i as u32,
    };
    let cells = cells.into_iter().zip(from..);
    cells.map(|(c, i)| c.stamped(&tag(i), i as u32)).collect()
}

fn rect(half: V2) -> Path2 {
    Path2 {
        pts: vec![
            V2::new(-half.x, -half.y),
            V2::new(half.x, -half.y),
            V2::new(half.x, half.y),
            V2::new(-half.x, half.y),
        ],
        closed: true,
        labels: SIDES.map(|s| Some(Sym::from(s))).to_vec(),
        ..Path2::default()
    }
}

/// An anchor of a block that is no host.
fn no_host(a: Anchor) -> Anchor {
    Anchor {
        host: HostForm::None,
        ..a
    }
}

// ---- Columns ----

/// The section of a column, centred on its origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Section {
    /// across and deep
    Rect(f64, f64),
    /// the regular polygon inscribed in the circle, with a corner on the column's own +x
    Round { diameter: f64, facets: u32 },
}

impl Section {
    /// In the own frame. The sides of a round one are `f0`, `f1`, … from +x (4.3).
    pub fn outline(&self) -> Result<Path2, Misfit> {
        let path = match *self {
            Section::Rect(w, d) => rect(V2::new(w, d) / 2.0),
            Section::Round { diameter, facets } => {
                if !(3..=FACETS_MAX).contains(&facets) {
                    return Err(Misfit::Facets(facets));
                }
                let at = |i: u32| {
                    let a = TAU * f64::from(i) / f64::from(facets);
                    V2::new(libm::cos(a), libm::sin(a)) * (diameter / 2.0)
                };
                Path2 {
                    pts: (0..facets).map(at).collect(),
                    closed: true,
                    labels: (0..facets).map(|i| Some(format!("f{i}").into())).collect(),
                    ..Path2::default()
                }
            }
        };
        // Before the path is placed: a size of nothing is thin, and not a path that crosses itself.
        let (w, d) = self.size();
        if !(w >= MIN_FEATURE && d >= MIN_FEATURE) {
            return Err(PathError::Thin.into());
        }
        Ok(path)
    }

    /// Across and deep.
    pub fn size(&self) -> (f64, f64) {
        match *self {
            Section::Rect(w, d) => (w, d),
            Section::Round { diameter, .. } => (diameter, diameter),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub inst: InstId,
    /// the own frame in the world; its height is not read
    pub frame: Frame,
    pub section: Section,
    pub base: f64,
    /// as stated; None: automatic
    pub top: Option<f64>,
}

impl Column {
    /// The plan outline, in the world.
    pub fn outline(&self) -> Result<Path2, Misfit> {
        Ok(written_outline(&self.frame, &self.section.outline()?, &[])?)
    }

    /// The resolved top (4.5 rule 2). `covers` are the floors and roofs that do not stand on this column.
    pub fn resolve(&self, covers: &[Cover], module: UnitSystem) -> Result<Top, Misfit> {
        match self.top {
            Some(z) => Ok(Top { z, under: None }),
            None => Ok(automatic_top(
                &self.outline()?,
                self.base,
                covers,
                nominal_height(module),
            )?),
        }
    }

    /// The column up to an elevation, with nothing taken off it.
    pub fn envelope(&self, top: f64) -> Result<Vec<Cell>, Misfit> {
        if top <= self.base {
            let base = self.base;
            return Err(Misfit::Upside { base, top });
        }
        let smooth = matches!(self.section, Section::Round { .. }).then_some(0);
        let outline = self.outline()?;
        let solid = Solid::prism_in(&Frame::WORLD, &outline, self.base, top, smooth)?;
        Ok(tagged(solid.cells, self.inst, 0, "shaft", 0))
    }

    /// The shell under its covers, by rules 2 and 3 of 4.5: up to the one that gives it its top, cut off under others that
    /// it would end in, and through those it rises above.
    pub fn raise(&self, covers: &[Cover], module: UnitSystem) -> Result<Raised, Misfit> {
        let plan = self.outline()?;
        let top = self.resolve(covers, module)?;
        let mut trims = Vec::new();
        let mut passed = Vec::new();
        for c in covers.iter().filter(|c| Some(c.inst) != top.under) {
            match c.meets(&plan, self.base, top.z)? {
                Meets::Clear => {}
                Meets::Stops => trims.push(c),
                Meets::Passes => passed.push(c),
            }
        }
        let carries = covers.iter().find(|c| Some(c.inst) == top.under);
        let shell = capped(|z| self.envelope(z), &plan, top.z, carries, &trims)?;
        let through = passed
            .into_iter()
            .map(|c| c.passage(&plan, &shell.cells))
            .collect::<Result<_, _>>()?;
        Ok(Raised {
            top,
            cells: shell.cells,
            dropped: shell.dropped,
            through,
        })
    }

    fn nominal(&self, outline: Path2, top: f64) -> Slab {
        Slab {
            inst: self.inst,
            frame: self.frame,
            outline: vec![Arc::new(outline)],
            top,
            thickness: top - self.base,
        }
    }

    pub fn anchor_names(&self) -> Result<Vec<Sym>, Misfit> {
        let mut names = self.nominal(self.outline()?, self.base).anchor_names(&[]);
        for s in SIDES.map(Sym::from) {
            if !names.contains(&s) {
                names.push(s);
            }
        }
        Ok(names)
    }

    /// An anchor of 4.3, given the resolved top. A round column has the four sides of the square round it, for blocks set
    /// against it, besides its facets.
    pub fn anchor(&self, name: &str, top: f64) -> Result<Option<Anchor>, Misfit> {
        let outline = match self.section {
            Section::Round { diameter, .. } if SIDES.contains(&name) => {
                let square = rect(V2::new(diameter, diameter) / 2.0);
                written_outline(&self.frame, &square, &[])?
            }
            _ => self.outline()?,
        };
        Ok(self.nominal(outline, top).anchor(name, &[]).map(no_host))
    }
}

// ---- Chimneys ----

/// A stack from its base to its stated top. `flue` is the side of the square shaft down its middle, open at the top and
/// closed below by what the stack stands on; `cap` is the height of the course at its head, flush with the stack, through
/// which the flue goes on. Either may be 0.
#[derive(Clone, Debug, PartialEq)]
pub struct Chimney {
    pub inst: InstId,
    /// the own frame in the world, its origin the centre; its height is not read
    pub frame: Frame,
    pub width: f64,
    pub depth: f64,
    pub base: f64,
    pub top: f64,
    pub flue: f64,
    pub cap: f64,
}

impl Chimney {
    /// The plan outline, in the world, without the flue.
    pub fn outline(&self) -> Result<Path2, Misfit> {
        let section = Section::Rect(self.width, self.depth).outline()?;
        Ok(written_outline(&self.frame, &section, &[])?)
    }

    /// Stack and cap, each with its part number, role and heights.
    fn courses(&self) -> Result<Vec<(u16, &'static str, f64, f64)>, Misfit> {
        let (base, top, cap) = (self.base, self.top, self.cap);
        let height = top - base;
        if height <= 0.0 {
            return Err(Misfit::Upside { base, top });
        }
        if cap >= height {
            return Err(Misfit::Cap { cap, height });
        }
        if cap <= 0.0 {
            return Ok(vec![(0, "stack", base, top)]);
        }
        Ok(vec![
            (0, "stack", base, top - cap),
            (1, "cap", top - cap, top),
        ])
    }

    /// The shell. A chimney states its top, and no cover changes it (4.5 rule 1).
    pub fn shell(&self) -> Result<Vec<Cell>, Misfit> {
        let mut section = Section::Rect(self.width, self.depth).outline()?;
        if self.flue > 0.0 {
            let most = self.width.min(self.depth) - 2.0 * MIN_FEATURE;
            if self.flue > most {
                let flue = self.flue;
                return Err(Misfit::Flue { flue, most });
            }
            if self.flue < MIN_FEATURE {
                return Err(PathError::Thin.into());
            }
            section.holes = vec![rect(V2::new(self.flue, self.flue) / 2.0).pts];
        }
        let outline = written_outline(&self.frame, &section, &[])?;
        let mut out: Vec<Cell> = Vec::new();
        for (part, role, z0, z1) in self.courses()? {
            let cells = Solid::prism(&outline, z0, z1)?.cells;
            out.extend(tagged(cells, self.inst, part, role, out.len()));
        }
        Ok(out)
    }

    /// What it takes from a block it passes: its full section, the flue with it, or the block would close the flue. One
    /// cell for the stack and one for the cap, each the hull of the shell cells of its `part`.
    pub fn passage(&self) -> Result<Vec<Cell>, Misfit> {
        Chimney {
            flue: 0.0,
            ..self.clone()
        }
        .shell()
    }

    /// Its passage through each floor and roof that it ends above (4.5 rule 3).
    pub fn through(&self, covers: &[Cover]) -> Result<Vec<Claim>, Misfit> {
        let (plan, passage) = (self.outline()?, self.passage()?);
        let mut out = Vec::new();
        for c in covers {
            if c.meets(&plan, self.base, self.top)? == Meets::Passes {
                out.push(c.passage(&plan, &passage)?);
            }
        }
        Ok(out)
    }

    fn nominal(&self) -> Result<Slab, Misfit> {
        Ok(Slab {
            inst: self.inst,
            frame: self.frame,
            outline: vec![Arc::new(self.outline()?)],
            top: self.top,
            thickness: self.top - self.base,
        })
    }

    pub fn anchor_names(&self) -> Result<Vec<Sym>, Misfit> {
        Ok(self.nominal()?.anchor_names(&[]))
    }

    /// An anchor of 4.3. Its four sides host openings, a hearth for one, through to the side opposite.
    pub fn anchor(&self, name: &str) -> Result<Option<Anchor>, Misfit> {
        let through = match name {
            "front" | "back" => Some(self.depth),
            "left" | "right" => Some(self.width),
            _ => None,
        };
        let found = self.nominal()?.anchor(name, &[]);
        Ok(found.map(|a| match through {
            Some(thickness) => Anchor {
                host: HostForm::Slab { thickness },
                ..a
            },
            None => no_host(a),
        }))
    }
}

// ---- Beams ----

/// One end of a beam.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeamEnd {
    /// on the centre line, in the world
    pub at: V2,
    /// the upright face it was given on, its normal out of the block that owns it
    pub face: Option<(InstId, Plane)>,
}

impl BeamEnd {
    pub fn point(at: V2) -> BeamEnd {
        BeamEnd { at, face: None }
    }

    /// The end at a point of a face.
    pub fn on(face: &Anchor, at: V2) -> BeamEnd {
        let plane = Plane::through(face.frame.origin, face.frame.z);
        BeamEnd {
            at,
            face: Some((face.owner, plane)),
        }
    }
}

/// A level beam. Its origin is its start, and its own +y runs along the span.
#[derive(Clone, Debug, PartialEq)]
pub struct Beam {
    pub inst: InstId,
    pub from: BeamEnd,
    pub to: BeamEnd,
    /// across, and up
    pub section: (f64, f64),
    /// the elevation of its underside: the top of the block it is `on`, or [`Beam::hung`]
    pub base: f64,
    /// how far each end runs on past its point or face
    pub bear: f64,
    /// under an odd number of mirrors its own +x is on its left (4.2)
    pub mirrored: bool,
}

impl Beam {
    /// The underside of a beam whose top is stated, or given by what it is `under` ([`level_top`]).
    pub fn hung(top: f64, section: (f64, f64)) -> f64 {
        top - section.1
    }

    pub fn top(&self) -> f64 {
        self.base + self.section.1
    }

    /// From end to end as given: without what bears beyond them.
    pub fn length(&self) -> f64 {
        (self.to.at - self.from.at).length()
    }

    pub fn frame(&self) -> Result<Frame, Misfit> {
        let along = (self.to.at - self.from.at).normalized();
        let y = along.ok_or(Misfit::Span)?;
        let right = -y.perp();
        Ok(Frame {
            origin: self.from.at.with_z(self.base),
            x: if self.mirrored { -right } else { right }.with_z(0.0),
            y: y.with_z(0.0),
            z: V3::Z,
        })
    }

    /// The plane that ends the beam, its normal out of it. At a face that is the face's own plane, or one parallel to it
    /// and `bear` further along the beam, so that a beam seated aslant bears as far on either side.
    fn end(&self, end: &BeamEnd, out: V2) -> Result<Plane, Misfit> {
        let out = out.with_z(0.0);
        let Some((_, face)) = end.face else {
            return Ok(Plane::through(end.at.with_z(0.0) + out * self.bear, out));
        };
        let slant = face.n.dot(out);
        if slant.abs() < ALONG {
            return Err(Misfit::Span);
        }
        // A face that looks along the beam is the far side of a block it runs across.
        let face = if slant < 0.0 { face.flipped() } else { face };
        Ok(Plane {
            d: face.d + slant.abs() * self.bear,
            ..face
        })
    }

    fn ends(&self) -> Result<[Plane; 2], Misfit> {
        let y = self.frame()?.y.xy();
        Ok([self.end(&self.from, -y)?, self.end(&self.to, y)?])
    }

    /// The plan outline, in the world, its edges `back`, `right`, `front` and `left`: `front` is the far end.
    pub fn outline(&self) -> Result<Path2, Misfit> {
        let frame = self.frame()?;
        let [start, end] = self.ends()?;
        let (w, h) = self.section;
        if !(w >= MIN_FEATURE && h >= MIN_FEATURE) {
            return Err(PathError::Thin.into());
        }
        let on = |p: &Plane, x: f64| {
            let q = frame.point(V3::X * x);
            V2::new(x, -p.distance(q) / p.n.dot(frame.y))
        };
        let [a, b] = [on(&start, -w / 2.0), on(&start, w / 2.0)];
        let [c, d] = [on(&end, w / 2.0), on(&end, -w / 2.0)];
        if c.y - b.y < MIN_FEATURE || d.y - a.y < MIN_FEATURE {
            return Err(Misfit::Span);
        }
        let own = Path2 {
            pts: vec![a, b, c, d],
            ..rect(V2::ZERO)
        };
        Ok(written_outline(&frame, &own, &[])?)
    }

    /// The shell: one cell, its faces numbered as the sides of [`Beam::outline`], then the underside and the top.
    pub fn shell(&self) -> Result<Vec<Cell>, Misfit> {
        self.outline()?;
        let frame = self.frame()?;
        let [start, end] = self.ends()?;
        let half = frame.x * (self.section.0 / 2.0);
        let planes = [
            start,
            Plane::through(frame.origin + half, frame.x),
            end,
            Plane::through(frame.origin - half, -frame.x),
            Plane::through(frame.origin, -V3::Z),
            Plane::through(V3::Z * self.top(), V3::Z),
        ];
        let faces = planes.into_iter().zip((0..).map(FaceOrigin::feature));
        let cell = Cell::from_faces(faces).ok_or(PathError::Thin)?;
        Ok(tagged(vec![cell], self.inst, 0, "beam", 0))
    }

    /// The pockets it bears in (4.5 rule 5): one claim on each block into whose face an end runs. `yields` tells the site
    /// blocks: there the site makes room by itself (rule 6). A face it only runs across, over the block, needs none.
    pub fn pockets(&self, yields: impl Fn(InstId) -> bool) -> Result<Vec<Claim>, Misfit> {
        let y = self.frame()?.y;
        let cells = self.shell()?;
        let mut out: Vec<Claim> = Vec::new();
        for (end, dir) in [(&self.from, -y), (&self.to, y)] {
            let Some((owner, face)) = end.face else {
                continue;
            };
            let into = self.bear > 0.0 && face.n.dot(dir) < 0.0;
            if into && !yields(owner) && !out.iter().any(|c| c.target == owner) {
                out.push(Claim {
                    target: owner,
                    region: cells.iter().map(ConvexRegion::from).collect(),
                    role: VoidRole::Pocket,
                    face: None,
                });
            }
        }
        Ok(out)
    }

    fn nominal(&self) -> Result<Slab, Misfit> {
        Ok(Slab {
            inst: self.inst,
            frame: self.frame()?,
            outline: vec![Arc::new(self.outline()?)],
            top: self.top(),
            thickness: self.section.1,
        })
    }

    pub fn anchor_names(&self) -> Result<Vec<Sym>, Misfit> {
        let mut names = self.nominal()?.anchor_names(&[]);
        names.extend(["start", "end"].map(Sym::from));
        Ok(names)
    }

    /// An anchor of 4.3; `start` and `end` are the two ends of its centre line as given, at its underside.
    pub fn anchor(&self, name: &str) -> Result<Option<Anchor>, Misfit> {
        let slab = self.nominal()?;
        let end = match name {
            "start" => &self.from,
            "end" => &self.to,
            _ => return Ok(slab.anchor(name, &[]).map(no_host)),
        };
        let centre = slab.anchor("center", &[]);
        Ok(centre.map(|c| Anchor {
            name: name.into(),
            class: AnchorClass::Point,
            frame: Frame {
                origin: end.at.with_z(self.base),
                ..c.frame
            },
            ..c
        }))
    }
}
