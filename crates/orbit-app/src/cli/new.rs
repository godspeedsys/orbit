//! Work package: Renderer and CLI. The command `orbit new`: a document with its module, units and catalogue pinned
//! (4.8) (11.3).

use std::path::PathBuf;

use super::args::Spec;
use super::{CliError, Result};

pub const USAGE: &str = "new <file> [--module metric|imperial] [--units metric|imperial]";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    pub module: &'static str,
    pub units: &'static str,
}

const SPEC: Spec = Spec {
    words: (1, 1),
    flags: &[],
    options: &["--module", "--units"],
    repeated: &[],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    let systems = &["metric", "imperial"];
    Ok(Args {
        file: w.model()?,
        module: w.choice("--module", systems)?.unwrap_or("metric"),
        units: w.choice("--units", systems)?.unwrap_or("metric"),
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
        let args = parse(&words(&["a.oil", "--module", "imperial"])).unwrap();
        let expected = Args {
            file: "a.oil".into(),
            module: "imperial",
            units: "metric",
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[&[], &["a.oil", "--units", "dual"]];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
