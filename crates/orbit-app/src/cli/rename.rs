//! Work package: Renderer and CLI. The command `orbit rename`: one `SetName` (11.3).

use std::path::PathBuf;

use super::args::Spec;
use super::{CliError, Result};

pub const USAGE: &str = "rename <file> <ref> <name> [--text <file.oil>]";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    pub target: String,
    pub name: String,
    /// the attached text that follows the change (10.4)
    pub text: Option<PathBuf>,
}

const SPEC: Spec = Spec {
    words: (3, 3),
    flags: &[],
    options: &["--text"],
    repeated: &[],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    Ok(Args {
        file: w.model()?,
        target: w.next()?,
        name: w.next()?,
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
        let args = parse(&words(&["f.oil", "g.a", "b"])).unwrap();
        let expected = Args {
            file: "f.oil".into(),
            target: "g.a".into(),
            name: "b".into(),
            text: None,
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[&[], &["f.oil", "a"]];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
