//! Work package: Renderer and CLI. The command `orbit render`: headless PNGs (11.3).

use std::path::PathBuf;

use super::args::{section, size, usage, Section, Spec};
use super::{CliError, Result};
use crate::render::passes::ViewMode;

pub const USAGE: &str = "render <file> --view <name,…|all|qa> [--size <W>x<H>] [--mode solid|edges|wire] [--hide <sel>]… [--only <sel>]… [--section <name|axis=len>] [--out <dir>] [--qa] [--set name=expr]…";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    pub views: Views,
    pub size: (u32, u32),
    pub mode: ViewMode,
    /// selectors (8.5)
    pub hide: Vec<String>,
    pub only: Vec<String>,
    pub section: Option<Section>,
    pub out: PathBuf,
    /// overrides of the document's parameters
    pub sets: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Views {
    /// the four QA views and the wireframe
    Qa,
    All,
    Named(Vec<String>),
}

pub const DEFAULT_SIZE: (u32, u32) = (1920, 1080);

const SPEC: Spec = Spec {
    words: (1, 1),
    flags: &["--qa"],
    options: &["--view", "--size", "--mode", "--section", "--out"],
    repeated: &["--hide", "--only", "--set"],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    // --qa is shorthand for --view qa --out screenshots.
    let (views, out) = match (w.flag("--qa"), w.list("--view")?) {
        (true, Some(_)) => return usage("--qa already says which views"),
        (true, None) => (Views::Qa, "screenshots"),
        (false, None) => return usage("--view says what to render"),
        (false, Some(names)) => {
            match names[..].iter().map(String::as_str).collect::<Vec<_>>()[..] {
                ["qa"] => (Views::Qa, "."),
                ["all"] => (Views::All, "."),
                _ => (Views::Named(names), "."),
            }
        }
    };
    let mode = match w.choice("--mode", &["solid", "edges", "wire"])? {
        Some("edges") => ViewMode::SolidEdges,
        Some("wire") => ViewMode::Wireframe,
        _ => ViewMode::Solid,
    };
    Ok(Args {
        file: w.model()?,
        views,
        size: w.option("--size").map_or(Ok(DEFAULT_SIZE), |s| size(&s))?,
        mode,
        hide: w.all("--hide").collect(),
        only: w.all("--only").collect(),
        section: w.option("--section").map(|s| section(&s)).transpose()?,
        out: w.path("--out").unwrap_or_else(|| out.into()),
        sets: w.sets()?,
    })
}

pub fn run(_: Args) -> Result<u8> {
    Err(CliError::NotReady("the evaluation engine"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::words;

    #[test]
    fn arguments() {
        let args = parse(&words(&[
            "a.oil",
            "--view",
            "front,porch",
            "--size",
            "640x480",
            "--mode",
            "wire",
            "--hide",
            "kind(roof)",
            "--hide",
            "door",
            "--section",
            "z=1.2m",
            "--out",
            "d",
        ]))
        .unwrap();
        let expected = Args {
            file: "a.oil".into(),
            views: Views::Named(words(&["front", "porch"])),
            size: (640, 480),
            mode: ViewMode::Wireframe,
            hide: words(&["kind(roof)", "door"]),
            only: vec![],
            section: Some(Section::Axis('z', "1.2m".into())),
            out: "d".into(),
            sets: vec![],
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[
            &[],
            &["a.oil"],
            &["a.oil", "--view", "a", "--qa"],
            &["a.oil", "--view", "a", "--mode", "x"],
            &["a.oil", "--view", "a", "--size", "9"],
            &["a.oil", "--view", "a", "--section", "q=1m"],
        ];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }

    #[test]
    fn qa_is_shorthand() {
        let args = parse(&words(&["a.oil", "--qa"])).unwrap();
        assert_eq!((args.views, args.out), (Views::Qa, "screenshots".into()));
        assert_eq!((args.size, args.mode), (DEFAULT_SIZE, ViewMode::Solid));
        let args = parse(&words(&["a.oil", "--view", "qa", "--out", "d"])).unwrap();
        assert_eq!((args.views, args.out), (Views::Qa, "d".into()));
        assert_eq!(
            parse(&words(&["a.oil", "--view", "all"])).unwrap().views,
            Views::All
        );
    }
}
