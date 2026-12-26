//! Work package: Walls and openings. Implements `door`, `window`, `opening` and `skylight` (4.4, 8.2): where a hosted block
//! lies in its host's face, the void it takes from the host, what it builds in that void, and the room its leaf swings in.
//!
//! Everything here is a pure function. Lengths along and up a face are in the frame of the face as seen from outside: x from
//! left to right, y up, z out to the viewer (4.3). A void is laid by [`Rough::lay`], held to its host by [`Host::admit`], and
//! filled by [`DoorSpec::build`], [`WindowSpec::build`] or [`SkylightSpec::build`].

use libm::{cos, hypot, sin};

use crate::class::class_table;
use crate::diag::{codes, Diag, Severity};
use crate::eval::{Anchor, HostForm};
use crate::ids::{InstId, MaterialId, Sym};
use crate::kernel::poly::{clip_ring, pairs, ring_area, ring_perimeter, ring_width};
use crate::kernel::{Cell, ConvexRegion, Region2, Solid};
use crate::kinds::glazing::{
    admit as admit_framed, all_bays, bay_start, bay_width, is_framed, under_head, whole_bays, GLASS,
};
use crate::kinds::roof::skylight::{place_skylight, FaceRect, InTheWay};
use crate::kinds::wall::members::diag;
use crate::kinds::{
    AnchorClass, Catalog, Claim, Clearance, ClearanceKind, Part, RoofFace, RoofLayout, VoidRole,
};
use crate::num::{from_lattice, Frame, Plane, MIN_FEATURE, TOL, T_IN, V2, V3};
use crate::units::{message_metres, message_millimetres};
use crate::value::{FacePos, Path2};

/// Adds what this file defines to the catalogue (15.2). Nothing yet: the kinds need the engine they are bound to.
pub fn register(cat: &mut Catalog) {}

/// The stop on the latch jamb of a hinged door (8.2).
pub const STOP: f64 = 0.012;

/// How deep the frame of a window is, where its wall is that thick.
const FRAME_DEPTH: f64 = 0.1;

/// The width of the members of a sash, and of the frame of a skylight.
const SASH: f64 = 0.04;
const SKYLIGHT_FRAME: f64 = 0.05;

/// How far the glass of a skylight lies below the top of its frame.
const GLASS_REBATE: f64 = 0.01;

/// How thick a sill board is, and how far a casing stands out from the wall.
const SILL_BOARD: f64 = 0.03;
const CASING_DEPTH: f64 = 0.02;

/// An overhead door has panels of about this height, with a groove between them.
const PANEL: f64 = 0.525;
const GROOVE: f64 = 0.006;

/// How far a void of full height goes on above its host, so that no plane of it lies on the host's top.
const CLEAR_OF_TOP: f64 = 0.1;

/// The swing of a leaf is drawn with this many wedges to the quarter turn.
const WEDGES: u32 = 6;

/// What rounding to the lattice may take from the reach of a wedge.
const SNAP: f64 = 1.0e-5;

/// The least area two polygons share when they lie over one another and do not only touch.
const A_TOUCH: f64 = 1.0e-6;

// ---- What is refused ----

/// Why a hosted block is not built.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

impl Refusal {
    pub(super) fn new(code: &'static str, message: impl Into<String>) -> Refusal {
        Refusal {
            code,
            message: message.into(),
        }
    }

    /// The caller adds the subject and the location.
    pub fn diag(&self) -> Diag {
        diag(self.code, Severity::Error, self.message.clone())
    }
}

/// A length in a message: millimetres below a metre.
pub(super) fn say(m: f64) -> String {
    if m.abs() < 1.0 {
        message_millimetres(m)
    } else {
        message_metres(m, 3)
    }
}

/// Holds a value between two limits. An upper one that is infinite is none.
pub(super) fn range(what: &str, value: f64, low: f64, high: f64) -> Result<(), Refusal> {
    if value.is_finite() && value >= low && value <= high {
        return Ok(());
    }
    let limits = if high.is_finite() {
        format!("it may be from {} to {}", say(low), say(high))
    } else {
        format!("it has to be at least {}", say(low))
    };
    let message = format!("{what} is {}; {limits}", say(value));
    Err(Refusal::new(codes::E_RANGE, message))
}

// ---- Positions in a face (4.3, 4.4) ----

/// A `Height`: a length above the base line of the face, or an absolute elevation (4.4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Up {
    Length(f64),
    Elev(f64),
}

impl Up {
    /// How far up an upright face that is.
    fn on(self, face: &Anchor) -> f64 {
        match self {
            Up::Length(l) => l,
            Up::Elev(z) => z - face.frame.origin.z,
        }
    }
}

/// Where a position is on a face: the guest's centre along it and, when the position says so, up it. `reversed`: seen from
/// outside, the path of the face runs from right to left, as it does on an inside face. That tells `start` from `left`.
pub fn position(
    pos: &FacePos,
    width: f64,
    face: &Anchor,
    reversed: bool,
) -> Result<(f64, Option<f64>), Refusal> {
    let length = face.extent.x;
    let left = |d: f64| d + width / 2.0;
    let right = |d: f64| length - d - width / 2.0;
    let u = match pos {
        FacePos::Center => length / 2.0,
        FacePos::At(d) => *d,
        FacePos::Left(d) => left(*d),
        FacePos::Right(d) => right(*d),
        FacePos::Start(d) if reversed => right(*d),
        FacePos::Start(d) => left(*d),
        FacePos::End(d) if reversed => left(*d),
        FacePos::End(d) => right(*d),
        FacePos::From(p, d) => face.frame.local_point(*p).x + d,
        FacePos::Spread(i, n) if i < n => (f64::from(*i) + 0.5) / f64::from(*n) * length,
        FacePos::Spread(i, n) => {
            let message = format!("`spread({i}, {n})` has no such place: the first number runs from 0 and stays below the second");
            return Err(Refusal::new(codes::E_RANGE, message));
        }
        FacePos::Bay(i) => {
            // A guest of several bays takes this one and those to the right of it.
            bay_start(face, *i)? + width / 2.0
        }
        FacePos::Offset(of, d) => {
            let (u, v) = position(of, width, face, reversed)?;
            return Ok((u + d, v));
        }
        FacePos::Uv(of, v, percent) => {
            let (u, _) = position(of, width, face, reversed)?;
            let v = if *percent { v * face.extent.y } else { *v };
            return Ok((u, Some(v)));
        }
    };
    Ok((u, None))
}

/// A face as it was before it was mirrored: seen in a mirror that stands across the middle of it. Its frame is a reflection.
fn in_mirror(face: &Anchor) -> Anchor {
    let length = face.extent.x;
    let mut out = face.clone();
    out.frame.origin = face.frame.point(V3::X * length);
    out.frame.x = -face.frame.x;
    if let HostForm::Framed { bays, .. } = &mut out.host {
        bays.reverse();
        for b in bays {
            *b = length - *b;
        }
    }
    out
}

/// `position` for a guest that is mirrored together with its host (4.2 rule 3): `left` and `right`, `start` and `end`
/// exchange, and what is counted or measured from one end is so from the other.
pub fn position_of(
    pos: &FacePos,
    width: f64,
    face: &Anchor,
    reversed: bool,
    mirrored: bool,
) -> Result<(f64, Option<f64>), Refusal> {
    if !mirrored {
        return position(pos, width, face, reversed);
    }
    let (u, v) = position(pos, width, &in_mirror(face), reversed)?;
    Ok((face.extent.x - u, v))
}

// ---- The void ----

/// The hole a hosted block takes from its host: its profile between the face and the back of the host, and no further.
#[derive(Clone, Debug, PartialEq)]
pub struct Void {
    pub owner: InstId,
    /// the frame of the host's face
    pub frame: Frame,
    /// how deep it goes in from the face
    pub depth: f64,
    /// a niche ends inside the host
    pub niche: bool,
    /// its range along the face and up it: `rough_width` and `rough_height`
    pub u: [f64; 2],
    pub v: [f64; 2],
    /// the profile, as convex polygons in the plane of the face
    pub profile: Vec<Vec<V2>>,
    /// what the class asks the host to have beyond the left, right, bottom and top edge
    pub margins: [f64; 4],
    /// it takes whole bays of a run of glazing, from mullion to mullion
    pub framed: bool,
    /// the guest is mirrored together with its host, and what it builds is the mirror image
    pub mirrored: bool,
}

pub(super) fn rectangle([u0, u1]: [f64; 2], [v0, v1]: [f64; 2]) -> Vec<V2> {
    vec![
        V2::new(u0, v0),
        V2::new(u1, v0),
        V2::new(u1, v1),
        V2::new(u0, v1),
    ]
}

/// The plane through an edge of a profile, square to the face, its normal to the right of travel. The pieces on the two
/// sides of an edge get the same plane, bit for bit.
fn through_edge(frame: &Frame, a: V2, b: V2) -> Option<Plane> {
    let ordered = (a.x, a.y) <= (b.x, b.y);
    let (p, q) = if ordered { (a, b) } else { (b, a) };
    let n = -(q - p).normalized()?.perp();
    let plane = Plane::through(frame.point(p.with_z(0.0)), frame.vector(n.with_z(0.0)));
    Some(if ordered { plane } else { plane.flipped() })
}

impl Void {
    /// The same void in the mirror image of a face `length` long that it was laid in.
    fn back_from_mirror(mut self, face: &Anchor) -> Void {
        let length = face.extent.x;
        let [u0, u1] = self.u;
        let [left, right, bottom, top] = self.margins;
        self.frame = face.frame;
        self.u = [length - u1, length - u0];
        self.margins = [right, left, bottom, top];
        for ring in &mut self.profile {
            ring.reverse();
            for p in ring {
                p.x = length - p.x;
            }
        }
        self.mirrored = true;
        self
    }

    /// The frame a guest is built in, in which its void has the same range: that of the face, or for a mirrored guest its
    /// reflection across the middle of the void. A kind does not know of mirrors (4.2 rule 1).
    fn guest_frame(&self) -> Frame {
        let f = self.frame;
        if !self.mirrored {
            return f;
        }
        Frame {
            origin: f.point(V3::X * (self.u[0] + self.u[1])),
            x: -f.x,
            ..f
        }
    }

    pub fn rough_width(&self) -> f64 {
        self.u[1] - self.u[0]
    }

    pub fn rough_height(&self) -> f64 {
        self.v[1] - self.v[0]
    }

    /// The region to take from the host. "A void region is always bounded" (4.4).
    pub fn region(&self) -> Vec<ConvexRegion> {
        let f = &self.frame;
        let ends = [
            Plane::through(f.origin, f.z),
            Plane::through(f.point(V3::new(0.0, 0.0, -self.depth)), -f.z),
        ];
        let sides = |ring: &Vec<V2>| ConvexRegion {
            planes: pairs(ring)
                .filter_map(|(a, b)| through_edge(f, a, b))
                .chain(ends)
                .collect(),
        };
        self.profile.iter().map(sides).collect()
    }

    /// The claim on the host whose face this is.
    pub fn claim(&self, target: InstId, face: Sym) -> Claim {
        Claim {
            target,
            region: self.region(),
            role: match (self.framed, self.niche) {
                (true, _) => VoidRole::Bay,
                (false, true) => VoidRole::Niche,
                (false, false) => VoidRole::Opening,
            },
            face: Some(face),
        }
    }

    /// What a guest that reaches below its host takes from a wall-like block there (4.4), whose segment under the guest has
    /// this face and is built up to `top`: from the sill of the void to its head between the planes of its jambs, through
    /// the block from face to face, wherever in that the host stands. None where the void ends above the block, or the
    /// block does not run along the host.
    pub fn claim_below(&self, target: InstId, face: &Anchor, top: f64) -> Option<Claim> {
        let HostForm::Slab { thickness } = face.host else {
            return None;
        };
        let (f, g) = (&self.frame, &face.frame);
        let [low, high] = self.v.map(|v| f.origin.z + v);
        if low >= top - TOL || g.z.dot(f.z).abs() < 0.5 {
            return None;
        }
        let planes = vec![
            Plane::through(f.point(V3::X * self.u[0]), -f.x),
            Plane::through(f.point(V3::X * self.u[1]), f.x),
            Plane::through(V3::Z * low, -V3::Z),
            Plane::through(V3::Z * high, V3::Z),
            Plane::through(g.origin, g.z),
            Plane::through(g.point(V3::Z * -thickness), -g.z),
        ];
        Some(Claim {
            target,
            region: vec![ConvexRegion { planes }],
            role: VoidRole::Support,
            face: None,
        })
    }

    /// The edge of the void at a height up the face, from left to right: `threshold`, `sill_edge` and `head_edge` (8.2).
    pub fn edge(&self, name: &str, v: f64) -> Anchor {
        Anchor {
            name: name.into(),
            class: AnchorClass::Edge,
            owner: self.owner,
            frame: Frame {
                origin: self.frame.point(V3::new(self.u[0], v, 0.0)),
                ..self.frame
            },
            extent: V2::new(self.rough_width(), 0.0),
            host: HostForm::None,
        }
    }

    /// The bands beside the void that the host has to fill (12.3 H1), with the name of the side each is on and
    /// its width.
    fn ring(&self) -> Vec<(&'static str, f64, Vec<V2>)> {
        let ([u0, u1], [v0, v1]) = (self.u, self.v);
        let [left, right, bottom, top] = self.margins;
        let up = [v0 - bottom, v1 + top];
        [
            ("left", left, rectangle([u0 - left, u0], up)),
            ("right", right, rectangle([u1, u1 + right], up)),
            ("bottom", bottom, rectangle([u0, u1], [v0 - bottom, v0])),
            ("top", top, rectangle([u0, u1], [v1, v1 + top])),
        ]
        .into_iter()
        .filter(|(_, margin, _)| *margin > 0.0)
        .collect()
    }

    fn grown(&self) -> ([f64; 2], [f64; 2]) {
        let [left, right, bottom, top] = self.margins;
        (
            [self.u[0] - left, self.u[1] + right],
            [self.v[0] - bottom, self.v[1] + top],
        )
    }
}

/// How tall a hosted block is: a length, or up to a head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tall {
    Height(f64),
    Head(Up),
}

/// A rough opening before it has a place: what a kind asks of [`Rough::lay`].
#[derive(Clone, Copy, Debug)]
struct Rough<'a> {
    /// how it is called in a message, and its class
    class: &'static str,
    at: &'a FacePos,
    width: f64,
    tall: Tall,
    /// what the frame adds over the head
    over: f64,
    sill: Option<Up>,
    /// the sill where neither `sill` nor `v` is given, up the face
    default_sill: f64,
}

/// The margins of a class (8.6). A class the table does not know asks for nothing.
fn margins_of(class: &str) -> [f64; 4] {
    let spec = class_table().into_iter().find(|c| *c.name == *class);
    spec.map_or([0.0; 4], |c| c.margins.map(|m| m.metres()))
}

fn both(class: &str) -> Refusal {
    Refusal::new(
        codes::E_PARAM_BOTH,
        format!("the {class} has its height on the face from `at` and from `sill` as well; give one of them"),
    )
}

impl Rough<'_> {
    fn lay(&self, host: &Host, owner: InstId) -> Result<Void, Refusal> {
        host.lay(|host| self.laid(host, owner))
    }

    fn laid(&self, host: &Host, owner: InstId) -> Result<Void, Refusal> {
        let class = self.class;
        let (u, v) = position(self.at, self.width, host.face, host.reversed)?;
        let height = |from: f64| match self.tall {
            Tall::Height(h) => h + self.over,
            Tall::Head(head) => head.on(host.face) + self.over - from,
        };
        let bottom = match (self.sill, v) {
            (Some(_), Some(_)) => return Err(both(class)),
            (Some(sill), None) => sill.on(host.face),
            (None, None) => self.default_sill,
            // The centre is given: up to a head it is half the height below that.
            (None, Some(v)) => match self.tall {
                Tall::Height(h) => v - (h + self.over) / 2.0,
                Tall::Head(_) => v - height(v),
            },
        };
        let height = height(bottom);
        if !(self.width >= MIN_FEATURE && height >= MIN_FEATURE) {
            let message = format!(
                "the {class} comes out {} wide and {} high; is its head above its sill?",
                say(self.width),
                say(height)
            );
            return Err(Refusal::new(codes::E_RANGE, message));
        }
        let framed = is_framed(host.face);
        let u = if framed {
            whole_bays(host.face, u, self.width, class)?
        } else {
            [u - self.width / 2.0, u + self.width / 2.0]
        };
        let v = [bottom, bottom + height];
        Ok(Void {
            owner,
            frame: host.face.frame,
            depth: host.thickness()?,
            niche: false,
            u,
            v,
            profile: vec![rectangle(u, v)],
            // "The mullions stay": between them there is no wall to ask for.
            margins: if framed { [0.0; 4] } else { margins_of(class) },
            framed,
            mirrored: false,
        })
    }
}

// ---- The host ----

/// The face a block is placed `in`, and what is known of its owner.
#[derive(Clone, Copy, Debug)]
pub struct Host<'a> {
    pub face: &'a Anchor,
    /// seen from outside, the path of the face runs from right to left
    pub reversed: bool,
    /// the guest and the host stand under the same mirrors, and their number is odd (4.2 rule 3). A guest outside the mirror
    /// that its host is under sees an ordinary face, and this is false
    pub mirrored: bool,
    /// the elevation of the floor a door stands on (4.4): the base of the host, or of the lowest wall-like block under it
    pub floor: f64,
    /// the shell of the host
    pub built: &'a [Cell],
    /// the voids already in it, whichever of its faces they were placed in
    pub voids: &'a [Void],
    /// the walls that are joined to it
    pub joined: &'a [(InstId, &'a [Cell])],
}

/// What of a convex polygon no other one covers.
fn uncovered(ring: &[V3], covers: &[Vec<V3>]) -> Vec<Vec<V3>> {
    let mut rest = vec![ring.to_vec()];
    for cover in covers {
        let mut next = Vec::new();
        for mut part in rest {
            let whole = part.clone();
            let mut out = Vec::new();
            for (a, b) in pairs(cover) {
                let n = (b - a).cross(V3::Z);
                out.push(clip_ring(&part, |p| -n.dot(p - a)));
                part = clip_ring(&part, |p| n.dot(p - a));
            }
            if ring_area(&part, V3::Z) > 0.0 {
                next.extend(out.into_iter().filter(|r| ring_area(r, V3::Z) > 0.0));
            } else {
                next.push(whole);
            }
        }
        rest = next;
    }
    rest
}

/// Whether some convex polygons, counter-clockwise, leave nothing of another one bare.
pub(super) fn is_covered(ring: &[V2], covers: &[Vec<V3>]) -> bool {
    let bare = uncovered(&flat(ring), covers);
    bare.iter().all(|r| ring_width(r, V3::Z) <= TOL)
}

/// The area two convex polygons have in common.
fn shared(a: &[V3], b: &[V3]) -> f64 {
    let part = pairs(b).fold(a.to_vec(), |part, (p, q)| {
        let n = (q - p).cross(V3::Z);
        clip_ring(&part, |v| n.dot(v - p))
    });
    ring_area(&part, V3::Z)
}

fn flat(ring: &[V2]) -> Vec<V3> {
    ring.iter().map(|p| p.with_z(0.0)).collect()
}

/// The faces of some cells that lie `at` along the z of a frame and look its way (`up` 1) or the other (-1), as polygons
/// counter-clockwise in its x and y.
pub(super) fn faces_on<'a>(
    cells: impl IntoIterator<Item = &'a Cell>,
    f: &Frame,
    at: f64,
    up: f64,
) -> Vec<Vec<V3>> {
    let mut out = Vec::new();
    for cell in cells {
        for (face, plane) in cell.sides() {
            let ring: Vec<V3> = cell.ring(face).map(|p| f.local_point(p.to_v3())).collect();
            let on = ring.iter().all(|p| (p.z - at).abs() <= T_IN);
            if !on || plane.n.dot(f.z) * up < 0.5 {
                continue;
            }
            let mut ring: Vec<V3> = ring.iter().map(|p| p.xy().with_z(0.0)).collect();
            if ring_area(&ring, V3::Z) < 0.0 {
                ring.reverse();
            }
            out.push(ring);
        }
    }
    out
}

impl Host<'_> {
    /// Lays a guest in the face as it was written: in a mirrored host in the image of the face, and then turned back.
    fn lay(&self, lay: impl FnOnce(&Host) -> Result<Void, Refusal>) -> Result<Void, Refusal> {
        if !self.mirrored {
            return lay(self);
        }
        let face = in_mirror(self.face);
        let host = Host {
            face: &face,
            mirrored: false,
            ..*self
        };
        lay(&host).map(|v| v.back_from_mirror(self.face))
    }

    /// How thick a slab the face is one side of.
    fn thickness(&self) -> Result<f64, Refusal> {
        match self.face.host {
            HostForm::Slab { thickness } | HostForm::Sloped { thickness, .. } => Ok(thickness),
            HostForm::Framed { depth, .. } => Ok(depth),
            _ => Err(Refusal::new(
                codes::E_ANCHOR,
                format!(
                    "`{}` is not a face that something can be placed in this way",
                    self.face.name
                ),
            )),
        }
    }

    /// How far up the face the host is built between two places along it.
    fn built_top(&self, [u0, u1]: [f64; 2]) -> Option<f64> {
        let f = &self.face.frame;
        let side = |u: f64, way: f64| Plane::through(f.point(V3::X * u), f.x * way);
        let between = ConvexRegion {
            planes: vec![side(u0, -1.0), side(u1, 1.0)],
        };
        let part = Solid {
            cells: self.built.to_vec(),
        }
        .clip(&between);
        let tops = part.cells.iter().flat_map(|c| &c.verts);
        tops.map(|p| f.local_point(p.to_v3()).y).reduce(f64::max)
    }

    /// Whether a void may be where it is (4.4): along the face within the segment it was placed in, up it within the host as
    /// built, with the margins of its class on the face and on the back; clear of the other voids; and not across the end of
    /// a wall that is joined to the host there. The checker proves the same of the built model (12.3 H1).
    pub fn admit(&self, void: &Void, name: &str) -> Result<(), Refusal> {
        let face = self.face;
        if void.framed {
            return admit_framed(self, void, name);
        }
        let off = |message: String| Err(Refusal::new(codes::E_OPENING_OFF_FACE, message));
        // The face of a floor has no left and right end: there only what is built counts.
        if face.frame.z.z.abs() < 0.5 {
            let ends = [
                ("left", void.u[0], void.margins[0]),
                ("right", face.extent.x - void.u[1], void.margins[1]),
            ];
            for (side, room, margin) in ends {
                if room < -TOL {
                    return off(format!(
                        "the {name} goes {} past the {side} end of `{}`, which is {} long",
                        say(-room),
                        face.name,
                        say(face.extent.x)
                    ));
                }
                if room < margin - TOL {
                    return off(format!(
                        "the {name} is {} from the {side} end of `{}`; it needs {} of wall beside it",
                        say(room),
                        face.name,
                        say(margin)
                    ));
                }
            }
        }
        for other in self.voids {
            self.clear_of(void, other, name)?;
        }

        let thickness = self.thickness()?;
        let mut planes = vec![("the face", 0.0, 1.0)];
        if !void.niche {
            planes.push(("the back", -thickness, -1.0));
        }
        let profile: Vec<Vec<V3>> = void.profile.iter().map(|r| flat(r)).collect();
        for (plane, at, up) in planes {
            for (_, cells) in self.joined {
                // What butts a face looks at it.
                let butts = faces_on(cells.iter(), &face.frame, at, -up);
                let mut met = butts
                    .iter()
                    .flat_map(|b| profile.iter().map(|p| shared(p, b)));
                if met.any(|area| area > A_TOUCH) {
                    return off(format!(
                        "the {name} lies across the joint with a wall that meets {plane} of `{}`",
                        face.name
                    ));
                }
            }
            let there = faces_on(self.built, &face.frame, at, up);
            let met = |p: &Vec<V3>| there.iter().any(|t| shared(p, t) > A_TOUCH);
            if !profile.iter().any(met) {
                return off(format!(
                    "the {name} is where `{}` has no wall on {plane}",
                    face.name
                ));
            }
            // Below the foot of the host the void goes on in what that stands on.
            let foot = there
                .iter()
                .flatten()
                .map(|p| p.y)
                .fold(f64::INFINITY, f64::min);
            // The side named is the one with the greatest share of its band open: at a corner the bands beside it are too.
            let mut worst: Option<(f64, &str, f64)> = None;
            for (side, margin, ring) in void.ring() {
                let ring = clip_ring(&flat(&ring), |p| {
                    if void.margins[2] > 0.0 {
                        -1.0
                    } else {
                        foot - p.y
                    }
                });
                let bare = uncovered(&ring, &there);
                let open: f64 = bare.iter().map(|r| ring_area(r, V3::Z)).sum();
                // The checker goes by the area; a corner that sticks out is little of that, and is refused here all the same.
                let wide = bare.iter().any(|r| ring_width(r, V3::Z) > TOL);
                let share = open / ring_area(&ring, V3::Z);
                let refused = wide || open > ring_perimeter(&ring) * T_IN;
                if refused && worst.is_none_or(|w| share > w.0) {
                    worst = Some((share, side, margin));
                }
            }
            if let Some((_, side, margin)) = worst {
                return off(format!(
                    "the {name} has less than {} of wall beyond its {side} edge on {plane} of `{}`",
                    say(margin),
                    face.name
                ));
            }
        }
        Ok(())
    }

    /// Whether two voids in one host leave each other their margins.
    fn clear_of(&self, void: &Void, other: &Void, name: &str) -> Result<(), Refusal> {
        // The other may have been placed in the other face, whose x runs the other way.
        let here = |p: &V2| {
            let p = other.frame.point(p.with_z(0.0));
            self.face.frame.local_point(p).xy()
        };
        let place = |rings: &[Vec<V2>]| -> Vec<Vec<V3>> {
            let turned = |r: &Vec<V2>| {
                let mut ring: Vec<V3> = r.iter().map(|p| here(p).with_z(0.0)).collect();
                if ring_area(&ring, V3::Z) < 0.0 {
                    ring.reverse();
                }
                ring
            };
            rings.iter().map(turned).collect()
        };
        // A void in another segment of the path has nothing to do with this one.
        if self.face.frame.z.dot(other.frame.z).abs() < 1.0 - 1.0e-9 {
            return Ok(());
        }
        // Nor has one that goes in from the other face and ends before this one does.
        let deep = |v: &Void| {
            let z = |at: f64| {
                let p = v.frame.point(V3::Z * at);
                self.face.frame.local_point(p).z
            };
            let (face, back) = (z(0.0), z(-v.depth));
            [face.min(back), face.max(back)]
        };
        let ([a0, a1], [b0, b1]) = (deep(void), deep(other));
        if a1.min(b1) - a0.max(b0) <= TOL {
            return Ok(());
        }
        let own: Vec<Vec<V3>> = void.profile.iter().map(|r| flat(r)).collect();
        let theirs = place(&other.profile);
        let meet = |a: &[Vec<V3>], b: &[Vec<V3>]| {
            a.iter().any(|a| b.iter().any(|b| shared(a, b) > A_TOUCH))
        };
        if meet(&own, &theirs) {
            return Err(Refusal::new(
                codes::E_OPENING_OVERLAP,
                format!(
                    "the {name} overlaps another opening in `{}`",
                    self.face.name
                ),
            ));
        }
        let ring = |v: &Void| {
            let (u, v) = v.grown();
            vec![rectangle(u, v)]
        };
        let grown: Vec<Vec<V3>> = ring(void).iter().map(|r| flat(r)).collect();
        let their_ring = place(&ring(other));
        let has_ring = |v: &Void| v.margins.iter().any(|m| *m > 0.0);
        if (has_ring(void) && meet(&grown, &theirs)) || (has_ring(other) && meet(&their_ring, &own))
        {
            let most = |v: &Void| v.margins.iter().copied().fold(0.0, f64::max);
            return Err(Refusal::new(
                codes::E_OPENING_OVERLAP,
                format!(
                    "the {name} is too near to another opening in `{}`: there have to be {} of wall between them",
                    self.face.name,
                    say(most(void).max(most(other)))
                ),
            ));
        }
        Ok(())
    }
}

/// The width between the mullions of the bay a position is in, where the host is a run of glazing.
fn room(at: &FacePos, host: &Host) -> Result<Option<f64>, Refusal> {
    let (u, _) = position_of(at, 0.0, host.face, host.reversed, host.mirrored)?;
    Ok(bay_width(host.face, u))
}

// ---- What is built in a void ----

/// The materials of the roles of a hosted block (4.8).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Materials {
    pub frame: MaterialId,
    pub leaf: MaterialId,
    pub glass: MaterialId,
}

/// What a door, a window or a skylight builds, beside its void.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Guest {
    /// one part per role: `frame`, `leaf`, `glass`
    pub parts: Vec<Part>,
    /// the room the leaf of a hinged door swings in
    pub swing: Option<Clearance>,
    /// `clear_width` of a door
    pub clear_width: Option<f64>,
}

type Range = [f64; 2];

/// Boxes in the frame of a face, by role.
struct Joinery {
    frame: Frame,
    name: &'static str,
    parts: Vec<(&'static str, Vec<Cell>)>,
    /// the first role that came out too thin
    thin: Option<&'static str>,
}

impl Joinery {
    fn new(frame: Frame, name: &'static str) -> Joinery {
        Joinery {
            frame,
            name,
            parts: Vec::new(),
            thin: None,
        }
    }

    fn bar(&mut self, role: &'static str, u: Range, v: Range, z: Range) {
        let f = &self.frame;
        let axis = |way: V3, [from, to]: Range| {
            [(from, -1.0), (to, 1.0)]
                .map(|(at, s)| Plane::through(f.point(way * at), f.vector(way * s)))
        };
        let planes = [axis(V3::X, u), axis(V3::Y, v), axis(V3::Z, z)].concat();
        let thick = [u, v, z].iter().all(|[a, b]| b - a >= MIN_FEATURE);
        match Cell::from_planes(&planes).filter(|_| thick) {
            Some(cell) => match self.parts.iter_mut().find(|(r, _)| *r == role) {
                Some((_, cells)) => cells.push(cell),
                None => self.parts.push((role, vec![cell])),
            },
            None => {
                self.thin.get_or_insert(role);
            }
        }
    }

    /// Four bars round a rectangle, the upper and the lower one the whole way across; what is left inside.
    fn ring(
        &mut self,
        role: &'static str,
        [u0, u1]: Range,
        [v0, v1]: Range,
        z: Range,
        w: f64,
    ) -> [Range; 2] {
        let inner = [v0 + w, v1 - w];
        self.bar(role, [u0, u1], [v0, v0 + w], z);
        self.bar(role, [u0, u0 + w], inner, z);
        self.bar(role, [u1 - w, u1], inner, z);
        self.bar(role, [u0, u1], [v1 - w, v1], z);
        [[u0 + w, u1 - w], inner]
    }

    /// A pane in the middle of a depth.
    fn pane(&mut self, u: Range, v: Range, [z0, z1]: Range) {
        let (middle, half) = ((z0 + z1) / 2.0, GLASS.min((z1 - z0) / 3.0) / 2.0);
        self.bar("glass", u, v, [middle - half, middle + half]);
    }

    fn sash(&mut self, u: Range, v: Range, z: Range) {
        let [u, v] = self.ring("frame", u, v, z, SASH);
        self.pane(u, v, z);
    }

    fn finish(self, materials: &Materials) -> Result<Guest, Refusal> {
        if let Some(role) = self.thin {
            let message = format!(
                "the {} is too small for its {role}: nothing of it is left between the other parts",
                self.name
            );
            return Err(Refusal::new(codes::E_THIN, message));
        }
        let part = |(role, cells): (&str, Vec<Cell>)| Part {
            solid: Solid { cells },
            material: match role {
                "leaf" => materials.leaf,
                "glass" => materials.glass,
                _ => materials.frame,
            },
            role: role.into(),
            piece: 0,
        };
        Ok(Guest {
            parts: self.parts.into_iter().map(part).collect(),
            ..Guest::default()
        })
    }
}

/// Trim that no parameter of the catalogue asks for. All of it is of role `frame`, and none of it is there by default.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Trim {
    /// a board under a window, through the wall and this far out from the face
    pub sill: Option<f64>,
    /// boards on both faces of the wall round the opening, this wide beyond it and clear of a leaf that swings
    pub casing: Option<f64>,
    /// a strip on the floor between the jambs of a door, this high; the leaf ends above it
    pub threshold: Option<f64>,
}

/// The way a leaf turns, for a viewer who looks at the face the door is placed `in`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swing {
    /// away from the viewer
    In,
    Out,
}

/// The side the hinges are on, for the same viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hinge {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoorStyle {
    Single,
    Overhead,
    Cased,
}

/// The parameters of a door (8.2). `width` and `tall` are the leaf's.
#[derive(Clone, Copy, Debug)]
pub struct DoorSpec<'a> {
    pub at: &'a FacePos,
    pub width: f64,
    pub tall: Tall,
    /// None: the floor
    pub sill: Option<Up>,
    pub swing: Swing,
    pub hinge: Hinge,
    pub style: DoorStyle,
    pub frame_width: f64,
    pub leaf_thickness: f64,
    pub trim: Trim,
}

impl<'a> DoorSpec<'a> {
    /// A door with the metric defaults of 8.2.
    pub fn at(at: &'a FacePos) -> DoorSpec<'a> {
        DoorSpec {
            at,
            width: 0.9,
            tall: Tall::Height(2.1),
            sill: None,
            swing: Swing::In,
            hinge: Hinge::Left,
            style: DoorStyle::Single,
            frame_width: 0.06,
            leaf_thickness: 0.04,
            trim: Trim::default(),
        }
    }

    /// The same door in this host with no `width` given: in a run of glazing the leaf is what the frame leaves of one bay.
    pub fn fitted(mut self, host: &Host) -> Result<DoorSpec<'a>, Refusal> {
        if let Some(wide) = room(self.at, host)? {
            self.width = wide - 2.0 * self.frame_width;
        }
        Ok(self)
    }

    /// The void: the leaf, a frame on each side of it and a frame over it.
    pub fn void(&self, host: &Host, owner: InstId) -> Result<Void, Refusal> {
        range("the width of a door", self.width, 0.5, 6.0)?;
        Rough {
            class: "door",
            at: self.at,
            width: self.width + 2.0 * self.frame_width,
            tall: self.tall,
            over: self.frame_width,
            sill: self.sill,
            default_sill: Up::Elev(host.floor).on(host.face),
        }
        .lay(host, owner)
    }

    /// The width that is free with the leaf standing open: "`width` less the leaf thickness and the stop".
    pub fn clear_width(&self) -> f64 {
        match self.style {
            DoorStyle::Single => self.width - self.leaf_thickness - STOP,
            DoorStyle::Overhead | DoorStyle::Cased => self.width,
        }
    }

    /// The frame, the leaf in the face it swings to, and the room it sweeps.
    pub fn build(&self, void: &Void, materials: &Materials) -> Result<Guest, Refusal> {
        let ([u0, u1], [v0, v1]) = (void.u, void.v);
        let (w, t) = (self.frame_width, self.leaf_thickness);
        let depth = [-void.depth, 0.0];
        let (inside, head) = ([u0 + w, u1 - w], v1 - w);
        let mut out = Joinery::new(void.guest_frame(), "door");
        out.bar("frame", [u0, u0 + w], [v0, head], depth);
        out.bar("frame", [u1 - w, u1], [v0, head], depth);
        out.bar("frame", [u0, u1], [head, v1], depth);
        let mut foot = v0;
        if let Some(high) = self.trim.threshold {
            foot += high;
            out.bar("frame", inside, [v0, foot], depth);
        }
        let up = [foot, head];
        // The face the leaf lies in, the way it swings from there, and the depths of the leaf and of what is behind it.
        let (face, way, leaf, behind) = match self.swing {
            Swing::Out => (0.0, 1.0, [-t, 0.0], [-void.depth, -t]),
            Swing::In => (
                -void.depth,
                -1.0,
                [-void.depth, t - void.depth],
                [t - void.depth, 0.0],
            ),
        };
        match self.style {
            DoorStyle::Cased => {}
            DoorStyle::Single => {
                let stop = match self.hinge {
                    Hinge::Left => [inside[1] - STOP, inside[1]],
                    Hinge::Right => [inside[0], inside[0] + STOP],
                };
                out.bar("frame", stop, up, behind);
                out.bar("leaf", inside, up, leaf);
            }
            DoorStyle::Overhead => {
                if t > void.depth {
                    out.thin = Some("frame");
                }
                panels(&mut out, inside, up, leaf);
            }
        }
        if let Some(wide) = self.trim.casing {
            for side in [Swing::In, Swing::Out] {
                let z = match side {
                    Swing::Out => [0.0, CASING_DEPTH],
                    Swing::In => [-void.depth - CASING_DEPTH, -void.depth],
                };
                // Over the outer half of the frame, so that no joint shows; but where the leaf swings past, clear of that.
                let mut lap = w / 2.0;
                if self.style == DoorStyle::Single && side == self.swing {
                    let past = swept(hypot(self.width, t)) - self.width;
                    lap = lap.min(w - past - MIN_FEATURE);
                }
                out.bar("frame", [u0 - wide, u0 + lap], [v0, v1 - lap], z);
                out.bar("frame", [u1 - lap, u1 + wide], [v0, v1 - lap], z);
                out.bar("frame", [u0 - wide, u1 + wide], [v1 - lap, v1 + wide], z);
            }
        }
        let mut guest = out.finish(materials)?;
        guest.clear_width = Some(self.clear_width());
        if self.style == DoorStyle::Single {
            let (hinge, along) = match self.hinge {
                Hinge::Left => (inside[0], 1.0),
                Hinge::Right => (inside[1], -1.0),
            };
            let axis = Leaf {
                hinge,
                along,
                face,
                way,
                up,
                reach: hypot(self.width, t),
            };
            guest.swing = Some(axis.sweep(&void.guest_frame())?);
        }
        Ok(guest)
    }
}

/// The leaf of an overhead door: panels one over the other, with a groove between them on both sides.
fn panels(out: &mut Joinery, u: Range, [v0, v1]: Range, z: Range) {
    let count = ((v1 - v0) / PANEL).round().clamp(1.0, 64.0);
    let step = (v1 - v0) / count;
    let set_back = (z[1] - z[0]) / 4.0;
    let mut from = v0;
    for i in 1..=(count as u32) {
        let last = f64::from(i) >= count;
        let line = v0 + step * f64::from(i);
        let to = if last { v1 } else { line - GROOVE / 2.0 };
        out.bar("leaf", u, [from, to], z);
        if !last {
            from = line + GROOVE / 2.0;
            out.bar("leaf", u, [to, from], [z[0] + set_back, z[1] - set_back]);
        }
    }
}

/// The angle of one wedge of a swing.
fn wedge_angle() -> f64 {
    std::f64::consts::FRAC_PI_2 / f64::from(WEDGES)
}

/// How far the corners of the polygon round an arc are from its centre.
fn swept(reach: f64) -> f64 {
    reach / cos(wedge_angle() / 2.0) + SNAP
}

/// A leaf that turns about an upright edge.
struct Leaf {
    /// where the axis is along the face
    hinge: f64,
    /// the way the closed leaf runs from it
    along: f64,
    /// the depth of the face the leaf lies in, and the way it opens
    face: f64,
    way: f64,
    up: Range,
    /// how far the far corner is from the axis
    reach: f64,
}

impl Leaf {
    /// "The sector swept by the leaf through 90 degrees about its hinge axis, faceted by the circumscribed polygon."
    fn sweep(&self, f: &Frame) -> Result<Clearance, Refusal> {
        let step = wedge_angle();
        let radius = swept(self.reach);
        let at = |i: u32| {
            let a = step * f64::from(i);
            V3::new(
                self.hinge + self.along * radius * cos(a),
                0.0,
                self.face + self.way * radius * sin(a),
            )
        };
        let axis = V3::new(self.hinge, 0.0, self.face);
        let wedge = |i: u32| {
            let corners = [axis, at(i), at(i + 1)];
            let middle = corners.iter().fold(V3::ZERO, |s, c| s + *c) / 3.0;
            let mut planes = vec![
                Plane::through(f.point(V3::Y * self.up[0]), -f.y),
                Plane::through(f.point(V3::Y * self.up[1]), f.y),
            ];
            for (a, b) in pairs(&corners) {
                let n = (b - a).cross(V3::Y).normalized()?;
                let n = if n.dot(middle - a) > 0.0 { -n } else { n };
                planes.push(Plane::through(f.point(a), f.vector(n)));
            }
            Cell::from_planes(&planes)
        };
        let cells: Option<Vec<Cell>> = (0..WEDGES).map(wedge).collect();
        let Some(cells) = cells else {
            return Err(Refusal::new(
                codes::E_THIN,
                "the leaf of the door is too small to swing",
            ));
        };
        Ok(Clearance {
            name: "swing".into(),
            kind: ClearanceKind::Swing {
                hinge: f.point(axis).xy(),
                angle: std::f64::consts::FRAC_PI_2,
            },
            cells,
            required: 0.0,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowStyle {
    Fixed,
    Casement,
    DoubleHung,
    Slider,
}

/// The parameters of a window (8.2). `width` and `tall` are the unit's, which is the void.
#[derive(Clone, Copy, Debug)]
pub struct WindowSpec<'a> {
    pub at: &'a FacePos,
    pub width: f64,
    pub tall: Tall,
    /// None: `default_sill`, unless `at` says how far up
    pub sill: Option<Up>,
    /// 900 mm [3 ft]
    pub default_sill: f64,
    pub style: WindowStyle,
    pub frame_width: f64,
    pub trim: Trim,
}

impl<'a> WindowSpec<'a> {
    /// A window with the metric defaults of 8.2.
    pub fn at(at: &'a FacePos) -> WindowSpec<'a> {
        WindowSpec {
            at,
            width: 1.2,
            tall: Tall::Height(1.2),
            sill: None,
            default_sill: 0.9,
            style: WindowStyle::Fixed,
            frame_width: 0.06,
            trim: Trim::default(),
        }
    }

    /// The same window in this host with no `width` given: in a run of glazing it takes one bay.
    pub fn fitted(mut self, host: &Host) -> Result<WindowSpec<'a>, Refusal> {
        if let Some(wide) = room(self.at, host)? {
            self.width = wide;
        }
        Ok(self)
    }

    pub fn void(&self, host: &Host, owner: InstId) -> Result<Void, Refusal> {
        Rough {
            class: "window",
            at: self.at,
            width: self.width,
            tall: self.tall,
            over: 0.0,
            sill: self.sill,
            default_sill: self.default_sill,
        }
        .lay(host, owner)
    }

    /// The frame in the middle of the wall's thickness, and the glass in it, in sashes where the style has them.
    pub fn build(&self, void: &Void, materials: &Materials) -> Result<Guest, Refusal> {
        let ([u0, u1], [mut v0, v1]) = (void.u, void.v);
        let mut out = Joinery::new(void.guest_frame(), "window");
        let casing = self.trim.casing.unwrap_or(0.0);
        if let Some(out_by) = self.trim.sill {
            let board = [v0, v0 + SILL_BOARD];
            out.bar("frame", [u0, u1], board, [-void.depth, 0.0]);
            out.bar("frame", [u0 - casing, u1 + casing], board, [0.0, out_by]);
            v0 += SILL_BOARD;
        }
        let deep = FRAME_DEPTH.min(void.depth);
        let middle = -void.depth / 2.0;
        let z = [middle - deep / 2.0, middle + deep / 2.0];
        let [u, v] = out.ring("frame", [u0, u1], [v0, v1], z, self.frame_width);
        // Two sashes slide past one another, each in its half of the depth, and lap by the width of a member.
        let halves = |[a, b]: Range| {
            let half = (a + b) / 2.0;
            [[a, half + SASH / 2.0], [half - SASH / 2.0, b]]
        };
        let (back, front) = ([z[0], middle], [middle, z[1]]);
        match self.style {
            WindowStyle::Fixed => out.pane(u, v, z),
            WindowStyle::Casement => out.sash(u, v, z),
            WindowStyle::DoubleHung => {
                let [lower, upper] = halves(v);
                out.sash(u, lower, back);
                out.sash(u, upper, front);
            }
            WindowStyle::Slider => {
                let [left, right] = halves(u);
                out.sash(left, v, back);
                out.sash(right, v, front);
            }
        }
        if self.trim.casing.is_some() {
            let sides = [
                ([0.0, CASING_DEPTH], self.trim.sill.is_some()),
                ([-void.depth - CASING_DEPTH, -void.depth], false),
            ];
            for (z, on_sill) in sides {
                let across = [u0 - casing, u1 + casing];
                let foot = if on_sill { v0 } else { void.v[0] };
                if !on_sill {
                    out.bar("frame", across, [foot - casing, foot], z);
                }
                out.bar("frame", [u0 - casing, u0], [foot, v1], z);
                out.bar("frame", [u1, u1 + casing], [foot, v1], z);
                out.bar("frame", across, [v1, v1 + casing], z);
            }
        }
        out.finish(materials)
    }
}

/// A length, or the whole of the host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Span {
    Length(f64),
    Full,
}

/// The parameters of an opening (8.2), which is a void and nothing else.
#[derive(Clone, Copy, Debug)]
pub struct OpeningSpec<'a> {
    pub at: &'a FacePos,
    pub width: Span,
    /// `full`: from the sill through the whole built height of the host, cap included
    pub height: Span,
    /// None: the base line of the face, unless `at` says how far up
    pub sill: Option<Up>,
    /// in place of a width and a height: any closed path, placed by its origin
    pub profile: Option<&'a Path2>,
    /// None: through
    pub depth: Option<f64>,
}

impl OpeningSpec<'_> {
    pub fn void(&self, host: &Host, owner: InstId) -> Result<Void, Refusal> {
        if is_framed(host.face) && (self.profile.is_some() || self.depth.is_some()) {
            let message = format!(
                "`{}` is a run of glazing: an opening in it takes whole bays, and has no `profile` and no `depth`",
                host.face.name
            );
            return Err(Refusal::new(codes::E_ANCHOR, message));
        }
        let mut void = host.lay(|host| match self.profile {
            Some(path) => self.shaped(path, host, owner),
            None => self.rectangular(host, owner),
        })?;
        if let Some(depth) = self.depth {
            range(
                "the depth of a niche",
                depth,
                MIN_FEATURE,
                void.depth - MIN_FEATURE,
            )?;
            (void.depth, void.niche) = (depth, true);
        }
        Ok(void)
    }

    fn rectangular(&self, host: &Host, owner: InstId) -> Result<Void, Refusal> {
        let whole = FacePos::Center;
        let (at, width) = match self.width {
            Span::Length(w) => (self.at, w),
            Span::Full => (&whole, all_bays(host.face).unwrap_or(host.face.extent.x)),
        };
        let rough = |tall: Tall| Rough {
            class: "opening",
            at,
            width,
            tall,
            over: 0.0,
            sill: self.sill,
            default_sill: 0.0,
        };
        match self.height {
            Span::Length(h) => rough(Tall::Height(h)).lay(host, owner),
            // In a run of glazing the rail at the head stays.
            Span::Full if is_framed(host.face) => {
                let head = under_head(host.face);
                rough(Tall::Head(Up::Length(head))).lay(host, owner)
            }
            Span::Full => {
                let (u, _) = position(at, width, host.face, host.reversed)?;
                let Some(top) = host.built_top([u - width / 2.0, u + width / 2.0]) else {
                    let message = format!("the opening is where `{}` has no wall", host.face.name);
                    return Err(Refusal::new(codes::E_OPENING_OFF_FACE, message));
                };
                let mut void = rough(Tall::Head(Up::Length(top))).lay(host, owner)?;
                void.profile = vec![rectangle(void.u, [void.v[0], top + CLEAR_OF_TOP])];
                Ok(void)
            }
        }
    }

    fn shaped(&self, path: &Path2, host: &Host, owner: InstId) -> Result<Void, Refusal> {
        let (u, v) = position(self.at, 0.0, host.face, host.reversed)?;
        let v = match (v, self.sill) {
            (Some(_), Some(_)) => return Err(both("opening")),
            (Some(v), None) => v,
            (None, sill) => sill.map_or(0.0, |s| s.on(host.face)),
        };
        let region = Region2::from_path(path)
            .map_err(|e| Refusal::new(codes::E_PATH, format!("the profile of the opening: {e}")))?;
        let at = |p: &[i64; 2]| V2::new(u + from_lattice(p[0]), v + from_lattice(p[1]));
        let profile: Vec<Vec<V2>> = region
            .pieces
            .iter()
            .map(|r| r.iter().map(at).collect())
            .collect();
        let bounds = crate::num::Rect2::from_points(profile.iter().flatten().copied());
        Ok(Void {
            owner,
            frame: host.face.frame,
            depth: host.thickness()?,
            niche: false,
            u: [bounds.min.x, bounds.max.x],
            v: [bounds.min.y, bounds.max.y],
            profile,
            margins: margins_of("opening"),
            framed: false,
            mirrored: false,
        })
    }
}

/// The parameters of a skylight (8.2): along the eave, up the slope, and how far its frame stands out of the roof.
#[derive(Clone, Copy, Debug)]
pub struct SkylightSpec<'a> {
    pub at: &'a FacePos,
    pub width: f64,
    pub height: f64,
    pub curb: f64,
}

impl<'a> SkylightSpec<'a> {
    /// A skylight with the metric defaults of 8.2.
    pub fn at(at: &'a FacePos) -> SkylightSpec<'a> {
        SkylightSpec {
            at,
            width: 0.78,
            height: 1.18,
            curb: 0.0,
        }
    }

    /// The rectangle carried along the normal of the roof plane through its thickness, where 6.8 lets it be. `face` is the
    /// anchor of the roof plane, its extent the one a percentage is of.
    pub fn void(
        &self,
        host: &Host,
        owner: InstId,
        layout: &RoofLayout,
        plane: &RoofFace,
        way: &InTheWay,
    ) -> Result<Void, Refusal> {
        let (_, v) = position(self.at, self.width, host.face, host.reversed)?;
        if v.is_none() {
            let message = "a skylight has no sill: `at` has to say how far up the slope it is, as in `at (center, 50%)`";
            return Err(Refusal::new(codes::E_RANGE, message));
        }
        let void = Rough {
            class: "skylight",
            at: self.at,
            width: self.width,
            tall: Tall::Height(self.height),
            over: 0.0,
            sill: None,
            default_sill: 0.0,
        }
        .lay(host, owner)?;
        let rect = FaceRect {
            u: void.u[0],
            v: void.v[0],
            width: self.width,
            height: self.height,
        };
        place_skylight(layout, plane, &rect, way).map_err(|e| Refusal::new(e.code, e.message))?;
        Ok(void)
    }

    /// A frame that lines the shaft, and a pane near the top of it.
    pub fn build(&self, void: &Void, materials: &Materials) -> Result<Guest, Refusal> {
        let mut out = Joinery::new(void.guest_frame(), "skylight");
        let z = [-void.depth, self.curb];
        let [u, v] = out.ring("frame", void.u, void.v, z, SKYLIGHT_FRAME);
        let top = self.curb - GLASS_REBATE;
        out.bar("glass", u, v, [(top - GLASS).max(z[0]), top]);
        out.finish(materials)
    }
}
