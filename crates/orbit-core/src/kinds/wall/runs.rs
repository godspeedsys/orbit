//! Work package: Walls and openings. What a run of thin members (glazing, a railing) has to stand in: the stretches that
//! the joints leave of a segment, how each of them ends, and where the post at an end looks into the run (4.6, 8.2).
//!
//! A place along a segment is a distance from its `a` in the direction of travel.

use super::members::{direction, face_plane, WallSide};
use crate::ids::InstId;
use crate::kernel::cell::world_clipped;
use crate::kernel::{Cell, ConvexRegion, FaceOrigin};
use crate::kinds::{JointBand, MemberSeg, PlanMember};
use crate::num::{Plane, MIN_FEATURE, T_IN, T_ON, V2, V3};

/// How a stretch ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::kinds) enum Stops {
    /// free, or against a face
    Butt,
    /// in a mitre with the next segment of the same path (`own`), or with the end of another run of equal rank
    Corner { own: bool },
}

/// One end of a stretch.
#[derive(Clone, Copy, Debug)]
pub(in crate::kinds) struct Stop {
    /// its normal out of the stretch
    pub plane: Plane,
    pub how: Stops,
    /// where it cuts the middle of the body
    pub mid: f64,
    /// from where on the run has its whole depth: the innermost of the places where it cuts the two faces
    pub whole: f64,
}

/// What stands of a segment without a break.
#[derive(Clone, Copy, Debug)]
pub(in crate::kinds) struct Stretch {
    pub from: Stop,
    pub to: Stop,
}

/// The plane square across a segment at a place, looking the way of travel.
pub(in crate::kinds) fn across(seg: &MemberSeg, at: f64) -> Plane {
    let u = direction(seg);
    Plane {
        n: u.with_z(0.0),
        d: u.dot(seg.a) + at,
    }
}

/// Where a point is along a segment.
pub(in crate::kinds) fn along(seg: &MemberSeg, p: V2) -> f64 {
    (p - seg.a).dot(direction(seg))
}

/// The further into the run of two places, from the start (`way` 1) or from the end (-1). Places that differ by less than a
/// feature are one, so that no edge shorter than that is made.
fn further(way: f64, a: f64, b: f64) -> f64 {
    if (b - a) * way > MIN_FEATURE {
        b
    } else {
        a
    }
}

impl Stop {
    fn new(seg: &MemberSeg, plane: Plane, how: Stops, way: f64) -> Option<Stop> {
        let u = direction(seg);
        let slope = plane.n.xy().dot(u);
        if slope.abs() < 1.0e-6 {
            return None;
        }
        let crosses = |off: f64| -plane.distance((seg.a + u.perp() * off).with_z(0.0)) / slope;
        let (left, right) = (crosses(seg.left), crosses(-seg.right));
        Some(Stop {
            plane,
            how,
            mid: (left + right) / 2.0,
            whole: if way > 0.0 {
                left.max(right)
            } else {
                left.min(right)
            },
        })
    }

    /// The end as it is drawn, before any other member is known: the corner of the path, or square across its end.
    pub fn nominal(seg: &MemberSeg, corner: bool, way: f64) -> Stop {
        let [r, l] = match (way > 0.0, seg.strip.as_slice()) {
            (true, [r, _, _, l]) | (false, [_, r, l, _]) => [*r, *l].map(|p| along(seg, p)),
            (true, _) => [0.0; 2],
            (false, _) => [(seg.b - seg.a).length(); 2],
        };
        let whole = if way > 0.0 { r.max(l) } else { r.min(l) };
        let plane = across(seg, whole);
        Stop {
            plane: if way > 0.0 { plane.flipped() } else { plane },
            how: if corner {
                Stops::Corner { own: true }
            } else {
                Stops::Butt
            },
            mid: (r + l) / 2.0,
            whole,
        }
    }

    /// The same cut as the end of what lies on its other side: there the other face is the innermost.
    pub fn beyond(&self) -> Stop {
        Stop {
            plane: self.plane.flipped(),
            whole: 2.0 * self.mid - self.whole,
            ..*self
        }
    }

    /// Where the post at this end looks into the run. `way` is 1 at the start and -1 at the end of the stretch, `end` the
    /// place of the end of the path edge.
    ///
    /// At a free end or against a face the post is `wide`, all of it in the run. At a corner of the path the halves of one
    /// post meet in the mitre: it fills the corner, and is `wide` in all where the turn is too gentle for that to show.
    /// Where two members meet in a corner, neither knows of the other when positions on it are asked for, so there the post
    /// is as wide as at a free end if the corner is smaller than that.
    pub fn post(&self, wide: f64, end: f64, way: f64) -> f64 {
        match self.how {
            Stops::Butt => self.whole + wide * way,
            Stops::Corner { own: true } => further(way, self.whole, self.mid + wide / 2.0 * way),
            Stops::Corner { own: false } => further(way, self.whole, end + wide * way),
        }
    }
}

/// How a stretch ends that a joint cuts by this plane. A mitre is no face of what is met, and it goes through the end of one
/// of its segments, which is as thick as this one.
fn meets(seg: &MemberSeg, own: InstId, plane: &Plane, met: InstId, runs: &[&PlanMember]) -> Stops {
    let thick = |s: &MemberSeg| s.left + s.right;
    let on = |s: &MemberSeg, side: WallSide| {
        let face = face_plane(s, side);
        let off = (face.d - plane.d * face.n.dot(plane.n).signum()).abs();
        face.n.dot(plane.n).abs() > 1.0 - 1.0e-9 && off <= T_IN
    };
    let Some(other) = runs.iter().find(|m| m.inst == met) else {
        return Stops::Butt;
    };
    let segs = || other.segs.iter().filter(|s| *s != seg);
    let face = segs().any(|s| on(s, WallSide::Right) || on(s, WallSide::Left));
    let mut mates = segs().filter(|s| (thick(s) - thick(seg)).abs() <= T_ON);
    let ends = mates.any(|s| {
        // The body's middle at an end lies on the mitre, wherever the path runs in it.
        let mid = direction(s).perp() * ((s.left - s.right) / 2.0);
        let off = |p: V2| plane.distance((p + mid).with_z(0.0)).abs();
        off(s.a).min(off(s.b)) <= thick(s) * 0.5 + T_ON
    });
    if ends && !face {
        Stops::Corner { own: met == own }
    } else {
        Stops::Butt
    }
}

/// The stretches of a segment in one of its bands, in the direction of travel, and what else is cut out of them. `runs` are
/// the members of the kind that make a corner with this one, itself among them.
pub(in crate::kinds) fn stretches(
    seg: &MemberSeg,
    own: InstId,
    band: &JointBand,
    runs: &[&PlanMember],
) -> (Vec<Stretch>, Vec<ConvexRegion>) {
    let length = (seg.b - seg.a).length();
    let stop = |cut: &Option<(Plane, InstId)>, at: f64, way: f64| {
        let square = across(seg, at);
        let free = if way > 0.0 { square.flipped() } else { square };
        let how = |(plane, met): &(Plane, InstId)| {
            Stop::new(seg, *plane, meets(seg, own, plane, *met, runs), way)
        };
        cut.as_ref()
            .and_then(how)
            .or_else(|| Stop::new(seg, free, Stops::Butt, way))
    };
    let (Some(from), Some(to)) = (stop(&band.start, 0.0, 1.0), stop(&band.end, length, -1.0))
    else {
        return (Vec::new(), Vec::new());
    };
    let mut out = vec![Stretch { from, to }];
    let mut cuts = Vec::new();
    for (gap, _) in &band.gaps {
        let u = direction(seg);
        let slope = |p: &Plane| p.n.xy().dot(u);
        // What crosses the run has a face on each side, and the run goes on behind it.
        let faces = match gap.planes.as_slice() {
            [p, q] if slope(p) < 0.0 && slope(q) > 0.0 => Some((p, q)),
            [p, q] if slope(p) > 0.0 && slope(q) < 0.0 => Some((q, p)),
            _ => None,
        };
        let stops = faces.and_then(|(near, far)| {
            Some((
                Stop::new(seg, near.flipped(), Stops::Butt, -1.0)?,
                Stop::new(seg, far.flipped(), Stops::Butt, 1.0)?,
            ))
        });
        let Some((near, far)) = stops else {
            cuts.push(gap.clone());
            continue;
        };
        out = out
            .into_iter()
            .flat_map(|s| {
                if far.mid <= s.from.mid || near.mid >= s.to.mid {
                    return vec![s];
                }
                let before = Stretch { to: near, ..s };
                let after = Stretch { from: far, ..s };
                [before, after]
                    .into_iter()
                    .filter(|s| s.to.mid - s.from.mid > MIN_FEATURE)
                    .collect()
            })
            .collect();
    }
    (out, cuts)
}

/// What two sets of stretches have in common: where a thing can stand that goes through both of their bands.
pub(in crate::kinds) fn common(a: &[Stretch], b: &[Stretch]) -> Vec<Stretch> {
    let both = |s: &Stretch, t: &Stretch| Stretch {
        from: if t.from.whole > s.from.whole {
            t.from
        } else {
            s.from
        },
        to: if t.to.whole < s.to.whole { t.to } else { s.to },
    };
    a.iter()
        .flat_map(|s| b.iter().map(move |t| both(s, t)))
        .filter(|s| s.to.whole - s.from.whole > MIN_FEATURE)
        .collect()
}

/// The cell between two planes across a segment, over a part of its depth and a range of heights. It may be a sliver. The
/// part is given from the middle of the body, half a thickness to each side; None: all of it.
pub(in crate::kinds) fn piece(
    seg: &MemberSeg,
    [from, to]: [Plane; 2],
    half: Option<f64>,
    [z0, z1]: [f64; 2],
) -> Option<Cell> {
    let mut sides = [
        face_plane(seg, WallSide::Right),
        face_plane(seg, WallSide::Left),
    ];
    if let Some(half) = half {
        let whole = (seg.left + seg.right) / 2.0;
        for s in &mut sides {
            s.d -= whole - half;
        }
    }
    let [right, left] = sides;
    let ends = [
        Plane::through(V3::Z * z0, -V3::Z),
        Plane::through(V3::Z * z1, V3::Z),
    ];
    if z1 - z0 <= T_ON {
        return None;
    }
    let planes = [right, left, from, to].into_iter().chain(ends);
    world_clipped(planes.zip(0u32..).map(|(p, i)| (p, FaceOrigin::feature(i))))
}
