//! The query engine itself (3.2 to 3.5), on kinds that exist only here: what runs again after an edit, cycles, panics, the
//! rule of the stages, blocked values and their notes, the limits, and the order of the diagnostics.

mod engine_common;
use engine_common::toys::cat;
use engine_common::*;

use orbit_core::diag::codes;
use orbit_core::eval::{InstState, Limits};
use orbit_core::value::Value;

fn toy(text: &str) -> Site {
    Site::with(cat(), text)
}

fn runs(s: &Site, q: &str) -> usize {
    s.ran().iter().filter(|r| *r == q).count()
}

fn row(m: &orbit_core::eval::Model, path: &str, cell: &str) -> Value {
    let p = &m.presentations[&inst(m, path)];
    p.row.iter().find(|(n, _)| &**n == cell).unwrap_or_else(|| panic!("no {cell} in {path}")).1.clone()
}

// ---- 3.3: what runs, and how often ----

const THREE: &str = "gauge a { width: 2m }\ngauge b at (0m, 5m) { like: a, extra: 1m }\ngauge c at (0m, 10m) { like: b }\n";

#[test]
fn a_query_runs_at_most_once_per_revision() {
    let mut s = toy(THREE);
    s.model();
    // Places inside loops print alike, and here there are none.
    for (q, n) in set_of(&s.ran()) {
        assert_eq!(n, 1, "{q}");
    }
    assert_eq!(runs(&s, "Output(c.0)"), 1);
}

#[test]
fn a_second_request_runs_nothing() {
    let mut s = toy(THREE);
    let first = s.model();
    let second = s.model();
    assert!(std::sync::Arc::ptr_eq(&first, &second));
    assert!(s.ran().is_empty());
}

#[test]
fn a_value_comes_through_a_chain_of_blocks() {
    let mut s = toy(THREE);
    let m = s.model();
    assert_eq!(s.told(&m), "");
    assert_bounds(&m, "a", (0.0, 0.0, 0.0), (2.0, 1.0, 1.0));
    assert_bounds(&m, "b", (0.0, 5.0, 0.0), (3.0, 6.0, 1.0));
    assert_bounds(&m, "c", (0.0, 10.0, 0.0), (3.0, 11.0, 1.0));
}

// ---- 3.4: incremental evaluation ----

#[test]
fn an_edit_runs_only_what_it_reaches() {
    let mut s = toy(THREE);
    s.model();
    s.set("b", "extra", Some("2m"));
    let m = s.model();
    let ran = s.ran();
    assert!(!ran.is_empty());
    for q in &ran {
        assert!(!q.contains("(a"), "{q} does not depend on b: {ran:#?}");
    }
    for q in ["Check(b)", "Source(b.extra)", "Param(b.extra)", "Output(b.0)", "Output(c.0)", "Envelope(b)", "Body(c)"] {
        assert_eq!(runs(&s, q), 1, "{q} in {ran:#?}");
    }
    for q in ["Param(b.like)", "Placed(b)", "Param(c.extra)", "Vertical(b)", "Check(c)"] {
        assert_eq!(runs(&s, q), 0, "{q} in {ran:#?}");
    }
    assert_bounds(&m, "c", (0.0, 10.0, 0.0), (4.0, 11.0, 1.0));
    s.check_scratch();
}

#[test]
fn a_result_that_stays_the_same_stops_the_change() {
    let mut s = toy("gauge a { width: 2.2m }\nbox b at (0m, 5m) { size: (a.steps * 1m, 1m, 1m) }\n");
    s.model();
    // 2.4 m is still two whole metres.
    s.set("a", "width", Some("2.4m"));
    s.model();
    assert_eq!(runs(&s, "Output(a.1)"), 1);
    assert!(s.ran().iter().all(|q| !q.contains("(b")), "{:#?}", s.ran());
    s.set("a", "width", Some("3.4m"));
    let m = s.model();
    assert_eq!(runs(&s, "Param(b.size)"), 1);
    assert_bounds(&m, "b", (0.0, 5.0, 0.0), (3.0, 6.0, 1.0));
    s.check_scratch();
}

#[test]
fn another_spelling_of_the_same_value_stops_at_the_parameter() {
    let mut s = toy(THREE);
    s.model();
    s.set("a", "width", Some("200cm"));
    s.model();
    let ran = s.ran();
    assert_eq!(runs(&s, "Param(a.width)"), 1);
    assert!(ran.iter().all(|q| ["Check(a)", "Source(a.width)", "Param(a.width)"].contains(&q.as_str())), "{ran:?}");
}

#[test]
fn a_name_changes_paths_and_no_geometry() {
    let mut s = toy(THREE);
    s.model();
    let id = s.named("a").id;
    s.edit(vec![orbit_core::doc::Op::SetName { id, name: Some("first".into()) }]);
    let m = s.model();
    assert_eq!(paths(&m), ["b", "c", "first"]);
    assert!(s.ran().iter().all(|q| !q.starts_with("Envelope") && !q.starts_with("Param")), "{:?}", s.ran());
    s.check_scratch();
}

#[test]
fn a_change_that_says_nothing_new_runs_nothing() {
    let mut s = toy(THREE);
    let before = s.model();
    s.set("a", "width", Some("2m"));
    let after = s.model();
    assert!(s.ran().is_empty(), "{:?}", s.ran());
    assert_eq!(before.hash(), after.hash());
    assert_ne!(before.seq, after.seq);
}

#[test]
fn reset_compares_and_runs_what_differs() {
    let mut s = toy(THREE);
    s.model();
    let other = toy(THREE).doc;
    // The same text read again has the same ids, so none of it is new.
    s.engine.reset(&other);
    s.model();
    assert!(s.ran().is_empty());
    let mut near = other.clone();
    let id = id_of(&near, "c");
    let mut t = toy(THREE);
    let ops = vec![orbit_core::doc::Op::SetField { id, field: "extra".into(), value: Some(orbit_core::expr::ExprSrc("3m".into())) }];
    near.apply(&t.change(ops));
    s.engine.reset(&near);
    let m = s.model();
    assert!(s.ran().iter().all(|q| q.contains("(c") || q.starts_with("Claimants")), "{:?}", s.ran());
    assert_bounds(&m, "c", (0.0, 10.0, 0.0), (6.0, 11.0, 1.0));
    s.engine.reset(&near.clone());
    s.model();
    assert!(s.ran().is_empty());
    s.check_scratch();
}

#[test]
fn a_block_that_is_removed_and_one_that_is_restored() {
    let mut s = toy("gauge a { width: 2m }\ngauge b at (0m, 5m)\ncensus n at (0m, 9m)\n");
    let whole = s.model();
    assert_eq!(row(&whole, "n", "gauges"), Value::Int(2));
    let id = s.named("b").id;
    s.edit(vec![orbit_core::doc::Op::Delete { id }]);
    let m = s.model();
    assert_eq!(row(&m, "n", "gauges"), Value::Int(1));
    assert_eq!(m.bodies.len(), 2);
    s.check_scratch();
    s.edit(vec![orbit_core::doc::Op::Restore { id }]);
    let m = s.check_scratch();
    assert_eq!(m.hash(), whole.hash());
}

/// Moving a block must not run what only stands beside it.
#[test]
fn moving_a_cutter_runs_its_target_and_nothing_else() {
    let mut s = toy(
        "box wall { size: (4m, 1m, 1m) }\nbox other at (0m, 5m) { size: (4m, 1m, 1m) }\n\
         cutter k at (0m, 20m) { into: wall, from: 1m, to: 2m }\n",
    );
    s.model();
    s.set("k", "to", Some("3m"));
    let m = s.model();
    let ran = s.ran();
    assert_eq!(runs(&s, "Claims(k)"), 1);
    assert_eq!(runs(&s, "Solid(wall)"), 1);
    assert_eq!(runs(&s, "Body(wall)"), 1);
    assert!(ran.iter().all(|q| !q.contains("(other")), "{ran:?}");
    assert_eq!(runs(&s, "Envelope(wall)"), 0);
    let left: f64 = body(&m, "wall").cells.iter().map(|c| c.volume()).sum();
    assert!((left - 2.0).abs() < 1e-5, "{left}");
    s.check_scratch();
}

// ---- 3.5: cycles ----

#[test]
fn a_cycle_is_one_error_that_prints_its_names() {
    let mut s = toy("gauge a { like: c }\ngauge b { like: a }\ngauge c { like: b }\ngauge led { like: a }\n");
    let m = s.model();
    let cycles: Vec<_> = m.diags.iter().filter(|d| d.code == codes::E_CYCLE).collect();
    assert_eq!(m.diags.len(), 1, "{}", s.told(&m));
    let said = &cycles[0].message;
    // The three outputs in the order they depend on each other, from whichever has the smallest key.
    let turns = ["a.span → c.span → b.span → a.span", "c.span → b.span → a.span → c.span", "b.span → a.span → c.span → b.span"];
    assert!(turns.iter().any(|t| said.ends_with(t)), "{said}");
    for g in ["a", "b", "c", "led"] {
        assert_eq!(info(&m, g).state, InstState::Blocked, "{g}");
    }
    let notes: Vec<&str> = cycles[0].notes.iter().map(|(_, n)| n.as_str()).collect();
    assert!(notes.iter().any(|n| n.contains("`led`")), "{notes:?}");
    s.check_scratch();
}

#[test]
fn a_cycle_is_the_same_wherever_the_evaluation_comes_in() {
    let blocks = ["gauge a { like: c }", "gauge b { like: a }", "gauge c { like: b }"];
    // The same ids in three orders: the records are moved, not written anew.
    let mut s = toy(&blocks.join("\n"));
    let first = s.model().diags[0].message.clone();
    let (a, b, c) = (s.named("a").id, s.named("b").id, s.named("c").id);
    for order in [[b, c, a], [c, a, b], [c, b, a]] {
        let mut after = None;
        for id in order {
            s.edit(vec![orbit_core::doc::Op::Move { id, parent: None, after }]);
            after = Some(id);
        }
        let m = s.check_scratch();
        assert_eq!(m.diags.len(), 1);
        assert_eq!(m.diags[0].message, first);
    }
}

#[test]
fn a_cycle_that_is_broken_is_forgotten() {
    let mut s = toy("gauge a { like: b }\ngauge b { like: a }\n");
    assert_eq!(s.model().diags.len(), 1);
    s.set("a", "like", None);
    let m = s.check_scratch();
    assert!(m.diags.is_empty(), "{}", s.told(&m));
    s.set("a", "like", Some("{b}"));
    assert_eq!(s.check_scratch().diags.len(), 1);
}

#[test]
fn a_parameter_of_a_block_that_reads_itself() {
    let mut s = Site::new("box a { size: (a.size.y, a.size.x, 1m) }\nbox b on a { size: (1m, 1m, 1m) }\n");
    let m = s.model();
    assert!(m.diags.iter().all(|d| d.code == codes::E_CYCLE), "{}", s.told(&m));
    assert!(m.diags[0].message.contains("a.size → a.size"), "{}", s.told(&m));
    assert!(m.diags[0].at.is_some());
    s.check_scratch();
}

#[test]
fn lets_that_need_each_other() {
    let mut s = Site::new("let p = q + 1\nlet q = p + 1\nlet r = 3\n");
    let m = s.model();
    assert_eq!(m.diags.len(), 1, "{}", s.told(&m));
    let said = &m.diags[0].message;
    assert_eq!(m.diags[0].code, codes::E_CYCLE);
    assert!(said.ends_with("p → q → p") || said.ends_with("q → p → q"), "{said}");
}

// ---- 3.5: panics ----

#[test]
fn a_panic_in_any_method_blocks_its_block_and_nothing_else() {
    for when in ["outputs", "extent", "vertical", "envelope", "present", "anchor", "targets"] {
        let text = format!(
            "bomb x {{ when: {when} }}\nbox good at (0m, 5m) {{ size: (1m, 1m, 1m) }}\n\
             probe p at (0m, 9m) {{ length: x.value, point: x.sw }}\n"
        );
        let mut s = toy(&text);
        let m = s.model();
        let found: Vec<_> = m.diags.iter().map(|d| (d.code, d.message.as_str())).collect();
        assert_eq!(found.len(), 1, "{when}: {found:?}");
        assert_eq!(found[0].0, codes::E_INTERNAL);
        assert!(found[0].1.contains(&format!("boom in {when}")), "{}", found[0].1);
        assert!(found[0].1.contains("kind `bomb`") && found[0].1.contains("`x"), "{}", found[0].1);
        assert_eq!(info(&m, "good").state, InstState::Evaluated);
        assert!(m.body(inst(&m, "good")).is_some());
        s.check_scratch();
        // Repaired, it is as if it had never been.
        s.set("x", "when", None);
        let m = s.check_scratch();
        assert!(m.diags.is_empty(), "{when}: {}", s.told(&m));
    }
}

#[test]
fn a_panic_is_tried_again_at_the_next_revision() {
    let mut s = toy("bomb x { when: envelope }\nbox b at (0m, 5m) { size: (1m, 1m, 1m) }\n");
    s.model();
    s.set("b", "size", Some("(2m, 1m, 1m)"));
    s.model();
    assert_eq!(runs(&s, "Envelope(x)"), 1, "its entry was discarded");
    assert_eq!(runs(&s, "Vertical(x)"), 0);
}

#[test]
fn a_method_that_blocks_without_a_reason() {
    let mut s = toy("silent x\n");
    let m = s.model();
    assert_eq!(m.diags.len(), 1);
    assert_eq!(m.diags[0].code, codes::E_INTERNAL);
    assert!(m.diags[0].message.contains("does not say why"), "{}", m.diags[0].message);
}

// ---- 3.2: the stages ----

/// "Queries of stages 0 to 2 may read any query of stages 0 to 2 of any block. From stage 3 on the reads are fixed." Who
/// reads, what, and the code that answers; `ok` when the table of 3.2 allows it.
#[test]
fn a_query_that_reads_beyond_its_stage_is_a_bug_that_names_the_read() {
    for (by, what, code) in [
        ("extent", "param", "ok"),
        ("extent", "span", "ok"),
        ("extent", "extent", "ok"),
        ("extent", "top", "ok"),
        ("extent", "placed", "ok"),
        ("extent", "anchor", "ok"),
        ("extent", "footprint", "ok"),
        ("extent", "shell", codes::E_INTERNAL),
        ("extent", "solid", codes::E_STAGE),
        ("extent", "volume", codes::E_STAGE),
        ("outputs", "param", "ok"),
        ("outputs", "top", "ok"),
        ("outputs", "solid", codes::E_STAGE),
        ("vertical", "top", "ok"),
        ("vertical", "shell", codes::E_INTERNAL),
        ("vertical", "solid", codes::E_STAGE),
        ("targets", "footprint", "ok"),
        ("targets", "instances", "ok"),
        ("targets", "shell", codes::E_INTERNAL),
        ("targets", "solid", codes::E_STAGE),
        ("envelope", "top", "ok"),
        ("envelope", "placed", "ok"),
        ("envelope", "solid", codes::E_STAGE),
        ("envelope", "volume", codes::E_STAGE),
        ("claims", "shell", "ok"),
        ("claims", "top", "ok"),
        ("claims", "footprint", "ok"),
        ("claims", "solid", codes::E_STAGE),
        ("claims", "volume", codes::E_STAGE),
        ("present", "solid", "ok"),
        ("present", "shell", "ok"),
        ("present", "volume", codes::E_STAGE),
    ] {
        let mut s = toy(&format!(
            "gauge g\npeek p at (0m, 5m) {{ of: g, by: {by}, what: {what} }}\ncutter k at (0m, 9m) {{ into: g }}\n"
        ));
        let m = s.model();
        // The block that would have lost something to blocked claims says so: that is about `g`.
        let (about, found): (Vec<_>, Vec<_>) =
            m.diags.iter().map(|d| (d.code, d.message.clone())).partition(|(c, _)| *c == codes::N_DEGRADED);
        assert_eq!(about.len(), usize::from(by == "claims" && code != "ok"), "{about:?}");
        if code == "ok" {
            assert!(found.is_empty(), "{by} reads {what}: {found:?}");
            continue;
        }
        assert_eq!(found.len(), 1, "{by} reads {what}: {found:?}");
        assert_eq!(found[0].0, code, "{by} reads {what}: {found:?}");
        let read = match what {
            "shell" => "`Shell`",
            "volume" => "`Output`",
            "solid" => "`Solid`",
            "top" => "`Top`",
            "placed" => "`Placed`",
            "anchor" => "`Anchor`",
            _ => "`Footprint`",
        };
        assert!(found[0].1.contains(read) && found[0].1.contains("`p`"), "{by} reads {what}: {}", found[0].1);
        assert_eq!(info(&m, "p").state, InstState::Blocked);
        assert_eq!(info(&m, "g").state, InstState::Evaluated);
        s.check_scratch();
    }
}

#[test]
fn a_stage_5_output_is_for_require() {
    let mut s = toy("gauge g { width: 3m }\nrequire g.volume > 2.9, \"small\"\nrequire g.volume < 2.9, \"large\"\n");
    let m = s.model();
    let found: Vec<_> = m.diags.iter().map(|d| (d.code, d.message.as_str())).collect();
    assert_eq!(found, [(codes::E_REQUIRE, "large")]);
    let mut s = toy("gauge g\nlet v = g.volume\n");
    let m = s.model();
    assert_eq!(m.diags.len(), 1);
    assert_eq!(m.diags[0].code, codes::E_STAGE);
}

// ---- 3.5: one mistake, one error ----

#[test]
fn a_mistake_is_one_error_with_a_note_for_what_it_stopped() {
    let mut s = toy("gauge a { width: 2 }\ngauge b { like: a }\ngauge c { like: b }\ngauge d\n");
    let m = s.model();
    assert_eq!(m.diags.len(), 1, "{}", s.told(&m));
    assert_eq!(s.place(&m.diags[0]), "1:18 E-UNIT-MISSING");
    let notes: Vec<&str> = m.diags[0].notes.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(notes, ["`b` cannot be evaluated because of this", "`c` cannot be evaluated because of this"]);
    let state = |p: &str| info(&m, p).state;
    assert_eq!([state("a"), state("b"), state("c"), state("d")], {
        use InstState::*;
        [Blocked, Blocked, Blocked, Evaluated]
    });
    assert_eq!(m.bodies.len(), 1, "a blocked block contributes no geometry");
}

#[test]
fn a_mistake_that_no_geometry_reads_is_reported_all_the_same() {
    // Under a false condition nothing is evaluated, but everything is checked.
    let mut s = toy("if false {\n  gauge a { width: 2 }\n}\ngauge b\n");
    let m = s.model();
    assert_eq!(m.diags.iter().map(|d| s.place(d)).collect::<Vec<_>>(), ["2:20 E-UNIT-MISSING"]);
    assert_eq!(paths(&m), ["b"]);
}

/// "A blocked claimant contributes no claim … the surviving block gets the note `N-DEGRADED` and is drawn."
#[test]
fn a_blocked_claimant_leaves_its_target_whole() {
    let mut s = toy("box wall { size: (4m, 1m, 1m) }\ncutter k at (0m, 9m) { into: wall, from: 1m, to: 2 }\n");
    let m = s.model();
    let found: Vec<_> = m.diags.iter().map(|d| d.code).collect();
    assert_eq!(found, [codes::N_DEGRADED, codes::E_UNIT_MISSING], "{}", s.told(&m));
    assert!(m.diags[0].message.contains("`k`"));
    assert_bounds(&m, "wall", (0.0, 0.0, 0.0), (4.0, 1.0, 1.0));
    assert_eq!(info(&m, "wall").state, InstState::Evaluated);
    s.set("k", "to", Some("2m"));
    let m = s.check_scratch();
    assert!(m.diags.is_empty());
    assert_eq!(m.claims.len(), 1);
    let gone: f64 = m.claims[0].removed.iter().map(|c| c.volume()).sum();
    assert!((gone - 1.0).abs() < 1e-5, "{gone}");
}

#[test]
fn a_deleted_target_is_one_error_with_every_referrer() {
    let mut s = toy("gauge a\ngauge b { like: a }\ngauge c { like: a }\n");
    s.model();
    let id = s.named("a").id;
    s.edit(vec![orbit_core::doc::Op::Delete { id }]);
    let m = s.check_scratch();
    let dangling: Vec<_> = m.diags.iter().filter(|d| d.code == codes::E_REF_DANGLING).collect();
    assert_eq!(dangling.len(), 1, "{}", s.told(&m));
    assert_eq!(m.diags.len(), 1);
    assert!(dangling[0].notes.iter().any(|(_, n)| n == "it is named here too"));
    let fixes: Vec<_> = dangling[0].fixes.iter().flat_map(|f| &f.ops).collect();
    assert_eq!(fixes, [&orbit_core::doc::Op::Restore { id }]);
}

// ---- 3.3: the limits ----

#[test]
fn a_loop_runs_at_most_100_000_times() {
    let mut s = Site::new("for i in 0..100001 {\n  box b at (i * 1m, 0m) { size: (1m, 1m, 1m) }\n}\nbox c { size: (1m, 1m, 1m) }\n");
    let m = s.model();
    let found: Vec<_> = m.diags.iter().map(|d| (d.code, s.place(d))).collect();
    assert_eq!(found.len(), 1, "{}", s.told(&m));
    assert_eq!(found[0].0, codes::E_INSTANCE_LIMIT);
    assert!(found[0].1.starts_with("1:"), "{found:?}");
    assert!(m.diags[0].message.contains("100001") && m.diags[0].message.contains("100000"));
    assert_eq!(paths(&m), ["c"], "the loop makes nothing, and the rest stands");
}

#[test]
fn a_loop_may_run_as_often_as_the_limit() {
    let limits = Limits { iterations: 5, ..Limits::default() };
    for (n, ok) in [(5, true), (6, false)] {
        let text = format!("for i in 0..{n} {{\n  box b at (i * 2m, 0m) {{ size: (1m, 1m, 1m) }}\n}}\n");
        let mut s = Site::limited(builtin(), &text, limits);
        let m = s.model();
        assert_eq!(m.diags.is_empty(), ok, "{n}");
        assert_eq!(m.bodies.len(), if ok { 5 } else { 0 });
    }
    // A list counts as a range does.
    let mut s = Site::limited(builtin(), "for i in [1, 2, 3, 4, 5, 6] {\n  level l at i * 1m\n}\n", limits);
    assert_eq!(s.model().diags[0].code, codes::E_INSTANCE_LIMIT);
}

#[test]
fn a_document_yields_at_most_its_instances() {
    // Six boxes, and the `document` block that the harness adds.
    let limits = Limits { instances: 7, ..Limits::default() };
    let text = |n: usize| {
        format!("for i in 0..2 {{\n  for j in 0..{n} {{\n    box b at (i * 2m, j * 2m) {{ size: (1m, 1m, 1m) }}\n  }}\n}}\n")
    };
    let mut s = Site::limited(builtin(), &text(3), limits);
    assert_eq!(s.model().bodies.len(), 6);
    let mut s = Site::limited(builtin(), &text(4), limits);
    let m = s.model();
    let found: Vec<_> = m.diags.iter().map(|d| s.place(d)).collect();
    assert_eq!(found, ["3:5 E-INSTANCE-LIMIT"]);
    assert!(m.insts.is_empty() && m.bodies.is_empty());
    assert_eq!(Limits::default().instances, 200_000);
}

#[test]
fn instances_nest_at_most_64_deep() {
    let nested = |n: usize| "group g {\n".repeat(n) + "box b { size: (1m, 1m, 1m) }\n" + &"}\n".repeat(n);
    let limits = Limits { nesting: 5, ..Limits::default() };
    let mut s = Site::limited(builtin(), &nested(4), limits);
    let m = s.model();
    assert_eq!(m.bodies.len(), 1, "{}", s.told(&m));
    let mut s = Site::limited(builtin(), &nested(5), limits);
    let m = s.model();
    let deep: Vec<_> = m.diags.iter().filter(|d| d.code == codes::E_DEPTH).map(|d| s.place(d)).collect();
    assert_eq!(deep, ["6:1 E-DEPTH"]);
    assert_eq!(m.bodies.len(), 0);
    assert_eq!(Limits::default().nesting, 64);
}

fn chain(n: usize) -> String {
    let mut text = String::from("let v0 = 1m\n");
    for i in 1..n {
        text += &format!("let v{i} = v{} + 1mm\n", i - 1);
    }
    text
}

/// "A chain of queries is at most 512 deep." Each `let` is two: its source and its value.
#[test]
fn a_chain_of_values_has_a_limit() {
    let mut s = Site::new(&chain(200));
    let m = s.model();
    assert!(m.diags.is_empty(), "{}", s.told(&m));
    let mut s = Site::new(&chain(700));
    let m = s.model();
    let deep: Vec<_> = m.diags.iter().filter(|d| d.code == codes::E_DEPTH).collect();
    assert_eq!(deep.len(), 1, "{:?}", m.diags.iter().map(|d| (d.code, &d.message)).collect::<Vec<_>>());
    assert!(deep[0].message.contains("512") && deep[0].at.is_some(), "{}", deep[0].message);
    assert_eq!(m.diags.len(), 1, "what hangs on it is told in notes");
    assert_eq!(Limits::default().chain, 512);
}

/// A stack of boxes, each on the one written after it, `from` in the ground.
fn stack(name: &str, n: usize, x: usize) -> String {
    let on = |i: usize| if i + 1 < n { format!(" on {name}{}", i + 1) } else { format!(" at ({x}m, 0m)") };
    (0..n).map(|i| format!("box {name}{i}{} {{ size: (1m, 1m, 10cm) }}\n", on(i))).collect()
}

/// "One mistake therefore produces one error and a list of what it stopped" (3.5): the place, the envelope and the solid of
/// neighbours in one stack all pass the limit, each by its own last links. Two stacks are two mistakes.
#[test]
fn one_error_for_each_chain() {
    let deep = |s: &Site, m: &orbit_core::eval::Model| -> Vec<String> {
        m.diags.iter().filter(|d| d.code == codes::E_DEPTH).map(|d| s.place(d)).collect()
    };
    let mut s = Site::new(&stack("a", 300, 0));
    let m = s.model();
    assert_eq!(deep(&s, &m).len(), 1, "{}", s.told(&m));
    // Every box that has no body is told of once: it is the one at fault, or in the notes.
    let absent: Vec<String> = (0..300).map(|i| format!("a{i}")).filter(|p| m.body(inst(&m, p)).is_none()).collect();
    assert!(!absent.is_empty() && absent.len() < 300);
    let at = m.insts[&m.diags[0].subject.unwrap()].path.clone();
    for p in absent.iter().filter(|p| **p != at) {
        let n = m.diags[0].notes.iter().filter(|(_, n)| n.starts_with(&format!("`{p}` "))).count();
        assert_eq!(n, 1, "{p}\n{}", s.told(&m));
    }
    let two = stack("a", 300, 0) + &stack("b", 300, 5);
    let mut s = Site::new(&two);
    let m = s.model();
    let found = deep(&s, &m);
    assert_eq!(found.len(), 2, "{}", s.told(&m));
    // One edit in the middle of a stack ends its error, and the way back brings it again: as from scratch each time.
    s.set("a150", "on", None);
    let m = s.check_scratch();
    assert_eq!(deep(&s, &m).len(), 1, "{}", s.told(&m));
    s.set("a150", "on", Some("{a151}"));
    let m = s.check_scratch();
    assert_eq!(deep(&s, &m), found);
}

/// A cycle longer than the native stack of the engine allows is a cycle all the same, and a chain is a chain.
#[test]
fn very_long_chains_and_rings_do_not_overflow_the_stack() {
    let n = 1200;
    let mut s = Site::new(&chain(n));
    let m = s.model();
    assert_eq!(m.diags.iter().filter(|d| d.code == codes::E_DEPTH).count(), 1);
    let ring = chain(n).replace("let v0 = 1m", &format!("let v0 = v{}", n - 1));
    let mut s = Site::new(&ring);
    let m = s.model();
    assert_eq!(m.diags.len(), 1);
    assert_eq!(m.diags[0].code, codes::E_CYCLE);
    assert!(m.diags[0].message.contains("more"), "{}", m.diags[0].message);
}

// ---- 3.4: the order of the diagnostics ----

#[test]
fn diagnostics_stand_in_the_order_of_the_document() {
    let text = "gauge a { width: 1 }\nlet n = 1m + 1\ngroup g at (0m, 9m) {\n  gauge b { width: 2 }\n  gauge c { extra: 3, width: 4 }\n}\ngauge d { width: 5 }\n";
    let mut s = toy(text);
    let m = s.model();
    let rows: Vec<u32> = m.diags.iter().map(|d| s.bare.map.locate(d.at.as_ref().unwrap()).unwrap().line).collect();
    assert_eq!(rows, [1, 2, 4, 5, 5, 7]);
    // Whatever the order in which things are asked for, or edited, the list is the same.
    s.set("a", "width", Some("1m"));
    s.model();
    s.set("a", "width", Some("1"));
    let again = s.check_scratch();
    assert_eq!(codes_of(&again), codes_of(&m));
}

fn codes_of(m: &orbit_core::eval::Model) -> Vec<(&'static str, String)> {
    m.diags.iter().map(|d| (d.code, d.message.clone())).collect()
}

// ---- Finding other blocks ----

#[test]
fn instances_are_found_by_kind_class_flag_and_place() {
    let mut s = toy(
        "census n at (0m, 0m)\ngauge a at (1m, 1m)\nfor i in 0..3 {\n  gauge b at (i * 10m + 10m, 0m)\n}\n\
         if false {\n  gauge never\n}\ngroup g at (0m, 50m) {\n  gauge c\n}\nnest m at (0m, 80m)\nlevel l at 0m\n",
    );
    let m = s.model();
    assert_eq!(s.told(&m), "");
    assert_eq!(row(&m, "n", "gauges"), Value::Int(5));
    // five gauges, the census, the nest and its two boxes
    assert_eq!(row(&m, "n", "physical"), Value::Int(9));
    assert_eq!(row(&m, "n", "objects"), Value::Int(9));
    // the census itself and `a`
    assert_eq!(row(&m, "n", "near"), Value::Int(2));
}

// ---- Generated blocks (2.6) ----

#[test]
fn a_kind_generates_the_blocks_its_schema_lists() {
    let mut s = toy("nest m at (3m, 0m)\nbox on_it on m.low { size: (50cm, 50cm, 1m) }\n");
    let m = s.model();
    assert_eq!(s.told(&m), "");
    assert_eq!(paths(&m), ["m", "m.high", "m.low", "on_it"]);
    assert_eq!(info(&m, "m.low").parent, Some(inst(&m, "m")));
    assert_eq!(info(&m, "m.low").record, None);
    assert_bounds(&m, "m.low", (3.0, 0.0, 0.0), (4.0, 1.0, 1.0));
    assert_bounds(&m, "on_it", (3.25, 0.25, 1.0), (3.75, 0.75, 2.0));
    assert_eq!(info(&m, "m").state, InstState::Empty);
    s.set("m", "both", Some("false"));
    assert_eq!(paths(&s.check_scratch()), ["m", "m.low", "on_it"]);
    s.set("m", "rogue", Some("true"));
    let m = s.check_scratch();
    assert!(m.diags[0].message.contains("`stray`"), "{}", s.told(&m));
}
