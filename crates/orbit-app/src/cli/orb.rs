//! Work package: Renderer and CLI. The command `orbit orb`: `info`, `log`, `undo` and `redo` on an `.orb` (11.3).

use std::path::PathBuf;

use super::args::{file, usage, Spec};
use super::{CliError, Result};

pub const USAGE: &str = "orb info|log|undo|redo <file.orb>";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub action: Action,
    pub file: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Info,
    Log,
    Undo,
    Redo,
}

const SPEC: Spec = Spec {
    words: (2, 2),
    flags: &[],
    options: &[],
    repeated: &[],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    let action = match w.next()?.as_str() {
        "info" => Action::Info,
        "log" => Action::Log,
        "undo" => Action::Undo,
        "redo" => Action::Redo,
        other => return usage(format!("orb does info, log, undo or redo, not `{other}`")),
    };
    Ok(Args {
        action,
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
        let args = parse(&words(&["undo", "a.orb"])).unwrap();
        let expected = Args {
            action: Action::Undo,
            file: "a.orb".into(),
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[&[], &["info"], &["fork", "a.orb"], &["info", "a.oil"]];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
