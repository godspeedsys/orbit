//! Work package: Verification. Implements R1: the rule measurements over the registry of 7.2 (12.3).
//!
//! Every row of the subject's profile whose `when` matches its facts is owed. A checked row is measured here from the
//! cells; an attested one must be in the bundle's table, and is compared only.

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{TOL, V2, V3};
use orbit_base::rules::{rule_registry, Cmp, Measure, RuleDef};

use crate::bounds::Fail;
use crate::cells::slice;
use crate::index::Index;
use crate::stairs::{Measured, Stair};

fn no(why: String) -> Fail {
    Fail::Refuted(why)
}

/// `value` against a limit, with `TOL` in the design's favour (7.2). False for a NaN.
fn passes(value: f64, cmp: Cmp, limit: f64) -> bool {
    match cmp {
        Cmp::AtMost => value <= limit + TOL,
        Cmp::AtLeast => value >= limit - TOL,
    }
}

fn judge(rule: &RuleDef, m: &Measured) -> Result<(), Fail> {
    let limit = rule.limit.metres();
    if passes(m.value, rule.cmp, limit) {
        return Ok(());
    }
    let word = match rule.cmp {
        Cmp::AtMost => "at most",
        Cmp::AtLeast => "at least",
    };
    Err(no(format!(
        "{}: {} measures {:.1} mm, {word} {:.1} mm is required",
        rule.id,
        m.what,
        m.value * 1000.0,
        limit * 1000.0
    )))
}

/// The rows of the registry an instance owes.
pub fn owed(ix: &Index, inst: InstId) -> Vec<RuleDef> {
    let (profile, class) = (ix.profile(inst), ix.class(inst));
    rule_registry()
        .into_iter()
        .filter(|r| &*r.profile == profile && &*r.class == class)
        .filter(|r| r.when.iter().all(|(k, v)| ix.has_fact(inst, k, v)))
        .collect()
}

/// R1 for one instance.
pub fn hold(ix: &Index, inst: InstId) -> Result<String, Fail> {
    let rules = owed(ix, inst);
    let is_stair = ix.class(inst) == "stair";
    let mut stair = None;
    if is_stair {
        let s = Stair::read(ix, inst)?;
        shape(ix, &s)?;
        stair = Some(s);
    }
    let mut undecided = None;
    let mut measured = 0usize;
    let (mut checked, mut attested) = (0usize, 0usize);
    for rule in &rules {
        if !rule.checked {
            match attests(ix, inst, rule) {
                Ok(()) => attested += 1,
                Err(Fail::Undecided(why)) => {
                    undecided.get_or_insert(why);
                }
                refuted => return refuted.map(|()| String::new()),
            }
            continue;
        }
        let values = match (&stair, rule.measure) {
            (Some(s), m) => s.measure(ix, m)?,
            (None, Measure::DoorClear) => vec![door_clear(ix, inst)?],
            (None, m) => {
                return Err(Fail::Undecided(format!(
                    "{}: {m:?} is not measured on a {}",
                    rule.id,
                    ix.class(inst)
                )))
            }
        };
        for m in &values {
            judge(rule, m)?;
        }
        measured += values.len();
        checked += 1;
    }
    if let Some(s) = &stair {
        // A stair that says nothing of its railing has one (7.7).
        if ix.fact(inst, "railing") != Some("none") {
            for f in &s.flights {
                if s.rails(ix, f).is_empty() {
                    return Err(no(format!("flight {} has no handrail", f.index + 1)));
                }
            }
        }
    }
    if let Some(why) = undecided {
        return Err(Fail::Undecided(why));
    }
    Ok(format!(
        "{checked} rules measured in {measured} places, {attested} attested"
    ))
}

/// The limits depend on the fact `shape`, so a stair that states none, or not its own, would be held to others or to none.
fn shape(ix: &Index, s: &Stair) -> Result<(), Fail> {
    let stated = ix.fact(s.inst, "shape");
    let turns = |a: V2, b: V2| (a.dot(b), a.cross(b));
    let dirs: Vec<V2> = s.flights.iter().map(|f| f.row.dir).collect();
    let fits = match stated {
        Some("spiral") => s.is_spiral(),
        Some("straight") => !s.is_spiral() && dirs.len() == 1,
        Some("l") => {
            !s.is_spiral() && matches!(dirs.as_slice(), [a, b] if turns(*a, *b).0.abs() < 1.0e-6)
        }
        Some("u") => {
            !s.is_spiral()
                && matches!(dirs.as_slice(), [a, b] if turns(*a, *b).0 < 0.0
                    && turns(*a, *b).1.abs() < 1.0e-6)
        }
        _ => false,
    };
    if !fits {
        return Err(no(format!(
            "the stair states the shape `{}`, which its row does not have",
            stated.unwrap_or("")
        )));
    }
    if stated == Some("spiral") && ix.profile(s.inst) == "ibc" {
        return Err(no("a spiral stair is not permitted under `ibc`".into()));
    }
    Ok(())
}

/// An attested row: present, holding, and not contradicted by the number it states.
fn attests(ix: &Index, inst: InstId, rule: &RuleDef) -> Result<(), Fail> {
    let mut rows = ix
        .bundle
        .attested
        .iter()
        .filter(|a| a.subject == inst && a.rule == rule.id)
        .peekable();
    if rows.peek().is_none() {
        return Err(Fail::Undecided(format!(
            "{} is attested by the evaluator, and no row does",
            rule.id
        )));
    }
    for a in rows {
        if !a.holds {
            return Err(no(format!("{} does not hold: {}", rule.id, a.message)));
        }
        if let Some(value) = a.measured {
            let what = "the attested value".into();
            judge(rule, &Measured { value, what })?;
        }
    }
    Ok(())
}

/// The clear width of a hinged door: between the innermost `frame` faces of the two jambs, less the thickness of the leaf
/// standing open between them.
fn door_clear(ix: &Index, door: InstId) -> Result<Measured, Fail> {
    let face = ix
        .bundle
        .claims
        .iter()
        .filter(|c| c.claimant == door)
        .find_map(|c| c.face.as_ref())
        .ok_or_else(|| no("the door stands in no face, so it has no clear width".into()))?;
    let cells = ix.cells_of(door);
    let leaf: Vec<V3> = cells
        .iter()
        .filter(|(_, r, _)| &*r.role == "leaf")
        .flat_map(|(_, _, c)| c.pts.iter().map(|p| face.frame.local_point(*p)))
        .collect();
    let range = |v: V3| {
        leaf.iter()
            .map(|p| v.dot(*p))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| {
                (a.min(t), b.max(t))
            })
    };
    if leaf.is_empty() {
        return Err(no("a hinged door has no `leaf` cell".into()));
    }
    let ((x0, x1), (y0, y1), (z0, z1)) = (range(V3::X), range(V3::Y), range(V3::Z));
    let (across, up) = (0.5 * (x0 + x1), 0.5 * (y0 + y1));
    let (mut left, mut right) = (f64::NEG_INFINITY, f64::INFINITY);
    // The frame at the height of the middle of the leaf is its two jambs.
    for (_, row, cell) in cells.iter().filter(|(_, r, _)| &*r.role == "frame") {
        let level = |p: V3| {
            let q = face.frame.local_point(p);
            V3::new(q.x, q.z, q.y - up)
        };
        let (a, b) = slice(row, cell, level, -0.5 * TOL, 0.5 * TOL).extent(V2::new(1.0, 0.0));
        if a > b {
            continue;
        }
        if 0.5 * (a + b) < across {
            left = left.max(b);
        } else {
            right = right.min(a);
        }
    }
    if !left.is_finite() || !right.is_finite() {
        return Err(no("the door has no `frame` cell on one of its jambs".into()));
    }
    let leaves = ix
        .bundle
        .clearances
        .iter()
        .filter(|c| c.owner == door && matches!(c.kind, ClearanceKind::Swing { .. }))
        .count()
        .max(1);
    Ok(Measured {
        value: right - left - leaves as f64 * (z1 - z0),
        what: "the clear width".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every checked row of the registry: its limit passes, `TOL` beyond it passes, and 1 mm beyond it fails with the
    /// rule's id and both numbers.
    #[test]
    fn every_row_is_judged_at_its_limit() {
        let rows: Vec<RuleDef> = rule_registry().into_iter().filter(|r| r.checked).collect();
        assert!(rows.len() > 10);
        for rule in &rows {
            let limit = rule.limit.metres();
            let beyond = match rule.cmp {
                Cmp::AtMost => 1.0,
                Cmp::AtLeast => -1.0,
            };
            let at = |value: f64| {
                let what = "riser 3".into();
                judge(rule, &Measured { value, what })
            };
            assert!(at(limit).is_ok(), "{}", rule.id);
            assert!(at(limit + beyond * 0.9 * TOL).is_ok(), "{}", rule.id);
            assert!(at(limit - beyond * 0.5).is_ok(), "{}", rule.id);
            assert!(at(f64::NAN).is_err(), "{}", rule.id);
            let Err(Fail::Refuted(why)) = at(limit + beyond * 0.001) else {
                panic!("{} lets 1 mm pass", rule.id);
            };
            let numbers = format!(
                "{}: riser 3 measures {:.1} mm, ",
                rule.id,
                (limit + beyond * 0.001) * 1000.0
            );
            assert!(why.starts_with(&numbers), "{why}");
            assert!(
                why.contains(&format!("{:.1} mm is required", limit * 1000.0)),
                "{why}"
            );
        }
    }
}
