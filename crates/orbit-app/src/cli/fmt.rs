//! Work package: Renderer and CLI. The command `orbit fmt`: canonical formatting (11.3).

use std::path::PathBuf;

use super::args::{file, Spec};
use super::{CliError, Result};

pub const USAGE: &str = "fmt <file.oil> [--check]";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    /// only say whether the file would change
    pub check: bool,
}

const SPEC: Spec = Spec {
    words: (1, 1),
    flags: &["--check"],
    options: &[],
    repeated: &[],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    Ok(Args {
        file: file(w.next()?, &["oil"])?,
        check: w.flag("--check"),
    })
}

pub fn run(_: Args) -> Result<u8> {
    Err(CliError::NotReady("the language"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::words;

    #[test]
    fn arguments() {
        let args = parse(&words(&["a.oil", "--check"])).unwrap();
        let expected = Args {
            file: "a.oil".into(),
            check: true,
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[&[], &["a.orb"]];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
