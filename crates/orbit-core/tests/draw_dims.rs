//! Dimensions (13.7): rounding and closing, the tiers of the sides, the chains through a building and along its walls, and
//! what they leave out. Expected numbers are worked out from the sizes in `draw_util`, never copied from the output.

mod draw_util;

use std::collections::{BTreeMap, BTreeSet};

use draw_util::*;
use orbit_base::bundle::CellAddr;
use orbit_base::draw::{Feature, Prim2};
use orbit_base::units::{LengthFormat, UnitPolicy, UnitSystem};
use orbit_core::draw::dims::{chains, close as close_run, Dims, Segment, FIRST_TIER_MM, TIER_MM};
use orbit_core::draw::source::DrawInst;
use orbit_core::draw::view::{draw, Measure, View, ViewDef};
use orbit_core::kernel::Solid;
use orbit_core::num::{Frame, T_ON, T_VTX, V2, V3};
use orbit_core::InstId;
use proptest::prelude::*;

const CUT: f64 = 1.2;

// ---- Reading the dimensions back ----

/// One run of dimensions as it is read off the plan, in the frame of the fixture: `along` is `x` or `y` (or `/` for any
/// other direction), `at` where its line is across that.
#[derive(Clone, Debug)]
struct Run {
    along: char,
    at: f64,
    stations: Vec<f64>,
    texts: Vec<String>,
    quanta: Vec<i64>,
    first: u32,
    parent: Option<u32>,
}

impl Run {
    fn total(&self) -> i64 {
        self.quanta.iter().sum()
    }
}

fn made(h: &Fixture, def: &ViewDef, units: &UnitPolicy) -> (Dims, usize) {
    let model = h.model();
    let drawn = draw(&model, def, units).expect("a drawing");
    let view = View::resolve(&model, def, units).expect("a view");
    (chains(&model, def, &view, &drawn, units), drawn.prims.len())
}

fn runs_of(h: &Fixture, dims: &Dims, before: usize, scale: f64) -> Vec<Run> {
    let mut out: BTreeMap<(u32, u32), Run> = BTreeMap::new();
    let (x, y) = (h.frame.x.xy(), h.frame.y.xy());
    let origin = h.frame.origin.xy();
    let mut single = 10_000;
    for (i, p) in dims.prims.iter().enumerate() {
        let Prim2::Dim {
            a,
            b,
            axis,
            line,
            values,
            chain,
            ..
        } = p
        else {
            panic!("only dimensions: {p:?}");
        };
        let index = (before + i) as u32;
        let axis = axis.xy();
        let (along, u, v) = if axis.dot(x).abs() > 1.0 - 1e-6 {
            ('x', x, y)
        } else if axis.dot(y).abs() > 1.0 - 1e-6 {
            ('y', y, x)
        } else {
            ('/', axis, axis.perp())
        };
        let left = axis.perp() * (line / 1000.0 / scale);
        let at = v.dot(*a + left - origin);
        let (s, t) = (u.dot(*a - origin), u.dot(*b - origin));
        let key = match chain {
            Some((id, _, parent)) => (*id, parent.map_or(0, |p| p + 1)),
            None => {
                single += 1;
                (single, 0)
            }
        };
        let run = out.entry(key).or_insert(Run {
            along,
            at,
            stations: vec![s],
            texts: Vec::new(),
            quanta: Vec::new(),
            first: index,
            parent: chain.and_then(|c| c.2),
        });
        close(at, run.at, "a chain is one line");
        close(
            *run.stations.last().expect("a station"),
            s,
            "a chain has no gaps",
        );
        run.stations.push(t);
        run.texts.push(values[0].text.clone());
        run.quanta.push(values[0].quanta);
    }
    let mut out: Vec<Run> = out.into_values().collect();
    out.sort_by_key(|r| r.first);
    out
}

fn runs(h: &Fixture, units: &UnitPolicy) -> Vec<Run> {
    let def = h.plan_at(CUT);
    let (dims, before) = made(h, &def, units);
    let model = h.model();
    let scale = View::resolve(&model, &def, units).expect("a view").scale;
    runs_of(h, &dims, before, scale)
}

/// The texts of the runs along x or y on one side of a coordinate, from the building outward.
fn texts(runs: &[Run], along: char, side: impl Fn(f64) -> bool) -> Vec<Vec<&str>> {
    let mut found: Vec<&Run> = runs
        .iter()
        .filter(|r| r.along == along && side(r.at))
        .collect();
    found.sort_by(|a, b| a.at.abs().total_cmp(&b.at.abs()));
    found
        .iter()
        .map(|r| r.texts.iter().map(String::as_str).collect())
        .collect()
}

fn unlocated(h: &Fixture) -> Vec<InstId> {
    made(h, &h.plan_at(CUT), &metric()).0.unlocated
}

// ---- Rounding and closing ----

fn wall(metres: f64) -> Segment {
    Segment {
        metres,
        opening: false,
    }
}

fn gap(metres: f64) -> Segment {
    Segment {
        metres,
        opening: true,
    }
}

const MM: LengthFormat = LengthFormat {
    system: UnitSystem::Metric,
    metric_m: false,
    round_mm: 1.0,
    inch_den: 16,
    feet_zero: true,
};

const SIXTEENTHS: LengthFormat = LengthFormat {
    system: UnitSystem::Imperial,
    ..MM
};

/// The example of 13.7: Model A's north wall, 8 m with a window of 1.8 m in the middle.
#[test]
fn model_a_north_wall_closes_as_the_spec_prints_it() {
    let run = [wall(3.1), gap(1.8), wall(3.1)];
    let total = SIXTEENTHS.quanta(8.0);
    // 8 m is 5039.37 sixteenths, 3.1 m is 1952.76 and 1.8 m is 1133.86.
    assert_eq!(total, 5039);
    let closed = close_run(&run, total, &SIXTEENTHS);
    assert_eq!(closed, [1953, 1134, 1952]);
    let texts: Vec<String> = closed.iter().map(|n| SIXTEENTHS.print_quanta(*n)).collect();
    assert_eq!(texts, ["10'-2 1/16\"", "5'-10 7/8\"", "10'-2\""]);
    assert_eq!(SIXTEENTHS.print_quanta(total), "26'-2 15/16\"");
    assert_eq!(close_run(&run, MM.quanta(8.0), &MM), [3100, 1800, 3100]);
}

#[test]
fn a_closed_run_moves_only_what_it_must() {
    // In millimetres, so the fractions are plain. Each row: the run, its total, what is printed.
    let mm = |x: f64| x / 1000.0;
    let rows: [(&str, Vec<Segment>, i64, Vec<i64>); 10] = [
        (
            "nothing to do",
            vec![wall(mm(100.2)), wall(mm(200.3))],
            300,
            vec![100, 200],
        ),
        (
            "one too many: the wall that was rounded up furthest gives it back",
            vec![wall(mm(100.6)), wall(mm(200.9)), wall(mm(300.7))],
            602,
            vec![100, 201, 301],
        ),
        (
            "two too many: the next one after it as well",
            vec![wall(mm(100.6)), wall(mm(200.9)), wall(mm(300.7))],
            601,
            vec![100, 201, 300],
        ),
        (
            "one too few: the wall that was rounded down furthest takes it",
            vec![wall(mm(100.1)), wall(mm(200.4)), wall(mm(300.3))],
            601,
            vec![100, 201, 300],
        ),
        (
            "a tie goes to the later one",
            vec![wall(mm(100.4)), wall(mm(200.4)), wall(mm(300.4))],
            601,
            vec![100, 200, 301],
        ),
        (
            "two to move: two different ones",
            vec![
                wall(mm(100.4)),
                wall(mm(200.4)),
                wall(mm(300.4)),
                wall(mm(400.4)),
            ],
            1002,
            vec![100, 200, 301, 401],
        ),
        (
            "an opening rounded further keeps its size",
            vec![wall(mm(100.3)), gap(mm(900.45)), wall(mm(200.3))],
            1201,
            vec![100, 900, 201],
        ),
        (
            "an opening gives when no wall went that way",
            vec![wall(mm(100.7)), gap(mm(900.4)), gap(mm(800.45))],
            1802,
            vec![101, 900, 801],
        ),
        (
            "a ribbon of openings has nothing else to give",
            vec![gap(mm(900.4)), gap(mm(900.4)), gap(mm(900.4))],
            2701,
            vec![900, 900, 901],
        ),
        ("a run of none", vec![], 0, vec![]),
    ];
    for (what, run, total, expected) in rows {
        let got = close_run(&run, total, &MM);
        assert_eq!(got.iter().sum::<i64>(), total, "{what}: the sum");
        assert_eq!(got, expected, "{what}");
    }
}

/// "The `T_ON` absorbs lattice noise": what is a tie but for the lattice is a tie.
#[test]
fn a_tie_is_a_tie_wherever_it_stands() {
    let half = 0.0125;
    for noise in [-0.9 * T_ON, 0.0, 0.9 * T_ON] {
        assert_eq!(MM.quanta(half + noise), 13);
        let run = [wall(half + noise), wall(half - noise)];
        assert_eq!(close_run(&run, 25, &MM), [13, 12], "{noise}");
    }
}

/// Whatever total it is given, a run adds up to it.
#[test]
fn a_wrong_total_is_still_closed() {
    let run = [wall(1.0), gap(0.9)];
    for total in [1890, 1899, 1905, 1920] {
        assert_eq!(close_run(&run, total, &MM).iter().sum::<i64>(), total);
    }
}

fn segments() -> impl Strategy<Value = Vec<Segment>> {
    let one = (0.02f64..9.0, any::<bool>());
    prop::collection::vec(one, 1..12).prop_map(|v| {
        v.into_iter()
            .map(|(metres, opening)| Segment { metres, opening })
            .collect()
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]

    /// The station-rounding property: the parts of a run, as printed, sum to the overall as printed, each is within one
    /// quantum of the truth, and no opening moves while a wall could.
    #[test]
    fn parts_sum_to_their_overall(run in segments(), eighths in any::<bool>()) {
        let coarse = LengthFormat { inch_den: 8, ..SIXTEENTHS };
        let half_mm = LengthFormat { round_mm: 0.5, ..MM };
        for by in [MM, half_mm, SIXTEENTHS, if eighths { coarse } else { SIXTEENTHS }] {
            let length: f64 = run.iter().map(|s| s.metres).sum();
            let total = by.quanta(length);
            let closed = close_run(&run, total, &by);
            prop_assert_eq!(closed.iter().sum::<i64>(), total);
            let q = by.quantum();
            let mut moved_opening = false;
            let mut spare_wall = false;
            let miss = run.iter().map(|s| by.quanta(s.metres)).sum::<i64>() - total;
            for (s, n) in run.iter().zip(&closed) {
                prop_assert!((*n as f64 * q - s.metres).abs() <= q + T_ON, "{} of {}", n, s.metres);
                let own = by.quanta(s.metres);
                let went = (own as f64 * q - s.metres) * miss.signum() as f64;
                moved_opening |= s.opening && own != *n;
                spare_wall |= !s.opening && own == *n && went > 2.0 * T_ON;
            }
            prop_assert!(!(moved_opening && spare_wall));
        }
    }

    /// Three tiers, each closed to the one above.
    #[test]
    fn tiers_close_top_down(faces in prop::collection::vec(segments(), 1..5)) {
        for by in [MM, SIXTEENTHS] {
            let face = |run: &Vec<Segment>| wall(run.iter().map(|s| s.metres).sum());
            let middle: Vec<Segment> = faces.iter().map(face).collect();
            let overall = by.quanta(face(&middle).metres);
            let tier = close_run(&middle, overall, &by);
            prop_assert_eq!(tier.iter().sum::<i64>(), overall);
            for (run, parent) in faces.iter().zip(&tier) {
                let inner = close_run(run, *parent, &by);
                prop_assert_eq!(inner.iter().sum::<i64>(), *parent);
                // The parent itself was moved by at most one.
                for (s, n) in run.iter().zip(&inner) {
                    prop_assert!((*n as f64 * by.quantum() - s.metres).abs() <= 2.0 * by.quantum() + T_ON);
                }
            }
        }
    }
}

// ---- A wall with two windows ----

/// A room 0.3 thick all round and `length` long, with two windows in the south wall.
fn two_windows(frame: Frame, length: f64, at: [f64; 4]) -> Fixture {
    let [a, b, c, d] = at;
    walls(
        frame,
        &[
            (1, [0.0, 0.0, length, 0.3]),
            (2, [length - 0.3, 0.3, length, 4.0]),
            (3, [0.0, 3.7, length - 0.3, 4.0]),
            (4, [0.0, 0.3, 0.3, 3.7]),
        ],
        &[
            hole(11, 1, [a, 0.0, b, 0.3], (0.0, 1.0)),
            hole(12, 1, [c, 0.0, d, 0.3], (0.0, 1.0)),
        ],
    )
}

#[test]
fn a_chain_across_a_wall_with_two_windows() {
    let h = two_windows(Frame::WORLD, 9.0, [1.0, 2.2, 4.5, 6.3]);
    let found = runs(&h, &metric());
    assert_eq!(
        texts(&found, 'x', |y| y < 0.0),
        [vec!["1000", "1200", "2300", "1800", "2700"], vec!["9000"]]
    );
    // In sixteenths of an inch (1.5875 mm): 629.92, 755.91, 1448.82, 1133.86, 1700.79, and 5669.29 over all. Rounded alone
    // they are 630, 756, 1449, 1134 and 1701, which is 5670: one wall gives a sixteenth back, the last (it went up by .21,
    // the first by .08 and the middle one by .18).
    let found = runs(&h, &imperial());
    let inner = &found.iter().find(|r| r.along == 'x' && r.texts.len() == 5);
    let inner = inner.expect("the openings tier");
    assert_eq!(inner.quanta, [630, 756, 1449, 1134, 1700]);
    assert_eq!(
        texts(&found, 'x', |y| y < 0.0),
        [
            vec![
                "3'-3 3/8\"",
                "3'-11 1/4\"",
                "7'-6 9/16\"",
                "5'-10 7/8\"",
                "8'-10 1/4\""
            ],
            vec!["29'-6 5/16\""]
        ]
    );
}

fn window_places() -> impl Strategy<Value = (f64, [f64; 4])> {
    // Millimetres, or thirty-seconds of an inch, so that the ends are as typed ones are.
    let step = prop_oneof![Just(0.001), Just(0.0254 / 32.0)];
    let gaps = prop::collection::vec(0.35f64..2.5, 5);
    (step, gaps).prop_map(|(step, gaps)| {
        let mut x = 0.0;
        let mut ends = Vec::new();
        for g in gaps {
            x += (g / step).round() * step;
            ends.push(x);
        }
        (ends[4], [ends[0], ends[1], ends[2], ends[3]])
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, failure_persistence: None, ..ProptestConfig::default() })]

    /// At random places, in both systems, turned and not: what is printed under the overall sums to it.
    #[test]
    fn printed_parts_sum_at_random_places(
        (length, at) in window_places(),
        shift in (-40.0f64..40.0, -40.0f64..40.0),
        degrees in prop_oneof![Just(0.0), Just(90.0), -44.0f64..44.0],
    ) {
        let (s, c) = degrees.to_radians().sin_cos();
        let frame = Frame {
            origin: V3::new(shift.0, shift.1, 0.0),
            x: V3::new(c, s, 0.0),
            y: V3::new(-s, c, 0.0),
            z: V3::Z,
        };
        let h = two_windows(frame, length, at);
        for units in [metric(), imperial()] {
            let found = runs(&h, &units);
            let south: Vec<&Run> = found.iter().filter(|r| r.along == 'x' && r.at < 0.0).collect();
            prop_assert_eq!(south.len(), 2, "an overall and the openings");
            let (overall, parts) = if south[0].texts.len() == 1 { (south[0], south[1]) } else { (south[1], south[0]) };
            prop_assert_eq!(parts.texts.len(), 5);
            prop_assert_eq!(parts.total(), overall.total());
            prop_assert_eq!(parts.parent, Some(overall.first));
            // And as a reader adds them up: from the texts alone.
            let sum: f64 = parts.texts.iter().map(|t| read(t, &units)).sum();
            prop_assert!((sum - read(&overall.texts[0], &units)).abs() < 1e-6);
            // The windows print their own size: there are walls to give.
            for (i, width) in [(1, at[1] - at[0]), (3, at[3] - at[2])] {
                let q = units.primary.quantum();
                let off = (parts.quanta[i] as f64 * q - width).abs();
                prop_assert!(off <= q / 2.0 + 2.0 * T_VTX, "{} for {}", parts.texts[i], width);
            }
        }
    }
}

/// A printed length in quanta of its own unit, read as a person reads it: millimetres, or feet, inches and a fraction.
fn read(text: &str, units: &UnitPolicy) -> f64 {
    if units.primary.system == UnitSystem::Metric {
        return text.parse().expect("whole millimetres");
    }
    let (feet, inches) = text.split_once("'-").expect("feet and inches");
    let inches = inches.trim_end_matches('"');
    let (whole, part) = inches.split_once(' ').unwrap_or((inches, "0/1"));
    let (n, d) = part.split_once('/').expect("a fraction");
    let number = |s: &str| s.parse::<f64>().expect("a number");
    number(feet) * 12.0 + number(whole) + number(n) / number(d)
}

// ---- The house of the fixture ----

#[test]
fn the_tiers_of_the_house() {
    let h = home(0.0);
    let found = runs(&h, &metric());
    let south = texts(&found, 'x', |y| y < 0.0);
    assert_eq!(south, [vec!["1000", "900", "6100"], vec!["8000"]]);
    let north = texts(&found, 'x', |y| y > 5.0);
    assert_eq!(north, [vec!["2000", "1800", "4200"], vec!["8000"]]);
    // No openings and one face: the overall alone.
    assert_eq!(texts(&found, 'y', |x| x < 0.0), [vec!["5000"]]);
    assert_eq!(texts(&found, 'y', |x| x > 8.0), [vec!["5000"]]);
    // Through the rooms, and along the partition from inside face to inside face through the jambs of its door.
    assert_eq!(
        texts(&found, 'x', |y| (0.0..5.0).contains(&y)),
        [vec!["4700", "100", "2600"]]
    );
    assert_eq!(
        texts(&found, 'y', |x| (0.0..8.0).contains(&x)),
        [vec!["1700", "800", "1900"]]
    );
    assert_eq!(found.len(), 8);
}

#[test]
fn the_tiers_stand_at_their_distances_on_paper() {
    let h = home(0.0);
    let found = runs(&h, &metric());
    // At 1:50 a millimetre on paper is 0.05 m.
    let mm = 0.05;
    let at = |along, texts: usize, low: bool| {
        let is_it = |r: &&Run| {
            r.along == along && r.texts.len() == texts && if low { r.at < 0.0 } else { r.at > 4.99 }
        };
        found.iter().find(is_it).expect("the tier").at
    };
    close(at('x', 3, true), -FIRST_TIER_MM * mm, "the first tier");
    close(
        at('x', 1, true),
        -(FIRST_TIER_MM + TIER_MM) * mm,
        "the second tier",
    );
    close(
        at('x', 3, false),
        5.0 + FIRST_TIER_MM * mm,
        "the north side",
    );
    // The site is far wider than the house and pushes nothing out.
    close(
        at('y', 1, true),
        -FIRST_TIER_MM * mm,
        "a side with one tier",
    );
}

/// "The coverage pass locates every opening of the fixture house", at every turn of it, and every wall.
#[test]
fn the_coverage_pass_locates_all_of_the_house() {
    for turn in [0.0, 30.0, 90.0, 135.0, 210.0] {
        let h = home(turn);
        let (dims, _) = made(&h, &h.plan_at(CUT), &metric());
        assert_eq!(dims.unlocated, [], "turned by {turn}");
        for o in &h.openings {
            let jambs = [0.0, o.width].map(|t| o.frame.origin.xy() + o.frame.x.xy() * t);
            let axis = o.frame.x.xy();
            for jamb in jambs {
                assert!(
                    ends(&dims).any(|(p, u)| {
                        u.dot(axis).abs() > 0.999 && (p - jamb).dot(axis).abs() < T_VTX
                    }),
                    "a dimension ends on each jamb of {:?}, turned by {turn}",
                    o.inst
                );
            }
        }
    }
}

fn ends(dims: &Dims) -> impl Iterator<Item = (V2, V2)> + '_ {
    dims.prims.iter().flat_map(|p| match p {
        Prim2::Dim { a, b, axis, .. } => vec![(*a, axis.xy()), (*b, axis.xy())],
        _ => Vec::new(),
    })
}

/// "A model turned 30 degrees in plan has the same … dimension texts" (14).
#[test]
fn a_turned_house_has_the_same_texts() {
    for units in [metric(), imperial()] {
        let sorted = |turn: f64| {
            let h = home(turn);
            let mut all: Vec<(char, Vec<String>)> = runs(&h, &units)
                .into_iter()
                .map(|r| (r.along, r.texts))
                .collect();
            all.sort();
            all
        };
        assert_eq!(sorted(0.0), sorted(30.0));
        assert_eq!(sorted(0.0), sorted(-20.0));
    }
}

/// A dimension stands on what it says it measures: the plane of its face, or its vertex.
#[test]
fn features_are_where_the_dimensions_end() {
    for h in [
        home(0.0),
        home(30.0),
        l_plan(turned(17.0)),
        pinwheel(turned(0.0)),
    ] {
        let (dims, _) = made(&h, &h.plan_at(CUT), &metric());
        let check = |f: &Feature, p: V2, axis: V2| {
            let cell = |c: &CellAddr| match c {
                CellAddr::Body(b, c) => &h.bodies[*b as usize].cells[*c as usize],
                other => panic!("a final cell: {other:?}"),
            };
            match f {
                Feature::Face(at) => {
                    let cell = cell(&at.0);
                    let plane = cell.planes[cell.faces[at.1 as usize].plane as usize];
                    assert!((plane.n.xy().dot(p) - plane.d).abs() < 1e-9, "on the plane");
                    assert!(plane.n.xy().dot(axis).abs() > 1.0 - 1e-6, "square to it");
                }
                Feature::Vertex(at, v) => {
                    let v = cell(at).verts[*v as usize].to_v3().xy();
                    assert!((v - p).dot(axis).abs() < 1e-9, "in line with the vertex");
                }
                other => panic!("a face or a vertex: {other:?}"),
            }
        };
        let mut faces = 0;
        for p in &dims.prims {
            let Prim2::Dim {
                a, b, ends, axis, ..
            } = p
            else {
                continue;
            };
            check(&ends.0, *a, axis.xy());
            check(&ends.1, *b, axis.xy());
            faces += usize::from(matches!(ends.0, Feature::Face(_)));
        }
        assert!(faces > 3);
    }
}

/// What D1 will ask of a `Dim` (13.10): the length between its ends rounds to what it prints, give or take the quantum
/// that closing may move, and a member with a parent sums to it.
#[test]
fn every_dimension_agrees_with_its_ends() {
    for h in [
        home(0.0),
        home(30.0),
        l_plan(turned(0.0)),
        u_plan(turned(5.0)),
    ] {
        for units in [metric(), imperial()] {
            let q = units.primary.quantum();
            let (dims, before) = made(&h, &h.plan_at(CUT), &units);
            let mut sums: BTreeMap<u32, i64> = BTreeMap::new();
            for p in &dims.prims {
                let Prim2::Dim {
                    a,
                    b,
                    axis,
                    values,
                    chain,
                    ..
                } = p
                else {
                    continue;
                };
                let length = (*b - *a).dot(axis.xy());
                assert!(length > 0.0, "from a to b along the axis");
                let v = &values[0];
                let slack = if chain.is_some() { q } else { q / 2.0 };
                assert!((v.quanta as f64 * q - length).abs() <= slack + T_ON);
                assert_eq!(v.text, units.primary.print_quanta(v.quanta));
                assert_eq!(v.quantum, q);
                if let Some((_, _, Some(parent))) = chain {
                    *sums.entry(*parent).or_default() += v.quanta;
                }
            }
            assert!(!sums.is_empty());
            for (parent, sum) in sums {
                let Prim2::Dim { values, .. } = &dims.prims[parent as usize - before] else {
                    panic!("a parent is a dimension");
                };
                assert_eq!(values[0].quanta, sum);
            }
        }
    }
}

#[test]
fn centres_are_dimensioned_for_an_imperial_module() {
    let mut h = home(0.0);
    let centred = |h: &Fixture, measure| {
        let def = ViewDef {
            measure,
            ..h.plan_at(CUT)
        };
        let (dims, before) = made(h, &def, &metric());
        let found = runs_of(h, &dims, before, 0.02);
        let south: Vec<Vec<String>> = texts(&found, 'x', |y| y < 0.0)
            .into_iter()
            .map(|t| t.into_iter().map(str::to_owned).collect())
            .collect();
        (south, dims)
    };
    // The door is 0.9 wide from x = 1: its centre is at 1.45.
    let (south, dims) = centred(&h, Some(Measure::Centres));
    assert_eq!(south, [vec!["1450", "6550"], vec!["8000"]]);
    assert_eq!(dims.unlocated, [], "a centre locates");
    let mids = dims.prims.iter().filter(|p| {
        matches!(p, Prim2::Dim { ends: (_, Feature::Mid(a, b)), .. }
            if matches!((&**a, &**b), (Feature::Face(_), Feature::Face(_))))
    });
    assert_eq!(mids.count(), 3, "one to the centre of each opening");
    // By default the module decides, whatever units the sheet is in.
    h.document.module = UnitSystem::Imperial;
    assert_eq!(centred(&h, None).0[0], ["1450", "6550"]);
    assert_eq!(
        centred(&h, Some(Measure::Edges)).0[0],
        ["1000", "900", "6100"]
    );
}

#[test]
fn a_plan_without_dimensions_has_no_warning_either() {
    let h = oblique();
    assert!(!unlocated(&h).is_empty());
    let def = ViewDef {
        dims: false,
        ..h.plan_at(CUT)
    };
    assert_eq!(made(&h, &def, &metric()).0, Dims::default());
}

#[test]
fn only_plans_are_dimensioned() {
    let h = home(0.0);
    let def = h.section((-2.0, 2.5), (10.0, 2.5), (0.0, 1.0));
    assert_eq!(made(&h, &def, &metric()).0, Dims::default());
}

/// Metric first, imperial second, each closed by itself.
#[test]
fn both_systems_of_a_dual_sheet_close() {
    let h = home(0.0);
    let dual = UnitPolicy {
        secondary: Some(imperial().primary),
        ..metric()
    };
    let (dims, before) = made(&h, &h.plan_at(CUT), &dual);
    for system in [0, 1] {
        let mut sums: BTreeMap<u32, i64> = BTreeMap::new();
        for p in &dims.prims {
            let Prim2::Dim { values, chain, .. } = p else {
                continue;
            };
            assert_eq!(values.len(), 2);
            if let Some((_, _, Some(parent))) = chain {
                *sums.entry(*parent).or_default() += values[system].quanta;
            }
        }
        for (parent, sum) in sums {
            let Prim2::Dim { values, .. } = &dims.prims[parent as usize - before] else {
                panic!("a parent is a dimension");
            };
            assert_eq!(values[system].quanta, sum);
        }
    }
}

// ---- Other plans ----

#[test]
fn an_l_shows_its_jog_on_the_two_sides_that_see_it() {
    let h = l_plan(Frame::WORLD);
    let found = runs(&h, &metric());
    assert_eq!(
        texts(&found, 'x', |y| y < 0.0),
        [vec!["2000", "1000", "7000"], vec!["10000"]]
    );
    // From the north: the leg from 0 to 5, then the lower wing with its door 6 to 7.5.
    assert_eq!(
        texts(&found, 'x', |y| y > 8.0),
        [
            vec!["1000", "1500", "2500"],
            vec!["5000", "5000"],
            vec!["10000"]
        ]
    );
    assert_eq!(texts(&found, 'y', |x| x < 0.0), [vec!["8000"]]);
    assert_eq!(
        texts(&found, 'y', |x| x > 10.0),
        [vec!["4000", "4000"], vec!["8000"]]
    );
    assert_eq!(unlocated(&h), []);
}

/// A run of the openings tier names the face segment it is under, not the first of the tier.
#[test]
fn a_run_of_openings_is_closed_to_its_own_face() {
    let h = l_plan(Frame::WORLD);
    let found = runs(&h, &metric());
    let run = found.iter().find(|r| r.texts == ["1000", "1500", "2500"]);
    let faces = found
        .iter()
        .find(|r| r.texts == ["5000", "5000"])
        .expect("the faces");
    assert_eq!(run.expect("the openings").parent, Some(faces.first + 1));
    let overall = found.iter().find(|r| r.at > 8.0 && r.texts == ["10000"]);
    assert_eq!(faces.parent, Some(overall.expect("the overall").first));
}

#[test]
fn a_u_is_dimensioned_into_its_court() {
    let h = u_plan(Frame::WORLD);
    let found = runs(&h, &metric());
    assert_eq!(
        texts(&found, 'x', |y| y > 9.0),
        [vec!["4000", "4000", "4000"], vec!["12000"]]
    );
    assert_eq!(texts(&found, 'x', |y| y < 0.0), [vec!["12000"]]);
    assert_eq!(texts(&found, 'y', |x| x < 0.0), [vec!["9000"]]);
    // The door in the side of the court, 5 to 6 in a wall from 3 to 9, has a chain along its wall.
    let court: Vec<&Run> = found
        .iter()
        .filter(|r| r.along == 'y' && r.texts.contains(&"1000".to_owned()))
        .collect();
    assert_eq!(court.len(), 1);
    assert_eq!(court[0].texts, ["2000", "1000", "3000"]);
    assert_eq!(unlocated(&h), []);
}

#[test]
fn a_pinwheel_is_located() {
    for turn in [0.0, 30.0] {
        let h = pinwheel(turned(turn));
        assert_eq!(unlocated(&h), [], "turned by {turn}");
        let found = runs(&h, &metric());
        let overalls: Vec<&str> = found
            .iter()
            .filter(|r| r.texts.len() == 1 && r.parent.is_none())
            .map(|r| r.texts[0].as_str())
            .collect();
        // 6 from west to east and 8 from south to north, on two sides each.
        for (overall, count) in [("6000", 2), ("8000", 2)] {
            let n = overalls.iter().filter(|t| **t == overall).count();
            assert_eq!(n, count, "{overall} in {overalls:?}");
        }
    }
}

/// "A house of trays and piers is dimensioned as fully as a house of walls."
#[test]
fn a_tray_on_piers_is_dimensioned() {
    let mut h = Fixture::empty(Frame::WORLD);
    let tray = block(&Frame::WORLD, [0.0, 0.0, -0.3], [9.0, 6.0, 0.0]);
    h.add(FLOOR, "floor", "floor", vec![(tray, CONCRETE)]);
    for (id, x) in [(31, 1.0), (32, 6.0)] {
        let pier = block(&Frame::WORLD, [x, 2.0, 0.0], [x + 0.4, 3.0, 2.7]);
        h.add(InstId(id), "column", "object", vec![(pier, BRICK)]);
    }
    let found = runs(&h, &metric());
    assert_eq!(texts(&found, 'x', |y| y < 0.0), [vec!["9000"]]);
    assert_eq!(texts(&found, 'y', |x| x < 0.0), [vec!["6000"]]);
    let inner = texts(&found, 'x', |y| (0.0..6.0).contains(&y));
    assert_eq!(inner, [vec!["1000", "400", "4600", "400", "2600"]]);
    let inner = texts(&found, 'y', |x| (0.0..9.0).contains(&x));
    assert_eq!(inner[0], ["2000", "1000", "3000"]);
    assert_eq!(unlocated(&h), []);
}

/// A round column has no face across an axis: it is located by how far it reaches.
#[test]
fn a_round_column_is_located_by_its_extent() {
    let mut h = two_windows(Frame::WORLD, 9.0, [1.0, 2.2, 4.5, 6.3]);
    let ring: Vec<(f64, f64)> = (0..24)
        .map(|i| {
            let (s, c) = (i as f64 * std::f64::consts::TAU / 24.0).sin_cos();
            (4.0 + 0.2 * c, 2.0 + 0.2 * s)
        })
        .collect();
    let column = Solid::prism_in(&Frame::WORLD, &path(&ring), 0.0, 2.7, None).expect("a column");
    h.add(InstId(31), "column", "object", vec![(column, BRICK)]);
    assert_eq!(unlocated(&h), []);
    let found = runs(&h, &metric());
    // From the inside of the west wall, 0.3, to 3.8, through 0.4, and on to 8.7.
    assert_eq!(
        texts(&found, 'x', |y| (0.0..4.0).contains(&y)),
        [vec!["3500", "400", "4500"]]
    );
}

/// Furniture is not structure: a table over or under the band, and the parts of a window, are no obstacles.
#[test]
fn only_what_stands_in_the_way_is_located() {
    let plain = runs(&home(0.0), &metric()).len();
    let mut h = home(0.0);
    let shelf = block(&Frame::WORLD, [2.0, 2.0, 1.1], [2.5, 2.5, 1.5]);
    h.add(InstId(31), "shelf", "object", vec![(shelf, TIMBER)]);
    let mullion = block(&Frame::WORLD, [2.9, 4.8, 0.9], [2.95, 4.9, 2.1]);
    h.add(InstId(32), "box", "object", vec![(mullion, TIMBER)]);
    h.insts.get_mut(&InstId(32)).expect("the part").parent = Some(NORTH_WINDOW);
    assert_eq!(runs(&h, &metric()).len(), plain);
    // The same shelf standing on the floor is one.
    let block31 = block(&Frame::WORLD, [2.0, 2.0, 0.0], [2.5, 2.5, 0.9]);
    h.add(InstId(33), "plinth", "object", vec![(block31, TIMBER)]);
    assert!(runs(&h, &metric()).len() > plain);
    assert_eq!(unlocated(&h), []);
}

/// A room with a wall across it at 45 degrees, which has a door.
fn oblique() -> Fixture {
    let mut h = two_windows(Frame::WORLD, 9.0, [1.0, 2.2, 4.5, 6.3]);
    let r = std::f64::consts::FRAC_1_SQRT_2;
    let own = Frame {
        origin: V3::new(4.0, 1.0, 0.0),
        x: V3::new(r, r, 0.0),
        y: V3::new(-r, r, 0.0),
        z: V3::Z,
    };
    let gross = block(&own, [0.0, 0.0, 0.0], [2.5, 0.1, 2.7]);
    let (net, _) = gross.subtract(&block(&own, [0.7, -0.1, 0.0], [1.6, 0.2, 2.1]));
    h.add(InstId(40), "wall", "wall", vec![(net, BRICK)]);
    h.uncut(gross);
    h.bodiless(InstId(41), "slanted_door", "door", "door");
    let face = Frame {
        origin: own.point(V3::new(0.7, 0.0, 0.0)),
        ..own
    };
    h.opening(InstId(41), InstId(40), face, 0.9, 0.1);
    h
}

/// "A wall oblique to both axes … is reported by name", and its door is on a chain along the wall.
#[test]
fn an_oblique_wall_is_reported_and_its_door_is_not() {
    let h = oblique();
    assert_eq!(unlocated(&h), [InstId(40)]);
    let found = runs(&h, &metric());
    let along: Vec<&Run> = found.iter().filter(|r| r.along == '/').collect();
    assert_eq!(along.len(), 1);
    assert_eq!(along[0].texts, ["700", "900", "900"]);
}

/// "To at most eight chains per axis": ten stubs at ten heights need ten.
#[test]
fn past_eight_chains_the_rest_is_reported() {
    let mut plan: Vec<(u128, [f64; 4])> = vec![
        (1, [0.0, 0.0, 30.0, 0.3]),
        (2, [29.7, 0.3, 30.0, 12.0]),
        (3, [0.0, 11.7, 29.7, 12.0]),
        (4, [0.0, 0.3, 0.3, 11.7]),
    ];
    for i in 0..10 {
        let (x, y) = (2.0 + 2.5 * i as f64, 1.0 + i as f64);
        plan.push((50 + i as u128, [x, y, x + 0.1, y + 0.9]));
    }
    let h = walls(Frame::WORLD, &plan, &[]);
    let found = runs(&h, &metric());
    let inside = |r: &&Run| r.along == 'x' && (0.0..12.0).contains(&r.at);
    assert_eq!(found.iter().filter(inside).count(), 8);
    let left = unlocated(&h);
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left.iter().all(|i| (50..60).contains(&i.0)));
}

/// "The ones that cross the most", and among equals the widest: one chain serves the row of three, one the fourth.
#[test]
fn a_chain_takes_as_many_as_it_can() {
    let plan = [
        (1, [0.0, 0.0, 12.0, 0.3]),
        (2, [11.7, 0.3, 12.0, 8.0]),
        (3, [0.0, 7.7, 11.7, 8.0]),
        (4, [0.0, 0.3, 0.3, 7.7]),
        (51, [2.0, 1.0, 2.1, 3.0]),
        (52, [4.0, 2.0, 4.1, 5.0]),
        (53, [6.0, 2.5, 6.1, 4.0]),
        (54, [9.0, 5.5, 9.1, 7.0]),
    ];
    let h = walls(Frame::WORLD, &plan, &[]);
    let found = runs(&h, &metric());
    let mut inside: Vec<&Run> = found
        .iter()
        .filter(|r| r.along == 'x' && (0.0..8.0).contains(&r.at))
        .collect();
    inside.sort_by(|a, b| a.at.total_cmp(&b.at));
    assert_eq!(inside.len(), 2);
    assert_eq!(
        inside[0].texts,
        ["1700", "100", "1900", "100", "1900", "100", "5600"]
    );
    assert!((2.5..3.0).contains(&inside[0].at), "where all three stand");
    assert_eq!(inside[1].texts, ["8700", "100", "2600"]);
    assert_eq!(unlocated(&h), []);
}

/// Two lines that cross do not run through each other's numbers. In a square room both numbers would stand in the middle.
#[test]
fn numbers_are_not_struck_through() {
    let mut cross = two_windows(Frame::WORLD, 9.0, [1.0, 2.2, 4.5, 6.3]);
    let post = block(&Frame::WORLD, [4.3, 1.8, 0.0], [4.7, 2.2, 2.7]);
    cross.add(InstId(31), "column", "object", vec![(post, BRICK)]);
    for h in [cross, home(0.0), u_plan(Frame::WORLD)] {
        for units in [metric(), imperial()] {
            let found = runs(&h, &units);
            for r in &found {
                for (ends, text) in r.stations.windows(2).zip(&r.texts) {
                    let middle = (ends[0] + ends[1]) / 2.0;
                    // Some 2 mm a character, at 1:48 or 1:50.
                    let half = text.len() as f64 * 0.7 * 0.05;
                    if ends[1] - ends[0] < 4.0 * half {
                        continue;
                    }
                    let struck = found.iter().find(|o| {
                        let (lo, hi) = (o.stations[0], *o.stations.last().expect("an end"));
                        o.along != r.along && (o.at - middle).abs() < half && lo < r.at && r.at < hi
                    });
                    assert!(struck.is_none(), "{text} by {struck:?}");
                }
            }
        }
    }
}

/// A hidden door, or one the view does not select, is neither dimensioned nor missed.
#[test]
fn what_is_not_drawn_is_not_dimensioned() {
    let mut h = home(0.0);
    let door: &mut DrawInst = h.insts.get_mut(&STUDY_DOOR).expect("the door");
    door.hidden = true;
    let found = runs(&h, &metric());
    assert!(texts(&found, 'y', |x| (0.0..8.0).contains(&x)).is_empty());
    assert_eq!(unlocated(&h), []);
}

/// A wall on another storey has nothing to do with this plan.
#[test]
fn a_door_of_another_storey_is_not_missed() {
    let mut h = home(0.0);
    let storeys = &mut h.insts.get_mut(&STUDY_DOOR).expect("the door").storeys;
    *storeys = [LOFT].into_iter().collect();
    assert_eq!(unlocated(&h), []);
}

/// The same model gives the same dimensions, and the order of the bodies does not matter to what is located.
#[test]
fn the_choice_is_deterministic() {
    let h = u_plan(turned(12.0));
    let def = h.plan_at(CUT);
    let first = made(&h, &def, &metric());
    assert_eq!(first, made(&h, &def, &metric()));
    let mut shuffled = h.clone();
    shuffled.bodies.reverse();
    shuffled.cell_materials.reverse();
    let texts = |h: &Fixture| -> BTreeSet<Vec<String>> {
        runs(h, &metric()).into_iter().map(|r| r.texts).collect()
    };
    assert_eq!(texts(&h), texts(&shuffled));
}

/// An empty plan has no dimensions and does not fail.
#[test]
fn an_empty_plan_has_none() {
    let mut h = Fixture::empty(Frame::WORLD);
    let ground = block(&Frame::WORLD, [0.0, 0.0, -1.0], [5.0, 5.0, 0.0]);
    h.add(GROUND, "terrain", "site", vec![(ground, EARTH)]);
    assert_eq!(made(&h, &h.plan_at(CUT), &metric()).0, Dims::default());
}

// ---- Other members ----

/// A plan with an extent of its own, a box of the frame.
fn cropped(h: &Fixture, lo: (f64, f64), hi: (f64, f64)) -> ViewDef {
    let ring = path(&[(lo.0, lo.1), (hi.0, lo.1), (hi.0, hi.1), (lo.0, hi.1)]);
    ViewDef {
        extent: Some(ring),
        ..h.plan_at(CUT)
    }
}

/// Only whole runs are drawn on a cropped plan, and what is outside it is not missed.
#[test]
fn a_cropped_plan_has_the_runs_that_are_whole_on_it() {
    let h = home(0.0);
    // The study and the partition with its door, and neither the front door nor the window.
    let def = cropped(&h, (4.5, 0.1), (9.0, 4.9));
    let (dims, before) = made(&h, &def, &metric());
    let found = runs_of(&h, &dims, before, 0.02);
    let texts: Vec<&Vec<String>> = found.iter().map(|r| &r.texts).collect();
    assert_eq!(texts, [&vec!["1700", "800", "1900"]]);
    assert_eq!(dims.unlocated, []);
    // The whole house and the site round it: all of it, as without an extent.
    let def = cropped(&h, (-5.0, -5.0), (15.0, 10.0));
    let (all, _) = made(&h, &def, &metric());
    assert_eq!(all, made(&h, &h.plan_at(CUT), &metric()).0);
}

/// When the run that located an opening is cut off, the opening is reported.
#[test]
fn an_opening_whose_run_is_cut_off_is_reported() {
    let h = home(0.0);
    // The front door with half of the south wall: neither the overall nor its openings are whole.
    let def = cropped(&h, (-1.0, -1.0), (4.0, 1.5));
    let (dims, _) = made(&h, &def, &metric());
    assert_eq!(dims.prims, []);
    assert_eq!(dims.unlocated, [FRONT]);
}

/// Parents are found again when what stood before them is gone.
#[test]
fn a_cropped_plan_keeps_its_parents() {
    let h = home(0.0);
    let def = cropped(&h, (-1.0, 4.9), (9.0, 6.0));
    let (dims, before) = made(&h, &def, &metric());
    let found = runs_of(&h, &dims, before, 0.02);
    assert_eq!(found.len(), 2);
    let (parts, overall) = match found[0].texts.len() {
        1 => (&found[1], &found[0]),
        _ => (&found[0], &found[1]),
    };
    assert_eq!(overall.texts, ["8000"]);
    assert_eq!(parts.texts, ["2000", "1800", "4200"]);
    assert_eq!(parts.parent, Some(overall.first));
}

/// A run of glazing is one member however many mullions and panes it is of, and it encloses like a wall.
#[test]
fn a_glazing_run_is_one_member() {
    let mut h = walls(
        Frame::WORLD,
        &[
            (2, [7.7, 0.0, 8.0, 5.0]),
            (3, [0.3, 4.7, 7.7, 5.0]),
            (4, [0.0, 0.0, 0.3, 5.0]),
        ],
        &[],
    );
    // Posts of 50 mm every 1.85 m between the two side walls, with panes set back between them.
    let mut cells = Vec::new();
    for i in 0..=4 {
        let x = 0.3 + (7.4 - 0.05) * i as f64 / 4.0;
        cells.push(block(&Frame::WORLD, [x, 0.1, 0.0], [x + 0.05, 0.2, 2.7]));
        if i < 4 {
            let next = 0.3 + (7.4 - 0.05) * (i + 1) as f64 / 4.0;
            let pane = block(&Frame::WORLD, [x + 0.05, 0.14, 0.0], [next, 0.16, 2.7]);
            cells.push(pane);
        }
    }
    let run = Solid {
        cells: cells.into_iter().flat_map(|s| s.cells).collect(),
    };
    h.add(InstId(30), "glazing", "glazing", vec![(run, GLASS)]);
    let found = runs(&h, &metric());
    // The side walls stand 0.1 in front of it: three faces to the south, and no post among them.
    assert_eq!(
        texts(&found, 'x', |y| y < 0.0),
        [vec!["300", "7400", "300"], vec!["8000"]]
    );
    // Across it one chain, from its inside face to that of the north wall.
    let inner = texts(&found, 'y', |x| (0.0..8.0).contains(&x));
    assert_eq!(inner, [vec!["4500"]]);
    assert_eq!(unlocated(&h), []);
}

/// A low wall is under the cut and on the plan; one over the cut is not.
#[test]
fn low_walls_are_located_and_high_ones_are_not() {
    let low = |lo: f64, hi: f64| {
        let mut h = two_windows(Frame::WORLD, 9.0, [1.0, 2.2, 4.5, 6.3]);
        let wall = block(&Frame::WORLD, [3.0, 1.0, lo], [3.1, 3.0, hi]);
        h.add(InstId(30), "wall", "wall", vec![(wall, BRICK)]);
        let found = runs(&h, &metric());
        assert_eq!(unlocated(&h), []);
        texts(&found, 'x', |y| (0.0..4.0).contains(&y))
            .into_iter()
            .map(|r| r.join(" "))
            .collect::<Vec<_>>()
    };
    assert_eq!(low(0.0, 0.9), ["2700 100 5600"]);
    assert_eq!(low(2.2, 2.7), Vec::<String>::new());
}

/// A bow of short facets is one face, from where it begins to where it ends, with no dimension to a facet.
#[test]
fn a_curved_front_is_one_face() {
    let mut h = walls(
        Frame::WORLD,
        &[
            (2, [7.7, 0.0, 8.0, 5.0]),
            (3, [0.3, 4.7, 7.7, 5.0]),
            (4, [0.0, 0.0, 0.3, 5.0]),
        ],
        &[],
    );
    // An arc of 60 degrees from (0.3, 0) to (7.7, 0), bulging 7.4 / 2 * tan(15 deg) = 0.99 to the south, 0.3 thick.
    let (n, half) = (12, 30f64.to_radians());
    let r = 3.7 / half.sin();
    let centre = r * half.cos();
    let on = |r: f64, i: usize| {
        let a = -half + 2.0 * half * i as f64 / n as f64;
        (4.0 + r * a.sin(), centre - r * a.cos())
    };
    let mut cells = Vec::new();
    for i in 0..n {
        let ring = [on(r, i), on(r, i + 1), on(r - 0.3, i + 1), on(r - 0.3, i)];
        let facet = Solid::prism_in(&Frame::WORLD, &path(&ring), 0.0, 2.7, None);
        cells.extend(facet.expect("a facet").cells);
    }
    h.add(InstId(30), "wall", "wall", vec![(Solid { cells }, BRICK)]);
    let found = runs(&h, &metric());
    let south = texts(&found, 'x', |y| y < -1.0);
    assert_eq!(south.last().expect("an overall"), &["8000"]);
    assert_eq!(south.len(), 2);
    assert_eq!(south[0], ["300", "7400", "300"]);
}

/// The dimensions of a plan are of its own units, whatever the document's are.
#[test]
fn a_plan_in_metres_prints_metres() {
    let h = home(0.0);
    let metres = UnitPolicy {
        primary: LengthFormat {
            metric_m: true,
            ..MM
        },
        ..metric()
    };
    let found = runs(&h, &metres);
    let south = texts(&found, 'x', |y| y < 0.0);
    assert_eq!(south, [vec!["1.000", "0.900", "6.100"], vec!["8.000"]]);
}

/// Eighths of an inch close as sixteenths do: 8 m is 2519.7 of them, and 1 m, 0.9 m and 6.1 m are 315.0, 283.5 and 1921.3.
#[test]
fn coarser_fractions_close_too() {
    let h = home(0.0);
    let eighths = UnitPolicy {
        primary: LengthFormat {
            inch_den: 8,
            ..SIXTEENTHS
        },
        ..imperial()
    };
    let found = runs(&h, &eighths);
    let south: Vec<&Run> = found
        .iter()
        .filter(|r| r.along == 'x' && r.at < 0.0)
        .collect();
    let parts = south
        .iter()
        .find(|r| r.texts.len() == 3)
        .expect("the parts");
    let overall = south
        .iter()
        .find(|r| r.texts.len() == 1)
        .expect("the overall");
    // 283.46 rounds down to 283, so they sum to 2519 and a wall takes one more: the last, which went down furthest.
    assert_eq!(parts.quanta, [315, 283, 1922]);
    assert_eq!(overall.quanta, [2520]);
}
