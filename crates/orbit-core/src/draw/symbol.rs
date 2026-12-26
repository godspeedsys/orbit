//! Work package: Drawings. The plan symbols of the built-in kinds (13.5): door, window, glazing, stair, skylight, railing.
//! Each is a pure function of a few dimensions and the view, for the kind's `symbol` method to return.
//!
//! A symbol is in the plan frame of its block: for what is hosted in a wall, x along the face from the lower left corner of
//! the void seen from the face, and y into the wall; for a stair, its own frame; for a skylight, x along the eave and y up
//! the slope. Pens follow the prelude's casement (9.4): what is cut is drawn `Cut`, glass and swings `Fine`. What leaves the
//! bounds of the solid, as an open leaf does, has neither the `Cut` nor the `Outline` pen, which may not (9.4).

use orbit_base::draw::{Pen, Prim2, Symbol2, TextAnchor, TextPart};

use crate::ids::InstId;
use crate::kernel::poly::pairs;
use crate::kinds::stair::flight::{FlightLayout, StairLayout};
use crate::kinds::ViewCx;
use crate::num::{T_ON, T_SEP, T_SNAP, V2};

/// The height of a symbol's text (13.5).
pub const TEXT_MM: f64 = 2.5;

/// The strokes of an arrow head, on paper.
const HEAD_MM: f64 = 2.5;
/// From the tail of a stair's arrow to its text, on paper.
const TEXT_AWAY_MM: f64 = 3.5;
/// How far a break line leans, along the flight over the width of it.
const BREAK_LEAN: f64 = 0.5;

/// The model length of a length on paper.
pub(crate) fn paper(mm: f64, scale: f64) -> f64 {
    mm / 1000.0 / scale
}

/// The side something is on, seen from the face it is placed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swing {
    /// away from who looks at the face
    In,
    Out,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoorStyle {
    Single,
    Overhead,
    Cased,
}

/// A built-in door (8.2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Door {
    pub style: DoorStyle,
    /// of the leaf
    pub width: f64,
    pub height: f64,
    /// of a jamb, across the opening
    pub frame_width: f64,
    pub leaf_thickness: f64,
    /// The thickness of the host.
    pub depth: f64,
    pub hinge: Side,
    pub swing: Swing,
}

/// The pen of a stroke in a symbol that is over the cut, or under it: "in state `above` the same, dashed; `below`, the same
/// in the `Medium` pen".
fn at_state(pen: Pen, view: &ViewCx) -> Pen {
    match &*view.state {
        "above" => Pen::Above,
        "below" if matches!(pen, Pen::Cut | Pen::Outline) => Pen::Medium,
        _ => pen,
    }
}

fn line(a: V2, b: V2, pen: Pen) -> Prim2 {
    let src = InstId::default();
    Prim2::Line { a, b, pen, src }
}

fn polyline(pts: Vec<V2>, closed: bool, pen: Pen) -> Prim2 {
    let src = InstId::default();
    Prim2::Polyline {
        pts,
        closed,
        pen,
        src,
    }
}

fn rect(x: (f64, f64), y: (f64, f64), pen: Pen) -> Prim2 {
    let pts = vec![
        V2::new(x.0, y.0),
        V2::new(x.1, y.0),
        V2::new(x.1, y.1),
        V2::new(x.0, y.1),
    ];
    polyline(pts, true, pen)
}

/// A line with a head at its last point.
pub(crate) fn arrow(pts: &[V2], scale: f64, pen: Pen, src: InstId) -> Vec<Prim2> {
    let [.., from, tip] = pts else {
        return Vec::new();
    };
    let Some(u) = (*tip - *from).normalized() else {
        return Vec::new();
    };
    let back = paper(HEAD_MM, scale).min((*tip - *from).length() / 2.0);
    let wing = |side: f64| *tip - u * back + u.perp() * (side * back / 3.0);
    let make = |pts| Prim2::Polyline {
        pts,
        closed: false,
        pen,
        src,
    };
    vec![make(pts.to_vec()), make(vec![wing(1.0), *tip, wing(-1.0)])]
}

/// "`single` is the leaf at 90 degrees and a quarter arc of the leaf's width; `overhead` is the closed leaf and a dashed
/// rectangle `height` deep inside the room, where the door travels; `cased` is the two jambs."
///
/// `coarse` draws the open leaf as one line, and `fine` adds the jambs to every style.
pub fn door(d: &Door, view: &ViewCx) -> Symbol2 {
    let pen = |p: Pen| at_state(p, view);
    let (x0, x1) = (d.frame_width, d.frame_width + d.width);
    let mut prims = Vec::new();
    if d.style == DoorStyle::Cased || &*view.detail == "fine" {
        prims.push(rect((0.0, x0), (0.0, d.depth), pen(Pen::Cut)));
        prims.push(rect(
            (x1, x1 + d.frame_width),
            (0.0, d.depth),
            pen(Pen::Cut),
        ));
    }
    match d.style {
        DoorStyle::Cased => {}
        DoorStyle::Single => {
            use std::f64::consts::{FRAC_PI_2, PI, TAU};
            // The leaf is flush with the face it opens from, or it could not open a right angle.
            let (y, out) = match d.swing {
                Swing::In => (d.depth, 1.0),
                Swing::Out => (0.0, -1.0),
            };
            let (x, across) = match d.hinge {
                Side::Left => (x0, 1.0),
                Side::Right => (x1, -1.0),
            };
            let hinge = V2::new(x, y);
            let end = y + out * d.width;
            if &*view.detail == "coarse" {
                prims.push(line(hinge, V2::new(x, end), pen(Pen::Medium)));
            } else {
                let other = x + across * d.leaf_thickness;
                let leaf = ((x.min(other), x.max(other)), (y.min(end), y.max(end)));
                prims.push(rect(leaf.0, leaf.1, pen(Pen::Medium)));
            }
            let from = match (d.hinge, d.swing) {
                (Side::Left, Swing::In) => 0.0,
                (Side::Right, Swing::In) => FRAC_PI_2,
                (Side::Right, Swing::Out) => PI,
                (Side::Left, Swing::Out) => TAU - FRAC_PI_2,
            };
            prims.push(Prim2::Arc {
                c: hinge,
                r: d.width,
                from,
                to: from + FRAC_PI_2,
                pen: pen(Pen::Fine),
                src: InstId::default(),
            });
        }
        DoorStyle::Overhead => {
            // Closed, it stands at the inside of the wall, behind the jambs of its frame.
            let leaf = (d.depth - d.leaf_thickness, d.depth);
            prims.push(rect((x0, x1), leaf, pen(Pen::Cut)));
            prims.push(rect((x0, x1), (d.depth, d.depth + d.height), Pen::Above));
        }
    }
    Symbol2 { prims }
}

/// A built-in window (8.2), as wide as its void.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub width: f64,
    pub frame_width: f64,
    /// The thickness of the host.
    pub depth: f64,
    /// The middle of the glass, from the face.
    pub glass: f64,
}

/// "A window in state `cut` is two sill lines and a glass line in the wall gap." `fine` draws the frame at each end as it is
/// cut, with the glass between.
pub fn window(w: &Window, view: &ViewCx) -> Symbol2 {
    let glass = match &*view.state {
        "below" => Pen::Medium,
        _ => at_state(Pen::Fine, view),
    };
    let cut = at_state(Pen::Cut, view);
    let across = |from: f64, to: f64, y: f64, pen| line(V2::new(from, y), V2::new(to, y), pen);
    let mut prims = vec![
        across(0.0, w.width, 0.0, cut),
        across(0.0, w.width, w.depth, cut),
    ];
    if &*view.detail == "fine" {
        let f = w.frame_width;
        prims.push(rect((0.0, f), (0.0, w.depth), cut));
        prims.push(rect((w.width - f, w.width), (0.0, w.depth), cut));
        prims.push(across(f, w.width - f, w.glass, glass));
    } else {
        prims.push(across(0.0, w.width, w.glass, glass));
    }
    Symbol2 { prims }
}

/// "A `glazing` run is its cut mullions and one glass line." The mullions as their plan outlines, the glass as the lines of
/// the panes between them.
pub fn glazing(mullions: &[Vec<V2>], glass: &[(V2, V2)], view: &ViewCx) -> Symbol2 {
    let posts = mullions.iter().filter(|_| &*view.detail != "coarse");
    let mut prims: Vec<Prim2> = posts
        .map(|m| polyline(m.clone(), true, at_state(Pen::Cut, view)))
        .collect();
    let panes = glass.iter();
    prims.extend(panes.map(|(a, b)| line(*a, *b, at_state(Pen::Fine, view))));
    Symbol2 { prims }
}

/// "A skylight is its outline, dashed on the plan below it": `width` along the eave and `height` up the slope.
pub fn skylight(width: f64, height: f64, view: &ViewCx) -> Symbol2 {
    let pen = match &*view.state {
        "above" => Pen::Above,
        _ => Pen::Outline,
    };
    Symbol2 {
        prims: vec![rect((0.0, width), (0.0, height), pen)],
    }
}

/// "A railing is one line along its centre with its posts as squares; balusters and rods are not drawn in plan." A post is
/// given by its centre and stands square to the run it is on.
pub fn railing(path: &[V2], posts: &[V2], post: f64, view: &ViewCx) -> Symbol2 {
    let pen = at_state(Pen::Medium, view);
    let mut prims = vec![polyline(path.to_vec(), false, pen)];
    if &*view.detail == "coarse" {
        return Symbol2 { prims };
    }
    let runs = || pairs(path).take(path.len().saturating_sub(1));
    for c in posts {
        let away = |(a, b): &(V2, V2)| {
            let l = (*b - *a).dot(*b - *a);
            let t = ((*c - *a).dot(*b - *a) / l.max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
            (*c - *a - (*b - *a) * t).length()
        };
        let run = runs().min_by(|p, q| away(p).total_cmp(&away(q)));
        let along = run.and_then(|(a, b)| (b - a).normalized());
        let u = along.unwrap_or(V2::new(1.0, 0.0)) * (post / 2.0);
        let v = u.perp();
        let corners = vec![*c - u - v, *c + u - v, *c + u + v, *c - u + v];
        prims.push(polyline(corners, true, pen));
    }
    Symbol2 { prims }
}

/// How a flight stands to the cut.
#[derive(Clone, Copy, PartialEq)]
enum Broken {
    Below,
    /// where the pitch line passes the cut, along the flight
    At(f64),
    Above,
}

fn broken(f: &FlightLayout, cut: Option<f64>) -> Broken {
    let Some(z) = cut else { return Broken::Below };
    let foot = f.treads.first().map_or(0.0, |t| t.s.0);
    if f.pitch.at(f.flight.run) <= z + T_ON {
        Broken::Below
    } else if f.pitch.at(foot) >= z - T_ON {
        Broken::Above
    } else {
        Broken::At(f.pitch.reaches(z))
    }
}

/// "A stair is its tread lines, a break line where the flight passes the cut, an arrow with direction and riser count
/// (`UP 15R`), and the part above the break dashed; on the plan of the storey it arrives at, the whole flight with `DN`."
///
/// `floor` is the elevation of the plan's own level, None in a plan of no level. A stair arrives on a level that is no lower
/// than its top, and on that plan all of it is drawn whole. Each flight that passes the cut is broken where its pitch line
/// does; the break line leans, and `coarse` draws it without its zigzag.
pub fn stair(layout: &StairLayout, floor: Option<f64>, view: &ViewCx) -> Symbol2 {
    let arrives = floor.is_some_and(|z| z >= layout.arrival_level() - T_SNAP);
    let cut = view.cut.filter(|_| !arrives);
    let half = layout.solution.width / 2.0;
    let pen = Pen::Medium;
    let mut prims = Vec::new();

    let last = layout.flights.len().saturating_sub(1);
    let mut stop: Option<V2> = None;
    for (i, f) in layout.flights.iter().enumerate() {
        let how = broken(f, cut);
        let foot = f.treads.first().map_or(0.0, |t| t.s.0);
        let mut strokes: Vec<[(f64, f64); 2]> = [-half, half]
            .map(|w| [(foot, w), (f.flight.run, w)])
            .to_vec();
        let nosings = f.treads.iter().map(|t| t.s.0);
        strokes.extend(
            nosings
                .chain([f.flight.run])
                .map(|s| [(s, -half), (s, half)]),
        );
        let at = |(s, w): (f64, f64)| f.flight.at(s, w);
        for [a, b] in strokes {
            let mut push = |a, b, pen| {
                if (at(b) - at(a)).length() > T_SEP {
                    prims.push(line(at(a), at(b), pen));
                }
            };
            match how {
                Broken::Below => push(a, b, pen),
                Broken::Above => push(a, b, Pen::Above),
                Broken::At(s) => {
                    let past = |p: (f64, f64)| p.0 - s - BREAK_LEAN * p.1;
                    let (da, db) = (past(a), past(b));
                    let k = (da / (da - db)).clamp(0.0, 1.0);
                    let mid = (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
                    match (da > 0.0, db > 0.0) {
                        (false, false) => push(a, b, pen),
                        (true, true) => push(a, b, Pen::Above),
                        (false, true) => {
                            push(a, mid, pen);
                            push(mid, b, Pen::Above);
                        }
                        (true, false) => {
                            push(a, mid, Pen::Above);
                            push(mid, b, pen);
                        }
                    }
                }
            }
        }
        if let Broken::At(s) = how {
            let on = |w: f64, off: f64| at((s + BREAK_LEAN * w + off, w));
            let (step, jag) = (half / 6.0, half / 4.0);
            let pts = if &*view.detail == "coarse" {
                vec![on(-half, 0.0), on(half, 0.0)]
            } else {
                vec![
                    on(-half, 0.0),
                    on(-step, 0.0),
                    on(-step / 3.0, jag),
                    on(step / 3.0, -jag),
                    on(step, 0.0),
                    on(half, 0.0),
                ]
            };
            prims.push(polyline(pts, false, pen));
        }
        // Where the way up ends on this plan: short of the first break by half a tread.
        if stop.is_none() {
            match how {
                Broken::At(s) => stop = Some(at((s - layout.solution.going / 2.0, 0.0))),
                Broken::Above => stop = Some(at((0.0, 0.0))),
                Broken::Below if i == last => stop = Some(at((f.flight.run, 0.0))),
                Broken::Below => {}
            }
        }
    }
    if let Some(l) = &layout.landing {
        let pen = if cut.is_some_and(|z| l.top > z + T_ON) {
            Pen::Above
        } else {
            pen
        };
        prims.push(polyline(l.outer.clone(), false, pen));
        prims.extend(l.between.iter().map(|(a, b)| line(*a, *b, pen)));
    }

    // The way walked: up from the foot to the break, or down the whole of it.
    let mut way = up_to(layout, stop);
    let mut word = "UP";
    if arrives {
        way.reverse();
        word = "DN";
    }
    let long = pairs(&way).next().map(|(a, b)| (b - a, a));
    let start = long.and_then(|(d, a)| Some((d.normalized()?, a)));
    if let Some((u, tail)) = start.filter(|_| way.len() > 1) {
        prims.extend(arrow(&way, view.scale, Pen::Fine, InstId::default()));
        let across = -u.perp();
        prims.push(Prim2::Text {
            at: tail - u * paper(TEXT_AWAY_MM, view.scale),
            parts: vec![TextPart::Lit(format!("{word} {}R", layout.solution.risers))],
            height_mm: TEXT_MM,
            anchor: TextAnchor::Middle,
            angle: libm::atan2(across.y, across.x),
            src: InstId::default(),
        });
    }
    if &*view.state == "above" {
        prims.iter_mut().for_each(dashed);
    }
    Symbol2 { prims }
}

/// The walking line from the foot as far as a point on it.
fn up_to(layout: &StairLayout, stop: Option<V2>) -> Vec<V2> {
    let Some(stop) = stop else { return Vec::new() };
    let mut out: Vec<V2> = Vec::new();
    for (a, b) in pairs(&layout.walk).take(layout.walk.len().saturating_sub(1)) {
        out.push(a);
        let d = b - a;
        let l = d.length();
        let t = if l > 0.0 { d.dot(stop - a) / l } else { 0.0 };
        if t <= l + T_ON && d.cross(stop - a).abs() <= T_SEP * l && t >= -T_ON {
            if t > T_SEP {
                out.push(stop);
            }
            return out;
        }
    }
    // It stops before it begins.
    Vec::new()
}

fn dashed(p: &mut Prim2) {
    match p {
        Prim2::Line { pen, .. } | Prim2::Polyline { pen, .. } | Prim2::Arc { pen, .. } => {
            *pen = Pen::Above;
        }
        _ => {}
    }
}
