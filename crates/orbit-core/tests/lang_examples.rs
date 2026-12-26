//! The three model sources and every OIL example of docs/ARCHITECTURE.md parse without a diagnostic (sections 9.5, 14).

#[path = "lang_common/mod.rs"]
mod common;

use std::path::PathBuf;

use orbit_core::lang::ast::{Entry, Stmt};
use orbit_core::lang::{parse, Ast};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap()
}

/// Parses and shows every diagnostic with its place.
fn faults(text: &str) -> Vec<String> {
    let (_, map, diags) = parse(text);
    diags
        .iter()
        .map(|d| {
            let at = map.locate(d.at.as_ref().unwrap()).unwrap();
            format!("{}:{}: {} {}", at.line, at.col, d.code, d.message)
        })
        .collect()
}

fn clean(name: &str, text: &str) -> Ast {
    let found = faults(text);
    assert!(found.is_empty(), "{name}:\n{}\n{text}", found.join("\n"));
    parse(text).0
}

// ---- The models ----

#[test]
fn model_a_starter_parses() {
    let ast = clean("starter.oil", &read("models/starter.oil"));
    assert_eq!(ast.body.entries.len(), 17);
    assert_eq!(ast.records, 17);
}

#[test]
fn model_b_tudor_parses() {
    let ast = clean("tudor.oil", &read("models/tudor.oil"));
    assert_eq!(ast.body.entries.len(), 22);
    // The loop holds one block.
    assert_eq!(ast.records, 23);
}

#[test]
fn model_c_fallingwater_parses() {
    let ast = clean("fallingwater.oil", &read("models/fallingwater.oil"));
    let kinds = |k: &str| {
        let of = |s: &Stmt| matches!(s, Stmt::Block { kind, .. } if &*kind.text == k);
        ast.items().iter().filter(|i| of(&i.stmt)).count()
    };
    assert_eq!(
        (kinds("terrain"), kinds("floor"), kinds("parapet")),
        (3, 3, 3)
    );
    assert_eq!((kinds("extrude"), kinds("beam")), (2, 1));
}

/// The whole tree of each model, compared by hand with its source: what each clause and field holds and how it nests.
#[test]
fn the_models_have_the_trees_their_sources_say() {
    for name in common::MODELS {
        let want = read(&format!("crates/orbit-core/tests/lang_common/{name}.tree"));
        let tree = common::outline(&common::clean(&common::model(name)).body);
        for (n, (got, want)) in tree.lines().zip(want.lines()).enumerate() {
            assert_eq!(got, want, "{name}, line {}", n + 1);
        }
        assert_eq!(tree.lines().count(), want.lines().count(), "{name}");
    }
}

/// The sources of 9.6 to 9.8 are the files under `models/`.
#[test]
fn the_models_are_the_sources_the_spec_prints() {
    let blocks = fences();
    for (section, file) in [
        ("9.6", "starter"),
        ("9.7", "tudor"),
        ("9.8", "fallingwater"),
    ] {
        let block = blocks.iter().find(|b| b.section == section).unwrap();
        let model = read(&format!("models/{file}.oil"));
        assert_eq!(block.text.trim_end(), model.trim_end(), "{section}");
    }
}

// ---- The examples of the specification ----

struct Fence {
    /// `9.4`
    section: String,
    line: usize,
    /// What follows the opening fence.
    language: String,
    text: String,
}

/// The fenced blocks of the document, with the indentation of their fence taken off.
fn fences() -> Vec<Fence> {
    let doc = read("docs/ARCHITECTURE.md");
    let mut out: Vec<Fence> = Vec::new();
    let mut section = String::new();
    let mut open: Option<(usize, Fence)> = None;
    for (n, line) in doc.lines().enumerate() {
        let bare = line.trim_start();
        if let Some(language) = bare.strip_prefix("```") {
            match open.take() {
                Some((_, fence)) => out.push(fence),
                None => {
                    let fence = Fence {
                        section: section.clone(),
                        line: n + 1,
                        language: language.into(),
                        text: String::new(),
                    };
                    open = Some((line.len() - bare.len(), fence));
                }
            }
        } else if let Some((indent, fence)) = &mut open {
            let cut = line.len() - bare.len();
            fence.text.push_str(&line[cut.min(*indent)..]);
            fence.text.push('\n');
        } else if let Some(title) = line.strip_prefix("### ").or(line.strip_prefix("## ")) {
            section = title
                .split(' ')
                .next()
                .unwrap()
                .trim_end_matches('.')
                .into();
        }
    }
    assert!(open.is_none(), "a fence is not closed");
    out
}

/// The fenced blocks of sections 4, 6, 7, 8 and 9 that are not OIL source: the section, how the block begins, and why.
/// No block of these sections is deliberately erroneous: the mistakes of 9.5 are inline, and `lang_recovery.rs` has them.
const NOT_OIL: &[(&str, &str, &str)] = &[
    (
        "4.5",
        "Shell = ( Tall ∩ ⋃ Cover )",
        "the formula of a capped shell, in set notation",
    ),
    (
        "6.1",
        "under_e(x,y) = p_e",
        "the plane equations of a roof part",
    ),
    (
        "6.1",
        "TopVol = prism(F⁺)",
        "the roof body as an intersection of half-spaces",
    ),
    (
        "6.5",
        "over q, the roof occupies",
        "the height interval of an assembly",
    ),
    (
        "6.5",
        "Net_k = ( Body_k",
        "the pieces of an assembly, in set notation",
    ),
    (
        "6.6",
        "Shell = ( Tall ∩ Cover )",
        "the formula of a wall under a roof",
    ),
    ("7.5", "s* = ", "where the headroom zone enters a slab"),
    (
        "7.8",
        "α <= 2π / (c + 1)",
        "the bound on a spiral's tread angle",
    ),
    ("9.2", "file      = { item }", "the grammar, in EBNF"),
];

fn in_scope(section: &str) -> bool {
    let major = section.split('.').next().unwrap();
    ["4", "6", "7", "8", "9"].contains(&major)
}

#[test]
fn every_fenced_example_of_the_spec_parses() {
    let mut skipped = vec![0; NOT_OIL.len()];
    let mut parsed = Vec::new();
    let blocks = fences();
    for b in blocks.iter().filter(|b| in_scope(&b.section)) {
        if b.language == "rust" {
            continue;
        }
        let entry = NOT_OIL
            .iter()
            .position(|(s, start, _)| *s == b.section && b.text.trim_start().starts_with(start));
        if let Some(i) = entry {
            skipped[i] += 1;
            continue;
        }
        let name = format!("section {}, line {}", b.section, b.line);
        let ast = clean(&name, &b.text);
        assert!(!ast.body.entries.is_empty(), "{name} is empty");
        parsed.push(b.section.as_str());
    }
    assert_eq!(
        skipped,
        vec![1; NOT_OIL.len()],
        "each entry of NOT_OIL names one block"
    );
    // 7.1 has the stair statements; 9.4 four definitions; 9.6 to 9.8 the models.
    assert_eq!(
        parsed,
        ["7.1", "9.4", "9.4", "9.4", "9.4", "9.6", "9.7", "9.8"]
    );
}

/// The kinds of section 8 whose statements the text quotes inline.
const KINDS: &[&str] = &[
    "level",
    "group",
    "material",
    "wall",
    "parapet",
    "railing",
    "glazing",
    "door",
    "window",
    "skylight",
    "opening",
    "floor",
    "roof",
    "dormer",
    "chimney",
    "stair",
    "box",
    "extrude",
    "solid",
    "column",
    "beam",
    "terrain",
    "water",
    "lot",
    "space",
    "boundary",
    "dimension",
    "plan",
    "roof_plan",
    "elevation",
    "section",
    "schedule",
    "sheet",
    "camera",
    "label",
    "casement",
    "param",
    "let",
    "for",
    "define",
    "defaults",
    "require",
];

/// The statements quoted inside the prose of those sections: a code span that begins with a kind and goes on with a name
/// and a relation, a relation, or a body. An ellipsis stands for what the reader may add, so those are left out.
fn inline_statements() -> Vec<(usize, String)> {
    let doc = read("docs/ARCHITECTURE.md");
    let relations = [
        "on", "in", "against", "at", "along", "from", "through", "under", "joins", "within",
        "facing", "rotated", "of",
    ];
    let mut out = Vec::new();
    let mut section = String::new();
    let mut fenced = false;
    for (n, line) in doc.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if let Some(title) = line.strip_prefix("### ").or(line.strip_prefix("## ")) {
            section = title
                .split(' ')
                .next()
                .unwrap()
                .trim_end_matches('.')
                .into();
        }
        if fenced || !in_scope(&section) {
            continue;
        }
        for code in line.split('`').skip(1).step_by(2) {
            let words: Vec<&str> = code.split(' ').collect();
            let relation = |i: usize| words.get(i).is_some_and(|w| relations.contains(w));
            let statement = match words[0] {
                "param" => code.contains(':'),
                "let" => code.contains('='),
                "for" | "define" | "defaults" => code.ends_with('}'),
                "require" => words.len() > 1,
                _ => {
                    (relation(1) && words.len() > 2)
                        || (relation(2) && words.len() > 3)
                        || (words.get(1..).is_some_and(|w| w.contains(&"{")) && code.ends_with('}'))
                }
            };
            if statement && KINDS.contains(&words[0]) && !code.contains(['…', '<']) {
                out.push((n + 1, code.replace("\\|", "|")));
            }
        }
    }
    out
}

/// Quoted statements that are wrong on purpose, or not whole statements, with the reason.
const NOT_WHOLE: &[(&str, &str)] = &[];

#[test]
fn every_statement_quoted_in_the_prose_parses() {
    let found = inline_statements();
    let mut bad = Vec::new();
    for (line, code) in &found {
        if NOT_WHOLE.iter().any(|(c, _)| c == code) {
            continue;
        }
        let faults = faults(code);
        if !faults.is_empty() {
            bad.push(format!("line {line}: `{code}`: {faults:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert!(found.len() >= 40, "only {} statements found", found.len());
}

/// The fields quoted in the prose parse in the body of a block.
#[test]
fn every_field_quoted_in_the_prose_parses() {
    let doc = read("docs/ARCHITECTURE.md");
    let from = doc.find("\n## 4.").unwrap();
    let to = doc.find("\n## 10.").unwrap();
    let mut found = 0;
    let mut bad = Vec::new();
    for code in doc[from..to].split('`').skip(1).step_by(2) {
        let key = code.split(':').next().unwrap();
        let field = code.contains(": ")
            && key.chars().all(|c| c.is_ascii_lowercase() || c == '_')
            && !key.is_empty();
        // Ellipses, alternatives (`a | b`), types (`Length`) and keys without a value describe a field and are not one.
        let prose = code.contains(['…', '|', '\n', '<', '\\'])
            || code.contains(":,")
            || code.contains(": Length");
        if !field || prose {
            continue;
        }
        found += 1;
        let text = format!("box b {{ {code} }}");
        let (ast, _, diags) = parse(&text);
        let Entry::Item(item) = &ast.body.entries[0] else {
            panic!("{code}")
        };
        assert!(matches!(item.stmt, Stmt::Block { .. }), "{code}");
        if !diags.is_empty() {
            bad.push(format!("`{code}`: {:?}", faults(&text)));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert!(found >= 100, "only {found} fields found");
}
