use std::f64::consts::{FRAC_PI_2, PI};

use glam::{DMat4, DVec3, DVec4, Mat4, Vec2, Vec3};
use sim_core::AstroNodeId;

use crate::picking::Ray64;

/// Default minimum pixel spacing between progressive `2.0 px` surface nodes.
pub const DEFAULT_MIN_SPACING_PX: f32 = 4.0;

/// Maximum orbital camera distance in km (~80 AU, covering the full Solar System).
pub const MAX_CAMERA_DISTANCE_KM: f64 = 1.2e10;

/// Maximum pitch magnitude in radians (~89 deg) to keep `+Z` ecliptic north well-defined.
const MAX_PITCH_RAD: f64 = FRAC_PI_2 - 0.0175;

/// Orthonormal right-handed basis for the camera in J2000 Ecliptic (`+Z` North).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraBasis {
    pub forward: DVec3,
    pub right: DVec3,
    pub up: DVec3,
}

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
    /// Creates an orbital camera focused on `focus_body` at `distance_km`.
    pub fn for_body(focus_body: AstroNodeId, distance_km: f64) -> Self {
        Self {
            focus_body,
            focus_pos_km: DVec3::ZERO,
            distance_km: distance_km.clamp(1.0, MAX_CAMERA_DISTANCE_KM),
            yaw_rad: 0.45,
            pitch_rad: 0.38,
            fov_y_rad: 45.0_f32.to_radians(),
        }
    }

    /// Computes a comfortable initial framing distance for a body of `radius_km`.
    pub fn default_distance_for_radius(radius_km: f64) -> f64 {
        (radius_km.max(1.0) * 4.2).clamp(28.0, MAX_CAMERA_DISTANCE_KM)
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

    /// Computes the right-handed orthonormal camera basis with `+Z` ecliptic north as world up.
    pub fn basis(&self) -> CameraBasis {
        let cos_pitch = self.pitch_rad.cos();
        let radial = DVec3::new(
            cos_pitch * self.yaw_rad.cos(),
            cos_pitch * self.yaw_rad.sin(),
            self.pitch_rad.sin(),
        )
        .normalize();
        let forward = -radial;
        let right = forward.cross(DVec3::Z).normalize_or_zero();
        let right = if right.length_squared() > 1.0e-12 {
            right
        } else {
            DVec3::X
        };
        let up = right.cross(forward).normalize();
        CameraBasis { forward, right, up }
    }

    /// Computes a dynamic scale-clamped near clip plane (in km) for infinite reverse-Z depth.
    pub fn near_plane_km(&self, focus_radius_km: f64) -> f64 {
        let surface_clearance = (self.distance_km - focus_radius_km.max(0.0)).max(1.0);
        let scaled = (surface_clearance * 0.01).min(self.distance_km * 1.0e-3);
        scaled.clamp(0.25, 1.0e5)
    }

    /// Builds the `f32` RTE Reverse-Z infinite perspective view-projection matrix (`wgpu` NDC `z in [0, 1]`).
    ///
    /// Closer fragments yield larger NDC depth (`1.0` at `near_plane_km`, `0.0` at infinity).
    pub fn view_proj_rte(&self, viewport_px: Vec2, focus_radius_km: f64) -> Mat4 {
        let width = f64::from(viewport_px.x.max(1.0));
        let height = f64::from(viewport_px.y.max(1.0));
        let aspect = width / height;
        let near_km = self.near_plane_km(focus_radius_km);
        let f = 1.0 / (f64::from(self.fov_y_rad) * 0.5).tan();

        let basis = self.basis();
        let view_rte = DMat4::from_cols(
            DVec4::new(basis.right.x, basis.up.x, -basis.forward.x, 0.0),
            DVec4::new(basis.right.y, basis.up.y, -basis.forward.y, 0.0),
            DVec4::new(basis.right.z, basis.up.z, -basis.forward.z, 0.0),
            DVec4::new(0.0, 0.0, 0.0, 1.0),
        );

        let proj_rev_z = DMat4::from_cols(
            DVec4::new(f / aspect, 0.0, 0.0, 0.0),
            DVec4::new(0.0, f, 0.0, 0.0),
            DVec4::new(0.0, 0.0, 0.0, -1.0),
            DVec4::new(0.0, 0.0, near_km, 0.0),
        );

        let vp = proj_rev_z * view_rte;
        Mat4::from_cols(
            vp.x_axis.as_vec4(),
            vp.y_axis.as_vec4(),
            vp.z_axis.as_vec4(),
            vp.w_axis.as_vec4(),
        )
    }

    /// Smoothly orbits the camera around `focus_pos_km` from pointer pixel deltas.
    pub fn orbit(&mut self, delta_px: Vec2) {
        const RADIANS_PER_PIXEL: f64 = 0.0055;
        self.yaw_rad = (self.yaw_rad - f64::from(delta_px.x) * RADIANS_PER_PIXEL)
            .rem_euclid(std::f64::consts::TAU);
        self.pitch_rad = (self.pitch_rad + f64::from(delta_px.y) * RADIANS_PER_PIXEL)
            .clamp(-MAX_PITCH_RAD, MAX_PITCH_RAD);
    }

    /// Applies logarithmic scroll zoom spanning planetary surface clearance to full Solar System scale.
    pub fn zoom_log(&mut self, scroll_steps: f32, focus_radius_km: f64) {
        const LOG_ZOOM_RATE: f64 = 0.14;
        if !scroll_steps.is_finite() || scroll_steps == 0.0 {
            return;
        }
        let min_dist = (focus_radius_km.max(1.0) * 1.18).max(5.0);
        let factor = (-f64::from(scroll_steps) * LOG_ZOOM_RATE).exp();
        self.distance_km = (self.distance_km * factor).clamp(min_dist, MAX_CAMERA_DISTANCE_KM);
    }

    /// Generates an exact `f64` world-space picking ray for top-left-origin pixel coordinates `cursor_px`.
    pub fn screen_to_ray64(&self, cursor_px: Vec2, viewport_px: Vec2) -> Ray64 {
        let width = f64::from(viewport_px.x.max(1.0));
        let height = f64::from(viewport_px.y.max(1.0));
        let aspect = width / height;
        let tan_half_fov = (f64::from(self.fov_y_rad) * 0.5).tan();

        let ndc_x = (f64::from(cursor_px.x) / width) * 2.0 - 1.0;
        let ndc_y = 1.0 - (f64::from(cursor_px.y) / height) * 2.0;

        let basis = self.basis();
        let dir = (basis.forward
            + basis.right * (ndc_x * tan_half_fov * aspect)
            + basis.up * (ndc_y * tan_half_fov))
            .normalize();

        Ray64 {
            origin_km: self.eye_pos_km(),
            dir,
        }
    }

    /// Projects a world-space `f64` position into top-left-origin screen pixel coordinates.
    ///
    /// Returns `None` if the point lies on or behind the camera plane.
    pub fn project_world_to_screen_px(
        &self,
        world_pos_km: DVec3,
        viewport_px: Vec2,
    ) -> Option<Vec2> {
        let width = f64::from(viewport_px.x.max(1.0));
        let height = f64::from(viewport_px.y.max(1.0));
        let aspect = width / height;
        let tan_half_fov = (f64::from(self.fov_y_rad) * 0.5).tan();

        let rel = world_pos_km - self.eye_pos_km();
        let basis = self.basis();
        let depth = rel.dot(basis.forward);
        if depth <= 0.0 {
            return None;
        }

        let ndc_x = rel.dot(basis.right) / (depth * tan_half_fov * aspect);
        let ndc_y = rel.dot(basis.up) / (depth * tan_half_fov);
        if !ndc_x.is_finite() || !ndc_y.is_finite() {
            return None;
        }

        let px_x = (ndc_x * 0.5 + 0.5) * width;
        let px_y = (0.5 - ndc_y * 0.5) * height;
        Some(Vec2::new(px_x as f32, px_y as f32))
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

    desired.min(f64::from(total_nodes)) as u32
}

#[cfg(test)]
#[path = "camera_tests.rs"]
mod tests;
