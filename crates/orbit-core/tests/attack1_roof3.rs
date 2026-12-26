//! Adversarial review of the roof track (`kinds/roof/**`): inputs the track's own tests do not try, with what is expected
//! taken from the layout's own statement `[U, Tt]`, from closed forms, or from exact arithmetic.
//!
//! The tests named `finding_…` at the end of the file were defects, each with its section of the design in its comment, and
//! what those comments say of the code is what it was. They are put right, and all the tests stay as regression tests.
//! `ATTACK_CASES` sets the number of random cases (60 by default); every random case is named by its seed.

#[path = "roof_solid.rs"]
mod roof_solid;
use roof_solid::*;

use orbit_core::kernel::{Cell, Settled};
use orbit_core::kinds::roof::cells::{cap_prism, soffit};
use orbit_core::kinds::roof::layout::{assemble, RoofMember};
use orbit_core::kinds::roof::part::{shell_at, steepness};
use orbit_core::kinds::roof::shapes::{OutlineEdge, RoofShape, RoofSpec};
use orbit_core::kinds::{RoofLayout, RoofPart};
use orbit_core::num::T_IN;
use orbit_core::{Frame, V2, V3};

// ---- A small generator, so that every case can be named by its seed ----

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[(self.next() % of.len() as u64) as usize]
    }
}

/// What is wrong with the body of a layout, if anything: the kernel's invariants, nothing dropped, `[U, Tt]` on vertical
/// lines, the volume by numerical integration of the layout's own statement, and no upright face inside the outline.
fn wrong(l: &RoofLayout, b: &Settled, creased: bool) -> Result<(), String> {
    let s = faults(&b.cells)?;
    if b.dropped_volume() != 0.0 {
        return Err(format!("{} m3 dropped", b.dropped_volume()));
    }
    let mut seen = 0;
    for q in samples(&l.outline.pts, 1.0, 36) {
        let border = l
            .parts
            .iter()
            .flat_map(|p| std::iter::once(&p.footprint).chain(p.beyond()))
            .any(|p| to_boundary(p, q) < 2.0 * T_IN);
        if border {
            continue;
        }
        let got = column(&b.cells, q);
        match shell_at(&l.parts, q) {
            None if got.is_empty() => {}
            None => return Err(format!("{got:?} over {q:?}, where no roof is")),
            Some((u, t)) => {
                if got.len() != 1 {
                    return Err(format!("over {q:?}: {got:?}, not {u} to {t}"));
                }
                if (got[0].0 - u).abs() > 6e-6 || (got[0].1 - t).abs() > 6e-6 {
                    return Err(format!("over {q:?}: {got:?}, not {u} to {t}"));
                }
                seen += 1;
            }
        }
    }
    if seen < 100 {
        return Err(format!("only {seen} samples"));
    }
    let want = volume_of(&l.parts);
    let got = total(&b.cells);
    // Every face may lie a lattice step or two from where it was asked for.
    let plan = orbit_core::Rect2::from_points(l.outline.pts.iter().copied()).size();
    let snapping = 4.0e-6 * (plan.x + 4.0) * (plan.y + 4.0) * 3.0;
    if (got - want).abs() > 1e-5 * want + snapping {
        return Err(format!("volume {got}, not {want}"));
    }
    if creased {
        let up = steps(&s, l);
        if !up.is_empty() {
            return Err(format!("upright inside the outline: {up:?}"));
        }
    }
    Ok(())
}

fn hip_on(points: &[V2], pitch: f64, shape: RoofShape) -> Result<RoofLayout, String> {
    let o: Vec<OutlineEdge> = points
        .iter()
        .map(|p| OutlineEdge::new(None, *p, 3.0))
        .collect();
    assemble(&[RoofMember::new(MAIN, "r", o, spec(shape, pitch))])
        .map(|a| a.layout)
        .map_err(|e| e.to_string())
}

/// A star-shaped outline on a 100 mm grid: no edge shorter than 800 mm, no corner within 8 degrees of straight, none
/// sharper than 25 degrees.
fn star(rng: &mut Rng, grid: f64) -> Option<Vec<V2>> {
    let n = 5 + (rng.next() % 6) as usize;
    let mut angle = rng.range(0.0, 1.0);
    let mut pts = Vec::new();
    for _ in 0..n {
        angle += std::f64::consts::TAU / n as f64 * rng.range(0.7, 1.3);
        let r = rng.range(3.0, 9.0);
        let snap = |x: f64| if grid > 0.0 { (x / grid).round() * grid } else { x };
        pts.push(v(snap(r * angle.cos()), snap(r * angle.sin())));
    }
    if area(&pts) <= 0.0 {
        return None;
    }
    let n = pts.len();
    for i in 0..n {
        let (a, b, c) = (pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
        let (d, e) = (b - a, c - b);
        if d.length() < 0.8 {
            return None;
        }
        let turn = d.cross(e).atan2(d.dot(e)).to_degrees();
        if turn.abs() < 8.0 || turn.abs() > 155.0 {
            return None;
        }
        // Simple: no two edges that are not neighbours cross.
        for j in i + 2..n {
            if (j + 1) % n == i {
                continue;
            }
            let (p, q) = (pts[j], pts[(j + 1) % n]);
            let side = |x: V2, y: V2, z: V2| (y - x).cross(z - x);
            if side(a, b, p) * side(a, b, q) <= 0.0 && side(p, q, a) * side(p, q, b) <= 0.0 {
                return None;
            }
        }
    }
    Some(pts)
}

fn explore(seed: u64, grid: f64, shape: RoofShape, want: usize) -> usize {
    let mut rng = Rng(seed);
    let (mut built, mut refused, mut bad) = (0, 0, Vec::new());
    let mut k = 0;
    while built < want && k < 50 * want {
        k += 1;
        let seed = rng.0;
        let Some(pts) = star(&mut rng, grid) else { continue };
        let pitch = rng.pick(&[0.5, 0.75, 1.0, 0.3, 1.5]);
        let reflex = (0..pts.len())
            .filter(|i| {
                let n = pts.len();
                let (a, b, c) = (pts[*i], pts[(i + 1) % n], pts[(i + 2) % n]);
                (b - a).cross(c - b) < 0.0
            })
            .count();
        if reflex == 0 {
            continue;
        }
        let pitch = if shape == RoofShape::Mansard { 3.0 } else { pitch };
        match hip_on(&pts, pitch, shape) {
            Err(_) => refused += 1,
            Ok(l) => {
                built += 1;
                let b = assembly_cells(&l.parts);
                if let Err(e) = wrong(&l, &b, true) {
                    bad.push((seed, pts.clone(), pitch, e));
                }
            }
        }
    }
    for (seed, pts, pitch, e) in &bad {
        let short: String = e.chars().take(300).collect();
        eprintln!("seed {seed} pitch {pitch} {pts:?}\n   {short}");
    }
    eprintln!("grid {grid} {shape:?}: {built} built, {refused} refused, {} bad", bad.len());
    bad.len()
}

#[test]
fn hips_on_concave_outlines_fill_the_layout() {
    let n: usize = std::env::var("ATTACK_CASES").ok().and_then(|s| s.parse().ok()).unwrap_or(100);
    let mut bad = 0;
    for (seed, grid) in [(1, 0.1), (2, 0.001), (3, 0.0), (4, 0.25)] {
        bad += explore(seed, grid, RoofShape::Hip, n);
    }
    bad += explore(5, 0.1, RoofShape::Mansard, n);
    assert_eq!(bad, 0);
}

fn cases() -> usize {
    std::env::var("ATTACK_CASES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60)
}

fn report(what: &str, built: usize, refused: &std::collections::BTreeMap<&'static str, usize>, bad: &[String]) {
    for b in bad {
        let short: String = b.chars().take(600).collect();
        eprintln!("{short}");
    }
    eprintln!("{what}: {built} built, refused {refused:?}, {} bad", bad.len());
}

/// Shed and flat roofs over any simple outline: one plane, decomposed by the kernel (6.3).
#[test]
fn one_plane_roofs_on_concave_outlines_fill_the_layout() {
    let mut all_bad = 0;
    for (seed, grid, shape) in [
        (11, 0.1, RoofShape::Shed),
        (12, 0.0, RoofShape::Shed),
        (13, 0.1, RoofShape::Flat),
        (14, 0.0, RoofShape::Flat),
    ] {
        let mut rng = Rng(seed);
        let (mut built, mut refused, mut bad) = (0, std::collections::BTreeMap::new(), Vec::new());
        let mut k = 0;
        while built < cases() && k < 50 * cases() {
            k += 1;
            let seed = rng.0;
            let Some(pts) = star(&mut rng, grid) else { continue };
            let o: Vec<OutlineEdge> = pts.iter().map(|p| OutlineEdge::new(None, *p, 3.0)).collect();
            let s = if shape == RoofShape::Flat { RoofSpec::new(shape) } else { spec(shape, 0.25) };
            match assemble(&[RoofMember::new(MAIN, "r", o, s)]) {
                Err(e) => *refused.entry(e.code).or_insert(0) += 1,
                Ok(a) => {
                    built += 1;
                    let b = assembly_cells(&a.layout.parts);
                    if let Err(e) = wrong(&a.layout, &b, true) {
                        bad.push(format!("seed {seed} {pts:?}\n   {e}"));
                    }
                }
            }
        }
        report(&format!("{shape:?} grid {grid}"), built, &refused, &bad);
        all_bad += bad.len();
    }
    assert_eq!(all_bad, 0);
}

/// Columns of whole metres side by side, as in the track's own property test, but with every shape.
fn columns(rng: &mut Rng) -> Vec<V2> {
    let n = 2 + (rng.next() % 4) as usize;
    let (mut below, mut above, mut x) = (Vec::<V2>::new(), Vec::<V2>::new(), 0.0);
    for _ in 0..n {
        let width = 1.0 + (rng.next() % 4) as f64;
        let lo = (rng.next() % 4) as f64;
        let hi = 5.0 + (rng.next() % 4) as f64;
        let next = x + width;
        for (chain, y) in [(&mut below, lo), (&mut above, hi)] {
            if chain.last() != Some(&v(x, y)) {
                chain.push(v(x, y));
            }
            chain.push(v(next, y));
        }
        x = next;
    }
    below.extend(above.into_iter().rev());
    below
}

#[test]
fn every_shape_on_rectilinear_outlines_fills_the_layout() {
    let mut all_bad = 0;
    for (seed, shape) in [
        (21, RoofShape::Gable),
        (22, RoofShape::Gambrel),
        (23, RoofShape::Mansard),
        (24, RoofShape::Hip),
    ] {
        let mut rng = Rng(seed);
        let (mut built, mut refused, mut bad) = (0, std::collections::BTreeMap::new(), Vec::new());
        let mut k = 0;
        while built < cases() && k < 80 * cases() {
            k += 1;
            let seed = rng.0;
            let pts = columns(&mut rng);
            let scale = rng.pick(&[1.0, 0.7, 1.37]);
            let pts: Vec<V2> = pts.iter().map(|p| *p * scale).collect();
            let o: Vec<OutlineEdge> = pts.iter().map(|p| OutlineEdge::new(None, *p, 3.0)).collect();
            let mut s = RoofSpec::new(shape);
            s.thickness = rng.pick(&[0.25, 0.1, 0.4]);
            s.overhang = Some(rng.pick(&[0.3, 0.0, 0.6, 0.45]));
            match assemble(&[RoofMember::new(MAIN, "r", o, s)]) {
                Err(e) => *refused.entry(e.code).or_insert(0) += 1,
                Ok(a) => {
                    if a.layout.parts.len() < 2 {
                        continue;
                    }
                    built += 1;
                    let b = assembly_cells(&a.layout.parts);
                    if let Err(e) = wrong(&a.layout, &b, true) {
                        bad.push(format!("seed {seed} x{scale} {pts:?}\n   {e}"));
                    }
                }
            }
        }
        report(&format!("{shape:?}"), built, &refused, &bad);
        all_bad += bad.len();
    }
    assert_eq!(all_bad, 0);
}

/// Low slopes, steep ones, thin and thick shells, no overhang and a deep one.
#[test]
fn extremes_of_pitch_thickness_and_overhang_fill_the_layout() {
    let mut all_bad = 0;
    let l_shape: Vec<V2> = L.iter().map(|p| v(p.0, p.1)).collect();
    let pent: Vec<V2> = PENTAGON.iter().map(|p| v(p.0, p.1)).collect();
    let rect: Vec<V2> = vec![v(0.0, 0.0), v(9.0, 0.0), v(9.0, 6.0), v(0.0, 6.0)];
    let mut bad = Vec::new();
    let mut refused = std::collections::BTreeMap::new();
    let mut built = 0;
    for (name, pts) in [("L", &l_shape), ("pentagon", &pent), ("rect", &rect)] {
        for shape in [RoofShape::Hip, RoofShape::Gable, RoofShape::Shed, RoofShape::Mansard, RoofShape::Gambrel] {
            for pitch in [0.005, 0.01, 1.0 / 48.0, 0.05, 1.0 / 12.0, 2.0, 4.0, 8.0] {
                for thickness in [0.002, 0.01, 0.25, 1.0] {
                    for overhang in [0.0, 0.3, 1.5] {
                        let o: Vec<OutlineEdge> = pts.iter().map(|p| OutlineEdge::new(None, *p, 3.0)).collect();
                        let mut s = spec(shape, pitch);
                        s.thickness = thickness;
                        s.overhang = Some(overhang);
                        if matches!(shape, RoofShape::Mansard | RoofShape::Gambrel) {
                            // Two planes of one edge that are almost one plane are `finding_2`'s.
                            if pitch <= 0.01 {
                                continue;
                            }
                            s.upper_pitch = Some(pitch / 4.0);
                        }
                        match assemble(&[RoofMember::new(MAIN, "r", o, s)]) {
                            Err(e) => *refused.entry(e.code).or_insert(0) += 1,
                            Ok(a) => {
                                built += 1;
                                let b = assembly_cells(&a.layout.parts);
                                if let Err(e) = wrong(&a.layout, &b, true) {
                                    bad.push(format!("{name} {shape:?} pitch {pitch} T {thickness} o {overhang}\n   {e}"));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    report("extremes", built, &refused, &bad);
    all_bad += bad.len();
    assert_eq!(all_bad, 0);
}

// ---- Assemblies of several members ----

use orbit_core::kinds::roof::shapes::Pitch;
use orbit_core::kinds::EdgeKind;
use orbit_core::InstId;

fn gable_spec(pitch: f64, thickness_ft: f64, ridge: V2, overhang_ft: f64) -> RoofSpec {
    RoofSpec {
        pitch: Some(Pitch::Slope(pitch)),
        ridge_dir: Some(ridge),
        overhang: Some(overhang_ft * FT),
        thickness: thickness_ft * FT,
        ..RoofSpec::new(RoofShape::Gable)
    }
}

/// A bay that leaves the south (`side` −1) or the north (`side` 1) eave of model B's main roof, joined to it.
fn wing_on(id: u64, side: f64, x0: f64, width: f64, proud: f64, pitch: f64, thick: f64, overhang: f64) -> RoofMember {
    let y = if side < 0.0 { 0.0 } else { 26.0 * FT };
    let (x0, x1, out) = (x0 * FT, (x0 + width) * FT, y + side * proud * FT);
    let pts = if side < 0.0 {
        [(x0, y), (x0, out), (x1, out), (x1, y)]
    } else {
        [(x1, y), (x1, out), (x0, out), (x0, y)]
    };
    let mut o = outline(&pts, 18.0 * FT);
    o[3].set.kind = Some(EdgeKind::Open);
    RoofMember {
        joins: Some(MAIN),
        ..RoofMember::new(InstId(id as u128), format!("w{id}"), o, gable_spec(pitch, thick, v(0.0, 1.0), overhang))
    }
}

fn turned(angle: f64, mirror: bool, at: (f64, f64)) -> Frame {
    let (sin, cos) = angle.sin_cos();
    Frame {
        origin: V3::new(at.0, at.1, 0.0),
        x: V3::new(cos, sin, 0.0),
        y: V3::new(-sin, cos, 0.0) * if mirror { -1.0 } else { 1.0 },
        z: V3::Z,
    }
}

#[test]
fn houses_with_several_wings_fill_the_layout() {
    let mut rng = Rng(31);
    let (mut built, mut refused, mut bad) = (0, std::collections::BTreeMap::new(), Vec::new());
    let mut k = 0;
    while built < cases() && k < 40 * cases() {
        k += 1;
        let seed = rng.0;
        let n = 2 + (rng.next() % 2) as usize;
        let frame = match rng.next() % 4 {
            0 => Frame::WORLD,
            1 => turned(rng.range(0.0, 6.28), rng.next() % 2 == 0, (rng.range(-50.0, 50.0), rng.range(-50.0, 50.0))),
            2 => turned(rng.range(-1e-4, 1e-4), false, (0.0, 0.0)),
            _ => turned(std::f64::consts::FRAC_PI_2, false, (3.0, 4.0)),
        };
        let mut members = vec![RoofMember { frame, ..big() }];
        let mut said = Vec::new();
        for i in 0..n {
            let side = if rng.next() % 2 == 0 { -1.0 } else { 1.0 };
            let width = (4.0 + (rng.next() % 9) as f64).min(14.0);
            let x0 = (rng.next() % (34 - width as u64 + 1)) as f64;
            let proud = 2.0 + (rng.next() % 9) as f64;
            let pitch = rng.pick(&[0.5, 10.0 / 12.0, 1.0, 1.25]);
            let thick = rng.pick(&[0.5, 10.0 / 12.0, 1.0]);
            let overhang = rng.pick(&[1.0, 0.0, 2.0]);
            said.push((side, x0, width, proud, pitch, thick, overhang));
            members.push(RoofMember { frame, ..wing_on(10 + i as u64, side, x0, width, proud, pitch, thick, overhang) });
        }
        match assemble(&members) {
            Err(e) => *refused.entry(e.code).or_insert(0) += 1,
            Ok(a) => {
                built += 1;
                let b = assembly_cells(&a.layout.parts);
                let creased = a.notes.iter().all(|n| n.code != orbit_core::diag::codes::N_ROOF_STEP);
                if let Err(e) = wrong(&a.layout, &b, creased) {
                    bad.push(format!("seed {seed} wings {said:?} frame {frame:?}\n   {e}"));
                }
            }
        }
    }
    report("several wings", built, &refused, &bad);
    assert!(bad.is_empty());
}

// ---- Walls under roofs ----

/// The volume over the parallelogram `plan` (a, b, b + n, a + n) from `base` up to `f`, by the midpoint rule on a grid of
/// its own: 4000 steps along and 40 across.
fn heap(plan: &[V2], base: f64, f: impl Fn(V2) -> f64, _n: usize) -> f64 {
    let (a, along, across) = (plan[0], plan[1] - plan[0], plan[3] - plan[0]);
    let (n, m) = (4000, 40);
    let cell = along.cross(across).abs() / (n * m) as f64;
    let mut sum = 0.0;
    for i in 0..n {
        for j in 0..m {
            let q = a + along * ((i as f64 + 0.5) / n as f64) + across * ((j as f64 + 0.5) / m as f64);
            sum += (f(q) - base).max(0.0) * cell;
        }
    }
    sum
}

fn l_hip_layout() -> RoofLayout {
    built(&[RoofMember::new(MAIN, "r", outline(&L, 3.0), spec(RoofShape::Hip, 0.75))]).layout
}

/// What 4.5 says a capped wall is, over a plan point: up to the underside where the cover is, its own top elsewhere.
fn capped_top(parts: &[RoofPart], q: V2, base: f64, top: f64) -> Option<f64> {
    match shell_at(parts, q) {
        Some((u, _)) => (u > base).then_some(u),
        None => Some(top),
    }
}

#[test]
fn walls_anywhere_under_an_l_hip_are_capped_as_4_5_says() {
    let l = l_hip_layout();
    let mut rng = Rng(41);
    let mut bad = Vec::new();
    for case in 0..cases() * 3 {
        // A wall 100 to 400 mm thick between two random points, in and around the roof.
        let (a, b) = (v(rng.range(-2.0, 14.0), rng.range(-2.0, 12.0)), v(rng.range(-2.0, 14.0), rng.range(-2.0, 12.0)));
        if (b - a).length() < 1.0 {
            continue;
        }
        let w = rng.pick(&[0.1, 0.2, 0.4]);
        let n = ((b - a) / (b - a).length()).perp() * w;
        let plan = vec![a, b, b + n, a + n];
        let (base, top) = (rng.pick(&[0.0, 2.0, 3.3]), rng.pick(&[3.0, 2.5, 4.5, 9.0]));
        if top <= base {
            continue;
        }
        let c = match cap_prism(&path(&plan), base, top, &l.parts) {
            Ok(c) => c,
            Err(e) => {
                bad.push(format!("case {case} {plan:?} {base} {top}: {e:?}"));
                continue;
            }
        };
        let mut why = Vec::new();
        if c.shell.cells.is_empty() {
            // Only when nothing of it is anywhere.
            let any = samples(&plan, 0.0, 30).into_iter().any(|q| in_polygon(&plan, q) && capped_top(&l.parts, q, base, top).is_some());
            if any {
                why.push("no cells".to_string());
            }
        } else {
            if let Err(f) = faults(&c.shell.cells) {
                why.push(f);
            }
            if c.shell.dropped_volume() > 1e-9 {
                why.push(format!("{} dropped", c.shell.dropped_volume()));
            }
            for q in samples(&plan, 0.0, 14) {
                if !in_polygon(&plan, q) || to_boundary(&plan, q) < 1e-3 {
                    continue;
                }
                let border = l.parts.iter().flat_map(|p| std::iter::once(&p.footprint).chain(p.beyond())).any(|p| to_boundary(p, q) < 1e-4);
                if border {
                    continue;
                }
                let got = column(&c.shell.cells, q);
                let want = capped_top(&l.parts, q, base, top);
                match (want, got.as_slice()) {
                    (None, []) => {}
                    (Some(z), [(lo, hi)]) if (lo - base).abs() < 1e-5 && (hi - z).abs() < 1e-5 => {}
                    // What is left under the cover is thinner than a cell may be.
                    (Some(z), []) if z - base < 2e-3 => {}
                    _ => {
                        why.push(format!("over {q:?}: {got:?}, not {base} to {want:?}"));
                        break;
                    }
                }
            }
            let want = heap(&plan, base, |q| capped_top(&l.parts, q, base, top).unwrap_or(base), 400);
            let got = total(&c.shell.cells);
            if (got - want).abs() > 2e-3 * want.max(0.05) {
                why.push(format!("volume {got}, not {want}"));
            }
            let outside = heap(&plan, base, |q| if shell_at(&l.parts, q).is_none() { top } else { base }, 400);
            if (c.beyond - outside).abs() > 2e-3 * outside.max(0.05) {
                why.push(format!("beyond {}, not {outside}", c.beyond));
            }
        }
        if !why.is_empty() {
            bad.push(format!("case {case} {plan:?} base {base} top {top}:\n   {}", why.join("\n   ")));
        }
    }
    for b in &bad {
        let short: String = b.chars().take(700).collect();
        eprintln!("{short}");
    }
    eprintln!("{} bad walls", bad.len());
    assert!(bad.is_empty());
}

#[test]
fn the_soffit_over_a_block_is_the_extremes_of_the_underside() {
    let l = l_hip_layout();
    let mut rng = Rng(51);
    let mut bad = Vec::new();
    for case in 0..cases() * 5 {
        let (x, y) = (rng.range(-1.0, 12.5), rng.range(-1.0, 10.5));
        let (w, d) = (rng.range(0.1, 4.0), rng.range(0.1, 4.0));
        let turn = rng.range(0.0, 3.1);
        let (sin, cos) = turn.sin_cos();
        let at = |a: f64, b: f64| v(x + a * cos - b * sin, y + a * sin + b * cos);
        let plan = vec![at(0.0, 0.0), at(w, 0.0), at(w, d), at(0.0, d)];
        let got = soffit(&l.parts, &plan);
        // By sampling: the extremes of U over the block, and whether all of it has roof over it.
        let (mut lo, mut hi, mut all, mut any) = (f64::MAX, f64::MIN, true, false);
        let n = 60;
        for i in 0..=n {
            for j in 0..=n {
                let q = at(w * i as f64 / n as f64, d * j as f64 / n as f64);
                match shell_at(&l.parts, q) {
                    Some((u, _)) => {
                        (lo, hi) = (lo.min(u), hi.max(u));
                        any = true;
                    }
                    None => all = false,
                }
            }
        }
        // What has no roof comes in over a side, and may come in less far than a step of the grid.
        let sides = (0..4).flat_map(|i| (0..4000).map(move |k| (i, k as f64 / 4000.0)));
        all = all && sides.into_iter().all(|(i, t)| shell_at(&l.parts, plan[i] + (plan[(i + 1) % 4] - plan[i]) * t).is_some());
        let step = 0.75 * (w.max(d) / n as f64) * 1.5 + 1e-9;
        match got {
            None if !any => {}
            Some(s) if any => {
                // The sampled extremes are inside the true ones, by no more than a step of the grid at the steepest pitch.
                let ok = s.low <= lo + 3e-5 && s.low >= lo - step && s.high >= hi - 1e-9 && s.high <= hi + step;
                if !ok || (s.whole != all && all) {
                    bad.push(format!("case {case} {plan:?}: {s:?}, sampled {lo} {hi} {all}"));
                }
            }
            other => bad.push(format!("case {case} {plan:?}: {other:?}, sampled any {any}")),
        }
    }
    for b in &bad {
        eprintln!("{b}");
    }
    eprintln!("{} bad soffits", bad.len());
    assert!(bad.is_empty());
}

// ---- Dormers anywhere ----

use orbit_core::kernel::{check, settle, ConvexRegion, Solid};
use orbit_core::kinds::roof::cells::{attic_room, host_yield, passage, skylight_void, yielded};
use orbit_core::kinds::roof::dormer::{dormer_layout, DormerSpec};
use orbit_core::kinds::roof::skylight::{face_extent, place_skylight, FaceRect, InTheWay};
use orbit_core::num::Aabb;

fn box_of(cells: &[Cell]) -> Aabb {
    Solid { cells: cells.to_vec() }.aabb()
}

/// A cut, as the engine makes it: what is kept (settled), removed and dropped, with K6 and K1 to K5 as a value.
fn cut_or(shell: &[Cell], claims: &[ConvexRegion]) -> Result<(Settled, Vec<Cell>), String> {
    let (kept, removed) = yielded(shell, claims);
    let kept = settle(kept.cells);
    let mut children = kept.cells.clone();
    children.extend(removed.cells.iter().cloned());
    children.extend(kept.dropped.iter().cloned());
    check::k6(shell, &children).map_err(|f| format!("K6: {f}"))?;
    if !kept.cells.is_empty() {
        faults(&kept.cells)?;
    }
    Ok((kept, removed.cells))
}

fn wall_plan((a, b): (V2, V2), thickness: f64) -> Vec<V2> {
    let inward = ((b - a) / (b - a).length()).perp() * thickness;
    vec![a, b, b + inward, a + inward]
}

/// Places a dormer by its three claims and says what is wrong with the result: the closed forms of 6.7 for the walls, the
/// invariants on every body, and how much was dropped.
fn dormer_wrong(host: &RoofLayout, shell: &[Cell], f: &orbit_core::kinds::RoofFace, s: &DormerSpec, m: f64) -> Result<Option<f64>, String> {
    let Ok(d) = dormer_layout(host, f, s) else {
        return Ok(None);
    };
    let room = attic_room(&d.roof, &host.parts).ok_or("no attic claim")?;
    if !room.is_bounded() {
        return Err("the attic claim is not bounded".into());
    }
    let (kept, _attic) = cut_or(shell, &[room]).map_err(|e| format!("host: {e}"))?;
    let own = assembly_cells(&d.roof.parts);
    faults(&own.cells).map_err(|e| format!("dormer roof: {e}"))?;
    let (roof, _) = cut_or(&own.cells, &host_yield(&host.parts, &box_of(&own.cells))).map_err(|e| format!("yield of roof: {e}"))?;
    let mut dropped = kept.dropped_volume() + roof.dropped_volume() + own.dropped_volume();
    let pitch = s.pitch.unwrap_or(m);
    let (w, t, h) = (s.width, s.wall_thickness, s.face);
    let head = h + pitch * t;
    let cheek = (head.powi(3) - h.powi(3)) / (6.0 * m * pitch);
    let front = t * (w * h + w * w * pitch / 4.0) - w * m * t * t / 2.0;
    let mut all = kept.cells.clone();
    all.extend(roof.cells.iter().cloned());
    check::k2(&all).map_err(|f| format!("host and dormer roof: {f}"))?;
    for (line, want, name) in [(d.front, front, "front"), (d.left, cheek, "left"), (d.right, cheek, "right")] {
        let c = cap_prism(&path(&wall_plan(line, t)), d.root, d.roof.plate, &d.roof.parts).map_err(|e| format!("{name}: {e:?}"))?;
        faults(&c.shell.cells).map_err(|e| format!("{name} capped: {e}"))?;
        if c.beyond != 0.0 {
            return Err(format!("{name}: {} beyond its own cover", c.beyond));
        }
        let cells = &c.shell.cells;
        let (wall, _) = cut_or(cells, &host_yield(&host.parts, &box_of(cells))).map_err(|e| format!("{name}: {e}"))?;
        dropped += c.shell.dropped_volume() + wall.dropped_volume();
        let got = total(&wall.cells);
        if (got - want).abs() > 2e-5 + 1e-4 * want {
            return Err(format!("{name}: volume {got}, not {want}"));
        }
        let mut with = all.clone();
        with.extend(wall.cells.iter().cloned());
        check::k2(&with).map_err(|f| format!("{name} against host and roof: {f}"))?;
        // It stands on the host: a contact that looks down.
        let bearing: f64 = touching(&wall.cells, &kept.cells).iter().filter(|(n, _)| n.z < -1e-6).map(|t| t.1).sum();
        let want = if name == "front" { w * t * steepness(m) } else { (h * t + pitch * t * t / 2.0) / m * steepness(m) };
        if (bearing - want).abs() > 2e-4 + 1e-3 * want {
            return Err(format!("{name}: bears on {bearing} m2, not {want}"));
        }
    }
    Ok(Some(dropped))
}

#[test]
fn dormers_anywhere_on_a_gable_and_a_hip_keep_their_closed_forms() {
    let mut rng = Rng(61);
    let mut bad = Vec::new();
    let (mut placed, mut refused, mut dropped_most) = (0, 0, 0.0f64);
    let hosts: Vec<(RoofLayout, f64)> = [0.5, 10.0 / 12.0, 1.25]
        .into_iter()
        .flat_map(|m| {
            let frames = [Frame::WORLD, turned(0.7, true, (20.0, -30.0))];
            frames.into_iter().flat_map(move |frame| {
                [RoofShape::Gable, RoofShape::Hip].into_iter().map(move |shape| {
                    let r = RoofMember { frame, ..RoofMember::new(MAIN, "h", rect(14.0, 10.0, 3.0), spec(shape, m)) };
                    (built(&[r]).layout, m)
                })
            })
        })
        .collect();
    let shells: Vec<Settled> = hosts.iter().map(|(l, _)| assembly_cells(&l.parts)).collect();
    let mut k = 0;
    while placed < cases() * 2 && k < cases() * 60 {
        k += 1;
        let i = (rng.next() % hosts.len() as u64) as usize;
        let (host, m) = &hosts[i];
        let f = &host.faces[(rng.next() % host.faces.len() as u64) as usize];
        let extent = face_extent(host, f).unwrap();
        let s = DormerSpec {
            width: rng.range(0.8, 3.0),
            setback: rng.pick(&[0.0, 0.3, 0.6, 1.0, 1.7]) + rng.range(0.0, 0.2),
            face: rng.range(0.4, 1.6),
            pitch: rng.pick(&[None, Some(0.3), Some(0.75), Some(1.0), Some(1.6)]),
            overhang: rng.pick(&[0.0, 0.15, 0.4]),
            thickness: rng.pick(&[0.1, 0.15, 0.3]),
            wall_thickness: rng.pick(&[0.1, 0.15, 0.25]),
            ..DormerSpec::new(InstId(5), "d", rng.range(0.15, 0.85) * extent.x)
        };
        match dormer_wrong(host, &shells[i].cells, f, &s, *m) {
            Ok(None) => refused += 1,
            Ok(Some(d)) => {
                placed += 1;
                dropped_most = dropped_most.max(d);
                if d > 1e-6 {
                    bad.push(format!("host {i} face {:?} {s:?}\n   {d} m3 dropped", f.label));
                }
            }
            Err(e) => {
                placed += 1;
                bad.push(format!("host {i} face {:?} {s:?}\n   {e}", f.label));
            }
        }
    }
    for b in &bad {
        let short: String = b.chars().take(900).collect();
        eprintln!("{short}");
    }
    eprintln!("{placed} dormers placed, {refused} refused, {} bad; most dropped {dropped_most}", bad.len());
    assert!(bad.is_empty());
}

// ---- Explicit parts that overlap (6.3) ----

fn rect_at(c: V2, w: f64, d: f64, turn: f64) -> Vec<V2> {
    let (sin, cos) = turn.sin_cos();
    [(-w, -d), (w, -d), (w, d), (-w, d)]
        .iter()
        .map(|(x, y)| v(c.x + (x * cos - y * sin) / 2.0, c.y + (x * sin + y * cos) / 2.0))
        .collect()
}

#[test]
fn explicit_parts_that_overlap_fill_the_layout() {
    let mut rng = Rng(71);
    let (mut built, mut refused, mut bad) = (0, std::collections::BTreeMap::new(), Vec::new());
    let mut k = 0;
    while built < cases() * 2 && k < 60 * cases() {
        k += 1;
        let seed = rng.0;
        let n = 2 + (rng.next() % 2) as usize;
        let pitch = rng.pick(&[0.5, 0.75, 1.0]);
        let shape = rng.pick(&[RoofShape::Hip, RoofShape::Hip, RoofShape::Gable, RoofShape::Mansard]);
        let mut members = Vec::new();
        let mut said = Vec::new();
        for i in 0..n {
            let c = if i == 0 { v(0.0, 0.0) } else { v(rng.range(-5.0, 5.0), rng.range(-4.0, 4.0)) };
            let (w, d) = (rng.range(4.0, 12.0), rng.range(4.0, 9.0));
            let turn = rng.pick(&[0.0, 0.0, std::f64::consts::FRAC_PI_4, std::f64::consts::FRAC_PI_2, 0.3, 1.0]);
            let pts = rect_at(c, w, d, turn);
            said.push((c, w, d, turn));
            let o: Vec<OutlineEdge> = pts.iter().map(|p| OutlineEdge::new(None, *p, 3.0)).collect();
            let s = if shape == RoofShape::Mansard { RoofSpec::new(shape) } else { spec(shape, pitch) };
            let mut m = RoofMember::new(InstId(1 + i as u128), format!("r{i}"), o, s);
            if i > 0 {
                m.joins = Some(InstId(1));
            }
            members.push(m);
        }
        match assemble(&members) {
            Err(e) => {
                *refused.entry(e.code).or_insert(0) += 1;
                if shape == RoofShape::Hip && std::env::var("ATTACK_SHOW").is_ok() {
                    eprintln!("refused hip: {pitch} {said:?}\n    {e}");
                }
            }
            Ok(a) => {
                built += 1;
                let b = assembly_cells(&a.layout.parts);
                let creased = a.notes.iter().all(|n| n.code != orbit_core::diag::codes::N_ROOF_STEP);
                if let Err(e) = wrong(&a.layout, &b, creased) {
                    bad.push(format!("seed {seed} {shape:?} {pitch} {said:?}\n   {e}"));
                }
            }
        }
    }
    report("overlapping parts", built, &refused, &bad);
    assert!(bad.is_empty());
}

// ---- Input that is no roof ----

use orbit_core::kinds::RoofEdge;

fn raw_part(points: &[V2], pitch: f64, plate: f64, overhang: f64, thickness: f64, kind: EdgeKind) -> RoofPart {
    let n = points.len();
    let edges: Vec<RoofEdge> = (0..n)
        .map(|i| RoofEdge {
            kind,
            label: None,
            a: points[i],
            b: points[(i + 1) % n],
            plate,
            pitch,
            upper: None,
            overhang,
            over: Vec::new(),
        })
        .collect();
    RoofPart::from_edges(MAIN, edges, thickness)
}

#[test]
fn parts_that_are_no_roof_do_not_panic() {
    let sq = [v(0.0, 0.0), v(4.0, 0.0), v(4.0, 3.0), v(0.0, 3.0)];
    let nan = f64::NAN;
    let inf = f64::INFINITY;
    let mut shapes: Vec<(&str, Vec<V2>)> = vec![
        ("square", sq.to_vec()),
        ("clockwise", sq.iter().rev().copied().collect()),
        ("two points", vec![v(0.0, 0.0), v(4.0, 0.0)]),
        ("one point", vec![v(0.0, 0.0)]),
        ("none", vec![]),
        ("all one point", vec![v(1.0, 1.0); 4]),
        ("collinear", vec![v(0.0, 0.0), v(1.0, 0.0), v(2.0, 0.0), v(3.0, 0.0)]),
        ("nan", vec![v(0.0, 0.0), v(nan, 0.0), v(4.0, 3.0), v(0.0, 3.0)]),
        ("infinite", vec![v(0.0, 0.0), v(inf, 0.0), v(4.0, 3.0), v(0.0, 3.0)]),
        ("far", vec![v(9000.0, 0.0), v(9004.0, 0.0), v(9004.0, 3.0), v(9000.0, 3.0)]),
        ("at the edge of the world", vec![v(8188.0, 0.0), v(8192.0, 0.0), v(8192.0, 3.0), v(8188.0, 3.0)]),
        ("bow tie", vec![v(0.0, 0.0), v(4.0, 3.0), v(4.0, 0.0), v(0.0, 3.0)]),
        ("tiny", vec![v(0.0, 0.0), v(1e-7, 0.0), v(1e-7, 1e-7), v(0.0, 1e-7)]),
        ("sliver", vec![v(0.0, 0.0), v(4.0, 0.0), v(4.0, 5e-4), v(0.0, 5e-4)]),
    ];
    shapes.push(("twice round", sq.iter().chain(sq.iter()).copied().collect()));
    let mut panics = Vec::new();
    for (name, pts) in &shapes {
        for (pitch, plate, overhang, thickness) in [
            (0.75, 3.0, 0.3, 0.25),
            (0.0, 3.0, 0.3, 0.25),
            (-0.75, 3.0, 0.3, 0.25),
            (nan, 3.0, 0.3, 0.25),
            (inf, 3.0, 0.3, 0.25),
            (1e9, 3.0, 0.3, 0.25),
            (1e-9, 3.0, 0.3, 0.25),
            (0.75, nan, 0.3, 0.25),
            (0.75, 1e6, 0.3, 0.25),
            (0.75, 3.0, nan, 0.25),
            (0.75, 3.0, -1.0, 0.25),
            (0.75, 3.0, 1e5, 0.25),
            (0.75, 3.0, 0.3, 0.0),
            (0.75, 3.0, 0.3, -0.25),
            (0.75, 3.0, 0.3, nan),
            (0.75, 3.0, 0.3, 1e-7),
            (0.75, 3.0, 0.3, 1e6),
        ] {
            for kind in [EdgeKind::Eave, EdgeKind::Gable, EdgeKind::Open, EdgeKind::Abut] {
                let what = format!("{name} pitch {pitch} plate {plate} overhang {overhang} T {thickness} {kind:?}");
                let pts = pts.clone();
                let r = std::panic::catch_unwind(move || {
                    let p = raw_part(&pts, pitch, plate, overhang, thickness, kind);
                    let parts = vec![p.clone(), p];
                    // Parts that leave the world are refused, which is no panic.
                    let cells = orbit_core::kinds::roof::cells::assembly_cells(&parts);
                    let _ = orbit_core::kinds::roof::cells::cover(&parts);
                    let _ = soffit(&parts, &block(1.0, 1.0, 2.0, 2.0).pts);
                    let _ = cap_prism(&block(1.0, 1.0, 2.0, 2.0), 0.0, 3.0, &parts);
                    let _ = host_yield(&parts, &Aabb { min: V3::new(0.0, 0.0, 0.0), max: V3::new(1.0, 1.0, 9.0) });
                    cells.map_or(0, |b| b.cells.len())
                });
                if r.is_err() {
                    panics.push(what);
                }
            }
        }
    }
    for p in &panics {
        eprintln!("panic: {p}");
    }
    eprintln!("{} panics", panics.len());
    assert!(panics.is_empty());
}

// ---- Walls on one line, at an angle ----

/// A rectilinear plan drawn along the direction (c, s) / hypot: the corners are exact in the reals, and typed in decimals.
fn along(pts: &[(f64, f64)], c: f64, s: f64, unit: f64) -> Vec<V2> {
    let h = (c * c + s * s).sqrt();
    pts.iter().map(|p| v((p.0 * c - p.1 * s) / h * unit, (p.0 * s + p.1 * c) / h * unit)).collect()
}

// ---- The same checks as numbers ----

struct Audit {
    faults: Option<String>,
    /// m3 in `dropped`.
    dropped: f64,
    /// The most that the solid on a vertical line is short of `[U, Tt]`, in metres, and where: from the planes alone.
    worst: (f64, V2),
    cells: usize,
    parts: usize,
}

fn audit(l: &RoofLayout, b: &Settled) -> Audit {
    let mut a = Audit {
        faults: faults(&b.cells).err(),
        dropped: b.dropped_volume(),
        worst: (0.0, v(0.0, 0.0)),
        cells: b.cells.len(),
        parts: l.parts.len(),
    };
    for q in samples(&l.outline.pts, 1.0, 60) {
        let border = l
            .parts
            .iter()
            .flat_map(|p| std::iter::once(&p.footprint).chain(p.beyond()))
            .any(|p| to_boundary(p, q) < 2.0 * T_IN);
        if border {
            continue;
        }
        if let Some((u, t)) = shell_at(&l.parts, q) {
            let filled: f64 = column(&b.cells, q).iter().map(|g| g.1 - g.0).sum();
            let off = ((t - u) - filled).abs();
            if off > a.worst.0 {
                a.worst = (off, q);
            }
        }
    }
    a
}

// ---- Skylights on every kind of face (6.8) ----

/// Whether the grown rectangle lies in the face's plane as the assembly trims it, on the top surface and on the underside:
/// decided from `[U, Tt]` alone, on a grid of points.
fn rect_on_face(l: &RoofLayout, f: &orbit_core::kinds::RoofFace, r: &FaceRect, margin: f64, n: usize) -> bool {
    let t = l.parts[f.part as usize].thickness;
    for under in [false, true] {
        for i in 0..=n {
            for j in 0..=n {
                let u = r.u - margin + (r.width + 2.0 * margin) * i as f64 / n as f64;
                let w = r.v - margin + (r.height + 2.0 * margin) * j as f64 / n as f64;
                let p = f.frame.point(V3::new(u, w, if under { -t } else { 0.0 }));
                let on = match shell_at(&l.parts, v(p.x, p.y)) {
                    None => false,
                    Some((lo, hi)) => ((if under { lo } else { hi }) - p.z).abs() < 2e-6,
                };
                if !on {
                    return false;
                }
            }
        }
    }
    true
}

fn skylight_hosts() -> Vec<(String, RoofLayout)> {
    let mut all = Vec::new();
    for (k, frame) in [Frame::WORLD, turned(0.4, false, (3.0, -7.0)), turned(2.1, true, (-11.0, 4.0))].into_iter().enumerate() {
        for shape in [RoofShape::Gable, RoofShape::Hip, RoofShape::Gambrel, RoofShape::Mansard, RoofShape::Shed, RoofShape::Flat] {
            for thick in [0.25, 0.4] {
                let mut s = if matches!(shape, RoofShape::Gambrel | RoofShape::Mansard | RoofShape::Flat) { RoofSpec::new(shape) } else { spec(shape, 0.75) };
                s.thickness = thick;
                let m = RoofMember { frame, ..RoofMember::new(MAIN, "h", rect(11.0, 8.0, 3.0), s) };
                all.push((format!("{shape:?} T {thick} frame {k}"), built(&[m]).layout));
            }
        }
        let m = RoofMember { frame, ..RoofMember::new(MAIN, "h", outline(&L, 3.0), spec(RoofShape::Hip, 0.75)) };
        all.push((format!("L hip frame {k}"), built(&[m]).layout));
    }
    all.push(("cross gable".into(), cross_gable(&MODEL_B).layout));
    all
}

#[test]
fn skylights_on_every_kind_of_face_follow_the_margin_rule() {
    let hosts = skylight_hosts();
    let shells: Vec<Settled> = hosts.iter().map(|(_, l)| assembly_cells(&l.parts)).collect();
    let mut rng = Rng(91);
    let (mut placed, mut refused, mut other) = (0, 0, std::collections::BTreeMap::new());
    let mut bad = Vec::new();
    let mut k = 0;
    while placed < cases() * 5 && k < cases() * 200 {
        k += 1;
        let i = (rng.next() % hosts.len() as u64) as usize;
        let (name, l) = &hosts[i];
        let f = &l.faces[(rng.next() % l.faces.len() as u64) as usize];
        let Some(extent) = face_extent(l, f) else {
            bad.push(format!("{name} face {:?}: no extent", f.label));
            continue;
        };
        let r = FaceRect {
            u: rng.range(-0.2, extent.x),
            v: rng.range(-0.3, extent.y),
            width: rng.pick(&[0.4, 0.78, 1.2, 2.0]),
            height: rng.pick(&[0.4, 0.98, 1.4]),
        };
        let what = format!("{name} face {:?} part {} {r:?}", f.label, f.part);
        match place_skylight(l, f, &r, &InTheWay::default()) {
            Err(e) if e.code == orbit_core::diag::codes::E_SKYLIGHT_OFF_FACE => {
                refused += 1;
                if rect_on_face(l, f, &r, 0.104, 24) {
                    bad.push(format!("{what}\n   refused, and it lies 104 mm inside on both surfaces: {}", e.message));
                }
            }
            Err(e) => *other.entry(e.code).or_insert(0) += 1,
            Ok(()) => {
                placed += 1;
                if !rect_on_face(l, f, &r, 0.096, 24) {
                    bad.push(format!("{what}\n   accepted, and it does not lie 96 mm inside on both surfaces"));
                    continue;
                }
                let Some(void) = skylight_void(l, f, &r) else {
                    bad.push(format!("{what}\n   no void"));
                    continue;
                };
                match cut_or(&shells[i].cells, &[void]) {
                    Err(e) => bad.push(format!("{what}\n   {e}")),
                    Ok((kept, removed)) => {
                        let t = l.parts[f.part as usize].thickness;
                        let (got, want) = (total(&removed), r.width * r.height * t);
                        if (got - want).abs() > 2e-5 + 1e-4 * want {
                            bad.push(format!("{what}\n   {got} m3 removed, not {want}"));
                        } else if kept.dropped_volume() > 1e-6 {
                            bad.push(format!("{what}\n   {} m3 dropped", kept.dropped_volume()));
                        }
                    }
                }
            }
        }
    }
    for b in &bad {
        eprintln!("{}", b.chars().take(500).collect::<String>());
    }
    eprintln!("{placed} placed, {refused} refused, others {other:?}, {} bad", bad.len());
    assert!(bad.is_empty());
}

// ---- Blocks through the roof (4.5) ----

/// The stretch of the vertical line through `q` inside a convex region, from its planes alone.
fn line_in(r: &ConvexRegion, q: V2) -> Option<(f64, f64)> {
    let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
    for p in &r.planes {
        let rest = p.d - p.n.x * q.x - p.n.y * q.y;
        if p.n.z.abs() < 1e-12 {
            if rest < 0.0 {
                return None;
            }
        } else if p.n.z > 0.0 {
            hi = hi.min(rest / p.n.z);
        } else {
            lo = lo.max(rest / p.n.z);
        }
    }
    (hi > lo).then_some((lo, hi))
}

/// `[u, t]` less the stretches, as intervals longer than a hair.
fn less(u: f64, t: f64, gone: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut left = vec![(u, t)];
    for g in gone {
        left = left
            .into_iter()
            .flat_map(|(a, b)| [(a, b.min(g.0)), (a.max(g.1), b)])
            .filter(|(a, b)| b - a > 2e-5)
            .collect();
    }
    left.sort_by(|a, b| a.0.total_cmp(&b.0));
    left
}

/// How near the plan point is to an upright plane of a region, or to where two of its sloping planes cross: there the
/// vertical line may graze the region.
fn grazes(r: &ConvexRegion, q: V2) -> bool {
    r.planes.iter().any(|p| {
        let h = (p.n.x * p.n.x + p.n.y * p.n.y).sqrt();
        p.n.z.abs() < 1e-9 && ((p.d - p.n.x * q.x - p.n.y * q.y) / h).abs() < 1e-3
    })
}

#[test]
fn blocks_through_the_roof_take_their_passage_and_no_more() {
    let hosts = skylight_hosts();
    let shells: Vec<Settled> = hosts.iter().map(|(_, l)| assembly_cells(&l.parts)).collect();
    let mut rng = Rng(101);
    let mut bad = Vec::new();
    let mut done = 0;
    for _ in 0..cases() * 3 {
        let i = (rng.next() % hosts.len() as u64) as usize;
        let (name, l) = &hosts[i];
        let around = orbit_core::Rect2::from_points(l.outline.pts.iter().copied());
        let c = v(rng.range(around.min.x, around.max.x), rng.range(around.min.y, around.max.y));
        let turn = rng.pick(&[0.0, 0.0, 0.3, std::f64::consts::FRAC_PI_4, 1.1]);
        let (w, d) = (rng.range(0.3, 1.6), rng.range(0.3, 1.2));
        let plan = rect_at(c, w, d, turn);
        let Some((u, t)) = shell_at(&l.parts, c) else { continue };
        // Through the whole roof, or ending inside the shell, or below it.
        let top = rng.pick(&[t + 2.0, (u + t) / 2.0, u + 0.01, t - 0.01, u - 0.5]);
        let clear = rng.pick(&[0.0, 0.0, 0.05, 0.3, 0.0005]);
        let mut block = prism(&path(&plan), 0.0, top).cells;
        if rng.next() % 3 == 0 {
            // A second cell beside the first: an L in plan.
            let side = rect_at(v(c.x + (w / 2.0 + 0.2) * turn.cos(), c.y + (w / 2.0 + 0.2) * turn.sin()), 0.4, d * 0.5, turn);
            block.extend(prism(&path(&side), 0.0, top + 0.3).cells);
        }
        let what = format!("{name} block at ({:.3}, {:.3}) {w:.3} x {d:.3} turned {turn} top {top:.4} clear {clear} cells {}", c.x, c.y, block.len());
        let claims = passage(&block, clear, &box_of(&shells[i].cells));
        let (kept, removed) = match cut_or(&shells[i].cells, &claims) {
            Ok(x) => x,
            Err(e) => {
                bad.push(format!("{what}\n   {e}"));
                continue;
            }
        };
        done += 1;
        if kept.dropped_volume() > 1e-6 {
            bad.push(format!("{what}\n   {} m3 dropped", kept.dropped_volume()));
            continue;
        }
        let was = total(&shells[i].cells);
        let now = total(&kept.cells) + total(&removed) + kept.dropped_volume();
        // A face may lie a lattice step from where it was asked for (12.3 G5: surface area times `T_VTX`).
        if (was - now).abs() > 2e-4 {
            bad.push(format!("{what}\n   volume {was} became {now}"));
            continue;
        }
        let near = orbit_core::Rect2::from_points(plan.iter().copied());
        let mut seen = 0;
        'points: for a in 0..40 {
            for b in 0..40 {
                let q = v(
                    near.min.x - 0.8 + (near.size().x + 1.6) * (a as f64 + 0.37) / 40.0,
                    near.min.y - 0.8 + (near.size().y + 1.6) * (b as f64 + 0.61) / 40.0,
                );
                let Some((u, t)) = shell_at(&l.parts, q) else { continue };
                let border = l.parts.iter().flat_map(|p| std::iter::once(&p.footprint).chain(p.beyond())).any(|p| to_boundary(p, q) < 2.0 * T_IN);
                if border || claims.iter().any(|r| grazes(r, q)) {
                    continue;
                }
                let gone: Vec<(f64, f64)> = claims.iter().filter_map(|r| line_in(r, q)).collect();
                let want = less(u, t, &gone);
                let got: Vec<(f64, f64)> = column(&kept.cells, q).into_iter().filter(|(a, b)| b - a > 2e-5).collect();
                let same = got.len() == want.len() && got.iter().zip(&want).all(|(g, w)| (g.0 - w.0).abs() < 1e-5 && (g.1 - w.1).abs() < 1e-5);
                if !same {
                    bad.push(format!("{what}\n   over {q:?}: {got:?}, not {want:?}"));
                    break 'points;
                }
                seen += 1;
            }
        }
        if seen == 0 {
            continue;
        }
    }
    for b in &bad {
        eprintln!("{}", b.chars().take(600).collect::<String>());
    }
    eprintln!("{done} blocks, {} bad", bad.len());
    assert!(bad.is_empty());
}

// ---- The same roof, said in another order ----

#[test]
fn the_same_roof_said_in_another_order_is_the_same() {
    let mut bad = Vec::new();
    // Twice the same: the same cells, bit for bit.
    for (name, pts) in rectilinear() {
        let p: Vec<V2> = pts.iter().map(|p| v(p.0, p.1)).collect();
        for shape in [RoofShape::Hip, RoofShape::Gable, RoofShape::Mansard] {
            let pitch = shape.default_pitch();
            let Ok(first) = hip_on(&p, pitch, shape) else { continue };
            let a = assembly_cells(&first.parts);
            let b = assembly_cells(&hip_on(&p, pitch, shape).unwrap().parts);
            if a.cells != b.cells {
                bad.push(format!("{name} {shape:?}: two runs differ"));
            }
            // From every starting corner: the same surfaces and the same solid.
            for k in 1..p.len() {
                let mut q = p.clone();
                q.rotate_left(k);
                match hip_on(&q, pitch, shape) {
                    Err(e) => bad.push(format!("{name} {shape:?} from corner {k}: refused {e}")),
                    Ok(l) => {
                        let c = assembly_cells(&l.parts);
                        if let Err(e) = wrong(&l, &c, false) {
                            bad.push(format!("{name} {shape:?} from corner {k}: {e}"));
                        }
                        for s in samples(&p, 1.0, 24) {
                            let (x, y) = (shell_at(&first.parts, s), shell_at(&l.parts, s));
                            let same = match (x, y) {
                                (None, None) => true,
                                (Some(x), Some(y)) => (x.0 - y.0).abs() < 1e-9 && (x.1 - y.1).abs() < 1e-9,
                                _ => first.parts.iter().chain(&l.parts).flat_map(|p| std::iter::once(&p.footprint).chain(p.beyond())).any(|p| to_boundary(p, s) < 2.0 * T_IN),
                            };
                            if !same {
                                bad.push(format!("{name} {shape:?} from corner {k}: {x:?} and {y:?} over {s:?}"));
                                break;
                            }
                        }
                        if (total(&a.cells) - total(&c.cells)).abs() > 1e-4 {
                            bad.push(format!("{name} {shape:?} from corner {k}: volume {} and {}", total(&a.cells), total(&c.cells)));
                        }
                    }
                }
            }
        }
    }
    // Members in the other order.
    let (main, wing) = (big(), front(&MODEL_B));
    let one = built(&[main.clone(), wing.clone()]).layout;
    match assemble(&[wing, main]) {
        Err(e) => bad.push(format!("wing first: refused {e}")),
        Ok(two) => {
            let (a, b) = (assembly_cells(&one.parts), assembly_cells(&two.layout.parts));
            if let Err(e) = wrong(&two.layout, &b, true) {
                bad.push(format!("wing first: {e}"));
            }
            if (total(&a.cells) - total(&b.cells)).abs() > 1e-4 {
                bad.push(format!("wing first: volume {} and {}", total(&a.cells), total(&b.cells)));
            }
            for s in samples(&one.outline.pts, 1.0, 30) {
                let (x, y) = (shell_at(&one.parts, s), shell_at(&two.layout.parts, s));
                if x.map(|x| (x.0 * 1e7).round()) != y.map(|y| (y.0 * 1e7).round()) {
                    bad.push(format!("wing first: {x:?} and {y:?} over {s:?}"));
                    break;
                }
            }
        }
    }
    for b in &bad {
        eprintln!("{}", b.chars().take(400).collect::<String>());
    }
    eprintln!("{} bad", bad.len());
    assert!(bad.is_empty());
}

// ---- Messages in the units of the document ----

use orbit_core::kinds::roof::text::METRIC;
use orbit_core::units::{LengthFormat, UnitPolicy, UnitSystem};

const FEET: UnitPolicy = UnitPolicy {
    primary: LengthFormat { system: UnitSystem::Imperial, ..METRIC.primary },
    secondary: Some(METRIC.primary),
    ..METRIC
};

// ---- Edges with settings of their own ----

#[test]
fn edges_with_settings_of_their_own_fill_the_layout() {
    let mut rng = Rng(111);
    let (mut built, mut refused, mut bad) = (0, std::collections::BTreeMap::new(), Vec::new());
    let plans: Vec<Vec<(f64, f64)>> = vec![
        vec![(0.0, 0.0), (9.0, 0.0), (9.0, 6.0), (0.0, 6.0)],
        PENTAGON.to_vec(),
        L.to_vec(),
        vec![(0.0, 0.0), (7.0, -1.0), (10.0, 3.0), (6.0, 8.0), (-1.0, 5.0)],
    ];
    let mut k = 0;
    while built < cases() * 4 && k < cases() * 200 {
        k += 1;
        let seed = rng.0;
        let pts = &plans[(rng.next() % plans.len() as u64) as usize];
        let mut o = outline(pts, 3.0);
        let mut said = Vec::new();
        for (i, e) in o.iter_mut().enumerate() {
            if rng.next() % 3 == 0 {
                e.set.kind = Some(rng.pick(&[EdgeKind::Eave, EdgeKind::Gable, EdgeKind::Open, EdgeKind::Abut]));
            }
            if rng.next() % 3 == 0 {
                e.set.pitch = Some(rng.pick(&[0.5, 1.0, 1.5, 0.25]));
            }
            if rng.next() % 4 == 0 {
                e.set.plate = Some(rng.pick(&[3.0, 3.4, 2.7]));
            }
            if rng.next() % 3 == 0 {
                e.set.overhang = Some(rng.pick(&[0.0, 0.6, 0.15]));
            }
            said.push((i, e.set.kind, e.set.plate, e.set.overhang));
        }
        let shape = rng.pick(&[RoofShape::Hip, RoofShape::Hip, RoofShape::Gable, RoofShape::Mansard]);
        let s = if shape == RoofShape::Mansard { RoofSpec::new(shape) } else { spec(shape, 0.75) };
        match assemble(&[RoofMember::new(MAIN, "r", o.clone(), s)]) {
            Err(e) => *refused.entry(e.code).or_insert(0) += 1,
            Ok(a) => {
                built += 1;
                let b = assembly_cells(&a.layout.parts);
                if let Err(e) = wrong(&a.layout, &b, false) {
                    bad.push(format!("seed {seed} {shape:?} {pts:?} {:?}\n   {e}", o.iter().map(|e| e.set.clone()).collect::<Vec<_>>()));
                }
            }
        }
    }
    report("edges with settings", built, &refused, &bad);
    assert!(bad.is_empty());
}

// ---- A plan with eight inside corners, the most 6.3 takes ----

/// A comb: a spine with `teeth` teeth, which has 2·(teeth − 1) inside corners.
fn comb(teeth: usize) -> Vec<V2> {
    let mut out = vec![v(0.0, 0.0), v(4.0 * teeth as f64 - 2.0, 0.0)];
    for t in (0..teeth).rev() {
        let (x, top) = (4.0 * t as f64, 7.0 + t as f64 * 0.5);
        out.extend([v(x + 2.0, top), v(x, top)]);
        if t > 0 {
            out.extend([v(x, 3.0), v(x - 2.0, 3.0)]);
        }
    }
    out
}

#[test]
fn a_plan_with_eight_inside_corners_is_built_whole_and_soon() {
    for teeth in [2usize, 3, 4, 5] {
        let started = std::time::Instant::now();
        let l = hip_on(&comb(teeth), 0.75, RoofShape::Hip).unwrap();
        let b = assembly_cells(&l.parts);
        let wall = cap_prism(&block(0.0, 0.0, 4.0 * teeth as f64 - 2.0, 0.2), 0.0, 3.0, &l.parts).unwrap();
        let took = started.elapsed();
        wrong(&l, &b, true).unwrap_or_else(|e| panic!("{teeth} teeth: {e}"));
        faults(&wall.shell.cells).unwrap_or_else(|e| panic!("{teeth} teeth, the wall: {e}"));
        // Measured: 6 parts, 70 tiles and 107 cells in 4 ms for five teeth, optimised.
        assert!(b.cells.len() <= 60 * teeth, "{teeth} teeth: {} cells", b.cells.len());
        assert!(took.as_secs_f64() < 5.0, "{teeth} teeth took {took:?}");
    }
}

// ==== Findings. Every test below failed when it was written. ====

/// 12.3 G5: "Dropped volume is at most 1 cm³ per body."
const G5_DROPPED: f64 = 1e-6;

/// What the checker would refuse a roof body for: an invariant of 5.5, or more dropped than G5 allows.
fn refused_by_the_checker(l: &RoofLayout, b: &Settled) -> Option<String> {
    let a = audit(l, b);
    if let Some(f) = a.faults {
        return Some(f);
    }
    (a.dropped > G5_DROPPED).then(|| {
        format!(
            "{:.0} cm3 dropped in {} parts and {} cells; the solid is {:.2} mm short of [U, Tt] over ({:.2}, {:.2})",
            a.dropped * 1e6,
            a.parts,
            a.cells,
            a.worst.0 * 1e3,
            a.worst.1.x,
            a.worst.1.y
        )
    })
}

// ---- Finding 1: walls on one line that is not an axis are said to cross (6.3; `pieces.rs::check_outline`) ----

/// Whether a polygon with whole-number corners runs counter-clockwise and no two of its edges that are not neighbours
/// share a point: exact, in integers.
fn simple_exact(p: &[(i64, i64)]) -> bool {
    type P = (i64, i64);
    let side = |a: P, b: P, c: P| ((b.0 - a.0) as i128 * (c.1 - a.1) as i128 - (b.1 - a.1) as i128 * (c.0 - a.0) as i128).signum();
    let between = |a: P, b: P, c: P| c.0 >= a.0.min(b.0) && c.0 <= a.0.max(b.0) && c.1 >= a.1.min(b.1) && c.1 <= a.1.max(b.1);
    let meet = |a: P, b: P, c: P, d: P| {
        let (s1, s2, s3, s4) = (side(a, b, c), side(a, b, d), side(c, d, a), side(c, d, b));
        (s1 * s2 < 0 && s3 * s4 < 0)
            || (s1 == 0 && between(a, b, c))
            || (s2 == 0 && between(a, b, d))
            || (s3 == 0 && between(c, d, a))
            || (s4 == 0 && between(c, d, b))
    };
    let n = p.len();
    let twice: i128 = (0..n).map(|i| p[i].0 as i128 * p[(i + 1) % n].1 as i128 - p[(i + 1) % n].0 as i128 * p[i].1 as i128).sum();
    let apart = |i: usize, j: usize| (i + 1) % n != j && (j + 1) % n != i;
    twice > 0 && (0..n).all(|i| (i + 1..n).filter(|j| apart(i, *j)).all(|j| !meet(p[i], p[(i + 1) % n], p[j], p[(j + 1) % n])))
}

/// A Z-shaped house whose walls run along (4, 3) and (−3, 4), every corner a whole number of decimetres. Its edges `e2`
/// and `e6` are on one line, 3 m apart. 6.3: the outline of a `flat` or `shed` roof "may be any simple polygon ... and no
/// outline is refused"; a hip takes any outline with at most 8 reflex corners.
#[test]
fn finding_1_a_z_plan_on_a_three_four_five_line_is_not_said_to_cross_itself() {
    let dm: [(i64, i64); 8] = [(0, 0), (64, 48), (40, 80), (80, 110), (50, 150), (-14, 102), (16, 62), (-24, 32)];
    assert!(simple_exact(&dm));
    let pts: Vec<(f64, f64)> = dm.iter().map(|p| (p.0 as f64 / 10.0, p.1 as f64 / 10.0)).collect();
    let mut refused = Vec::new();
    for shape in [RoofShape::Hip, RoofShape::Mansard, RoofShape::Shed, RoofShape::Flat] {
        let s = match shape {
            RoofShape::Hip => spec(shape, 0.75),
            RoofShape::Shed => spec(shape, 0.25),
            _ => RoofSpec::new(shape),
        };
        if let Err(e) = assemble(&[RoofMember::new(MAIN, "r", outline(&pts, 3.0), s)]) {
            if e.code == orbit_core::diag::codes::E_PATH {
                refused.push(format!("{shape:?}: {e}"));
            }
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
}

/// The same on every rectilinear plan of the track's own tests, drawn along six lines with whole-number direction and
/// scaled by a decimal: 288 plans, each simple by exact arithmetic before it is scaled.
#[test]
fn finding_1_plans_along_whole_number_directions_are_not_said_to_cross_themselves() {
    let (mut tried, mut refused) = (0, Vec::new());
    for (c, s) in [(4i64, 3i64), (3, 4), (12, 5), (1, 1), (24, 7), (15, 8)] {
        for (name, pts) in rectilinear() {
            assert!(pts.iter().all(|p| p.0.fract() == 0.0 && p.1.fract() == 0.0));
            let whole: Vec<(i64, i64)> = pts.iter().map(|p| (p.0 as i64 * c - p.1 as i64 * s, p.0 as i64 * s + p.1 as i64 * c)).collect();
            assert!(simple_exact(&whole), "{name}");
            for unit in [1.0, 0.1, 0.7, 0.3048, 1.1, 2.3] {
                tried += 1;
                let o: Vec<OutlineEdge> = along(&pts, c as f64, s as f64, unit).iter().map(|q| OutlineEdge::new(None, *q, 3.0)).collect();
                if let Err(e) = assemble(&[RoofMember::new(MAIN, "r", o, spec(RoofShape::Hip, 0.75))]) {
                    if e.code == orbit_core::diag::codes::E_PATH {
                        refused.push(format!("{name} along ({c}, {s}) x {unit}: {}", e.message));
                    }
                }
            }
        }
    }
    assert!(refused.is_empty(), "{} of {tried} simple plans refused: {refused:#?}", refused.len());
}

// ---- Finding 2: walls a little out of line give planes that are almost one plane, and a body the checker refuses ----

/// A rectangle of 8 m by 6 m whose south wall has a corner in its middle, 0.03 to 0.5 mm out of line: no outline edge is
/// short, and no corner is within `T_ON` of straight. The layout says nothing of it.
#[test]
fn finding_2_a_wall_bent_by_a_fraction_of_a_millimetre_keeps_its_roof() {
    let mut bad = Vec::new();
    for shape in [RoofShape::Hip, RoofShape::Mansard] {
        for dent in [0.00003, 0.0001, 0.0003, 0.0005] {
            for out in [-1.0, 1.0] {
                let pts = [v(0.0, 0.0), v(4.0, dent * out), v(8.0, 0.0), v(8.0, 6.0), v(0.0, 6.0)];
                let o: Vec<OutlineEdge> = pts.iter().map(|p| OutlineEdge::new(None, *p, 3.0)).collect();
                let a = assemble(&[RoofMember::new(MAIN, "r", o, spec(shape, shape.default_pitch()))]).unwrap();
                let b = assembly_cells(&a.layout.parts);
                if let Some(why) = refused_by_the_checker(&a.layout, &b) {
                    bad.push(format!("{shape:?}, bent {:+.2} mm, {} notes: {why}", dent * out * 1e3, a.notes.len()));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} of 16: {bad:#?}", bad.len());
}

/// Two houses drawn at an angle with their corners typed to the centimetre, as found by the test after this one.
#[test]
fn finding_2_plans_typed_at_an_angle_in_centimetres_have_sound_roofs() {
    let h = [(9.82, 1.14), (13.29, 3.14), (11.29, 6.61), (15.62, 9.11), (17.62, 5.64), (20.22, 7.14), (14.72, 16.67), (12.12, 15.17), (14.12, 11.71), (9.79, 9.21), (7.79, 12.67), (4.32, 10.67)];
    let plus = [(-15.15, -14.79), (-13.15, -11.32), (-16.62, -9.32), (-14.62, -5.86), (-17.22, -4.36), (-19.22, -7.82), (-22.68, -5.82), (-24.68, -9.29), (-21.22, -11.29), (-23.22, -14.75), (-20.62, -16.25), (-18.62, -12.79)];
    let mut bad = Vec::new();
    for (name, pts, shape, pitch) in [("an H at 30 degrees, hip", &h, RoofShape::Hip, 0.75), ("a plus at 60 degrees, mansard", &plus, RoofShape::Mansard, 3.0)] {
        let p: Vec<V2> = pts.iter().map(|p| v(p.0, p.1)).collect();
        let l = hip_on(&p, pitch, shape).unwrap();
        if let Some(why) = refused_by_the_checker(&l, &assembly_cells(&l.parts)) {
            bad.push(format!("{name}: {why}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The rectilinear plans of the track's own tests, turned by a round angle about a random point and typed to the
/// millimetre, the sixteenth of an inch, the centimetre and the tenth of a millimetre.
#[test]
fn finding_2_rectilinear_plans_turned_and_typed_to_the_millimetre_have_sound_roofs() {
    let mut said = Vec::new();
    let mut all_bad = 0;
    for (grid, name) in [(0.001, "1 mm"), (0.0254 / 16.0, "1/16 in"), (0.01, "1 cm"), (0.0001, "0.1 mm")] {
        let mut rng = Rng(81);
        let (mut built, mut crossing, mut bad) = (0, 0, Vec::new());
        let plans = rectilinear();
        let mut k = 0;
        while built < cases() * 2 && k < cases() * 40 {
            k += 1;
            let (plan, pts) = &plans[(rng.next() % plans.len() as u64) as usize];
            let turn = rng.pick(&[30.0f64, 45.0, 15.0, 22.5, 10.0, 60.0, 37.0, 5.0, 1.0]);
            let at = (rng.range(-20.0, 20.0), rng.range(-20.0, 20.0));
            let (sin, cos) = turn.to_radians().sin_cos();
            let snap = |x: f64| (x / grid).round() * grid;
            let turned: Vec<V2> = pts.iter().map(|p| v(snap(at.0 + p.0 * cos - p.1 * sin), snap(at.1 + p.0 * sin + p.1 * cos))).collect();
            let shape = rng.pick(&[RoofShape::Hip, RoofShape::Hip, RoofShape::Mansard]);
            let pitch = if shape == RoofShape::Mansard { 3.0 } else { rng.pick(&[0.5, 0.75, 1.0]) };
            match hip_on(&turned, pitch, shape) {
                // Finding 1's.
                Err(e) if e.starts_with("E-PATH") => crossing += 1,
                Err(e) => bad.push(format!("{plan} {shape:?} {pitch} at {turn} degrees: refused {e}")),
                Ok(l) => {
                    built += 1;
                    if let Some(why) = refused_by_the_checker(&l, &assembly_cells(&l.parts)) {
                        bad.push(format!("{plan} {shape:?} {pitch} at {turn} degrees, {turned:?}\n   {why}"));
                    }
                }
            }
        }
        for b in bad.iter().take(3) {
            eprintln!("{}", b.chars().take(900).collect::<String>());
        }
        said.push(format!("typed to {name}: {} of {built} roofs refused by the checker ({crossing} more refused as crossing)", bad.len()));
        all_bad += bad.len();
    }
    assert_eq!(all_bad, 0, "{said:#?}");
}

/// The same cause without a bent wall: the two planes of a mansard or gambrel edge 0.004 rad apart.
#[test]
fn finding_2_a_two_pitch_roof_whose_planes_are_almost_one_keeps_its_roof() {
    let mut bad = Vec::new();
    for (name, pts) in [("L", L.to_vec()), ("pentagon", PENTAGON.to_vec())] {
        for shape in [RoofShape::Mansard, RoofShape::Gambrel] {
            for thickness in [0.01, 0.25] {
                let mut s = spec(shape, 0.005);
                s.upper_pitch = Some(0.00125);
                s.thickness = thickness;
                let Ok(a) = assemble(&[RoofMember::new(MAIN, "r", outline(&pts, 3.0), s)]) else { continue };
                if let Some(why) = refused_by_the_checker(&a.layout, &assembly_cells(&a.layout.parts)) {
                    bad.push(format!("{name} {shape:?} T {thickness}: {why}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

// ---- Finding 3: the commonest refusal of a gable still speaks metres in a document in feet (`pieces.rs::too_complex`) ----

#[test]
fn finding_3_a_gable_refused_in_a_document_in_feet_names_its_piece_in_feet() {
    let z = rectilinear().into_iter().find(|p| p.0 == "Z").unwrap().1;
    let s = RoofSpec { units: FEET, ..spec(RoofShape::Gable, 0.75) };
    let e = assemble(&[RoofMember::new(MAIN, "r", outline(&z, 9.0 * FT), s)]).unwrap_err();
    assert_eq!(e.code, orbit_core::diag::codes::E_ROOF_GABLE_COMPLEX);
    // As `roof_units.rs` asks of every other message.
    assert!(!e.message.contains(" m ") && !e.message.contains(" m,"), "{}", e.message);
}

// ---- Finding 4: at the edge of the world a roof loses cells and says nothing (`cells.rs::body_over`) ----

/// The walls are inside the world (`assemble` accepts the outline), and so is every point of the roof in the last two
/// cases. Where a tile's prism, with its auxiliary floor and ceiling 1 m beyond the roof, leaves the world, `body_over`
/// returns nothing for it: no error, nothing in `dropped`. A roof is whole, or it is refused.
#[test]
fn finding_4_a_roof_at_the_edge_of_the_world_is_whole_or_refused() {
    let mut bad = Vec::new();
    for (x1, plate) in [(8191.9, 3.0), (8000.0, 8188.0), (8000.0, 8184.0)] {
        let pts = [(x1 - 9.0, 0.0), (x1, 0.0), (x1, 6.0), (x1 - 9.0, 6.0)];
        let Ok(a) = assemble(&[RoofMember::new(MAIN, "r", outline(&pts, plate), spec(RoofShape::Hip, 0.75))]) else { continue };
        let b = assembly_cells(&a.layout.parts);
        let (got, want) = (total(&b.cells) + b.dropped_volume(), volume_of(&a.layout.parts));
        if (got - want).abs() > 1e-3 {
            let top = samples(&a.layout.outline.pts, 1.0, 20).into_iter().filter_map(|q| shell_at(&a.layout.parts, q)).map(|s| s.1).fold(plate, f64::max);
            bad.push(format!("walls to x = {x1} m, plate {plate} m, top {top:.2} m: {got:.3} m3 of {want:.3} m3 in the cells"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
