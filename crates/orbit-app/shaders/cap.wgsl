// The caps of a section (11.2): the section plane itself, drawn into the depth buffer only, and only where the opaque pass
// has left a back face showing. The cap then covers the edges inside the solid as the cut face would.

struct Frame {
    view_proj: mat4x4<f32>,
    light_view_proj: mat4x4<f32>,
    sun: vec4<f32>,
    section: vec4<f32>,
    edge_color: vec4<f32>,
    viewport: vec4<f32>,
    options: vec4<f32>,     // z: the radius of the scene about its origin
};

@group(0) @binding(0) var<uniform> frame: Frame;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0),
        vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
    );
    let corner = corners[index] * frame.options.z;
    let n = frame.section.xyz;
    var other = vec3<f32>(0.0, 0.0, 1.0);
    if abs(n.z) > 0.7 {
        other = vec3<f32>(1.0, 0.0, 0.0);
    }
    let u = normalize(cross(n, other));
    let v = cross(n, u);
    let position = n * frame.section.w + u * corner.x + v * corner.y;
    return frame.view_proj * vec4<f32>(position, 1.0);
}

@fragment
fn fs_main() {}
