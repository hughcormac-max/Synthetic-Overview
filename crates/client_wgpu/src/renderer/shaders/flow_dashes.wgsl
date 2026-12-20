struct CameraUniform {
    view_proj: mat4x4<f32>,
    viewport_px: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

struct DashInstance {
    @location(0) anchor_rte: vec3<f32>,
    @location(1) width_px: f32,
    @location(2) tip_offset_rte: vec3<f32>,
    @location(3) min_length_px: f32,
    @location(4) normal_world: vec3<f32>,
    @location(5) perp_offset_px: f32,
    @location(6) color_rgba: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_uv: vec2<f32>,
    @location(1) len_px: f32,
    @location(2) half_w_px: f32,
    @location(3) color: vec4<f32>,
};

// Returns (s in [0, 1] along dash, t in [-1, 1] across width).
fn dash_corner(vid: u32) -> vec2<f32> {
    switch vid {
        case 0u: { return vec2<f32>(0.0, -1.0); }
        case 1u: { return vec2<f32>(1.0, -1.0); }
        case 2u: { return vec2<f32>(1.0, 1.0); }
        case 3u: { return vec2<f32>(0.0, -1.0); }
        case 4u: { return vec2<f32>(1.0, 1.0); }
        default: { return vec2<f32>(0.0, 1.0); }
    }
}

fn culled_output() -> VertexOutput {
    var out: VertexOutput;
    out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    out.local_uv = vec2<f32>(0.0, 0.0);
    out.len_px = 0.0;
    out.half_w_px = 0.0;
    out.color = vec4<f32>(0.0);
    return out;
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, inst: DashInstance) -> VertexOutput {
    // Horizon culling in 3D; skipped for AEQD Radar dashes (normal_world = 0).
    let has_normal = length(inst.normal_world) >= 0.5;
    if (has_normal && dot(inst.normal_world, -inst.anchor_rte) < 0.0) {
        return culled_output();
    }

    let clip_a = camera.view_proj * vec4<f32>(inst.anchor_rte, 1.0);
    let clip_b = camera.view_proj * vec4<f32>(inst.anchor_rte + inst.tip_offset_rte, 1.0);
    if (clip_a.w <= 0.0 || clip_b.w <= 0.0) {
        return culled_output();
    }

    let ndc_a = clip_a.xy / clip_a.w;
    let ndc_b = clip_b.xy / clip_b.w;
    let vp = max(camera.viewport_px, vec2<f32>(1.0, 1.0));
    let delta_px = (ndc_b - ndc_a) * 0.5 * vp;
    let raw_len = length(delta_px);
    if (raw_len < 1.0e-4) {
        return culled_output();
    }

    let axis = delta_px / raw_len;
    let perp = vec2<f32>(-axis.y, axis.x);
    let view_cos = select(
        1.0,
        clamp(dot(normalize(inst.normal_world), normalize(-inst.anchor_rte)), 0.25, 1.0),
        has_normal,
    );
    let len_px = max(raw_len, inst.min_length_px * view_cos);
    let half_w = max(inst.width_px * 0.5, 0.5);

    let corner = dash_corner(vid);
    let u = mix(-1.0, len_px + 1.0, corner.x);
    let v = corner.y * (half_w + 1.0);
    let offset_px = axis * u + perp * (inst.perp_offset_px + v);
    let offset_ndc = (offset_px * 2.0) / vp;

    let along_t = clamp(u / max(len_px, 1.0), 0.0, 1.0);
    let z_a = clip_a.z / clip_a.w;
    let z_b = clip_b.z / clip_b.w;
    let z_ndc = mix(z_a, z_b, along_t);

    var out: VertexOutput;
    out.clip_pos = vec4<f32>((ndc_a + offset_ndc) * clip_a.w, z_ndc * clip_a.w, clip_a.w);
    out.local_uv = vec2<f32>(u, v);
    out.len_px = len_px;
    out.half_w_px = half_w;
    out.color = inst.color_rgba;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let dx = max(-in.local_uv.x, in.local_uv.x - in.len_px);
    let dy = abs(in.local_uv.y) - in.half_w_px;
    let cov = (1.0 - smoothstep(-0.55, 0.55, dx)) * (1.0 - smoothstep(-0.55, 0.55, dy));
    let alpha = cov * in.color.a;
    if (alpha < 0.01) {
        discard;
    }
    return vec4<f32>(in.color.rgb, alpha);
}
