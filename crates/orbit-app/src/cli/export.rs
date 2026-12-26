//! Work package: Renderer and CLI. The command `orbit export`: print an `.orb` as text (10.4) (11.3).

use std::path::PathBuf;

use super::args::{file, Spec};
use super::{CliError, Result};

pub const USAGE: &str = "export <file.orb> [--out <file.oil>]";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    /// None: standard output
    pub out: Option<PathBuf>,
}

const SPEC: Spec = Spec {
    words: (1, 1),
    flags: &[],
    options: &["--out"],
    repeated: &[],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    Ok(Args {
        file: file(w.next()?, &["orb"])?,
        out: w.file("--out", &["oil"])?,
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
        let args = parse(&words(&["a.orb", "--out", "a.oil"])).unwrap();
        let expected = Args {
            file: "a.orb".into(),
            out: Some("a.oil".into()),
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[&[], &["a.oil"], &["a.orb", "--out", "b.orb"]];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
