//! Work package: Renderer and CLI. The command `orbit prove`: evaluate, certify, run the checker, print the report
//! (11.3).

use std::path::PathBuf;

use super::args::Spec;
use super::{CliError, Result};

pub const USAGE: &str =
    "prove <file> [--json] [--bundle <out.orbproof>] [--only <selector>] [--set name=expr]…";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    pub json: bool,
    pub bundle: Option<PathBuf>,
    /// limits which obligations are listed; the bundle and the verdict cover the whole model
    pub only: Option<String>,
    /// overrides of the document's parameters
    pub sets: Vec<(String, String)>,
}

const SPEC: Spec = Spec {
    words: (1, 1),
    flags: &["--json"],
    options: &["--bundle", "--only"],
    repeated: &["--set"],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    Ok(Args {
        file: w.model()?,
        json: w.flag("--json"),
        bundle: w.file("--bundle", &["orbproof"])?,
        only: w.option("--only"),
        sets: w.sets()?,
    })
}

pub fn run(_: Args) -> Result<u8> {
    Err(CliError::NotReady("the evaluation engine and the prover"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::words;

    #[test]
    fn arguments() {
        let args = parse(&words(&[
            "a.orb",
            "--bundle",
            "b.orbproof",
            "--only",
            "kind(roof)",
            "--json",
        ]))
        .unwrap();
        let expected = Args {
            file: "a.orb".into(),
            json: true,
            bundle: Some("b.orbproof".into()),
            only: Some("kind(roof)".into()),
            sets: vec![],
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[&[], &["a.oil", "--bundle", "b.zip"], &["a.oil", "--only"]];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
