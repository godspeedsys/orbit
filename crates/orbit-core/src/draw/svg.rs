//! Work package: Drawings (day-0 track "Writers", 15.2). Implements the SVG writer of 13.8.
//!
//! The writer is trusted to draw the IR (13.10), so it decides nothing about the model: it places what the IR holds on
//! paper, in the IR's order, and never moves, merges or clips it. One user unit of the file is one millimetre of paper.
//!
//! What the IR leaves to the writer is fixed here once, and the parts a sheet layout or a second writer must agree with
//! are public: `drawing_area`, `table_size_mm`, `dims_on_paper`, `text_width_mm`, `pen_style` and the constants.
//! Conventions:
//!
//! - Positions on a sheet (`Sheet::placed`, `Sheet::tables`) are millimetres from the lower left corner of the paper, y up.
//!   A drawing's position is where the lower left corner of its extent's bounds goes; a table's is its own lower left
//!   corner. A drawing with no extent is placed by the origin of its view.
//! - `Drawing::scale` is paper over real: 1:50 is 0.02 (2.2). Angles are radians, counter-clockwise.
//! - A text height is the height of its capitals, as lettering heights are stated on drawings.
//! - Every text arrives formatted: `Model::drawing` and `Model::sheets` are the one place that prints a quantity (13.1). A
//!   text or a schedule that still holds a typed part cannot be drawn, and neither can a primitive that has no finite
//!   place on paper. A comment stands where it would have been.

use std::fmt::Write;

use orbit_base::draw::{
    DimValue, Drawing, Hatch, Pen, Prim2, Sheet, Table, TextAnchor, TextPart, TitleBlock,
};
use orbit_base::num::{Rect2, V2, V3};

/// The blank margin between the edge of the paper and the border.
pub const MARGIN_MM: f64 = 10.0;
/// The width of the title strip, inside the border along its right side.
pub const TITLE_STRIP_MM: f64 = 60.0;
/// The small text size of 13.5: dimensions, marks, tables, notes.
pub const TEXT_MM: f64 = 2.5;

const HEADING_MM: f64 = 3.5;
const TITLE_MM: f64 = 5.0;
/// Baseline to baseline, in text heights.
const LINE_PITCH: f64 = 1.6;
/// Capitals of Helvetica are 0.718 of the font size.
const CAP_HEIGHT: f64 = 0.718;
/// Clear space round the text of a title field, and of a table cell.
const PAD_MM: f64 = 2.0;
const CELL_PAD_MM: f64 = 1.5;
const ROW_MM: f64 = 5.5;
const NORTH_MM: f64 = 24.0;

/// Between a measured point and the start of its witness line.
const WITNESS_GAP_MM: f64 = 1.0;
/// How far a witness line runs past the dimension line.
const WITNESS_PAST_MM: f64 = 1.5;
/// Half the length of a tick.
const TICK_MM: f64 = 1.5;
/// Between a line and the text above it.
const TEXT_GAP_MM: f64 = 1.0;
/// From a dimension line to the near side of a text that is moved out on a leader: clear of the texts on the line, and
/// inside the 8 mm between two tiers (13.7), short of the ticks of the next one.
const MOVED_MM: f64 = 4.1;
/// Between a leader and its text.
const LEADER_GAP_MM: f64 = 0.5;
/// The clear space kept round a moved text.
const CLEAR_MM: f64 = 0.25;

/// No paper is this large. A coordinate beyond it is an error in the IR, not a place.
const PAPER_MAX_MM: f64 = 1.0e6;
/// Half the last digit of the file: a shorter distance on paper is no distance.
const RESOLUTION_MM: f64 = 0.0005;
/// The lean in radians up to which a dimension is upright: one lattice step (2.1) over a centimetre.
const UPRIGHT: f64 = 1.0e-4;
/// The closest a hatch is drawn.
const HATCH_MIN_MM: f64 = 0.05;

/// Writes a sheet as SVG "at physical size in millimetres". A `Dim` is drawn by one fixed convention, and its strings are
/// emitted as they stand in the IR. Section 13.8.
pub fn write(sheet: &Sheet) -> String {
    let size = paper(sheet.size_mm);
    let mut w = Writer {
        body: String::new(),
        height: size.y,
        hatches: Vec::new(),
        lost: false,
    };
    w.border(size);
    for (drawing, at) in &sheet.placed {
        w.drawing(drawing, *at);
    }
    for (table, at) in &sheet.tables {
        w.table(table, *at);
    }
    w.title_strip(&sheet.title, &sheet.index, size);

    let (width, height) = (num(size.x), num(size.y));
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}mm\" height=\"{height}mm\" \
         viewBox=\"0 0 {width} {height}\" fill=\"none\" stroke=\"#000\" stroke-linecap=\"round\" \
         stroke-linejoin=\"round\" font-family=\"Helvetica, Arial, sans-serif\" xml:space=\"preserve\">"
    );
    let name = format!("{} {}", sheet.title.number, sheet.title.title);
    let name = match name.trim() {
        "" => &sheet.name,
        named => named,
    };
    let _ = writeln!(out, "<title>{}</title>", escape(name));
    if !w.hatches.is_empty() {
        out.push_str("<defs>\n");
        for (i, pattern) in w.hatches.iter().enumerate() {
            let _ = writeln!(out, "<pattern id=\"h{}\" {pattern}</pattern>", i + 1);
        }
        out.push_str("</defs>\n");
    }
    out.push_str(&w.body);
    out.push_str("</svg>\n");
    out
}

/// The part of a sheet that views and schedules may use, in millimetres from the lower left corner of the paper: inside
/// the border, left of the title strip. Empty of area when the paper is smaller than its margins and the strip.
pub fn drawing_area(size_mm: V2) -> Rect2 {
    let inner = border(paper(size_mm));
    let right = (inner.max.x - TITLE_STRIP_MM).max(inner.min.x);
    Rect2 {
        min: inner.min,
        max: V2::new(right, inner.max.y),
    }
}

/// The size on paper of a schedule as the writer draws it. None while a cell still holds a typed part: its width is not
/// known before it is formatted.
pub fn table_size_mm(table: &Table) -> Option<V2> {
    let grid = Grid::of(table)?;
    Some(V2::new(grid.width(), grid.height()))
}

/// The weight of a pen on paper in millimetres, and its dashes (on, off, …), empty for a solid line. Section 13.5.
pub fn pen_style(pen: Pen) -> (f64, &'static [f64]) {
    match pen {
        Pen::Cut => (0.50, &[]),
        Pen::Outline => (0.35, &[]),
        Pen::Medium => (0.25, &[]),
        Pen::Fine | Pen::Dim => (0.18, &[]),
        Pen::Center => (0.18, &[6.0, 1.0, 1.0, 1.0]),
        Pen::Hidden | Pen::Above => (0.18, &[2.0, 1.0]),
        Pen::Hatch => (0.13, &[]),
    }
}

/// The width of a text on paper, from the standard widths of Helvetica. A character the table does not hold counts as a
/// wide one, so that a text is never given less room than it takes.
pub fn text_width_mm(text: &str, height_mm: f64) -> f64 {
    let thousandths: f64 = text.chars().map(|c| f64::from(char_width(c))).sum();
    thousandths / 1000.0 * height_mm / CAP_HEIGHT
}

/// Helvetica, U+0020 to U+007E, in thousandths of the font size.
#[rustfmt::skip]
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // space to /
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, // 0 to ?
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, // @ to O
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, // P to _
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, // ` to o
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, // p to ~
];

fn char_width(c: char) -> u32 {
    let known = (c as usize)
        .checked_sub(0x20)
        .and_then(|i| HELVETICA.get(i));
    match (known, c) {
        (Some(w), _) => u32::from(*w),
        (None, '°') => 400,
        (None, '²' | '³' | '·') => 333,
        (None, '±' | '×' | '–') => 584,
        (None, 'æ') => 889,
        (None, 'ß'..='ÿ') => 611,
        (None, _) => 1000,
    }
}

/// Paper with a size that can be written down.
fn paper(size_mm: V2) -> V2 {
    let side = |v: f64| {
        if v.is_finite() {
            v.clamp(0.0, PAPER_MAX_MM)
        } else {
            0.0
        }
    };
    V2::new(side(size_mm.x), side(size_mm.y))
}

fn border(size: V2) -> Rect2 {
    let far = |v: f64| (v - MARGIN_MM).max(MARGIN_MM);
    Rect2 {
        min: V2::new(MARGIN_MM, MARGIN_MM),
        max: V2::new(far(size.x), far(size.y)),
    }
}

/// The one number format of the file: at most three decimals (a micrometre of paper), no trailing zeros, no minus zero.
fn num(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text {
        "-0" => "0".to_owned(),
        _ => text.to_owned(),
    }
}

/// Text for XML content and quoted attributes. White space becomes a space; a character XML 1.0 cannot carry becomes
/// U+FFFD.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(' '),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => out.push('\u{fffd}'),
            _ => out.push(c),
        }
    }
    out
}

/// The parts of a formatted text in one string, or None when one of them is still a quantity.
fn text_of(parts: &[TextPart]) -> Option<String> {
    let literal = |part: &TextPart| match part {
        TextPart::Lit(s) => Some(s.clone()),
        TextPart::Length(_) | TextPart::Area(_) | TextPart::Elev(_) | TextPart::Slope(_) => None,
    };
    parts.iter().map(literal).collect()
}

/// What a dimension prints: the first value, then any other in brackets, `12'-6" [3810]` (13.9).
fn dim_text(values: &[DimValue]) -> String {
    let mut out = String::new();
    for (i, value) in values.iter().enumerate() {
        if i == 0 {
            out.push_str(&value.text);
        } else {
            let _ = write!(out, " [{}]", value.text);
        }
    }
    out
}

/// Breaks a text into lines no wider than `width`, between words where it can and inside a word where it must.
fn wrap(text: &str, height_mm: f64, width: f64) -> Vec<String> {
    let fits = |s: &str| text_width_mm(s, height_mm) <= width;
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let joined = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if fits(&joined) {
            line = joined;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        for c in word.chars() {
            line.push(c);
            if !fits(&line) && line.chars().nth(1).is_some() {
                line.pop();
                lines.push(std::mem::take(&mut line));
                line.push(c);
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The height of `lines` lines of text, from the top of the first capitals to the last baseline.
fn lines_height(lines: usize, height_mm: f64) -> f64 {
    match lines {
        0 => 0.0,
        n => height_mm + (n - 1) as f64 * LINE_PITCH * height_mm,
    }
}

/// A schedule with its cells printed and its columns measured.
struct Grid {
    /// above the header; empty: none
    title: String,
    /// the header, then the rows
    rows: Vec<Vec<String>>,
    widths: Vec<f64>,
}

impl Grid {
    fn of(table: &Table) -> Option<Grid> {
        let header = table.columns.iter().map(|c| c.replace('_', " ")).collect();
        let mut rows: Vec<Vec<String>> = vec![header];
        for (_, row) in &table.rows {
            rows.push(row.iter().map(|c| text_of(c)).collect::<Option<_>>()?);
        }
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let widths = (0..columns)
            .map(|i| {
                let texts = rows.iter().filter_map(|row| row.get(i));
                let widest = texts.map(|t| text_width_mm(t, TEXT_MM)).fold(0.0, f64::max);
                widest + 2.0 * CELL_PAD_MM
            })
            .collect();
        Some(Grid {
            title: table.name.to_string(),
            rows,
            widths,
        })
    }

    /// Of the columns, without the title.
    fn columns_width(&self) -> f64 {
        self.widths.iter().sum()
    }

    fn rows_height(&self) -> f64 {
        self.rows.len() as f64 * ROW_MM
    }

    fn width(&self) -> f64 {
        self.columns_width()
            .max(text_width_mm(&self.title, HEADING_MM))
    }

    fn height(&self) -> f64 {
        let title = match self.title.as_str() {
            "" => 0.0,
            _ => HEADING_MM + PAD_MM,
        };
        self.rows_height() + title
    }
}

/// One line of the index or the notes: its place from the left of the strip and from the top of the block.
struct StripLine {
    x: f64,
    base: f64,
    text: String,
}

/// The sheet index and the notes in lines of text `h` high, and the height they take.
fn strip_lines(index: &[(String, String)], notes: &[String], h: f64) -> (Vec<StripLine>, f64) {
    let width = TITLE_STRIP_MM - 2.0 * PAD_MM;
    let numbered: Vec<(String, &str)> = (1..)
        .zip(notes)
        .map(|(i, note)| (format!("{i}."), note.as_str()))
        .collect();
    let listed: Vec<(String, &str)> = index
        .iter()
        .map(|(number, title)| (number.clone(), title.as_str()))
        .collect();
    let mut out = Vec::new();
    let mut y = 0.0;
    for (heading, rows) in [("Sheet index", listed), ("Notes", numbered)] {
        if rows.is_empty() {
            continue;
        }
        y += PAD_MM + h;
        out.push(StripLine {
            x: 0.0,
            base: y,
            text: heading.to_owned(),
        });
        let widest = rows.iter().map(|(key, _)| text_width_mm(key, h));
        let indent = (widest.fold(0.0, f64::max) + h).min(width / 2.0);
        for (key, text) in rows {
            let keys = wrap(&key, h, indent);
            let texts = wrap(text, h, width - indent);
            let lines = keys.len().max(texts.len());
            for (x, column) in [(0.0, keys), (indent, texts)] {
                out.extend(column.into_iter().enumerate().map(|(i, text)| StripLine {
                    x,
                    base: y + (i + 1) as f64 * LINE_PITCH * h,
                    text,
                }));
            }
            y += lines as f64 * LINE_PITCH * h;
        }
        y += PAD_MM;
    }
    (out, y)
}

struct Writer {
    body: String,
    /// of the paper: y is up in the IR and down in the file
    height: f64,
    /// each distinct hatch in order of first use, as the inside of its `pattern` element
    hatches: Vec<String>,
    /// something without a finite place on paper was asked for since the last `whole`
    lost: bool,
}

impl Writer {
    /// Runs `draw`, and takes back what it wrote if any of it had no place on paper.
    fn whole(&mut self, draw: impl FnOnce(&mut Writer)) {
        let start = self.body.len();
        self.lost = false;
        draw(self);
        if self.lost {
            self.body.truncate(start);
            self.body
                .push_str("<!-- left out: it has no finite place on this paper -->\n");
            self.lost = false;
        }
    }

    fn unformatted(&mut self) {
        self.body
            .push_str("<!-- left out: it holds a quantity that was not formatted -->\n");
    }

    fn number(&mut self, v: f64) -> String {
        if !v.is_finite() || v.abs() > PAPER_MAX_MM {
            self.lost = true;
        }
        num(v)
    }

    /// A paper point as the file spells it.
    fn xy(&mut self, p: V2) -> (String, String) {
        (self.number(p.x), self.number(self.height - p.y))
    }

    /// Path data through paper points.
    fn path_data(&mut self, pts: &[V2], closed: bool) -> String {
        let mut d = String::new();
        for (i, p) in pts.iter().enumerate() {
            let (x, y) = self.xy(*p);
            let _ = write!(d, "{}{x} {y}", if i == 0 { "M" } else { "L" });
        }
        if closed && !pts.is_empty() {
            d.push('Z');
        }
        d
    }

    fn stroke(&mut self, d: &str, pen: Pen) {
        if !d.is_empty() {
            let _ = writeln!(self.body, "<path d=\"{d}\"{}/>", stroke_attributes(pen));
        }
    }

    fn line(&mut self, a: V2, b: V2, pen: Pen) {
        let d = self.path_data(&[a, b], false);
        self.stroke(&d, pen);
    }

    fn rect(&mut self, r: Rect2, pen: Pen) {
        let d = self.path_data(&corners(r), true);
        self.stroke(&d, pen);
    }

    /// `at` is on the baseline; `angle` turns the text about it, counter-clockwise.
    fn text(&mut self, at: V2, text: &str, height_mm: f64, anchor: TextAnchor, angle: f64) {
        if text.is_empty() {
            return;
        }
        if !height_mm.is_finite() || height_mm <= 0.0 {
            self.lost = true;
        }
        let (x, y) = self.xy(at);
        let size = self.number(height_mm / CAP_HEIGHT);
        let turn = self.number(-angle.to_degrees());
        let _ = write!(self.body, "<text x=\"{x}\" y=\"{y}\" font-size=\"{size}\"");
        self.body.push_str(match anchor {
            TextAnchor::Start => "",
            TextAnchor::Middle => " text-anchor=\"middle\"",
            TextAnchor::End => " text-anchor=\"end\"",
        });
        if turn != "0" {
            let _ = write!(self.body, " transform=\"rotate({turn} {x} {y})\"");
        }
        let _ = writeln!(
            self.body,
            " fill=\"#000\" stroke=\"none\">{}</text>",
            escape(text)
        );
    }

    fn border(&mut self, size: V2) {
        let (width, height) = (num(size.x), num(size.y));
        let _ = writeln!(
            self.body,
            "<rect width=\"{width}\" height=\"{height}\" fill=\"#fff\" stroke=\"none\"/>"
        );
        self.rect(border(size), Pen::Cut);
    }

    fn drawing(&mut self, drawing: &Drawing, at: V2) {
        let _ = writeln!(
            self.body,
            "<g data-view=\"{}\" data-kind=\"{}\">",
            escape(&drawing.name),
            escape(&drawing.kind)
        );
        let place = Place::of(drawing, at);
        let mut dims = dims_on_paper(drawing, at).into_iter();
        for prim in &drawing.prims {
            self.whole(|w| w.prim(prim, &place, &mut dims));
        }
        self.body.push_str("</g>\n");
    }

    /// `dims` holds the drawing's dimensions from this primitive on.
    fn prim(&mut self, prim: &Prim2, place: &Place, dims: &mut impl Iterator<Item = DimOnPaper>) {
        match prim {
            Prim2::Line { a, b, pen, .. } => self.line(place.point(*a), place.point(*b), *pen),
            Prim2::Polyline {
                pts, closed, pen, ..
            } => {
                let d = self.path_data(&place.points(pts), *closed);
                self.stroke(&d, *pen);
            }
            Prim2::Arc {
                c,
                r,
                from,
                to,
                pen,
                ..
            } => self.arc(place.point(*c), r * place.mm, *from, *to, *pen),
            Prim2::Region {
                outer,
                holes,
                hatch,
                poche,
                ..
            } => {
                let mut d = self.path_data(&place.points(outer), true);
                for hole in holes {
                    d.push_str(&self.path_data(&place.points(hole), true));
                }
                let fill = self.fill(*hatch);
                let _ = write!(
                    self.body,
                    "<path d=\"{d}\" fill=\"{fill}\" fill-rule=\"evenodd\" stroke=\"none\""
                );
                if let Some(material) = poche {
                    let _ = write!(self.body, " data-poche=\"{}\"", escape(material));
                }
                self.body.push_str("/>\n");
            }
            Prim2::Text {
                at,
                parts,
                height_mm,
                anchor,
                angle,
                ..
            } => match text_of(parts) {
                Some(text) => self.text(place.point(*at), &text, *height_mm, *anchor, *angle),
                None => self.unformatted(),
            },
            Prim2::Dim { .. } => {
                if let Some(dim) = dims.next() {
                    self.dim(&dim);
                }
            }
            Prim2::Mark {
                at, value, label, ..
            } => self.mark(place.point(*at), label, &value.text),
        }
    }

    /// In pieces of at most a quarter turn: the centre of an SVG arc is found from its end points, which are rounded, and
    /// near a half turn or a full one that puts it visibly off.
    fn arc(&mut self, c: V2, r: f64, from: f64, to: f64, pen: Pen) {
        let sweep = to - from;
        let radius = self.number(r);
        if !(r > 0.0 && sweep.is_finite()) {
            self.lost = true;
            return;
        }
        if sweep.abs() >= std::f64::consts::TAU - 1e-9 {
            let (x, y) = self.xy(c);
            let _ = writeln!(
                self.body,
                "<circle cx=\"{x}\" cy=\"{y}\" r=\"{radius}\"{}/>",
                stroke_attributes(pen)
            );
            return;
        }
        let pieces = (sweep.abs() / std::f64::consts::FRAC_PI_2 - 1e-9)
            .ceil()
            .max(1.0) as u32;
        let on = |t: f64| c + V2::new(libm::cos(t), libm::sin(t)) * r;
        let mut d = self.path_data(&[on(from)], false);
        // Counter-clockwise on paper is SVG's negative direction.
        let flag = u8::from(sweep < 0.0);
        for i in 1..=pieces {
            let t = from + sweep * f64::from(i) / f64::from(pieces);
            let (x, y) = self.xy(on(t));
            let _ = write!(d, "A{radius} {radius} 0 0 {flag} {x} {y}");
        }
        self.stroke(&d, pen);
    }

    /// The `fill` of a hatch. Patterns repeat from the corner of the paper and not from the region, so the hatch of two
    /// regions that meet runs through.
    fn fill(&mut self, hatch: Hatch) -> String {
        let gap = match hatch {
            Hatch::None => return "none".to_owned(),
            Hatch::Solid => return "#000".to_owned(),
            Hatch::Dots => 2.0,
            Hatch::Lines { gap_mm, .. } | Hatch::Cross { gap_mm } | Hatch::Dashes { gap_mm } => {
                gap_mm
            }
        };
        if !gap.is_finite() || gap < HATCH_MIN_MM {
            self.lost = true;
            return String::new();
        }
        let g = self.number(gap);
        let half = num(gap / 2.0);
        let weight = num(pen_style(Pen::Hatch).0);
        let lines = |turn: &str| {
            format!("width=\"{g}\" height=\"{g}\" patternUnits=\"userSpaceOnUse\" patternTransform=\"rotate({turn})\">")
        };
        let pattern = match hatch {
            Hatch::Lines { angle, .. } => {
                let turn = self.number(-angle.to_degrees());
                let open = lines(&turn);
                format!("{open}<path d=\"M0 {half}H{g}\" stroke-width=\"{weight}\"/>")
            }
            Hatch::Cross { .. } => {
                let open = lines("-45");
                format!("{open}<path d=\"M0 {half}H{g}M{half} 0V{g}\" stroke-width=\"{weight}\"/>")
            }
            // Broken lines, each row set half a period on from the last.
            Hatch::Dashes { .. } => {
                let (period, rows, next) = (num(3.0 * gap), num(2.0 * gap), num(1.5 * gap));
                let (from, to, end) = (num(0.5 * gap), num(2.5 * gap), num(3.0 * gap));
                format!(
                    "width=\"{period}\" height=\"{rows}\" patternUnits=\"userSpaceOnUse\">\
                     <path d=\"M{from} {half}H{to}M0 {next}H{g}M{} {next}H{end}\" stroke-width=\"{weight}\" \
                     stroke-linecap=\"butt\"/>",
                    num(2.0 * gap)
                )
            }
            _ => "width=\"2\" height=\"2\" patternUnits=\"userSpaceOnUse\">\
                  <path d=\"M0.35 0.35h0.3v0.3h-0.3ZM1.35 1.35h0.3v0.3h-0.3Z\" fill=\"#000\" stroke=\"none\"/>"
                .to_owned(),
        };
        if self.lost {
            return String::new();
        }
        let known = self.hatches.iter().position(|p| *p == pattern);
        let index = known.unwrap_or_else(|| {
            self.hatches.push(pattern);
            self.hatches.len() - 1
        });
        format!("url(#h{})", index + 1)
    }

    fn dim(&mut self, dim: &DimOnPaper) {
        let mut lines = String::new();
        for line in &dim.lines {
            lines.push_str(&self.path_data(line, false));
        }
        if let Some(leader) = &dim.leader {
            lines.push_str(&self.path_data(leader, false));
        }
        self.stroke(&lines, Pen::Dim);
        let mut ticks = String::new();
        for tick in &dim.ticks {
            ticks.push_str(&self.path_data(tick, false));
        }
        self.stroke(&ticks, Pen::Medium);
        let angle = libm::atan2(dim.reading.y, dim.reading.x);
        self.text(dim.at, &dim.text, TEXT_MM, TextAnchor::Middle, angle);
    }

    /// An elevation mark: a triangle standing on its point at the height it marks, a line at that height, and the name and
    /// the elevation above the line.
    fn mark(&mut self, at: V2, label: &str, value: &str) {
        let text = match (label, value) {
            ("", v) => v.to_owned(),
            (l, "") => l.to_owned(),
            (l, v) => format!("{l} {v}"),
        };
        let text_x = 3.0;
        let end = text_x + text_width_mm(&text, TEXT_MM) + 1.0;
        let left = at + V2::new(-1.5, 2.0);
        let right = at + V2::new(1.5, 2.0);
        let mut d = self.path_data(&[at, right, left], true);
        let level = [at - V2::new(3.0, 0.0), at + V2::new(end, 0.0)];
        d.push_str(&self.path_data(&level, false));
        self.stroke(&d, Pen::Dim);
        let base = at + V2::new(text_x, TEXT_GAP_MM);
        self.text(base, &text, TEXT_MM, TextAnchor::Start, 0.0);
    }

    fn table(&mut self, table: &Table, at: V2) {
        let Some(grid) = Grid::of(table) else {
            self.unformatted();
            return;
        };
        if grid.widths.is_empty() {
            return;
        }
        self.body.push_str("<g data-table=\"\">\n");
        self.whole(|w| w.grid(&grid, at));
        self.body.push_str("</g>\n");
    }

    fn grid(&mut self, grid: &Grid, at: V2) {
        let (width, height) = (grid.columns_width(), grid.rows_height());
        let top = at.y + height;
        let title = V2::new(at.x, top + PAD_MM);
        self.text(title, &grid.title, HEADING_MM, TextAnchor::Start, 0.0);
        let mut rules = String::new();
        for i in 2..grid.rows.len() {
            let y = top - i as f64 * ROW_MM;
            let rule = [V2::new(at.x, y), V2::new(at.x + width, y)];
            rules.push_str(&self.path_data(&rule, false));
        }
        let mut lefts = Vec::with_capacity(grid.widths.len());
        let mut x = at.x;
        for (i, column) in grid.widths.iter().enumerate() {
            if i > 0 {
                rules.push_str(&self.path_data(&[V2::new(x, at.y), V2::new(x, top)], false));
            }
            lefts.push(x);
            x += column;
        }
        self.stroke(&rules, Pen::Fine);
        let under_header = top - ROW_MM;
        self.line(
            V2::new(at.x, under_header),
            V2::new(at.x + width, under_header),
            Pen::Outline,
        );
        let outline = Rect2 {
            min: at,
            max: V2::new(at.x + width, top),
        };
        self.rect(outline, Pen::Outline);
        for (i, row) in grid.rows.iter().enumerate() {
            let base = top - (i + 1) as f64 * ROW_MM + (ROW_MM - TEXT_MM) / 2.0;
            for (left, cell) in lefts.iter().zip(row) {
                let from = V2::new(left + CELL_PAD_MM, base);
                self.text(from, cell, TEXT_MM, TextAnchor::Start, 0.0);
            }
        }
    }

    /// The title strip: from the bottom up the fields, the north arrow, and above them the sheet index and the notes. What
    /// would not fit is set in smaller text, so that nothing is cut short: the index and the notes in what the fields
    /// leave, the fields when they alone are taller than the sheet.
    fn title_strip(&mut self, title: &TitleBlock, index: &[(String, String)], size: V2) {
        let area = drawing_area(size);
        let right = border(size).max.x;
        let (left, bottom, top) = (area.max.x, area.min.y, area.max.y);
        let text_x = left + PAD_MM;
        self.body.push_str("<g data-title=\"\">\n");
        self.line(V2::new(left, bottom), V2::new(left, top), Pen::Cut);

        let prefixed = |label: &str, value: &str| match value {
            "" => String::new(),
            v => format!("{label}: {v}"),
        };
        let page = match title.page {
            (_, 0) => String::new(),
            (n, of) => format!("Sheet {n} of {of}"),
        };
        let fields = [
            (title.project.clone(), HEADING_MM),
            (title.address.clone(), TEXT_MM),
            (title.designer.clone(), TEXT_MM),
            (title.title.clone(), TITLE_MM),
            (prefixed("Scale", &title.scale), TEXT_MM),
            (title.units_note.clone(), TEXT_MM),
            (prefixed("Date", &title.date), TEXT_MM),
            (title.number.clone(), TITLE_MM),
            (page, TEXT_MM),
        ];
        let width = TITLE_STRIP_MM - 2.0 * PAD_MM;
        let north_height = title.north.map_or(0.0, |_| NORTH_MM);
        let mut part = 1.0;
        for smaller in [1.0, 0.8, 0.6, 0.4, 0.2] {
            part = smaller;
            let heights = fields
                .iter()
                .map(|(text, h)| match wrap(text, h * part, width).len() {
                    0 => 0.0,
                    n => lines_height(n, h * part) + 2.0 * PAD_MM * part,
                });
            if heights.sum::<f64>() + north_height <= top - bottom {
                break;
            }
        }
        let mut y = bottom;
        for (text, h) in fields.iter().rev() {
            let (h, pad) = (h * part, PAD_MM * part);
            let lines = wrap(text, h, width);
            if lines.is_empty() {
                continue;
            }
            let field_top = y + lines_height(lines.len(), h) + 2.0 * pad;
            for (i, line) in lines.iter().enumerate() {
                let base = field_top - pad - lines_height(i + 1, h);
                self.text(V2::new(text_x, base), line, h, TextAnchor::Start, 0.0);
            }
            y = field_top;
            self.line(V2::new(left, y), V2::new(right, y), Pen::Fine);
        }
        if let Some(north) = title.north {
            let centre = V2::new((left + right) / 2.0, y + NORTH_MM / 2.0);
            self.whole(|w| w.north_arrow(centre, north));
            y += NORTH_MM;
            self.line(V2::new(left, y), V2::new(right, y), Pen::Fine);
        }

        let mut h = TEXT_MM;
        let (mut lines, mut height) = strip_lines(index, &title.notes, h);
        for smaller in [2.2, 1.8, 1.5, 1.2, 1.0, 0.7, 0.5] {
            if height <= top - y {
                break;
            }
            h = smaller;
            (lines, height) = strip_lines(index, &title.notes, h);
        }
        for line in &lines {
            let at = V2::new(text_x + line.x, top - line.base);
            self.text(at, &line.text, h, TextAnchor::Start, 0.0);
        }
        self.body.push_str("</g>\n");
    }

    /// True north, `north` counter-clockwise from the top of the sheet.
    fn north_arrow(&mut self, centre: V2, north: f64) {
        let radius = 6.0;
        let toward = V2::new(-libm::sin(north), libm::cos(north));
        let across = toward.perp();
        self.arc(centre, radius, 0.0, std::f64::consts::TAU, Pen::Fine);
        let tip = centre + toward * radius;
        let tail = centre - toward * radius;
        self.line(tail, tip, Pen::Fine);
        let head = [tip, centre + across * 2.0, centre - across * 2.0];
        let d = self.path_data(&head, true);
        let _ = writeln!(self.body, "<path d=\"{d}\" fill=\"#000\" stroke=\"none\"/>");
        let letter = centre + toward * (radius + 3.0) - V2::new(0.0, TEXT_MM / 2.0);
        self.text(letter, "N", TEXT_MM, TextAnchor::Middle, 0.0);
    }
}

/// Where a drawing stands on the paper.
struct Place {
    /// on paper, mm
    at: V2,
    /// the view point that stands there
    corner: V2,
    /// millimetres of paper to a metre of the view
    mm: f64,
}

impl Place {
    fn of(drawing: &Drawing, at: V2) -> Place {
        let bounds = Rect2::from_points(drawing.projection.extent.iter().copied());
        let corner = if bounds.is_empty() {
            V2::ZERO
        } else {
            bounds.min
        };
        // Without a scale nothing in the drawing has a place on paper.
        let mm = if drawing.scale > 0.0 {
            1000.0 * drawing.scale
        } else {
            f64::NAN
        };
        Place { at, corner, mm }
    }

    fn point(&self, p: V2) -> V2 {
        self.at + (p - self.corner) * self.mm
    }

    fn points(&self, pts: &[V2]) -> Vec<V2> {
        pts.iter().map(|p| self.point(*p)).collect()
    }
}

/// A dimension as it is drawn, in millimetres of paper, y up.
#[derive(Clone, Debug, PartialEq)]
pub struct DimOnPaper {
    /// the two witness lines and the dimension line, in the pen `Dim`
    pub lines: [[V2; 2]; 3],
    /// from the dimension line to a text that does not fit on it, in the pen `Dim`
    pub leader: Option<[V2; 3]>,
    /// in the pen `Medium`
    pub ticks: [[V2; 2]; 2],
    /// `TEXT_MM` high
    pub text: String,
    /// the middle of the text's baseline
    pub at: V2,
    /// the unit vector the text reads along
    pub reading: V2,
}

/// What moving the text of a segment too short for it needs to know.
struct Short {
    middle: V2,
    /// from a to b
    along: V2,
    length: f64,
    /// away from the witness points
    out: V2,
    /// how far the witness points are on the other side
    room: f64,
    odd: bool,
}

/// The dimensions of a drawing placed at `at` on its sheet, in the order of its primitives, by the one convention of 13.8:
/// a witness line from each point, the dimension line, ticks, the text above the line.
///
/// The dimension line runs along the measured axis turned to point from `a` to `b`, at the signed distance `line` from `a`:
/// positive to the left of that direction. The text reads from the bottom of the sheet or from its right.
///
/// "A segment too short for its text has the text moved out on a leader, alternating sides" (13.7): past the first end of
/// the segment for the even members of a chain and past the second for the odd ones, beyond the dimension line as seen
/// from the points. Where a line or a text of another dimension is in the way it goes to the nearest place that is clear.
pub fn dims_on_paper(drawing: &Drawing, at: V2) -> Vec<DimOnPaper> {
    let place = Place::of(drawing, at);
    let laid = drawing.prims.iter().filter_map(|prim| match prim {
        Prim2::Dim {
            a,
            b,
            axis,
            line,
            values,
            chain,
            ..
        } => Some(dim_on_line(
            place.point(*a),
            place.point(*b),
            in_view(*axis, drawing),
            *line,
            dim_text(values),
            chain.is_some_and(|(_, position, _)| position % 2 == 1),
        )),
        _ => None,
    });
    move_short_texts(laid.collect())
}

/// One dimension with its text on the line, and what is needed to move the text if it is too long for that.
fn dim_on_line(
    a: V2,
    b: V2,
    along: V2,
    line: f64,
    text: String,
    odd: bool,
) -> (DimOnPaper, Option<Short>) {
    // Rounding noise must not choose the side of anything.
    let snapped = |v: f64| if v.abs() < RESOLUTION_MM { 0.0 } else { v };
    let span = b - a;
    let d = along
        .normalized()
        .or_else(|| span.normalized())
        .unwrap_or(V2::new(1.0, 0.0));
    let d = if d.dot(span) < 0.0 { d * -1.0 } else { d };
    let n = d.perp();
    let length = span.dot(d);
    let line = snapped(line);
    let out = if line < 0.0 { n * -1.0 } else { n };
    let (foot_a, foot_b) = (a + n * line, a + n * line + d * length);
    let witness = |p: V2, reach: f64| {
        let toward = match reach {
            r if r < 0.0 => n * -1.0,
            r if r > 0.0 => n,
            _ => out,
        };
        [
            p + toward * WITNESS_GAP_MM.min(reach.abs()),
            p + toward * (reach.abs() + WITNESS_PAST_MM),
        ]
    };

    let reading = if d.x < -UPRIGHT || (d.x <= UPRIGHT && d.y < 0.0) {
        d * -1.0
    } else {
        d
    };
    let up = reading.perp();
    let tick = (reading + up) * (TICK_MM / std::f64::consts::SQRT_2);
    let middle = (foot_a + foot_b) * 0.5;
    let fits = text.is_empty() || text_width_mm(&text, TEXT_MM) + TEXT_GAP_MM <= length;
    let short = Short {
        middle,
        along: d,
        length,
        out,
        room: line.abs(),
        odd,
    };
    let dim = DimOnPaper {
        lines: [
            witness(a, line),
            witness(b, snapped(line - span.dot(n))),
            [foot_a, foot_b],
        ],
        leader: None,
        ticks: [foot_a, foot_b].map(|foot| [foot - tick, foot + tick]),
        text,
        at: middle + up * TEXT_GAP_MM,
        reading,
    };
    (dim, (!fits).then_some(short))
}

/// Moves every text that is too long for its segment to the first of its places that is clear of the lines and texts of all
/// the dimensions, and to its first place when none is.
fn move_short_texts(laid: Vec<(DimOnPaper, Option<Short>)>) -> Vec<DimOnPaper> {
    let mut lines: Vec<[V2; 2]> = Vec::new();
    let mut texts: Vec<[V2; 4]> = Vec::new();
    for (dim, short) in &laid {
        lines.extend(dim.lines.iter().chain(&dim.ticks));
        match short {
            // Where its leader will most likely go: a neighbour that stood there would shut it in.
            Some(s) => lines.push([s.middle, s.middle + s.out * (MOVED_MM + TEXT_MM / 2.0)]),
            None => texts.push(dim.text_box()),
        }
    }
    let mut out = Vec::with_capacity(laid.len());
    for (dim, short) in laid {
        let Some(short) = short else {
            out.push(dim);
            continue;
        };
        let clear = |moved: &DimOnPaper| {
            let text = moved.text_box();
            lines.iter().all(|line| apart(line, &text))
                && texts.iter().all(|other| apart(other, &text))
                && moved
                    .leader_lines()
                    .all(|line| texts.iter().all(|other| apart(&line, other)))
        };
        let mut places = short.places(&dim).peekable();
        let first = places.peek().cloned();
        let found = places.find(clear).or(first);
        drop(places);
        let moved = found.unwrap_or(dim);
        texts.push(moved.text_box());
        lines.extend(moved.leader_lines());
        out.push(moved);
    }
    out
}

impl Short {
    /// The dimension with its text in each place it may be moved to, best first: near the line before far from it, beyond
    /// the line before back toward the points, close to the segment before along the line, at its own end before the other.
    fn places<'a>(&'a self, dim: &'a DimOnPaper) -> impl Iterator<Item = DimOnPaper> + 'a {
        let width = text_width_mm(&dim.text, TEXT_MM);
        let own = if self.odd { 1.0 } else { -1.0 };
        let rows = (0..4).flat_map(move |row| {
            let height = MOVED_MM + TEXT_MM / 2.0 + f64::from(row) * (TEXT_MM + TEXT_GAP_MM);
            let back = (height + TEXT_MM <= self.room).then_some(self.out * -height);
            std::iter::once(self.out * height).chain(back)
        });
        rows.flat_map(move |away| {
            (0..16).flat_map(move |step| {
                [own, -own].map(|end| {
                    let near = self.length / 2.0 + TEXT_GAP_MM + f64::from(step) * TEXT_MM;
                    let knee = self.middle + away;
                    let toward = self.along * end;
                    DimOnPaper {
                        leader: Some([self.middle, knee, knee + toward * (near - LEADER_GAP_MM)]),
                        at: knee + toward * (near + width / 2.0)
                            - dim.reading.perp() * (TEXT_MM / 2.0),
                        ..dim.clone()
                    }
                })
            })
        })
    }
}

impl DimOnPaper {
    /// What the text covers, with clear space round it.
    fn text_box(&self) -> [V2; 4] {
        let across = self.reading * (text_width_mm(&self.text, TEXT_MM) / 2.0 + CLEAR_MM);
        let up = self.reading.perp();
        let (low, high) = (self.at - up * CLEAR_MM, self.at + up * (TEXT_MM + CLEAR_MM));
        [low - across, low + across, high + across, high - across]
    }

    fn leader_lines(&self) -> impl Iterator<Item = [V2; 2]> {
        self.leader
            .into_iter()
            .flat_map(|[from, knee, to]| [[from, knee], [knee, to]])
    }
}

/// Whether two convex outlines (a segment is one of two points) have no point in common: one of their sides then separates
/// them.
fn apart(p: &[V2], q: &[V2]) -> bool {
    fn normals(s: &[V2]) -> impl Iterator<Item = V2> + '_ {
        s.iter()
            .zip(s.iter().cycle().skip(1))
            .map(|(a, b)| (*b - *a).perp())
    }
    let range = |s: &[V2], axis: V2| {
        s.iter()
            .map(|v| v.dot(axis))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
                (lo.min(t), hi.max(t))
            })
    };
    // The first two settle most pairs.
    let axes = [V2::new(1.0, 0.0), V2::new(0.0, 1.0)].into_iter();
    axes.chain(normals(p)).chain(normals(q)).any(|axis| {
        let ((p_lo, p_hi), (q_lo, q_hi)) = (range(p, axis), range(q, axis));
        p_hi < q_lo || q_hi < p_lo
    })
}

/// A model direction as the view shows it.
fn in_view(v: V3, drawing: &Drawing) -> V2 {
    let seen = V2::new(v.dot(drawing.projection.x), v.dot(drawing.projection.y));
    // A direction along the line of sight has no direction in the view, only rounding noise.
    if seen.length() > 1e-9 {
        seen
    } else {
        V2::ZERO
    }
}

fn corners(r: Rect2) -> [V2; 4] {
    [
        r.min,
        V2::new(r.max.x, r.min.y),
        r.max,
        V2::new(r.min.x, r.max.y),
    ]
}

fn stroke_attributes(pen: Pen) -> String {
    let (width, dashes) = pen_style(pen);
    let mut out = format!(" stroke-width=\"{}\"", num(width));
    if !dashes.is_empty() {
        let dashes: Vec<String> = dashes.iter().map(|d| num(*d)).collect();
        // Round ends would lengthen every dash.
        let _ = write!(
            out,
            " stroke-dasharray=\"{}\" stroke-linecap=\"butt\"",
            dashes.join(" ")
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_base::draw::Projection;
    use orbit_base::ids::InstId;
    use orbit_base::units::{LengthFormat, SlopeFormat, UnitPolicy, UnitSystem};
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    fn writer() -> Writer {
        Writer {
            body: String::new(),
            height: 100.0,
            hatches: Vec::new(),
            lost: false,
        }
    }

    fn written(draw: impl FnOnce(&mut Writer)) -> String {
        let mut w = writer();
        w.whole(draw);
        w.body
    }

    fn metric() -> UnitPolicy {
        UnitPolicy {
            primary: LengthFormat {
                system: UnitSystem::Metric,
                metric_m: false,
                round_mm: 1.0,
                inch_den: 16,
                feet_zero: true,
            },
            secondary: None,
            slope: SlopeFormat::Ratio12,
        }
    }

    fn value(text: &str) -> DimValue {
        DimValue {
            system: UnitSystem::Metric,
            quantum: 0.001,
            quanta: 0,
            text: text.to_owned(),
        }
    }

    fn table(columns: &[&str], rows: &[&[&str]]) -> Table {
        let cell = |c: &&str| vec![TextPart::Lit((*c).to_owned())];
        Table {
            schedule: InstId(0),
            name: "".into(),
            columns: columns.iter().map(|c| (*c).into()).collect(),
            rows: rows
                .iter()
                .map(|r| (Vec::new(), r.iter().map(cell).collect()))
                .collect(),
        }
    }

    #[test]
    fn numbers_have_one_spelling() {
        for (v, text) in [
            (0.0, "0"),
            (-0.0, "0"),
            (-0.0004, "0"),
            (0.0006, "0.001"),
            (12.0, "12"),
            (100.0, "100"),
            (-3.5, "-3.5"),
            (1.0 / 3.0, "0.333"),
            (0.1 + 0.2, "0.3"),
            (1234.5678, "1234.568"),
            (1.0e6, "1000000"),
        ] {
            assert_eq!(num(v), text, "{v:?}");
        }
    }

    #[test]
    fn markup_and_control_characters_are_escaped() {
        for (raw, xml) in [
            ("plain", "plain"),
            ("12'-6 1/2\"", "12'-6 1/2&quot;"),
            ("R & D <b>", "R &amp; D &lt;b&gt;"),
            ("a\tb\nc\rd", "a b c d"),
            ("a\u{0}b\u{1b}c", "a\u{fffd}b\u{fffd}c"),
            ("\u{fffe}\u{ffff}", "\u{fffd}\u{fffd}"),
            ("Küche ±0.000 m²", "Küche ±0.000 m²"),
        ] {
            assert_eq!(escape(raw), xml, "{raw:?}");
        }
    }

    /// Every row of the line weights of 13.5.
    #[test]
    fn pens_13_5_line_weights() {
        for (pen, width, dashes) in [
            (Pen::Cut, 0.50, &[][..]),
            (Pen::Outline, 0.35, &[]),
            (Pen::Medium, 0.25, &[]),
            (Pen::Fine, 0.18, &[]),
            (Pen::Dim, 0.18, &[]),
            (Pen::Center, 0.18, &[6.0, 1.0, 1.0, 1.0]),
            (Pen::Hidden, 0.18, &[2.0, 1.0]),
            (Pen::Above, 0.18, &[2.0, 1.0]),
            (Pen::Hatch, 0.13, &[]),
        ] {
            assert_eq!(pen_style(pen), (width, dashes), "{pen:?}");
        }
        assert_eq!(stroke_attributes(Pen::Cut), " stroke-width=\"0.5\"");
        assert_eq!(
            stroke_attributes(Pen::Center),
            " stroke-width=\"0.18\" stroke-dasharray=\"6 1 1 1\" stroke-linecap=\"butt\""
        );
    }

    #[test]
    fn text_width_follows_helvetica() {
        // "H" is 722 and "i" 222 thousandths of a font size of 0.718 / 0.718 = 1 mm.
        assert!((text_width_mm("Hi", CAP_HEIGHT) - 0.944).abs() < 1e-12);
        assert_eq!(text_width_mm("", 2.5), 0.0);
        assert_eq!(char_width(' '), 278);
        assert_eq!(char_width('~'), 584);
        assert_eq!(char_width('0'), 556);
        assert_eq!(char_width('é'), 611);
        assert_eq!(char_width('æ'), 889);
        assert_eq!(char_width('図'), 1000);
        assert_eq!(char_width('\u{7f}'), 1000);
        // More than 2^32 thousandths.
        let ems = 4_300_000;
        let width = text_width_mm(&"図".repeat(ems), CAP_HEIGHT);
        assert!((width - ems as f64).abs() < 1e-3, "{width}");
    }

    #[test]
    fn wrapped_lines_fit_and_lose_nothing() {
        let text = "Support is checked for connectivity only, not for strength or deflection";
        for width in [8.0, 20.0, 56.0] {
            let lines = wrap(text, 2.5, width);
            assert!(lines.iter().all(|l| text_width_mm(l, 2.5) <= width));
            let squeeze = |s: &str| s.replace(' ', "");
            assert_eq!(squeeze(&lines.concat()), squeeze(text));
        }
        assert_eq!(wrap(text, 2.5, 500.0), [text]);
        assert_eq!(wrap("  ", 2.5, 50.0), Vec::<String>::new());
        // A character wider than the column still has a line of its own.
        assert_eq!(wrap("WW", 2.5, 0.1), ["W", "W"]);
    }

    #[test]
    fn drawing_area_is_inside_border_and_strip() {
        let area = drawing_area(V2::new(420.0, 297.0));
        assert_eq!(area.min, V2::new(10.0, 10.0));
        assert_eq!(area.max, V2::new(350.0, 287.0));
        for size in [
            V2::new(30.0, 15.0),
            V2::ZERO,
            V2::new(f64::NAN, f64::INFINITY),
        ] {
            let area = drawing_area(size);
            assert!(area.size().x >= 0.0 && area.size().y >= 0.0, "{size:?}");
        }
    }

    #[test]
    fn y_is_up_in_the_ir_and_down_in_the_file() {
        let out = written(|w| w.line(V2::new(10.0, 10.0), V2::new(30.0, 40.0), Pen::Cut));
        assert_eq!(out, "<path d=\"M10 90L30 60\" stroke-width=\"0.5\"/>\n");
    }

    #[test]
    fn arcs_turn_the_right_way_in_quarter_pieces() {
        let c = V2::new(50.0, 50.0);
        let data = |from: f64, to: f64| {
            let out = written(|w| w.arc(c, 10.0, from, to, Pen::Fine));
            out.split('"').nth(1).unwrap_or_default().to_owned()
        };
        assert_eq!(data(0.0, FRAC_PI_2), "M60 50A10 10 0 0 0 50 40");
        assert_eq!(data(FRAC_PI_2, 0.0), "M50 40A10 10 0 0 1 60 50");
        assert_eq!(data(0.0, PI), "M60 50A10 10 0 0 0 50 40A10 10 0 0 0 40 50");
        assert_eq!(data(0.0, 1.5 * PI).matches('A').count(), 3);
        // Nearly a full turn: the ends coincide in the file, and the arc must not vanish.
        assert_eq!(data(0.0, TAU - 1e-6).matches('A').count(), 4);
        for turn in [TAU, -TAU, 7.0] {
            let out = written(|w| w.arc(c, 10.0, 1.0, 1.0 + turn, Pen::Fine));
            assert!(
                out.starts_with("<circle cx=\"50\" cy=\"50\" r=\"10\""),
                "{out}"
            );
        }
    }

    /// Every row of `Hatch` (11.1).
    #[test]
    fn hatches_11_1_every_kind() {
        let mut w = writer();
        let lines = Hatch::Lines {
            angle: PI / 4.0,
            gap_mm: 1.5,
        };
        assert_eq!(w.fill(Hatch::None), "none");
        assert_eq!(w.fill(Hatch::Solid), "#000");
        assert!(w.hatches.is_empty());
        assert_eq!(w.fill(lines), "url(#h1)");
        assert_eq!(w.fill(Hatch::Cross { gap_mm: 2.0 }), "url(#h2)");
        assert_eq!(w.fill(Hatch::Dots), "url(#h3)");
        assert_eq!(w.fill(Hatch::Dashes { gap_mm: 2.0 }), "url(#h4)");
        assert_eq!(w.fill(lines), "url(#h1)", "one pattern per distinct hatch");
        assert_eq!(w.hatches.len(), 4);
        assert_eq!(
            w.hatches[0],
            "width=\"1.5\" height=\"1.5\" patternUnits=\"userSpaceOnUse\" patternTransform=\"rotate(-45)\">\
             <path d=\"M0 0.75H1.5\" stroke-width=\"0.13\"/>"
        );
        assert!(w.hatches[3].contains("M1 1H5M0 3H2M4 3H6"));
        assert!(!w.lost);
        for gap_mm in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            w.lost = false;
            w.fill(Hatch::Cross { gap_mm });
            assert!(w.lost, "{gap_mm}");
        }
        assert_eq!(w.hatches.len(), 4);
    }

    #[test]
    fn dimension_text_is_the_ir_s_own() {
        assert_eq!(dim_text(&[]), "");
        assert_eq!(dim_text(&[value("3810")]), "3810");
        assert_eq!(
            dim_text(&[value("12'-6\""), value("3810")]),
            "12'-6\" [3810]"
        );
    }

    fn dim_of(a: V2, b: V2, along: V2, line: f64, text: &str, odd: bool) -> String {
        dims_of(vec![dim_on_line(a, b, along, line, text.to_owned(), odd)])
    }

    fn dims_of(laid: Vec<(DimOnPaper, Option<Short>)>) -> String {
        written(|w| move_short_texts(laid).iter().for_each(|d| w.dim(d)))
    }

    #[test]
    fn dimension_convention_witness_lines_line_ticks_and_text() {
        let (a, b) = (V2::new(10.0, 50.0), V2::new(50.0, 50.0));
        assert_eq!(
            dim_of(a, b, V2::new(1.0, 0.0), 12.0, "2000", false),
            "<path d=\"M10 49L10 36.5M50 49L50 36.5M10 38L50 38\" stroke-width=\"0.18\"/>\n\
             <path d=\"M8.939 39.061L11.061 36.939M48.939 39.061L51.061 36.939\" stroke-width=\"0.25\"/>\n\
             <text x=\"30\" y=\"37\" font-size=\"3.482\" text-anchor=\"middle\" fill=\"#000\" \
             stroke=\"none\">2000</text>\n"
        );
    }

    #[test]
    fn dimension_line_is_signed_from_the_direction_measured() {
        let (a, b) = (V2::new(10.0, 50.0), V2::new(50.0, 50.0));
        let x = V2::new(1.0, 0.0);
        // Left of a to b is above; from b to a it is below, whichever way the axis points.
        for (from, to, axis, y) in [
            (a, b, x, 38),
            (a, b, x * -1.0, 38),
            (b, a, x, 62),
            (b, a, x * -1.0, 62),
        ] {
            let out = dim_of(from, to, axis, 12.0, "", false);
            assert!(out.contains(&format!("M{} {y}L", from.x)), "{out}");
        }
        assert!(dim_of(a, b, x, -12.0, "", false).contains("M10 62L50 62"));
    }

    #[test]
    fn dimension_between_offset_points_keeps_its_line_along_the_axis() {
        // b stands 5 mm above a: the line is level, 12 mm above a and so 7 above b.
        let out = dim_of(
            V2::new(10.0, 50.0),
            V2::new(50.0, 55.0),
            V2::new(1.0, 0.0),
            12.0,
            "",
            false,
        );
        assert!(
            out.contains("M10 49L10 36.5M50 44L50 36.5M10 38L50 38"),
            "{out}"
        );
        // A line between the two points: the witness line of the far one comes back to it.
        let out = dim_of(
            V2::new(10.0, 50.0),
            V2::new(50.0, 70.0),
            V2::new(1.0, 0.0),
            10.0,
            "",
            false,
        );
        assert!(out.contains("M50 31L50 41.5"), "{out}");
    }

    #[test]
    fn dimension_text_reads_from_the_bottom_or_the_right() {
        let c = V2::new(50.0, 50.0);
        for (degrees, turn) in [
            (0.0, None),
            (180.0, None),
            (90.0, Some("rotate(-90 ")),
            (270.0, Some("rotate(-90 ")),
            (30.0, Some("rotate(-30 ")),
            (210.0, Some("rotate(-30 ")),
            (150.0, Some("rotate(30 ")),
        ] {
            let t = f64::to_radians(degrees);
            let d = V2::new(libm::cos(t), libm::sin(t));
            let out = dim_of(c, c + d * 30.0, d, 5.0, "1500", false);
            match turn {
                None => assert!(!out.contains("rotate"), "{degrees}: {out}"),
                Some(turn) => assert!(out.contains(turn), "{degrees}: {out}"),
            }
        }
    }

    /// By hand for a 2 mm segment from x = 10 to 12 with its line at y = 60: "100" is 3 · 556 / 718 · 2.5 = 5.808 mm wide.
    /// Its near side is 1 mm past the segment, so its middle is at 10 - 1 - 2.904 = 6.096 or 12 + 1 + 2.904 = 15.904. It
    /// covers 4.1 to 6.6 mm beyond the line, and the leader meets it at half its height, 5.35 mm out and 0.5 mm short.
    #[test]
    fn dimension_13_7_too_short_for_its_text_moves_it_past_alternate_ends() {
        let (a, b) = (V2::new(10.0, 50.0), V2::new(12.0, 50.0));
        let x = V2::new(1.0, 0.0);
        for (line, odd, leader, text) in [
            (
                10.0,
                false,
                "M11 40L11 34.65L9.5 34.65",
                "x=\"6.096\" y=\"35.9\"",
            ),
            (
                10.0,
                true,
                "M11 40L11 34.65L12.5 34.65",
                "x=\"15.904\" y=\"35.9\"",
            ),
            (
                -10.0,
                false,
                "M11 60L11 65.35L9.5 65.35",
                "x=\"6.096\" y=\"66.6\"",
            ),
            (
                -10.0,
                true,
                "M11 60L11 65.35L12.5 65.35",
                "x=\"15.904\" y=\"66.6\"",
            ),
        ] {
            let out = dim_of(a, b, x, line, "100", odd);
            assert!(out.contains(leader), "{line} {odd}: {out}");
            assert!(out.contains(text), "{line} {odd}: {out}");
        }
        assert!(!dim_of(a, b, x, 10.0, "", false).contains("L11 "));
    }

    /// Every text of `laid` is clear of every line and every other text, and every leader of the texts it does not lead to.
    fn assert_legible(laid: Vec<(DimOnPaper, Option<Short>)>, case: &str) {
        let dims = move_short_texts(laid);
        for (i, dim) in dims.iter().enumerate() {
            let text = dim.text_box();
            for (j, other) in dims.iter().enumerate() {
                let strokes = other.lines.iter().chain(&other.ticks).copied();
                for line in strokes.chain(other.leader_lines().filter(|_| i != j)) {
                    assert!(apart(&line, &text), "{case}: {line:?} through {dim:?}");
                }
                assert!(
                    i == j || apart(&other.text_box(), &text),
                    "{case}: {dim:?} on {other:?}"
                );
            }
        }
    }

    /// Runs of short segments and the tiers outside them (8 mm apart, 13.7), on all four sides of a plan.
    #[test]
    fn dimension_13_7_moved_texts_are_clear_of_every_other_dimension() {
        let dir = |degrees: f64| {
            let t = f64::to_radians(degrees);
            V2::new(libm::cos(t), libm::sin(t))
        };
        for degrees in [0.0, 90.0, 180.0, 270.0, 30.0] {
            for side in [1.0, -1.0] {
                let d = dir(degrees);
                let origin = V2::new(200.0, 200.0);
                let dim = |from: f64, to: f64, line: f64, text: &str, i: usize| {
                    let (a, b) = (origin + d * from, origin + d * to);
                    dim_on_line(a, b, d, side * line, text.to_owned(), i % 2 == 1)
                };
                // The first tier's cuts, in mm of paper from the corner.
                for cuts in [
                    &[0.0, 2.0, 60.0][..],
                    &[0.0, 58.0, 60.0],
                    &[0.0, 2.0, 4.0, 60.0],
                    &[0.0, 2.0, 4.0, 6.0, 60.0],
                    &[0.0, 28.0, 30.0, 32.0, 60.0],
                    &[0.0, 27.0, 33.0, 60.0],
                    &[0.0, 26.0, 28.0, 30.0, 32.0, 34.0, 60.0],
                ] {
                    for tiers in 1..=3 {
                        let mut laid = Vec::new();
                        for (i, ends) in cuts.windows(2).enumerate() {
                            laid.push(dim(ends[0], ends[1], 12.0, "0'-3 1/2\"", i));
                        }
                        for tier in 1..tiers {
                            laid.push(dim(0.0, 60.0, 12.0 + 8.0 * f64::from(tier), "9'-10\"", 0));
                        }
                        let case =
                            format!("{degrees} degrees, side {side}, {tiers} tiers, {cuts:?}");
                        assert_legible(laid, &case);
                    }
                }
            }
        }
    }

    #[test]
    fn dimension_with_no_clear_place_still_has_its_text() {
        let (a, b) = (V2::new(50.0, 50.0), V2::new(51.0, 50.0));
        let same = || dim_on_line(a, b, V2::new(1.0, 0.0), 12.0, "1000".to_owned(), false);
        let out = dims_of((0..40).map(|_| same()).collect());
        assert_eq!(out.matches(">1000</text>").count(), 40);
    }

    #[test]
    fn convex_outlines_apart_or_not() {
        let p = V2::new;
        let square = [p(0.0, 0.0), p(2.0, 0.0), p(2.0, 2.0), p(0.0, 2.0)];
        for (other, expected) in [
            (vec![p(-1.0, 1.0), p(3.0, 1.0)], false),
            (vec![p(0.5, 0.5), p(1.0, 1.0)], false),
            (vec![p(3.0, 0.0), p(3.0, 2.0)], true),
            // past the corner, though the boxes round them overlap
            (vec![p(1.5, 3.0), p(3.0, 1.5)], true),
            (vec![p(1.0, 2.9), p(2.9, 1.0)], false),
            (vec![p(1.0, 1.0), p(1.0, 1.0)], false),
            (vec![p(5.0, 5.0), p(5.0, 5.0)], true),
            (square.map(|v| v + p(1.0, 1.0)).to_vec(), false),
            (square.map(|v| v + p(2.5, 0.0)).to_vec(), true),
            (vec![p(f64::NAN, f64::NAN); 2], true),
        ] {
            assert_eq!(apart(&square, &other), expected, "{other:?}");
            assert_eq!(apart(&other, &square), expected, "{other:?}");
        }
    }

    /// 13.7: anchors that nominally share a coordinate stand a lattice step (2^-20 m) apart.
    #[test]
    fn dimension_noise_does_not_turn_the_text_or_a_witness_line() {
        let a = V2::new(50.0, 20.0);
        // One step at 1:50 in millimetres, over 0.2 m and over 3 m.
        let step = orbit_base::num::RES * 20.0;
        for length in [4.0, 60.0] {
            for lean in [step, 0.0, -step] {
                for (from, to) in [
                    (a, a + V2::new(lean, length)),
                    (a + V2::new(lean, length), a),
                ] {
                    let out = dim_of(from, to, to - from, 5.0, "3", false);
                    assert!(out.contains("rotate(-90"), "{length} {lean}: {out}");
                }
            }
        }
        // Two degrees over is a lean, and reads from the bottom.
        let over = a + V2::new(-2.0, 60.0);
        assert!(dim_of(a, over, over - a, 5.0, "3", false).contains("rotate(88"));
        // The line runs through both points, to rounding.
        let level = |line: f64, dy: f64| {
            let b = V2::new(90.0, 20.0 + dy);
            dim_of(a, b, V2::new(1.0, 0.0), line, "2000", false)
        };
        for noise in [1e-12, -1e-12, 1e-5, -1e-5] {
            assert_eq!(level(0.0, noise), level(0.0, 0.0), "{noise}");
            assert_eq!(level(noise, 0.0), level(0.0, 0.0), "{noise}");
        }
    }

    #[test]
    fn dimension_without_a_direction_is_still_drawn() {
        let p = V2::new(10.0, 50.0);
        let out = dim_of(p, p, V2::ZERO, 10.0, "0", false);
        assert!(out.contains("M10 40L10 40"), "{out}");
    }

    #[test]
    fn mark_stands_on_its_height() {
        let out = written(|w| w.mark(V2::new(20.0, 60.0), "first", "+2.700"));
        assert!(out.contains("M20 40L21.5 38L18.5 38Z"), "{out}");
        assert!(out.contains("M17 40L"), "{out}");
        assert!(out.contains(">first +2.700</text>"), "{out}");
        let bare = written(|w| w.mark(V2::new(20.0, 60.0), "", "+2.700"));
        assert!(bare.contains(">+2.700</text>"), "{bare}");
    }

    #[test]
    fn what_has_no_place_on_paper_leaves_a_comment_and_nothing_else() {
        let good = V2::new(1.0, 1.0);
        for bad in [f64::NAN, f64::INFINITY, 1.0e300] {
            let out = written(|w| w.line(good, V2::new(bad, 0.0), Pen::Cut));
            assert!(out.starts_with("<!--") && !out.contains("path"), "{out}");
            let out = written(|w| w.arc(good, bad, 0.0, 1.0, Pen::Cut));
            assert!(out.starts_with("<!--"), "{out}");
            let out = dim_of(good, good, good, bad, "1", false);
            assert!(out.starts_with("<!--"), "{out}");
        }
        for height in [0.0, -1.0, f64::NAN] {
            let out = written(|w| w.text(good, "x", height, TextAnchor::Start, 0.0));
            assert!(out.starts_with("<!--"), "{out}");
        }
        let mut w = writer();
        w.whole(|w| w.line(V2::new(f64::NAN, 0.0), good, Pen::Cut));
        w.whole(|w| w.line(good, good, Pen::Cut));
        assert!(w.body.contains("<path"), "the next primitive is drawn");
    }

    #[test]
    fn a_table_measures_what_it_draws() {
        let t = table(
            &["mark", "rough_width"],
            &[&["D1", "960"], &["D2", "a much longer cell"], &["D3"]],
        );
        let size = table_size_mm(&t).unwrap();
        let widest = text_width_mm("a much longer cell", TEXT_MM);
        let first = text_width_mm("mark", TEXT_MM);
        assert!((size.x - (widest + first + 4.0 * CELL_PAD_MM)).abs() < 1e-9);
        assert_eq!(size.y, 4.0 * ROW_MM);
        let mut w = writer();
        w.table(&t, V2::new(10.0, 20.0));
        assert!(w.body.contains(">rough width</text>"));
        // the outline: from the lower left corner given, up and to the right
        let (x, y) = (num(10.0 + size.x), num(100.0 - 20.0 - size.y));
        assert!(
            w.body.contains(&format!("M10 80L{x} 80L{x} {y}L10 {y}Z")),
            "{}",
            w.body
        );
        assert_eq!(table_size_mm(&table(&[], &[])).unwrap().x, 0.0);
    }

    #[test]
    fn index_and_notes_shrink_rather_than_overflow() {
        let notes: Vec<String> = (0..60)
            .map(|i| format!("Note number {i} says something"))
            .collect();
        let (_, full) = strip_lines(&[], &notes, TEXT_MM);
        let (_, small) = strip_lines(&[], &notes, 1.0);
        assert!(small < full);
        let title = TitleBlock {
            notes,
            ..TitleBlock::default()
        };
        let mut w = writer();
        w.height = 210.0;
        w.title_strip(&title, &[], V2::new(297.0, 210.0));
        let lowest = w
            .body
            .lines()
            .filter_map(|l| l.strip_prefix("<text "))
            .filter_map(|l| l.split('"').nth(3)?.parse::<f64>().ok())
            .fold(0.0, f64::max);
        assert!(lowest <= 200.0, "{lowest}");
        assert!(w.body.contains(">60.</text>"));
    }

    #[test]
    fn placement_uses_the_corner_of_the_extent_and_the_scale() {
        let drawing = Drawing {
            view: InstId(0),
            name: "p1".into(),
            kind: "plan".into(),
            scale: 0.02,
            units: metric(),
            projection: Projection {
                origin: V3::ZERO,
                x: V3::X,
                y: V3::Y,
                cut: None,
                extent: vec![V2::new(-1.0, -2.0), V2::new(4.0, -2.0), V2::new(4.0, 3.0)],
            },
            prims: vec![Prim2::Line {
                a: V2::new(-1.0, -2.0),
                b: V2::new(0.0, -2.0),
                pen: Pen::Cut,
                src: InstId(0),
            }],
            symbols: Vec::new(),
            omitted: Vec::new(),
        };
        let mut w = writer();
        w.drawing(&drawing, V2::new(30.0, 40.0));
        // One metre at 1:50 is 20 mm.
        assert!(w.body.contains("M30 60L50 60"), "{}", w.body);
        for scale in [0.0, -1.0, f64::NAN] {
            let mut w = writer();
            let unscaled = Drawing {
                scale,
                ..drawing.clone()
            };
            w.drawing(&unscaled, V2::new(30.0, 40.0));
            assert!(!w.body.contains("<path") && w.body.contains("<!--"));
        }
    }

    /// 13.1: quantities are printed in one place, before the writer. One that arrives here is left out, and said to be.
    #[test]
    fn a_quantity_that_was_not_formatted_is_left_out_13_1() {
        let lit = |s: &str| TextPart::Lit(s.to_owned());
        assert_eq!(text_of(&[]).as_deref(), Some(""));
        assert_eq!(
            text_of(&[lit("R.O. "), lit("3810")]).as_deref(),
            Some("R.O. 3810")
        );
        let place = Place {
            at: V2::ZERO,
            corner: V2::ZERO,
            mm: 1.0,
        };
        for typed in [
            TextPart::Length(3.81),
            TextPart::Area(12.0),
            TextPart::Elev(2.7),
            TextPart::Slope(0.75),
        ] {
            let parts = vec![lit("R.O. "), typed];
            assert_eq!(text_of(&parts), None);
            let mut t = table(&["mark"], &[&["D1"]]);
            t.rows.push((Vec::new(), vec![parts.clone()]));
            assert_eq!(table_size_mm(&t), None);
            let prim = Prim2::Text {
                at: V2::ZERO,
                parts,
                height_mm: 2.5,
                anchor: TextAnchor::Start,
                angle: 0.0,
                src: InstId(0),
            };
            for out in [
                written(|w| w.prim(&prim, &place, &mut std::iter::empty())),
                written(|w| w.table(&t, V2::ZERO)),
            ] {
                assert!(out.starts_with("<!--") && out.lines().count() == 1, "{out}");
            }
        }
    }

    /// Names far longer than a small sheet is high: the fields shrink and stay inside the border.
    #[test]
    fn title_fields_shrink_rather_than_overflow() {
        let long = "a very long name that goes on and on ".repeat(8);
        let title = TitleBlock {
            project: long.clone(),
            address: long.clone(),
            designer: long.clone(),
            title: long,
            number: "A101".to_owned(),
            north: Some(0.0),
            ..TitleBlock::default()
        };
        let mut w = writer();
        w.height = 210.0;
        w.title_strip(&title, &[], V2::new(297.0, 210.0));
        assert!(!w.body.contains("<!--"));
        let highest = w
            .body
            .lines()
            .filter_map(|l| l.strip_prefix("<text "))
            .filter_map(|l| l.split('"').nth(3)?.parse::<f64>().ok())
            .fold(f64::INFINITY, f64::min);
        assert!(highest >= 12.5, "{highest}");
    }
}
