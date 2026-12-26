//! Work package: Renderer and CLI. The command `orbit rm`: one `Delete` (11.3).

use std::path::PathBuf;

use super::args::Spec;
use super::{CliError, Result};

pub const USAGE: &str = "rm <file> <ref> [--text <file.oil>]";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    pub target: String,
    /// the attached text that follows the change (10.4)
    pub text: Option<PathBuf>,
}

const SPEC: Spec = Spec {
    words: (2, 2),
    flags: &[],
    options: &["--text"],
    repeated: &[],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    Ok(Args {
        file: w.model()?,
        target: w.next()?,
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
        let args = parse(&words(&["f.orb", "a", "--text", "f.oil"])).unwrap();
        let expected = Args {
            file: "f.orb".into(),
            target: "a".into(),
            text: Some("f.oil".into()),
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[&[], &["f.oil"], &["f.oil", "a", "b"]];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
