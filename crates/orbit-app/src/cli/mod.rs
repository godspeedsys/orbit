//! Work package: Renderer and CLI. The command line of 11.3, one file per command.
//!
//! Each file has a `USAGE`, an `Args`, a `parse` that turns the words after the command's name into `Args`, and a `run`.

mod add;
mod args;
mod check;
mod demo_scene;
mod draw;
mod export;
mod fix;
mod fmt;
mod import;
mod new;
mod orb;
mod proof_check;
mod prove;
mod rename;
mod render;
mod rm;
mod schema;
mod set;
mod sync;
mod view;

/// The exit statuses of 11.3.
pub const SUCCESS: u8 = 0;
/// The model has errors or unproven obligations.
pub const MODEL_ERRORS: u8 = 1;
/// A usage or I/O error.
pub const FAILURE: u8 = 2;

#[derive(Debug)]
pub enum CliError {
    /// The command line is wrong.
    Usage(String),
    /// The command waits for another part of the program, which is named.
    NotReady(&'static str),
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for CliError {
    fn from(e: anyhow::Error) -> CliError {
        CliError::Failed(e)
    }
}

pub type Result<T> = std::result::Result<T, CliError>;

struct Command {
    name: &'static str,
    usage: &'static str,
    run: fn(&[String]) -> Result<u8>,
}

macro_rules! commands {
    ($($name:literal $module:ident),+ $(,)?) => {
        &[$(Command {
            name: $name,
            usage: $module::USAGE,
            run: |words| $module::run($module::parse(words)?),
        }),+]
    };
}

const COMMANDS: &[Command] = commands![
    "check" check,
    "prove" prove,
    "proof-check" proof_check,
    "render" render,
    "draw" draw,
    "view" view,
    "fmt" fmt,
    "fix" fix,
    "schema" schema,
    "new" new,
    "set" set,
    "add" add,
    "rename" rename,
    "rm" rm,
    "import" import,
    "export" export,
    "orb" orb,
    "sync" sync,
    "demo-scene" demo_scene,
];

/// Runs the command line and returns the exit status. Without arguments it is `orbit view models/tudor.oil --qa`.
pub fn main(words: &[String]) -> u8 {
    let default = ["view", "models/tudor.oil", "--qa"].map(String::from);
    let words = if words.is_empty() {
        &default[..]
    } else {
        words
    };
    let (name, rest) = match words {
        [name, rest @ ..] => (name.as_str(), rest),
        [] => return FAILURE,
    };
    match name {
        "help" | "--help" | "-h" => {
            print!("{}", help());
            return SUCCESS;
        }
        "--version" | "-V" => {
            println!("orbit {}", env!("CARGO_PKG_VERSION"));
            return SUCCESS;
        }
        _ => {}
    }
    let Some(command) = COMMANDS.iter().find(|c| c.name == name) else {
        eprintln!("orbit: there is no command `{name}`\n\n{}", help());
        return FAILURE;
    };
    if rest.iter().any(|w| w == "--help") {
        println!("usage: orbit {}", command.usage);
        return SUCCESS;
    }
    match (command.run)(rest) {
        Ok(status) => status,
        Err(CliError::Usage(message)) => {
            eprintln!("orbit {name}: {message}\nusage: orbit {}", command.usage);
            FAILURE
        }
        Err(CliError::NotReady(part)) => {
            eprintln!("orbit {name}: not available yet: it waits for {part}");
            FAILURE
        }
        Err(CliError::Failed(e)) => {
            eprintln!("orbit {name}: {e:#}");
            FAILURE
        }
    }
}

fn help() -> String {
    let lines = COMMANDS.iter().map(|c| format!("  orbit {}\n", c.usage));
    format!("usage:\n{}", lines.collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(line: &[&str]) -> u8 {
        main(&line.iter().map(|w| w.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn every_command_of_11_3_is_there_and_its_usage_starts_with_its_name() {
        let names: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
        let spec = [
            "check",
            "prove",
            "proof-check",
            "render",
            "draw",
            "view",
            "fmt",
            "fix",
            "schema",
            "new",
            "set",
            "add",
            "rename",
            "rm",
            "import",
            "export",
            "orb",
            "sync",
        ];
        assert_eq!(names[..spec.len()], spec);
        for c in COMMANDS {
            assert!(c.usage.starts_with(c.name), "{}", c.usage);
            assert_eq!(status(&[c.name, "--help"]), SUCCESS);
            assert!(help().contains(c.usage));
        }
    }

    #[test]
    fn exit_statuses() {
        assert_eq!(status(&["help"]), SUCCESS);
        assert_eq!(status(&["--version"]), SUCCESS);
        assert_eq!(status(&["frobnicate"]), FAILURE);
        assert_eq!(status(&["check"]), FAILURE);
        assert_eq!(status(&["check", "a.oil"]), FAILURE); // until the engine is there
    }
}
