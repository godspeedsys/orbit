// The opaque and the transparent pass (11.2). Positions are relative to the scene's origin; colours are linear.

struct Frame {
    view_proj: mat4x4<f32>,
    light_view_proj: mat4x4<f32>,
    sun: vec4<f32>,         // xyz: unit direction to the sun; w: 1 when the shadow map is drawn
    section: vec4<f32>,     // n·x <= d is kept
    edge_color: vec4<f32>,
    viewport: vec4<f32>,    // width, height, edge width in pixels, see edge.wgsl
    // x: 1 when there is a section; y: the size of a shadow texel in metres; z: see cap.wgsl; w: what moves the back faces
    // of a section a little nearer
    options: vec4<f32>,
};
struct Draw {
    color: vec4<f32>,
    cut_color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var<uniform> draw: Draw;
@group(2) @binding(0) var shadow_map: texture_depth_2d;
@group(2) @binding(1) var shadow_sampler: sampler_comparison;

struct VertexOutput {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) position: vec3<f32>,
};

fn projected(position: vec3<f32>, normal: vec3<f32>) -> VertexOutput {
    var out: VertexOutput;
    out.clip = frame.view_proj * vec4<f32>(position, 1.0);
    out.normal = normal;
    out.position = position;
    return out;
}

@vertex
fn vs_main(@location(0) position: vec3<f32>, @location(1) normal: vec3<f32>) -> VertexOutput {
    return projected(position, normal);
}

// A back face wins over a front face in the same plane: two solids that touch have such a pair, and a cut can expose it.
@vertex
fn vs_back(@location(0) position: vec3<f32>, @location(1) normal: vec3<f32>) -> VertexOutput {
    var out = projected(position, normal);
    out.clip.z += frame.options.w;
    return out;
}

fn sunlight(position: vec3<f32>, normal: vec3<f32>) -> f32 {
    let facing = max(dot(normal, frame.sun.xyz), 0.0);
    if frame.sun.w < 0.5 || facing <= 0.0 {
        return facing;
    }
    // Looked up a little off the surface, so that it does not shade itself.
    let p = frame.light_view_proj * vec4<f32>(position + normal * frame.options.y * 1.5, 1.0);
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    let texel = 1.0 / vec2<f32>(textureDimensions(shadow_map));
    var lit = 0.0;
    for (var i = -1; i <= 1; i++) {
        for (var j = -1; j <= 1; j++) {
            let at = uv + vec2<f32>(f32(i), f32(j)) * texel;
            lit += textureSampleCompareLevel(shadow_map, shadow_sampler, at, p.z);
        }
    }
    return facing * lit / 9.0;
}

fn shade(position: vec3<f32>, normal: vec3<f32>) -> vec4<f32> {
    let n = normalize(normal);
    let sky = mix(0.30, 0.45, n.z * 0.5 + 0.5);
    // A weak light from behind the sun's back, so the shaded sides do not merge.
    let fill = 0.12 * max(dot(n, normalize(vec3<f32>(-0.4, 0.6, 0.3))), 0.0);
    let light = sky + fill + 0.62 * sunlight(position, n);
    return vec4<f32>(draw.color.rgb * light, draw.color.a);
}

@fragment
fn fs_main(in: VertexOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if frame.options.x > 0.5 {
        if dot(frame.section.xyz, in.position) > frame.section.w {
            discard;
        }
        // A back face seen through the cut reads as its cap, because every solid is closed.
        if !front {
            return vec4<f32>(draw.cut_color.rgb, 1.0);
        }
    }
    return shade(in.position, in.normal);
}
