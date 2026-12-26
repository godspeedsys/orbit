//! Work package: Renderer and CLI. The command `orbit draw`: working drawings (section 13) (11.3).

use std::path::PathBuf;

use super::args::Spec;
use super::{CliError, Result};

pub const USAGE: &str = "draw <file> [--sheets <name,…|all>] [--units metric|imperial|dual] [--format svg|pdf] [--out <dir>] [--set name=expr]…";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    /// None: all
    pub sheets: Option<Vec<String>>,
    /// None: the document's
    pub units: Option<&'static str>,
    pub format: &'static str,
    pub out: PathBuf,
    /// overrides of the document's parameters
    pub sets: Vec<(String, String)>,
}

const SPEC: Spec = Spec {
    words: (1, 1),
    flags: &[],
    options: &["--sheets", "--units", "--format", "--out"],
    repeated: &["--set"],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    Ok(Args {
        file: w.model()?,
        sheets: w.list("--sheets")?.filter(|s| s[..] != ["all"]),
        units: w.choice("--units", &["metric", "imperial", "dual"])?,
        format: w.choice("--format", &["svg", "pdf"])?.unwrap_or("svg"),
        out: w.path("--out").unwrap_or_else(|| ".".into()),
        sets: w.sets()?,
    })
}

pub fn run(_: Args) -> Result<u8> {
    Err(CliError::NotReady("the evaluation engine and the drawings"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::words;

    #[test]
    fn arguments() {
        let args = parse(&words(&[
            "a.oil",
            "--sheets",
            "a101,a102",
            "--units",
            "dual",
            "--format",
            "pdf",
            "--out",
            "d",
        ]))
        .unwrap();
        let expected = Args {
            file: "a.oil".into(),
            sheets: Some(words(&["a101", "a102"])),
            units: Some("dual"),
            format: "pdf",
            out: "d".into(),
            sets: vec![],
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[
            &[],
            &["a.oil", "--units", "feet"],
            &["a.oil", "--format", "dxf"],
            &["a.oil", "--sheets", ","],
        ];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }

    #[test]
    fn all_sheets_is_the_default() {
        for line in [&["a.oil"][..], &["a.oil", "--sheets", "all"]] {
            let args = parse(&words(line)).unwrap();
            assert_eq!((args.sheets, args.format), (None, "svg"));
        }
    }
}
