// The shadow pass (11.2): depth only, seen from the sun, with the same section discard as the colour passes.

struct Frame {
    view_proj: mat4x4<f32>,
    light_view_proj: mat4x4<f32>,
    sun: vec4<f32>,
    section: vec4<f32>,
    edge_color: vec4<f32>,
    viewport: vec4<f32>,
    options: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;

struct VertexOutput {
    @builtin(position) clip: vec4<f32>,
    @location(0) position: vec3<f32>,
};

@vertex
fn vs_main(@location(0) position: vec3<f32>) -> VertexOutput {
    return VertexOutput(frame.light_view_proj * vec4<f32>(position, 1.0), position);
}

@fragment
fn fs_main(in: VertexOutput) {
    if frame.options.x > 0.5 && dot(frame.section.xyz, in.position) > frame.section.w {
        discard;
    }
}
