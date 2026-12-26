//! Work package: Renderer and CLI. The command `orbit import`: merge a text file into an `.orb` (10.4) (11.3).

use std::path::PathBuf;

use super::args::{file, usage, Spec};
use super::{CliError, Result};

pub const USAGE: &str =
    "import <file.oil> --into <file.orb> [--dry-run] [--base <file.oil>] [--replace]";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    pub into: PathBuf,
    pub dry_run: bool,
    /// the text the import was edited from
    pub base: Option<PathBuf>,
    pub replace: bool,
}

const SPEC: Spec = Spec {
    words: (1, 1),
    flags: &["--dry-run", "--replace"],
    options: &["--into", "--base"],
    repeated: &[],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    let Some(into) = w.file("--into", &["orb"])? else {
        return usage("--into names the .orb file to import into");
    };
    Ok(Args {
        file: file(w.next()?, &["oil"])?,
        into,
        dry_run: w.flag("--dry-run"),
        base: w.file("--base", &["oil"])?,
        replace: w.flag("--replace"),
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
            "a.oil",
            "--into",
            "a.orb",
            "--dry-run",
            "--base",
            "b.oil",
        ]))
        .unwrap();
        let expected = Args {
            file: "a.oil".into(),
            into: "a.orb".into(),
            dry_run: true,
            base: Some("b.oil".into()),
            replace: false,
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[
            &[],
            &["a.oil"],
            &["a.orb", "--into", "b.orb"],
            &["a.oil", "--into", "b.oil"],
        ];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
