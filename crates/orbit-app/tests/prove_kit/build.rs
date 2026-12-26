//! Parts of buildings for the tests of the prover: walls with windows, stairs and roofs. The stairs and roofs are laid out
//! by the real solvers of `kinds`; their cells are made here from what the layouts say, as sections 6 and 7 have it.

use orbit_base::bundle::*;
use orbit_base::ids::InstId;
use orbit_base::num::{Frame, Plane, V2, V3};
use orbit_base::rules::rule_registry;
use orbit_core::eval::Anchor;
use orbit_core::kernel::{Cell, ConvexRegion, Solid};
use orbit_core::kinds::roof::assembly::{tiles, top_region, under_region};
use orbit_core::kinds::roof::layout::{assemble, Beneath, RoofMember};
use orbit_core::kinds::roof::shapes::{OutlineEdge, RoofSpec};
use orbit_core::kinds::stair::flight::{layout, FlightLayout, Form, StairLayout, Support};
use orbit_core::kinds::stair::plan::{corners, polygon_to_world, to_world};
use orbit_core::kinds::stair::rail::{Heights, Mount, RailPlace, RailRun, RailSide};
use orbit_core::kinds::stair::solve::{solve, Incline, Pin, Profile, Shape, StairSpec};
use orbit_core::kinds::stair::zones::Slab;
use orbit_core::kinds::{AnchorClass, RoofLayout, RoofPart, RuleFact};
use orbit_core::prove::{hosting, roofs, stairs};
use orbit_core::units::UnitSystem;

use super::*;

pub fn v2(x: f64, y: f64) -> V2 {
    V2::new(x, y)
}

// ---- hosts and guests ----

/// The face of a slab-like block that looks along `-y` of the kit's frame, with its base line at `z`.
pub fn front_face(k: &Kit, owner: InstId, y: f64, z: f64, length: f64, host: HostForm) -> FaceRow {
    let f = &k.f;
    hosting::face_row(&Anchor {
        name: "front".into(),
        class: AnchorClass::Face,
        owner,
        frame: Frame {
            origin: f.point(V3::new(0.0, y, z)),
            x: f.x,
            y: f.z,
            z: -f.y,
        },
        extent: v2(length, 2.7),
        host,
    })
}

/// The prism of a rectangle of a face, `depth` into the host.
pub fn hole(face: &FaceRow, x: Span, y: Span, depth: f64) -> ConvexRegion {
    region(&face.frame, x, y, [-depth, 0.0])
}

/// A frame of four members `wide`, and a pane in the middle of its depth.
pub fn framed_pane(face: &FaceRow, x: Span, y: Span, z: Span, wide: f64) -> [Vec<Cell>; 2] {
    let ring = |x: Span, y: Span| [(x[0], y[0]), (x[1], y[0]), (x[1], y[1]), (x[0], y[1])];
    let (ix, iy) = ([x[0] + wide, x[1] - wide], [y[0] + wide, y[1] - wide]);
    let inner = ring(ix, iy);
    let middle = 0.5 * (z[0] + z[1]);
    [
        prism(&face.frame, &path(&ring(x, y), &[&inner]), z),
        prism(
            &face.frame,
            &path(&inner, &[]),
            [middle - 0.01, middle + 0.01],
        ),
    ]
}

/// A guest of a frame and a pane, in its own body.
pub fn guest(k: &mut Kit, path: &str, kind: &str, [frame, pane]: [Vec<Cell>; 2]) -> InstId {
    let id = k.block(path, kind);
    let of = |role, cells| Piece {
        role,
        ..piece(id, cells)
    };
    k.body(vec![of("frame", frame), of("pane", pane)]);
    id
}

// ---- stairs ----

/// A stair under construction and what it was made from.
pub struct Climb {
    pub layout: StairLayout,
    pub frame: Frame,
    pub stair: InstId,
    pub deck: InstId,
}

/// What a test may change about a stair before it is built.
#[derive(Clone)]
pub struct Plan {
    pub shape: Shape,
    pub support: Support,
    pub width: f64,
    /// how much longer than its layout the well is cut, at its lower end
    pub longer: f64,
    /// what the headroom zones are high; None: as the profile says
    pub headroom: Option<f64>,
    /// the treads that are left out of the stringers' reach: they are cut free by this much at both ends
    pub loose: Vec<u32>,
    pub rails: bool,
    /// the stair of a mirrored group
    pub mirrored: bool,
    /// Some: without riser boards, each tread on two rods, left and right, but for these, by tread and side
    pub rods: Option<Vec<(u32, bool)>>,
}

pub fn straight() -> Plan {
    Plan {
        shape: Shape::Straight,
        support: Support::Stringers,
        width: 1.0,
        longer: 0.0,
        headroom: None,
        loose: vec![],
        rails: true,
        mirrored: false,
        rods: None,
    }
}

pub fn solved(p: &Plan) -> StairLayout {
    let mut profile = Profile::from_rules(&rule_registry(), "irc", p.shape).expect("a profile");
    if let Some(h) = p.headroom {
        profile.headroom = h;
    }
    let spec = StairSpec {
        shape: p.shape,
        width: Some(p.width),
        nosing: if p.support == Support::Solid {
            0.0
        } else {
            0.025
        },
        ..StairSpec::new(0.0, 2.7)
    };
    let solution = solve(&spec, &profile).expect("a stair").solution;
    let form = Form {
        support: p.support,
        open_risers: false,
        tread_thickness: None,
    };
    layout(&solution, &form, &profile).expect("a layout")
}

/// A polygon of the vertical plane of a flight, `(s, elevation)`, from one distance across it to another.
pub fn across(frame: &Frame, f: &FlightLayout, section: &[(f64, f64)], w: Span) -> Vec<Cell> {
    let x = frame.vector(f.flight.dir.with_z(0.0));
    let origin = to_world(frame, f.flight.origin).with_z(0.0);
    // Right of the way up, whichever way round the own frame is.
    let z = x.cross(V3::Z);
    let turn = Frame {
        origin,
        x,
        y: V3::Z,
        z,
    };
    let sign = if frame.is_reflection() { -1.0 } else { 1.0 };
    let (a, b) = (w[0] * sign, w[1] * sign);
    prism(&turn, &path(section, &[]), [a.min(b), a.max(b)])
}

/// The part of a sloped band over a span, between two heights measured from its line.
fn band(line: &Incline, s: Span, low: f64, high: f64) -> Vec<(f64, f64)> {
    let at = |s: f64, up: f64| (s, line.at(s) + up);
    vec![at(s[0], low), at(s[1], low), at(s[1], high), at(s[0], high)]
}

/// The cells of a stair on stringers, or of a solid one: 7.7.
fn flight_pieces(l: &StairLayout, frame: &Frame, stair: InstId, p: &Plan) -> Vec<Piece> {
    let half = l.solution.width / 2.0;
    let mut out = Vec::new();
    for (i, f) in (0u16..).zip(&l.flights) {
        let of = |role, first, cells| Piece {
            part: i + 1,
            role,
            first,
            ..piece(stair, cells)
        };
        let reach = match l.support {
            Support::Stringers => half - 0.040,
            _ => half,
        };
        for t in &f.treads {
            let short = if p.loose.contains(&t.index) {
                0.05
            } else {
                0.0
            };
            let section: Vec<(f64, f64)> = t.section.iter().map(|q| (q.x, q.y)).collect();
            let w = [short - reach, reach - short];
            out.push(of("tread", t.index, across(frame, f, &section, w)));
        }
        let boards = f.risers.iter();
        let boards = boards.filter(|r| p.rods.is_none() && !p.loose.contains(&r.index));
        for r in boards {
            if let Some(b) = &r.board {
                let section = [
                    (b.s.0, r.low),
                    (b.s.1, r.low),
                    (b.s.1, b.top),
                    (b.s.0, b.top),
                ];
                let cells = across(frame, f, &section, [-reach, reach]);
                out.push(of("riser", r.index, cells));
            }
        }
        if l.support == Support::Stringers {
            let floor = l.solution.elevation(f.flight.first).expect("a floor");
            let (top, low) = (f.pitch.raised(0.05), f.pitch.raised(0.05 - 0.3));
            let (s0, s1) = (-l.solution.nosing, f.flight.run);
            let section = [
                (s0, floor),
                (low.reaches(floor), floor),
                (s1, low.at(s1)),
                (s1, top.at(s1)),
                (s0, top.at(s0)),
            ];
            for (k, w) in [(0, [-half, -reach]), (1, [reach, half])] {
                out.push(of("stringer", k, across(frame, f, &section, w)));
            }
        }
    }
    if let Some(land) = &l.landing {
        let ring = polygon_to_world(frame, &corners(&land.rect));
        let ring: Vec<(f64, f64)> = ring.iter().map(|p| (p.x, p.y)).collect();
        out.push(Piece {
            role: "landing",
            first: land.surface,
            ..piece(
                stair,
                prism(&Frame::WORLD, &path(&ring, &[]), [land.underside, land.top]),
            )
        });
    }
    out
}

/// The soffit the rods of a hung stair reach up to, over the headroom of the top step.
pub const SOFFIT: f64 = 5.0;

/// The rods of a straight hung stair, 12 mm square at the outer edges of its treads (7.7): up to the tray over the deck where
/// the well is open, from `open` along the flight, and to the deck's underside before that. And the tray, on legs.
fn hang(
    k: &mut Kit,
    l: &StairLayout,
    frame: &Frame,
    stair: InstId,
    open: f64,
    missing: &[(u32, bool)],
) {
    let f = k.f;
    let tray = cuboid(&f, [-5., 5.], [-2., 7.], [SOFFIT, SOFFIT + 0.2]);
    k.solid("tray", "floor", tray);
    let tray = k.facts.order.last().copied().expect("the tray");
    let guard = RuleFact {
        rule: "floor.guard".into(),
        measured: Some(1.0),
    };
    k.rules.insert(tray, vec![guard]);
    for (i, x) in [-5., 4.8].iter().enumerate() {
        let leg = cuboid(&f, [*x, x + 0.2], [-2., -1.8], [2.7, SOFFIT]);
        k.solid(&format!("leg{i}"), "box", leg);
    }
    let half = l.solution.width / 2.0;
    let flight = &l.flights[0];
    for t in &flight.treads {
        let middle = 0.5 * (t.s.0 + t.s.1);
        let s = [middle - 0.006, middle + 0.006];
        let up = if s[0] >= open { SOFFIT } else { 2.45 };
        let section = [(s[0], t.top), (s[1], t.top), (s[1], up), (s[0], up)];
        for (right, w) in [(false, [-half, 0.012 - half]), (true, [half - 0.012, half])] {
            if !missing.contains(&(t.index, right)) {
                k.body(vec![Piece {
                    part: 1,
                    role: "rod",
                    first: 2 * t.index + u32::from(right),
                    material: 2,
                    ..piece(stair, across(frame, flight, &section, w))
                }]);
            }
        }
    }
}

/// A rail along a flight and three posts under it, from the run the layout gives.
fn rail_cells(l: &StairLayout, frame: &Frame, run: &RailRun, side: f64) -> [Vec<Cell>; 2] {
    let RailPlace::Flight(i) = run.place else {
        panic!("a rail of no flight")
    };
    let f = &l.flights[i as usize];
    let (a, b) = (run.path[0], run.path[1]);
    let s = |at: V2| (at - f.flight.origin).dot(f.flight.dir);
    let off = side * (a.at - f.flight.origin).cross(f.flight.dir).abs();
    let w = [off - run.width / 2.0, off + run.width / 2.0];
    let up = a.top - a.base;
    let rail = across(
        frame,
        f,
        &band(&f.pitch, [s(a.at), s(b.at)], up - 0.04, up),
        w,
    );
    let posts = [0.1, 0.5 * f.flight.run, f.flight.run - 0.1];
    let posts = posts.iter().flat_map(|s| {
        across(
            frame,
            f,
            &band(&f.pitch, [*s, s + 0.03], 0.05, up - 0.04),
            w,
        )
    });
    [rail, posts.collect()]
}

/// A stair from the ground to a deck 2.7 m up, with its well, its zones, its rails and its rows, foot at `at` of the kit's
/// frame and going up along `facing` there.
pub fn climb(k: &mut Kit, p: &Plan) -> Climb {
    let f = k.f;
    let l = solved(p);
    let own = l.frame(Pin::Foot, f.point(V3::ZERO).xy(), f.y.xy());
    // The foot of the middle of the flight is the origin, so the well of a straight stair stays where it is.
    let own = Frame {
        x: if p.mirrored { -own.x } else { own.x },
        ..own
    };
    k.solid(
        "ground",
        "terrain",
        cuboid(&f, [-9., 9.], [-9., 9.], [-1., 0.]),
    );
    let deck = k.solid(
        "deck",
        "floor",
        cuboid(&f, [-5., 5.], [-2., 7.], [2.45, 2.7]),
    );
    let guard = RuleFact {
        rule: "floor.guard".into(),
        measured: Some(1.0),
    };
    k.rules.insert(deck, vec![guard]);
    for (i, (x, y)) in [(-5., -2.), (4.8, -2.), (4.8, 6.8), (-5., 6.8)]
        .iter()
        .enumerate()
    {
        let post = cuboid(&f, [*x, x + 0.2], [*y, y + 0.2], [0.0, 2.45]);
        k.solid(&format!("post{i}"), "box", post);
    }
    let stair = k.block("up", "stair");
    k.state(stair, &[("shape", p.shape.word())]);
    if !p.rails {
        k.state(stair, &[("railing", "none")]);
    }
    k.body(flight_pieces(&l, &own, stair, p));
    let slab = Slab {
        top: 2.7,
        underside: 2.45,
    };
    let well = l.well(&slab).expect("a well");
    if let Some(missing) = &p.rods {
        hang(k, &l, &own, stair, well.parts[0].min.y, missing);
    }
    let part = |r: &orbit_base::num::Rect2| {
        let mut r = *r;
        if (r.max.y - l.flights[0].flight.run).abs() < 1.0e-9 && p.shape == Shape::Straight {
            r.min.y -= p.longer;
        }
        region(&own, [r.min.x, r.max.x], [r.min.y, r.max.y], [2.45, 2.7])
    };
    let mut cut: Vec<ConvexRegion> = well.parts.iter().map(part).collect();
    // The own frame's origin is on the floor the stair starts from, at 0 here.
    assert_eq!(own.origin.z, 0.0);
    k.claim(stair, deck, VoidRole::Well, std::mem::take(&mut cut));
    let mut rails: Vec<Vec<InstId>> = vec![vec![]; l.flights.len()];
    if p.rails {
        let profile = Profile::from_rules(&rule_registry(), "irc", p.shape).expect("a profile");
        let heights = Heights::new(None, &profile, UnitSystem::Metric);
        for (side, name, sign) in [
            (RailSide::Left, "up.rail_left", -1.0),
            (RailSide::Right, "up.rail_right", 1.0),
        ] {
            let runs = l.stair_rail(side, Mount::Posts, &heights, &[]);
            let runs = runs
                .iter()
                .filter(|r| matches!(r.place, RailPlace::Flight(_)));
            let rail = k.block(name, "stair_rail");
            k.inst(rail).parent = Some(stair);
            for run in runs {
                let RailPlace::Flight(i) = run.place else {
                    continue;
                };
                let [top, posts] = rail_cells(&l, &own, run, sign);
                let of = |role, cells| Piece {
                    part: i as u16 + 1,
                    role,
                    ..piece(rail, cells)
                };
                k.body(vec![of("rail", top), of("post", posts)]);
                rails[i as usize].push(rail);
            }
        }
    }
    let row = stairs::row(stair, &l, &own, |i| rails[i as usize].clone());
    k.stairs.push(row);
    let zones = stairs::clearances(&l, &own).expect("zones");
    k.zones.insert(stair, zones);
    k.rules.insert(stair, stairs::facts(&l, None));
    Climb {
        layout: l,
        frame: own,
        stair,
        deck,
    }
}

// ---- roofs ----

/// The cells of each part of a roof, by the recipe at the top of `kinds/roof/assembly.rs`.
pub fn roof_cells(parts: &[RoofPart]) -> Vec<Vec<Cell>> {
    let body = |part: &RoofPart| -> Solid {
        let mut cells = Vec::new();
        for tile in tiles(part) {
            let under = part.surfaces();
            let low = tile.iter().map(|q| under.under(*q));
            let floor = low.fold(f64::INFINITY, f64::min) - 1.0;
            let mut top = top_region(part, &tile);
            top.planes.push(Plane {
                n: -V3::Z,
                d: -floor,
            });
            let whole = Cell::from_planes(&top.planes);
            let whole = Solid {
                cells: whole.into_iter().collect(),
            };
            cells.extend(whole.subtract_region(&under_region(part, &tile)).0.cells);
        }
        Solid { cells }
    };
    (parts.iter().enumerate())
        .map(|(k, part)| {
            let mut own = body(part);
            for (j, other) in parts.iter().enumerate().filter(|(j, _)| *j != k) {
                for tile in tiles(other) {
                    let cut = if j < k {
                        top_region(other, &tile)
                    } else {
                        under_region(other, &tile)
                    };
                    own = own.subtract_region(&cut).0;
                }
            }
            own.cells
        })
        .collect()
}

/// What of some cells is under the roof: 4.5 for a block that the roof caps.
pub fn capped(cells: Vec<Cell>, parts: &[RoofPart]) -> Vec<Cell> {
    let mut rest = Solid { cells };
    let mut out = Vec::new();
    for part in parts {
        for tile in tiles(part) {
            let (left, under) = rest.subtract_region(&under_region(part, &tile));
            rest = left;
            out.extend(under.cells);
        }
    }
    out
}

/// The strip of a wall `thick` along each edge of a rectilinear outline, inside it. A run starts at its corner and stops
/// at the inner face of the run it meets, so that the four of them close without a mitre.
pub fn runs(outline: &[V2], thick: f64) -> Vec<Vec<(f64, f64)>> {
    let n = outline.len();
    let at = |i: usize| outline[i % n];
    (0..n)
        .map(|i| {
            let (a, b, next) = (at(i), at(i + 1), at(i + 2));
            let along = (b - a).normalized().expect("an edge");
            let inward = along.perp();
            let before = (a - at(i + n - 1)).normalized().expect("an edge");
            // At a convex corner this run gives way to the one that comes next; at a reflex one it goes on past it.
            let turns = |p: V2, q: V2| p.cross(q) > 0.0;
            let end = if turns(along, next - b) { -thick } else { 0.0 };
            let start = if turns(before, along) { 0.0 } else { -thick };
            let (a, b) = (a + along * start, b + along * end);
            let (c, d) = (b + inward * thick, a + inward * thick);
            [a, b, c, d].iter().map(|p| (p.x, p.y)).collect()
        })
        .collect()
}

pub struct House {
    pub layout: RoofLayout,
    pub walls: InstId,
    pub roof: InstId,
}

pub const THICK: f64 = 0.2;

/// Four walls, or more, with a run for each edge of the outline, and the roof on them. `plate` is the walls' height.
/// `spoil` changes the cells of the walls before they are built, by their run.
pub fn house(
    k: &mut Kit,
    outline: &[(f64, f64)],
    plate: f64,
    spec: RoofSpec,
    spoil: impl Fn(usize, Vec<Cell>) -> Vec<Cell>,
) -> House {
    house_with(k, outline, plate, spec, |_| (), spoil)
}

/// The same, and `edit` changes what the roof is laid out from.
pub fn house_with(
    k: &mut Kit,
    outline: &[(f64, f64)],
    plate: f64,
    spec: RoofSpec,
    edit: impl Fn(&mut RoofMember),
    spoil: impl Fn(usize, Vec<Cell>) -> Vec<Cell>,
) -> House {
    house_built(k, outline, plate, spec, edit, |_| (), spoil)
}

/// The same, and `relay` changes the layout after the solver has passed it, before anything is built from it.
pub fn house_built(
    k: &mut Kit,
    outline: &[(f64, f64)],
    plate: f64,
    spec: RoofSpec,
    edit: impl Fn(&mut RoofMember),
    relay: impl Fn(&mut RoofLayout),
    spoil: impl Fn(usize, Vec<Cell>) -> Vec<Cell>,
) -> House {
    let f = k.f;
    let walls = k.block("shell", "wall");
    let roof = k.block("cap", "roof");
    let points: Vec<V2> = outline.iter().map(|(x, y)| v2(*x, *y)).collect();
    let n = points.len();
    let mut member = RoofMember {
        frame: f,
        ..RoofMember::new(
            roof,
            "cap",
            (points.iter().enumerate())
                .map(|(i, p)| OutlineEdge::new(Some(format!("side{i}").into()), *p, plate))
                .collect(),
            spec,
        )
    };
    member.beneath = (0..n)
        .map(|i| Beneath {
            edge: i,
            from: 0.0,
            to: (points[(i + 1) % n] - points[i]).length(),
            member: walls,
            top: plate,
        })
        .collect();
    edit(&mut member);
    let mut layout = assemble(&[member]).expect("a roof").layout;
    relay(&mut layout);
    let strips = runs(&points, THICK);
    let pieces = strips.iter().enumerate().map(|(i, strip)| {
        let tall = prism(&f, &path(strip, &[]), [0.0, layout.ridge + 1.0]);
        Piece {
            part: i as u16,
            ..piece(walls, spoil(i, capped(tall, &layout.parts)))
        }
    });
    k.body(pieces.collect());
    let shell = roof_cells(&layout.parts);
    let mut first = 0;
    let mut pieces = Vec::new();
    for cells in shell {
        let count = cells.len() as u32;
        pieces.push(Piece {
            role: "shell",
            material: 2,
            first,
            ..piece(roof, cells)
        });
        first += count;
    }
    k.body(pieces);
    k.state(roof, &[("enclosed", "true")]);
    let row = roofs::row(&layout, k.place_of(roof), true, |m| m == walls);
    k.roofs.push(row);
    k.relate(RelationKind::On, roof, walls, 0.0);
    House {
        layout,
        walls,
        roof,
    }
}
