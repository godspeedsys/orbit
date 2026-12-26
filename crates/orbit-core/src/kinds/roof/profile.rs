//! Work package: Roof. The heights of a roof along a line in plan: piecewise linear functions, on which the ridge walk of
//! 6.4, the cliff check of 6.5 and the abut rule of 6.3 are exact.

use super::part::{Slope, Surfaces};
use super::plan2::{Line, Range};
use crate::num::T_ON;

/// Shorter than this a stretch is rounding.
const NOTHING: f64 = 1e-12;

/// A straight stretch of a profile: from height `z0` at distance `from` to `z1` at `to`, on one plane of one part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Run {
    pub from: f64,
    pub to: f64,
    pub z0: f64,
    pub z1: f64,
    pub part: usize,
    /// an index into the part's `Surfaces::slopes`
    pub slope: usize,
}

impl Run {
    pub fn at(&self, s: f64) -> f64 {
        self.z0 + self.rate() * (s - self.from)
    }

    /// Rise over run along the line.
    pub fn rate(&self) -> f64 {
        (self.z1 - self.z0) / (self.to - self.from)
    }

    fn between(&self, from: f64, to: f64) -> Run {
        Run {
            from,
            to,
            z0: self.at(from),
            z1: self.at(to),
            ..*self
        }
    }
}

/// Runs in order, without overlaps. Between two there may be a gap, where there is no roof.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Profile {
    pub runs: Vec<Run>,
}

/// Which of the two surfaces of a shell is meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Face {
    Under,
    Top,
}

impl Face {
    pub fn of(self, s: &Slope, q: crate::num::V2) -> f64 {
        match self {
            Face::Under => s.under(q),
            Face::Top => s.top(q),
        }
    }
}

impl Profile {
    /// One surface of part `part` along `line` over `range`: the lowest of its planes.
    pub fn of(surfaces: &Surfaces, face: Face, part: usize, line: &Line, range: Range) -> Profile {
        let planes: Vec<(usize, f64, f64)> = surfaces
            .slopes
            .iter()
            .enumerate()
            .map(|(i, s)| (i, face.of(s, line.p), s.gradient().dot(line.d)))
            .collect();
        let mut out = Profile::default();
        let mut at = range.0;
        // The lowest plane where the range starts, and of equals the one that is lowest next.
        let mut now = planes.iter().copied().min_by(|a, b| {
            let z = |p: &(usize, f64, f64)| p.1 + p.2 * at;
            let d = z(a) - z(b);
            if d.abs() <= NOTHING {
                a.2.total_cmp(&b.2)
            } else {
                d.total_cmp(&0.0)
            }
        });
        while let Some((slope, z, rate)) = now {
            // Only a plane that rises less can become the lowest further on.
            let next = planes
                .iter()
                .filter(|p| p.2 < rate - NOTHING)
                .map(|p| ((p.1 - z) / (rate - p.2), *p))
                .filter(|(s, _)| *s < range.1)
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1 .2.total_cmp(&b.1 .2)));
            let to = next.map_or(range.1, |n| n.0.max(at));
            out.push(Run {
                from: at,
                to,
                z0: z + rate * at,
                z1: z + rate * to,
                part,
                slope,
            });
            at = to;
            now = next.map(|n| n.1);
        }
        out
    }

    fn push(&mut self, r: Run) {
        if r.to - r.from <= NOTHING {
            return;
        }
        match self.runs.last_mut() {
            Some(l) if (l.part, l.slope) == (r.part, r.slope) && r.from - l.to <= NOTHING => {
                l.to = r.to;
                l.z1 = r.z1;
            }
            _ => self.runs.push(r),
        }
    }

    /// Adds a stretch that starts where the last one ends, or later.
    pub fn extend(&mut self, o: Profile) {
        for r in o.runs {
            self.push(r);
        }
    }

    /// The higher of two profiles, and the one there is where only one is. `self` has what is equal.
    pub fn higher(&self, o: &Profile) -> Profile {
        let mut out = Profile::default();
        for (from, to, [a, b]) in common([self, o]) {
            let (a, b) = match (a, b) {
                (Some(a), Some(b)) => (a.between(from, to), b.between(from, to)),
                (Some(r), None) | (None, Some(r)) => {
                    out.push(r.between(from, to));
                    continue;
                }
                (None, None) => continue,
            };
            let (d0, d1) = (a.z0 - b.z0, a.z1 - b.z1);
            if d0 >= -NOTHING && d1 >= -NOTHING {
                out.push(a);
            } else if d0 <= NOTHING && d1 <= NOTHING {
                out.push(b);
            } else {
                let cross = from + (to - from) * (d0 / (d0 - d1));
                let (first, then) = if d0 > 0.0 { (a, b) } else { (b, a) };
                out.push(first.between(from, cross));
                out.push(then.between(cross, to));
            }
        }
        out
    }

    /// The highest point: its distance and height. Of a level stretch, the middle.
    pub fn highest(&self) -> Option<(f64, f64)> {
        let top = self
            .runs
            .iter()
            .flat_map(|r| [r.z0, r.z1])
            .fold(f64::NEG_INFINITY, f64::max);
        let at: Vec<f64> = self
            .runs
            .iter()
            .flat_map(|r| [(r.from, r.z0), (r.to, r.z1)])
            .filter(|(_, z)| *z >= top - NOTHING.max(top.abs() * 1e-14))
            .map(|(s, _)| s)
            .collect();
        Some(((at.first()? + at.last()?) / 2.0, top))
    }

    /// The first distance at which this profile is no higher than the other, heights within `T_ON` being equal (6.4).
    /// None when it stays above it until one of them ends.
    pub fn first_not_above(&self, o: &Profile) -> Option<f64> {
        let mut reached: Option<f64> = None;
        for (from, to, [a, b]) in common([self, o]) {
            let (Some(a), Some(b)) = (a, b) else { break };
            if reached.is_some_and(|r| from - r > T_ON) {
                break;
            }
            let (d0, d1) = (a.at(from) - b.at(from), a.at(to) - b.at(to));
            if d0 <= T_ON {
                return Some(from);
            }
            if d1 < -T_ON {
                return Some(from + (to - from) * (d0 / (d0 - d1)));
            }
            if d1 <= T_ON {
                return Some(to);
            }
            reached = Some(to);
        }
        None
    }
}

/// The stretches on which none of the profiles changes run, each with the run of every profile that has one there.
pub(super) fn common<const N: usize>(all: [&Profile; N]) -> Vec<(f64, f64, [Option<Run>; N])> {
    let mut cuts: Vec<f64> = all
        .iter()
        .flat_map(|p| &p.runs)
        .flat_map(|r| [r.from, r.to])
        .collect();
    cuts.sort_by(f64::total_cmp);
    let mut next = [0usize; N];
    let mut out = Vec::with_capacity(cuts.len());
    for (from, to) in cuts.iter().zip(cuts.iter().skip(1)) {
        if to - from <= NOTHING {
            continue;
        }
        let mid = (from + to) / 2.0;
        let mut here = [None; N];
        for ((p, i), slot) in all.iter().zip(&mut next).zip(&mut here) {
            while p.runs.get(*i).is_some_and(|r| r.to < mid) {
                *i += 1;
            }
            *slot = p.runs.get(*i).filter(|r| r.from < mid).copied();
        }
        if here.iter().any(Option::is_some) {
            out.push((*from, *to, here));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(from: f64, to: f64, z0: f64, z1: f64, part: usize) -> Run {
        Run {
            from,
            to,
            z0,
            z1,
            part,
            slope: 0,
        }
    }

    fn profile(runs: &[Run]) -> Profile {
        Profile {
            runs: runs.to_vec(),
        }
    }

    #[test]
    fn the_higher_of_two_changes_where_they_cross() {
        let a = profile(&[run(0.0, 4.0, 0.0, 4.0, 0)]);
        let b = profile(&[run(1.0, 6.0, 3.0, 3.0, 1)]);
        let h = a.higher(&b);
        let got: Vec<(f64, f64, usize)> = h.runs.iter().map(|r| (r.from, r.to, r.part)).collect();
        assert_eq!(
            got,
            [(0.0, 1.0, 0), (1.0, 3.0, 1), (3.0, 4.0, 0), (4.0, 6.0, 1)]
        );
        assert_eq!(h.highest(), Some((4.0, 4.0)));
        // Equal profiles are the first one's, whole.
        let same = a.higher(&profile(&[
            run(0.0, 2.0, 0.0, 2.0, 1),
            run(2.0, 4.0, 2.0, 4.0, 1),
        ]));
        assert_eq!(same, a);
    }

    #[test]
    fn the_middle_of_a_level_top_is_its_highest_point() {
        let p = profile(&[
            run(0.0, 1.0, 0.0, 1.0, 0),
            run(1.0, 3.0, 1.0, 1.0, 0),
            run(3.0, 4.0, 1.0, 0.0, 0),
        ]);
        assert_eq!(p.highest(), Some((2.0, 1.0)));
        assert_eq!(Profile::default().highest(), None);
    }

    #[test]
    fn the_first_meeting() {
        let level = profile(&[run(0.0, 9.0, 3.0, 3.0, 0)]);
        let host = |peak: f64| profile(&[run(0.0, 4.0, 0.0, peak, 1), run(4.0, 8.0, peak, 0.0, 1)]);
        assert_eq!(level.first_not_above(&host(6.0)), Some(2.0));
        // Level with the peak, exactly or to within the tolerance: the peak itself.
        assert_eq!(level.first_not_above(&host(3.0)), Some(4.0));
        assert_eq!(level.first_not_above(&host(3.0 - T_ON / 2.0)), Some(4.0));
        assert_eq!(level.first_not_above(&host(3.0 + T_ON / 2.0)), Some(4.0));
        assert_eq!(level.first_not_above(&host(2.9)), None);
        // Not above it to begin with.
        assert_eq!(
            profile(&[run(0.0, 9.0, 0.0, 9.0, 0)]).first_not_above(&host(3.0)),
            Some(0.0)
        );
        // A gap ends the walk, whatever lies beyond it.
        let broken = profile(&[run(0.0, 1.0, 0.0, 1.0, 1), run(2.0, 5.0, 9.0, 9.0, 1)]);
        assert_eq!(level.first_not_above(&broken), None);
    }
}
