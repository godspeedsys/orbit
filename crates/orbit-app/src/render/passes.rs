//! Work package: Renderer and CLI. Implements the shadow, opaque, edge and transparent passes (11.2).

use nalgebra::Vector3;
use orbit_core::num::{Plane, V3};

use super::camera::{light_view_projection, Camera, Projection};
use super::gpu_scene::{Draw, DrawList, GpuBatch, GpuScene};
use super::pipeline::{
    depth_format, FrameUniforms, Layouts, Pipelines, SAMPLES, SHADOW_FORMAT, SHADOW_MAP_SIZE,
};

/// The direction to the sun: from the south-east and above, so `front` and `gable` show lit sides.
const TO_SUN: [f32; 3] = [0.5, -0.8, 1.0];
/// Linear, like every colour given to the GPU.
const BACKGROUND: wgpu::Color = wgpu::Color {
    r: 0.15,
    g: 0.15,
    b: 0.18,
    a: 1.0,
};
const EDGE_ON_FILL: [f32; 4] = [0.01, 0.01, 0.012, 1.0];
/// With no fill behind them the lines stand on the dark background.
const EDGE_ALONE: [f32; 4] = [0.8, 0.8, 0.8, 1.0];
/// How far a back face is moved toward the eye when there is a section, as a share of its distance (`Camera::nudge`): over
/// the rounding of a depth, and a twentieth of a millimetre at 25 m.
const BACK_NUDGE: f32 = 2e-6;
/// The same for an edge: a quarter of a millimetre at 25 m.
const EDGE_NUDGE: f32 = 1e-5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    Solid,
    SolidEdges,
    Wireframe,
}

impl ViewMode {
    pub fn next(self) -> Self {
        match self {
            Self::Solid => Self::SolidEdges,
            Self::SolidEdges => Self::Wireframe,
            Self::Wireframe => Self::Solid,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::SolidEdges => "Solid with edges",
            Self::Wireframe => "Wireframe",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameSettings {
    pub mode: ViewMode,
    /// in world coordinates; what is above the plane is cut away
    pub section: Option<Plane>,
    pub shadows: bool,
    /// in pixels
    pub edge_width: f32,
}

impl Default for FrameSettings {
    fn default() -> Self {
        Self {
            mode: ViewMode::Solid,
            section: None,
            shadows: false,
            edge_width: 1.5,
        }
    }
}

/// The section `x=`, `y=` or `z=` at a coordinate of the world: what lies on the eye's side of the plane is cut away,
/// whichever way the eye looks. An orthographic view has no eye but its direction, which also decides for an eye on the
/// plane. `origin` is that of the scene the camera stands in.
pub fn axis_section(axis: V3, at: f64, camera: &Camera, origin: V3) -> Plane {
    let along = |v: Vector3<f32>| V3::new(v.x.into(), v.y.into(), v.z.into()).dot(axis);
    let toward = -along(camera.forward());
    let side = match camera.projection {
        // to the precision of the camera's position
        Projection::Perspective { .. } => match along(camera.eye.coords) + origin.dot(axis) - at {
            above if above.abs() > 1e-4 => above,
            _ => toward,
        },
        Projection::Orthographic { .. } => toward,
    };
    if side >= 0.0 {
        Plane { n: axis, d: at }
    } else {
        Plane { n: -axis, d: -at }
    }
}

/// The multisampled colour and depth a frame is drawn into, before it is resolved into the picture.
pub struct Targets {
    pub width: u32,
    pub height: u32,
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
}

impl Targets {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Targets {
        let (width, height) = (width.max(1), height.max(1));
        let view = |label, format| {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
            texture(device, label, (width, height), format, SAMPLES, usage)
                .create_view(&Default::default())
        };
        Targets {
            width,
            height,
            color: view("color", format),
            depth: view("depth", depth_format(device)),
        }
    }
}

pub fn texture(
    device: &wgpu::Device,
    label: &str,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
    sample_count: u32,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

/// Draws scenes on one device, into pictures of one format: the window's and the headless one alike.
pub struct Renderer {
    layouts: Layouts,
    pipelines: Pipelines,
    frame_buffer: wgpu::Buffer,
    frame: wgpu::BindGroup,
    shadow_view: wgpu::TextureView,
    shadow: wgpu::BindGroup,
}

impl Renderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Renderer {
        let layouts = Layouts::new(device);
        let pipelines = Pipelines::new(device, &layouts, format);
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame uniforms"),
            size: std::mem::size_of::<FrameUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: &layouts.frame,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buffer.as_entire_binding(),
            }],
        });
        let shadow_view = texture(
            device,
            "shadow map",
            (SHADOW_MAP_SIZE, SHADOW_MAP_SIZE),
            SHADOW_FORMAT,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        )
        .create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            compare: Some(wgpu::CompareFunction::LessEqual),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shadow = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow"),
            layout: &layouts.shadow,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        Renderer {
            layouts,
            pipelines,
            frame_buffer,
            frame,
            shadow_view,
            shadow,
        }
    }

    pub fn upload(&self, device: &wgpu::Device, scene: &orbit_core::scene::Scene) -> GpuScene {
        GpuScene::upload(device, &self.layouts, scene)
    }

    /// Draws one frame and resolves it into `picture`. The uniforms go through the queue, so each frame needs its own
    /// submission.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        targets: &Targets,
        picture: &wgpu::TextureView,
        scene: &GpuScene,
        list: &DrawList,
        camera: &Camera,
        settings: &FrameSettings,
    ) {
        let mut camera = camera.clone();
        camera.fit_clip(&scene.bounds, scene.origin);
        let filled = settings.mode != ViewMode::Wireframe;
        let shadows = settings.shadows && filled;
        let uniforms = frame_uniforms(
            scene,
            &camera,
            settings,
            shadows,
            (targets.width, targets.height),
        );
        queue.write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&uniforms));

        if shadows {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow"),
                depth_stencil_attachment: Some(depth_attachment(&self.shadow_view, 1.0, false)),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipelines.shadow);
            pass.set_bind_group(0, &self.frame, &[]);
            // Glass and water let the light through.
            for draw in &list.opaque {
                if let Some(batch) = scene.batches.get(draw.batch) {
                    draw_mesh(&mut pass, batch, draw);
                }
            }
        }

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("picture"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &targets.color,
                resolve_target: Some(picture),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(BACKGROUND),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(depth_attachment(&targets.depth, 0.0, true)),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.frame, &[]);
        let material_draw = |pass: &mut wgpu::RenderPass, draw: &Draw| {
            if let Some(batch) = scene.batches.get(draw.batch) {
                pass.set_bind_group(1, &scene.draws, &[batch.uniform_offset]);
                draw_mesh(pass, batch, draw);
            }
        };
        if filled {
            pass.set_bind_group(2, &self.shadow, &[]);
            pass.set_stencil_reference(1);
            let halves = match settings.section {
                Some(_) => &self.pipelines.section[..],
                None => std::slice::from_ref(&self.pipelines.opaque),
            };
            for pipeline in halves {
                pass.set_pipeline(pipeline);
                for draw in &list.opaque {
                    material_draw(&mut pass, draw);
                }
            }
            if settings.section.is_some() {
                pass.set_pipeline(&self.pipelines.cap);
                pass.draw(0..6, 0..1);
            }
        }
        let (segments, ranges) = match settings.mode {
            ViewMode::Solid => (&None, &[][..]),
            ViewMode::SolidEdges => (&scene.creases, &list.creases[..]),
            ViewMode::Wireframe => (&scene.outlines, &list.outlines[..]),
        };
        if let Some(segments) = segments {
            pass.set_pipeline(&self.pipelines.edge);
            pass.set_vertex_buffer(0, segments.slice(..));
            for range in ranges {
                pass.draw(0..12, range.clone());
            }
        }
        if filled {
            pass.set_pipeline(&self.pipelines.transparent);
            pass.set_bind_group(2, &self.shadow, &[]);
            for t in list.back_to_front(&camera) {
                material_draw(&mut pass, &t.draw);
            }
        }
    }
}

fn depth_attachment(
    view: &wgpu::TextureView,
    farthest: f32,
    stencil: bool,
) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: wgpu::LoadOp::Clear(farthest),
            store: wgpu::StoreOp::Store,
        }),
        stencil_ops: stencil.then_some(wgpu::Operations {
            load: wgpu::LoadOp::Clear(0),
            store: wgpu::StoreOp::Discard,
        }),
    }
}

fn draw_mesh(pass: &mut wgpu::RenderPass, batch: &GpuBatch, draw: &Draw) {
    pass.set_vertex_buffer(0, batch.vertices.slice(..));
    pass.set_index_buffer(batch.indices.slice(..), wgpu::IndexFormat::Uint32);
    pass.draw_indexed(draw.indices.clone(), 0, 0..1);
}

fn frame_uniforms(
    scene: &GpuScene,
    camera: &Camera,
    settings: &FrameSettings,
    shadows: bool,
    (width, height): (u32, u32),
) -> FrameUniforms {
    let sun = Vector3::from(TO_SUN).normalize();
    let (light, texel) = light_view_projection(&scene.bounds, scene.origin, &sun, SHADOW_MAP_SIZE);
    let section = settings.section.map_or([0.0; 4], |p| {
        let d = p.d - p.n.dot(scene.origin);
        [p.n.x as f32, p.n.y as f32, p.n.z as f32, d as f32]
    });
    // The origin is at the centre of the bounds, rounded to metres.
    let radius = scene.bounds.size().length() as f32 + 2.0;
    let flag = |on: bool| f32::from(u8::from(on));
    FrameUniforms {
        view_proj: camera.view_projection_matrix().into(),
        light_view_proj: light.into(),
        sun: [sun.x, sun.y, sun.z, flag(shadows)],
        section,
        edge_color: match settings.mode {
            ViewMode::Wireframe => EDGE_ALONE,
            _ => EDGE_ON_FILL,
        },
        viewport: [
            width as f32,
            height as f32,
            settings.edge_width,
            camera.nudge(EDGE_NUDGE),
        ],
        options: [
            flag(settings.section.is_some()),
            texel,
            radius,
            camera.nudge(BACK_NUDGE),
        ],
    }
}
