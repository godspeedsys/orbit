//! Work package: Renderer and CLI. The command `orbit schema`: print the schema of kinds and classes (11.3).

use super::args::{usage, Spec};
use super::{CliError, Result};

pub const USAGE: &str = "schema [<kind>|<class>] [--card|--json|--markdown]";

#[derive(Debug, PartialEq)]
pub struct Args {
    /// a kind or a class; None: the whole catalogue
    pub of: Option<String>,
    pub format: Format,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Text,
    Card,
    Json,
    Markdown,
}

const SPEC: Spec = Spec {
    words: (0, 1),
    flags: &["--card", "--json", "--markdown"],
    options: &[],
    repeated: &[],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let mut w = SPEC.parse(words)?;
    let all = [
        ("--card", Format::Card),
        ("--json", Format::Json),
        ("--markdown", Format::Markdown),
    ];
    let mut given = all.into_iter().filter(|(name, _)| w.flag(name));
    let format = given.next().map_or(Format::Text, |(_, f)| f);
    if given.next().is_some() {
        return usage("--card, --json and --markdown exclude one another");
    }
    let of = w.next_if_any();
    Ok(Args { of, format })
}

pub fn run(_: Args) -> Result<u8> {
    Err(CliError::NotReady("the catalogue"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::words;

    #[test]
    fn arguments() {
        let args = parse(&words(&["roof", "--json"])).unwrap();
        let expected = Args {
            of: Some("roof".into()),
            format: Format::Json,
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[&["a", "b"], &["--card", "--json"]];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
