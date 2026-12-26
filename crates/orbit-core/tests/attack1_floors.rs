//! Adversarial tests of the floors track: level plans, rooms, free edges, slabs, site masses, columns, beams and
//! chimneys. Every expected value is worked out here from the numbers of the case, never from the code under test.

mod plan_support;
mod structure_util;

use std::time::Instant;

use orbit_core::ids::InstId;
use orbit_core::kernel::Region2;
use orbit_core::kinds::plan::{
    room_at, rooms, Boundary, FloorOnLevel, FloorOutline, LevelSolved, MemberOpening, Obstacle,
    RoomInput, SeedIn,
};
use orbit_core::kinds::{PlanMember, Rooms};
use orbit_core::num::V2;
use orbit_core::value::Path2;
use plan_support as ps;
use plan_support::{Turn, WallSpec, GROUND, LOFT, TURNS};

fn v(x: f64, y: f64) -> V2 {
    V2::new(x, y)
}

fn area(p: &Path2) -> f64 {
    Region2::from_path(p).expect("an outline is a region").area()
}

fn floor_area(s: &LevelSolved, floor: u128) -> f64 {
    ps::parts(s, floor).iter().map(|p| area(p)).sum()
}

fn room_input<'a>(
    level: InstId,
    elevation: f64,
    members: &'a [PlanMember],
    openings: &'a [MemberOpening],
    obstacles: &'a [Obstacle],
    boundaries: &'a [Boundary],
) -> RoomInput<'a> {
    RoomInput {
        level,
        elevation,
        storeys: &[0.0, 2.7],
        members,
        openings,
        obstacles,
        boundaries,
    }
}

fn whole_rooms(r: &Rooms) -> Vec<f64> {
    r.pieces
        .iter()
        .filter(|p| p.leak.is_none())
        .map(|p| area(&p.outline))
        .collect()
}

// ---- 4.7 rule 4 and 5: `at` on the lowest floor ----

/// Rule 4: on the lowest level the region is what the OUTER faces enclose, so a point under a wall is in the region. Rule 5:
/// "An automatic floor with an `at` takes the one region that contains that point."
#[test]
fn an_at_under_a_wall_of_the_lowest_floor_is_in_its_region() {
    for t in TURNS {
        let m = ps::members(&[ps::shell(1, 0.0, 0.0, 8.0, 6.0)], &t);
        // 100 mm in from the outer face of the west wall, which is 200 mm thick: under the wall.
        // And where an author puts the origin of a slab: on the corner of the walls' centre lines.
        for at in [(0.1, 3.0), (0.1, 0.1)] {
            let s = ps::on_ground(&m, &[], &[ps::auto_at(10, 0.0, at, &t)]);
            assert_eq!(s.problems, [], "{}, at {at:?}", t.name);
            let slab = ps::parts(&s, 10);
            assert_eq!(slab.len(), 1, "{}", t.name);
            assert!((area(&slab[0]) - 48.0).abs() < 1e-3, "{}", t.name);
        }
    }
}

/// The same on an upper floor. Rule 3: a partition with no top is covered, "the floor runs over it", so the region the floor
/// takes contains the partition's footprint, and a point there is in it (rule 5).
#[test]
fn an_at_over_a_covered_partition_is_in_its_region() {
    for t in TURNS {
        let walls = [ps::shell(1, 0.0, 0.0, 8.0, 6.0).top(5.4), ps::wall(2, &[(4.0, 0.2), (4.0, 5.8)])];
        let m = ps::members(&walls, &t);
        let beside = ps::on_loft(&m, &[], &[ps::auto_at(10, 2.7, (2.0, 3.0), &t)]);
        assert_eq!(beside.problems, [], "{}", t.name);
        assert!((floor_area(&beside, 10) - 7.6 * 5.6).abs() < 1e-3, "{}", t.name);
        let over = ps::on_loft(&m, &[], &[ps::auto_at(10, 2.7, (4.0, 3.0), &t)]);
        assert_eq!(over.problems, [], "{}", t.name);
        assert!((floor_area(&over, 10) - 7.6 * 5.6).abs() < 1e-3, "{}", t.name);
    }
}

/// And on the lowest floor under a partition, which stands on the slab like every other wall.
#[test]
fn an_at_under_a_partition_of_the_lowest_floor_is_in_its_region() {
    for t in TURNS {
        let walls = [ps::shell(1, 0.0, 0.0, 8.0, 6.0), ps::wall(2, &[(4.0, 0.2), (4.0, 5.8)])];
        let m = ps::members(&walls, &t);
        let s = ps::on_ground(&m, &[], &[ps::auto_at(10, 0.0, (4.0, 3.0), &t)]);
        assert_eq!(s.problems, [], "{}", t.name);
        assert!((floor_area(&s, 10) - 48.0).abs() < 1e-3, "{}", t.name);
    }
}

/// A sunken room in the middle of a hall, on the lowest level: its walls state their tops, so they divide the slab (the
/// engineer's own rule), and each floor says which region it takes. The hall's slab may not cover the pit.
#[test]
fn a_floor_round_another_on_the_lowest_level_does_not_take_it() {
    for t in TURNS {
        let hall = ps::shell(1, 0.0, 0.0, 10.0, 8.0).top(3.0);
        let pit = ps::shell(2, 4.0, 3.0, 2.0, 2.0).top(3.0);
        let m = ps::members(&[hall, pit], &t);
        let floors = [
            ps::auto_at(10, 0.0, (1.0, 1.0), &t),
            FloorOnLevel {
                top: -0.3,
                ..ps::auto_at(11, 0.0, (5.0, 4.0), &t)
            },
        ];
        let s = ps::on_ground(&m, &[], &floors);
        assert_eq!(s.problems, [], "{}", t.name);
        let (main, low) = (floor_area(&s, 10), floor_area(&s, 11));
        // The pit is 2 by 2 m to its outer faces and 1.6 by 1.6 m inside them. Whoever gets the wall between, the hall
        // has none of what is inside it, and the pit has all of that.
        assert!(main <= 80.0 - 1.6 * 1.6 + 1e-3, "{}: hall {main}", t.name);
        assert!(main >= 80.0 - 4.0 - 1e-3, "{}: hall {main}", t.name);
        assert!(low >= 1.6 * 1.6 - 1e-3, "{}: pit {low}", t.name);
        assert!((main + low - 80.0).abs() < 1e-3, "{}: {main} + {low}", t.name);
    }
}

// ---- 4.7 rules 1 to 3 on shapes that are not rectangles ----

fn regular(n: usize, r: f64) -> Vec<(f64, f64)> {
    (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            (r * a.cos(), r * a.sin())
        })
        .collect()
}

/// The area of a regular polygon with `n` sides and circumradius `r`.
fn regular_area(n: usize, r: f64) -> f64 {
    0.5 * n as f64 * r * r * (std::f64::consts::TAU / n as f64).sin()
}

/// A closed wall along a regular polygon, its outside on the path: the lowest floor is the polygon, an upper one the
/// polygon drawn in by the thickness, which is a regular polygon whose inradius is that much less.
#[test]
fn a_ring_of_walls_on_a_regular_polygon() {
    for t in TURNS {
        for n in [3usize, 5, 6, 8, 12] {
            for thickness in [0.05, 0.2, 0.6] {
                let r = 5.0;
                let w = ps::ring(1, &regular(n, r)).thick(thickness).top(3.6);
                let m = ps::members(&[w], &t);
                let down = ps::on_ground(&m, &[], &[ps::auto(10, 0.0)]);
                assert_eq!(down.problems, [], "{} n={n}", t.name);
                let got = floor_area(&down, 10);
                assert!(
                    (got - regular_area(n, r)).abs() < 1e-3,
                    "{} n={n} t={thickness}: slab {got} and not {}",
                    t.name,
                    regular_area(n, r)
                );
                let up = ps::on_loft(&m, &[], &[ps::auto(10, 2.7)]);
                assert_eq!(up.problems, [], "{} n={n}", t.name);
                let inradius = r * (std::f64::consts::PI / n as f64).cos() - thickness;
                let inner_r = inradius / (std::f64::consts::PI / n as f64).cos();
                let got = floor_area(&up, 10);
                assert!(
                    (got - regular_area(n, inner_r)).abs() < 1e-3,
                    "{} n={n} t={thickness}: deck {got} and not {}",
                    t.name,
                    regular_area(n, inner_r)
                );
                assert_eq!(ps::parts(&up, 10).len(), 1);
                assert_eq!(ps::parts(&up, 10)[0].pts.len(), n, "{} n={n}", t.name);
                assert_eq!(up.plan.regions.len(), 1);
                assert_eq!(up.plan.regions[0].bounded_by.len(), n, "{} n={n}", t.name);
            }
        }
    }
}

/// Walls at the catalogue's limits of thickness (8.2: 50 mm to 1.5 m), separate and meeting at their centre lines.
#[test]
fn four_separate_walls_at_the_limits_of_thickness() {
    for t in TURNS {
        for th in [0.05, 1.5] {
            let h = th / 2.0;
            let four = [
                ps::wall(1, &[(0.0, 0.0), (8.0, 0.0)]),
                ps::wall(2, &[(8.0, 0.0), (8.0, 6.0)]),
                ps::wall(3, &[(8.0, 6.0), (0.0, 6.0)]),
                ps::wall(4, &[(0.0, 6.0), (0.0, 0.0)]),
            ]
            .map(|w| w.thick(th).top(3.6));
            let m = ps::members(&four, &t);
            let up = ps::on_loft(&m, &[], &[ps::auto(10, 2.7)]);
            assert_eq!(up.problems, [], "{} {th}", t.name);
            let want = (8.0 - 2.0 * h) * (6.0 - 2.0 * h);
            let got = floor_area(&up, 10);
            assert!((got - want).abs() < 1e-3, "{} {th}: {got} and not {want}", t.name);
            let down = ps::on_ground(&m, &[], &[ps::auto(10, 0.0)]);
            assert_eq!(down.problems, [], "{} {th}", t.name);
            let want = (8.0 + 2.0 * h) * (6.0 + 2.0 * h);
            let got = floor_area(&down, 10);
            assert!((got - want).abs() < 1e-3, "{} {th}: {got} and not {want}", t.name);
        }
    }
}

// ---- Cost ----

/// A storey of `n` by `n` rooms, 4 m each way: a shell and partitions, each its own wall from face to face.
fn storey(n: usize, top: Option<f64>, t: &Turn) -> Vec<PlanMember> {
    let size = 4.0 * n as f64;
    let mut walls: Vec<WallSpec> = vec![WallSpec {
        top,
        ..ps::shell(1, 0.0, 0.0, size, size)
    }];
    let mut inst = 2;
    for i in 1..n {
        let at = 4.0 * i as f64;
        for j in 0..n {
            let (lo, hi) = (4.0 * j as f64, 4.0 * (j + 1) as f64);
            // Between the faces of what they meet: the shell is 200 mm inside its path, partitions 100 mm each side.
            // Those along y run from crossing to crossing; those along x stand between their faces.
            let (from, to) = (
                if j == 0 { 0.2 } else { lo },
                if j == n - 1 { size - 0.2 } else { hi },
            );
            let lo = if j == 0 { 0.2 } else { lo + 0.1 };
            let hi = if j == n - 1 { size - 0.2 } else { hi - 0.1 };
            walls.push(WallSpec {
                top,
                ..ps::wall(inst, &[(at, from), (at, to)])
            });
            walls.push(WallSpec {
                top,
                ..ps::wall(inst + 1, &[(lo, at), (hi, at)])
            });
            inst += 2;
        }
    }
    ps::members(&walls, t)
}

/// The plan of a storey is asked for again after every edit, so its cost has to stay near quadratic in the number of walls.
/// Every wall here states its top (a `defaults` block that gives walls a height does that), so every room is a region of
/// its own. A storey of 12 by 12 rooms has 4.3 times the walls of one of 6 by 6: 19 times the work if quadratic, 82 times if
/// cubic. The bound is one and a half times the square.
#[test]
fn the_cost_of_a_storey_grows_no_faster_than_the_square_of_its_walls() {
    let t = TURNS[2];
    let time = |n: usize, runs: usize| {
        let m = storey(n, Some(3.6), &t);
        let mut best = f64::INFINITY;
        for _ in 0..runs {
            let start = Instant::now();
            let up = ps::on_loft(&m, &[], &[ps::auto(10, 2.7)]);
            best = best.min(start.elapsed().as_secs_f64());
            assert_eq!(up.problems, []);
            let size = 4.0 * n as f64;
            assert!(floor_area(&up, 10) > 0.85 * size * size && floor_area(&up, 10) < size * size);
            assert_eq!(ps::parts(&up, 10).len(), n * n);
        }
        (m.len(), best)
    };
    let (small, quick) = time(6, 3);
    let (large, slow) = time(12, 1);
    let walls = large as f64 / small as f64;
    eprintln!("{small} walls {quick:.3}s, {large} walls {slow:.3}s: {:.1} times", slow / quick);
    assert!(
        slow / quick < 1.5 * walls * walls,
        "{small} walls took {quick:.3}s and {large} walls {slow:.3}s: {:.0} times the time for {walls:.1} times the walls",
        slow / quick
    );
}

#[test]
#[ignore = "a measurement: run with --release --ignored --nocapture"]
fn the_cost_of_a_storey_of_many_rooms() {
    let t = TURNS[2];
    for top in [Some(3.6), None] {
        for n in [4usize, 6, 8, 12, 16] {
            let m = storey(n, top, &t);
            let start = Instant::now();
            let up = ps::on_loft(&m, &[], &[ps::auto(10, 2.7)]);
            let took_up = start.elapsed().as_secs_f64();
            let start = Instant::now();
            let down = ps::on_ground(&m, &[], &[ps::auto(10, 0.0)]);
            let took_down = start.elapsed().as_secs_f64();
            let start = Instant::now();
            let r = rooms(&room_input(GROUND, 0.0, &m, &[], &[], &[]));
            let took_rooms = start.elapsed().as_secs_f64();
            eprintln!(
                "tops {top:?}, n={n}: {} walls, deck {took_up:.2}s, slab {took_down:.2}s, rooms {took_rooms:.2}s",
                m.len()
            );
            assert_eq!(up.problems, []);
            assert_eq!(down.problems, []);
            assert_eq!(whole_rooms(&r).len(), n * n, "n={n}");
        }
    }
}

// ---- Against a picture: what a flood over a grid of the same walls finds ----

/// Walls that run along the axes, drawn on the grid that their own faces make: every square of it is wholly in a wall or
/// wholly out of it, so the areas are exact.
struct Raster {
    xs: Vec<f64>,
    ys: Vec<f64>,
    /// bit 0: a wall that bounds; bit 1: a wall that a floor may run over
    cells: Vec<u8>,
}

impl Raster {
    fn new(rings: &[(Vec<V2>, u8)], (min, max): (V2, V2)) -> Raster {
        let mut xs = vec![min.x, max.x];
        let mut ys = vec![min.y, max.y];
        for p in rings.iter().flat_map(|(r, _)| r) {
            xs.push(p.x);
            ys.push(p.y);
        }
        for c in [&mut xs, &mut ys] {
            c.sort_by(f64::total_cmp);
            c.dedup_by(|b, a| *b - *a < 1e-9);
        }
        let (w, h) = (xs.len() - 1, ys.len() - 1);
        let mut cells = vec![0u8; w * h];
        for (ring, bit) in rings {
            let lo = ring.iter().fold(v(f64::INFINITY, f64::INFINITY), |m, p| v(m.x.min(p.x), m.y.min(p.y)));
            let hi = ring.iter().fold(v(f64::NEG_INFINITY, f64::NEG_INFINITY), |m, p| v(m.x.max(p.x), m.y.max(p.y)));
            for j in 0..h {
                for i in 0..w {
                    let c = v((xs[i] + xs[i + 1]) / 2.0, (ys[j] + ys[j + 1]) / 2.0);
                    if c.x > lo.x && c.x < hi.x && c.y > lo.y && c.y < hi.y {
                        cells[j * w + i] |= bit;
                    }
                }
            }
        }
        Raster { xs, ys, cells }
    }

    fn w(&self) -> usize {
        self.xs.len() - 1
    }

    fn size(&self, k: usize) -> f64 {
        let (i, j) = (k % self.w(), k / self.w());
        (self.xs[i + 1] - self.xs[i]) * (self.ys[j + 1] - self.ys[j])
    }

    /// What hangs together with a square, through squares that have no bit of `barrier`.
    fn flood(&self, from: Vec<usize>, barrier: u8, seen: &mut [bool]) -> Vec<usize> {
        let (w, h) = (self.w(), self.ys.len() - 1);
        let mut found = Vec::new();
        let mut open = from;
        while let Some(k) = open.pop() {
            if seen[k] || self.cells[k] & barrier != 0 {
                continue;
            }
            seen[k] = true;
            found.push(k);
            let (i, j) = (k % w, k / w);
            if i > 0 {
                open.push(k - 1);
            }
            if i + 1 < w {
                open.push(k + 1);
            }
            if j > 0 {
                open.push(k - w);
            }
            if j + 1 < h {
                open.push(k + w);
            }
        }
        found
    }

    /// The squares the border reaches without entering one that has a bit of `barrier`.
    fn outside(&self, barrier: u8) -> Vec<bool> {
        let (w, h) = (self.w(), self.ys.len() - 1);
        let border = (0..w * h).filter(|k| {
            let (i, j) = (k % w, k / w);
            i == 0 || j == 0 || i == w - 1 || j == h - 1
        });
        let mut seen = vec![false; w * h];
        self.flood(border.collect(), barrier, &mut seen);
        seen
    }

    fn area(&self, of: impl Fn(usize) -> bool) -> f64 {
        (0..self.cells.len()).filter(|k| of(*k)).map(|k| self.size(k)).sum()
    }

    /// The areas of the enclosed places: free squares the border does not reach, by what hangs together.
    fn places(&self, barrier: u8) -> Vec<f64> {
        let mut seen = self.outside(barrier);
        let mut found = Vec::new();
        for start in 0..self.cells.len() {
            let place = self.flood(vec![start], barrier, &mut seen);
            if !place.is_empty() {
                found.push(place.iter().map(|k| self.size(*k)).sum());
            }
        }
        found
    }
}

/// The strips of walls as they were written, each with a bit.
fn strips(walls: &[WallSpec], bit: impl Fn(usize) -> u8) -> Vec<(Vec<V2>, u8)> {
    let members = ps::members(walls, &TURNS[0]);
    let each = members.iter().enumerate();
    each.flat_map(|(i, m)| m.segs.iter().map(move |s| (s.strip.clone(), i)))
        .map(|(r, i)| (r, bit(i)))
        .collect()
}

/// A generator of numbers that is the same on every run.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u64) as usize]
    }
}

/// A building on a grid of unequal cells: some cells are rooms, and a wall of its own stands on every grid edge between a
/// room and the outside, and on most edges between two rooms. Every wall runs half its thickness past its two ends, so that
/// corners are whole without any drawing on. `inner` says what the walls between two rooms are.
struct Polyomino {
    walls: Vec<WallSpec>,
    /// which walls stand between two rooms
    between: Vec<bool>,
    /// which walls stand in the open, with the outside on both sides
    loose: Vec<bool>,
    /// which walls stop short
    short: Vec<bool>,
    bounds: (V2, V2),
}

fn polyomino(dice: &mut Dice, mixed: bool) -> Polyomino {
    building(dice, mixed, false)
}

/// With `stubs`, a wall also starts at a corner of the grid and stops short on some of the edges that have none: in a
/// room it is one that the floor runs over, and in the open it is a garden wall, which bounds nothing.
fn building(dice: &mut Dice, mixed: bool, stubs: bool) -> Polyomino {
    let n = 2 + dice.below(3) as usize;
    let mut xs = vec![0.0];
    let mut ys = vec![0.0];
    for _ in 0..n {
        xs.push(xs.last().unwrap() + dice.pick(&[2.0, 2.5, 3.1, 4.0, 5.3]));
        ys.push(ys.last().unwrap() + dice.pick(&[2.0, 2.7, 3.3, 4.0, 4.9]));
    }
    // Grow the building from one cell.
    let mut room = vec![vec![false; n]; n];
    room[dice.below(n as u64) as usize][dice.below(n as u64) as usize] = true;
    let want = 1 + dice.below((n * n) as u64) as usize;
    let mut have = 1;
    let mut tries = 0;
    while have < want && tries < 400 {
        tries += 1;
        let (i, j) = (dice.below(n as u64) as usize, dice.below(n as u64) as usize);
        let beside = (i > 0 && room[i - 1][j])
            || (i + 1 < n && room[i + 1][j])
            || (j > 0 && room[i][j - 1])
            || (j + 1 < n && room[i][j + 1]);
        if !room[i][j] && beside {
            room[i][j] = true;
            have += 1;
        }
    }
    let is = |i: isize, j: isize| {
        i >= 0 && j >= 0 && (i as usize) < n && (j as usize) < n && room[i as usize][j as usize]
    };
    // A cell that is no room and that the outside does not reach is a court. With nothing stated, enclosed ground lies
    // on both sides of the walls round it, and the floor runs over them (rule 3).
    let mut open = vec![vec![false; n]; n];
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..n {
            for j in 0..n {
                let edge = i == 0 || j == 0 || i == n - 1 || j == n - 1;
                let beside = (i > 0 && open[i - 1][j])
                    || (i + 1 < n && open[i + 1][j])
                    || (j > 0 && open[i][j - 1])
                    || (j + 1 < n && open[i][j + 1]);
                if !room[i][j] && !open[i][j] && (edge || beside) {
                    open[i][j] = true;
                    changed = true;
                }
            }
        }
    }
    let within = |i: isize, j: isize| {
        i >= 0 && j >= 0 && (i as usize) < n && (j as usize) < n && !open[i as usize][j as usize]
    };
    let mut walls = Vec::new();
    let mut between = Vec::new();
    let mut loose = Vec::new();
    let mut short = Vec::new();
    let mut inst = 1u128;
    // `part` of the edge from `a`: 1 for a wall, less for a stub, which ends square.
    let mut add = |a: (f64, f64), b: (f64, f64), inner: bool, part: f64, dice: &mut Dice| {
        // The outer walls are all as thick, and no wall between rooms is thicker, or a stub of one would stand out
        // past another and be a case of its own.
        let th = if inner || mixed || part < 1.0 { dice.pick(&[0.1, 0.2, 0.3, 0.44]) } else { 0.44 };
        let h = th / 2.0;
        let step = |d: f64| if d > 0.0 { 1.0 } else { 0.0 };
        let (dx, dy) = (step(b.0 - a.0), step(b.1 - a.1));
        let b = if part < 1.0 {
            (a.0 + (b.0 - a.0) * part, a.1 + (b.1 - a.1) * part)
        } else {
            (b.0 + dx * h, b.1 + dy * h)
        };
        let a = (a.0 - dx * h, a.1 - dy * h);
        walls.push(ps::wall(inst, &[a, b]).thick(th));
        between.push(inner);
        loose.push(part < 1.0 && !inner);
        short.push(part < 1.0);
        inst += 1;
    };
    for i in 0..=n {
        for j in 0..n {
            // The edge along y at xs[i], between the cells (i-1, j) and (i, j).
            let (l, r) = (is(i as isize - 1, j as isize), is(i as isize, j as isize));
            let inner = within(i as isize - 1, j as isize) && within(i as isize, j as isize);
            let outer = !within(i as isize - 1, j as isize) && !within(i as isize, j as isize);
            if l != r || (l && r && dice.chance(75)) {
                add((xs[i], ys[j]), (xs[i], ys[j + 1]), inner, 1.0, dice);
            } else if stubs && (inner || outer) && dice.chance(40) {
                add((xs[i], ys[j]), (xs[i], ys[j + 1]), inner, dice.pick(&[0.3, 0.45, 0.6]), dice);
            }
        }
    }
    for j in 0..=n {
        for i in 0..n {
            let (l, r) = (is(i as isize, j as isize - 1), is(i as isize, j as isize));
            let inner = within(i as isize, j as isize - 1) && within(i as isize, j as isize);
            let outer = !within(i as isize, j as isize - 1) && !within(i as isize, j as isize);
            if l != r || (l && r && dice.chance(75)) {
                add((xs[i], ys[j]), (xs[i + 1], ys[j]), inner, 1.0, dice);
            } else if stubs && (inner || outer) && dice.chance(40) {
                add((xs[i], ys[j]), (xs[i + 1], ys[j]), inner, dice.pick(&[0.3, 0.45, 0.6]), dice);
            }
        }
    }
    let far = v(*xs.last().unwrap() + 1.0, *ys.last().unwrap() + 1.0);
    Polyomino {
        walls,
        between,
        loose,
        short,
        bounds: (v(-1.0, -1.0), far),
    }
}

/// What rounding to the lattice may cost a floor.
const EXACT: f64 = 2e-3;

/// Upper floors between walls that all state their tops (4.7 rules 1 to 3 and 5): the one automatic floor takes every
/// enclosed place, each to the faces of its walls; and the rooms of the storey are those places (13.6).
#[test]
fn floors_and_rooms_of_random_buildings_match_a_picture_of_them() {
    let mut dice = Dice(20261225);
    for case in 0..150 {
        let b = polyomino(&mut dice, true);
        let walls: Vec<WallSpec> = b.walls.iter().map(|w| w.clone().top(5.4)).collect();
        let picture = Raster::new(&strips(&walls, |_| 1), b.bounds);
        let mut want = picture.places(1);
        want.sort_by(f64::total_cmp);
        let t = TURNS[case % TURNS.len()];
        let m = ps::members(&walls, &t);

        let up = ps::on_loft(&m, &[], &[ps::auto(10, 2.7)]);
        assert_eq!(up.problems, [], "case {case}, {}", t.name);
        let mut got: Vec<f64> = ps::parts(&up, 10).iter().map(|p| area(p)).collect();
        got.sort_by(f64::total_cmp);
        assert_eq!(got.len(), want.len(), "case {case}, {}: {got:?} and not {want:?}", t.name);
        for (g, w) in got.iter().zip(&want) {
            assert!((g - w).abs() < EXACT, "case {case}, {}: {got:?} and not {want:?}", t.name);
        }
        assert_eq!(up.plan.regions.len(), want.len(), "case {case}");

        // The order in which the members come says nothing.
        let mut back = m.clone();
        back.reverse();
        let again = ps::on_loft(&back, &[], &[ps::auto(10, 2.7)]);
        let mut other: Vec<f64> = ps::parts(&again, 10).iter().map(|p| area(p)).collect();
        other.sort_by(f64::total_cmp);
        assert_eq!(other.len(), got.len(), "case {case}, {}: members in reverse", t.name);
        for (g, w) in other.iter().zip(&got) {
            assert!((g - w).abs() < 1e-6, "case {case}, {}: members in reverse {other:?} and not {got:?}", t.name);
        }
        let turned = rooms(&room_input(LOFT, 2.7, &back, &[], &[], &[]));
        let mut other = whole_rooms(&turned);
        other.sort_by(f64::total_cmp);
        for (g, w) in other.iter().zip(&got) {
            assert!((g - w).abs() < 1e-6, "case {case}, {}: rooms, members in reverse {other:?} and not {got:?}", t.name);
        }

        let r = rooms(&room_input(LOFT, 2.7, &m, &[], &[], &[]));
        let mut got = whole_rooms(&r);
        got.sort_by(f64::total_cmp);
        assert_eq!(got.len(), want.len(), "case {case}, {}: rooms {got:?} and not {want:?}", t.name);
        for (g, w) in got.iter().zip(&want) {
            assert!((g - w).abs() < EXACT, "case {case}, {}: rooms {got:?} and not {want:?}", t.name);
        }
    }
}

/// The same buildings with nothing stated: the outer walls bound an upper floor and the walls between rooms are covered
/// (rule 3), so the floor is one piece to the inside faces of the outer walls; and the lowest floor runs out to their
/// outer faces (rule 4).
#[test]
fn automatic_floors_of_random_buildings_match_a_picture_of_them() {
    let mut dice = Dice(4711);
    for case in 0..150 {
        let b = polyomino(&mut dice, false);
        let picture = Raster::new(&strips(&b.walls, |i| if b.between[i] { 2 } else { 1 }), b.bounds);
        // Between the outer walls: what the border does not reach when only they stand, less the walls themselves.
        let reached = picture.outside(1);
        let deck = picture.area(|k| !reached[k] && picture.cells[k] & 1 == 0);
        let slab = picture.area(|k| !reached[k]);
        let t = TURNS[case % TURNS.len()];
        let m = ps::members(&b.walls, &t);

        let up = ps::on_loft(&m, &[], &[ps::auto(10, 2.7)]);
        assert_eq!(up.problems, [], "case {case}, {}", t.name);
        let got = floor_area(&up, 10);
        assert!(
            (got - deck).abs() < EXACT,
            "case {case}, {}: the deck is {got} and the picture {deck}",
            t.name
        );
        let covered: Vec<InstId> = up.plan.interior.iter().map(|(i, _)| *i).collect();
        for (w, inner) in b.walls.iter().zip(&b.between) {
            assert_eq!(
                covered.contains(&InstId(w.inst)),
                *inner,
                "case {case}, {}: whether the floor runs over wall {} from {:?} to {:?}, {} thick",
                t.name,
                w.inst,
                w.pts[0],
                w.pts[1],
                w.thickness
            );
        }

        let mut back = m.clone();
        back.reverse();
        let again = ps::on_loft(&back, &[], &[ps::auto(10, 2.7)]);
        assert!((floor_area(&again, 10) - got).abs() < 1e-6, "case {case}, {}: members in reverse", t.name);
        let mut other: Vec<InstId> = again.plan.interior.iter().map(|(i, _)| *i).collect();
        let mut first = covered.clone();
        other.sort();
        other.dedup();
        first.sort();
        first.dedup();
        assert_eq!(other, first, "case {case}, {}: members in reverse", t.name);
        let again = ps::on_ground(&back, &[], &[ps::auto(10, 0.0)]);
        assert!((floor_area(&again, 10) - slab).abs() < EXACT, "case {case}, {}: the slab, members in reverse", t.name);

        let down = ps::on_ground(&m, &[], &[ps::auto(10, 0.0)]);
        assert_eq!(down.problems, [], "case {case}, {}", t.name);
        let got = floor_area(&down, 10);
        assert!(
            (got - slab).abs() < EXACT,
            "case {case}, {}: the slab is {got} and the picture {slab}",
            t.name
        );
    }
}

/// The lowest floor of the same buildings on uneven ground: some of the outer walls come up from a metre below. The slab
/// is everything the walls enclose together, out to the outer faces of those that stand on the level, less those that come
/// from below, against which it fits (rules 1, 3 and 4, place by place).
fn on_uneven_ground(seed: u64, cases: usize) {
    let mut dice = Dice(seed);
    for case in 0..cases {
        let mut b = polyomino(&mut dice, false);
        let mut from_below = vec![false; b.walls.len()];
        for (i, w) in b.walls.iter_mut().enumerate() {
            if !b.between[i] && dice.chance(40) {
                from_below[i] = true;
                *w = WallSpec { top: dice.pick(&[None, Some(2.4)]), ..w.clone().base(-1.0) };
            }
        }
        let bit = |i: usize| if from_below[i] { 5 } else if b.between[i] { 2 } else { 1 };
        let picture = Raster::new(&strips(&b.walls, bit), b.bounds);
        let reached = picture.outside(1);
        let slab = picture.area(|k| !reached[k] && picture.cells[k] & 4 == 0);
        let t = TURNS[case % TURNS.len()];
        let m = ps::members(&b.walls, &t);
        let down = ps::on_ground(&m, &[], &[ps::auto(10, 0.0)]);
        assert_eq!(down.problems, [], "seed {seed}, case {case}, {}", t.name);
        let got = floor_area(&down, 10);
        assert!((got - slab).abs() < EXACT, "seed {seed}, case {case}, {}: the slab is {got} and the picture {slab}", t.name);
    }
}

#[test]
fn the_lowest_floor_of_random_buildings_on_uneven_ground_matches_a_picture_of_them() {
    on_uneven_ground(903, 150);
}

#[test]
#[ignore = "a sweep of a minute"]
fn the_lowest_floor_on_uneven_ground_sweep() {
    for seed in 1..40 {
        on_uneven_ground(seed, 250);
    }
}

/// Rule 5: two floors, each with an `at` in another room of a house whose walls say no top. Neither is refused, they share
/// nothing, and what the one leaves the other has: together they are the slab that one floor alone would be.
fn two_floors_share_a_house(seed: u64, cases: usize) -> usize {
    let mut dice = Dice(seed);
    let mut tried = 0;
    for case in 0..cases {
        let b = polyomino(&mut dice, false);
        let picture = Raster::new(&strips(&b.walls, |_| 1), b.bounds);
        let reached = picture.outside(1);
        let slab = picture.area(|k| !reached[k]);
        let mut seen = reached.clone();
        let rooms: Vec<Vec<usize>> = (0..picture.cells.len())
            .map(|k| picture.flood(vec![k], 1, &mut seen))
            .filter(|r| !r.is_empty())
            .collect();
        if rooms.len() < 2 {
            continue;
        }
        tried += 1;
        let first = dice.below(rooms.len() as u64) as usize;
        let second = (first + 1 + dice.below(rooms.len() as u64 - 1) as usize) % rooms.len();
        let mut point = |r: &[usize]| {
            let k = dice.pick(r);
            let (i, j) = (k % picture.w(), k / picture.w());
            ((picture.xs[i] + picture.xs[i + 1]) / 2.0, (picture.ys[j] + picture.ys[j + 1]) / 2.0)
        };
        let ats = [point(&rooms[first]), point(&rooms[second])];
        let t = TURNS[case % TURNS.len()];
        let m = ps::members(&b.walls, &t);
        let floors = [ps::auto_at(10, 0.0, ats[0], &t), ps::auto_at(11, -0.15, ats[1], &t)];
        let got = ps::on_ground(&m, &[], &floors);
        assert_eq!(got.problems, [], "seed {seed}, case {case}, {}", t.name);
        let of = |f: u128| -> Region2 {
            let each = ps::parts(&got, f);
            let pieces = each.iter().flat_map(|p| Region2::from_path(p).unwrap().pieces);
            Region2 { pieces: pieces.collect() }
        };
        let (main, low) = (of(10), of(11));
        assert!(main.contains(t.of(v(ats[0].0, ats[0].1))), "seed {seed}, case {case}, {}", t.name);
        assert!(low.contains(t.of(v(ats[1].0, ats[1].1))), "seed {seed}, case {case}, {}", t.name);
        assert!(main.intersect(&low).area() < EXACT, "seed {seed}, case {case}, {}: they overlap", t.name);
        let sum = main.area() + low.area();
        assert!((sum - slab).abs() < EXACT, "seed {seed}, case {case}, {}: {sum} and not {slab}", t.name);
    }
    tried
}

#[test]
fn two_floors_with_an_at_each_share_a_random_building() {
    assert!(two_floors_share_a_house(77, 150) > 60);
}

#[test]
#[ignore = "a sweep of a minute"]
fn two_floors_with_an_at_each_sweep() {
    for seed in 1..40 {
        two_floors_share_a_house(seed, 250);
    }
}

/// The same with walls that stop short: in a room the floor above runs over them, and the slab under them is the room's;
/// in the open they are garden walls, with the outside on both sides, which bound no floor and have no slab under them
/// ("not what of them runs on elsewhere").
#[test]
fn stubs_and_garden_walls_of_random_buildings() {
    let mut dice = Dice(1225);
    let (mut garden, mut inside) = (0, 0);
    for case in 0..150 {
        let b = building(&mut dice, false, true);
        let bit = |i: usize| if b.loose[i] { 4 } else if b.between[i] { 2 } else { 1 };
        let picture = Raster::new(&strips(&b.walls, bit), b.bounds);
        let reached = picture.outside(1);
        let deck = picture.area(|k| !reached[k] && picture.cells[k] & 1 == 0);
        let slab = picture.area(|k| !reached[k]);
        let t = TURNS[case % TURNS.len()];
        let m = ps::members(&b.walls, &t);

        let up = ps::on_loft(&m, &[], &[ps::auto(10, 2.7)]);
        assert_eq!(up.problems, [], "case {case}, {}", t.name);
        let got = floor_area(&up, 10);
        assert!((got - deck).abs() < EXACT, "case {case}, {}: the deck is {got} and the picture {deck}", t.name);
        let covered: Vec<InstId> = up.plan.interior.iter().map(|(i, _)| *i).collect();
        for (i, w) in b.walls.iter().enumerate() {
            assert_eq!(
                covered.contains(&InstId(w.inst)),
                b.between[i],
                "case {case}, {}: whether the floor runs over wall {} from {:?} to {:?}, {} thick, loose {}",
                t.name,
                w.inst,
                w.pts[0],
                w.pts[1],
                w.thickness,
                b.loose[i]
            );
        }

        let down = ps::on_ground(&m, &[], &[ps::auto(10, 0.0)]);
        assert_eq!(down.problems, [], "case {case}, {}", t.name);
        let got = floor_area(&down, 10);
        assert!((got - slab).abs() < EXACT, "case {case}, {}: the slab is {got} and the picture {slab}", t.name);

        garden += b.loose.iter().filter(|l| **l).count();
        inside += b.short.iter().zip(&b.between).filter(|(s, inner)| **s && **inner).count();

        // The rooms of the storey: stubs divide nothing, so they are the places between the walls that are whole.
        let whole = Raster::new(&strips(&b.walls, |_| 1), b.bounds);
        let mut want = whole.places(1);
        want.sort_by(f64::total_cmp);
        let r = rooms(&room_input(GROUND, 0.0, &m, &[], &[], &[]));
        let mut got = whole_rooms(&r);
        got.sort_by(f64::total_cmp);
        assert_eq!(got.len(), want.len(), "case {case}, {}: rooms {got:?} and not {want:?}", t.name);
        for (g, w) in got.iter().zip(&want) {
            assert!((g - w).abs() < EXACT, "case {case}, {}: rooms {got:?} and not {want:?}", t.name);
        }
    }
    assert!(garden > 100 && inside > 20, "{garden} garden walls and {inside} stubs in rooms were tried");
}

// ---- A mass in the ring of walls ----

/// The three walls of a house, with no top, whose east side is closed by a mass that encloses: a stone core 400 mm thick.
fn walls_and_core(base: f64, t: &Turn) -> Vec<PlanMember> {
    let mut m = ps::members(&[ps::wall(1, &[(8.0, 0.0), (0.0, 0.0), (0.0, 6.0), (8.0, 6.0)])], t);
    m.push(ps::mass(2, &[(8.0, -0.1), (8.4, -0.1), (8.4, 6.1), (8.0, 6.1)], base, 3.0, t));
    m
}

/// Rule 3: "every mass bounds the floor: the floor fits against its face." The floor above fits between the inside faces
/// of the walls and the face of the mass, wherever the mass begins.
#[test]
fn a_floor_above_fits_against_a_mass_that_closes_the_ring() {
    for t in TURNS {
        for base in [0.0, -0.5] {
            let up = ps::on_loft(&walls_and_core(base, &t), &[], &[ps::auto(10, 2.7)]);
            assert_eq!(up.problems, [], "{}, base {base}", t.name);
            assert!((floor_area(&up, 10) - 7.9 * 5.8).abs() < 1e-3, "{}, base {base}: {}", t.name, floor_area(&up, 10));
        }
    }
}

/// Rule 4: the slab on grade runs under the walls that stand on it, out to their outer faces: 8.1 m by 6.2 m up to the
/// face of the mass, and 0.4 m more if it runs under the mass too. A mass that stands on the level and one that comes up
/// from 500 mm below it (a core on its own footing) close the house alike.
#[test]
fn the_slab_on_grade_of_a_house_that_a_mass_closes() {
    for t in TURNS {
        for base in [0.0, -0.5] {
            let down = ps::on_ground(&walls_and_core(base, &t), &[], &[ps::auto(10, 0.0)]);
            let got = floor_area(&down, 10);
            let against = (got - 8.1 * 6.2).abs() < 1e-3;
            let under = (got - 8.5 * 6.2).abs() < 1e-3;
            assert!(
                down.problems.is_empty() && (against || (under && base == 0.0)),
                "{}, the mass from {base}: the slab is {got} m2 in {} parts, and not {}; problems {:?}",
                t.name,
                ps::parts(&down, 10).len(),
                8.1 * 6.2,
                down.problems
            );
        }
    }
}

/// The same mass inside the house, away from the walls: the slab fits round it, or runs under it if it stands on the level.
#[test]
fn the_slab_on_grade_round_a_mass_in_the_room() {
    for t in TURNS {
        for base in [0.0, -0.5] {
            let mut m = ps::members(&[ps::shell(1, 0.0, 0.0, 8.0, 6.0)], &t);
            m.push(ps::mass(2, &[(3.0, 2.0), (4.0, 2.0), (4.0, 3.5), (3.0, 3.5)], base, 3.0, &t));
            let down = ps::on_ground(&m, &[], &[ps::auto(10, 0.0)]);
            assert_eq!(down.problems, [], "{}, base {base}", t.name);
            let got = floor_area(&down, 10);
            let round = (got - (48.0 - 1.5)).abs() < 1e-3;
            let under = (got - 48.0).abs() < 1e-3;
            assert!(round || (under && base == 0.0), "{}, the mass from {base}: the slab is {got}", t.name);
        }
    }
}

// ---- A wall from below, somewhere on the level ----

/// A house of four walls on the lowest level, and 5 m away in the garden a retaining wall that begins a metre lower. The
/// garden wall has nothing to do with the house, whose slab is its footprint, 8 m by 6 m, as it is without it.
#[test]
fn a_garden_wall_from_below_does_not_take_the_slab_from_the_house() {
    for t in TURNS {
        let house = ps::shell(1, 0.0, 0.0, 8.0, 6.0);
        for (name, garden) in [
            ("a retaining wall to 0.5 m", ps::wall(2, &[(13.0, 0.0), (13.0, 6.0)]).base(-1.0).top(0.5)),
            ("a wall with no top", ps::wall(2, &[(13.0, 0.0), (13.0, 6.0)]).base(-1.0)),
        ] {
            let alone = ps::on_ground(&ps::members(&[house.clone()], &t), &[], &[ps::auto(10, 0.0)]);
            assert_eq!(alone.problems, [], "{}", t.name);
            assert!((floor_area(&alone, 10) - 48.0).abs() < 1e-3, "{}", t.name);
            let m = ps::members(&[house.clone(), garden], &t);
            let got = ps::on_ground(&m, &[], &[ps::auto(10, 0.0)]);
            assert!(
                got.problems.is_empty() && (floor_area(&got, 10) - 48.0).abs() < 1e-3,
                "{}, {name}: the slab is {} m2; problems {:?}",
                t.name,
                floor_area(&got, 10),
                got.problems
            );
        }
    }
}

// ---- Input that is far away, or no number ----

fn far(by: V2) -> Turn {
    Turn {
        name: "far",
        by: 0.3,
        to: by,
    }
}

/// A solver is total: a house that somebody typed ten kilometres away, or at the very edge of the world (5.1: 8,192 m),
/// gets an answer or a complaint, never a panic. Inside the world the answer is the usual one.
#[test]
fn a_house_far_from_the_origin() {
    for (to, inside) in [
        (v(8000.0, -8000.0), true),
        (v(8188.0, 8188.0), false),
        (v(10_000.0, 0.0), false),
        (v(1.0e7, 1.0e7), false),
        (v(1.0e12, -1.0e12), false),
    ] {
        let t = far(to);
        let m = ps::members(&[ps::shell(1, 0.0, 0.0, 8.0, 6.0).top(3.6), ps::wall(2, &[(4.0, 0.2), (4.0, 5.8)])], &t);
        let run = std::panic::catch_unwind(|| {
            let up = ps::on_loft(&m, &[], &[ps::auto(10, 2.7)]);
            let down = ps::on_ground(&m, &[], &[ps::auto(10, 0.0)]);
            let r = rooms(&room_input(GROUND, 0.0, &m, &[], &[], &[]));
            let seed = room_at(&room_input(GROUND, 0.0, &m, &[], &[], &[]), &r, t.of(v(1.0, 1.0)));
            (up, down, r, seed)
        });
        let Ok((up, down, r, seed)) = run else {
            panic!("the plan of a house at {to:?} panics");
        };
        if inside {
            assert_eq!(up.problems, [], "{to:?}");
            assert!((floor_area(&up, 10) - 7.6 * 5.6).abs() < 1e-2, "{to:?}");
            assert!((floor_area(&down, 10) - 48.0).abs() < 1e-2, "{to:?}");
            assert_eq!(whole_rooms(&r).len(), 2, "{to:?}");
            assert!(matches!(seed, SeedIn::Room(_)), "{to:?}: {seed:?}");
        }
    }
}

#[test]
fn numbers_that_are_none() {
    let t = TURNS[0];
    let m = ps::members(&[ps::shell(1, 0.0, 0.0, 8.0, 6.0).top(3.6)], &t);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let run = std::panic::catch_unwind(|| {
            let at = FloorOnLevel {
                outline: FloorOutline::Auto { at: Some(v(bad, 1.0)) },
                ..ps::auto(10, 2.7)
            };
            let _ = ps::on_loft(&m, &[], &[at]);
            let r = rooms(&room_input(GROUND, 0.0, &m, &[], &[], &[]));
            let _ = room_at(&room_input(GROUND, 0.0, &m, &[], &[], &[]), &r, v(bad, bad));
            let mut broken = m.clone();
            broken[0].segs[1].strip[2] = v(bad, 3.0);
            let _ = ps::on_loft(&broken, &[], &[ps::auto(10, 2.7)]);
            let _ = ps::on_ground(&broken, &[], &[ps::auto(10, 0.0)]);
            let _ = rooms(&room_input(GROUND, 0.0, &broken, &[], &[], &[]));
            let mut broken = m.clone();
            broken[0].segs[1].b = v(bad, bad);
            let _ = ps::on_loft(&broken, &[], &[ps::auto(10, 2.7)]);
            let hole = MemberOpening { member: InstId(1), seg: 0, from: bad, to: 2.0, bottom: 0.0, top: None };
            let _ = ps::on_loft(&m, &[hole], &[ps::auto(10, 2.7)]);
            let _ = rooms(&room_input(GROUND, 0.0, &m, &[hole], &[], &[]));
        });
        assert!(run.is_ok(), "{bad} makes the plan solver panic");
    }
}

// ---- Rooms (4.7, 13.6) ----

fn block(inst: u128, x: f64, y: f64, w: f64, d: f64, heights: (f64, f64), t: &Turn) -> Obstacle {
    Obstacle {
        inst: InstId(inst),
        plan: Region2::from_path(&ps::rect(x, y, w, d, t)).unwrap(),
        base: heights.0,
        top: heights.1,
    }
}

fn line(inst: u128, pts: &[(f64, f64)], closed: bool, t: &Turn) -> Boundary {
    Boundary {
        inst: InstId(inst),
        path: Path2 {
            closed,
            ..ps::path(pts, t)
        },
    }
}

fn house() -> WallSpec {
    ps::shell(1, 0.0, 0.0, 8.0, 6.0).top(3.6)
}

/// "An obstacle's footprint is never part of a room, so a chimney breast is not counted in the room's area." A column in
/// the middle is a hole in the outline, a breast against the wall a notch; what does not pass through the band from 100 mm
/// to 1 m is no obstacle.
#[test]
fn obstacles_in_a_room() {
    for t in TURNS {
        let m = ps::members(&[house()], &t);
        let whole = 7.6 * 5.6;
        for (obstacles, want, holes) in [
            (vec![block(5, 3.0, 2.0, 0.3, 0.3, (0.0, 2.7), &t)], whole - 0.09, 1),
            (vec![block(5, 3.0, 0.2, 1.2, 0.6, (0.0, 2.7), &t)], whole - 0.72, 0),
            // Into the wall by 100 mm: only what stands in the room counts.
            (vec![block(5, 3.0, 0.1, 1.2, 0.7, (0.0, 2.7), &t)], whole - 0.72, 0),
            // A shelf over the band, a plinth under it, and a box that only touches it from below.
            (vec![block(5, 3.0, 2.0, 1.0, 1.0, (1.0, 2.0), &t)], whole, 0),
            (vec![block(5, 3.0, 2.0, 1.0, 1.0, (0.0, 0.1), &t)], whole, 0),
            // A table top 50 mm into the band is in the way; so is a hood that comes down to 0.9 m.
            (vec![block(5, 3.0, 2.0, 1.0, 1.0, (0.0, 0.15), &t)], whole - 1.0, 1),
            (vec![block(5, 3.0, 2.0, 1.0, 1.0, (0.9, 2.0), &t)], whole - 1.0, 1),
            // Two that overlap are one hole.
            (
                vec![
                    block(5, 3.0, 2.0, 1.0, 1.0, (0.0, 2.7), &t),
                    block(6, 3.5, 2.5, 1.0, 1.0, (0.0, 2.7), &t),
                ],
                whole - 1.75,
                1,
            ),
        ] {
            let input = room_input(GROUND, 0.0, &m, &[], &obstacles, &[]);
            let r = rooms(&input);
            assert_eq!(r.pieces.len(), 1, "{}: {want}", t.name);
            let room = &r.pieces[0];
            assert_eq!(room.leak, None);
            assert!((area(&room.outline) - want).abs() < 1e-3, "{}: {} and not {want}", t.name, area(&room.outline));
            assert_eq!(room.outline.holes.len(), holes, "{}: {want}", t.name);
            if want < whole {
                assert!(room.bounded_by.contains(&InstId(5)), "{}: {:?}", t.name, room.bounded_by);
                assert_eq!(room_at(&input, &r, t.of(v(3.1, 2.1 - 1.7 * (holes == 0) as u8 as f64))), SeedIn::Wall(InstId(5)), "{}", t.name);
            } else {
                assert_eq!(room.bounded_by, [InstId(1)]);
                assert_eq!(room_at(&input, &r, t.of(v(3.5, 2.5))), SeedIn::Room(0));
            }
        }
    }
}

/// An obstacle as wide as the room divides it.
#[test]
fn an_obstacle_from_wall_to_wall_makes_two_rooms() {
    for t in TURNS {
        let m = ps::members(&[house()], &t);
        let core = [block(5, 3.0, 0.2, 1.0, 5.6, (0.0, 9.0), &t)];
        let r = rooms(&room_input(GROUND, 0.0, &m, &[], &core, &[]));
        let mut got = whole_rooms(&r);
        got.sort_by(f64::total_cmp);
        assert_eq!(got.len(), 2, "{}", t.name);
        assert!((got[0] - 2.8 * 5.6).abs() < 1e-3 && (got[1] - 3.8 * 5.6).abs() < 1e-3, "{}: {got:?}", t.name);
    }
}

/// "`boundary` blocks (a line or path, no solid), which close an open plan where the author wants two rooms."
#[test]
fn boundaries_of_every_shape() {
    for t in TURNS {
        let m = ps::members(&[house()], &t);
        let sorted = |b: &[Boundary]| {
            let r = rooms(&room_input(GROUND, 0.0, &m, &[], &[], b));
            let mut got = whole_rooms(&r);
            got.sort_by(f64::total_cmp);
            (got, r)
        };
        // A closed line in the middle of the room: the island and what is round it.
        let (got, r) = sorted(&[line(20, &[(3.0, 2.0), (5.0, 2.0), (5.0, 4.0), (3.0, 4.0)], true, &t)]);
        assert_eq!(got.len(), 2, "{}: an island: {got:?}", t.name);
        assert!((got[0] - 4.0).abs() < 1e-3 && (got[1] - (7.6 * 5.6 - 4.0)).abs() < 1e-3, "{}: {got:?}", t.name);
        let ring = r.pieces.iter().find(|p| area(&p.outline) > 10.0).unwrap();
        assert_eq!(ring.outline.holes.len(), 1, "{}", t.name);
        assert_eq!(ring.bounded_by, [InstId(1), InstId(20)], "{}", t.name);

        // From face to face, obliquely.
        let (got, _) = sorted(&[line(20, &[(2.0, 0.2), (6.0, 5.8)], false, &t)]);
        assert_eq!(got.len(), 2, "{}: oblique: {got:?}", t.name);
        assert!((got[0] + got[1] - 7.6 * 5.6).abs() < 1e-3 && (got[0] - got[1]).abs() < 1e-3, "{}: {got:?}", t.name);

        // One that stops 9 mm short of a face reaches it, as the end of a wall would (T_SNAP); 30 mm short it does not,
        // and the room is one.
        let (got, _) = sorted(&[line(20, &[(4.0, 0.2), (4.0, 5.791)], false, &t)]);
        assert_eq!(got.len(), 2, "{}: 9 mm short: {got:?}", t.name);
        let (got, _) = sorted(&[line(20, &[(4.0, 0.2), (4.0, 5.77)], false, &t)]);
        assert_eq!(got.len(), 1, "{}: 30 mm short: {got:?}", t.name);
        assert!((got[0] - 7.6 * 5.6).abs() < 1e-3, "{}: {got:?}", t.name);

        // Two that cross make four rooms.
        let cross = [
            line(20, &[(4.0, 0.2), (4.0, 5.8)], false, &t),
            line(21, &[(0.2, 3.0), (7.8, 3.0)], false, &t),
        ];
        let (got, _) = sorted(&cross);
        assert_eq!(got.len(), 4, "{}: a cross: {got:?}", t.name);
        for g in &got {
            assert!((g - 3.8 * 2.8).abs() < 1e-3, "{}: {got:?}", t.name);
        }

        // A line in the middle that reaches nothing closes nothing.
        let (got, _) = sorted(&[line(20, &[(2.0, 3.0), (6.0, 3.0)], false, &t)]);
        assert_eq!(got.len(), 1, "{}: loose: {got:?}", t.name);
        assert!((got[0] - 7.6 * 5.6).abs() < 1e-3, "{}: {got:?}", t.name);

        // An L from one wall to its neighbour cuts a corner off.
        let (got, _) = sorted(&[line(20, &[(0.2, 2.0), (3.0, 2.0), (3.0, 0.2)], false, &t)]);
        assert_eq!(got.len(), 2, "{}: an L: {got:?}", t.name);
        assert!((got[0] - 2.8 * 1.8).abs() < 1e-3, "{}: {got:?}", t.name);
    }
}

/// A court open on one side, 4 m wide: nothing narrower closes it, and the gap is the open side, between the two ends.
#[test]
fn an_open_court_leaks_through_its_open_side() {
    for t in TURNS {
        // Centre lines; 200 mm thick. The arms end at y = 5.
        let court = ps::wall(1, &[(0.0, 5.0), (0.0, 0.0), (4.0, 0.0), (4.0, 5.0)]).top(3.0);
        let m = ps::members(&[court], &t);
        let input = room_input(GROUND, 0.0, &m, &[], &[], &[]);
        let r = rooms(&input);
        assert_eq!(whole_rooms(&r), Vec::<f64>::new(), "{}", t.name);
        let SeedIn::Outside(Some((a, b))) = room_at(&input, &r, t.of(v(2.0, 1.0))) else {
            panic!("{}: {:?}", t.name, room_at(&input, &r, t.of(v(2.0, 1.0))));
        };
        let (a, b) = (t.back(a), t.back(b));
        let (a, b) = if a.x < b.x { (a, b) } else { (b, a) };
        // Between the inner corners of the two ends, 3.8 m apart.
        assert!(((b - a).length() - 3.8).abs() < 1e-3, "{}: {a:?} {b:?}", t.name);
        assert!((a - v(0.1, 5.0)).length() < 1e-3 && (b - v(3.9, 5.0)).length() < 1e-3, "{}: {a:?} {b:?}", t.name);
        // It is wider than 3 m, so the court is not listed as a place that leaks; closed to 2 m it is.
        assert_eq!(r.pieces.len(), 0, "{}", t.name);
        let stub = ps::wall(2, &[(4.0, 5.0), (2.1, 5.0)]).top(3.0);
        let m = ps::members(&[ps::wall(1, &[(0.0, 5.0), (0.0, 0.0), (4.0, 0.0), (4.0, 5.0)]).top(3.0), stub], &t);
        let r = rooms(&room_input(GROUND, 0.0, &m, &[], &[], &[]));
        assert_eq!(r.pieces.len(), 1, "{}", t.name);
        let (a, b) = r.pieces[0].leak.expect("a leak");
        let (a, b) = (t.back(a), t.back(b));
        // The way across is 2 m, from the corner of the arm to the end of the stub, which is 200 mm wide: to one of its
        // corners it is 2.5 mm more.
        assert!(((b - a).length() - 2.0).abs() < 3e-3, "{}: {a:?} {b:?}", t.name);
    }
}

/// 13.6: "A seed outside is `E-SPACE-OPEN`, with the gap the shortest path from the seed to the border first crosses."
/// Two rooms in a row: the east one is open to the garden by 2 m in the east wall, and the west one to the east one by
/// 0.8 m in the partition. From the east room the way out is the 2 m in the east wall, 0.8 m away from a seed at (7, 3);
/// closing the 0.8 m behind it would close nothing. From the west room the way out goes through the 0.8 m first.
#[test]
fn the_leak_of_a_room_is_on_its_way_out() {
    for t in TURNS {
        let m = ps::members(&[house(), ps::wall(2, &[(5.0, 0.2), (5.0, 5.8)])], &t);
        let o = [
            MemberOpening { member: InstId(2), seg: 0, from: 2.0, to: 2.8, bottom: 0.0, top: None },
            MemberOpening { member: InstId(1), seg: 1, from: 2.0, to: 4.0, bottom: 0.0, top: None },
        ];
        let input = room_input(GROUND, 0.0, &m, &o, &[], &[]);
        let r = rooms(&input);
        assert_eq!(whole_rooms(&r), Vec::<f64>::new(), "{}", t.name);
        for (seed, want, x) in [((7.0, 3.0), 2.0, 7.9), ((6.0, 1.0), 2.0, 7.9), ((2.0, 3.0), 0.8, 5.0), ((1.0, 5.0), 0.8, 5.0)] {
            let SeedIn::Outside(Some((a, b))) = room_at(&input, &r, t.of(v(seed.0, seed.1))) else {
                panic!("{}: {seed:?} is in {:?}", t.name, room_at(&input, &r, t.of(v(seed.0, seed.1))));
            };
            let (a, b) = (t.back(a), t.back(b));
            assert!(
                ((b - a).length() - want).abs() < 1e-3 && ((a.x + b.x) / 2.0 - x).abs() < 0.11,
                "{}: from {seed:?} the gap is {a:?} to {b:?}, {} m, and not the {want} m at x = {x}",
                t.name,
                (b - a).length()
            );
        }
    }
}

/// One room with two ways out: 0.9 m in the west wall and 3.5 m in the east wall. The shortest path from a seed 1 m from
/// the east wall to the border goes out through the east wall, and from one 1 m from the west wall through the west.
#[test]
fn of_two_leaks_the_one_on_the_shortest_way_out_is_named() {
    for t in TURNS {
        let m = ps::members(&[house()], &t);
        let o = [
            MemberOpening { member: InstId(1), seg: 3, from: 2.5, to: 3.4, bottom: 0.0, top: None },
            MemberOpening { member: InstId(1), seg: 1, from: 1.0, to: 4.5, bottom: 0.0, top: None },
        ];
        let input = room_input(GROUND, 0.0, &m, &o, &[], &[]);
        let r = rooms(&input);
        for (seed, want, x) in [((6.9, 3.0), 3.5, 7.9), ((1.1, 3.0), 0.9, 0.1)] {
            let SeedIn::Outside(Some((a, b))) = room_at(&input, &r, t.of(v(seed.0, seed.1))) else {
                panic!("{}: {seed:?} is in {:?}", t.name, room_at(&input, &r, t.of(v(seed.0, seed.1))));
            };
            let (a, b) = (t.back(a), t.back(b));
            assert!(
                ((b - a).length() - want).abs() < 1e-3 && ((a.x + b.x) / 2.0 - x).abs() < 0.11,
                "{}: from {seed:?} the gap is {a:?} to {b:?}, {} m, and not the {want} m at x = {x}",
                t.name,
                (b - a).length()
            );
        }
    }
}

/// 13.6 step 2: "the rectangle of an `opening` that reaches within 100 mm of the floor is put back". On an upper level and
/// on one below the datum the band moves with the floor.
#[test]
fn openings_and_levels_off_the_datum() {
    for t in TURNS {
        for elevation in [-4.2, 0.0, 2.7, 31.0] {
            let shell = ps::shell(1, 0.0, 0.0, 8.0, 6.0).base(elevation).top(elevation + 3.0);
            let part = ps::wall(2, &[(5.0, 0.2), (5.0, 5.8)]).base(elevation).top(elevation + 3.0);
            let m = ps::members(&[shell, part], &t);
            let count = |bottom: f64, top: Option<f64>| {
                let o = [MemberOpening { member: InstId(2), seg: 0, from: 2.0, to: 2.9, bottom: elevation + bottom, top: top.map(|t| elevation + t) }];
                let input = RoomInput {
                    level: LOFT,
                    elevation,
                    storeys: &[0.0, 2.7],
                    members: &m,
                    openings: &o,
                    obstacles: &[],
                    boundaries: &[],
                };
                whole_rooms(&rooms(&input)).len()
            };
            assert_eq!(count(0.0, None), 1, "{} at {elevation}: to the floor", t.name);
            assert_eq!(count(0.0, Some(2.1)), 1, "{} at {elevation}: a doorway", t.name);
            assert_eq!(count(0.1, Some(2.1)), 1, "{} at {elevation}: a step of 100 mm", t.name);
            assert_eq!(count(0.11, Some(2.1)), 2, "{} at {elevation}: a step of 110 mm", t.name);
            assert_eq!(count(0.9, Some(2.1)), 2, "{} at {elevation}: a hatch", t.name);
            assert_eq!(count(-1.0, Some(0.05)), 2, "{} at {elevation}: a slot under the band", t.name);
        }
    }
}

// ---- Covers (4.5) ----

mod covers {
    use super::structure_util as su;
    use orbit_core::ids::InstId;
    use orbit_core::kernel::Cell;
    use orbit_core::kinds::structure::{automatic_top, level_top, Column, Cover, Meets, Section};
    use orbit_core::num::{Frame, Plane, V3};
    use orbit_core::units::UnitSystem;

    /// A slab 10 m square, its underside at 3.0 m and its top at 3.3 m, with a splay along its +x edge: from 300 mm in,
    /// the underside rises at 45 degrees to the edge. Its sides are upright. `splay_first` is the order of its planes.
    fn splayed(f: &Frame, splay_first: bool) -> Cell {
        let through = |p: V3, n: V3| Plane::through(f.point(p), f.vector(n) / n.length());
        let sides = [
            through(V3::new(5.0, 0.0, 0.0), V3::X),
            through(V3::new(-5.0, 0.0, 0.0), -V3::X),
            through(V3::new(0.0, 5.0, 0.0), V3::Y),
            through(V3::new(0.0, -5.0, 0.0), -V3::Y),
            through(V3::new(0.0, 0.0, 3.3), V3::Z),
        ];
        let bottom = through(V3::new(0.0, 0.0, 3.0), -V3::Z);
        let splay = through(V3::new(4.7, 0.0, 3.0), V3::new(1.0, 0.0, -1.0));
        let mut planes = sides.to_vec();
        planes.extend(if splay_first { [splay, bottom] } else { [bottom, splay] });
        Cell::from_planes(&planes).expect("a cell")
    }

    /// The underside of a cell is the highest of its down-facing planes at each point. Over a column 7 m from the splay it
    /// is level at 3.0 m, so the column rises to it (rule 2) and a block `under` it has a level top, whatever the order in
    /// which the cell lists its planes.
    #[test]
    fn the_underside_of_a_cell_with_a_splayed_edge_does_not_depend_on_the_order_of_its_planes() {
        for f in su::poses() {
            for splay_first in [false, true] {
                let cell = splayed(&f, splay_first);
                su::close(cell.volume(), 100.0 * 0.3 - 10.0 * 0.5 * 0.3 * 0.3);
                let cover = Cover::of_cells(InstId(10), &[cell]);
                let column = Column {
                    inst: InstId(1),
                    frame: su::moved(&f, -3.0, 1.0),
                    section: Section::Rect(0.3, 0.3),
                    base: 0.0,
                    top: None,
                };
                let plan = column.outline().unwrap();
                let h = cover.underside(&plan).unwrap().expect("the slab is over the column");
                let top = automatic_top(&plan, 0.0, &[cover.clone()], 2.7).unwrap();
                let level = level_top(&plan, &cover);
                // A cupboard 2 m high under the slab ends a metre below it.
                let low = cover.meets(&plan, 0.0, 2.0).unwrap();
                let got = format!("splay first {splay_first}: underside {h:?}, automatic top {top:?}, `under` {level:?}, a 2 m block {low:?}");
                assert!(h.whole && (h.high - 3.0).abs() < 1e-6 && (h.low - 3.0).abs() < 1e-6, "{got}");
                assert!(top.under == Some(InstId(10)) && (top.z - 3.0).abs() < 1e-6, "{got}");
                assert!(matches!(level, Ok(z) if (z - 3.0).abs() < 1e-6), "{got}");
                assert_eq!(low, Meets::Clear, "{got}");
                let raised = column.raise(&[cover], UnitSystem::Metric).unwrap();
                su::close(su::volume(&raised.cells), 0.09 * 3.0);
            }
        }
    }

    /// 6.6 gives a roof's cover as the regions under each of its parts, which overlap where a wing runs into the main roof;
    /// "what is under the cover is under any of them", so the order of the regions says nothing. Over a crossing 6 m by
    /// 8 m: the main roof, plate at 5.4 m and ridge along x, and a wing, plate at 2.4 m and ridge along y, both at 0.7 to 1.
    /// A post on the upper floor (2.7 m), 300 mm from the wing's plate line, stands under the main roof at 8.095 to 8.2 m.
    #[test]
    fn the_underside_of_a_roof_of_two_parts_does_not_depend_on_their_order() {
        use orbit_core::kernel::ConvexRegion;
        let shaft = [
            Plane { n: V3::X, d: 3.0 },
            Plane { n: -V3::X, d: 3.0 },
            Plane { n: V3::Y, d: 4.0 },
            Plane { n: -V3::Y, d: 4.0 },
        ];
        // `z <= plate + 0.7 (half - |t|)` for both slopes of a part.
        let lids = |along_x: bool, plate: f64, half: f64| {
            [1.0, -1.0].map(|side| {
                let n = if along_x { V3::new(0.0, 0.7 * side, 1.0) } else { V3::new(0.7 * side, 0.0, 1.0) };
                Plane { n: n / n.length(), d: (plate + 0.7 * half) / n.length() }
            })
        };
        let under = |lids: [Plane; 2]| ConvexRegion { planes: shaft.iter().copied().chain(lids).collect() };
        let (main, wing) = (under(lids(true, 5.4, 4.0)), under(lids(false, 2.4, 3.0)));
        let post = su::rect(2.55, -0.15, 0.3, 0.3);
        for (order, regions) in [("main, wing", vec![main.clone(), wing.clone()]), ("wing, main", vec![wing, main])] {
            let cover = Cover { inst: InstId(10), under: regions.clone(), upto: regions };
            let h = cover.underside(&post).unwrap().expect("the roof is over the post");
            let top = automatic_top(&post, 2.7, &[cover.clone()], 2.4).unwrap();
            let got = format!("{order}: underside {h:?}, automatic top {top:?}");
            assert!(h.whole && (h.high - 8.2).abs() < 1e-6, "{got}");
            assert!(top.under == Some(InstId(10)) && (top.z - 8.2).abs() < 1e-6, "{got}");
            assert!((h.low - 8.095).abs() < 1e-6, "{got}");
        }
    }
}

// ---- The garage beside the house (4.7 rules 4 and 5) ----

/// "(a garage slab with its own `drop` beside the main slab)": each floor has an `at`. The house is 8 m by 6 m outside, the
/// garage 4 m by 6 m against its east wall and flush with it, all walls 200 mm. The wall between them is the house's and
/// goes to one of the two, so together the slabs are the footprint of the building, 12 m by 6 m.
#[test]
fn a_garage_slab_beside_the_main_slab() {
    for t in TURNS {
        let house = ps::shell(1, 0.0, 0.0, 8.0, 6.0);
        let garage = ps::wall(2, &[(8.0, 0.1), (11.9, 0.1), (11.9, 5.9), (8.0, 5.9)]);
        for (name, walls) in [
            ("every top stated", vec![house.clone().top(3.0), garage.clone().top(3.0)]),
            ("the house stated", vec![house.clone().top(3.0), garage.clone()]),
        ] {
            let m = ps::members(&walls, &t);
            let floors = [ps::auto_at(10, 0.0, (1.0, 1.0), &t), ps::auto_at(11, -0.15, (10.0, 3.0), &t)];
            let got = ps::on_ground(&m, &[], &floors);
            assert_eq!(got.problems, [], "{}, {name}", t.name);
            let (main, drive) = (floor_area(&got, 10), floor_area(&got, 11));
            assert!((main + drive - 72.0).abs() < 1e-3, "{}, {name}: {main} and {drive}", t.name);
            assert!((main - 48.0).abs() < 1e-3 || (main - 46.8).abs() < 1e-3, "{}, {name}: {main} and {drive}", t.name);
        }
    }
}

/// Rule 4: the lowest floor is "the regions enclosed by the **outer** faces of the members that stand on the level". The
/// same garage, its side walls 100 mm further out than the house's (their centre lines on the house's faces), so that half
/// of each wall's end is against the house's east wall and half of it stands clear of the corner. Nothing stands west of
/// x = 8 outside the house, so the garage's slab is 4.1 m by 6.2 m and no part of it is west of x = 8.
#[test]
fn the_slab_on_grade_does_not_stick_out_past_the_walls() {
    for t in TURNS {
        let house = ps::shell(1, 0.0, 0.0, 8.0, 6.0).top(3.0);
        let garage = ps::wall(2, &[(8.0, 0.0), (12.0, 0.0), (12.0, 6.0), (8.0, 6.0)]).top(3.0);
        let m = ps::members(&[house, garage], &t);
        let floors = [ps::auto_at(10, 0.0, (1.0, 1.0), &t), ps::auto_at(11, -0.15, (10.0, 3.0), &t)];
        let got = ps::on_ground(&m, &[], &floors);
        assert_eq!(got.problems, [], "{}", t.name);
        let (main, drive) = (floor_area(&got, 10), floor_area(&got, 11));
        assert!((main - 48.0).abs() < 1e-3, "{}: the main slab is {main}", t.name);
        let west = ps::parts(&got, 11)
            .iter()
            .flat_map(|p| p.pts.iter().map(|q| t.back(*q).x).collect::<Vec<_>>())
            .fold(f64::INFINITY, f64::min);
        assert!(
            (drive - 4.1 * 6.2).abs() < 1e-3 && west > 8.0 - 1e-3,
            "{}: the garage slab is {drive} and not {}, and reaches west to x = {west}",
            t.name,
            4.1 * 6.2
        );
    }
}

/// The same with no top written on any wall, which is the default. Rule 5 names this very case as the one that an `at` on
/// each floor settles; each `at` is in the room its floor is to fill.
#[test]
fn the_garage_example_with_default_walls() {
    for t in TURNS {
        let house = ps::shell(1, 0.0, 0.0, 8.0, 6.0);
        let garage = ps::wall(2, &[(8.0, 0.1), (11.9, 0.1), (11.9, 5.9), (8.0, 5.9)]);
        let m = ps::members(&[house, garage], &t);
        let floors = [ps::auto_at(10, 0.0, (1.0, 1.0), &t), ps::auto_at(11, -0.15, (10.0, 3.0), &t)];
        let got = ps::on_ground(&m, &[], &floors);
        let (main, drive) = (floor_area(&got, 10), floor_area(&got, 11));
        assert!(
            got.problems.is_empty() && (main + drive - 72.0).abs() < 1e-3 && drive > 20.0,
            "{}: {:?}; the main slab is {main} and the garage's {drive}",
            t.name,
            got.problems
        );
    }
}

// ---- `floor.guard` (7.2) ----

mod guard {
    use super::plan_support as ps;
    use super::{v, TURNS};
    use orbit_core::ids::InstId;
    use orbit_core::kinds::floor::{guards, Ground, Slab, WellEdges};
    use orbit_core::kinds::stair::rail::Standing;
    use orbit_core::kinds::EdgeRun;
    use orbit_core::num::{Frame, V2};
    use std::sync::Arc;

    const DROP: f64 = 30.0 * 0.0254;

    fn ring(t: &ps::Turn, x: (f64, f64), y: (f64, f64)) -> Vec<V2> {
        [(x.0, y.0), (x.1, y.0), (x.1, y.1), (x.0, y.1)].iter().map(|p| t.of(v(p.0, p.1))).collect()
    }

    /// A deck 8 m by 6 m at 2.7 m with a rail 1 m high along its south edge, in two lengths with `gap` between them at
    /// x = 3.9 m. The ground is 2.7 m down. The answer: the least height of what guards the south edge, and the length of
    /// edge with nothing along it.
    fn south(t: &ps::Turn, gap: f64, ground: &[(f64, f64)], wells: &[WellEdges]) -> (f64, f64) {
        let slab = Slab {
            inst: InstId(10),
            frame: Frame::WORLD,
            outline: vec![Arc::new(ps::rect(0.0, 0.0, 8.0, 6.0, t))],
            top: 2.7,
            thickness: 0.25,
        };
        let free = [EdgeRun { edge: 0, from: 0.0, to: 8.0, name: "south".into() }];
        let rail = |x: (f64, f64)| Standing { plan: ring(t, x, (0.0, 0.05)), low: 2.7, high: 3.7 };
        let standing = [rail((0.0, 3.9)), rail((3.9 + gap, 8.0))];
        let below: Vec<Ground> = ground.iter().map(|x| Ground { plan: ring(t, *x, (-5.0, 3.0)), top: 0.0 }).collect();
        let found = guards(&slab, &free, wells, &standing, &below, DROP);
        let least = found.iter().map(|g| g.height).fold(f64::INFINITY, f64::min);
        let bare = found.iter().filter(|g| g.height < 0.5).map(|g| (g.to - g.from).length()).sum();
        (least, bare)
    }

    /// "A wall, parapet, railing or glazing within 100 mm of the edge whose top is at least the guard height": where the
    /// rail is missing for more than the 100 mm that the engineer's own rule allows ("a gap no wider than 100 mm in what
    /// stands along the edge is not one"), the edge has no guard. In the middle of a gap of 290 mm the rail is 145 mm away.
    #[test]
    fn a_gap_in_a_rail_wider_than_100_mm_is_a_gap() {
        for t in TURNS {
            let ground = [(-5.0, 15.0)];
            let (least, bare) = south(&t, 0.08, &ground, &[]);
            assert!((least - 1.0).abs() < 1e-9 && bare == 0.0, "{}, 80 mm: {least} {bare}", t.name);
            for gap in [0.6, 0.35, 0.29, 0.18, 0.12] {
                let (least, bare) = south(&t, gap, &ground, &[]);
                assert!(
                    least == 0.0 && bare > 0.0,
                    "{}: a gap of {gap} m: the least height along the edge is {least}, and {bare} m of it is bare",
                    t.name
                );
            }
        }
    }

    /// It is the same gap whether the ground under it is one polygon or two that happen to meet under it.
    #[test]
    fn a_gap_in_a_rail_is_a_gap_however_the_ground_below_is_divided() {
        for t in TURNS {
            let whole = south(&t, 0.38, &[(-5.0, 15.0)], &[]);
            assert!(whole.0 == 0.0 && whole.1 > 0.0, "{}: {whole:?}", t.name);
            for (name, ground) in [
                ("two that meet beside the gap", vec![(-5.0, 2.0), (2.0, 15.0)]),
                ("two that meet under the gap", vec![(-5.0, 4.09), (4.09, 15.0)]),
            ] {
                let (least, bare) = south(&t, 0.38, &ground, &[]);
                assert!(
                    least == 0.0 && (bare - whole.1).abs() < 1e-6,
                    "{}, {name}: the least height is {least} and {bare} m is bare; over one piece of ground {whole:?}",
                    t.name
                );
            }
        }
    }
}
