//! Work package: Renderer and CLI. The command `orbit sync`: `status` of the replica in an `.orb` (10.6) (11.3).

use std::path::PathBuf;

use super::args::{file, usage, Spec};
use super::{CliError, Result};

pub const USAGE: &str = "sync status <file.orb>";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
}

const SPEC: Spec = Spec {
    words: (2, 2),
    flags: &[],
    options: &[],
    repeated: &[],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    match w.next()?.as_str() {
        "status" => {}
        other => return usage(format!("sync does status, not `{other}`")),
    }
    Ok(Args {
        file: file(w.next()?, &["orb"])?,
    })
}

pub fn run(_: Args) -> Result<u8> {
    Err(CliError::NotReady("the store"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::words;

    #[test]
    fn arguments() {
        let args = parse(&words(&["status", "a.orb"])).unwrap();
        let expected = Args {
            file: "a.orb".into(),
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[&[], &["status"], &["push", "a.orb"], &["status", "a.oil"]];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
