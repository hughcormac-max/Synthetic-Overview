struct CameraUniform {
    view_proj: mat4x4<f32>,
    viewport_px: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

struct PointInstance {
    @location(0) pos_rte: vec3<f32>,
    @location(1) size_px: f32,
    @location(2) normal_world: vec3<f32>,
    @location(3) node_id: u32,
    @location(4) color_rgba: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_px: vec2<f32>,
    @location(1) radius_px: f32,
    @location(2) color: vec4<f32>,
};

fn quad_corner(vid: u32) -> vec2<f32> {
    switch vid {
        case 0u: { return vec2<f32>(-1.0, -1.0); }
        case 1u: { return vec2<f32>(1.0, -1.0); }
        case 2u: { return vec2<f32>(1.0, 1.0); }
        case 3u: { return vec2<f32>(-1.0, -1.0); }
        case 4u: { return vec2<f32>(1.0, 1.0); }
        default: { return vec2<f32>(-1.0, 1.0); }
    }
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, inst: PointInstance) -> VertexOutput {
    var out: VertexOutput;

    // SurfaceNode horizon culling: skip only for unculled orbit/grid/drop dots (normal_len < 0.5).
    if (length(inst.normal_world) >= 0.5) {
        if (dot(inst.normal_world, -inst.pos_rte) < 0.0) {
            out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
            out.local_px = vec2<f32>(0.0, 0.0);
            out.radius_px = 0.0;
            out.color = vec4<f32>(0.0);
            return out;
        }
    }

    let clip_center = camera.view_proj * vec4<f32>(inst.pos_rte, 1.0);
    if (clip_center.w <= 0.0) {
        out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.local_px = vec2<f32>(0.0, 0.0);
        out.radius_px = 0.0;
        out.color = vec4<f32>(0.0);
        return out;
    }

    let corner = quad_corner(vid);
    let radius_px = max(inst.size_px * 0.5, 0.65);
    let half_extent_px = radius_px + 1.0;
    let vp = max(camera.viewport_px, vec2<f32>(1.0, 1.0));
    let offset_ndc = (corner * half_extent_px * 2.0) / vp;

    out.clip_pos = vec4<f32>(
        clip_center.xy + offset_ndc * clip_center.w,
        clip_center.z,
        clip_center.w,
    );
    out.local_px = corner * half_extent_px;
    out.radius_px = radius_px;
    out.color = inst.color_rgba;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let dist = length(in.local_px);
    let edge = 1.0 - smoothstep(in.radius_px - 0.65, in.radius_px + 0.65, dist);
    let alpha = edge * in.color.a;
    if (alpha < 0.01) {
        discard;
    }
    return vec4<f32>(in.color.rgb, alpha);
}
