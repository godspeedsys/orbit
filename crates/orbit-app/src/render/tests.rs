//! The renderer on the scene of `fixtures`: its counts, its draw lists, and pictures rendered without a window.
//!
//! The pictures need a GPU adapter. Without one those tests print why and pass.

use std::sync::{Mutex, MutexGuard, OnceLock};

use image::RgbaImage;
use nalgebra::Point3;
use orbit_core::ids::{InstId, MaterialId};
use orbit_core::num::V3;
use orbit_core::scene::{ItemMesh, Material, Scene, SceneItem};

use super::camera::{local, Camera};
use super::fixtures::{house, HOUSE_ITEMS, HOUSE_MATERIALS};
use super::gpu_scene::{creases, linear, DrawList, DrawUniforms};
use super::headless::{qa_set, Headless, NoAdapter};
use super::passes::{axis_section, FrameSettings, ViewMode};
use super::views::{self, ViewError};

const SIZE: (u32, u32) = (320, 240);

fn scene() -> Scene {
    house().expect("the fixture is a solid")
}

fn item<'a>(scene: &'a Scene, name: &str) -> &'a SceneItem {
    scene.items.iter().find(|i| i.name == name).expect(name)
}

/// One device for all tests, or None with a message when there is no adapter.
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
    // A test that failed while it held the device has not harmed it.
    gpu.as_ref()
        .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()))
}

fn front(scene: &Scene) -> Camera {
    views::camera(scene, "front", SIZE.0 as f32 / SIZE.1 as f32).unwrap()
}

fn render(
    gpu: &mut Headless,
    scene: &Scene,
    camera: &Camera,
    settings: FrameSettings,
) -> RgbaImage {
    render_list(gpu, scene, &DrawList::all(scene), camera, settings)
}

fn render_list(
    gpu: &mut Headless,
    scene: &Scene,
    list: &DrawList,
    camera: &Camera,
    settings: FrameSettings,
) -> RgbaImage {
    let uploaded = gpu.upload(scene);
    gpu.render(&uploaded, list, camera, &settings, SIZE)
        .unwrap()
}

/// The pixel that shows a point of the world.
fn pixel_of(scene: &Scene, camera: &Camera, p: V3) -> (u32, u32) {
    let q: Point3<f32> = camera
        .view_projection_matrix()
        .transform_point(&local(p, scene.origin));
    let x = (q.x * 0.5 + 0.5) * SIZE.0 as f32;
    let y = (0.5 - q.y * 0.5) * SIZE.1 as f32;
    (x as u32, y as u32)
}

fn at(picture: &RgbaImage, scene: &Scene, camera: &Camera, p: V3) -> [u8; 3] {
    let (x, y) = pixel_of(scene, camera, p);
    let [r, g, b, _] = picture.get_pixel(x, y).0;
    [r, g, b]
}

const BACKGROUND: [u8; 3] = [108, 108, 118];

/// Whether the pixel is this sRGB colour under some light: its channels are in the same proportion once linear.
fn is_lit(pixel: [u8; 3], rgb: u32) -> bool {
    let lin = |c: [u8; 3]| {
        linear([
            f32::from(c[0]) / 255.0,
            f32::from(c[1]) / 255.0,
            f32::from(c[2]) / 255.0,
            1.0,
        ])
    };
    let [r, g, b, _] = lin(pixel);
    let [mr, mg, mb, _] = lin([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]);
    let light = (r + g + b) / (mr + mg + mb);
    let close = |c: f32, m: f32| (c - m * light).abs() < 0.03 * light.max(0.2);
    (0.2..=1.05).contains(&light) && close(r, mr) && close(g, mg) && close(b, mb)
}

const STUCCO: u32 = 0xE6E0D2;
const SHINGLE: u32 = 0x6B5A4A;
const GRASS: u32 = 0x7C9A5B;
const BRICK: u32 = 0xA65A44;

/// The mean row of the pixels that satisfy a test, and how many there are.
fn mean_row(picture: &RgbaImage, test: impl Fn([u8; 3]) -> bool) -> (f64, usize) {
    let rows: Vec<u32> = picture
        .enumerate_pixels()
        .filter(|(_, _, p)| test([p.0[0], p.0[1], p.0[2]]))
        .map(|(_, y, _)| y)
        .collect();
    let sum: f64 = rows.iter().map(|y| f64::from(*y)).sum();
    (sum / rows.len().max(1) as f64, rows.len())
}

// Without a GPU.

#[test]
fn the_house_has_the_expected_items_and_batches() {
    let s = scene();
    let names: Vec<&str> = s.items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, HOUSE_ITEMS);
    assert_eq!(
        (s.materials.len(), s.batches.len()),
        (HOUSE_MATERIALS, HOUSE_MATERIALS)
    );
    for (batch, material) in s.batches.iter().zip(&s.materials) {
        assert_eq!(
            batch.material, material.id,
            "one batch per material, in their order"
        );
    }
    let triangles = |name| s.triangles(item(&s, name)).count();
    assert_eq!(triangles("ground"), 12);
    assert_eq!(triangles("gables"), 2 * 8);
    // four quads at the ends and six along the roof
    assert_eq!(triangles("attic"), 20);
    // a frame of 8 boxes in a ring: 8 quads on each broad face, 12 around and 4 within
    assert_eq!(triangles("south_window.frame"), 2 * (16 + 12 + 4));
    assert_eq!(item(&s, "ground").lines.1, 12);
    assert_eq!(item(&s, "attic").lines.1, 18);
    assert_eq!(
        item(&s, "attic").wire.1,
        20,
        "and the seams of the two ends"
    );
    // outside, eight long edges in three segments each and four short ones; within, twelve
    assert_eq!(item(&s, "south_window.frame").lines.1, 8 * 3 + 4 + 12);
    assert_eq!(
        (s.bounds.min, s.bounds.max.z),
        (V3::new(-3.0, -4.0, -0.3), 6.0)
    );
}

/// Closed and wound outward: every directed edge of an item is matched by its reverse, and the volume is positive.
#[test]
fn the_items_of_the_house_are_closed_and_not_inside_out() {
    let s = scene();
    for item in &s.items {
        let mut edges = std::collections::BTreeMap::new();
        let mut volume = 0.0;
        for t in s.triangles(item) {
            let key = |p: [f32; 3]| p.map(|c| (c * 1024.0).round() as i64);
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                *edges.entry((key(t[a]), key(t[b]))).or_insert(0) += 1;
                *edges.entry((key(t[b]), key(t[a]))).or_insert(0) -= 1;
            }
            let [a, b, c] = t.map(|p| Point3::from(p).coords);
            volume += a.dot(&b.cross(&c)) / 6.0;
        }
        assert!(edges.values().all(|n| *n == 0), "{} is open", item.name);
        assert!(volume > 0.0, "{} is inside out", item.name);
    }
}

#[test]
fn the_whole_house_is_one_draw_per_opaque_material() {
    let s = scene();
    let list = DrawList::all(&s);
    assert_eq!(list.opaque.len(), HOUSE_MATERIALS - 1);
    for d in &list.opaque {
        assert_eq!(d.indices, 0..s.batches[d.batch].indices.len() as u32);
    }
    assert_eq!(list.transparent.len(), 1);
    assert_eq!(list.creases, vec![0..s.edges.len() as u32]);
    assert_eq!(list.outlines, vec![0..s.outlines.len() as u32]);
}

#[test]
fn a_filter_splits_the_ranges_around_what_it_leaves_out() {
    let s = scene();
    let without = |name: &'static str| DrawList::filtered(&s, move |i| i.name != name);
    let count = |l: &DrawList| l.opaque.iter().map(|d| d.indices.len()).sum::<usize>();
    let all = DrawList::all(&s);
    // the roof has a batch of its own, which disappears
    let list = without("attic");
    assert_eq!(list.opaque.len(), all.opaque.len() - 1);
    assert_eq!(count(&all) - count(&list), 60);
    assert_eq!((list.creases.len(), list.outlines.len()), (2, 2));
    // the frame shares its batch with the door, which stays
    let list = without("south_window.frame");
    assert_eq!(list.opaque.len(), all.opaque.len());
    assert!(without("south_window.glass").transparent.is_empty());
    assert_eq!(DrawList::filtered(&s, |_| false), DrawList::default());
}

/// Every choice of items draws exactly their triangles and segments, each once.
#[test]
fn any_filter_draws_exactly_what_it_keeps() {
    let s = scene();
    for mask in 0u32..1 << s.items.len() {
        let kept = |i: &SceneItem| mask >> (i.inst.0 - 1) & 1 == 1;
        let list = DrawList::filtered(&s, kept);
        let mut drawn: Vec<(usize, u32)> = Vec::new();
        for d in list
            .opaque
            .iter()
            .chain(list.transparent.iter().map(|t| &t.draw))
        {
            drawn.extend(d.indices.clone().map(|i| (d.batch, i)));
        }
        drawn.sort_unstable();
        let mut wanted: Vec<(usize, u32)> = Vec::new();
        for (batch, first, count) in s.items.iter().filter(|i| kept(i)).flat_map(|i| &i.mesh) {
            wanted.extend((*first..first + count).map(|i| (*batch as usize, i)));
        }
        wanted.sort_unstable();
        assert_eq!(drawn, wanted, "{mask:b}");
        let segments: usize = list.creases.iter().map(|r| r.len()).sum();
        let lines = s
            .items
            .iter()
            .filter(|i| kept(i))
            .map(|i| i.lines.1 as usize);
        assert_eq!(segments, lines.sum::<usize>());
    }
}

#[test]
fn glass_is_sorted_from_back_to_front() {
    let s = scene();
    let mut list = DrawList::all(&s);
    let pane = list.transparent[0].clone();
    list.transparent = [3.0, 9.0, 1.0, 5.0]
        .map(|y| super::gpu_scene::TransparentDraw {
            center: Point3::new(0.0, y, 0.0),
            ..pane.clone()
        })
        .to_vec();
    let mut camera = Camera::new(1.0);
    let mut order = |eye_y: f32| {
        camera.eye = Point3::new(0.0, eye_y, 0.0);
        camera.target = Point3::new(0.0, 4.0, 0.0);
        list.back_to_front(&camera)
            .iter()
            .map(|t| t.center.y)
            .collect::<Vec<f32>>()
    };
    assert_eq!(order(-20.0), [9.0, 5.0, 3.0, 1.0]);
    assert_eq!(order(20.0), [1.0, 3.0, 5.0, 9.0]);
}

#[test]
fn colours_are_made_linear_and_alpha_is_not() {
    let [r, g, b, a] = linear([0.0, 1.0, 0.5, 0.35]);
    assert_eq!((r, a), (0.0, 0.35));
    assert!((g - 1.0).abs() < 1e-6 && (b - 0.21404).abs() < 1e-4);
    let s = scene();
    let u = DrawUniforms::new(&s.materials[0]);
    assert!(u.cut_color[0] < u.color[0] && u.cut_color[3] == 1.0);
}

#[test]
fn view_modes_cycle() {
    let m = ViewMode::Solid;
    assert_eq!(m.next(), ViewMode::SolidEdges);
    assert_eq!(m.next().next(), ViewMode::Wireframe);
    assert_eq!(m.next().next().next(), m);
}

#[test]
fn views_stand_where_11_2_says() {
    let s = scene();
    let eye = |name| views::camera(&s, name, 1.5).unwrap();
    let (front, gable, rear, above) = (eye("front"), eye("gable"), eye("rear"), eye("above"));
    assert!(front.forward().y > 0.5, "looks north");
    assert!(gable.forward().x < -0.5, "looks west");
    assert!(rear.forward().y < -0.5, "looks south");
    assert!(above.forward().z == -1.0, "looks down");
    let porch = eye("porch");
    assert_eq!(porch.eye, local(V3::new(2.0, -7.0, 1.6), s.origin));
    assert_eq!(
        views::camera(&s, "nowhere", 1.0),
        Err(ViewError::Unknown("nowhere".into()))
    );
    assert_eq!(
        views::names(&s),
        ["front", "gable", "rear", "above", "porch"]
    );
}

#[test]
fn an_axis_section_cuts_away_the_side_of_the_eye() {
    let s = scene();
    let keeps = |view, axis, at, p: V3| {
        let plane = axis_section(axis, at, &views::camera(&s, view, 1.0).unwrap(), s.origin);
        plane.n.dot(p) <= plane.d
    };
    assert!(keeps("above", V3::Z, 1.2, V3::ZERO) && !keeps("above", V3::Z, 1.2, V3::Z * 2.0));
    assert!(keeps("front", V3::Y, 3.0, V3::Y * 5.0) && !keeps("front", V3::Y, 3.0, V3::ZERO));
    assert!(keeps("rear", V3::Y, 3.0, V3::ZERO) && !keeps("rear", V3::Y, 3.0, V3::Y * 5.0));
}

#[test]
fn picking_hits_the_expected_item() {
    let s = scene();
    for (from, to, name) in [
        (V3::new(5.5, -9.0, 1.5), V3::Y, "south_window.glass"),
        (V3::new(2.0, -9.0, 1.0), V3::Y, "front"),
        (V3::new(3.5, -9.0, 1.0), V3::Y, "shell"),
        (V3::new(4.0, 1.0, 50.0), -V3::Z, "attic"),
        (V3::new(6.6, 3.9, 50.0), -V3::Z, "stack"),
        (V3::new(10.0, 9.0, 50.0), -V3::Z, "ground"),
        (V3::new(20.0, 3.0, 3.5), -V3::X, "gables"),
        (V3::new(4.0, 3.0, 1.0), -V3::Z, "slab"),
    ] {
        let (i, hit) = s.pick(from, to).expect(name);
        assert_eq!(
            (s.items[i].name.as_str(), hit.inst),
            (name, s.items[i].inst)
        );
    }
    assert!(s.pick(V3::new(4.0, 3.0, 50.0), V3::Z).is_none());
}

// With a GPU.

#[test]
fn headless_shows_the_roof_above_the_walls() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let camera = front(&s);
    let picture = render(&mut gpu, &s, &camera, FrameSettings::default());
    assert_eq!(picture.dimensions(), SIZE);
    let distinct: std::collections::BTreeSet<_> = picture.pixels().map(|p| p.0).collect();
    assert!(distinct.len() > 20, "the picture is blank");
    let (roof, roofs) = mean_row(&picture, |p| is_lit(p, SHINGLE));
    let (wall, walls) = mean_row(&picture, |p| is_lit(p, STUCCO));
    assert!(roofs > 1000 && walls > 1000, "{roofs} {walls}");
    assert!(
        roof + 20.0 < wall,
        "the roof is at row {roof}, the walls at {wall}"
    );
    assert_eq!(picture.get_pixel(0, 0).0[..3], BACKGROUND);
    assert!(picture.pixels().all(|p| p.0[3] == 255), "opaque throughout");
}

#[test]
fn every_qa_view_shows_the_colours_it_should() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let pictures = qa_set(&mut gpu, &s, &FrameSettings::default(), SIZE).unwrap();
    let labels: Vec<&str> = pictures.iter().map(|(l, _)| *l).collect();
    assert_eq!(labels, ["front", "gable", "rear", "above", "wireframe"]);
    let count = |i: usize, rgb| mean_row(&pictures[i].1, |p| is_lit(p, rgb)).1;
    for (i, label) in labels.iter().enumerate().take(4) {
        assert!(
            count(i, SHINGLE) > 1000 && count(i, GRASS) > 1000 && count(i, BRICK) > 10,
            "{label}"
        );
    }
    assert!((0..3).all(|i| count(i, STUCCO) > 1000));
    assert_eq!(count(3, STUCCO), 0, "the roof covers the walls from above");
    let same = mean_row(&pictures[4].1, |p| p == BACKGROUND).1;
    assert!(
        (40_000..76_000).contains(&same),
        "lines on the background only: {same}"
    );
}

#[test]
fn faces_hide_what_is_behind_them_from_every_side() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    for name in views::QA_VIEWS {
        let camera = views::camera(&s, name, 4.0 / 3.0).unwrap();
        let picture = render(&mut gpu, &s, &camera, FrameSettings::default());
        // What a ray through the middle of a pixel meets is what the pixel shows.
        let m = camera.view_projection_matrix().try_inverse().unwrap();
        let world = |x: f32, y: f32, z: f32| {
            let p = m.transform_point(&Point3::new(x, y, z));
            s.origin + V3::new(p.x.into(), p.y.into(), p.z.into())
        };
        let (mut right, mut wrong) = (0, 0);
        for y in (4..SIZE.1).step_by(8) {
            for x in (4..SIZE.0).step_by(8) {
                let nx = (x as f32 + 0.5) / SIZE.0 as f32 * 2.0 - 1.0;
                let ny = 1.0 - (y as f32 + 0.5) / SIZE.1 as f32 * 2.0;
                let (a, b) = (world(nx, ny, 1.0), world(nx, ny, 0.0)); // the near end first
                let p = picture.get_pixel(x, y).0;
                let p = [p[0], p[1], p[2]];
                let ok = match s.pick(a, b - a).map(|(i, _)| s.items[i].name.as_str()) {
                    None => p == BACKGROUND,
                    Some("ground") => is_lit(p, GRASS),
                    Some("shell" | "gables") => is_lit(p, STUCCO),
                    Some("attic") => is_lit(p, SHINGLE),
                    Some("stack") => is_lit(p, BRICK),
                    Some(_) => continue,
                };
                if ok {
                    right += 1
                } else {
                    wrong += 1
                }
            }
        }
        // A pixel on an edge is a mixture.
        assert!(wrong * 12 < right, "{name}: {wrong} wrong, {right} right");
    }
}

#[test]
fn edges_are_drawn_on_the_creases_and_nowhere_else() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let camera = front(&s);
    let plain = render(&mut gpu, &s, &camera, FrameSettings::default());
    let mode = ViewMode::SolidEdges;
    let lined = render(
        &mut gpu,
        &s,
        &camera,
        FrameSettings {
            mode,
            edge_width: 2.0,
            ..Default::default()
        },
    );
    let dark = |p: [u8; 3]| p.iter().all(|c| *c < 60);
    let ridge = V3::new(4.0, 3.0, 4.95 + 0.3125);
    let corner = V3::new(8.0, 0.0, 1.0);
    for p in [ridge, corner] {
        assert!(!dark(at(&plain, &s, &camera, p)) && dark(at(&lined, &s, &camera, p)));
    }
    // the middle of a slope, and the corner of the house behind it
    for p in [
        V3::new(4.0, 1.5, 4.95 + 0.3125 - 1.125),
        V3::new(0.0, 6.0, 1.0),
    ] {
        assert_eq!(at(&plain, &s, &camera, p), at(&lined, &s, &camera, p));
    }
    let changed = plain
        .pixels()
        .zip(lined.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert!((500..8000).contains(&changed), "{changed}");
}

#[test]
fn the_wireframe_sees_through_and_has_no_diagonals() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let camera = front(&s);
    let mode = ViewMode::Wireframe;
    let picture = render(
        &mut gpu,
        &s,
        &camera,
        FrameSettings {
            mode,
            edge_width: 2.0,
            ..Default::default()
        },
    );
    let light = |p: V3| at(&picture, &s, &camera, p)[0] > 180;
    assert!(light(V3::new(11.0, 0.0, 0.0)), "an edge of the ground");
    assert!(light(V3::new(0.0, 6.0, 1.7)), "a corner behind the house");
    // a point on the diagonal of the ground's top that no edge crosses
    assert_eq!(
        at(&picture, &s, &camera, V3::new(-2.0, -3.0, 0.0)),
        BACKGROUND
    );
    assert_eq!(
        at(&picture, &s, &camera, V3::new(10.0, -3.0, 0.0)),
        BACKGROUND
    );
}

#[test]
fn glass_lets_the_room_show_through_and_is_not_a_hole() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let camera = views::camera(&s, "porch", 4.0 / 3.0).unwrap();
    let p = V3::new(6.0, 0.1, 1.3);
    let with = render(&mut gpu, &s, &camera, FrameSettings::default());
    let open = DrawList::filtered(&s, |i| i.name != "south_window.glass");
    let without = render_list(&mut gpu, &s, &open, &camera, FrameSettings::default());
    let (glazed, bare) = (at(&with, &s, &camera, p), at(&without, &s, &camera, p));
    assert!(
        is_lit(bare, STUCCO),
        "the back wall, through the hole: {bare:?}"
    );
    assert_ne!(glazed, bare);
    assert!(glazed[2] > glazed[0], "bluish: {glazed:?}");
    assert_ne!(glazed, BACKGROUND);
}

#[test]
fn a_section_discards_what_is_above_and_caps_the_cut_in_the_cut_colour() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let camera = views::camera(&s, "above", 4.0 / 3.0).unwrap();
    for mode in [ViewMode::Solid, ViewMode::SolidEdges] {
        let section = Some(axis_section(V3::Z, 1.2, &camera, s.origin));
        let picture = render(
            &mut gpu,
            &s,
            &camera,
            FrameSettings {
                mode,
                section,
                ..Default::default()
            },
        );
        // In the other mode a dark line over a brick cap can mix to the same brown.
        if mode == ViewMode::Solid {
            let roof = mean_row(&picture, |p| is_lit(p, SHINGLE)).1;
            assert_eq!(roof, 0, "the roof is gone");
        }
        // stucco times 0.6, unlit, in the middle of the 200 mm of the north wall
        let cap = at(&picture, &s, &camera, V3::new(4.0, 5.9, 1.2));
        let want = [0xE6, 0xE0, 0xD2].map(|c| (f64::from(c) * 0.6).round() as i32);
        assert!(
            cap.iter()
                .zip(want)
                .all(|(a, b)| (i32::from(*a) - b).abs() <= 2),
            "{cap:?} {want:?}"
        );
        let floor = at(&picture, &s, &camera, V3::new(4.0, 3.0, 0.15));
        assert!(is_lit(floor, 0xB8B8B4), "{floor:?}");
        // the doorway is a gap in the wall
        let door = at(&picture, &s, &camera, V3::new(2.0, 0.03, 0.0));
        assert!(is_lit(door, GRASS), "{door:?}");
    }
}

#[test]
fn a_cap_covers_the_edges_inside_the_solid() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    for name in ["front", "porch", "above"] {
        let camera = views::camera(&s, name, 4.0 / 3.0).unwrap();
        let section = Some(axis_section(V3::Z, 1.2, &camera, s.origin));
        let mode = ViewMode::SolidEdges;
        let picture = render(
            &mut gpu,
            &s,
            &camera,
            FrameSettings {
                mode,
                section,
                ..Default::default()
            },
        );
        // Only the slanted views from above the cut look into the chimney, whose far corner edge is at (6.3, 4.2).
        let caps = |rgb: [u32; 3]| {
            let want = rgb.map(|c| (c as f32 * 0.6).round() as i32);
            mean_row(&picture, |p| {
                p.iter()
                    .zip(want)
                    .all(|(a, b)| (i32::from(*a) - b).abs() <= 1)
            })
            .1
        };
        assert_eq!(caps([0xA6, 0x5A, 0x44]) > 0, name != "porch", "{name}");
        if name == "front" {
            for (x, y) in [(6.45, 3.75), (6.6, 3.9), (6.45, 4.05), (6.36, 4.14)] {
                let p = at(&picture, &s, &camera, V3::new(x, y, 1.2));
                assert!(p[0] > 60 && p[0] > p[2] * 2, "({x}, {y}): {p:?}");
            }
        }
    }
}

/// The wall touches the slab on the plane y = 0.2 and the ground on z = 0. A cut across them exposes the backs of the
/// wall's faces, which must not flicker against the faces of the others.
#[test]
fn a_cap_is_whole_where_solids_touch() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let (mut mixed, mut points) = (0, 0);
    for step in 0..12 {
        let t = f64::from(step);
        let mut camera = Camera::new(4.0 / 3.0);
        camera.eye = local(
            V3::new(6.1 + 0.13 * t, -0.6 - 0.07 * t, 0.2 + 0.09 * t),
            s.origin,
        );
        camera.target = local(V3::new(5.5, 0.1, 0.08), s.origin);
        let section = Some(axis_section(V3::X, 5.5, &camera, s.origin));
        let settings = FrameSettings {
            section,
            ..Default::default()
        };
        let picture = render(&mut gpu, &s, &camera, settings);
        camera.fit_clip(&s.bounds, s.origin);
        // Two centimetres clear of the borders, where a pixel is a mixture.
        for i in 0..32 {
            for j in 0..22 {
                let (y, z) = (0.02 + 0.005 * f64::from(i), 0.02 + 0.005 * f64::from(j));
                let c = at(&picture, &s, &camera, V3::new(5.5, y, z));
                let off = c
                    .iter()
                    .zip([138, 134, 126])
                    .map(|(a, b)| a.abs_diff(b))
                    .max();
                points += 1;
                mixed += usize::from(off > Some(2));
            }
        }
    }
    // Behind the cap three solids meet along one line. A single sample of a pixel on it may show a neighbour, because
    // the solids do not divide that line at the same points.
    assert!(mixed * 200 < points, "{mixed} of {points}");
}

#[test]
fn the_sun_casts_shadows_only_when_asked_and_not_of_hidden_items() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let camera = views::camera(&s, "above", 4.0 / 3.0).unwrap();
    let on = FrameSettings {
        shadows: true,
        ..Default::default()
    };
    // The sun stands in the south-east: the house shades the ground to its north.
    let north = V3::new(4.0, 7.5, 0.0);
    let south = V3::new(4.0, -3.0, 0.0);
    let brightness = |c: [u8; 3]| c.iter().map(|c| u32::from(*c)).sum::<u32>();
    let lit = render(&mut gpu, &s, &camera, FrameSettings::default());
    let shaded = render(&mut gpu, &s, &camera, on);
    assert_eq!(at(&lit, &s, &camera, north), at(&lit, &s, &camera, south));
    assert_eq!(
        at(&shaded, &s, &camera, south),
        at(&lit, &s, &camera, south),
        "no acne in the open"
    );
    assert!(
        brightness(at(&shaded, &s, &camera, north)) + 60 < brightness(at(&lit, &s, &camera, north))
    );
    // Neither a hidden house nor one that is cut away shades anything.
    let ground = DrawList::filtered(&s, |i| i.name == "ground");
    let bare = render_list(&mut gpu, &s, &ground, &camera, on);
    assert_eq!(at(&bare, &s, &camera, north), at(&lit, &s, &camera, north));
    let section = Some(axis_section(V3::Z, 0.05, &camera, s.origin));
    let cut = render(&mut gpu, &s, &camera, FrameSettings { section, ..on });
    assert_eq!(at(&cut, &s, &camera, north), at(&lit, &s, &camera, north));
}

#[test]
fn a_lit_surface_does_not_shade_itself() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    for name in ["front", "gable"] {
        let camera = views::camera(&s, name, 4.0 / 3.0).unwrap();
        let lit = render(&mut gpu, &s, &camera, FrameSettings::default());
        let shaded = render(
            &mut gpu,
            &s,
            &camera,
            FrameSettings {
                shadows: true,
                ..Default::default()
            },
        );
        // the sunny slope of the roof, which nothing shades
        let mut points = Vec::new();
        for i in 1..8 {
            points.extend((1..6).map(|j| {
                let y = f64::from(j) * 0.5;
                V3::new(f64::from(i), y, 2.7 + 0.3125 + y * 0.75)
            }));
        }
        let differ = points
            .iter()
            .filter(|p| at(&lit, &s, &camera, **p) != at(&shaded, &s, &camera, **p));
        assert_eq!(differ.count(), 0, "{name}");
    }
}

#[test]
fn one_device_renders_any_number_of_pictures_and_repeats_them() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let uploaded = gpu.upload(&s);
    let list = DrawList::all(&s);
    let mut shot = |size: (u32, u32)| {
        let camera = views::camera(&s, "front", size.0 as f32 / size.1 as f32).unwrap();
        gpu.render(&uploaded, &list, &camera, &FrameSettings::default(), size)
            .unwrap()
    };
    // 101 pixels do not fill the rows of a readback buffer
    let first = shot((101, 67));
    assert_eq!(first.dimensions(), (101, 67));
    assert_eq!(shot((64, 200)).dimensions(), (64, 200));
    assert_eq!(shot((101, 67)), first);
}

#[test]
fn an_impossible_size_is_an_error() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let uploaded = gpu.upload(&s);
    for size in [(0, 10), (10, 0), (1_000_000, 10)] {
        let list = DrawList::all(&s);
        assert!(gpu
            .render(
                &uploaded,
                &list,
                &front(&s),
                &FrameSettings::default(),
                size
            )
            .is_err());
    }
}

#[test]
fn an_empty_scene_renders_the_background() {
    let Some(mut gpu) = gpu() else { return };
    let s = Scene::assemble(vec![], vec![], vec![]);
    for (label, picture) in qa_set(
        &mut gpu,
        &s,
        &FrameSettings {
            shadows: true,
            ..Default::default()
        },
        (32, 32),
    )
    .unwrap()
    {
        assert!(picture.pixels().all(|p| p.0[..3] == BACKGROUND), "{label}");
    }
}

// Depth, sections and edges: what the review of the first version found.

#[test]
fn an_axis_section_goes_by_where_the_eye_is_and_not_where_it_looks() {
    let s = scene();
    let mut camera = Camera::new(1.0);
    // (the height of the eye, that of what it looks at, whether what is above 1.2 m goes)
    for (eye, target, above_goes) in [
        (1.6, -9.0, true),
        (1.6, 1.6, true),
        (1.6, 9.0, true),
        (0.4, -9.0, false),
        (0.4, 0.4, false),
        (0.4, 9.0, false),
        // on the plane the direction decides
        (1.2, -9.0, true),
        (1.2, 9.0, false),
    ] {
        camera.eye = local(V3::new(2.0, -7.0, eye), s.origin);
        camera.target = local(V3::new(4.0, 0.0, target), s.origin);
        let plane = axis_section(V3::Z, 1.2, &camera, s.origin);
        assert_eq!(plane.n.z > 0.0, above_goes, "{eye} {target}");
        assert_eq!(plane.d, 1.2 * plane.n.z);
    }
    // An orthographic view from below the plane that looks down shows what a plan shows.
    camera.projection = super::camera::Projection::Orthographic { height: 9.0 };
    camera.eye = local(V3::ZERO, s.origin);
    camera.target = camera.eye - nalgebra::Vector3::z();
    assert!(axis_section(V3::Z, 1.2, &camera, s.origin).n.z > 0.0);
}

#[test]
fn a_view_that_cannot_be_drawn_is_an_error() {
    let mut s = scene();
    let view = |height, x| orbit_core::scene::NamedView {
        name: "flat".into(),
        eye: V3::new(x, 0.0, 40.0),
        target: V3::ZERO,
        ortho_height: height,
    };
    for height in [0.0, -3.0, 1e-60, 1e60, f64::NAN, f64::INFINITY] {
        s.views = vec![view(Some(height), 0.0)];
        let error = views::camera(&s, "flat", 1.5).expect_err("no such height");
        assert!(matches!(error, ViewError::Height(..)), "{error}");
        assert!(error.to_string().contains("`flat`"));
    }
    for x in [f64::NAN, f64::INFINITY] {
        s.views = vec![view(None, x)];
        assert_eq!(
            views::camera(&s, "flat", 1.5),
            Err(ViewError::Place("flat".into()))
        );
    }
    s.views = vec![view(Some(6.0), 0.0)];
    assert!(views::camera(&s, "flat", 1.5).is_ok());
}

/// Each crease of the house has the two faces that meet there: at right angles to it, and in the planes of the item.
#[test]
fn every_crease_knows_the_two_faces_beside_it() {
    let s = scene();
    let segments = creases(&s);
    assert_eq!(segments.len(), s.edges.len());
    for (segment, ends) in segments.iter().zip(&s.edges) {
        assert_eq!(segment.ends, *ends);
        let [a, b] = ends.map(|p| Point3::from(p).coords);
        let ways = segment.beside.map(nalgebra::Vector3::from);
        for way in ways {
            assert!(way.norm() > 0.01, "{ends:?} has a face missing");
            assert!(way.dot(&(b - a)).abs() < 1e-4 * way.norm() * (b - a).norm());
        }
        let [u, v] = ways.map(|w| w.normalize());
        assert!(u.dot(&v) > -0.9999, "{ends:?} lies in one plane");
    }
    // the front edge of the ground's top: the top goes north from it, the side down
    let [x0, x1, y, z] = [-3.0, 11.0, -4.0, 0.0];
    let ends: [[f32; 3]; 2] =
        [V3::new(x0, y, z), V3::new(x1, y, z)].map(|p| local(p, s.origin).into());
    let edge = segments
        .iter()
        .find(|e| e.ends == ends || e.ends == [ends[1], ends[0]])
        .expect("the edge of the ground");
    let mut ways = edge.beside;
    ways.sort_by(|a, b| a[1].total_cmp(&b[1]));
    let expected = [[0.0, 0.0, -0.3], [0.0, 14.0, 0.0]];
    for (way, want) in ways.iter().flatten().zip(expected.iter().flatten()) {
        assert!((way - want).abs() < 1e-5, "{ways:?}");
    }
}

/// A section above everything leaves every view as it is, from outside the scene's bounds and within them. Only where
/// one of a pixel's four samples lies exactly on a silhouette, where a front and a back face meet, may that sample show
/// the back face: a slight shade in fewer than a thousandth of the pixels.
#[test]
fn a_section_that_cuts_nothing_changes_nothing() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    for name in ["front", "gable", "rear", "above", "porch"] {
        let camera = views::camera(&s, name, 4.0 / 3.0).unwrap();
        for mode in [ViewMode::Solid, ViewMode::SolidEdges] {
            let settings = FrameSettings {
                mode,
                ..Default::default()
            };
            let plain = render(&mut gpu, &s, &camera, settings);
            let section = Some(orbit_core::num::Plane { n: V3::Z, d: 50.0 });
            let cut = render(
                &mut gpu,
                &s,
                &camera,
                FrameSettings {
                    section,
                    ..settings
                },
            );
            let steps = plain.pixels().zip(cut.pixels()).map(|(a, b)| {
                let steps = a.0.iter().zip(b.0).map(|(a, b)| a.abs_diff(b));
                steps.max().unwrap_or(0)
            });
            let steps: Vec<u8> = steps.filter(|s| *s > 0).collect();
            assert!(
                steps.len() <= 76 && steps.iter().all(|s| *s <= 64),
                "{name} {mode:?}: {steps:?}"
            );
        }
    }
}

/// Where the ground meets the wall the line lies in the wall, which rises from it, and is drawn all along: a flat strip
/// sinks into the faces there and breaks up. The same for the edges of the roof, seen from every side.
#[test]
fn a_line_is_whole_along_its_edge() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let (eave, top) = (2.7 - 0.45 * 0.75 + 0.3125, 4.95 + 0.3125);
    let (w, e) = (-0.45, 8.45);
    for (view, a, b) in [
        ("front", V3::new(2.5, 0.0, 0.0), V3::new(7.9, 0.0, 0.0)),
        ("front", V3::new(w, -0.45, eave), V3::new(e, -0.45, eave)),
        ("front", V3::new(w, 3.0, top), V3::new(6.2, 3.0, top)),
        ("front", V3::new(e, -0.45, eave), V3::new(e, 3.0, top)),
        ("front", V3::new(8.0, 0.0, 0.0), V3::new(8.0, 0.0, 2.0)),
        ("gable", V3::new(8.0, 0.1, 0.0), V3::new(8.0, 5.9, 0.0)),
        ("rear", V3::new(0.1, 6.0, 0.0), V3::new(7.9, 6.0, 0.0)),
        ("porch", V3::new(2.5, 0.0, 0.0), V3::new(7.9, 0.0, 0.0)),
    ] {
        let camera = views::camera(&s, view, 4.0 / 3.0).unwrap();
        let plain = render(&mut gpu, &s, &camera, FrameSettings::default());
        let settings = FrameSettings {
            mode: ViewMode::SolidEdges,
            edge_width: 3.0,
            ..Default::default()
        };
        let lined = render(&mut gpu, &s, &camera, settings);
        let light = |c: [u8; 3]| c.iter().map(|c| u32::from(*c)).sum::<u32>();
        for i in 1..60 {
            let p = a + (b - a) * (f64::from(i) / 60.0);
            // Beside another solid the line has only its own half, which may miss the very pixel of the edge.
            let (x, y) = pixel_of(&s, &camera, p);
            let near = (0..9).map(|k| (x + k % 3 - 1, y + k / 3 - 1));
            let darkest = near
                .map(|(x, y)| {
                    let value = |picture: &RgbaImage| {
                        let [r, g, b, _] = picture.get_pixel(x, y).0;
                        light([r, g, b])
                    };
                    value(&lined) * 100 / value(&plain)
                })
                .min();
            assert!(
                darkest < Some(60),
                "{view}: the line from {a:?} to {b:?} is broken at {p:?}: {darkest:?}"
            );
        }
    }
}

/// An adapter without a floating-point depth and stencil still gives the pictures.
#[test]
fn the_renderer_works_without_the_optional_depth_format() {
    let Some(mut full) = gpu() else { return };
    let mut plain = Headless::with(wgpu::Features::empty()).expect("there is an adapter");
    let s = scene();
    for name in ["front", "porch"] {
        let camera = views::camera(&s, name, 4.0 / 3.0).unwrap();
        let settings = FrameSettings {
            mode: ViewMode::SolidEdges,
            section: Some(axis_section(V3::Z, 1.2, &camera, s.origin)),
            ..Default::default()
        };
        let a = render(&mut full, &s, &camera, settings);
        let b = render(&mut plain, &s, &camera, settings);
        let changed = a.pixels().zip(b.pixels()).filter(|(a, b)| a != b).count();
        assert!(changed < 200, "{name}: {changed}");
    }
}

/// The scene's plain picture and the one with its edges, `width` pixels wide, from an eye in the world.
fn with_and_without_edges(
    gpu: &mut Headless,
    scene: &Scene,
    (eye, target): (V3, V3),
    width: f32,
    section: Option<orbit_core::num::Plane>,
) -> (Camera, RgbaImage, RgbaImage) {
    let mut camera = Camera::new(4.0 / 3.0);
    camera.eye = local(eye, scene.origin);
    camera.target = local(target, scene.origin);
    camera.fit_clip(&scene.bounds, scene.origin);
    let settings = FrameSettings {
        section,
        ..Default::default()
    };
    let plain = render(gpu, scene, &camera, settings);
    let lined = FrameSettings {
        mode: ViewMode::SolidEdges,
        edge_width: width,
        ..settings
    };
    let lined = render(gpu, scene, &camera, lined);
    (camera, plain, lined)
}

#[test]
fn no_line_is_drawn_over_the_middle_of_a_cap() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let section = Some(orbit_core::num::Plane { n: V3::Z, d: 1.2 });
    let view = (V3::new(6.5, 2.2, 3.4), V3::new(6.6, 3.9, 1.2));
    let (camera, plain, lined) = with_and_without_edges(&mut gpu, &s, view, 2.0, section);
    // the chimney, from 6.3 to 6.9 and 3.6 to 4.2, but for two pixels at its rim
    for i in 0..26 {
        for j in 0..26 {
            let p = V3::new(6.35 + 0.02 * f64::from(i), 3.65 + 0.02 * f64::from(j), 1.2);
            let c = at(&plain, &s, &camera, p);
            assert!(c[0].abs_diff(100) <= 1, "brick times 0.6: {c:?}");
            assert_eq!(at(&lined, &s, &camera, p), c, "{p:?}");
        }
    }
}

/// The western edge of the ground runs from behind the eye to the horizon. It is one line where it belongs, and nothing
/// else in the picture changes: an end behind the eye must not be drawn somewhere on the screen.
#[test]
fn an_edge_that_passes_the_eye_is_drawn_up_to_it() {
    let Some(mut gpu) = gpu() else { return };
    let s = scene();
    let ground = DrawList::filtered(&s, |i| i.name == "ground");
    let mut camera = Camera::new(4.0 / 3.0);
    camera.eye = local(V3::new(-2.0, 0.0, 1.6), s.origin);
    camera.target = local(V3::new(-2.6, 6.0, 0.0), s.origin);
    camera.fit_clip(&s.bounds, s.origin);
    let plain = render_list(&mut gpu, &s, &ground, &camera, FrameSettings::default());
    let settings = FrameSettings {
        mode: ViewMode::SolidEdges,
        edge_width: 3.0,
        ..Default::default()
    };
    let lined = render_list(&mut gpu, &s, &ground, &camera, settings);
    for i in 0..60 {
        let p = V3::new(-3.0, 3.5 + 0.1 * f64::from(i), 0.0);
        assert!(at(&lined, &s, &camera, p).iter().all(|c| *c < 60), "{p:?}");
    }
    let line = |x: f64| V3::new(x, 10.0, 0.0);
    let far = pixel_of(&s, &camera, line(-3.0)).1;
    let (nx, ny) = pixel_of(&s, &camera, V3::new(-3.0, 3.5, 0.0));
    for (x, y, p) in plain.enumerate_pixels() {
        // above the far edge there is only the sky, and right of the near end only the lawn
        if y + 4 < far || (x > nx + 4 && y + 4 > ny) {
            assert_eq!(p, lined.get_pixel(x, y), "({x}, {y})");
        }
    }
}

fn box_item(id: u128, a: V3, b: V3, m: &Material) -> ItemMesh {
    let verts: Vec<V3> = (0..8)
        .map(|i| {
            let pick = |bit: usize, a: f64, b: f64| if i & bit == 0 { a } else { b };
            V3::new(pick(1, a.x, b.x), pick(2, a.y, b.y), pick(4, a.z, b.z))
        })
        .collect();
    let rings: [&[usize]; 6] = [
        &[0, 4, 6, 2],
        &[1, 3, 7, 5],
        &[0, 1, 5, 4],
        &[2, 6, 7, 3],
        &[0, 2, 3, 1],
        &[4, 5, 7, 6],
    ];
    let mut item = ItemMesh::new(InstId(id), "box", "box", "object");
    item.push_solid(&verts, &rings, m).unwrap();
    item
}

/// A plate 4 mm thick on a wall, seen by an eye that looks straight at the wall: the side faces of the plate are nearly
/// edge on. The line about it is as wide outside its edge as inside, for the wall there is only 4 mm behind; and it
/// does not come out through a board that hangs 50 mm before it.
#[test]
fn the_outline_of_a_thin_plate_keeps_its_width_and_its_place() {
    let Some(mut gpu) = gpu() else { return };
    let white = Material::new(MaterialId(1), "white", [0.9, 0.9, 0.9, 1.0]);
    let v = V3::new;
    let items = vec![
        box_item(1, v(-4.0, 0.0, 0.0), v(4.0, 0.2, 3.0), &white),
        box_item(2, v(-0.5, -0.004, 1.0), v(0.5, 0.0, 2.0), &white),
        box_item(3, v(-0.8, -0.1, 1.6), v(0.8, -0.05, 2.5), &white),
    ];
    let s = Scene::assemble(vec![white.clone()], items, vec![]);
    for x in [-1.5, -0.6, 0.0, 0.6, 1.5] {
        let view = (v(x, -4.0, 1.5), v(x, 0.0, 1.5));
        let (camera, plain, lined) = with_and_without_edges(&mut gpu, &s, view, 6.0, None);
        for side in [-0.5, 0.5] {
            // Two pixels to each side of the edge, where a pixel is 4 m / 290.
            for off in [-0.027, 0.027] {
                for k in 0..10 {
                    let p = v(side + off, -0.004, 1.1 + 0.04 * f64::from(k));
                    let (was, is) = (at(&plain, &s, &camera, p), at(&lined, &s, &camera, p));
                    assert!(was[0] > 120 && is[0] < 60, "{x} {p:?}: {was:?} {is:?}");
                }
            }
            for i in -4..5 {
                for k in 0..12 {
                    let p = v(side + 0.02 * f64::from(i), -0.1, 1.7 + 0.04 * f64::from(k));
                    let (was, is) = (at(&plain, &s, &camera, p), at(&lined, &s, &camera, p));
                    assert_eq!(was, is, "{x} {p:?}");
                }
            }
        }
    }
}

/// The bottom of a cut block and the ground it stands on are one plane. Seen at a right angle or nearly so, that plane
/// has no slope on the screen, and only the nudge tells the two apart.
#[test]
fn a_cap_is_whole_when_the_eye_looks_straight_at_it() {
    let Some(mut gpu) = gpu() else { return };
    let green = Material::new(MaterialId(1), "green", [0.3, 0.8, 0.3, 1.0]);
    let red = Material::new(MaterialId(2), "red", [1.0, 0.2, 0.2, 1.0]);
    let v = V3::new;
    let items = vec![
        box_item(1, v(-20.0, -13.0, -0.3), v(17.0, 11.0, 0.0), &green),
        box_item(2, v(-1.37, -1.21, 0.0), v(1.13, 1.46, 2.0), &red),
    ];
    let s = Scene::assemble(vec![green, red], items, vec![]);
    let mut wrong = 0;
    for step in 0..40 {
        let tilt = if step == 0 {
            0.0
        } else {
            1e-6 * 1.3f64.powi(step)
        };
        let height = 5.0 + 0.37 * f64::from(step);
        let eye = v(0.1, 0.2, height);
        let view = (eye, v(0.1 + 0.6 * tilt * height, 0.2 + tilt * height, 0.0));
        let section = Some(orbit_core::num::Plane { n: V3::Z, d: 1.0 });
        let (camera, plain, _) = with_and_without_edges(&mut gpu, &s, view, 1.0, section);
        for i in 0..20 {
            for j in 0..20 {
                let p = v(-1.1 + 0.1 * f64::from(i), -0.9 + 0.1 * f64::from(j), 1.0);
                let c = at(&plain, &s, &camera, p);
                wrong += usize::from(c[0].abs_diff(153) > 1 || c[1].abs_diff(31) > 1);
            }
        }
    }
    assert_eq!(wrong, 0, "of 16000");
}
