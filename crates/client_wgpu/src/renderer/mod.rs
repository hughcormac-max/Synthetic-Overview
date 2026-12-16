//! GPU rendering contracts for the 2-pipeline `wgpu` core + invisible depth-only occlusion pass.
//!
//! Pipelines owned by `@client-wgpu`:
//! 1. Invisible Depth-Only Occlusion Pass (`depth_write = true, color_mask = NONE`) per `AstroNode`.
//! 2. Instanced Point / Dot-Chain Pipeline (surface nodes, orbit dot chains, ecliptic grid, drop-lines).
//! 3. Instanced SDF Icon Pipeline (central `AstroNode` beacons, selection brackets, markers).

use bytemuck::{Pod, Zeroable};

/// Camera & horizon-culling uniform block uploaded once per frame.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[allow(dead_code)]
pub struct CameraUniform {
    pub view_proj: [[f32; 4]; 4],
    pub viewport_px: [f32; 2],
    pub _pad: [f32; 2],
}

/// Per-instance GPU attributes for the Instanced Point / Dot-Chain Pipeline.
///
/// For planetary `SurfaceNode` instances, `normal_world` enables exact perspective horizon culling
/// (`dot(normal_world, -pos_rte) >= 0.0`). Set `normal_world = [0.0, 0.0, 0.0]` for unculled
/// orbital trajectory dots, ecliptic dots, and vertical drop-line dots.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[allow(dead_code)]
pub struct PointInstance {
    pub pos_rte: [f32; 3],
    pub size_px: f32,
    pub normal_world: [f32; 3],
    pub node_id: u32,
    pub color_rgba: [f32; 4],
}

/// Per-instance GPU attributes for the Instanced SDF Icon Pipeline (`AstroNode` beacons, brackets).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[allow(dead_code)]
pub struct IconInstance {
    pub pos_rte: [f32; 3],
    pub size_px: f32,
    pub color_rgba: [f32; 4],
    pub kind: u32,
    pub flags: u32,
    pub _pad: [u32; 2],
}
