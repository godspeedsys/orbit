//! Work package: Renderer and CLI. Implements the GPU buffers built from `Scene` batches, and the draw lists
//! (11.2).

use std::collections::BTreeMap;
use std::ops::Range;

use nalgebra::{Point3, Vector3};
use orbit_core::num::{Aabb, V3};
use orbit_core::scene::{Material, Scene, SceneItem};
use wgpu::util::DeviceExt;

use super::camera::{local, Camera};
use super::pipeline::Layouts;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

/// A line of the edge pass. Matches the vertex inputs of edge.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Segment {
    pub ends: [[f32; 3]; 2],
    /// For each of the two faces that meet at a crease, the way across it from the crease, at a right angle to it, as far
    /// as the triangle there reaches; zero where there is none. A line is some pixels wide, and each half of it has to lie
    /// in the face beside it: a flat strip would sink into a face that rises toward the eye.
    pub beside: [[f32; 3]; 2],
}

/// The creases of a scene with the faces beside them, in the order of `Scene::edges`. An edge between two items is in
/// both, each time with the item's own face.
pub fn creases(scene: &Scene) -> Vec<Segment> {
    type Key = [[u32; 3]; 2];
    // The ends of a segment are corners of the triangles, to the bit but for the sign of a zero.
    let key = |a: [f32; 3], b: [f32; 3]| -> Key {
        let mut ends = [a, b].map(|p| p.map(|c| (c + 0.0).to_bits()));
        ends.sort_unstable();
        ends
    };
    let mut out: Vec<Segment> = scene
        .edges
        .iter()
        .map(|&ends| Segment {
            ends,
            beside: [[0.0; 3]; 2],
        })
        .collect();
    for item in &scene.items {
        let range = item.lines.0 as usize..item.lines.0 as usize + item.lines.1 as usize;
        let Some(segments) = out.get_mut(range) else {
            continue;
        };
        let mut across: BTreeMap<Key, Vec<[f32; 3]>> = segments
            .iter()
            .map(|s| (key(s.ends[0], s.ends[1]), Vec::new()))
            .collect();
        for [a, b, c] in scene.triangles(item) {
            for (a, b, c) in [(a, b, c), (b, c, a), (c, a, b)] {
                if let Some(faces) = across.get_mut(&key(a, b)) {
                    let along = Vector3::from(b) - Vector3::from(a);
                    let to = Vector3::from(c) - Vector3::from(a);
                    let way = to - along * (to.dot(&along) / along.norm_squared());
                    if way.norm() > 1e-6 {
                        faces.push(way.into());
                    }
                }
            }
        }
        for s in segments {
            let faces = across.get(&key(s.ends[0], s.ends[1]));
            for (way, face) in s.beside.iter_mut().zip(faces.into_iter().flatten()) {
                *way = *face;
            }
        }
    }
    out
}

/// What changes from one material to the next. Matches `Draw` in basic.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DrawUniforms {
    pub color: [f32; 4],
    pub cut_color: [f32; 4],
}

impl DrawUniforms {
    pub fn new(m: &Material) -> DrawUniforms {
        DrawUniforms {
            color: linear(m.color),
            cut_color: linear(m.cut_color),
        }
    }
}

/// An sRGB colour as the light arithmetic of the shader needs it. The alpha is not a colour and stays.
pub fn linear([r, g, b, a]: [f32; 4]) -> [f32; 4] {
    let channel = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    [channel(r), channel(g), channel(b), a]
}

pub struct GpuBatch {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    /// its place in the draw uniforms
    pub uniform_offset: u32,
}

pub struct GpuScene {
    pub origin: V3,
    pub bounds: Aabb,
    pub batches: Vec<GpuBatch>,
    pub draws: wgpu::BindGroup,
    /// None when there are none: a buffer cannot be bound empty
    pub creases: Option<wgpu::Buffer>,
    pub outlines: Option<wgpu::Buffer>,
}

impl GpuScene {
    pub fn upload(device: &wgpu::Device, layouts: &Layouts, scene: &Scene) -> GpuScene {
        let stride = (std::mem::size_of::<DrawUniforms>() as u32)
            .next_multiple_of(device.limits().min_uniform_buffer_offset_alignment);
        let mut uniforms: Vec<u8> = Vec::new();
        let mut batches = Vec::new();
        for batch in &scene.batches {
            let vertices: Vec<Vertex> = batch
                .positions
                .iter()
                .zip(&batch.normals)
                .map(|(p, n)| Vertex {
                    position: *p,
                    normal: *n,
                })
                .collect();
            let uniform_offset = uniforms.len() as u32;
            let material = scene.material(batch.material);
            let draw = match material {
                Some(m) => DrawUniforms::new(m),
                None => DrawUniforms::new(&Material::unknown(batch.material)),
            };
            uniforms.extend_from_slice(bytemuck::bytes_of(&draw));
            uniforms.resize(uniform_offset as usize + stride as usize, 0);
            batches.push(GpuBatch {
                vertices: buffer(
                    device,
                    "vertices",
                    bytemuck::cast_slice(&vertices),
                    wgpu::BufferUsages::VERTEX,
                ),
                indices: buffer(
                    device,
                    "indices",
                    bytemuck::cast_slice(&batch.indices),
                    wgpu::BufferUsages::INDEX,
                ),
                uniform_offset,
            });
        }
        uniforms.resize(uniforms.len().max(stride as usize), 0);
        let uniforms = buffer(
            device,
            "draw uniforms",
            &uniforms,
            wgpu::BufferUsages::UNIFORM,
        );
        let draws = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("draws"),
            layout: &layouts.draw,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &uniforms,
                    offset: 0,
                    size: wgpu::BufferSize::new(std::mem::size_of::<DrawUniforms>() as u64),
                }),
            }],
        });
        let outlines: Vec<Segment> = scene
            .outlines
            .iter()
            .map(|&ends| Segment {
                ends,
                beside: [[0.0; 3]; 2], // nothing is filled in
            })
            .collect();
        let segments = |label, s: &[Segment]| {
            let bytes = bytemuck::cast_slice(s);
            (!s.is_empty()).then(|| buffer(device, label, bytes, wgpu::BufferUsages::VERTEX))
        };
        GpuScene {
            origin: scene.origin,
            bounds: scene.bounds,
            batches,
            draws,
            creases: segments("creases", &creases(scene)),
            outlines: segments("outlines", &outlines),
        }
    }
}

fn buffer(
    device: &wgpu::Device,
    label: &str,
    contents: &[u8],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents,
        usage,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Draw {
    pub batch: usize,
    pub indices: Range<u32>,
}

/// One item's part of a transparent batch, with the point it is sorted by.
#[derive(Clone, Debug, PartialEq)]
pub struct TransparentDraw {
    pub draw: Draw,
    pub center: Point3<f32>,
}

/// What a view shows, resolved to index ranges on the CPU (11.2): no filtering happens in shaders.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawList {
    pub opaque: Vec<Draw>,
    pub transparent: Vec<TransparentDraw>,
    /// segments of `Scene::edges`
    pub creases: Vec<Range<u32>>,
    /// segments of `Scene::outlines`
    pub outlines: Vec<Range<u32>>,
}

impl DrawList {
    pub fn all(scene: &Scene) -> DrawList {
        DrawList::filtered(scene, |_| true)
    }

    /// The items that `shown` keeps. Neighbouring ranges are joined, so the whole scene is one draw per opaque batch.
    pub fn filtered(scene: &Scene, shown: impl Fn(&SceneItem) -> bool) -> DrawList {
        let clear: Vec<bool> = scene
            .batches
            .iter()
            .map(|b| {
                scene
                    .material(b.material)
                    .is_some_and(Material::is_transparent)
            })
            .collect();
        let mut opaque: Vec<Vec<Range<u32>>> = vec![Vec::new(); scene.batches.len()];
        let mut list = DrawList::default();
        for item in scene.items.iter().filter(|i| shown(i)) {
            for &(batch, first, count) in &item.mesh {
                let batch = batch as usize;
                let indices = first..first + count;
                if clear.get(batch) == Some(&true) {
                    let b = &item.bounds;
                    list.transparent.push(TransparentDraw {
                        draw: Draw { batch, indices },
                        center: local((b.min + b.max) * 0.5, scene.origin),
                    });
                } else if let Some(ranges) = opaque.get_mut(batch) {
                    join(ranges, indices);
                }
            }
            join(&mut list.creases, item.lines.0..item.lines.0 + item.lines.1);
            join(&mut list.outlines, item.wire.0..item.wire.0 + item.wire.1);
        }
        for (batch, ranges) in opaque.into_iter().enumerate() {
            let draws = ranges.into_iter().map(|indices| Draw { batch, indices });
            list.opaque.extend(draws);
        }
        list
    }

    /// The transparent draws from back to front.
    pub fn back_to_front(&self, camera: &Camera) -> Vec<&TransparentDraw> {
        let forward = camera.forward();
        let depth = |t: &TransparentDraw| (t.center - camera.eye).dot(&forward);
        let mut sorted: Vec<&TransparentDraw> = self.transparent.iter().collect();
        sorted.sort_by(|a, b| depth(b).total_cmp(&depth(a)));
        sorted
    }
}

fn join(ranges: &mut Vec<Range<u32>>, next: Range<u32>) {
    match ranges.last_mut() {
        _ if next.is_empty() => {}
        Some(last) if last.end == next.start => last.end = next.end,
        _ => ranges.push(next),
    }
}
