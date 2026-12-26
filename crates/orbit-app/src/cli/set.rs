//! Work package: Renderer and CLI. The command `orbit set`: one `SetField` (11.3).

use std::path::PathBuf;

use super::args::{usage, Spec};
use super::{CliError, Result};

pub const USAGE: &str = "set <file> <ref>.<param> <expr> [--text <file.oil>]";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: PathBuf,
    pub target: String,
    pub param: String,
    pub expr: String,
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
    let file = w.model()?;
    let field = w.next()?;
    let (target, param) = match field.rsplit_once('.') {
        Some((t, p)) if !t.is_empty() && !p.is_empty() => (t.to_string(), p.to_string()),
        _ => return usage(format!("a field is written block.param, not `{field}`")),
    };
    Ok(Args {
        file,
        target,
        param,
        expr: w.next()?,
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
        let args = parse(&words(&["f.orb", "up.rail_left.height", "-30cm"])).unwrap();
        let expected = Args {
            file: "f.orb".into(),
            target: "up.rail_left".into(),
            param: "height".into(),
            expr: "-30cm".into(),
            text: None,
        };
        assert_eq!(args, expected);
        let bad: &[&[&str]] = &[
            &[],
            &["f.orb", "a.b"],
            &["f.orb", "thickness", "1m"],
            &["f.orb", "a.", "1m"],
            &["f.orb", ".b", "1m"],
        ];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
