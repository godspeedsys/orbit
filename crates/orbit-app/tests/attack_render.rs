//! Adversarial tests of the renderer and the command line (section 11 of docs/ARCHITECTURE.md).
//!
//! `orbit-app` is a binary crate, so the renderer's modules are compiled into this test by path. They name one
//! another through `super::`, which is this file; their own unit tests therefore run here a second time. The pictures
//! need a GPU adapter; without one those tests print why and pass. Expected values are worked out here from the
//! specification, never taken from the code under test.
//!
//! Set `ATTACK_DUMP=<dir>` to have the pictures written there for a look.
#![allow(dead_code)]

#[path = "../src/render/camera.rs"]
mod camera;
#[path = "../src/render/fixtures.rs"]
mod fixtures;
#[path = "../src/render/gpu_scene.rs"]
mod gpu_scene;
#[path = "../src/render/headless.rs"]
mod headless;
#[path = "../src/render/passes.rs"]
mod passes;
#[path = "../src/render/pipeline.rs"]
mod pipeline;
#[path = "../src/render/views.rs"]
mod views;

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

use image::RgbaImage;
use nalgebra::Point3;
use orbit_core::ids::{InstId, MaterialId};
use orbit_core::num::{Plane, V3};
use orbit_core::scene::{ItemMesh, Material, NamedView, Scene};

use camera::{local, Camera};
use gpu_scene::DrawList;
use headless::{qa_set, save_numbered, Headless, NoAdapter};
use passes::{axis_section, FrameSettings, ViewMode};

/// The unit tests inside the included modules ask the crate for a scratch directory.
fn test_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("attack_render")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("cannot create a test directory");
    dir
}

fn orbit(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orbit"))
        .args(args)
        .output()
        .expect("the binary runs")
}

fn gpu() -> Option<MutexGuard<'static, Headless>> {
    static GPU: OnceLock<Option<Mutex<Headless>>> = OnceLock::new();
    let gpu = GPU.get_or_init(|| match Headless::new() {
        Ok(gpu) => Some(Mutex::new(gpu)),
        Err(e) if e.is::<NoAdapter>() => None,
        Err(e) => panic!("{e:#}"),
    });
    if gpu.is_none() {
        eprintln!("skipped: {NoAdapter}");
    }
    gpu.as_ref()
        .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()))
}

fn v(x: f64, y: f64, z: f64) -> V3 {
    V3::new(x, y, z)
}

/// An sRGB colour as 0xRRGGBB.
fn material(id: u128, name: &str, rgb: u32) -> Material {
    let channel = |shift: u32| (rgb >> shift & 0xff) as f32 / 255.0;
    Material::new(
        MaterialId(id),
        name,
        [channel(16), channel(8), channel(0), 1.0],
    )
}

/// The faces of a box whose vertices are numbered x + 2y + 4z, each counter-clockwise seen from outside.
const BOX_RINGS: [&[usize]; 6] = [
    &[0, 4, 6, 2],
    &[1, 3, 7, 5],
    &[0, 1, 5, 4],
    &[2, 6, 7, 3],
    &[0, 2, 3, 1],
    &[4, 5, 7, 6],
];

fn box_item(id: u128, name: &str, a: V3, b: V3, m: &Material) -> ItemMesh {
    let verts: Vec<V3> = (0..8)
        .map(|i| {
            V3::new(
                if i & 1 == 0 { a.x } else { b.x },
                if i & 2 == 0 { a.y } else { b.y },
                if i & 4 == 0 { a.z } else { b.z },
            )
        })
        .collect();
    let mut item = ItemMesh::new(InstId(id), name, "box", "object");
    item.push_solid(&verts, &BOX_RINGS, m)
        .expect("a box is a solid");
    item
}

/// The pixel that shows a point of the world.
fn pixel_of(scene: &Scene, camera: &Camera, size: (u32, u32), p: V3) -> (u32, u32) {
    let mut fitted = camera.clone();
    fitted.fit_clip(&scene.bounds, scene.origin);
    let q: Point3<f32> = fitted
        .view_projection_matrix()
        .transform_point(&local(p, scene.origin));
    let x = (q.x * 0.5 + 0.5) * size.0 as f32;
    let y = (0.5 - q.y * 0.5) * size.1 as f32;
    assert!(
        x >= 0.0 && y >= 0.0 && x < size.0 as f32 && y < size.1 as f32,
        "{p:?} is outside the picture: {x} {y}"
    );
    (x as u32, y as u32)
}

fn at(picture: &RgbaImage, scene: &Scene, camera: &Camera, p: V3) -> [u8; 3] {
    let (x, y) = pixel_of(scene, camera, picture.dimensions(), p);
    let [r, g, b, _] = picture.get_pixel(x, y).0;
    [r, g, b]
}

fn render(
    gpu: &mut Headless,
    scene: &Scene,
    camera: &Camera,
    settings: FrameSettings,
    size: (u32, u32),
) -> RgbaImage {
    let uploaded = gpu.upload(scene);
    gpu.render(&uploaded, &DrawList::all(scene), camera, &settings, size)
        .expect("the picture renders")
}

/// The cut colour of 8.1 as the picture shows it: each sRGB channel times 0.6, unlit (11.2).
fn cut_colour(rgb: u32) -> [u8; 3] {
    [16, 8, 0].map(|s| (f64::from((rgb >> s & 0xff) as u8) * 0.6).round() as u8)
}

fn near(a: [u8; 3], b: [u8; 3], by: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= by)
}

fn differing(a: &RgbaImage, b: &RgbaImage) -> usize {
    a.pixels().zip(b.pixels()).filter(|(a, b)| a != b).count()
}

fn dump(picture: &RgbaImage, name: &str) {
    if let Ok(dir) = std::env::var("ATTACK_DUMP") {
        let _ = std::fs::create_dir_all(&dir);
        picture
            .save(Path::new(&dir).join(format!("{name}.png")))
            .expect("the picture is written");
    }
}

/// A camera that stands at `eye` and looks at `target`, as a `camera` block gives one (8.5).
fn standing(scene: &Scene, eye: V3, target: V3, aspect: f32) -> Camera {
    let mut camera = Camera::new(aspect);
    camera.eye = local(eye, scene.origin);
    camera.target = local(target, scene.origin);
    camera
}

// The section cut (11.2: "fragments beyond the plane are discarded, and the back faces the cut exposes are drawn unlit
// in their material's cut colour").

/// A lawn of 30 m with a garden wall 200 mm thick at its far side, and a post that is taller than the wall.
fn garden() -> Scene {
    let grass = material(1, "grass", 0x7C9A5B);
    let brick = material(2, "brick", 0xA65A44);
    let timber = material(3, "timber", 0xB58B5A);
    let items = vec![
        box_item(1, "lawn", v(-15.0, -15.0, -0.3), v(15.0, 15.0, 0.0), &grass),
        box_item(2, "wall", v(-4.0, 11.0, 0.0), v(4.0, 11.2, 2.0), &brick),
        box_item(3, "post", v(10.0, 10.0, 0.0), v(10.3, 10.3, 5.0), &timber),
    ];
    Scene::assemble(vec![grass, brick, timber], items, vec![])
}

/// Someone stands on the lawn, 23 m from a garden wall, at eye height. A section plane 50 m up cuts nothing, so
/// the picture must be the one without a section; and a plane at 3 m cuts only the post, so the wall, which ends at
/// 2 m, must still show its lit face. It was once painted in its cut colour, as if it were a cap.
#[test]
fn a_section_that_does_not_reach_a_solid_leaves_it_as_it_was() {
    let Some(mut gpu) = gpu() else { return };
    let s = garden();
    let size = (640, 480);
    let camera = standing(&s, v(0.0, -12.0, 1.6), v(0.0, 11.0, 1.0), 4.0 / 3.0);
    let plain = render(&mut gpu, &s, &camera, FrameSettings::default(), size);
    dump(&plain, "garden_plain");
    let wall = v(0.0, 11.0, 1.0);
    let lit = at(&plain, &s, &camera, wall);
    let cap = cut_colour(0xA65A44);
    assert!(
        !near(lit, cap, 8),
        "the lit brick {lit:?} is not told from its cut colour {cap:?}"
    );
    let mut faults = Vec::new();
    for height in [50.0, 3.0] {
        let section = Some(Plane {
            n: V3::Z,
            d: height,
        });
        let settings = FrameSettings {
            section,
            ..Default::default()
        };
        let cut = render(&mut gpu, &s, &camera, settings, size);
        dump(&cut, &format!("garden_cut_{height}"));
        let seen = at(&cut, &s, &camera, wall);
        if !near(seen, lit, 2) {
            faults.push(format!(
                "with a section at z = {height} m the wall, which ends at 2 m, is {seen:?} and not its lit {lit:?} \
                 (its cut colour is {cap:?}); {} pixels of the picture changed",
                differing(&plain, &cut)
            ));
        }
        if height == 50.0 {
            // Nothing is cut, so nothing may change but the odd antialiased pixel: a thousandth of the picture.
            let changed = differing(&plain, &cut);
            if changed > 307 {
                faults.push(format!(
                    "a section above everything changed {changed} pixels"
                ));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// The interior case of 11.2 ("cutting at z=1.2m is how interiors are inspected"): the eye is in a hall 16 m
/// long, at 1.6 m, and looks along it at a partition 100 mm thick, 13 m away. Below the cut the partition's face is
/// whole and lit; it was once drawn in the cut colour.
#[test]
fn a_partition_down_the_hall_keeps_its_face_below_a_plan_cut() {
    let Some(mut gpu) = gpu() else { return };
    let concrete = material(1, "concrete", 0x9A9A96);
    let plaster = material(2, "plaster", 0xE6E0D2);
    let items = vec![
        box_item(1, "floor", v(0.0, 0.0, -0.2), v(16.0, 6.0, 0.0), &concrete),
        box_item(
            2,
            "partition",
            v(14.0, 0.0, 0.0),
            v(14.1, 6.0, 2.6),
            &plaster,
        ),
    ];
    let s = Scene::assemble(vec![concrete, plaster], items, vec![]);
    let size = (640, 480);
    let camera = standing(&s, v(1.0, 3.0, 1.6), v(14.0, 3.0, 1.6), 4.0 / 3.0);
    let plain = render(&mut gpu, &s, &camera, FrameSettings::default(), size);
    let settings = FrameSettings {
        section: Some(Plane { n: V3::Z, d: 1.2 }),
        ..Default::default()
    };
    let cut = render(&mut gpu, &s, &camera, settings, size);
    dump(&plain, "hall_plain");
    dump(&cut, "hall_cut");
    for z in [0.3, 0.6, 0.9] {
        let p = v(14.0, 3.0, z);
        let (lit, seen) = (at(&plain, &s, &camera, p), at(&cut, &s, &camera, p));
        assert!(
            near(seen, lit, 2),
            "at {z} m, below the cut at 1.2 m, the partition is {seen:?} and not its lit {lit:?}; its cut colour is {:?}",
            cut_colour(0xE6E0D2)
        );
    }
}

// Depth (11.2: "its near and far planes are fitted to the scene's bounds for every frame").

/// The colours seen over the face of a plate that lies on the garden wall, from the camera on the lawn, 23 m away.
fn colours_of_a_plate(gpu: &mut Headless, thickness: f64) -> Vec<[u8; 3]> {
    let grass = material(1, "grass", 0x7C9A5B);
    let brick = material(2, "brick", 0xA65A44);
    let white = material(3, "white", 0xF0F0F0);
    let items = vec![
        box_item(1, "lawn", v(-15.0, -15.0, -0.3), v(15.0, 15.0, 0.0), &grass),
        box_item(2, "wall", v(-4.0, 11.0, 0.0), v(4.0, 11.2, 2.0), &brick),
        box_item(
            3,
            "plate",
            v(-2.0, 11.0 - thickness, 0.5),
            v(2.0, 11.0, 1.5),
            &white,
        ),
    ];
    let s = Scene::assemble(vec![grass, brick, white], items, vec![]);
    let camera = standing(&s, v(0.0, -12.0, 1.6), v(0.0, 11.0, 1.0), 4.0 / 3.0);
    let picture = render(gpu, &s, &camera, FrameSettings::default(), (640, 480));
    dump(
        &picture,
        &format!("plate_{}mm", (thickness * 1000.0).round()),
    );
    let mut seen = Vec::new();
    for i in 0..30 {
        for j in 0..8 {
            let p = v(
                -1.8 + 0.12 * f64::from(i),
                11.0 - thickness,
                0.6 + 0.1 * f64::from(j),
            );
            let colour = at(&picture, &s, &camera, p);
            if !seen.contains(&colour) {
                seen.push(colour);
            }
        }
    }
    seen
}

/// A flat face under one sun, without shadows, is one colour. A plate 50 mm thick is; one of 6 mm, six times
/// the thinnest feature a solid may have (2.1), must be too, although with the eye inside the bounds the near plane is
/// a ten-thousandth of the far one: a depth that is not reversed cannot tell its front from its back there.
#[test]
fn a_thin_plate_is_one_colour_from_a_camera_on_the_lawn() {
    let Some(mut gpu) = gpu() else { return };
    let thick = colours_of_a_plate(&mut gpu, 0.050);
    assert_eq!(thick.len(), 1, "{thick:?}");
    let thin = colours_of_a_plate(&mut gpu, 0.006);
    assert_eq!(thin, thick, "the face of a plate 6 mm thick");
}

/// What the specification says of a cap, from outside the model.
#[test]
fn a_cut_solid_shows_a_cap_of_0_6_of_its_colour_and_its_neighbour_stays_lit() {
    let Some(mut gpu) = gpu() else { return };
    let grass = material(1, "grass", 0x7C9A5B);
    let brick = material(2, "brick", 0xA65A44);
    let timber = material(3, "timber", 0xB58B5A);
    let items = vec![
        box_item(1, "lawn", v(-4.0, -4.0, -0.3), v(4.0, 4.0, 0.0), &grass),
        box_item(2, "tall", v(-2.0, -1.0, 0.0), v(-1.0, 1.0, 3.0), &brick),
        box_item(3, "low", v(1.0, -1.0, 0.0), v(2.0, 1.0, 1.0), &timber),
    ];
    let s = Scene::assemble(vec![grass, brick, timber], items, vec![]);
    let camera = views::camera(&s, "above", 1.0).expect("a QA view");
    let size = (256, 256);
    let plain = render(&mut gpu, &s, &camera, FrameSettings::default(), size);
    let settings = FrameSettings {
        section: Some(Plane { n: V3::Z, d: 2.0 }),
        ..Default::default()
    };
    let cut = render(&mut gpu, &s, &camera, settings, size);
    // The tall box is cut at 2 m: its cap is unlit, 0.6 of the colour in each channel (8.1).
    let cap = at(&cut, &s, &camera, v(-1.5, 0.0, 2.0));
    assert!(near(cap, cut_colour(0xA65A44), 1), "{cap:?}");
    // The low box and the lawn are below the plane: as without a section.
    for p in [v(1.5, 0.0, 1.0), v(0.0, 3.0, 0.0)] {
        assert_eq!(
            at(&cut, &s, &camera, p),
            at(&plain, &s, &camera, p),
            "{p:?}"
        );
    }
}

/// `--section z=1.2m` from a camera that stands at eye height (the `porch` view of the demo is one). The eye
/// is above the plane each time, the engineer's rule is "the side the eye is on is cut away", and 11.2 has the cut at
/// 1.2 m show the interior: so the floor is kept and the ceiling goes, whichever way the camera tilts.
#[test]
fn tilting_the_camera_does_not_swap_the_half_a_section_keeps() {
    let s = garden();
    let mut faults = Vec::new();
    for target_height in [1.5, 1.6, 1.7] {
        let camera = standing(&s, v(2.0, -7.0, 1.6), v(4.0, 0.0, target_height), 1.5);
        let plane = axis_section(V3::Z, 1.2, &camera, s.origin);
        let cut_away = |p: V3| plane.n.dot(p) > plane.d;
        let (floor, ceiling) = (v(4.0, 0.0, 0.0), v(4.0, 0.0, 2.5));
        if cut_away(floor) || !cut_away(ceiling) {
            faults.push(format!(
                "looking at a point {target_height} m up from an eye at 1.6 m: the floor is {} and the ceiling is {} ({plane:?})",
                if cut_away(floor) { "cut away" } else { "kept" },
                if cut_away(ceiling) { "cut away" } else { "kept" },
            ));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

// Views (11.2).

/// Markers about a slab: red to the north, blue to the east, yellow to the south, white to the west; a tall mast.
fn compass(center: V3) -> Scene {
    let grey = material(1, "grey", 0x808080);
    let red = material(2, "red", 0xD02020);
    let blue = material(3, "blue", 0x2020D0);
    let yellow = material(4, "yellow", 0xD0D020);
    let white = material(5, "white", 0xF0F0F0);
    let b =
        |id, name: &str, a: V3, b: V3, m: &Material| box_item(id, name, center + a, center + b, m);
    let items = vec![
        b(1, "slab", v(-10.0, -6.0, -0.2), v(10.0, 6.0, 0.0), &grey),
        b(2, "north", v(-1.0, 4.0, 0.0), v(1.0, 5.0, 1.0), &red),
        b(3, "east", v(8.0, -1.0, 0.0), v(9.0, 1.0, 1.0), &blue),
        b(4, "south", v(-1.0, -5.0, 0.0), v(1.0, -4.0, 1.0), &yellow),
        b(5, "west", v(-9.0, -1.0, 0.0), v(-8.0, 1.0, 1.0), &white),
        b(6, "mast", v(-0.2, -0.2, 0.0), v(0.2, 0.2, 30.0), &grey),
    ];
    Scene::assemble(vec![grey, red, blue, yellow, white], items, vec![])
}

/// The middle of the pixels of one marker.
fn centroid(picture: &RgbaImage, test: impl Fn([u8; 3]) -> bool) -> (f64, f64) {
    let (mut sx, mut sy, mut n) = (0.0, 0.0, 0usize);
    for (x, y, p) in picture.enumerate_pixels() {
        if test([p.0[0], p.0[1], p.0[2]]) {
            sx += f64::from(x);
            sy += f64::from(y);
            n += 1;
        }
    }
    assert!(n > 20, "a marker is not in the picture");
    (sx / n as f64, sy / n as f64)
}

/// "`front` looks north at the south side, `gable` looks west at the east end, `rear` looks south, `above`
/// looks down; each is fitted to the model's bounds", for a wide and a tall picture, and the same 11 km from the
/// world's origin, where an f32 would lose 1 mm were the positions not relative to the scene's origin.
#[test]
fn the_qa_views_look_where_the_specification_says_and_hold_the_whole_model() {
    let Some(mut gpu) = gpu() else { return };
    for size in [(640u32, 360u32), (200, 400)] {
        let mut pictures = Vec::new();
        for center in [V3::ZERO, v(8000.0, -8100.0, 150.0)] {
            let s = compass(center);
            for name in views::QA_VIEWS {
                let aspect = size.0 as f32 / size.1 as f32;
                let camera = views::camera(&s, name, aspect).expect("a QA view");
                let picture = render(&mut gpu, &s, &camera, FrameSettings::default(), size);
                let north = centroid(&picture, |p| p[0] > 120 && p[1] < 80 && p[2] < 80);
                let east = centroid(&picture, |p| p[2] > 120 && p[0] < 80 && p[1] < 80);
                let south = centroid(&picture, |p| p[0] > 120 && p[1] > 120 && p[2] < 90);
                let west = centroid(&picture, |p| p[0] > 170 && p[1] > 170 && p[2] > 170);
                // Lower in the picture is nearer the eye in the three standing views.
                match name {
                    "front" => assert!(south.1 > north.1 && east.0 > west.0, "{name} {size:?}"),
                    "gable" => assert!(east.1 > west.1 && north.0 > south.0, "{name} {size:?}"),
                    "rear" => assert!(north.1 > south.1 && west.0 > east.0, "{name} {size:?}"),
                    _ => {
                        assert!(north.1 < south.1 && east.0 > west.0, "{name} {size:?}");
                        // straight down: north is exactly above south, east exactly right of west
                        assert!((north.0 - south.0).abs() < 1.0 && (east.1 - west.1).abs() < 1.0);
                    }
                }
                // Fitted: all of it is in the picture, clear of the border, and it fills most of one direction.
                let background = picture.get_pixel(0, 0).0;
                let (mut l, mut t, mut r, mut b) = (u32::MAX, u32::MAX, 0, 0);
                for (x, y, p) in picture.enumerate_pixels() {
                    if p.0 != background {
                        (l, t, r, b) = (l.min(x), t.min(y), r.max(x), b.max(y));
                    }
                }
                assert!(
                    l >= 2 && t >= 2 && r + 2 < size.0 && b + 2 < size.1,
                    "{name}: {l} {t} {r} {b}"
                );
                let across = f64::from(r - l + 1) / f64::from(size.0);
                let up = f64::from(b - t + 1) / f64::from(size.1);
                assert!(
                    across.max(up) >= 0.8,
                    "{name} {size:?} fills {across} by {up}"
                );
                pictures.push(picture);
            }
        }
        // The model far from the origin gives the pictures of the one at it.
        let (at_origin, far) = pictures.split_at(4);
        for (a, b) in at_origin.iter().zip(far) {
            assert!(
                differing(a, b) <= 8,
                "{} pixels differ far from the origin",
                differing(a, b)
            );
        }
    }
}

/// 11.2: "`front` looks north at the south side ... each is fitted to the model's bounds. `camera` blocks add
/// named views", and the QA set is those four. A document with a `camera front` of its own does not
/// change what `orbit render --qa` writes.
#[test]
fn a_camera_block_called_front_does_not_replace_the_qa_view() {
    let mut s = compass(V3::ZERO);
    let fitted = views::camera(&s, "front", 1.5).expect("a QA view");
    assert!(fitted.forward().y > 0.0, "the QA front looks north");
    s.views.push(NamedView {
        name: "front".into(),
        eye: v(0.0, 40.0, 2.0),
        target: v(0.0, 0.0, 1.0),
        ortho_height: None,
    });
    let front = views::camera(&s, "front", 1.5).expect("a QA view");
    assert!(
        front.forward().y > 0.0,
        "the QA view `front` now looks along {:?}: south",
        front.forward()
    );
}

/// A view whose `ortho_height` is zero (or so small that it is zero as an f32) has no projection. A scene is
/// data (11.1): it may be refused or clamped, never a panic.
#[test]
fn an_orthographic_view_of_no_height_is_not_a_panic() {
    for height in [0.0, 1e-60] {
        let mut s = compass(V3::ZERO);
        s.views.push(NamedView {
            name: "flat".into(),
            eye: v(0.0, 0.0, 40.0),
            target: v(0.0, 0.0, 0.0),
            ortho_height: Some(height),
        });
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            views::camera(&s, "flat", 1.5).map(|c| c.view_projection_matrix())
        }));
        assert!(
            outcome.is_ok(),
            "a view with ortho_height {height} panicked"
        );
    }
}

/// A model with nothing in it (a new document, or every block blocked) still gives its five pictures.
#[test]
fn an_empty_scene_gives_five_empty_pictures() {
    let Some(mut gpu) = gpu() else { return };
    let s = Scene::assemble(vec![], vec![], vec![]);
    let pictures = qa_set(&mut gpu, &s, &FrameSettings::default(), (64, 48)).expect("it renders");
    let labels: Vec<&str> = pictures.iter().map(|(l, _)| *l).collect();
    assert_eq!(labels, ["front", "gable", "rear", "above", "wireframe"]);
    for (label, picture) in &pictures {
        assert_eq!(picture.dimensions(), (64, 48));
        let first = picture.get_pixel(0, 0);
        assert!(picture.pixels().all(|p| p == first), "{label} is not empty");
    }
}

// The edge pass (11.2: "a small depth bias toward the camera").

/// Two lengths of wall of different materials, butted at x = 4, with a cover strip 150 mm wide over the joint. The
/// joint has a crease on the walls' faces, behind the strip.
fn covered_joint(strip: f64) -> Scene {
    let grass = material(1, "grass", 0x7C9A5B);
    let stucco = material(2, "stucco", 0xE6E0D2);
    let brick = material(3, "brick", 0xA65A44);
    let timber = material(4, "timber", 0xB58B5A);
    let items = vec![
        box_item(1, "lawn", v(-3.0, -4.0, -0.3), v(11.0, 10.0, 0.0), &grass),
        box_item(2, "a", v(0.0, 0.0, 0.0), v(4.0, 0.2, 2.7), &stucco),
        box_item(3, "b", v(4.0, 0.0, 0.0), v(8.0, 0.2, 2.7), &brick),
        box_item(
            4,
            "strip",
            v(3.925, -strip, 0.0),
            v(4.075, 0.0, 2.7),
            &timber,
        ),
    ];
    Scene::assemble(vec![grass, stucco, brick, timber], items, vec![])
}

/// How many of 25 points down the middle of the strip's face change when the edges are drawn. The strip's own edges
/// are 75 mm to either side, five pixels and more in these pictures, so no line belongs there.
fn lines_through_the_strip(gpu: &mut Headless, strip: f64, size: (u32, u32)) -> usize {
    let s = covered_joint(strip);
    let camera = views::camera(&s, "front", size.0 as f32 / size.1 as f32).expect("a QA view");
    let plain = render(gpu, &s, &camera, FrameSettings::default(), size);
    let settings = FrameSettings {
        mode: ViewMode::SolidEdges,
        ..Default::default()
    };
    let lined = render(gpu, &s, &camera, settings, size);
    dump(
        &lined,
        &format!("joint_{}mm_{}", (strip * 1000.0).round(), size.0),
    );
    (1..26)
        .filter(|i| {
            let p = v(4.0, -strip, 0.1 * f64::from(*i));
            at(&plain, &s, &camera, p) != at(&lined, &s, &camera, p)
        })
        .count()
}

/// The crease of the joint is behind the strip and must stay there. A line that is pulled
/// toward the eye by two pixels' worth of depth, 30 mm and 59 mm here, comes out through both of these strips, seen
/// from the QA `front` view 13 m away.
#[test]
fn a_crease_behind_a_cover_strip_is_not_drawn_through_it() {
    let Some(mut gpu) = gpu() else { return };
    // The sampling is sound: a strip thick enough has no line down its middle.
    assert_eq!(lines_through_the_strip(&mut gpu, 0.10, (1280, 720)), 0);
    let mut faults = Vec::new();
    for (strip, size) in [(0.025, (1280, 720)), (0.040, (640, 360))] {
        let through = lines_through_the_strip(&mut gpu, strip, size);
        if through > 0 {
            faults.push(format!(
                "at {}x{} the hidden joint shows at {through} of 25 points of a strip {} mm thick",
                size.0,
                size.1,
                strip * 1000.0
            ));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

// Screenshots (11.2: "named `NNN_YYYY-MM-DD_view.png` with `NNN` following the highest existing number and the date in
// UTC").

fn leap(y: u64) -> bool {
    y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400))
}

/// The civil date of a day counted from 1970-01-01, by walking the calendar.
fn civil(mut days: u64) -> (u64, u64, u64) {
    let mut year = 1970;
    loop {
        let length = if leap(year) { 366 } else { 365 };
        if days < length {
            break;
        }
        days -= length;
        year += 1;
    }
    let february = if leap(year) { 29 } else { 28 };
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    (year, month, days + 1)
}

#[test]
fn screenshots_carry_the_utc_date_and_follow_the_highest_number() {
    assert_eq!(civil(0), (1970, 1, 1));
    assert_eq!(civil(11_016), (2000, 2, 29));
    assert_eq!(civil(20_812), (2026, 12, 25));
    let dir = test_dir("dates");
    std::fs::write(dir.join("007_2020-01-01_front.png"), b"old").unwrap();
    std::fs::write(dir.join("0100_older.png"), b"old").unwrap();
    std::fs::write(dir.join("notes.txt"), b"old").unwrap();
    std::fs::write(dir.join("x_999_front.png"), b"old").unwrap();
    let picture = RgbaImage::new(1, 1);
    // Every 997th day to the year 2131, and the days about the end of February and of the year in five years.
    let mut days: Vec<u64> = (0..60).map(|i| i * 997).collect();
    for year in [1972u64, 2000, 2024, 2026, 2100] {
        let start: u64 = (1970..year).map(|y| if leap(y) { 366 } else { 365 }).sum();
        days.extend([start + 58, start + 59, start + 60, start + 364, start + 365]);
    }
    let mut number = 100;
    for day in days {
        // the last second of the day
        let now = UNIX_EPOCH + Duration::from_secs(day * 86_400 + 86_399);
        let paths = save_numbered(&dir, &[("front", picture.clone())], now).expect("it is written");
        number += 1;
        let (y, m, d) = civil(day);
        let name = paths[0].file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            name,
            format!("{number:03}_{y:04}-{m:02}-{d:02}_front.png"),
            "day {day}"
        );
    }
    // Nothing that was there is touched.
    for old in ["007_2020-01-01_front.png", "0100_older.png", "notes.txt"] {
        assert_eq!(std::fs::read(dir.join(old)).unwrap(), b"old");
    }
}

// The command line (11.3).

fn said(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Every line of 11.3, with every option it lists, is understood: until the engine exists the answer is "not
/// available yet" with status 2, never a usage message.
#[test]
fn every_command_line_of_11_3_is_understood() {
    let lines: &[&[&str]] = &[
        &[
            "check", "f.oil", "--json", "--strict", "--rules", "ibc", "--set", "w=3m",
        ],
        &["check", "f.orb", "--rules", "none"],
        &[
            "prove",
            "f.oil",
            "--json",
            "--bundle",
            "out.orbproof",
            "--only",
            "kind(stair)",
            "--set",
            "w=3m",
        ],
        &["proof-check", "b.orbproof", "--json"],
        &[
            "render",
            "f.oil",
            "--view",
            "front,porch",
            "--size",
            "640x480",
            "--mode",
            "edges",
            "--hide",
            "kind(roof)",
            "--hide",
            "class(door)",
            "--only",
            "storey(ground)",
            "--section",
            "z=1.2m",
            "--out",
            "d",
            "--set",
            "w=3m",
        ],
        &[
            "render",
            "f.oil",
            "--view",
            "all",
            "--mode",
            "wire",
            "--section",
            "a",
        ],
        &["render", "f.oil", "--view", "qa", "--mode", "solid"],
        &["render", "f.orb", "--qa"],
        &[
            "draw",
            "f.oil",
            "--sheets",
            "a101,a102",
            "--units",
            "dual",
            "--format",
            "pdf",
            "--out",
            "d",
            "--set",
            "w=3m",
        ],
        &[
            "draw", "f.oil", "--sheets", "all", "--units", "imperial", "--format", "svg",
        ],
        &["view", "f.orb", "--text", "f.oil", "--qa", "--set", "w=3m"],
        &["fmt", "f.oil", "--check"],
        &["fix", "f.oil"],
        &["fix", "f.orb", "--text", "f.oil"],
        &["schema"],
        &["schema", "wall", "--card"],
        &["schema", "door", "--json"],
        &["schema", "opening", "--markdown"],
        &[
            "new", "f.orb", "--module", "imperial", "--units", "imperial",
        ],
        &["set", "f.orb", "shell.thickness", "30cm"],
        &["set", "f.oil", "shell.thickness", "-30cm"],
        &[
            "set",
            "f.orb",
            "shell.top",
            "elev(loft) + 90cm",
            "--text",
            "f.oil",
        ],
        &[
            "add",
            "f.orb",
            "window in shell.south at center",
            "--into",
            "g",
            "--after",
            "h",
        ],
        &["rename", "f.orb", "shell", "hull"],
        &["rm", "f.orb", "shell", "--text", "f.oil"],
        &[
            "import",
            "f.oil",
            "--into",
            "f.orb",
            "--dry-run",
            "--base",
            "b.oil",
            "--replace",
        ],
        &["export", "f.orb", "--out", "f.oil"],
        &["orb", "info", "f.orb"],
        &["orb", "log", "f.orb"],
        &["orb", "undo", "f.orb"],
        &["orb", "redo", "f.orb"],
        &["sync", "status", "f.orb"],
        &[],
    ];
    for line in lines {
        let out = orbit(line);
        let said = said(&out);
        assert_eq!(out.status.code(), Some(2), "{line:?}: {said}");
        assert!(said.contains("not available yet"), "{line:?}: {said}");
    }
}

/// 11.3: "Every command that evaluates accepts `--set name=expr`". `fix` evaluates (its own message says it
/// waits for the evaluation engine).
#[test]
fn fix_takes_set_like_every_command_that_evaluates() {
    let out = orbit(&["fix", "f.oil", "--set", "w=3m"]);
    let said = said(&out);
    assert!(said.contains("not available yet"), "{said}");
}

/// The demo's `--section` "reads metres only". `z=1200mm` and `z=1.2mm` are neither 1200 m and 1.2 m nor
/// understood: they are usage errors.
#[test]
fn the_demo_refuses_a_section_in_millimetres() {
    let dir = test_dir("millimetres");
    let out = dir.join("ok");
    let good = orbit(&[
        "demo-scene",
        "--out",
        out.to_str().unwrap(),
        "--size",
        "16x16",
        "--section",
        "z=1.2m",
    ]);
    if good.status.code() != Some(0) {
        eprintln!("skipped: the demo does not run here: {}", said(&good));
        return;
    }
    for length in ["1200mm", "1.2mm"] {
        let out = dir.join(length);
        let section = format!("z={length}");
        let run = orbit(&[
            "demo-scene",
            "--out",
            out.to_str().unwrap(),
            "--size",
            "16x16",
            "--section",
            &section,
        ]);
        assert_eq!(
            run.status.code(),
            Some(2),
            "`--section {section}` was accepted and {} pictures were written",
            std::fs::read_dir(&out).map_or(0, |d| d.count())
        );
    }
}

/// The same corner of a room, first on its own and then with a site of 3 km about it: a cut through a wall that stands on
/// the ground and against a slab, 1 m from the eye. The rounding of a scene that large must not show in what is near.
#[test]
fn a_cap_close_by_is_whole_on_a_large_site() {
    let Some(mut gpu) = gpu() else { return };
    let grass = material(1, "grass", 0x7C9A5B);
    let stucco = material(2, "stucco", 0xE6E0D2);
    let concrete = material(3, "concrete", 0xB8B8B4);
    for half in [6.0, 1500.0] {
        let c = v(half * 0.7, half * 0.6, 0.0); // away from the origin of the scene
        let items = vec![
            box_item(
                1,
                "ground",
                v(-half, -half, -0.3),
                v(half, half, 0.0),
                &grass,
            ),
            box_item(2, "wall", c, c + v(3.0, 0.2, 2.7), &stucco),
            box_item(
                3,
                "slab",
                c + v(0.0, 0.2, 0.0),
                c + v(3.0, 3.0, 0.15),
                &concrete,
            ),
        ];
        let s = Scene::assemble(
            vec![grass.clone(), stucco.clone(), concrete.clone()],
            items,
            vec![],
        );
        let (mut off, mut points) = (0, 0);
        for step in 0..12 {
            let t = f64::from(step);
            let eye = c + v(2.1 + 0.13 * t, -0.6 - 0.07 * t, 0.2 + 0.09 * t);
            let camera = standing(&s, eye, c + v(1.5, 0.1, 0.08), 4.0 / 3.0);
            let settings = FrameSettings {
                section: Some(Plane {
                    n: V3::X,
                    d: c.x + 1.5,
                }),
                ..Default::default()
            };
            let picture = render(&mut gpu, &s, &camera, settings, (320, 240));
            for i in 0..32 {
                for j in 0..22 {
                    let p = c + v(
                        1.5,
                        0.02 + 0.005 * f64::from(i),
                        0.02 + 0.005 * f64::from(j),
                    );
                    points += 1;
                    off +=
                        usize::from(!near(at(&picture, &s, &camera, p), cut_colour(0xE6E0D2), 2));
                }
            }
        }
        assert!(
            off * 200 < points,
            "a site of {half} m: {off} of {points} points of the cap"
        );
    }
}
