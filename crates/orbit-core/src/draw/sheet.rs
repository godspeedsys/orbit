//! Work package: Drawings. Implements sheet layout and `Model::sheets` (13.8).
//!
//! `issue` lays out a set of views and schedules on sheets for one unit policy. Positions follow the writer (`svg.rs`):
//! millimetres from the lower left corner of the paper, a drawing by the lower left corner of its extent.
//!
//! What the spec leaves open:
//!
//! - The declared sheets come first, and automatic ones hold every view and schedule that is on none of them.
//! - Views stand in rows from the upper left corner, on one base line; a row and a sheet are as full as they get in reading
//!   order. A schedule that is longer than its sheet goes on beside or after it.
//! - An automatic sheet is of the smallest size that its first view needs, and the next view of another size begins one.
//! - Of a declared sheet without a size, or issued in the other unit system, the next larger size is tried until its views
//!   fit. Views without a scale share the largest at which all of them do.

use orbit_base::draw::{Drawing, Sheet, Table, TitleBlock};
use orbit_base::units::{message_metres, UnitPolicy, UnitSystem};

use crate::diag::{codes, Diag, Severity};
use crate::draw::notes::{annotated, paper_box, scale_text, title};
use crate::draw::schedule::{marks, schedule, Marks, ScheduleDef};
use crate::draw::source::DrawModel;
use crate::draw::svg::{drawing_area, table_size_mm};
use crate::draw::view::{default_scales, scale_in, ViewDef};
use crate::eval::Model;
use crate::ids::{InstId, Sym};
use crate::num::{Rect2, V2};

/// Between two views, and between a view and the border.
const GUTTER_MM: f64 = 8.0;
/// A length on paper that is no length.
const HAIR_MM: f64 = 1.0e-6;

/// The three series of sheets, each from its smallest to its largest: "A0 to A4, ARCH A to E and ANSI A to E" (13.8), lying
/// on their long side, in millimetres. The n-th of one is paired with the n-th of the others.
pub const SIZES: [[(&str, f64, f64); 5]; 3] = [
    [
        ("A4", 297.0, 210.0),
        ("A3", 420.0, 297.0),
        ("A2", 594.0, 420.0),
        ("A1", 841.0, 594.0),
        ("A0", 1189.0, 841.0),
    ],
    [
        ("ARCH A", 304.8, 228.6),
        ("ARCH B", 457.2, 304.8),
        ("ARCH C", 609.6, 457.2),
        ("ARCH D", 914.4, 609.6),
        ("ARCH E", 1219.2, 914.4),
    ],
    [
        ("ANSI A", 279.4, 215.9),
        ("ANSI B", 431.8, 279.4),
        ("ANSI C", 558.8, 431.8),
        ("ANSI D", 863.6, 558.8),
        ("ANSI E", 1117.6, 863.6),
    ],
];

/// The place of an automatic sheet in its series: A2 and ARCH C.
const AUTOMATIC: usize = 2;

/// A size of paper: its series and its place in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    series: usize,
    step: usize,
}

impl Size {
    /// By its name, however it is spelled: `ARCH C`, `arch_c`.
    pub fn named(name: &str) -> Option<Size> {
        let plain = |s: &str| -> String {
            let letters = s.chars().filter(|c| c.is_ascii_alphanumeric());
            letters.map(|c| c.to_ascii_uppercase()).collect()
        };
        let name = plain(name);
        SIZES.iter().enumerate().find_map(|(series, sizes)| {
            let step = sizes.iter().position(|(n, _, _)| plain(n) == name)?;
            Some(Size { series, step })
        })
    }

    fn row(self) -> (&'static str, f64, f64) {
        let row = SIZES.get(self.series).and_then(|s| s.get(self.step));
        row.copied().unwrap_or(("A2", 594.0, 420.0))
    }

    pub fn name(self) -> &'static str {
        self.row().0
    }

    pub fn mm(self) -> V2 {
        let (_, x, y) = self.row();
        V2::new(x, y)
    }

    /// The default size of a sheet nobody sized.
    pub fn automatic(system: UnitSystem) -> Size {
        let series = usize::from(system == UnitSystem::Imperial);
        Size {
            series,
            step: AUTOMATIC,
        }
    }

    /// "The paired size: A4 to A0 with ARCH A to E, and with ANSI A to E" (13.8).
    pub fn paired(self, system: UnitSystem) -> Size {
        let series = match (system, self.series) {
            (UnitSystem::Metric, _) => 0,
            (UnitSystem::Imperial, 0) => 1,
            (UnitSystem::Imperial, s) => s,
        };
        Size { series, ..self }
    }

    pub fn larger(self) -> Option<Size> {
        let step = self.step + 1;
        (step < SIZES.first().map_or(0, |s| s.len())).then_some(Size { step, ..self })
    }

    /// This size and every larger one.
    fn and_larger(self) -> impl Iterator<Item = Size> {
        std::iter::successors(Some(self), |s| s.larger())
    }
}

/// A view or a schedule on a declared sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub of: InstId,
    /// Its lower left corner on the paper, in millimetres; None: in reading order.
    pub at: Option<V2>,
}

/// A `sheet` block (8.5).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetDef {
    pub inst: InstId,
    pub name: Sym,
    /// None is `auto`.
    pub size: Option<Sym>,
    /// The size when it is issued in the other unit system.
    pub size_alt: Option<Sym>,
    /// For the views that give none.
    pub scale: Option<f64>,
    pub entries: Vec<Entry>,
    pub title: Option<String>,
}

/// All that is to be drawn of a document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetDef {
    pub views: Vec<ViewDef>,
    pub schedules: Vec<ScheduleDef>,
    pub sheets: Vec<SheetDef>,
    /// Whether what is on no declared sheet gets automatic ones (8.5).
    pub automatic: bool,
}

/// The sheets of a set, and what there is to say of it. A sheet that is refused is not among them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Issue {
    pub sheets: Vec<Sheet>,
    pub diags: Vec<Diag>,
}

/// "Until obligation D1 exists every title block says the sheet is unchecked" (15.4).
const UNCHECKED: &str = "UNCHECKED: this sheet has not been compared with the model.";

/// "The notes of an automatic set state what the set does not contain, so it is not mistaken for a permit set" (13.8).
const LEFT_OUT: [&str; 7] = [
    "Not a permit set. It has no foundation plan.",
    "No ceiling-height lines under sloping ceilings.",
    "No storey or ceiling heights beyond the level marks.",
    "No wall-type or hatch legend.",
    "Roof pitch and overhang are on the roof plan only.",
    "No keynotes and no specifications.",
    "Support is checked for connectivity only.",
];

/// Something to place: its size on paper, and what it is.
#[derive(Clone, Debug)]
struct Item {
    size: V2,
    what: What,
}

#[derive(Clone, Debug)]
enum What {
    /// with what its dimensions leave out, and where its box begins from the corner of its extent
    View(Box<Drawing>, Vec<InstId>, V2, String),
    Table(Table),
}

/// A sheet before it has a number among the others.
struct Page {
    name: Option<Sym>,
    title: Option<String>,
    size: Size,
    items: Vec<(Item, V2)>,
}

struct Layout<'a> {
    model: &'a DrawModel<'a>,
    set: &'a SetDef,
    units: &'a UnitPolicy,
    marks: Marks,
    diags: Vec<Diag>,
}

fn diag(code: &'static str, severity: Severity, subject: InstId, message: String) -> Diag {
    Diag {
        code,
        severity,
        subject: Some(subject),
        at: None,
        message,
        notes: Vec::new(),
        fixes: Vec::new(),
    }
}

/// Lays a set out for a unit policy, and gives the named sheets, or all of them when none is named. Section 13.8.
///
/// "A sheet is declared in the document's system. Issued in the other, its scales map to their neighbours, its size to
/// `size_alt`, or to the paired size when none is given, and the layout is run again."
pub fn issue(model: &DrawModel, set: &SetDef, names: &[Sym], units: &UnitPolicy) -> Issue {
    let marks = marks(model);
    let mut layout = Layout {
        model,
        set,
        units,
        diags: marks.diags.clone(),
        marks,
    };
    let mut pages: Vec<Page> = Vec::new();
    for def in &set.sheets {
        pages.extend(layout.declared(def));
    }
    if set.automatic {
        pages.extend(layout.automatic());
    }
    let taken: Vec<Sym> = pages.iter().filter_map(|p| p.name.clone()).collect();
    let mut number = 100;
    for p in &mut pages {
        while p.name.is_none() {
            number += 1;
            let name: Sym = format!("a{number}").into();
            p.name = (!taken.contains(&name)).then_some(name);
        }
    }
    let of = pages.len() as u32;
    let mut sheets: Vec<Sheet> = pages
        .into_iter()
        .zip(1..)
        .map(|(p, n)| layout.sheet(p, (n, of)))
        .collect();
    let index = sheets
        .iter()
        .map(|s| (s.title.number.clone(), s.title.title.clone()))
        .collect();
    if let Some(first) = sheets.first_mut().filter(|_| set.automatic) {
        first.index = index;
    }
    sheets.retain(|s| names.is_empty() || names.contains(&s.name));
    Issue {
        sheets,
        diags: layout.diags,
    }
}

/// The room a sheet has for views, and where it begins.
fn room(size: Size) -> Rect2 {
    let area = drawing_area(size.mm());
    let margin = V2::new(GUTTER_MM, GUTTER_MM);
    Rect2 {
        min: area.min + margin,
        max: area.max - margin,
    }
}

fn fits(size: V2, room: V2) -> bool {
    size.x <= room.x + HAIR_MM && size.y <= room.y + HAIR_MM
}

/// "Views are placed in reading order in a grid inside the border": for each size the page and the lower left corner, from
/// the upper left corner of the room, y down.
fn flow(sizes: &[V2], room: V2) -> Vec<(usize, V2)> {
    let mut out: Vec<(usize, V2)> = Vec::new();
    let (mut page, mut top, mut x, mut height) = (0, 0.0, 0.0, 0.0f64);
    let mut row = 0;
    for (i, s) in sizes.iter().enumerate() {
        let is_new = x > 0.0;
        if is_new && x + s.x > room.x + HAIR_MM {
            (top, x, height, row) = (top + height + GUTTER_MM, 0.0, 0.0, i);
        }
        let taller = height.max(s.y);
        if top + taller > room.y + HAIR_MM && (top > 0.0 || x > 0.0) {
            (page, top, x, height, row) = (page + 1, 0.0, 0.0, 0.0, i);
        }
        height = height.max(s.y);
        out.push((page, V2::new(x, top + height)));
        // The row stands on one base line.
        for (_, at) in out.iter_mut().skip(row) {
            at.y = top + height;
        }
        x += s.x + GUTTER_MM;
    }
    out
}

impl Layout<'_> {
    fn system(&self) -> UnitSystem {
        self.units.primary.system
    }

    /// Whether the set is issued in the system it is not declared in.
    fn is_other(&self) -> bool {
        self.system() != self.model.document.units
    }

    fn scale(&self, stated: f64) -> f64 {
        if self.is_other() {
            scale_in(stated, self.system())
        } else {
            stated
        }
    }

    /// A view at a scale. One that cannot be drawn is reported and left out.
    fn view(&mut self, def: &ViewDef, scale: f64) -> Option<Item> {
        let at = ViewDef {
            scale: Some(scale),
            ..def.clone()
        };
        let made = annotated(self.model, &at, &self.set.views, &self.marks.of, self.units);
        match made {
            Ok(made) => {
                for i in made.undrawn {
                    let message = format!(
                        "the dimension {} is not on {}: its ends have to be in the view and apart from each other in a \
                         direction the view shows",
                        self.model.name_of(i),
                        title(self.model, def),
                    );
                    self.say(diag(codes::E_RANGE, Severity::Error, i, message));
                }
                let covered = paper_box(&made.drawing);
                let (min, size) = if covered.is_empty() {
                    (V2::ZERO, V2::ZERO)
                } else {
                    (covered.min, covered.size())
                };
                let name = title(self.model, def);
                Some(Item {
                    size,
                    what: What::View(Box::new(made.drawing), made.unlocated, min, name),
                })
            }
            Err(e) => {
                let message = format!("the view {} cannot be drawn: {e}", def.name);
                self.say(diag(codes::E_INTERNAL, Severity::Error, def.inst, message));
                None
            }
        }
    }

    fn say(&mut self, d: Diag) {
        if !self.diags.contains(&d) {
            self.diags.push(d);
        }
    }

    fn table(&self, def: &ScheduleDef) -> Item {
        let table = schedule(self.model, def, &self.marks, self.units);
        Item {
            size: table_size_mm(&table).unwrap_or(V2::ZERO),
            what: What::Table(table),
        }
    }

    /// "`E-SHEET-OVERFLOW`, with the extent that would fit: the remedy is a smaller `extent` or a stated scale."
    fn overflow(&mut self, inst: InstId, name: &str, sheet: &str, room: V2, scale: Option<f64>) {
        let system = self.system();
        let remedy = scale.map(|s| {
            let real = |mm: f64| message_metres(mm.max(0.0) / 1000.0 / s, 1);
            format!(
                "; at {} an extent of {} by {} with its dimensions and title would fit",
                scale_text(s, system),
                real(room.x),
                real(room.y)
            )
        });
        let message = format!(
            "{name} does not fit {sheet}{}",
            remedy.as_deref().unwrap_or("")
        );
        self.say(diag(
            codes::E_SHEET_OVERFLOW,
            Severity::Error,
            inst,
            message,
        ));
    }

    // ---- Automatic sheets ----

    /// "Automatic sheets are A2 (ARCH C), take as many pages as their views need, and step to A1 and A0 for a view that does
    /// not fit at 1:500."
    fn automatic(&mut self) -> Vec<Page> {
        let set = self.set;
        let placed = |i: InstId| {
            let mut entries = set.sheets.iter().flat_map(|s| &s.entries);
            entries.any(|e| e.of == i)
        };
        let least = Size::automatic(self.system());
        let mut items: Vec<(Size, Item)> = Vec::new();
        for def in set.views.iter().filter(|v| !placed(v.inst)) {
            let scales: Vec<f64> = match def.scale {
                Some(s) => vec![self.scale(s)],
                None => default_scales(self.system()).collect(),
            };
            let mut found = None;
            let mut is_drawn = true;
            // The larger sheets are for what does not fit the first at any scale, so they start at the smallest.
            'sizes: for size in least.and_larger() {
                let area = room(size).size();
                let first = if size == least { 0 } else { scales.len() - 1 };
                for scale in scales.iter().skip(first) {
                    let Some(item) = self.view(def, *scale) else {
                        is_drawn = false;
                        break 'sizes;
                    };
                    if fits(item.size, area) {
                        found = Some((size, item));
                        break 'sizes;
                    }
                }
            }
            match found {
                Some(item) => items.push(item),
                None if is_drawn => {
                    let largest = least.and_larger().last().unwrap_or(least);
                    let area = room(largest).size();
                    let name = format!("the view {}", def.name);
                    let last = scales.last().copied();
                    self.overflow(def.inst, &name, largest.name(), area, last);
                }
                None => {}
            }
        }
        for def in set.schedules.iter().filter(|s| !placed(s.inst)) {
            let item = self.table(def);
            let area = room(least).size();
            if item.size.x > area.x {
                let name = format!("the schedule {}", def.name);
                self.overflow(def.inst, &name, least.name(), area, None);
                continue;
            }
            items.extend(broken(item, area.y).into_iter().map(|i| (least, i)));
        }

        let mut pages = Vec::new();
        let mut rest = items.into_iter().peekable();
        while let Some((size, first)) = rest.next() {
            let mut run = vec![first];
            while let Some((_, item)) = rest.next_if(|(s, _)| *s == size) {
                run.push(item);
            }
            pages.extend(paged(run, size));
        }
        pages
    }

    // ---- Declared sheets ----

    /// "A view that does not fit a declared sheet at a declared scale is the error `E-SHEET-OVERFLOW`", and there is no
    /// sheet then.
    fn declared(&mut self, def: &SheetDef) -> Option<Page> {
        let is_other = self.is_other();
        let stated = |name: &Option<Sym>| name.as_ref().map(|n| (n.clone(), Size::named(n)));
        for name in [&def.size, &def.size_alt] {
            if let Some((name, None)) = stated(name) {
                let message = format!("{} is no size of sheet", name);
                self.say(diag(
                    codes::E_SHEET_OVERFLOW,
                    Severity::Error,
                    def.inst,
                    message,
                ));
                return None;
            }
        }
        let own = def.size.as_ref().and_then(|n| Size::named(n));
        let alt = def.size_alt.as_ref().and_then(|n| Size::named(n));
        let size = match (own, alt) {
            (_, Some(alt)) if is_other => alt,
            (Some(own), _) if is_other => own.paired(self.system()),
            (Some(own), _) => own,
            (None, _) => Size::automatic(self.system()),
        };
        let may_step = own.is_none() || is_other;
        let sizes: Vec<Size> = size
            .and_larger()
            .take(if may_step { 5 } else { 1 })
            .collect();
        let declared_on = own.unwrap_or(Size::automatic(self.model.document.units));

        let set = self.set;
        let views = |e: &Entry| set.views.iter().find(|v| v.inst == e.of);
        let shared = def.scale.map(|s| self.scale(s));
        let is_free = |v: &ViewDef| v.scale.is_none() && shared.is_none();
        let has_free = def.entries.iter().filter_map(&views).any(is_free);
        let scales: Vec<f64> = if has_free {
            default_scales(self.system()).collect()
        } else {
            vec![shared.unwrap_or(1.0)]
        };
        let mut worst: Option<(InstId, String, Option<f64>)> = None;
        // Whether what does not fit would do so alone.
        let mut is_crowded = false;
        for scale in &scales {
            // The items do not depend on the paper.
            let mut items: Vec<(Item, Option<V2>)> = Vec::new();
            for e in &def.entries {
                if let Some(v) = views(e) {
                    let own = v.scale.map(|s| self.scale(s)).or(shared);
                    items.push((self.view(v, own.unwrap_or(*scale))?, e.at));
                } else if let Some(s) = set.schedules.iter().find(|s| s.inst == e.of) {
                    items.push((self.table(s), e.at));
                }
            }
            // A larger scale on a larger sheet is not better than the default sheet at a smaller one.
            let is_last = scales.last() == Some(scale);
            let tried = if is_last {
                sizes.as_slice()
            } else {
                sizes.get(..1).unwrap_or(&[])
            };
            for on in tried {
                match placed(&items, *on, declared_on, is_other) {
                    Ok(places) => {
                        if *on != size && is_other {
                            let message = format!(
                                "the sheet {} does not fit {} in this unit system and is on {}",
                                def.name,
                                size.name(),
                                on.name()
                            );
                            let note = Severity::Note;
                            self.say(diag(codes::N_SHEET_STEPPED, note, def.inst, message));
                        }
                        let items = items.into_iter().map(|(i, _)| i).zip(places).collect();
                        return Some(Page {
                            name: Some(def.name.clone()),
                            title: def.title.clone(),
                            size: *on,
                            items,
                        });
                    }
                    Err(i) => {
                        let of = items.get(i).map(|(item, _)| item.name());
                        let is_flowing = |(item, at): &(Item, Option<V2>)| {
                            at.is_none() && fits(item.size, room(*on).size())
                        };
                        is_crowded = items.get(i).is_some_and(is_flowing);
                        let e = def.entries.get(i).map_or(def.inst, |e| e.of);
                        let (name, at) = of.unwrap_or_default();
                        worst = Some((e, name, at));
                    }
                }
            }
        }
        if let Some((inst, name, scale)) = worst {
            let last = sizes.last().copied().unwrap_or(size);
            let sheet = format!("the sheet {} ({})", def.name, last.name());
            if is_crowded {
                let message = format!("{name} does not fit {sheet} beside what else is on it");
                let error = Severity::Error;
                self.say(diag(codes::E_SHEET_OVERFLOW, error, inst, message));
                return None;
            }
            self.overflow(inst, &name, &sheet, room(last).size(), scale);
        }
        None
    }

    // ---- The sheet ----

    fn sheet(&mut self, page: Page, number: (u32, u32)) -> Sheet {
        let doc = &self.model.document;
        let system = self.system();
        let name = page.name.unwrap_or_else(|| "sheet".into());
        let mut titles: Vec<String> = Vec::new();
        let mut scales: Vec<String> = Vec::new();
        let mut unlocated: Vec<(String, InstId, Vec<Sym>)> = Vec::new();
        let mut has_plan = false;
        let mut out = Sheet {
            name: name.clone(),
            size: page.size.name().into(),
            size_mm: page.size.mm(),
            placed: Vec::new(),
            tables: Vec::new(),
            title: TitleBlock::default(),
            index: Vec::new(),
        };
        for (item, at) in page.items {
            let heading = match item.what {
                What::View(d, left, min, title) => {
                    let scale = scale_text(d.scale, system);
                    if !scales.contains(&scale) {
                        scales.push(scale);
                    }
                    has_plan |= matches!(&*d.kind, "plan" | "roof_plan" | "site_plan");
                    if !left.is_empty() {
                        let mut names: Vec<Sym> =
                            left.iter().map(|i| self.model.name_of(*i)).collect();
                        names.sort();
                        unlocated.push((title.clone(), d.view, names));
                    }
                    out.placed.push((*d, at - min));
                    title
                }
                What::Table(t) => {
                    let title = t.name.to_string();
                    out.tables.push((t, at));
                    title
                }
            };
            if !titles.contains(&heading) {
                titles.push(heading);
            }
        }
        let mut notes = vec![UNCHECKED.to_owned()];
        for (title, view, names) in unlocated {
            let which = format!(
                "Not located by a dimension on {title}: {}.",
                names.join(", ")
            );
            notes.push(which);
            for name in names {
                let message = format!("{name} is not located by any dimension on {title}");
                let warning = Severity::Warning;
                self.say(diag(codes::W_DIM_UNLOCATED, warning, view, message));
            }
        }
        // Beside the index, on the first sheet: a set that is automatic but for some sheets of its author's is no permit set
        // either.
        if self.set.automatic && number.0 == 1 {
            notes.extend(LEFT_OUT.map(str::to_owned));
        }
        out.title = TitleBlock {
            project: if doc.project.is_empty() {
                doc.title.clone()
            } else {
                doc.project.clone()
            },
            address: doc.address.clone(),
            designer: doc.designer.clone(),
            number: name.to_uppercase(),
            page: number,
            title: page.title.unwrap_or_else(|| heading(&titles)),
            scale: match scales.as_slice() {
                [] => String::new(),
                [one] => one.clone(),
                _ => "as shown".to_owned(),
            },
            units_note: units_note(self.units),
            date: doc.date.clone(),
            north: has_plan.then_some(doc.north),
            notes,
        };
        out
    }
}

impl Item {
    /// What to call it in a message, and its scale.
    fn name(&self) -> (String, Option<f64>) {
        match &self.what {
            What::View(d, ..) => (format!("the view {}", d.name), Some(d.scale)),
            What::Table(t) => (format!("the {}", t.name.to_lowercase()), None),
        }
    }
}

/// The title of a sheet nobody titled: its one view, or two, or what they have in common.
fn heading(titles: &[String]) -> String {
    match titles {
        [] => String::new(),
        [one] => one.clone(),
        [first, second] => {
            let mut second = second.clone();
            if let Some(c) = second.get(..1).map(str::to_lowercase) {
                second.replace_range(..1, &c);
            }
            format!("{first} and {second}")
        }
        _ => {
            let mut kinds: Vec<String> = Vec::new();
            for t in titles {
                let last = t.split_whitespace().last().unwrap_or("").to_lowercase();
                let kind = match last.as_str() {
                    "plan" => "plans",
                    "elevation" => "elevations",
                    "schedule" => "schedules",
                    _ if t.starts_with("Section") => "sections",
                    _ => "views",
                };
                if !kinds.iter().any(|k| k == kind) {
                    kinds.push(kind.to_owned());
                }
            }
            let text = match kinds.split_last() {
                Some((last, [])) => last.clone(),
                Some((last, before)) => format!("{} and {last}", before.join(", ")),
                None => String::new(),
            };
            crate::draw::notes::sentence(&text)
        }
    }
}

/// What the numbers of a sheet are in.
fn units_note(units: &UnitPolicy) -> String {
    let of = |system: UnitSystem, in_metres: bool| match (system, in_metres) {
        (UnitSystem::Metric, false) => "millimetres",
        (UnitSystem::Metric, true) => "metres",
        (UnitSystem::Imperial, _) => "feet and inches",
    };
    let first = of(units.primary.system, units.primary.metric_m);
    let second = units
        .secondary
        .map(|s| format!(", {} in brackets", of(s.system, s.metric_m)));
    let elevations = match (units.primary.system, units.primary.metric_m) {
        (UnitSystem::Metric, false) => "; elevations in metres",
        _ => "",
    };
    format!(
        "Dimensions in {first}{}{elevations}",
        second.unwrap_or_default()
    )
}

/// Items of one size in pages, in reading order.
fn paged(items: Vec<Item>, size: Size) -> Vec<Page> {
    let room = room(size);
    let sizes: Vec<V2> = items.iter().map(|i| i.size).collect();
    let mut out: Vec<Page> = Vec::new();
    for (item, (page, at)) in items.into_iter().zip(flow(&sizes, room.size())) {
        while out.len() <= page {
            out.push(Page {
                name: None,
                title: None,
                size,
                items: Vec::new(),
            });
        }
        if let Some(p) = out.get_mut(page) {
            p.items
                .push((item, V2::new(room.min.x + at.x, room.max.y - at.y)));
        }
    }
    out
}

/// The places of the entries of a declared sheet: the lower left corner of each box. An error is the one that does not fit.
fn placed(
    items: &[(Item, Option<V2>)],
    on: Size,
    declared_on: Size,
    is_other: bool,
) -> Result<Vec<V2>, usize> {
    let area = drawing_area(on.mm());
    let free: Vec<(usize, V2)> = items
        .iter()
        .enumerate()
        .filter(|(_, (_, at))| at.is_none())
        .map(|(i, (item, _))| (i, item.size))
        .collect();
    let sizes: Vec<V2> = free.iter().map(|(_, s)| *s).collect();
    let room = room(on);
    let mut out = vec![V2::ZERO; items.len()];
    for ((i, size), (page, at)) in free.iter().zip(flow(&sizes, room.size())) {
        if page > 0 || !fits(*size, room.size()) {
            return Err(*i);
        }
        if let Some(o) = out.get_mut(*i) {
            *o = V2::new(room.min.x + at.x, room.max.y - at.y);
        }
    }
    for (i, (item, at)) in items.iter().enumerate() {
        let Some(at) = at else { continue };
        // "Positions given with `at` are kept in proportion to the drawing area."
        let at = if is_other {
            let from = drawing_area(declared_on.mm());
            let (p, was, is) = (*at - from.min, from.size(), area.size());
            area.min + V2::new(p.x * is.x / was.x, p.y * is.y / was.y)
        } else {
            *at
        };
        // A view is placed by the corner of its extent, and its dimensions and title reach beyond that.
        let corner = match &item.what {
            What::View(_, _, min, _) => at + *min,
            What::Table(_) => at,
        };
        let far = corner + item.size;
        let is_in = corner.x >= area.min.x - HAIR_MM
            && corner.y >= area.min.y - HAIR_MM
            && far.x <= area.max.x + HAIR_MM
            && far.y <= area.max.y + HAIR_MM;
        if !is_in {
            return Err(i);
        }
        if let Some(o) = out.get_mut(i) {
            *o = corner;
        }
    }
    Ok(out)
}

/// A schedule in parts no taller than a sheet has room for, each with its title and its header.
fn broken(item: Item, height: f64) -> Vec<Item> {
    let What::Table(table) = &item.what else {
        return vec![item];
    };
    if item.size.y <= height {
        return vec![item];
    }
    let empty = Table {
        rows: Vec::new(),
        ..table.clone()
    };
    let head = table_size_mm(&empty).map_or(0.0, |s| s.y);
    let each = (item.size.y - head) / table.rows.len().max(1) as f64;
    let count = (((height - head) / each).floor() as usize).max(1);
    table
        .rows
        .chunks(count)
        .enumerate()
        .map(|(i, rows)| {
            let part = Table {
                name: match i {
                    0 => table.name.clone(),
                    _ => format!("{} (continued)", table.name).into(),
                },
                rows: rows.to_vec(),
                ..table.clone()
            };
            Item {
                size: table_size_mm(&part).unwrap_or(V2::ZERO),
                what: What::Table(part),
            }
        })
        .collect()
}

impl Model {
    /// The named sheets, laid out for a unit system. Section 13.8.
    pub fn sheets(&self, names: &[Sym], units: &UnitPolicy) -> Vec<Sheet> {
        todo!("Drawings: Model::sheets: fill a DrawModel and a SetDef from the evaluated model and call issue")
    }
}
