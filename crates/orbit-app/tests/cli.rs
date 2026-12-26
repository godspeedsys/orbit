//! The `orbit` binary from outside: exit statuses, messages, and the pictures of `demo-scene`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn orbit(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orbit"))
        .args(args)
        .output()
        .expect("the binary runs")
}

fn empty_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn usage_errors_exit_with_2_and_say_what_is_wrong() {
    for (args, message) in [
        (&["frobnicate"][..], "there is no command `frobnicate`"),
        (&["check"], "an argument is missing"),
        (
            &["check", "house.txt"],
            "`house.txt` is not an .oil or .orb file",
        ),
        (&["render", "a.oil"], "--view says what to render"),
        (&["demo-scene"], "say --out <dir>"),
    ] {
        let out = orbit(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(
            text.contains(message) && text.contains("usage"),
            "{args:?}: {text}"
        );
    }
}

#[test]
fn a_command_that_waits_for_another_part_says_so() {
    let out = orbit(&["prove", "models/starter.oil"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not available yet"));
}

#[test]
fn help_lists_the_commands() {
    let out = orbit(&["--help"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("orbit render <file>"));
}

#[test]
fn demo_scene_writes_the_qa_views_and_the_wireframe() {
    let dir = empty_dir("demo_scene");
    let out = orbit(&[
        "demo-scene",
        "--out",
        dir.to_str().unwrap(),
        "--size",
        "160x120",
    ]);
    let errors = String::from_utf8_lossy(&out.stderr);
    if errors.contains("no GPU adapter") {
        eprintln!("skipped: {errors}");
        return;
    }
    assert_eq!(out.status.code(), Some(0), "{errors}");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    for (i, view) in ["front", "gable", "rear", "above", "wireframe"]
        .iter()
        .enumerate()
    {
        assert!(names[i].starts_with(&format!("{:03}_", i + 1)), "{names:?}");
        assert!(names[i].ends_with(&format!("_{view}.png")), "{names:?}");
        assert_eq!(
            image::image_dimensions(dir.join(&names[i])).unwrap(),
            (160, 120)
        );
    }
}
