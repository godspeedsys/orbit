//! Work package: Renderer and CLI. The command `orbit check`: parse and evaluate; print diagnostics (11.3).

use std::path::PathBuf;

use super::args::Spec;
use super::{CliError, Result};

pub const USAGE: &str =
    "check <file> [--json] [--strict] [--rules irc|ibc|none] [--set name=expr]…";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    pub json: bool,
    /// automatic cuts and caps are errors
    pub strict: bool,
    pub rules: Option<&'static str>,
    /// overrides of the document's parameters
    pub sets: Vec<(String, String)>,
}

const SPEC: Spec = Spec {
    words: (1, 1),
    flags: &["--json", "--strict"],
    options: &["--rules"],
    repeated: &["--set"],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    Ok(Args {
        file: w.model()?,
        json: w.flag("--json"),
        strict: w.flag("--strict"),
        rules: w.choice("--rules", &["irc", "ibc", "none"])?,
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
            "a.oil", "--strict", "--rules", "ibc", "--set", "w=3m",
        ]))
        .unwrap();
        let expected = Args {
            file: "a.oil".into(),
            json: false,
            strict: true,
            rules: Some("ibc"),
            sets: vec![("w".into(), "3m".into())],
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[
            &[],
            &["a.txt"],
            &["a.oil", "--rules", "ubc"],
            &["a.oil", "--set", "w"],
        ];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
