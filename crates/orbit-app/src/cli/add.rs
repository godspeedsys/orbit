//! Work package: Renderer and CLI. The command `orbit add`: insert a statement (11.3).

use std::path::PathBuf;

use super::args::Spec;
use super::{CliError, Result};

pub const USAGE: &str =
    "add <file> '<statement>' [--into <ref>] [--after <ref>] [--text <file.oil>]";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    pub statement: String,
    pub into: Option<String>,
    pub after: Option<String>,
    /// the attached text that follows the change (10.4)
    pub text: Option<PathBuf>,
}

const SPEC: Spec = Spec {
    words: (2, 2),
    flags: &[],
    options: &["--into", "--after", "--text"],
    repeated: &[],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    Ok(Args {
        file: w.model()?,
        statement: w.next()?,
        into: w.option("--into"),
        after: w.option("--after"),
        text: w.file("--text", &["oil"])?,
    })
}

pub fn run(_: Args) -> Result<u8> {
    Err(CliError::NotReady("the language and the store"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::words;

    #[test]
    fn arguments() {
        let args = parse(&words(&[
            "f.oil",
            "wall a on ground",
            "--into",
            "g",
            "--after",
            "b",
        ]))
        .unwrap();
        let expected = Args {
            file: "f.oil".into(),
            statement: "wall a on ground".into(),
            into: Some("g".into()),
            after: Some("b".into()),
            text: None,
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[&[], &["f.oil"], &["f.oil", "wall", "a"]];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
