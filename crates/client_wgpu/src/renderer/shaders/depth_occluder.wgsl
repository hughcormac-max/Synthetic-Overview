struct CameraUniform {
    view_proj: mat4x4<f32>,
    viewport_px: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

struct VertexInput {
    @location(0) unit_pos: vec3<f32>,
};

struct OccluderInstance {
    @location(1) center_rte: vec3<f32>,
    @location(2) radius_km: f32,
};

@vertex
fn vs_main(vert: VertexInput, inst: OccluderInstance) -> @builtin(position) vec4<f32> {
    // Slightly inset the invisible depth sphere so surface nodes at exact radius never z-fight.
    let pos_rte = inst.center_rte + vert.unit_pos * (inst.radius_km * 0.996);
    return camera.view_proj * vec4<f32>(pos_rte, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}
