use std::f64::consts::PI;

use glam::{DVec3, Vec3};
use sim_core::AstroNodeId;

/// Double-precision orbital focus camera supporting Relative-To-Eye (RTE) `f64 -> f32` rendering.
#[derive(Debug, Clone)]
pub struct RteCamera {
    pub focus_body: AstroNodeId,
    pub focus_pos_km: DVec3,
    pub distance_km: f64,
    pub yaw_rad: f64,
    pub pitch_rad: f64,
    pub fov_y_rad: f32,
}

impl RteCamera {
    pub fn for_body(focus_body: AstroNodeId, distance_km: f64) -> Self {
        Self {
            focus_body,
            focus_pos_km: DVec3::ZERO,
            distance_km: distance_km.max(1.0),
            yaw_rad: 0.0,
            pitch_rad: 0.35,
            fov_y_rad: 45.0_f32.to_radians(),
        }
    }

    /// Computes camera world position in `f64` km (`+Z` North).
    pub fn eye_pos_km(&self) -> DVec3 {
        let cos_pitch = self.pitch_rad.cos();
        let offset = DVec3::new(
            self.distance_km * cos_pitch * self.yaw_rad.cos(),
            self.distance_km * cos_pitch * self.yaw_rad.sin(),
            self.distance_km * self.pitch_rad.sin(),
        );
        self.focus_pos_km + offset
    }

    /// Converts a world `f64` coordinate into camera-relative `f32` space (RTE).
    pub fn world_to_rte(&self, world_pos_km: DVec3) -> Vec3 {
        (world_pos_km - self.eye_pos_km()).as_vec3()
    }
}

/// Computes how many progressive `SurfaceNode` points (`0..=total_nodes`) to render for a body
/// based on its projected screen radius and minimum comfortable dot spacing (`min_spacing_px`).
///
/// Returns `0` when the body collapses below `4 px` radius or `< 4` visible points so only
/// the 1 central `AstroNode` SDF beacon remains.
pub fn compute_surface_lod_count(
    radius_km: f64,
    distance_km: f64,
    viewport_height_px: f32,
    fov_y_rad: f32,
    min_spacing_px: f32,
    total_nodes: u32,
) -> u32 {
    if radius_km <= 0.0
        || distance_km <= radius_km
        || viewport_height_px <= 0.0
        || min_spacing_px <= 0.0
        || total_nodes == 0
    {
        return 0;
    }

    let half_tan = f64::from((fov_y_rad * 0.5).tan());
    let r_px = (radius_km / distance_km) * (f64::from(viewport_height_px) / (2.0 * half_tan));
    if r_px < 4.0 {
        return 0;
    }

    let ratio = r_px / f64::from(min_spacing_px);
    let desired = (2.0 * PI * ratio * ratio).floor();
    if desired < 4.0 {
        return 0;
    }

    (desired as u32).min(total_nodes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lod_collapses_smoothly_to_zero_at_interplanetary_distance() {
        let near = compute_surface_lod_count(6_371.0, 18_000.0, 1080.0, 45.0_f32.to_radians(), 6.0, 8_000);
        let mid = compute_surface_lod_count(6_371.0, 120_000.0, 1080.0, 45.0_f32.to_radians(), 6.0, 8_000);
        let far = compute_surface_lod_count(6_371.0, 50_000_000.0, 1080.0, 45.0_f32.to_radians(), 6.0, 8_000);

        assert_eq!(near, 8_000);
        assert!(mid > 0 && mid < near);
        assert_eq!(far, 0);
    }
}
