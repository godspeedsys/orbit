//! Work package: Renderer and CLI. Implements headless rendering and the screenshot set (11.2).

use std::fs::{self, File};
use std::io::{BufWriter, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{ensure, Context, Result};
use image::RgbaImage;
use orbit_core::scene::Scene;

use super::camera::Camera;
use super::gpu_scene::{DrawList, GpuScene};
use super::passes::{texture, FrameSettings, Renderer, Targets, ViewMode};
use super::pipeline::features;
use super::views;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// There is no GPU to render with: tests skip on it, commands report it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoAdapter;

impl std::fmt::Display for NoAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no GPU adapter is available")
    }
}

impl std::error::Error for NoAdapter {}

/// One device, for any number of pictures.
pub struct Headless {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    /// of the last size asked for
    surface: Option<Surface>,
}

struct Surface {
    targets: Targets,
    picture: wgpu::Texture,
    readback: wgpu::Buffer,
    bytes_per_row: u32,
}

impl Surface {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Surface {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let bytes_per_row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        Surface {
            targets: Targets::new(device, FORMAT, width, height),
            picture: texture(device, "picture", (width, height), FORMAT, 1, usage),
            readback: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size: u64::from(bytes_per_row) * u64::from(height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            bytes_per_row,
        }
    }
}

impl Headless {
    /// Fails with [`NoAdapter`] when there is no GPU.
    pub fn new() -> Result<Headless> {
        Headless::with(wgpu::Features::all())
    }

    /// `new`, on a device that has no features but these.
    pub fn with(allowed: wgpu::Features) -> Result<Headless> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .ok_or(NoAdapter)?;
        let descriptor = wgpu::DeviceDescriptor {
            label: Some("orbit headless"),
            required_features: features(&adapter) & allowed,
            ..Default::default()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&descriptor, None))?;
        let renderer = Renderer::new(&device, FORMAT);
        Ok(Headless {
            device,
            queue,
            renderer,
            surface: None,
        })
    }

    pub fn upload(&self, scene: &Scene) -> GpuScene {
        self.renderer.upload(&self.device, scene)
    }

    /// Renders one picture. The camera's aspect should be the picture's.
    pub fn render(
        &mut self,
        scene: &GpuScene,
        list: &DrawList,
        camera: &Camera,
        settings: &FrameSettings,
        (width, height): (u32, u32),
    ) -> Result<RgbaImage> {
        let max = self.device.limits().max_texture_dimension_2d;
        ensure!(
            (1..=max).contains(&width) && (1..=max).contains(&height),
            "a picture of {width}x{height} is outside 1x1 to {max}x{max}"
        );
        let surface = match self.surface.take() {
            Some(s) if (s.targets.width, s.targets.height) == (width, height) => s,
            _ => Surface::new(&self.device, width, height),
        };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.renderer.draw(
            &self.queue,
            &mut encoder,
            &surface.targets,
            &surface.picture.create_view(&Default::default()),
            scene,
            list,
            camera,
            settings,
        );
        encoder.copy_texture_to_buffer(
            surface.picture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &surface.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(surface.bytes_per_row),
                    rows_per_image: None,
                },
            },
            surface.picture.size(),
        );
        self.queue.submit([encoder.finish()]);

        let slice = surface.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()??;
        let row = width as usize * 4;
        let pixels: Vec<u8> = slice
            .get_mapped_range()
            .chunks(surface.bytes_per_row as usize)
            .flat_map(|r| r.iter().take(row).copied())
            .collect();
        surface.readback.unmap();
        self.surface = Some(surface);
        RgbaImage::from_raw(width, height, pixels).context("the picture came back short")
    }
}

/// The five pictures of the screenshot set (11.2): the four QA views in solid mode, whatever mode `settings` has, and
/// the wireframe of the front.
pub fn qa_set(
    gpu: &mut Headless,
    scene: &Scene,
    settings: &FrameSettings,
    size: (u32, u32),
) -> Result<Vec<(&'static str, RgbaImage)>> {
    let uploaded = gpu.upload(scene);
    let list = DrawList::all(scene);
    let solid = views::QA_VIEWS.map(|v| (v, v, ViewMode::Solid));
    let wire = ("wireframe", "front", ViewMode::Wireframe);
    let mut out = Vec::new();
    for (label, view, mode) in solid.into_iter().chain([wire]) {
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let camera = views::camera(scene, view, aspect)?;
        let settings = FrameSettings { mode, ..*settings };
        out.push((
            label,
            gpu.render(&uploaded, &list, &camera, &settings, size)?,
        ));
    }
    Ok(out)
}

/// Writes pictures as `NNN_YYYY-MM-DD_view.png`, numbered on from the highest number in the directory. An existing file
/// is never overwritten: the directory is an archive.
pub fn save_numbered(
    dir: &Path,
    pictures: &[(&str, RgbaImage)],
    now: SystemTime,
) -> Result<Vec<PathBuf>> {
    fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let date = utc_date(now);
    let mut number = next_number(dir)?;
    let mut paths = Vec::new();
    for (view, picture) in pictures {
        let (path, file) = loop {
            let path = dir.join(format!("{number:03}_{date}_{view}.png"));
            number += 1;
            match File::create_new(&path) {
                Ok(file) => break (path, file),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => {
                    return Err(e).with_context(|| format!("cannot write {}", path.display()))
                }
            }
        };
        picture
            .write_to(&mut BufWriter::new(file), image::ImageFormat::Png)
            .with_context(|| format!("cannot write {}", path.display()))?;
        paths.push(path);
    }
    Ok(paths)
}

/// One more than the highest number that starts the name of a file in the directory.
fn next_number(dir: &Path) -> Result<u32> {
    let mut highest = 0;
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        let number = name.split('_').next().and_then(|n| n.parse::<u32>().ok());
        highest = highest.max(number.unwrap_or(0));
    }
    Ok(highest.saturating_add(1))
}

/// The date in UTC, as `YYYY-MM-DD`. Days since 1970 to a civil date, counting years from 1 March so that the leap day
/// is the last of its year.
fn utc_date(now: SystemTime) -> String {
    let seconds = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = seconds / 86_400 + 719_468; // since 0000-03-01
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = era * 400 + year_of_era + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn dates_are_civil() {
        for (seconds, date) in [
            (0, "1970-01-01"),
            (86_399, "1970-01-01"),
            (86_400, "1970-01-02"),
            (68_169_600, "1972-02-29"),
            (951_782_400, "2000-02-29"),
            (951_868_800, "2000-03-01"),
            (1_735_603_200, "2024-12-31"),
            (1_735_689_600, "2025-01-01"),
            (4_107_542_400, "2100-03-01"),
        ] {
            let at = UNIX_EPOCH + Duration::from_secs(seconds);
            assert_eq!(utc_date(at), date, "{seconds}");
        }
    }

    #[test]
    fn screenshots_are_numbered_on_and_never_overwritten() {
        let dir = crate::test_dir("screenshots_are_numbered_on");
        fs::write(dir.join("041_2026-03-19_front.png"), "old").unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        fs::write(dir.join("abc_2026.png"), "x").unwrap();
        let picture = RgbaImage::new(2, 2);
        let set = [("front", picture.clone()), ("gable", picture)];
        let names = || {
            let paths = save_numbered(&dir, &set, UNIX_EPOCH).unwrap();
            let name = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
            paths.iter().map(name).collect::<Vec<_>>()
        };
        assert_eq!(
            names(),
            ["042_1970-01-01_front.png", "043_1970-01-01_gable.png"]
        );
        assert_eq!(
            names(),
            ["044_1970-01-01_front.png", "045_1970-01-01_gable.png"]
        );
        assert_eq!(
            fs::read(dir.join("041_2026-03-19_front.png")).unwrap(),
            b"old"
        );
        assert_eq!(
            image::open(dir.join("045_1970-01-01_gable.png"))
                .unwrap()
                .width(),
            2
        );
    }
}
