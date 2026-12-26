//! Work package: Renderer and CLI. The `orbit` binary (sections 11.2 and 11.3).
// The commands that need the engine, the store or the drawings are parsed but do not run yet, so parts of what they
// parse and of what they will call are unused.
#![allow(dead_code)]

mod cli;
mod reload;
mod render;
mod window;

use std::process::ExitCode;

fn main() -> ExitCode {
    env_logger::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    ExitCode::from(cli::main(&args))
}

/// An empty directory under `target/` for one test.
#[cfg(test)]
fn test_dir(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/orbit-app-tests")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("cannot create a test directory");
    dir
}
