// The edge pass (11.2): each instance is one line segment, drawn as a strip of constant width on the screen, folded along
// its middle so that each half lies in the face beside it.

struct Frame {
    view_proj: mat4x4<f32>,
    light_view_proj: mat4x4<f32>,
    sun: vec4<f32>,
    section: vec4<f32>,
    edge_color: vec4<f32>,
    viewport: vec4<f32>,    // width, height, edge width in pixels, what moves an edge a little nearer
    options: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;

struct VertexOutput {
    @builtin(position) clip: vec4<f32>,
    @location(0) position: vec3<f32>,
};

fn projected(p: vec3<f32>) -> vec4<f32> {
    return frame.view_proj * vec4<f32>(p, 1.0);
}

// The line on the screen, in pixels: its unit direction, its length and the depth it gains per pixel along it.
struct Line {
    at: vec4<f32>,          // a point of it, as a clip position
    dir: vec2<f32>,
    side: vec2<f32>,        // to the left of dir
    len: f32,
    slope: f32,
};

// The depth that the face beside the line gains, `out` pixels from the line to the side `s` (1 or -1): `way` leads across
// the face. No less than `least` when the face is on the other side.
fn gain(line: Line, way: vec3<f32>, s: f32, out: f32, least: f32) -> f32 {
    let d = frame.view_proj * vec4<f32>(way, 0.0);
    let ndc = (d.xyz - line.at.xyz / line.at.w * d.w) / line.at.w;
    let pixels = ndc.xy * frame.viewport.xy * 0.5;
    let across = dot(pixels, line.side) * s;
    if across <= 1e-6 {
        return least;
    }
    // Not past the end of the face or of the line, which seen edge on or end on would be far off, or before the eye.
    let share = min(out / across, 1.0);
    let back = clamp(dot(pixels, line.dir) * share, -line.len, line.len);
    return max(least, ndc.z * share - line.slope * back);
}

@vertex
fn vs_main(
    @builtin(vertex_index) index: u32,
    @location(0) start: vec3<f32>,
    @location(1) end: vec3<f32>,
    @location(2) way0: vec3<f32>,
    @location(3) way1: vec3<f32>,
) -> VertexOutput {
    // Two triangles for each side of the line, over the corners (0, 0), (1, 0), (0, 1), (1, 1): which end, and whether on
    // the line or half its width away.
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let corner = corners[index % 6u];
    let s = select(-1.0, 1.0, index >= 6u);

    var a = projected(start);
    var b = projected(end);
    var pa = start;
    var pb = end;
    // Clipped to the near plane (z = w) by hand: an end behind the eye has no place on the screen.
    let ina = a.w - a.z;
    let inb = b.w - b.z;
    if ina < 0.0 && inb < 0.0 {
        return VertexOutput(vec4<f32>(0.0, 0.0, -1.0, 1.0), start);
    }
    if ina < 0.0 {
        let t = ina / (ina - inb);
        a = mix(a, b, t);
        pa = mix(pa, pb, t);
    } else if inb < 0.0 {
        let t = inb / (inb - ina);
        b = mix(b, a, t);
        pb = mix(pb, pa, t);
    }

    let size = frame.viewport.xy;
    let along = (b.xy / b.w - a.xy / a.w) * size * 0.5;
    let len = length(along);
    var line = Line(a, vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0), len, 0.0);
    if len > 1e-6 {
        line.dir = along / len;
        line.side = vec2<f32>(-line.dir.y, line.dir.x);
        line.slope = (b.z / b.w - a.z / a.w) / len;
    }
    var position = pa;
    if corner.x > 0.5 {
        line.at = b;
        position = pb;
    }
    // Half the width to each side, and as much past the end, so that segments join without a notch.
    let half_width = frame.viewport.z * 0.5;
    let past = (corner.x * 2.0 - 1.0) * min(half_width, len);
    let offset = (line.side * s * corner.y + line.dir * (corner.x * 2.0 - 1.0)) * half_width;
    let at = line.at;
    // Of two faces on one side the nearer one is seen; where there is none, the line stands before what is behind it.
    let none = -1e9;
    var rise = max(gain(line, way0, s, half_width, none), gain(line, way1, s, half_width, none));
    if rise == none {
        rise = 0.0;
    }
    let depth = at.z / at.w + past * line.slope + rise * corner.y + frame.viewport.w / at.w;
    let clip = vec4<f32>(at.xy + offset * 2.0 / size * at.w, clamp(depth, 0.0, 1.0) * at.w, at.w);
    return VertexOutput(clip, position);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    if frame.options.x > 0.5 && dot(frame.section.xyz, in.position) > frame.section.w + 1e-4 {
        discard;
    }
    return frame.edge_color;
}
