//! Work package: Renderer and CLI. The command `orbit view`: interactive window with hot reload (11.3).

use std::path::PathBuf;

use super::args::{usage, Spec};
use super::{CliError, Result};

pub const USAGE: &str = "view <file> [--text <file.oil>] [--qa] [--set name=expr]…";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    /// the text that follows an `.orb` (10.4)
    pub text: Option<PathBuf>,
    /// also export the QA screenshots at the start
    pub qa: bool,
    /// overrides of the document's parameters
    pub sets: Vec<(String, String)>,
}

const SPEC: Spec = Spec {
    words: (1, 1),
    flags: &["--qa"],
    options: &["--text"],
    repeated: &["--set"],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    let args = Args {
        file: w.model()?,
        text: w.file("--text", &["oil"])?,
        qa: w.flag("--qa"),
        sets: w.sets()?,
    };
    if args.text.is_some() && args.file.extension().is_some_and(|e| e == "oil") {
        return usage("--text attaches a text to an .orb file");
    }
    Ok(args)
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
        let args = parse(&words(&["a.orb", "--text", "a.oil", "--qa"])).unwrap();
        let expected = Args {
            file: "a.orb".into(),
            text: Some("a.oil".into()),
            qa: true,
            sets: vec![],
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[
            &[],
            &["a.orb", "--text", "b.orb"],
            &["a.oil", "--text", "b.oil"],
        ];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
