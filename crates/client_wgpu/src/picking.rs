use glam::DVec3;
use sim_core::{AstroNodeId, SurfaceNodeId};

/// Result of an accurate `f64` cursor pick against the 3D scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum PickTarget {
    SurfaceNode(SurfaceNodeId),
    AstroBeacon(AstroNodeId),
}

/// Configuration for `f64` analytical ray-sphere + screen-space pixel verification picking.
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct PickConfig {
    pub pick_radius_px: f32,
    pub limb_margin_px: f32,
}

impl Default for PickConfig {
    fn default() -> Self {
        Self {
            pick_radius_px: 10.0,
            limb_margin_px: 4.0,
        }
    }
}

/// Double-precision world ray originating from the camera eye.
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct Ray64 {
    pub origin_km: DVec3,
    pub dir: DVec3,
}
