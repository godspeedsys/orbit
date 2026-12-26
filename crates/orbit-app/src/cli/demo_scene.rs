//! Work package: Renderer and CLI. The temporary command `orbit demo-scene`: renders the hand-built house of
//! `render::fixtures`, until the engine can evaluate a model. It is not part of 11.3 and goes when `orbit render` works.

use std::path::PathBuf;
use std::time::SystemTime;

use anyhow::Context;
use orbit_core::num::V3;

use super::args::{section, size, usage, Section, Spec};
use super::render::DEFAULT_SIZE;
use super::{Result, SUCCESS};
use crate::render::gpu_scene::DrawList;
use crate::render::headless::{qa_set, save_numbered, Headless};
use crate::render::passes::{axis_section, FrameSettings, ViewMode};
use crate::render::{fixtures, views};
use crate::window::{self, Update};

pub const USAGE: &str = "demo-scene [--out <dir>] [--size <W>x<H>] [--shadows] [--section <axis=metres>] [--hide <name>]… \
                         [--window [--frames <n>]]";

#[derive(Debug, PartialEq)]
pub struct Args {
    /// None: write no pictures
    pub out: Option<PathBuf>,
    pub size: (u32, u32),
    pub shadows: bool,
    pub section: Option<(char, f64)>,
    pub hide: Vec<String>,
    pub window: bool,
    pub frames: Option<u32>,
}

const SPEC: Spec = Spec {
    words: (0, 0),
    flags: &["--shadows", "--window"],
    options: &["--out", "--size", "--section", "--frames"],
    repeated: &["--hide"],
};

pub fn parse(words: &[String]) -> Result<Args> {
    let w = SPEC.parse(words)?;
    let section = match w.option("--section").map(|s| section(&s)).transpose()? {
        None => None,
        Some(Section::Axis(axis, at)) => match at.strip_suffix('m').unwrap_or(&at).parse::<f64>() {
            Ok(at) if at.is_finite() => Some((axis, at)),
            _ => return usage(format!("this command reads metres only, not `{at}`")),
        },
        Some(Section::Named(name)) => return usage(format!("the demo has no section `{name}`")),
    };
    let frames = match w.option("--frames").map(|f| f.parse::<u32>()) {
        None => None,
        Some(Ok(n)) if n > 0 => Some(n),
        Some(_) => return usage("--frames is a positive number"),
    };
    let args = Args {
        out: w.path("--out"),
        size: w.option("--size").map_or(Ok(DEFAULT_SIZE), |s| size(&s))?,
        shadows: w.flag("--shadows"),
        section,
        hide: w.all("--hide").collect(),
        window: w.flag("--window"),
        frames,
    };
    if args.out.is_none() && !args.window {
        return usage("say --out <dir>, --window or both");
    }
    Ok(args)
}

pub fn run(args: Args) -> Result<u8> {
    let scene = fixtures::house().context("the demo scene is not a solid")?;
    let settings = FrameSettings {
        shadows: args.shadows,
        ..FrameSettings::default()
    };
    if let Some(out) = &args.out {
        let mut gpu = Headless::new()?;
        let mut pictures = qa_set(&mut gpu, &scene, &settings, args.size)?;

        // What the QA set does not show: the edges over the fills, a view of the scene's own, a section, a filter.
        let list = DrawList::filtered(&scene, |i| !args.hide.contains(&i.name));
        let uploaded = gpu.upload(&scene);
        let aspect = args.size.0 as f32 / args.size.1 as f32;
        for (label, view) in [
            ("edges", "front"),
            ("porch", "porch"),
            ("rear-edges", "rear"),
        ] {
            let camera = views::camera(&scene, view, aspect).context("the demo")?;
            let axis = |a| match a {
                'x' => V3::X,
                'y' => V3::Y,
                _ => V3::Z,
            };
            let settings = FrameSettings {
                mode: ViewMode::SolidEdges,
                section: args
                    .section
                    .map(|(a, at)| axis_section(axis(a), at, &camera, scene.origin)),
                ..settings
            };
            pictures.push((
                label,
                gpu.render(&uploaded, &list, &camera, &settings, args.size)?,
            ));
        }
        for path in save_numbered(out, &pictures, SystemTime::now())? {
            println!("{}", path.display());
        }
    }
    if args.window {
        let options = window::Options {
            title: "Orbit: demo scene".into(),
            settings: FrameSettings {
                shadows: true,
                ..settings
            },
            frames: args.frames,
        };
        window::run(scene, options, || Update::None)?;
    }
    Ok(SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{args::words, CliError};

    #[test]
    fn arguments() {
        let line = [
            "--out",
            "d",
            "--section",
            "z=1.2m",
            "--hide",
            "attic",
            "--shadows",
        ];
        let args = parse(&words(&line)).unwrap();
        assert_eq!(
            (args.out, args.section),
            (Some("d".into()), Some(('z', 1.2)))
        );
        assert_eq!(
            (args.hide, args.shadows, args.size),
            (words(&["attic"]), true, DEFAULT_SIZE)
        );
        assert_eq!(
            parse(&words(&["--window", "--frames", "3"]))
                .unwrap()
                .frames,
            Some(3)
        );
        let bad: &[&[&str]] = &[
            &[],
            &["house.oil", "--window"],
            &["--window", "--frames", "0"],
            &["--window", "--section", "a"],
            &["--window", "--section", "z=4ft"],
            &["--window", "--section", "z=1200mm"],
            &["--window", "--section", "z=1.2mm"],
            &["--window", "--section", "z=m"],
            &["--window", "--section", "z=inf"],
        ];
        for line in bad {
            assert!(
                matches!(parse(&words(line)), Err(CliError::Usage(_))),
                "{line:?}"
            );
        }
    }
}
