//! Work package: Walls and openings. Implements plan members of path kinds (2.7, 4.6), and the faces of a path kind with
//! their names and frames (4.2, 4.3).
//!
//! Everything here is a pure function of a world path and lengths. A face looks to the **right of travel**, which is the
//! outside of a counter-clockwise outline, or to its left, which is `<label>.inside`.

use crate::diag::{codes, Diag, Severity};
use crate::eval::{Anchor, HostForm};
use crate::ids::{InstId, Sym};
use crate::kernel::{PathError, Region2};
use crate::kinds::{AnchorClass, Catalog, MemberSeg, PlanMember, PlanRole};
use crate::num::{to_lattice, Frame, Plane, Rect2, MIN_FEATURE, T_ON, V2, V3};
use crate::units::message_millimetres;
use crate::value::Path2;

/// Adds what this file defines to the catalogue (15.2). Members are made by the kinds, so there is nothing to add.
pub fn register(cat: &mut Catalog) {}

/// The sine of one degree: "below 1 degree of turn" a joint is square to the path (4.6 rule 3).
pub(super) const SIN_STRAIGHT: f64 = 0.017_452_406_437_283_51;

/// The cosine of 22.5 degrees: how far a normal may be from the compass direction that names its face (4.3).
const COS_COMPASS: f64 = 0.9238795325112867;

/// Where the body lies beside the path (4.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Justify {
    /// the path is the outer face line, and the body lies to its left
    Outside,
    Center,
    Inside,
    /// the body lies to the left of the direction of travel
    Left,
    Right,
}

impl Justify {
    pub const ALL: [Justify; 5] = [
        Justify::Outside,
        Justify::Center,
        Justify::Inside,
        Justify::Left,
        Justify::Right,
    ];

    /// The word as it is written in OIL.
    pub fn name(self) -> &'static str {
        match self {
            Justify::Outside => "outside",
            Justify::Center => "center",
            Justify::Inside => "inside",
            Justify::Left => "left",
            Justify::Right => "right",
        }
    }

    pub fn from_word(word: &str) -> Option<Justify> {
        Justify::ALL.into_iter().find(|j| j.name() == word)
    }

    /// "The default is `outside` for a closed path, a wing and a parapet, `center` otherwise."
    pub fn default_for(closed: bool, wing_or_parapet: bool) -> Justify {
        if closed || wing_or_parapet {
            Justify::Outside
        } else {
            Justify::Center
        }
    }

    /// How far the left and the right face are from the path.
    pub fn offsets(self, thickness: f64) -> (f64, f64) {
        match self {
            Justify::Outside | Justify::Left => (thickness, 0.0),
            Justify::Inside | Justify::Right => (0.0, thickness),
            Justify::Center => (thickness / 2.0, thickness / 2.0),
        }
    }
}

/// What `edges: { north: { … } }` changes on one segment.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct EdgeChange {
    pub thickness: Option<f64>,
    /// an elevation
    pub top: Option<f64>,
}

/// What a path kind knows about itself when it states its member.
#[derive(Clone, Debug)]
pub struct MemberSpec<'a> {
    pub inst: InstId,
    pub role: PlanRole,
    pub level: Option<InstId>,
    /// in the world. Only the contour is followed; an outline's holes carry no wall
    pub path: &'a Path2,
    /// the own frame, for the compass words of `edges` and of the faces: north is its +y
    pub frame: Frame,
    pub thickness: f64,
    pub justify: Justify,
    /// by label, compass word or index name
    pub edges: &'a [(Sym, EdgeChange)],
    pub base: f64,
    /// None while the parameter is `auto`
    pub top: Option<f64>,
}

/// Why a path has no member.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum MemberError {
    #[error("{0}")]
    Path(PathError),
    /// `E-THIN`
    #[error("a thickness of {} is less than the smallest feature a solid may have", message_millimetres(*.0))]
    Thin(f64),
    /// `E-PATH`: the two corners of a segment run into one another.
    #[error("{edge} is too short for the corners at its ends: at a thickness of {} one of its faces has no length left", message_millimetres(*.thickness))]
    Short { edge: Sym, thickness: f64 },
    #[error("{0}")]
    Edge(AnchorMiss),
}

impl MemberError {
    /// The caller adds the subject and the location.
    pub fn diag(&self) -> Diag {
        let code = match self {
            MemberError::Path(_) | MemberError::Short { .. } => codes::E_PATH,
            MemberError::Thin(_) => codes::E_THIN,
            MemberError::Edge(_) => codes::E_ANCHOR,
        };
        diag(code, Severity::Error, self.to_string())
    }
}

/// `E-ANCHOR`: a name that fits no face or more than one. `fits` are the faces it could be.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("`{name}` names {}; the choices are {}", if *.several { "more than one face" } else { "no face" }, listed(.fits))]
pub struct AnchorMiss {
    pub name: Sym,
    pub several: bool,
    pub fits: Vec<Sym>,
}

fn listed(names: &[Sym]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    quoted.join(", ")
}

pub(in crate::kinds) fn diag(code: &'static str, severity: Severity, message: String) -> Diag {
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

/// Which side of the direction of travel a face looks to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WallSide {
    /// the outside of a closed outline: what a label names
    Right,
    /// `<label>.inside`
    Left,
}

impl WallSide {
    pub fn other(self) -> WallSide {
        match self {
            WallSide::Right => WallSide::Left,
            WallSide::Left => WallSide::Right,
        }
    }
}

/// A face of one segment, and how it was named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceId {
    pub seg: usize,
    pub side: WallSide,
    /// named by `e3`, which draws `W-EDGE-INDEX`: inserting a vertex renumbers the edges
    pub by_index: bool,
}

/// The member of a path kind, with what the member itself does not say: whether the path is closed, and its own frame.
#[derive(Clone, Debug, PartialEq)]
pub struct PathMember {
    pub member: PlanMember,
    pub closed: bool,
    pub frame: Frame,
}

/// The two ends of a segment: a joint of a path, as the points where it cuts the two faces.
#[derive(Clone, Copy)]
struct Joint {
    /// on the right and the left face of the segment before
    before: [V2; 2],
    /// and of the segment after
    after: [V2; 2],
}

/// How far a face to the left of an edge (to the right when negative) runs past the vertex to where it meets the same
/// face of the next edge.
fn mitre(u: V2, v: V2, from: f64, to: f64) -> f64 {
    let (c, s) = (u.dot(v), u.cross(v));
    if from == to {
        // The same without the difference of two nearly equal numbers.
        return -from * s / (1.0 + c);
    }
    (c * from - to) / s
}

/// The joint at a vertex: through where the outer faces meet and where the inner ones do, or, when `square`, across the
/// path half way between the directions of its two edges. For faces that go through at equal offsets the two are the same.
fn joint(at: V2, (u, lu, ru): (V2, f64, f64), (v, lv, rv): (V2, f64, f64), square: bool) -> Joint {
    let on = |w: V2, offset: f64, along: f64| at + w.perp() * offset + w * along;
    let across = u + v;
    let end = |w: V2, offset: f64| on(w, offset, -offset * w.perp().dot(across) / w.dot(across));
    if square {
        return Joint {
            before: [end(u, -ru), end(u, lu)],
            after: [end(v, -rv), end(v, lv)],
        };
    }
    let both = [
        on(u, -ru, mitre(u, v, -ru, -rv)),
        on(u, lu, mitre(u, v, lu, lv)),
    ];
    Joint {
        before: both,
        after: both,
    }
}

/// Whether a path goes straight on from `u` to `v`, to within one degree.
pub(super) fn is_straight(u: V2, v: V2) -> bool {
    u.dot(v) > 0.0 && u.cross(v).abs() < SIN_STRAIGHT
}

impl PathMember {
    /// The member of a path kind (4.6): "each segment's nominal faces are the two offset lines of its path edge", its
    /// strip square at the free ends of the path and mitred at the path's own corners.
    ///
    /// Where the turn is under one degree the strips meet square to the path. They do so as well at a corner between two
    /// thicknesses when a segment is too short for the mitre: at a gentle turn that runs a long way.
    pub fn new(spec: &MemberSpec) -> Result<PathMember, MemberError> {
        let path = spec.path.normalise().map_err(MemberError::Path)?;
        PathMember::laid(spec, &path)
    }

    /// The same along a path that is taken as it is: one in canonical form, or a contour that keeps its body to its left
    /// although it runs clockwise, like that of a hole.
    pub(super) fn laid(spec: &MemberSpec, path: &Path2) -> Result<PathMember, MemberError> {
        let n = path.pts.len();
        let count = if path.closed { n } else { n.saturating_sub(1) };
        let mut segs = Vec::with_capacity(count);
        let ends = path.pts.iter().zip(path.pts.iter().cycle().skip(1));
        for (i, (&a, &b)) in ends.take(count).enumerate() {
            let (left, right) = spec.justify.offsets(spec.thickness);
            segs.push(MemberSeg {
                label: path.labels.get(i).cloned().flatten(),
                a,
                b,
                left,
                right,
                top: None,
                strip: Vec::new(),
            });
        }
        let mut out = PathMember {
            member: PlanMember {
                inst: spec.inst,
                role: spec.role,
                level: spec.level,
                base: spec.base,
                top: spec.top,
                segs,
                mass: Vec::new(),
            },
            closed: path.closed,
            frame: spec.frame,
        };
        for (name, change) in spec.edges {
            let hits = out.edges_named(name).map_err(MemberError::Edge)?;
            for (i, seg) in out.member.segs.iter_mut().enumerate() {
                if !hits.contains(&i) {
                    continue;
                }
                if let Some(t) = change.thickness {
                    (seg.left, seg.right) = spec.justify.offsets(t);
                }
                seg.top = change.top.or(seg.top);
            }
        }
        for seg in &out.member.segs {
            let t = seg.left + seg.right;
            if t.is_nan() || t < MIN_FEATURE {
                return Err(MemberError::Thin(t));
            }
        }
        out.lay_strips()?;
        Ok(out)
    }

    /// Puts the strips in, corner by corner.
    fn lay_strips(&mut self) -> Result<(), MemberError> {
        let segs = &mut self.member.segs;
        let n = segs.len();
        let ways: Vec<(V2, f64, f64)> = segs
            .iter()
            .map(|s| (direction(s), s.left, s.right))
            .collect();
        // square[i]: the joint at the start of segment i
        let mut square: Vec<bool> = (0..n)
            .map(|i| {
                let before = ways.get((i + n - 1) % n);
                matches!((before, ways.get(i)), (Some(b), Some(w)) if is_straight(b.0, w.0))
            })
            .collect();
        loop {
            let starts: Vec<Option<Joint>> = (0..n)
                .map(|i| {
                    let before = ways.get(match i {
                        0 if !self.closed => return None,
                        0 => n - 1,
                        i => i - 1,
                    });
                    let at = segs.get(i)?.a;
                    let square = square.get(i).copied().unwrap_or(true);
                    Some(joint(at, *before?, *ways.get(i)?, square))
                })
                .collect();
            let mut short = None;
            for (i, seg) in segs.iter_mut().enumerate() {
                let next = if i + 1 < n { Some(i + 1) } else { None };
                let next = next.or(self.closed.then_some(0));
                let after = next.and_then(|j| starts.get(j).copied().flatten());
                let before = starts.get(i).copied().flatten();
                let u = direction(seg);
                let free = |p: V2| [p - u.perp() * seg.right, p + u.perp() * seg.left];
                let [ra, la] = before.map_or(free(seg.a), |j| j.after);
                let [rb, lb] = after.map_or(free(seg.b), |j| j.before);
                // Not a number is not long enough either.
                let long = |a: V2, b: V2| (b - a).dot(u) >= MIN_FEATURE;
                if !(long(ra, rb) && long(la, lb)) {
                    short.get_or_insert((i, next));
                }
                seg.strip = vec![ra, rb, lb, la];
            }
            let Some((i, next)) = short else {
                return Ok(());
            };
            // A mitre between two thicknesses at one of its ends may be to blame.
            let mut eased = false;
            for j in [Some(i), next].into_iter().flatten() {
                let (Some(b), Some(w)) = (ways.get((j + n - 1) % n), ways.get(j)) else {
                    continue;
                };
                let differs = b.1 != w.1 || b.2 != w.2;
                if let Some(s) = square.get_mut(j) {
                    eased |= differs && !*s && b.0.dot(w.0) > 0.0;
                    *s |= differs && b.0.dot(w.0) > 0.0;
                }
            }
            if !eased {
                return Err(MemberError::Short {
                    edge: self.edge_name(i),
                    thickness: ways.get(i).map_or(0.0, |w| w.1 + w.2),
                });
            }
        }
    }

    // ---- Names ----

    /// What an edge is called: its label, numbered in path order when several edges carry it, else its index name.
    pub fn edge_name(&self, seg: usize) -> Sym {
        let label = self.member.segs.get(seg).and_then(|s| s.label.as_ref());
        let Some(label) = label else {
            return format!("e{seg}").into();
        };
        let same = |s: &&MemberSeg| s.label.as_ref() == Some(label);
        if self.member.segs.iter().filter(same).count() == 1 {
            return label.clone();
        }
        let nth = self.member.segs.iter().take(seg + 1).filter(same).count();
        format!("{label}_{nth}").into()
    }

    /// The name of a face as an anchor: `south`, or `south.inside`.
    pub fn face_name(&self, seg: usize, side: WallSide) -> Sym {
        let edge = self.edge_name(seg);
        match side {
            WallSide::Right => edge,
            WallSide::Left => format!("{edge}.inside").into(),
        }
    }

    /// The names of all the faces, by segment, the right of travel first. A single segment has `right` and `left` too.
    pub fn face_names(&self) -> Vec<Sym> {
        let mut out: Vec<Sym> = (0..self.member.segs.len())
            .flat_map(|i| [WallSide::Right, WallSide::Left].map(|s| self.face_name(i, s)))
            .collect();
        if self.member.segs.len() == 1 {
            out.extend(["right".into(), "left".into()]);
        }
        out
    }

    /// The edge with exactly this name, and whether the name is an index.
    fn edge_by_name(&self, name: &str) -> Option<(usize, bool)> {
        let count = self.member.segs.len();
        if let Some(i) = (0..count).find(|&i| *self.edge_name(i) == *name) {
            let unlabelled = self.member.segs.get(i).is_some_and(|s| s.label.is_none());
            return Some((i, unlabelled));
        }
        let digits = name.strip_prefix('e')?;
        let i: usize = digits.parse().ok()?;
        (i < count && i.to_string() == digits).then_some((i, true))
    }

    /// The faces a compass direction fits: "the unique face whose outward normal lies within 22.5 degrees of that
    /// direction in the block's own frame". On a closed outline only the outside faces are asked, on an open path both.
    fn facing(&self, toward: V2) -> Vec<(usize, WallSide)> {
        let world = self.frame.vector(toward.with_z(0.0)).xy();
        let sides: &[WallSide] = if self.closed {
            &[WallSide::Right]
        } else {
            &[WallSide::Right, WallSide::Left]
        };
        let faces = self.member.segs.iter().enumerate();
        faces
            .flat_map(|(i, s)| sides.iter().map(move |side| (i, *side, normal(s, *side))))
            .filter(|(_, _, n)| n.dot(world) >= COS_COMPASS - 1.0e-9)
            .map(|(i, side, _)| (i, side))
            .collect()
    }

    /// The face an anchor name means (4.3): a label or a compass word, `.inside` for the other side of that wall, an index
    /// name, and on a single segment `right` and `left`. A label wins over a compass word.
    pub fn find_face(&self, name: &str) -> Result<FaceId, AnchorMiss> {
        let (edge, flip) = match name.strip_suffix(".inside") {
            Some(edge) => (edge, true),
            None => (name, false),
        };
        let turned = |side: WallSide| if flip { side.other() } else { side };
        let found = |seg, side, by_index| FaceId {
            seg,
            side: turned(side),
            by_index,
        };
        let miss = |several, fits| AnchorMiss {
            name: name.into(),
            several,
            fits,
        };
        if let Some((seg, by_index)) = self.edge_by_name(edge) {
            return Ok(found(seg, WallSide::Right, by_index));
        }
        if self.member.segs.len() == 1 && !flip {
            match edge {
                "right" => return Ok(found(0, WallSide::Right, false)),
                "left" => return Ok(found(0, WallSide::Left, false)),
                _ => {}
            }
        }
        let same = |seg: &MemberSeg| seg.label.as_deref() == Some(edge);
        let labelled = self.member.segs.iter().enumerate();
        let mut hits: Vec<(usize, WallSide)> = labelled
            .filter(|(_, s)| same(s))
            .map(|(i, _)| (i, WallSide::Right))
            .collect();
        if hits.is_empty() {
            hits = compass(edge).map_or(Vec::new(), |d| self.facing(d));
        }
        match hits.as_slice() {
            [(seg, side)] => Ok(found(*seg, *side, false)),
            [] => Err(miss(false, self.face_names())),
            several => Err(miss(
                true,
                several
                    .iter()
                    .map(|(seg, side)| self.face_name(*seg, turned(*side)))
                    .collect(),
            )),
        }
    }

    /// "A block may be named in place of a face only when it has a single segment: its right-of-travel face is meant" (4.2).
    pub fn only_face(&self) -> Option<FaceId> {
        (self.member.segs.len() == 1).then_some(FaceId {
            seg: 0,
            side: WallSide::Right,
            by_index: false,
        })
    }

    /// The edges a key of `edges: { … }` changes: every edge with the label, else the edge of the one face it names.
    fn edges_named(&self, name: &str) -> Result<Vec<usize>, AnchorMiss> {
        let segs = self.member.segs.iter().enumerate();
        let labelled: Vec<usize> = segs
            .filter(|(_, s)| s.label.as_deref() == Some(name))
            .map(|(i, _)| i)
            .collect();
        if !labelled.is_empty() {
            return Ok(labelled);
        }
        if name.ends_with(".inside") {
            return Err(AnchorMiss {
                name: name.into(),
                several: false,
                fits: (0..self.member.segs.len())
                    .map(|i| self.edge_name(i))
                    .collect(),
            });
        }
        self.find_face(name).map(|f| vec![f.seg])
    }

    // ---- Anchors ----

    /// A face as an anchor. Its frame has its origin at the bottom-left corner as seen from outside, x from left to right,
    /// y up and z out toward the viewer (4.3). It runs between the corners of the path's own vertices on its side, and up
    /// to `top`, the resolved nominal top of the segment. Joints, voids and caps do not change it.
    pub fn face_anchor(&self, face: FaceId, top: f64) -> Option<Anchor> {
        let seg = self.member.segs.get(face.seg)?;
        let (left, right) = face_ends(seg, face.side)?;
        let x = (right - left).normalized()?;
        let base = self.member.base;
        Some(Anchor {
            name: self.face_name(face.seg, face.side),
            class: AnchorClass::Face,
            owner: self.member.inst,
            frame: Frame {
                origin: left.with_z(base),
                x: x.with_z(0.0),
                y: V3::Z,
                z: normal(seg, face.side).with_z(0.0),
            },
            extent: V2::new((right - left).length(), top - base),
            host: HostForm::Slab {
                thickness: seg.left + seg.right,
            },
        })
    }

    /// The standard anchors that are no face of a segment (4.3): "the corners and centre of the plan bounding box in the
    /// block's own frame, at its base", `sw` being the low-x, low-y one, and `top_face` and `bottom_face`, the nominal top
    /// and underside, as large as that box. `top` is the highest resolved nominal top.
    pub fn plan_anchor(&self, name: &str, top: f64) -> Option<Anchor> {
        let own = Frame {
            origin: self.frame.origin.xy().with_z(0.0),
            ..self.frame
        };
        let box_of = |f: &Frame| plan_bounds(&self.member, f);
        let b = box_of(&own);
        let corner = match name {
            "sw" => Some(b.min),
            "se" => Some(V2::new(b.max.x, b.min.y)),
            "ne" => Some(b.max),
            "nw" => Some(V2::new(b.min.x, b.max.y)),
            "center" => Some((b.min + b.max) * 0.5),
            _ => None,
        };
        // An anchor of a mirrored block is an ordinary right-handed frame all the same.
        let right = own.y.cross(own.z);
        let base = self.member.base;
        let (class, frame, extent) = match (corner, name) {
            (Some(at), _) => {
                let frame = Frame {
                    origin: own.point(at.with_z(0.0)).xy().with_z(base),
                    x: right,
                    ..own
                };
                (AnchorClass::Point, frame, V2::ZERO)
            }
            // Seen from above north is up, and from below it is down.
            (None, "top_face" | "bottom_face") => {
                let (z, y) = if name == "top_face" {
                    (top, 1.0)
                } else {
                    (base, -1.0)
                };
                let mut frame = Frame {
                    x: right,
                    y: own.y * y,
                    z: own.z * y,
                    ..own
                };
                let b = box_of(&frame);
                frame.origin = frame.point(b.min.with_z(0.0)).xy().with_z(z);
                (AnchorClass::Face, frame, b.max - b.min)
            }
            _ => return None,
        };
        Some(Anchor {
            name: name.into(),
            class,
            owner: self.member.inst,
            frame,
            extent,
            host: HostForm::None,
        })
    }

    /// `top_path` along one segment (8.2): the line in the middle of the body at the nominal top, on which blocks `on` the
    /// wall stand. Its x is the direction of travel, and its z is up.
    pub fn top_path(&self, seg: usize, top: f64) -> Option<Anchor> {
        let s = self.member.segs.get(seg)?;
        let u = direction(s);
        let middle = s.a + u.perp() * ((s.left - s.right) / 2.0);
        Some(Anchor {
            name: "top_path".into(),
            class: AnchorClass::Edge,
            owner: self.member.inst,
            frame: Frame {
                origin: middle.with_z(top),
                x: u.with_z(0.0),
                y: u.perp().with_z(0.0),
                z: V3::Z,
            },
            extent: V2::new((s.b - s.a).length(), 0.0),
            host: HostForm::None,
        })
    }

    /// The vertices that have names: `<label>.start`, `<label>.end`, and `start` and `end` of an open path.
    pub fn find_vertex(&self, name: &str) -> Option<V2> {
        let segs = &self.member.segs;
        match name {
            "start" if !self.closed => return segs.first().map(|s| s.a),
            "end" if !self.closed => return segs.last().map(|s| s.b),
            _ => {}
        }
        let (edge, end) = name.rsplit_once('.')?;
        let (seg, _) = self.edge_by_name(edge)?;
        let seg = segs.get(seg)?;
        match end {
            "start" => Some(seg.a),
            "end" => Some(seg.b),
            _ => None,
        }
    }

    /// `W-PATH-OPEN`: "an open path whose ends lie within one wall thickness of each other". The distance between them.
    pub fn nearly_closed(&self) -> Option<f64> {
        let (first, last) = (self.member.segs.first()?, self.member.segs.last()?);
        let gap = (last.b - first.a).length();
        let reach = (first.left + first.right).max(last.left + last.right);
        (!self.closed && self.member.segs.len() > 1 && gap <= reach).then_some(gap)
    }

    /// `W-PATH-OPEN`. The caller adds the subject and the location to this and the next.
    pub fn open_warning(&self) -> Option<Diag> {
        let gap = message_millimetres(self.nearly_closed()?);
        let message = format!(
            "the two ends of this path are {gap} apart, less than one thickness: is it meant to be closed?"
        );
        Some(diag(codes::W_PATH_OPEN, Severity::Warning, message))
    }

    /// `W-EDGE-INDEX`, for a face that was named by its number.
    pub fn index_warning(&self, face: FaceId) -> Option<Diag> {
        let name = format!("e{}", face.seg);
        let message = format!(
            "`{name}` is the number of an edge: a vertex put in before it makes it another edge. A label stays with its edge"
        );
        face.by_index
            .then(|| diag(codes::W_EDGE_INDEX, Severity::Warning, message))
    }
}

/// `W-ON-OUTSIDE` (4.2), for a block placed by a tuple `on` another: `at` is the tuple, read from the origin of the other,
/// and `bounds` the other's plan bounds in its own frame, as from [`plan_bounds`]. It is given where the place lies outside
/// them and the origin does too. The caller adds the subject, the location and the fix `<name>.sw + (…)`.
pub fn outside_warning(name: &str, bounds: &Rect2, at: V2) -> Option<Diag> {
    let outside = |p: V2| {
        p.x < bounds.min.x - T_ON
            || p.x > bounds.max.x + T_ON
            || p.y < bounds.min.y - T_ON
            || p.y > bounds.max.y + T_ON
    };
    if !(outside(at) && outside(V2::ZERO)) {
        return None;
    }
    let message = format!(
        "this place is not on `{name}`, whose own origin lies outside it: measured from its corner it would be `{name}.sw + (…)`"
    );
    Some(diag(codes::W_ON_OUTSIDE, Severity::Warning, message))
}

/// The top each segment of a member has: its own if the edge states one, else the member's, else what the rule of 4.5 made
/// of `auto` for that segment. `Standing::of_member` of the stairs wants the last of these, and the joints all of them.
pub fn seg_tops(member: &PlanMember, auto: impl Fn(usize) -> f64) -> Vec<f64> {
    let segs = member.segs.iter().enumerate();
    segs.map(|(i, s)| s.top.or(member.top).unwrap_or_else(|| auto(i)))
        .collect()
}

/// The nominal plan footprint: the strips, which are disjoint as they are.
pub fn footprint(member: &PlanMember) -> Region2 {
    let strips = member.segs.iter().map(|s| &s.strip);
    let pieces = strips.chain(&member.mass);
    Region2 {
        pieces: pieces
            .map(|p| {
                p.iter()
                    .map(|v| [to_lattice(v.x), to_lattice(v.y)])
                    .collect()
            })
            .collect(),
    }
}

/// The plan bounds of a member in a frame: what `W-ON-OUTSIDE` compares a position with (4.2).
pub fn plan_bounds(member: &PlanMember, frame: &Frame) -> Rect2 {
    let strips = member.segs.iter().map(|s| &s.strip);
    let corners = strips.chain(&member.mass).flatten();
    Rect2::from_points(corners.map(|v| frame.local_point(v.with_z(0.0)).xy()))
}

/// The direction of travel along a segment.
pub(in crate::kinds) fn direction(seg: &MemberSeg) -> V2 {
    (seg.b - seg.a).normalized().unwrap_or(V2::ZERO)
}

/// The way a face looks, out of the body.
pub(in crate::kinds) fn normal(seg: &MemberSeg, side: WallSide) -> V2 {
    let left = direction(seg).perp();
    match side {
        WallSide::Right => -left,
        WallSide::Left => left,
    }
}

/// The plane of a face, its normal out of the body. Whatever is cut by the face is cut by this value (4.6 rule 4).
pub fn face_plane(seg: &MemberSeg, side: WallSide) -> Plane {
    let n = normal(seg, side);
    let off = match side {
        WallSide::Right => seg.right,
        WallSide::Left => seg.left,
    };
    Plane {
        n: n.with_z(0.0),
        d: n.dot(seg.a) + off,
    }
}

/// The ends of a face, left and right as seen from outside it.
pub fn face_ends(seg: &MemberSeg, side: WallSide) -> Option<(V2, V2)> {
    match (side, seg.strip.as_slice()) {
        (WallSide::Right, [ra, rb, _, _]) => Some((*ra, *rb)),
        (WallSide::Left, [_, _, lb, la]) => Some((*lb, *la)),
        _ => None,
    }
}

/// The eight compass words, as directions in a frame whose north is +y.
pub fn compass(word: &str) -> Option<V2> {
    const S: f64 = std::f64::consts::FRAC_1_SQRT_2;
    let (x, y) = match word {
        "east" => (1.0, 0.0),
        "northeast" => (S, S),
        "north" => (0.0, 1.0),
        "northwest" => (-S, S),
        "west" => (-1.0, 0.0),
        "southwest" => (-S, -S),
        "south" => (0.0, -1.0),
        "southeast" => (S, -S),
        _ => return None,
    };
    Some(V2::new(x, y))
}
