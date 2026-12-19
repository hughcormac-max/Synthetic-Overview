struct CameraUniform {
    view_proj: mat4x4<f32>,
    viewport_px: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

struct IconInstance {
    @location(0) pos_rte: vec3<f32>,
    @location(1) size_px: f32,
    @location(2) color_rgba: vec4<f32>,
    @location(3) kind: u32,
    @location(4) flags: u32,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_px: vec2<f32>,
    @location(1) half_size_px: f32,
    @location(2) color: vec4<f32>,
    @location(3) @interpolate(flat) kind: u32,
    @location(4) @interpolate(flat) flags: u32,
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

fn sd_box(p: vec2<f32>, b: vec2<f32>) -> f32 {
    let q = abs(p) - b;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0);
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1.0e-5), 0.0, 1.0);
    return length(pa - ba * h);
}

fn sd_corner_brackets(p: vec2<f32>, half_box: f32, arm_len: f32) -> f32 {
    let q = abs(p);
    let corner = vec2<f32>(half_box, half_box);
    let h_seg = sd_segment(q, corner, vec2<f32>(half_box - arm_len, half_box));
    let v_seg = sd_segment(q, corner, vec2<f32>(half_box, half_box - arm_len));
    return min(h_seg, v_seg);
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, inst: IconInstance) -> VertexOutput {
    var out: VertexOutput;
    let clip_center = camera.view_proj * vec4<f32>(inst.pos_rte, 1.0);
    if (clip_center.w <= 0.0) {
        out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.local_px = vec2<f32>(0.0);
        out.half_size_px = 0.0;
        out.color = vec4<f32>(0.0);
        out.kind = inst.kind;
        out.flags = inst.flags;
        return out;
    }

    let corner = quad_corner(vid);
    let half_size = max(inst.size_px * 0.5, 4.0);
    let extent = half_size + 1.5;
    let vp = max(camera.viewport_px, vec2<f32>(1.0, 1.0));
    let offset_ndc = (corner * extent * 2.0) / vp;

    out.clip_pos = vec4<f32>(
        clip_center.xy + offset_ndc * clip_center.w,
        clip_center.z,
        clip_center.w,
    );
    out.local_px = corner * extent;
    out.half_size_px = half_size;
    out.color = inst.color_rgba;
    out.kind = inst.kind;
    out.flags = inst.flags;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = in.local_px;
    let r = in.half_size_px;
    let focused = (in.flags & 1u) != 0u;
    let stroke = select(0.65, 0.85, focused);
    var coverage = 0.0;

    if (in.kind == 0u) {
        // Star beacon: crisp circle ring + 4 cardinal ticks + center pip.
        let ring = abs(length(p) - r * 0.58);
        let q = abs(p);
        let tick_x = sd_segment(q, vec2<f32>(r * 0.42, 0.0), vec2<f32>(r * 0.94, 0.0));
        let tick_y = sd_segment(q, vec2<f32>(0.0, r * 0.42), vec2<f32>(0.0, r * 0.94));
        let pip = length(p) - 1.5;
        let line_d = min(ring, min(tick_x, tick_y));
        let line_cov = 1.0 - smoothstep(stroke - 0.5, stroke + 0.55, line_d);
        let pip_cov = 1.0 - smoothstep(-0.5, 0.65, pip);
        coverage = max(line_cov, pip_cov);
    } else if (in.kind == 1u) {
        // Planet beacon: tactical hollow diamond + center pip.
        let diamond = abs((abs(p.x) + abs(p.y)) * 0.70710678 - r * 0.56);
        let pip = length(p) - 1.15;
        let line_cov = 1.0 - smoothstep(stroke - 0.5, stroke + 0.55, diamond);
        let pip_cov = 1.0 - smoothstep(-0.5, 0.65, pip);
        coverage = max(line_cov, pip_cov);
    } else if (in.kind == 2u) {
        // Moon beacon: minimal hollow circle.
        let ring = abs(length(p) - r * 0.54);
        coverage = 1.0 - smoothstep(stroke - 0.5, stroke + 0.55, ring);
    } else if (in.kind == 3u) {
        // Hover reticle: open 4-corner brackets.
        let brackets = sd_corner_brackets(p, r * 0.80, r * 0.34);
        coverage = 1.0 - smoothstep(stroke - 0.5, stroke + 0.55, brackets);
    } else if (in.kind == 4u) {
        // Selected target bracket: crisp corner brackets + outer cardinal ticks + center square pip.
        let brackets = sd_corner_brackets(p, r * 0.84, r * 0.36);
        let q = abs(p);
        let tick_x = sd_segment(q, vec2<f32>(r * 0.86, 0.0), vec2<f32>(r * 1.0, 0.0));
        let tick_y = sd_segment(q, vec2<f32>(0.0, r * 0.86), vec2<f32>(0.0, r * 1.0));
        let line_d = min(brackets, min(tick_x, tick_y));
        let line_cov = 1.0 - smoothstep(0.75 - 0.5, 0.75 + 0.55, line_d);
        let pip_cov = 1.0 - smoothstep(-0.5, 0.55, sd_box(p, vec2<f32>(1.25, 1.25)));
        coverage = max(line_cov, pip_cov * 0.75);
    } else if (in.kind == 5u) {
        // Maritime chokepoint gate: crisp octagonal gate ring + centered horizontal bar.
        let q = abs(p);
        let oct_ring = abs(max(max(q.x, q.y), (q.x + q.y) * 0.70710678) - r * 0.64);
        let gate_bar = sd_segment(p, vec2<f32>(-r * 0.36, 0.0), vec2<f32>(r * 0.36, 0.0));
        let line_d = min(oct_ring, gate_bar);
        coverage = 1.0 - smoothstep(stroke - 0.5, stroke + 0.55, line_d);
    } else {
        // Stalled cargo alert: warning diamond + inner upward chevron + alert pip.
        let diamond = abs((abs(p.x) + abs(p.y)) * 0.70710678 - r * 0.68);
        let qx = vec2<f32>(abs(p.x), p.y);
        let chevron = sd_segment(qx, vec2<f32>(0.0, r * 0.24), vec2<f32>(r * 0.30, -r * 0.12));
        let pip = length(p - vec2<f32>(0.0, -r * 0.34)) - 1.05;
        let line_d = min(diamond, chevron);
        let line_cov = 1.0 - smoothstep(stroke - 0.5, stroke + 0.55, line_d);
        let pip_cov = 1.0 - smoothstep(-0.5, 0.65, pip);
        coverage = max(line_cov, pip_cov);
    }

    let alpha = coverage * in.color.a;
    if (alpha < 0.01) {
        discard;
    }
    return vec4<f32>(in.color.rgb, alpha);
}
