//! The vertical rule as far as it is a matter of numbers (4.1, 4.4, 4.5): what an automatic top resolves to, segment by
//! segment, what is said of it, and what a block may stand on. On the kinds of `house.rs`: a floor there is 25 cm thick with
//! its top at its level, a flat roof lies on the highest of its walls.

mod engine_common;
use engine_common::house::house;
use engine_common::*;

use orbit_core::diag::{codes, Diag, Severity};
use orbit_core::eval::Model;
use orbit_core::value::Value;

fn read(text: &str) -> (Site, std::sync::Arc<Model>) {
    let mut s = Site::with(house(), text);
    let m = s.model();
    (s, m)
}

/// The top of `of`, as another block reads it, and all that was said.
fn top(text: &str, of: &str) -> (f64, Vec<Diag>) {
    let text = format!("{text}probe q at (90m, 90m) {{ elev: {of}.top }}\n");
    let (s, m) = read(&text);
    let row = m.presentations.get(&inst(&m, "q")).unwrap_or_else(|| panic!("{text}\n{}", s.told(&m)));
    match row.row.iter().find(|(n, _)| &**n == "elev") {
        Some((_, Value::Elev(z))) => (*z, m.diags.clone()),
        other => panic!("{text}\n{other:?}\n{}", s.told(&m)),
    }
}

/// Each row: the text, the block, its top, and whether a level (`L`), a cover (`U`) or nothing (`-`) gave it, by name.
fn tops(rows: &[(&str, &str, f64, &str)]) {
    for (text, of, want, by) in rows {
        let (z, said) = top(text, of);
        assert!((z - want).abs() < 1e-9, "{text}{of}.top is {z}, not {want}");
        let wrong: Vec<_> = said.iter().filter(|d| d.severity == Severity::Error).collect();
        assert!(wrong.is_empty(), "{text}{wrong:?}");
        let of_it = |code: &str| said.iter().find(|d| d.code == code && by.len() > 1 && d.message.contains(&by[1..]));
        match by.chars().next() {
            Some('L') => assert!(of_it(codes::N_AUTO_LEVEL).is_some(), "{text}{said:?}"),
            Some('U') => assert!(of_it(codes::N_AUTO_UNDER).is_some(), "{text}{said:?}"),
            _ => {}
        }
    }
}

const TWO: &str = "level ground at 0\nlevel first at ground + 3m\n";
const ONE: &str = "level ground at 0\n";
const RING: &str = "along rect(10m, 8m)";

// ---- 4.5 rule 2 ----

#[test]
fn a_wall_stops_at_the_next_level() {
    tops(&[
        (&format!("{TWO}wall w on ground {RING}\n"), "w", 3.0, "L`first`"),
        (&format!("{TWO}wall w on first {RING}\n"), "w", 5.7, "-"),
        (&format!("{ONE}wall w on ground {RING}\n"), "w", 2.7, "-"),
        // A level that is no storey does not count.
        (&format!("{ONE}level half at 1.5m {{ storey: false }}\nwall w on ground {RING}\n"), "w", 2.7, "-"),
        // Nor does the one that it stands on, or one below.
        (&format!("level low at -3m\n{TWO}wall w on ground {RING}\n"), "w", 3.0, "L`first`"),
        (&format!("{TWO}wall w on ground {RING} {{ base: ground + 1m }}\n"), "w", 3.0, "L`first`"),
        (&format!("{TWO}wall w on ground {RING} {{ height: 5m }}\n"), "w", 5.0, "-"),
        (&format!("{TWO}wall w on ground {RING} {{ top: first + 1m }}\n"), "w", 4.0, "-"),
    ]);
}

/// Only a kind with an enclosing role stops at a level: a column goes on past it.
#[test]
fn a_column_carries_what_is_over_it() {
    let floor = "floor f on first { outline: rect(10m, 8m) }\n";
    let column = "column c on ground at (5m, 4m)\n";
    tops(&[
        (&format!("{TWO}{column}"), "c", 2.7, "-"),
        (&format!("{TWO}{floor}{column}"), "c", 2.75, "U`f`"),
        // "A pier on a stream bed rises to the tray above it and not to a datum it happens to pass."
        (&format!("level bed at -4m\n{TWO}{floor}column c on bed at (5m, 4m)\n"), "c", 2.75, "U`f`"),
        // Beside the tray there is nothing over it, and half under its edge it is not under it.
        (&format!("{TWO}{floor}column c on ground at (12m, 4m)\n"), "c", 2.7, "-"),
        (&format!("{TWO}{floor}column c on ground at (10m, 4m)\n"), "c", 2.7, "-"),
        // The lowest of two, and none that is not above its foot.
        (&format!("{TWO}level second at 6m\nfloor g on second {{ outline: rect(10m, 8m) }}\n{floor}{column}"), "c", 2.75, "U`f`"),
        (
            &format!("{TWO}level second at 6m\nfloor g on second {{ outline: rect(10m, 8m) }}\n{floor}column c on first at (5m, 4m)\n"),
            "c",
            5.75,
            "U`g`",
        ),
    ]);
}

/// "For an enclosing member a floor whose outline is `auto` is not [counted] … it cannot also set their height." For a column
/// it is.
#[test]
fn an_automatic_floor() {
    let house = format!("{TWO}wall w on ground {RING}\nfloor f on first\ncolumn c on ground at (5m, 4m)\n");
    tops(&[(&house, "w", 3.0, "L`first`"), (&house, "c", 2.75, "U`f`")]);
    // With a written outline it is over the wall.
    let written = house.replace("floor f on first", "floor f on first { outline: rect(10m, 8m) }");
    tops(&[(&written, "w", 2.75, "U`f`")]);
}

/// "`lower` stops at `first` by the level rule although the roof is over it; and the same with `wall upper on lower`."
#[test]
fn two_rings_with_no_tops() {
    for on in ["first", "lower"] {
        let text = format!(
            "{TWO}wall lower on ground {RING}\nwall upper on {on} {{ along: rect(10m, 8m) }}\nfloor f0 on ground\n\
             floor f1 on first\nroof r on [upper]\nwall p0 on ground from (3m, 1m) to (3m, 7m)\n\
             wall p1 on first from (3m, 1m) to (3m, 7m)\n"
        );
        tops(&[
            (&text, "lower", 3.0, "L`first`"),
            // "A roof never caps the walls it rests on."
            (&text, "upper", 5.7, "-"),
            (&text, "p0", 3.0, "L`first`"),
            (&text, "p1", 5.7, "U`r`"),
        ]);
    }
}

/// "A cover that stands on this block, directly or through other blocks standing on it", and "any other member of that
/// cover's roof assembly".
#[test]
fn covers_that_rest_on_the_block() {
    let through = format!(
        "{ONE}column c on ground at (5m, 4m)\nbox cap on c {{ size: (1m, 1m, 20cm) }}\n\
         roof r on [cap] {{ outline: rect(10m, 8m) }}\n"
    );
    tops(&[(&through, "c", 2.7, "-")]);
    // The main roof lies over the wing too, 2.5 m up.
    let wing = |joins: &str| {
        format!(
            "{ONE}wall main on ground {RING} {{ height: 2.5m }}\nroof over on [main] {{ outline: rect(14m, 8m) }}\n\
             wall wing on ground along polyline((11m, 1m), (13m, 1m), (13m, 5m))\n\
             roof low on [wing] {{ outline: rect(3m, 5m, at: (10.5m, 0.5m)){joins} }}\n"
        )
    };
    tops(&[(&wing(""), "wing", 2.5, "U`over`"), (&wing(", joins: over"), "wing", 2.7, "-")]);
}

/// A `Trim` block takes "the highest point of the underside over the segment", and is cut to it later.
#[test]
fn under_a_slope() {
    // 3 m up at x = 0, and half a metre more for each metre.
    let shed = "roof r on eave { outline: rect(10m, 8m), shape: shed }\n";
    let text = format!("{ONE}level eave at 3m {{ storey: false }}\n{shed}wall w on ground from (2m, 1m) to (6m, 1m)\n");
    let (z, said) = top(&text, "w");
    assert!((z - 6.0).abs() < 1e-5, "{z}");
    assert!(said.iter().all(|d| d.severity != Severity::Error), "{said:?}");
    // It follows the slope: 4 m high at x = 2 m and 6 m at x = 6 m, 4 m long and 20 cm thick.
    let (_, m) = read(&text);
    let volume: f64 = body(&m, "w").cells.iter().map(|c| c.volume()).sum();
    assert!((volume - 5.0 * 4.0 * 0.2).abs() < 1e-4, "{volume}");
    // A glazing is not sawn off.
    let glazed = text.replace("wall w", "glazing w");
    let (mut s, m) = read(&glazed);
    let found: Vec<_> = m.diags.iter().filter(|d| d.severity == Severity::Error).collect();
    assert_eq!(found.len(), 1, "{}", s.told(&m));
    assert_eq!(found[0].code, codes::E_UNDER_SLOPED);
    assert!(found[0].message.contains("4.000 m") && found[0].message.contains("6.000 m"), "{}", found[0].message);
    // Its fix states the head, at the lowest point.
    let ops = found[0].fixes[0].ops.clone();
    s.edit(ops);
    let m = s.check_scratch();
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{}", s.told(&m));
    let (low, high) = bounds(&m, "w");
    assert!((low.z, high.z) == (0.0, 4.0) || (high.z - 4.0).abs() < 1e-5, "{high:?}");
}

/// The base of a pitched roof is its plate, and the slope goes up from there: a block that stands above the plate, or above
/// the whole of what `Vertical` says of the roof (3 to 3.3 m), is under the slope all the same.
#[test]
fn under_a_slope_from_above_its_plate() {
    let shed = "roof r on eave { outline: rect(10m, 8m), shape: shed }\n";
    let eave = format!("{ONE}level eave at 3m {{ storey: false }}\nlevel loft at 3.5m\n{shed}");
    // The underside is 3 m up at x = 0 and half a metre more for each metre. A column is 30 cm square: 7.85 to 8.15 m.
    let column = |base: &str| format!("{eave}column c at (8m, 4m) {{ base: {base} }}\n");
    let mut wrong = Vec::new();
    for (text, of, want, volume_of) in [
        (column("3.2m"), "c", 7.075, 0.09 * 3.8),
        (column("3.4m"), "c", 7.075, 0.09 * 3.6),
        (column("5m"), "c", 7.075, 0.09 * 2.0),
        // On the loft, 20 cm thick from x = 7.8 to 8 m.
        (format!("{eave}wall p on loft from (8m, 1m) to (8m, 5m)\n"), "p", 7.0, 4.0 * 0.2 * (6.95 - 3.5)),
    ] {
        let (s, m) = read(&text);
        let by_roof = said(&m, codes::N_AUTO_UNDER).iter().any(|t| t.contains("`r`"));
        let (high, v) = (bounds(&m, of).1.z, volume(&m, of));
        if (high - want).abs() > 2e-6 || (v - volume_of).abs() > 1e-4 || !by_roof {
            wrong.push(format!("{text}{high} {v}\n{}", s.told(&m)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // Where the block stands above the slope, the roof is not over it.
    let (z, _) = top(&column("7.5m"), "c");
    assert!((z - 10.2).abs() < 1e-9, "{z}");
}

/// A flat cover is looked at by its elevation alone: only the tray that may set the top is asked for its underside, in
/// whatever order the trays are written.
#[test]
fn only_the_lowest_tray_is_asked() {
    let trays: Vec<String> = (1..=12).map(|i| format!("floor f{i} on l{i} {{ outline: rect(8m, 6m) }}\n")).collect();
    let levels: String = (0..=12).map(|i| format!("level l{i} at {}m\n", 3 * i)).collect();
    for back in [false, true] {
        let mut trays = trays.clone();
        if back {
            trays.reverse();
        }
        let (s, m) = read(&format!("{levels}{}column c on l5 at (4m, 3m)\n", trays.concat()));
        assert!((bounds(&m, "c").1.z - 17.75).abs() < 2e-6);
        let asked: Vec<_> = s.ran().into_iter().filter(|q| q.starts_with("Soffit")).collect();
        assert!(asked.len() <= 2, "{asked:?}");
    }
    // Of two trays at one elevation the first in the document is named.
    let two = "level l at 3m\nfloor b on l { outline: rect(8m, 6m) }\nfloor a on l { outline: rect(9m, 6m) }\ncolumn c at (4m, 3m)\n";
    let (_, m) = read(two);
    assert!(said(&m, codes::N_AUTO_UNDER)[0].contains("`b`"));
}

/// "A cover that lies over only part of a segment sets no height … a partial cover lower than the resolved head is
/// `E-UNDER-PARTIAL`."
#[test]
fn a_partial_cover() {
    let over = |kind: &str, z: &str| {
        format!(
            "{TWO}level tray at {z} {{ storey: false }}\nfloor f on tray {{ outline: rect(4m, 2m, at: (-1m, -1m)) }}\n\
             {kind} w on ground from (0m, 0m) to (6m, 0m)\n"
        )
    };
    tops(&[(&over("wall", "2.5m"), "w", 3.0, "L`first`"), (&over("glazing", "3.5m"), "w", 3.0, "L`first`")]);
    let (mut s, m) = read(&over("glazing", "2.5m"));
    let found: Vec<_> = m.diags.iter().filter(|d| d.severity == Severity::Error).collect();
    assert_eq!(found.len(), 1, "{}", s.told(&m));
    assert_eq!(found[0].code, codes::E_UNDER_PARTIAL);
    assert!(found[0].message.contains("`f`") && found[0].message.contains("2.250 m"), "{}", found[0].message);
    let ops = found[0].fixes[0].ops.clone();
    s.edit(ops);
    let m = s.check_scratch();
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{}", s.told(&m));
    assert!((bounds(&m, "w").1.z - 2.25).abs() < 1e-5);
}

/// "Separately for each segment of a path kind": the tray is over the first of two.
#[test]
fn segments_resolve_one_by_one() {
    let text = format!(
        "{TWO}floor f on first {{ outline: rect(5m, 1m, at: (-50cm, -50cm)) }}\n\
         wall w on ground along polyline(quay: (0m, 0m), yard: (4m, 0m), (4m, 6m))\n"
    );
    let (z, said) = top(&text, "w");
    assert_eq!(z, 3.0, "the highest of them is the block's");
    let w = said.iter().find(|d| d.code == codes::W_CAP_PARTIAL).unwrap_or_else(|| panic!("{said:?}"));
    for part in ["`quay` at 2.750 m, under `f`", "`yard` at 3.000 m, at `first`"] {
        assert!(w.message.contains(part), "{}", w.message);
    }
    assert!(w.fixes[0].title.contains("3m"), "{:?}", w.fixes);
    // Each is built to its own top, and the end of the second that the tray lies over, up to y = 50 cm, stops under it.
    let (mut s, m) = read(&text);
    for c in &body(&m, "w").cells {
        let b = c.aabb();
        let want = if c.tag.part == 1 && b.max.y > 0.6 { 3.0 } else { 2.75 };
        assert!((b.max.z - want).abs() < 1e-5, "{b:?}");
    }
    let ops = m.diags.iter().find(|d| d.code == codes::W_CAP_PARTIAL).unwrap().fixes[0].ops.clone();
    s.edit(ops);
    let m = s.check_scratch();
    assert!(m.diags.iter().all(|d| d.code != codes::W_CAP_PARTIAL), "{}", s.told(&m));
    // "A wall with `top: second` under a tray whose top is at `second` ends at the tray's underside" (rule 3).
    let quay = body(&m, "w").cells.iter().filter(|c| c.tag.part == 0).map(|c| c.aabb().max.z);
    assert!((quay.fold(0.0, f64::max) - 2.75).abs() < 1e-5);
    s.set("w", "automatic", Some("through"));
    assert!((bounds(&s.check_scratch(), "w").1.z - 3.0).abs() < 1e-5);
    // `edges: { north: { top: 2.4m } }` changes one segment.
    let (_, m) = read(&text.replace("(4m, 6m))", "(4m, 6m)) { first: 2m }"));
    let quay = body(&m, "w").cells.iter().filter(|c| c.tag.part == 0).map(|c| c.aabb().max.z);
    assert!((quay.fold(0.0, f64::max) - 2.0).abs() < 1e-5);
}

/// `through` keeps passing and switches off capping: an `auto` top then resolves by the level or the default height alone.
#[test]
fn the_opt_out() {
    let text = |kind: &str, how: &str| {
        format!(
            "{TWO}floor f on first {{ outline: rect(10m, 8m) }}\n{kind} on ground {} {{ automatic: {how} }}\n",
            if kind == "wall w" { "from (1m, 1m) to (5m, 1m)" } else { "at (5m, 4m)" }
        )
    };
    tops(&[
        (&text("wall w", "all"), "w", 2.75, "U`f`"),
        (&text("wall w", "under"), "w", 2.75, "U`f`"),
        (&text("wall w", "through"), "w", 3.0, "L`first`"),
        (&text("wall w", "none"), "w", 3.0, "L`first`"),
        (&text("column w", "all"), "w", 2.75, "U`f`"),
        (&text("column w", "through"), "w", 2.7, "-"),
        (&text("column w", "none"), "w", 2.7, "-"),
    ]);
}

/// A cover that is named sets the top also where the rule would not have taken it.
#[test]
fn a_declared_cover() {
    let text = format!(
        "{TWO}level high at 5m {{ storey: false }}\nfloor f on high {{ outline: rect(10m, 8m) }}\n\
         wall w on ground from (1m, 1m) to (5m, 1m) under f\n"
    );
    let (z, _) = top(&text, "w");
    assert_eq!(z, 4.75);
}

/// "Its base plus 2.7 m [9 ft]."
#[test]
fn nine_feet() {
    let (z, _) = top(&format!("document {{ catalog: 1, module: imperial, units: imperial }}\n{ONE}wall w on ground {RING}\n"), "w");
    assert!((z - 9.0 * 0.3048).abs() < 1e-9, "{z}");
}

#[test]
fn a_top_from_defaults_is_stated() {
    let (z, said) = top(&format!("{TWO}defaults wall {{ height: 2.2m }}\nwall w on ground {RING}\n"), "w");
    assert_eq!(z, 2.2);
    assert!(said.is_empty(), "{said:?}");
}

/// "A mass that encloses" follows the rule of the walls.
#[test]
fn an_extrusion_with_an_automatic_top() {
    let e = |plan: &str| format!("{TWO}extrude e on ground at (2m, 2m) {{ profile: rect(3m, 2m){plan} }}\n");
    let auto = "floor f on first\n";
    let ring = format!("wall w on ground {RING}\n");
    tops(&[
        (&e(""), "e", 2.7, "-"),
        (&e(", plan: divider"), "e", 2.7, "-"),
        (&e(", plan: encloses"), "e", 3.0, "L`first`"),
        (&format!("{}{ring}{auto}", e("")), "e", 2.75, "U`f`"),
        (&format!("{}{ring}{auto}", e(", plan: encloses")), "e", 3.0, "L`first`"),
    ]);
}

// ---- What can be stood on (4.2) ----

#[test]
fn a_top_that_is_not_level() {
    let shed = format!("{ONE}roof r on ground {{ outline: rect(10m, 8m), shape: shed }}\n");
    let flat = shed.replace(", shape: shed", "");
    let wall = "level eave at 3m { storey: false }\nroof o on eave { outline: rect(10m, 8m), shape: shed }\n\
                wall w on ground from (2m, 1m) to (6m, 1m)\n";
    let b = |on: &str| format!("box b on {on} at (1m, 1m) {{ size: (1m, 1m, 1m) }}\n");
    for text in [
        format!("{shed}{}", b("r")),
        format!("{ONE}{wall}{}", b("w")),
        format!("{ONE}box t {{ size: (4m, 4m, 1m), tilt: 5deg }}\n{}", b("t")),
    ] {
        let (s, m) = read(&text);
        let found: Vec<_> = m.diags.iter().filter(|d| d.code == codes::E_ON_UNEVEN).collect();
        assert_eq!(found.len(), 1, "{text}{}", s.told(&m));
        assert!(found[0].message.contains("name a face"), "{}", found[0].message);
    }
    let (s, m) = read(&format!("{flat}{}", b("r")));
    assert!(m.diags.is_empty(), "{}", s.told(&m));
    assert_bounds(&m, "b", (1., 1., 0.3), (2., 2., 1.3));
}

/// A roof lies on several walls at the highest of them; the engine's own rule for a list asks for one height.
#[test]
fn a_roof_on_a_list() {
    let text = |h: &str| {
        format!(
            "{ONE}wall a on ground from (0m, 0m) to (10m, 0m) {{ height: 3m }}\n\
             wall b on ground from (10m, 8m) to (0m, 8m) {{ height: {h} }}\nroof r on [a, b]\n\
             wall rim on r from (1m, 1m) to (5m, 1m) {{ height: 90cm }}\n"
        )
    };
    let (s, m) = read(&text("3m"));
    assert!(m.diags.is_empty(), "{}", s.told(&m));
    // From one outside face to the other; the parapet stands on its 30 cm.
    assert_bounds(&m, "r", (0., 0., 3.), (10., 8., 3.3));
    assert_bounds(&m, "rim", (1., 1., 3.3), (5., 1.2, 4.2));
}

// ---- 4.4: the vertical datum of a hosted block ----

/// "`auto`: the floor. That is the base of the host, or, when the host itself stands `on` another wall-like block, the base
/// of the lowest block of that chain."
#[test]
fn a_door_starts_at_the_floor() {
    let sill = "wall low on ground from (0m, 0m) to (6m, 0m) { height: 90cm }\n\
                glazing rib on low { from: (0m, 0m), to: (6m, 0m), height: 2m }\n";
    let door = |host: &str| format!("{TWO}{sill}door d in {host} at bay(1) {{ width: 90cm, height: 2.1m }}\n");
    let (s, m) = read(&door("rib.right"));
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{}", s.told(&m));
    let (low, high) = bounds(&m, "d");
    assert!(low.z.abs() < 1e-6 && (high.z - 2.1).abs() < 1e-6, "{low:?} {high:?}");
    // A window's length is measured from the face it is in.
    let (_, m) = read(&door("rib.right").replace("door d", "window d").replace("2.1m", "1m, sill: 50cm"));
    let (low, high) = bounds(&m, "d");
    assert!((low.z - 1.4).abs() < 1e-6 && (high.z - 2.4).abs() < 1e-6, "{low:?} {high:?}");
    // In a wall on a floor it stands on the wall's base.
    let (_, m) = read(&format!("{TWO}wall w on first {RING}\ndoor d in w.south {{ width: 90cm, height: 2.1m }}\n"));
    let (low, _) = bounds(&m, "d");
    assert!((low.z - 3.0).abs() < 1e-6, "{low:?}");
}

/// The storeys of what hangs in a wall and of floors (4.1).
#[test]
fn storeys_of_guests_and_floors() {
    let text = "level ground at 0\nlevel down at -30cm { storey: false }\nlevel first at 3m\n\
                wall w on ground along rect(10m, 8m) { height: 6m }\n\
                window low in w.south at 2m { width: 1m, height: 1.5m, sill: 2.5m }\n\
                window high in w.south at 5m { width: 1m, height: 1m, sill: 3m }\n\
                floor loft on first { outline: rect(10m, 8m) }\nfloor yard on down { outline: rect(5m, 5m, at: (20m, 0m)) }\n";
    let (s, m) = read(text);
    assert!(m.diags.iter().all(|d| d.severity != Severity::Error), "{}", s.told(&m));
    for (b, want) in [("w", "ground first"), ("low", "ground"), ("high", "first"), ("loft", "first"), ("yard", "ground")] {
        let names: Vec<_> = info(&m, b).storeys.iter().map(|s| m.insts[s].path.as_str()).collect();
        assert_eq!(names.join(" "), want, "{b}");
    }
}

/// "A one-storey wing with no stated top beside a two-storey house, and an attached garage with no height: each stops at the
/// next level."
#[test]
fn a_wing_beside_a_taller_house() {
    let text = format!(
        "{TWO}wall house on ground {RING} {{ height: 6m }}\nwall wing on ground along wing(house.east, center, 4m, 3m)\n\
         wall garage on ground along wing(house.west, start(1m), 4m, 5m)\n"
    );
    tops(&[(&text, "wing", 3.0, "L`first`"), (&text, "garage", 3.0, "L`first`")]);
}

#[test]
fn a_height_that_is_given_twice_or_upside_down() {
    for (fields, code) in [
        ("height: 2m, top: 3m", codes::E_PARAM_BOTH),
        ("base: ground + 2m, top: ground + 1m", codes::E_RANGE),
    ] {
        let (s, m) = read(&format!("{ONE}wall w on ground {RING} {{ {fields} }}\n"));
        let found: Vec<_> = m.diags.iter().map(|d| d.code).collect();
        assert_eq!(found, [code], "{fields}: {}", s.told(&m));
    }
}

/// Ten storeys of a hundred partitions and columns each, every top worked out: how long it takes from scratch and after one
/// edit. Run with `--nocapture`.
#[test]
#[ignore = "a measurement"]
fn towers_and_rows() {
    for n in [20, 40, 80] {
        let mut text = String::from("level l0 at 0\n");
        for i in 0..n {
            text += &format!("level l{} at {}m\nwall r{i} on l{i} along rect(8m, 6m)\nfloor d{i} on l{i} {{ outline: rect(8m, 6m) }}\n", i + 1, 3 * i + 3);
            for (j, (x, y)) in [(2, 2), (6, 2), (6, 4), (2, 4)].iter().enumerate() {
                text += &format!("column c{i}_{j} on l{i} at ({x}m, {y}m)\n");
            }
        }
        let mut s = Site::with(house(), &text);
        let clock = std::time::Instant::now();
        s.model();
        println!("{n} storeys: {:?}", clock.elapsed());
    }
    for n in [100, 200, 400] {
        let mut text = format!("level g at 0\nlevel l at 3m\nfloor f on l {{ outline: rect({}m, 4m) }}\n", n);
        (0..n).for_each(|i| text += &format!("column c{i} on g at ({i}.5m, 2m) {{ height: 5m }}\n"));
        let mut s = Site::with(house(), &text);
        let clock = std::time::Instant::now();
        s.model();
        println!("{n} columns through a slab: {:?}", clock.elapsed());
        let mut text = format!("level g at 0\nwall w on g from (0m, 0m) to ({}m, 0m) {{ height: 3m }}\n", n);
        (0..n).for_each(|i| text += &format!("window v{i} in w.right at left({i}.2m) {{ width: 60cm, height: 1m, sill: 1m }}\n"));
        let mut s = Site::with(house(), &text);
        let clock = std::time::Instant::now();
        s.model();
        println!("{n} windows in a wall: {:?}", clock.elapsed());
    }
}

#[test]
#[ignore = "a measurement"]
fn a_large_house() {
    let mut text = String::new();
    for s in 0..10 {
        text += &format!("level l{s} at {}m\nfloor f{s} on l{s} {{ outline: rect(60m, 40m) }}\n", s * 3);
        for i in 0..50 {
            let (x, y) = (i % 10 * 5 + 1, i / 10 * 7 + 1);
            text += &format!("wall w{s}_{i} on l{s} from ({x}m, {y}m) to ({x}m, {}m)\n", y + 5);
            text += &format!("column c{s}_{i} on l{s} at ({}m, {y}m)\n", x + 2);
        }
    }
    let mut s = Site::with(house(), &text);
    let clock = std::time::Instant::now();
    let m = s.model();
    println!("from scratch: {:?}, {} queries", clock.elapsed(), s.ran().len());
    assert!((bounds(&m, "c3_7").1.z - 11.75).abs() < 1e-5);
    let clock = std::time::Instant::now();
    s.set("f4", "thickness", Some("40cm"));
    let m = s.model();
    println!("one floor: {:?}, {} queries", clock.elapsed(), s.ran().len());
    assert!((bounds(&m, "c3_7").1.z - 11.6).abs() < 1e-5);
}
