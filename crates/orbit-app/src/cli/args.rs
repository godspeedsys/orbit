//! Work package: Renderer and CLI. Splits the words of a command into positional arguments, flags and options.

use std::path::{Path, PathBuf};

use super::{CliError, Result};

/// What a command accepts. An option takes a value, as the next word or after `=`.
#[derive(Default)]
pub struct Spec {
    /// the least and the most positional arguments
    pub words: (usize, usize),
    pub flags: &'static [&'static str],
    pub options: &'static [&'static str],
    /// options that may be given more than once
    pub repeated: &'static [&'static str],
}

#[derive(Debug, Default)]
pub struct Words {
    words: std::collections::VecDeque<String>,
    flags: Vec<String>,
    options: Vec<(String, String)>,
}

pub fn usage<T>(message: impl Into<String>) -> Result<T> {
    Err(CliError::Usage(message.into()))
}

impl Spec {
    /// Only `--` starts an option, so an expression such as `-30cm` is a word. After a bare `--` everything is.
    pub fn parse(&self, words: &[String]) -> Result<Words> {
        let mut out = Words::default();
        let mut rest = words.iter();
        while let Some(word) = rest.next() {
            if word == "--" {
                out.words.extend(rest.by_ref().cloned());
                break;
            }
            if !word.starts_with("--") {
                out.words.push_back(word.clone());
                continue;
            }
            let (name, inline) = match word.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (word.as_str(), None),
            };
            if self.flags.contains(&name) {
                if inline.is_some() {
                    return usage(format!("{name} takes no value"));
                }
                out.flags.push(name.to_string());
            } else if self.options.contains(&name) || self.repeated.contains(&name) {
                if self.options.contains(&name) && out.options.iter().any(|(n, _)| n == name) {
                    return usage(format!("{name} is given twice"));
                }
                // The next word is the value whatever it looks like, except another option.
                let value =
                    inline.or_else(|| rest.next().filter(|v| !v.starts_with("--")).cloned());
                match value {
                    Some(v) => out.options.push((name.to_string(), v)),
                    None => return usage(format!("{name} needs a value")),
                }
            } else {
                return usage(format!("unknown option {name}"));
            }
        }
        let (min, max) = self.words;
        match out.words.len() {
            n if n < min => usage("an argument is missing"),
            n if n > max => usage(format!("unexpected argument `{}`", out.words[max])),
            _ => Ok(out),
        }
    }
}

impl Words {
    /// The next positional argument.
    pub fn next(&mut self) -> Result<String> {
        match self.words.pop_front() {
            Some(w) => Ok(w),
            None => usage("an argument is missing"),
        }
    }

    pub fn next_if_any(&mut self) -> Option<String> {
        self.words.pop_front()
    }

    /// The next positional argument as a model: an `.oil` or an `.orb` file.
    pub fn model(&mut self) -> Result<PathBuf> {
        file(self.next()?, &["oil", "orb"])
    }

    pub fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }

    pub fn option(&self, name: &str) -> Option<String> {
        self.all(name).next()
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = String> + 'a {
        let named = self.options.iter().filter(move |(n, _)| n == name);
        named.map(|(_, v)| v.clone())
    }

    pub fn path(&self, name: &str) -> Option<PathBuf> {
        self.option(name).map(PathBuf::from)
    }

    pub fn file(&self, name: &str, extensions: &[&str]) -> Result<Option<PathBuf>> {
        self.option(name).map(|v| file(v, extensions)).transpose()
    }

    /// A comma-separated list.
    pub fn list(&self, name: &str) -> Result<Option<Vec<String>>> {
        let Some(value) = self.option(name) else {
            return Ok(None);
        };
        let names: Vec<String> = value.split(',').map(|n| n.trim().to_string()).collect();
        if names.iter().any(String::is_empty) {
            return usage(format!("{name} has an empty name in `{value}`"));
        }
        Ok(Some(names))
    }

    /// An option that takes one of a few words.
    pub fn choice(&self, name: &str, allowed: &[&'static str]) -> Result<Option<&'static str>> {
        let Some(value) = self.option(name) else {
            return Ok(None);
        };
        match allowed.iter().find(|a| **a == value) {
            Some(a) => Ok(Some(a)),
            None => usage(format!(
                "{name} is one of {}, not `{value}`",
                allowed.join(", ")
            )),
        }
    }

    /// The `--set name=expr` overrides of the document's parameters, in order.
    pub fn sets(&self) -> Result<Vec<(String, String)>> {
        let split = |v: String| match v.split_once('=') {
            Some((n, e)) if !n.trim().is_empty() && !e.trim().is_empty() => {
                Ok((n.trim().to_string(), e.trim().to_string()))
            }
            _ => usage(format!("--set takes name=expr, not `{v}`")),
        };
        self.all("--set").map(split).collect()
    }
}

/// A file name with one of the extensions.
pub fn file(name: String, extensions: &[&str]) -> Result<PathBuf> {
    let extension = Path::new(&name).extension().and_then(|e| e.to_str());
    if extension.is_some_and(|e| extensions.contains(&e)) {
        return Ok(PathBuf::from(name));
    }
    let wanted: Vec<String> = extensions.iter().map(|e| format!(".{e}")).collect();
    usage(format!("`{name}` is not an {} file", wanted.join(" or ")))
}

/// `<W>x<H>`, in pixels.
pub fn size(text: &str) -> Result<(u32, u32)> {
    let parts = text.split_once('x').map(|(w, h)| (w.parse(), h.parse()));
    match parts {
        Some((Ok(w), Ok(h))) if w > 0 && h > 0 => Ok((w, h)),
        _ => usage(format!("a size is written 1920x1080, not `{text}`")),
    }
}

/// `--section`: the name of a `section` block, or an axis and a length that the language reads.
#[derive(Clone, Debug, PartialEq)]
pub enum Section {
    Named(String),
    Axis(char, String),
}

pub fn section(text: &str) -> Result<Section> {
    let text = text.trim();
    let Some((axis, length)) = text.split_once('=') else {
        if text.is_empty() {
            return usage("--section needs a name or an axis with a length");
        }
        return Ok(Section::Named(text.to_string()));
    };
    let axis = match axis.trim() {
        "x" => 'x',
        "y" => 'y',
        "z" => 'z',
        other => return usage(format!("a section is cut at x=, y= or z=, not `{other}=`")),
    };
    if length.trim().is_empty() {
        return usage(format!("--section {axis}= needs a length"));
    }
    Ok(Section::Axis(axis, length.trim().to_string()))
}

#[cfg(test)]
pub fn words(line: &[&str]) -> Vec<String> {
    line.iter().map(|w| w.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: Spec = Spec {
        words: (1, 2),
        flags: &["--json"],
        options: &["--out"],
        repeated: &["--set"],
    };

    #[test]
    fn words_flags_and_options_in_any_order() {
        let line = [
            "--json",
            "a.oil",
            "--out",
            "dir",
            "--set",
            "w=3m",
            "-30cm",
            "--set=h=2m",
        ];
        let mut w = SPEC.parse(&words(&line)).unwrap();
        assert!(w.flag("--json") && !w.flag("--strict"));
        assert_eq!(w.path("--out"), Some("dir".into()));
        assert_eq!(
            w.sets().unwrap(),
            [("w".into(), "3m".into()), ("h".into(), "2m".into())]
        );
        assert_eq!(w.model().unwrap(), PathBuf::from("a.oil"));
        assert_eq!(w.next().unwrap(), "-30cm");
        assert!(w.next().is_err() && w.next_if_any().is_none());
    }

    #[test]
    fn everything_after_two_dashes_is_a_word() {
        let mut w = SPEC.parse(&words(&["a", "--", "--json"])).unwrap();
        assert_eq!(
            (w.next().unwrap(), w.next().unwrap()),
            ("a".into(), "--json".into())
        );
        assert!(!w.flag("--json"));
    }

    #[test]
    fn wrong_lines_are_usage_errors() {
        for (line, message) in [
            (&[][..], "an argument is missing"),
            (&["a", "b", "c"], "unexpected argument `c`"),
            (&["a", "--nope"], "unknown option --nope"),
            (&["a", "--json=1"], "--json takes no value"),
            (&["a", "--out"], "--out needs a value"),
            (&["a", "--out", "--json"], "--out needs a value"),
            (&["a", "--out", "x", "--out", "y"], "--out is given twice"),
        ] {
            match SPEC.parse(&words(line)) {
                Err(CliError::Usage(m)) => assert_eq!(m, message),
                other => panic!("{line:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn sets_need_a_name_and_an_expression() {
        for bad in ["w", "=3m", "w=", " = "] {
            assert!(
                SPEC.parse(&words(&["a", "--set", bad]))
                    .unwrap()
                    .sets()
                    .is_err(),
                "{bad}"
            );
        }
        // only the first = splits: the expression may hold more
        let w = SPEC.parse(&words(&["a", "--set", "b=x == y"])).unwrap();
        assert_eq!(w.sets().unwrap(), [("b".into(), "x == y".into())]);
    }

    #[test]
    fn sizes() {
        assert_eq!(size("1920x1080").unwrap(), (1920, 1080));
        for bad in [
            "",
            "1920",
            "0x10",
            "10x0",
            "-1x5",
            "axb",
            "1x2x3",
            "99999999999x1",
        ] {
            assert!(size(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn sections() {
        assert_eq!(section("a").unwrap(), Section::Named("a".into()));
        assert_eq!(
            section("z=1.2m").unwrap(),
            Section::Axis('z', "1.2m".into())
        );
        assert_eq!(
            section("x = 4ft 6in").unwrap(),
            Section::Axis('x', "4ft 6in".into())
        );
        for bad in ["", "w=1m", "z=", "xy=1m"] {
            assert!(section(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn files_and_lists() {
        assert!(file("a.orb".into(), &["oil", "orb"]).is_ok());
        assert!(file("a.txt".into(), &["oil", "orb"]).is_err());
        assert!(file("oil".into(), &["oil"]).is_err());
        let w = SPEC.parse(&words(&["a", "--out", "x, y"])).unwrap();
        assert_eq!(w.list("--out").unwrap(), Some(words(&["x", "y"])));
        let w = SPEC.parse(&words(&["a", "--out", "x,,y"])).unwrap();
        assert!(w.list("--out").is_err());
    }
}
