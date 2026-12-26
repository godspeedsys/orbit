//! Work package: Walls and openings. Implements wings: walls attached to a face and the mouth behind them (4.6).

use libm::{sin, tan};

use crate::diag::codes;
use crate::eval::{Anchor, AnchorRef};
use crate::kinds::opening::{position_of, OpeningSpec, Refusal, Span, Up};
use crate::kinds::Catalog;
use crate::num::{MIN_FEATURE, T_ON, V2, V3};
use crate::units::message_metres;
use crate::value::{FacePos, Path2};

/// Adds what this file defines to the catalogue (15.2). A wing is a path, made by a function of the language.
pub fn register(cat: &mut Catalog) {}

/// `wing(face, at, width, depth, angle: a)`, in metres and radians, measured to the outer faces.
#[derive(Clone, Copy, Debug)]
pub struct WingSpec<'a> {
    pub face: &'a Anchor,
    /// seen from outside, the path of the face runs from right to left
    pub reversed: bool,
    /// the wing is mirrored together with its host (4.2 rule 3): `near` is then at the right end of the face
    pub mirrored: bool,
    pub at: &'a FacePos,
    pub width: f64,
    pub depth: f64,
    /// between the sides and the face; a right angle by default
    pub angle: f64,
}

/// How far a side of a wing runs along the face for each metre it goes out.
fn lean(angle: f64) -> f64 {
    // The tangent of a right angle in floating point is large and not infinite.
    if (angle - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12 {
        0.0
    } else {
        1.0 / tan(angle)
    }
}

fn refuse(message: String) -> Refusal {
    Refusal::new(codes::E_RANGE, message)
}

impl WingSpec<'_> {
    /// The ends of the wing along the face.
    fn along(&self) -> Result<[f64; 2], Refusal> {
        let (u, _) = position_of(self.at, self.width, self.face, self.reversed, self.mirrored)?;
        Ok([u - self.width / 2.0, u + self.width / 2.0])
    }

    /// "An open three-segment path that leaves a host face at the position `at`, projects `depth` and returns", with the wing
    /// to its left, so that a wall justified `outside` has its outer faces on it. Its edges are `near`, `outer` and `far`,
    /// `near` at the left end of the face as seen from outside, and both ends lie on the face and say so.
    pub fn path(&self) -> Result<Path2, Refusal> {
        let [u0, u1] = self.along()?;
        let sizes = [("width", self.width), ("depth", self.depth)];
        if let Some((what, _)) = sizes.iter().find(|(_, d)| !(*d >= MIN_FEATURE)) {
            return Err(refuse(format!("the {what} of a wing has to be above zero")));
        }
        if !(self.angle > 0.0 && self.angle < std::f64::consts::PI) {
            let message = "the angle between the sides of a wing and the face has to be between 0deg and 180deg";
            return Err(refuse(message.into()));
        }
        let length = self.face.extent.x;
        if u0 < -T_ON || u1 > length + T_ON {
            return Err(refuse(format!(
                "the wing runs from {} to {} along `{}`, which is {} long",
                message_metres(u0, 3),
                message_metres(u1, 3),
                self.face.name,
                message_metres(length, 3)
            )));
        }
        let run = self.depth * lean(self.angle);
        let outer = self.width - 2.0 * run;
        if !(outer >= MIN_FEATURE) {
            return Err(refuse(format!(
                "the sides of the wing meet before they are {} out: its outer edge would be {} long",
                message_metres(self.depth, 3),
                message_metres(outer, 3)
            )));
        }
        let at = |u: f64, z: f64| self.face.frame.point(V3::new(u, 0.0, z)).xy();
        let pts: Vec<V2> = vec![
            at(u0, 0.0),
            at(u0 + run, self.depth),
            at(u1 - run, self.depth),
            at(u1, 0.0),
        ];
        let end = Some(AnchorRef {
            owner: self.face.owner,
            name: self.face.name.clone(),
        });
        let mut labels = [Some("near"), Some("outer"), Some("far"), None];
        if self.mirrored {
            labels.swap(0, 2);
        }
        Ok(Path2 {
            fixed: vec![true; pts.len()],
            pts,
            closed: false,
            labels: labels.map(|l| l.map(Into::into)).to_vec(),
            holes: Vec::new(),
            ends: [end.clone(), end],
        })
    }

    /// The opening `attach: open` makes in the host: "between the inside faces of its side walls, over the height the two
    /// walls share". The side walls are `thickness` thick, the near one first; `base` and `top` are the nominal range of the
    /// wing's wall. An opening up to the host's nominal top or beyond goes through its whole built height, cap included.
    pub fn mouth(&self, thickness: [f64; 2], base: f64, top: f64) -> Result<Mouth, Refusal> {
        let [u0, u1] = self.along()?;
        // A side that leans cuts the face over more than its thickness.
        let across = |t: f64| t / sin(self.angle);
        let [near, far] = thickness.map(across);
        let (left, right) = if self.mirrored {
            (far, near)
        } else {
            (near, far)
        };
        let (u0, u1) = (u0 + left, u1 - right);
        if !(u1 - u0 >= MIN_FEATURE) {
            return Err(refuse(format!(
                "a wing {} wide has no room between its side walls",
                message_metres(self.width, 3)
            )));
        }
        let foot = self.face.frame.origin.z;
        let host_top = foot + self.face.extent.y;
        let sill = (base - foot).max(0.0);
        let height = if top < host_top - T_ON {
            Span::Length(top - foot - sill)
        } else {
            Span::Full
        };
        Ok(Mouth {
            at: FacePos::At((u0 + u1) / 2.0),
            width: u1 - u0,
            sill,
            height,
        })
    }
}

/// The opening behind an open wing.
#[derive(Clone, Debug, PartialEq)]
pub struct Mouth {
    pub at: FacePos,
    pub width: f64,
    /// above the base line of the face
    pub sill: f64,
    pub height: Span,
}

impl Mouth {
    pub fn opening(&self) -> OpeningSpec<'_> {
        OpeningSpec {
            at: &self.at,
            width: Span::Length(self.width),
            height: self.height,
            sill: Some(Up::Length(self.sill)),
            profile: None,
            depth: None,
        }
    }
}
