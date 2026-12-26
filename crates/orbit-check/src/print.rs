//! Work package: Verification. Prints a report as `orbit prove` shows it: the text and the JSON of 12.6.
//!
//! The command itself (evaluate, certify, exit code) is the app's. It hands over the bundle, the report and a way to turn
//! a source location into `file:line:column`, which only the source map can do.

use std::fmt::Write;

use orbit_base::bundle::*;
use orbit_base::ids::{InstId, Loc};
use serde_json::{json, Value};

/// What the report does not hold of itself.
pub struct Heading<'a> {
    /// the model's file, as it was given
    pub model: &'a str,
    /// `file:line:column` of a location (2.8)
    pub place: &'a dyn Fn(&Loc) -> Option<String>,
    /// the classes listed (`--only`); empty for all. It changes what is shown and never the verdict
    pub only: &'a [ObligationClass],
}

struct Counts {
    blocks: usize,
    instances: usize,
    bodies: usize,
    cells: usize,
    proven: usize,
    refuted: usize,
    undecided: usize,
}

fn count(bundle: &ProofBundle, report: &Report) -> Counts {
    let of = |v: Verdict| report.verdicts.iter().filter(|r| r.2 == v).count();
    Counts {
        // A block is written somewhere; what a kind expands to is not.
        blocks: bundle.instances.iter().filter(|r| r.at.is_some()).count(),
        instances: bundle.instances.len(),
        bodies: bundle.bodies.len(),
        cells: bundle.bodies.iter().map(|b| b.cells.len()).sum(),
        proven: of(Verdict::Proven),
        refuted: of(Verdict::Refuted),
        undecided: of(Verdict::Undecided),
    }
}

/// `6412` as `6,412`.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn instance(bundle: &ProofBundle, id: InstId) -> Option<&InstRow> {
    bundle.instances.iter().find(|r| r.inst == id)
}

fn path(bundle: &ProofBundle, id: InstId) -> String {
    instance(bundle, id).map_or_else(|| format!("{id:?}"), |r| r.path.clone())
}

/// Where a block is written: its own location, or that of the nearest block above it that has one.
fn place(bundle: &ProofBundle, heading: &Heading, id: InstId) -> Option<String> {
    let mut at = Some(id);
    for _ in 0..=bundle.instances.len() {
        let row = instance(bundle, at?)?;
        if let Some(loc) = &row.at {
            return (heading.place)(loc);
        }
        at = row.parent;
    }
    None
}

fn is_listed(heading: &Heading, class: ObligationClass) -> bool {
    heading.only.is_empty() || heading.only.contains(&class)
}

/// The kinds of narrowing that are counted and not listed.
fn tally(row: &NarrowRow) -> Option<usize> {
    match &*row.what {
        "sliver" => Some(0),
        "crossing" => Some(1),
        what if what.contains(": ") => Some(2),
        _ => None,
    }
}

fn narrowed(bundle: &ProofBundle, report: &Report) -> String {
    let mut out = String::new();
    let mut counts = [0usize; 3];
    let mut opt_outs = Vec::new();
    for row in &report.narrowed {
        if let Some(slot) = tally(row).and_then(|i| counts.get_mut(i)) {
            *slot += 1;
            if row.what.contains(": ") {
                opt_outs.push(format!("{} on {}", row.what, path(bundle, row.subject)));
            }
            continue;
        }
        let _ = write!(out, "{} {}", row.what, path(bundle, row.subject));
        if let Some(object) = row.object {
            let _ = write!(out, " → {}", path(bundle, object));
        }
        if row.volume > 0.0 {
            let _ = write!(out, " {:.3} m³", row.volume);
        }
        if row.reported {
            out.push_str(" (reported)");
        }
        out.push_str("   ");
    }
    let [slivers, crossings, outs] = counts;
    let _ = write!(
        out,
        "slivers {slivers}   crossings {crossings}   opt-outs {outs}"
    );
    if !opt_outs.is_empty() {
        let _ = write!(out, " ({})", opt_outs.join(", "));
    }
    out
}

/// One obligation that is not proven: its class and subjects with their places, then what is wrong, a clause to a line.
fn failure(
    bundle: &ProofBundle,
    heading: &Heading,
    row: &(ObligationClass, Vec<InstId>, Verdict, String),
) -> String {
    let (class, subjects, verdict, message) = row;
    let mut out = format!("{}  {class:?}", format!("{verdict:?}").to_lowercase());
    for id in subjects {
        let kind = instance(bundle, *id)
            .and_then(|r| bundle.kinds.get(r.kind as usize))
            .map_or("", |k| &k.name);
        let _ = write!(out, "   {kind} `{}`", path(bundle, *id));
        if let Some(at) = place(bundle, heading, *id) {
            let _ = write!(out, "   {at}");
        }
    }
    out.push('\n');
    for clause in message.split("; ") {
        let _ = writeln!(out, "  {clause}");
    }
    out
}

/// The report as text. An accepted model gets its counts and what was narrowed; a rejected one what is wrong with it.
pub fn text(bundle: &ProofBundle, report: &Report, heading: &Heading) -> String {
    let n = count(bundle, report);
    let mut out = String::new();
    for row in &report.verdicts {
        if row.2 != Verdict::Proven && is_listed(heading, row.0) {
            out.push_str(&failure(bundle, heading, row));
        }
    }
    if !report.accepted {
        let _ = writeln!(
            out,
            "REJECTED  {} refuted, {} undecided",
            thousands(n.refuted),
            thousands(n.undecided)
        );
        return out;
    }
    let _ = writeln!(
        out,
        "model      {}   catalog {}   rules {}   support: connectivity only",
        heading.model, bundle.catalog, bundle.rules
    );
    let _ = writeln!(
        out,
        "blocks {}  instances {}  bodies {}  cells {}",
        thousands(n.blocks),
        thousands(n.instances),
        thousands(n.bodies),
        thousands(n.cells)
    );
    for (word, number, note) in [
        (
            "proven",
            n.proven,
            "   geometric, re-derived by orbit-check",
        ),
        (
            "attested",
            report.attested as usize,
            "   ranges, requires, schedule contents, floor guards",
        ),
        ("refuted", n.refuted, ""),
        ("undecided", n.undecided, ""),
    ] {
        let _ = writeln!(out, "{word:<10}{:>6}{note}", thousands(number));
    }
    let _ = writeln!(out, "narrowed   {}", narrowed(bundle, report));
    out.push_str("ACCEPTED\n");
    out
}

/// The same content as a JSON value, with instance paths, for agents.
pub fn json(bundle: &ProofBundle, report: &Report, heading: &Heading) -> Value {
    let n = count(bundle, report);
    let block = |id: InstId| json!({ "path": path(bundle, id), "at": place(bundle, heading, id) });
    let verdicts: Vec<Value> = report
        .verdicts
        .iter()
        .filter(|r| is_listed(heading, r.0))
        .map(|(class, subjects, verdict, message)| {
            json!({
                "class": class,
                "subjects": subjects.iter().map(|s| block(*s)).collect::<Vec<_>>(),
                "verdict": verdict,
                "message": message,
            })
        })
        .collect();
    let narrowed: Vec<Value> = report
        .narrowed
        .iter()
        .map(|r| {
            json!({
                "what": &*r.what,
                "subject": block(r.subject),
                "object": r.object.map(block),
                "volume": r.volume,
                "reported": r.reported,
            })
        })
        .collect();
    json!({
        "model": heading.model,
        "catalog": bundle.catalog,
        "rules": &*bundle.rules,
        "support": "connectivity only",
        "accepted": report.accepted,
        "counts": {
            "blocks": n.blocks,
            "instances": n.instances,
            "bodies": n.bodies,
            "cells": n.cells,
            "proven": n.proven,
            "attested": report.attested,
            "refuted": n.refuted,
            "undecided": n.undecided,
        },
        "verdicts": verdicts,
        "narrowed": narrowed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::fixtures::{boxes, STRAIGHT};
    use orbit_base::ids::RecordId;

    #[test]
    fn thousands_are_grouped() {
        for (n, text) in [
            (0, "0"),
            (999, "999"),
            (1284, "1,284"),
            (1_234_567, "1,234,567"),
        ] {
            assert_eq!(thousands(n), text);
        }
    }

    fn located() -> (ProofBundle, Report) {
        let mut b = boxes(STRAIGHT, 0.0);
        b.instances[0].at = Some(Loc {
            record: RecordId(7),
            field: None,
            tokens: None,
        });
        b.instances[1].parent = Some(b.instances[0].inst);
        let row = |what: &str, object, volume, reported| NarrowRow {
            what: what.into(),
            subject: b.instances[1].inst,
            object,
            volume,
            reported,
        };
        let left = b.instances[0].inst;
        let r = Report {
            verdicts: vec![
                (
                    ObligationClass::C1,
                    vec![left],
                    Verdict::Proven,
                    "fine".into(),
                ),
                (
                    ObligationClass::L1,
                    vec![b.instances[1].inst],
                    Verdict::Refuted,
                    "meets `left`; available 1.095 m, required 2.032 m".into(),
                ),
            ],
            attested: 3,
            narrowed: vec![
                row("well", Some(left), 0.8621, false),
                row("under", Some(left), 0.0, false),
                row("sliver", None, 1e-7, false),
                row("railing: none", None, 0.0, false),
                row("crossing", None, 0.0, true),
            ],
            accepted: false,
        };
        (b, r)
    }

    #[test]
    fn a_rejected_model_as_text() {
        let (b, r) = located();
        let place = |l: &Loc| Some(format!("starter.oil:{}:1", l.record.0));
        let mut h = Heading {
            model: "starter.oil",
            place: &place,
            only: &[],
        };
        assert_eq!(
            text(&b, &r, &h),
            "refuted  L1   object `right`   starter.oil:7:1\n  meets `left`\n  available 1.095 m, required 2.032 m\n\
             REJECTED  1 refuted, 0 undecided\n"
        );
        // `--only` hides the line and not the verdict.
        h.only = &[ObligationClass::S1];
        assert_eq!(text(&b, &r, &h), "REJECTED  1 refuted, 0 undecided\n");
        assert_eq!(json(&b, &r, &h)["verdicts"], json!([]));
        assert_eq!(json(&b, &r, &h)["accepted"], json!(false));
    }

    #[test]
    fn an_accepted_model_as_text_and_json() {
        let (b, mut r) = located();
        r.verdicts.pop();
        r.accepted = true;
        let h = Heading {
            model: "starter.oil",
            place: &|_| None,
            only: &[],
        };
        assert_eq!(
            text(&b, &r, &h),
            "model      starter.oil   catalog 1   rules irc   support: connectivity only\n\
             blocks 1  instances 2  bodies 2  cells 2\n\
             proven         1   geometric, re-derived by orbit-check\n\
             attested       3   ranges, requires, schedule contents, floor guards\n\
             refuted        0\n\
             undecided      0\n\
             narrowed   well right → left 0.862 m³   under right → left   slivers 1   crossings 1   opt-outs 1 \
             (railing: none on right)\n\
             ACCEPTED\n"
        );
        let v = json(&b, &r, &h);
        assert_eq!(v["counts"]["cells"], json!(2));
        assert_eq!(v["verdicts"][0]["subjects"][0]["path"], json!("left"));
        assert_eq!(v["narrowed"][0]["object"]["path"], json!("left"));
    }
}
