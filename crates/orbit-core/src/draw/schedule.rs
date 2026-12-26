//! Work package: Drawings. Implements schedules and marks (13.8, 10.4).
//!
//! A mark names a type: instances whose rows agree in every column but where they are share one. A schedule is a table of
//! the rows the kinds give (`Presentation::row`), with every cell formatted for the sheet's units.

use std::collections::{BTreeMap, BTreeSet};

use orbit_base::class::{class_table, ClassSpec};
use orbit_base::draw::{Table, TextPart};
use orbit_base::units::UnitPolicy;

use crate::diag::{codes, Diag, Severity};
use crate::draw::plan::formatted;
use crate::draw::source::DrawModel;
use crate::ids::{InstId, Sym};
use crate::num::T_IN;
use crate::value::{Selector, Value};

/// A `schedule` block (8.5).
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduleDef {
    pub inst: InstId,
    pub name: Sym,
    pub of: Selector,
    /// Empty: the default columns of the class (8.6).
    pub columns: Vec<Sym>,
    /// One row for each mark, with a count.
    pub group: bool,
}

/// The mark of every instance that has one, and what is wrong with them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub of: BTreeMap<InstId, Sym>,
    pub diags: Vec<Diag>,
}

/// Where an instance is and what it is called, and what is worked out from that: none of it is part of its type.
const PLACE: [&str; 8] = [
    "mark",
    "name",
    "level",
    "host",
    "sill_elev",
    "head_elev",
    "count",
    "levels",
];

type Row = Vec<(Sym, Value)>;

fn cell<'a>(row: &'a Row, column: &str) -> Option<&'a Value> {
    row.iter().find(|(c, _)| &**c == column).map(|(_, v)| v)
}

/// Whether two cells say the same: a size worked out at two places may differ by noise.
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Length(x), Value::Length(y))
        | (Value::Elev(x), Value::Elev(y))
        | (Value::Area(x), Value::Area(y))
        | (Value::Slope(x), Value::Slope(y))
        | (Value::Angle(x), Value::Angle(y))
        | (Value::Number(x), Value::Number(y)) => (x - y).abs() <= T_IN,
        _ => a == b,
    }
}

fn same_type(a: &Row, b: &Row) -> bool {
    let of = |r: &Row| -> BTreeMap<Sym, Value> {
        r.iter()
            .filter(|(c, _)| !PLACE.contains(&&**c))
            .cloned()
            .collect()
    };
    let (a, b) = (of(a), of(b));
    a.len() == b.len()
        && a.iter()
            .zip(&b)
            .all(|((c, v), (d, w))| c == d && same_value(v, w))
}

fn stated(row: &Row) -> Option<Sym> {
    let text = match cell(row, "mark")? {
        Value::Word(w) => w.to_string(),
        Value::Text(parts) => parts
            .iter()
            .map(|p| match p {
                TextPart::Lit(s) => s.as_str(),
                _ => "",
            })
            .collect(),
        _ => return None,
    };
    match text.trim() {
        "" | "auto" => None,
        mark => Some(mark.into()),
    }
}

/// The marks of a model: "instances whose schedule rows agree in every column but level and host share one mark. An
/// instance without a `mark` field gets a derived one: the class prefix and a number, by the first appearance of its type
/// in document order." One that is written holds for its whole type, and no other type is numbered like it. "Two instances
/// that carry one stated mark and differ in a scheduled column are `W-MARK-DUP`." Section 10.4.
pub fn marks(model: &DrawModel) -> Marks {
    let classes = class_table();
    struct Type<'a> {
        class: &'a Sym,
        row: &'a Row,
        mark: Option<Sym>,
        insts: Vec<InstId>,
    }
    let mut types: Vec<Type> = Vec::new();
    let mut out = Marks::default();
    for (inst, row) in &model.rows {
        let Some(class) = model.insts.get(inst).map(|i| &i.class) else {
            continue;
        };
        let has_marks = classes.iter().any(|c| c.name == *class && c.mark.is_some());
        if !has_marks {
            continue;
        }
        let own = stated(row);
        let alike = types.iter_mut().find(|t| {
            let fits = t.mark.is_none() || own.is_none() || t.mark == own;
            fits && t.class == class && same_type(t.row, row)
        });
        match alike {
            Some(t) => {
                t.insts.push(*inst);
                t.mark = t.mark.take().or(own);
            }
            None => types.push(Type {
                class,
                row,
                mark: own,
                insts: vec![*inst],
            }),
        }
    }
    let taken: BTreeSet<Sym> = types.iter().filter_map(|t| t.mark.clone()).collect();
    let mut first: BTreeMap<Sym, InstId> = BTreeMap::new();
    let mut next: BTreeMap<Sym, u32> = BTreeMap::new();
    for t in &types {
        let prefix = classes.iter().find(|c| c.name == *t.class);
        let prefix = prefix.and_then(|c| c.mark.clone()).unwrap_or_default();
        let mark = t.mark.clone().unwrap_or_else(|| {
            let n = next.entry(prefix.clone()).or_insert(0);
            loop {
                *n += 1;
                let mark: Sym = format!("{prefix}{n}").into();
                if !taken.contains(&mark) {
                    return mark;
                }
            }
        });
        if let (Some(inst), Some(other)) = (t.insts.first(), first.get(&mark)) {
            let names = [model.name_of(*other), model.name_of(*inst)];
            out.diags.push(Diag {
                code: codes::W_MARK_DUP,
                severity: Severity::Warning,
                subject: Some(*inst),
                at: None,
                message: format!(
                    "{} and {} both carry the mark {mark} and are not alike: a mark names one type",
                    names[0], names[1]
                ),
                notes: Vec::new(),
                fixes: Vec::new(),
            });
        }
        if let Some(inst) = t.insts.first() {
            first.entry(mark.clone()).or_insert(*inst);
        }
        out.of
            .extend(t.insts.iter().map(|inst| (*inst, mark.clone())));
    }
    out
}

/// A value as a cell of a schedule, formatted.
fn printed(model: &DrawModel, value: &Value, units: &UnitPolicy) -> String {
    let quantity = |part: TextPart| match formatted(&part, units) {
        TextPart::Lit(s) => s,
        _ => String::new(),
    };
    let several = |values: &[Value]| {
        let all: Vec<String> = values.iter().map(|v| printed(model, v, units)).collect();
        all.join(", ")
    };
    match value {
        Value::Length(x) => quantity(TextPart::Length(*x)),
        Value::Area(x) => quantity(TextPart::Area(*x)),
        Value::Elev(x) => quantity(TextPart::Elev(*x)),
        Value::Slope(x) => quantity(TextPart::Slope(*x)),
        Value::Angle(x) => format!("{}°", trimmed(x.to_degrees(), 1)),
        Value::Number(x) => trimmed(*x, 3),
        Value::Percent(x) => format!("{}%", trimmed(x * 100.0, 1)),
        Value::Ratio(a, b) => format!("{}:{}", trimmed(*a, 3), trimmed(*b, 3)),
        Value::Int(n) => n.to_string(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.to_owned(),
        Value::Word(w) => w.replace('_', " "),
        Value::Text(parts) => parts.iter().map(|p| quantity(p.clone())).collect(),
        Value::Block(b) => model.name_of(*b).to_string(),
        Value::Material(m) => model.material(*m).name.to_string(),
        Value::List(v) | Value::Tuple(v) => several(v),
        _ => String::new(),
    }
}

/// A number with at most so many decimals.
pub(crate) fn trimmed(x: f64, places: usize) -> String {
    let text = format!("{x:.places$}");
    let text = match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.'),
        false => &text,
    };
    match text {
        "-0" => "0".to_owned(),
        t => t.to_owned(),
    }
}

/// The letters of a mark and then its number, so that W2 comes before W10.
fn natural(mark: &str) -> (String, u64, String) {
    let digits = mark.trim_start_matches(|c: char| !c.is_ascii_digit());
    let letters = mark.strip_suffix(digits).unwrap_or(mark);
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let (number, rest) = digits.split_at(end);
    (
        letters.to_owned(),
        number.parse().unwrap_or(0),
        rest.to_owned(),
    )
}

/// The default schedules (8.5): "`doors`, `windows`, `spaces`, and `stairs`, `glazing` and `skylights` when the model has
/// any". One without rows is not made: an empty table says nothing.
pub fn default_schedules(model: &DrawModel, id: impl Fn(&str) -> InstId) -> Vec<ScheduleDef> {
    let has = |class: &str| {
        let of = |i: &InstId| model.insts.get(i).is_some_and(|i| &*i.class == class);
        model.rows.iter().any(|(i, _)| of(i))
    };
    ["door", "window", "space", "stair", "glazing", "skylight"]
        .into_iter()
        .filter(|class| has(class))
        .filter_map(|class| {
            let spec = class_table().into_iter().find(|c| &*c.name == class)?;
            let (name, _) = spec.schedule?;
            Some(ScheduleDef {
                inst: id(&name),
                name,
                of: Selector::Class(class.into()),
                columns: Vec::new(),
                group: true,
            })
        })
        .collect()
}

/// `doors` is "Door schedule".
fn title(def: &ScheduleDef) -> Sym {
    let known = [
        ("doors", "Door schedule"),
        ("windows", "Window schedule"),
        ("spaces", "Room schedule"),
        ("stairs", "Stair schedule"),
        ("glazing", "Glazing schedule"),
        ("skylights", "Skylight schedule"),
        ("fixtures", "Fixture schedule"),
    ];
    let found = known.iter().find(|(name, _)| *name == &*def.name);
    let made = || crate::draw::notes::sentence(&def.name);
    found.map_or_else(made, |(_, t)| (*t).to_owned()).into()
}

/// The table of a schedule: "collects the row of every selected instance, each cell a typed value formatted for the sheet's
/// units. Instances of one mark are one row, with a count and the levels they occur on; `group: false` lists every instance
/// on a row of its own." Section 13.8.
pub fn schedule(model: &DrawModel, def: &ScheduleDef, marks: &Marks, units: &UnitPolicy) -> Table {
    let listed: Vec<(InstId, &Row)> = model
        .rows
        .iter()
        .filter(|(i, _)| {
            model.insts.contains_key(i) && !model.is_hidden(*i) && model.selects(&def.of, *i)
        })
        .map(|(i, r)| (*i, r))
        .collect();
    let class: Option<ClassSpec> = listed.first().and_then(|(i, _)| {
        let class = model.insts.get(i)?.class.clone();
        class_table().into_iter().find(|c| c.name == class)
    });
    let mut columns = def.columns.clone();
    if columns.is_empty() {
        if let Some((_, defaults)) = class.as_ref().and_then(|c| c.schedule.clone()) {
            columns = defaults;
            // "The built-in door and window add the column `style` to their schedules" (8.6).
            let styled = listed.iter().any(|(_, r)| cell(r, "style").is_some());
            if let (Some(i), true) = (columns.iter().position(|c| &**c == "head"), styled) {
                columns.insert(i + 1, "style".into());
            }
        }
    }

    // The rows, each of the instances it stands for.
    let mut rows: Vec<Vec<(InstId, &Row)>> = Vec::new();
    for (inst, row) in listed {
        let mark = marks.of.get(&inst);
        let alike = rows.iter_mut().find(|r| {
            let first = r.first();
            def.group
                && mark.is_some()
                && first.is_some_and(|(i, r)| marks.of.get(i) == mark && same_type(r, row))
        });
        match alike {
            Some(r) => r.push((inst, row)),
            None => rows.push(vec![(inst, row)]),
        }
    }
    rows.sort_by_cached_key(|r| {
        let mark = r.first().and_then(|(i, _)| marks.of.get(i));
        mark.map(|m| natural(m))
    });
    let is_counted = def.group && class.is_some_and(|c| c.mark.is_some());
    if is_counted && !columns.iter().any(|c| &**c == "count") {
        let after = columns.iter().position(|c| &**c == "mark");
        columns.insert(after.map_or(0, |i| i + 1), "count".into());
    }

    let text = |insts: &[(InstId, &Row)], column: &Sym| -> String {
        match &**column {
            "count" => return insts.len().to_string(),
            "mark" => {
                let mark = insts.first().and_then(|(i, _)| marks.of.get(i));
                return mark.map(|m| m.to_string()).unwrap_or_default();
            }
            _ => {}
        }
        // What differs within a type is where its instances are: all of it is listed, each once.
        let mut all: Vec<String> = Vec::new();
        for (inst, row) in insts {
            let one = match (cell(row, column), &**column) {
                (Some(v), _) => printed(model, v, units),
                (None, "name") => model.name_of(*inst).to_string(),
                (None, "level") => {
                    let on = model.insts.get(inst).map(|i| i.storeys.clone());
                    let names: Vec<_> = on.iter().flatten().map(|l| model.name_of(*l)).collect();
                    names.join(", ")
                }
                (None, _) => String::new(),
            };
            if !one.is_empty() && !all.contains(&one) {
                all.push(one);
            }
        }
        all.join(", ")
    };
    Table {
        schedule: def.inst,
        name: title(def),
        rows: rows
            .iter()
            .map(|insts| {
                let cells = columns
                    .iter()
                    .map(|c| vec![TextPart::Lit(text(insts, c))])
                    .collect();
                (insts.iter().map(|(i, _)| *i).collect(), cells)
            })
            .collect(),
        columns,
    }
}
