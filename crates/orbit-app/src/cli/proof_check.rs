//! Work package: Renderer and CLI. The command `orbit proof-check`: run only the checker on an existing bundle
//! (11.3).

use std::path::PathBuf;

use super::args::{file, Spec};
use super::{CliError, Result};

pub const USAGE: &str = "proof-check <bundle.orbproof> [--json]";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub bundle: PathBuf,
    pub json: bool,
}

const SPEC: Spec = Spec {
    words: (1, 1),
    flags: &["--json"],
    options: &[],
    repeated: &[],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    Ok(Args {
        bundle: file(w.next()?, &["orbproof"])?,
        json: w.flag("--json"),
    })
}

pub fn run(_: Args) -> Result<u8> {
    Err(CliError::NotReady("the checker"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::words;

    #[test]
    fn arguments() {
        let args = parse(&words(&["b.orbproof", "--json"])).unwrap();
        let expected = Args {
            bundle: "b.orbproof".into(),
            json: true,
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[&[], &["a.oil"]];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
