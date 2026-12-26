//! Work package: Renderer and CLI. Implements the render pipelines (11.2).

use super::gpu_scene::{DrawUniforms, Segment, Vertex};

pub const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// What a renderer asks of a device beyond the defaults, if the adapter has it.
pub fn features(adapter: &wgpu::Adapter) -> wgpu::Features {
    adapter.features() & wgpu::Features::DEPTH32FLOAT_STENCIL8
}

/// The picture's depth, which is reversed (`Camera::projection_matrix`) and needs floating point to gain from it. An
/// adapter without that format draws the same pictures with less resolution in the distance. The stencil marks where a
/// section has left a back face showing.
pub fn depth_format(device: &wgpu::Device) -> wgpu::TextureFormat {
    if device
        .features()
        .contains(wgpu::Features::DEPTH32FLOAT_STENCIL8)
    {
        wgpu::TextureFormat::Depth32FloatStencil8
    } else {
        wgpu::TextureFormat::Depth24PlusStencil8
    }
}

/// Every adapter can resolve four samples of the formats used here.
pub const SAMPLES: u32 = 4;
pub const SHADOW_MAP_SIZE: u32 = 2048;

/// How far a face or an edge is moved toward the eye to win over what lies in the same plane, as a share of the depth its
/// plane covers in one pixel. The rasterizer moves the corners of a triangle to a grid of 1/256 of a pixel, so the depths
/// of one plane drawn as two sets of triangles differ by such a share. `Camera::nudge` covers the rounding, which is
/// what counts on a plane that faces the eye.
const BACK_SLOPE: f32 = 1.0 / 128.0;
const EDGE_SLOPE: f32 = 1.0 / 64.0;

/// What changes from one frame to the next. Matches `Frame` in the three shaders, where the fields are described.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FrameUniforms {
    pub view_proj: [[f32; 4]; 4],
    pub light_view_proj: [[f32; 4]; 4],
    pub sun: [f32; 4],
    pub section: [f32; 4],
    pub edge_color: [f32; 4],
    pub viewport: [f32; 4],
    pub options: [f32; 4],
}

pub struct Layouts {
    pub frame: wgpu::BindGroupLayout,
    pub draw: wgpu::BindGroupLayout,
    pub shadow: wgpu::BindGroupLayout,
}

pub struct Pipelines {
    pub shadow: wgpu::RenderPipeline,
    pub opaque: wgpu::RenderPipeline,
    /// `opaque` in two halves, when there is a section: the front faces, then the back faces, which win where the two
    /// coincide. Two solids that touch have such a pair between them, and a cut can expose it.
    pub section: [wgpu::RenderPipeline; 2],
    /// the depth of a section's caps
    pub cap: wgpu::RenderPipeline,
    pub edge: wgpu::RenderPipeline,
    pub transparent: wgpu::RenderPipeline,
}

fn uniform<T>(
    visibility: wgpu::ShaderStages,
    has_dynamic_offset: bool,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset,
            min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<T>() as u64),
        },
        count: None,
    }
}

impl Layouts {
    pub fn new(device: &wgpu::Device) -> Layouts {
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let shadow_map = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let shadow_sampler = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
            count: None,
        };
        Layouts {
            frame: layout(
                "frame",
                &[uniform::<FrameUniforms>(
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    false,
                )],
            ),
            draw: layout(
                "draw",
                &[uniform::<DrawUniforms>(wgpu::ShaderStages::FRAGMENT, true)],
            ),
            shadow: layout("shadow", &[shadow_map, shadow_sampler]),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build(
    device: &wgpu::Device,
    label: &str,
    (shader, vertex): (&wgpu::ShaderModule, &str),
    groups: &[&wgpu::BindGroupLayout],
    vertices: &[wgpu::VertexBufferLayout],
    target: Option<wgpu::ColorTargetState>,
    cull_mode: Option<wgpu::Face>,
    depth_stencil: wgpu::DepthStencilState,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: groups,
        push_constant_ranges: &[],
    });
    let count = if target.is_some() { SAMPLES } else { 1 }; // the shadow map has no picture
    let targets = [target];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vertex),
            buffers: vertices,
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: if targets[0].is_some() { &targets } else { &[] },
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(depth_stencil),
        multisample: wgpu::MultisampleState {
            count,
            ..Default::default()
        },
        multiview: None,
        cache: None,
    })
}

/// The state of a pass that only tests the depth.
fn depth_tested(format: wgpu::TextureFormat) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format,
        depth_write_enabled: false,
        depth_compare: wgpu::CompareFunction::GreaterEqual,
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState::default(),
    }
}

/// A stencil that every fragment passes, or only a marked one, and what it leaves behind.
fn stencil(
    compare: wgpu::CompareFunction,
    pass_op: wgpu::StencilOperation,
) -> wgpu::StencilFaceState {
    wgpu::StencilFaceState {
        compare,
        pass_op,
        ..wgpu::StencilFaceState::IGNORE
    }
}

impl Pipelines {
    pub fn new(device: &wgpu::Device, layouts: &Layouts, format: wgpu::TextureFormat) -> Pipelines {
        use wgpu::{BlendState, CompareFunction, StencilOperation};

        let shader = |label, source: &'static str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        };
        let basic = shader("basic", include_str!("../../shaders/basic.wgsl"));
        let shadow = shader("shadow", include_str!("../../shaders/shadow.wgsl"));
        let edge = shader("edge", include_str!("../../shaders/edge.wgsl"));
        let cap = shader("cap", include_str!("../../shaders/cap.wgsl"));

        const MESH: [wgpu::VertexAttribute; 2] =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
        let mesh = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &MESH,
        };
        let positions = wgpu::VertexBufferLayout {
            attributes: &MESH[..1],
            ..mesh.clone()
        };
        const SEGMENT: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Float32x3];
        let segments = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Segment>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &SEGMENT,
        };
        let color = |blend, write_mask| {
            Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask,
            })
        };
        let all = wgpu::ColorWrites::ALL;
        let frame = [&layouts.frame];
        let lit = [&layouts.frame, &layouts.draw, &layouts.shadow];

        let shadow_depth = wgpu::DepthStencilState {
            depth_write_enabled: true,
            depth_compare: CompareFunction::LessEqual,
            bias: wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 2.0,
                clamp: 0.0,
            },
            ..depth_tested(SHADOW_FORMAT)
        };
        let depth_tested = || depth_tested(depth_format(device));
        // The nearest face leaves 0 in the stencil when it looks at the eye and the reference (1) when it looks away.
        let marking = |pass_op| {
            let face = stencil(CompareFunction::Always, pass_op);
            wgpu::DepthStencilState {
                depth_write_enabled: true,
                stencil: wgpu::StencilState {
                    front: face,
                    back: face,
                    read_mask: 0xff,
                    write_mask: 0xff,
                },
                ..depth_tested()
            }
        };
        let solid = wgpu::DepthStencilState {
            depth_write_enabled: true,
            ..depth_tested()
        };
        let front_faces = marking(StencilOperation::Zero);
        // Without floating point the nudge is less than a step of the depth.
        let steps = match depth_format(device) {
            wgpu::TextureFormat::Depth32FloatStencil8 => 0,
            _ => 2,
        };
        let raised = |slope_scale| wgpu::DepthBiasState {
            constant: steps,
            slope_scale,
            clamp: 0.0,
        };
        let back_faces = wgpu::DepthStencilState {
            bias: raised(BACK_SLOPE),
            ..marking(StencilOperation::Replace)
        };
        let edges = wgpu::DepthStencilState {
            bias: raised(EDGE_SLOPE),
            ..depth_tested()
        };
        let marked = stencil(CompareFunction::Equal, StencilOperation::Keep);
        let capping = wgpu::DepthStencilState {
            depth_write_enabled: true,
            stencil: wgpu::StencilState {
                front: marked,
                back: marked,
                read_mask: 0xff,
                write_mask: 0,
            },
            ..depth_tested()
        };
        // Nothing is culled but in the transparent pass: the project's guide wants every face from every side.
        let opaque = color(BlendState::REPLACE, all);
        let clear = color(BlendState::ALPHA_BLENDING, all);
        let no_color = color(BlendState::REPLACE, wgpu::ColorWrites::empty());
        let (front, back) = (Some(wgpu::Face::Front), Some(wgpu::Face::Back));
        let lit_mesh = |label, vertex, target, cull, depth| {
            build(
                device,
                label,
                (&basic, vertex),
                &lit,
                std::slice::from_ref(&mesh),
                target,
                cull,
                depth,
            )
        };
        Pipelines {
            shadow: build(
                device,
                "shadow",
                (&shadow, "vs_main"),
                &frame,
                &[positions],
                None,
                None,
                shadow_depth,
            ),
            opaque: lit_mesh("opaque", "vs_main", opaque.clone(), None, solid),
            section: [
                lit_mesh(
                    "section, front faces",
                    "vs_main",
                    opaque.clone(),
                    back,
                    front_faces,
                ),
                lit_mesh(
                    "section, back faces",
                    "vs_back",
                    opaque.clone(),
                    front,
                    back_faces,
                ),
            ],
            cap: build(
                device,
                "cap",
                (&cap, "vs_main"),
                &frame,
                &[],
                no_color,
                None,
                capping,
            ),
            edge: build(
                device,
                "edge",
                (&edge, "vs_main"),
                &frame,
                &[segments],
                opaque,
                None,
                edges,
            ),
            transparent: lit_mesh("transparent", "vs_main", clear, back, depth_tested()),
        }
    }
}
