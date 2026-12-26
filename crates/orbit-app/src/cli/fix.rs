//! Work package: Renderer and CLI. The command `orbit fix`: apply every machine-applicable fix (2.8) (11.3).

use std::path::PathBuf;

use super::args::Spec;
use super::{CliError, Result};

pub const USAGE: &str = "fix <file> [--text <file.oil>] [--set name=expr]…";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    /// the attached text that follows the change (10.4)
    pub text: Option<PathBuf>,
    /// overrides of the document's parameters
    pub sets: Vec<(String, String)>,
}

const SPEC: Spec = Spec {
    words: (1, 1),
    flags: &[],
    options: &["--text"],
    repeated: &["--set"],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    Ok(Args {
        file: w.model()?,
        text: w.file("--text", &["oil"])?,
        sets: w.sets()?,
    })
}

pub fn run(_: Args) -> Result<u8> {
    Err(CliError::NotReady("the language and the evaluation engine"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::words;

    #[test]
    fn arguments() {
        let args = parse(&words(&["a.orb", "--text", "a.oil", "--set", "w=3m"])).unwrap();
        let expected = Args {
            file: "a.orb".into(),
            text: Some("a.oil".into()),
            sets: vec![("w".into(), "3m".into())],
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[&[], &["a.orb", "--text", "a.txt"], &["a.orb", "--set", "w"]];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
