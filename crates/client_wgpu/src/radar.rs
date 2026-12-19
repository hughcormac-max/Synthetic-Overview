#![allow(dead_code)]

//! Core Azimuthal Equidistant (AEQD) projection math and state contract for Radar Mode.

use std::f64::consts::PI;

use glam::{DMat3, DQuat, DVec3, Vec2};
use sim_core::AstroNodeId;

use crate::camera::RteCamera;

/// Duration (seconds) of the 3D-to-radar unwrap morph animation.
pub const RADAR_MORPH_DURATION_SEC: f64 = 0.35;
/// Duration (seconds) of the post-drag settle animation in `SettleOnRelease` mode.
pub const RADAR_SETTLE_DURATION_SEC: f64 = 0.15;
/// Duration (seconds) of the North-up slerp alignment animation.
pub const RADAR_NORTH_SLERP_DURATION_SEC: f64 = 0.25;
/// Default radar viewport half-extent multiplier relative to disc radius (`pi * R`).
pub const RADAR_DEFAULT_EXTENT_MULTIPLIER: f64 = 1.15;
/// Maximum zoomed-out radar viewport half-extent multiplier relative to disc radius (`pi * R`).
pub const RADAR_MAX_EXTENT_MULTIPLIER: f64 = 1.25;
/// Geodesic angle (degrees) where corridor antipodal alpha fade begins.
pub const RADAR_CORRIDOR_FADE_START_DEG: f64 = 172.0;
/// Geodesic angle (degrees) where corridor antipodal alpha fade reaches zero.
pub const RADAR_CORRIDOR_FADE_END_DEG: f64 = 176.0;
/// Geodesic angle (degrees) where icon antipodal alpha fade begins.
pub const RADAR_ICON_FADE_START_DEG: f64 = 178.0;
/// Threshold above which `unwrap_t` is treated as fully unwrapped.
pub const RADAR_FULLY_UNWRAPPED_EPS: f64 = 0.999;

const LOG_ZOOM_RATE: f64 = 0.14;
const ENDPOINT_SNAP_EPS: f64 = 1.0e-9;

/// Center-node snapping behavior during and after trackball dragging.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CenterSnapMode {
    #[default]
    SettleOnRelease,
    LiveSnap,
}

/// Forward AEQD projection output in disc kilometers plus geodesic angle from center.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AeqdPoint {
    pub x_km: f64,
    pub y_km: f64,
    pub theta_rad: f64,
}

/// Direction toward geographic North in disc coordinates, or a polar-zone indicator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CompassNorth {
    Bearing { dir_x: f64, dir_y: f64 },
    Pole { is_north: bool },
}

/// Mapping between radar disc kilometers (`+x` right, `+y` up) and screen pixels (`+y` down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RadarScreenTransform {
    pub viewport_px: Vec2,
    pub center_px: Vec2,
    pub px_per_km: f64,
    pub km_per_px: f64,
    pub disc_radius_km: f64,
    pub disc_radius_px: f64,
}

impl RadarScreenTransform {
    /// Builds a screen transform from viewport size, camera distance, vertical FOV, and body radius.
    pub fn from_distance(
        viewport_px: Vec2,
        distance_km: f64,
        fov_y_rad: f32,
        body_radius_km: f64,
    ) -> Self {
        let viewport_w = viewport_px.x.max(1.0);
        let viewport_h = viewport_px.y.max(1.0);
        let safe_vp = Vec2::new(viewport_w, viewport_h);
        let tan_half_fov = safe_tan_half_fov(fov_y_rad);
        let safe_dist = if distance_km.is_finite() {
            distance_km.max(1.0e-6)
        } else {
            1.0
        };
        let px_per_km = (f64::from(viewport_h) / (2.0 * safe_dist * tan_half_fov)).max(1.0e-12);
        let km_per_px = 1.0 / px_per_km;
        let safe_radius = if body_radius_km.is_finite() {
            body_radius_km.max(0.0)
        } else {
            0.0
        };
        let disc_radius_km = PI * safe_radius;
        Self {
            viewport_px: safe_vp,
            center_px: safe_vp * 0.5,
            px_per_km,
            km_per_px,
            disc_radius_km,
            disc_radius_px: disc_radius_km * px_per_km,
        }
    }

    /// Builds a screen transform using the active `RteCamera` distance and FOV.
    pub fn from_camera(camera: &RteCamera, viewport_px: Vec2, body_radius_km: f64) -> Self {
        Self::from_distance(viewport_px, camera.distance_km, camera.fov_y_rad, body_radius_km)
    }

    /// Converts disc coordinates (`+x` right, `+y` up) to top-left-origin screen pixels.
    pub fn disc_km_to_screen_px(&self, x_km: f64, y_km: f64) -> Vec2 {
        Vec2::new(
            self.center_px.x + (x_km * self.px_per_km) as f32,
            self.center_px.y - (y_km * self.px_per_km) as f32,
        )
    }

    /// Converts top-left-origin screen pixels to disc coordinates (`+x` right, `+y` up).
    pub fn screen_px_to_disc_km(&self, px: Vec2) -> (f64, f64) {
        let x_km = f64::from(px.x - self.center_px.x) * self.km_per_px;
        let y_km = -f64::from(px.y - self.center_px.y) * self.km_per_px;
        (x_km, y_km)
    }
}

#[derive(Debug, Clone, Copy)]
struct QuatAnim {
    from: DQuat,
    to: DQuat,
    elapsed_sec: f64,
    duration_sec: f64,
}

impl QuatAnim {
    fn new(from: DQuat, to: DQuat, duration_sec: f64) -> Self {
        let from_n = from.normalize();
        let mut to_n = to.normalize();
        if from_n.dot(to_n) < 0.0 {
            to_n = -to_n;
        }
        Self {
            from: from_n,
            to: to_n,
            elapsed_sec: 0.0,
            duration_sec,
        }
    }

    fn advance(&mut self, dt_sec: f64) -> (DQuat, bool) {
        self.elapsed_sec += dt_sec;
        let t = if self.duration_sec > 0.0 {
            (self.elapsed_sec / self.duration_sec).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if t >= 1.0 - ENDPOINT_SNAP_EPS {
            return (self.to, true);
        }
        (self.from.slerp(self.to, cubic_smoothstep(t)).normalize(), false)
    }
}

/// Persistent state for Radar Mode AEQD projection, morph, drag, snap, and animations.
#[derive(Debug, Clone)]
pub struct RadarViewState {
    pub active: bool,
    pub unwrap_t: f64,
    pub body_id: AstroNodeId,
    pub body_radius_km: f64,
    pub frame_q: DQuat,
    pub center_node: Option<u32>,
    pub center_node_unit: Option<DVec3>,
    pub snap_mode: CenterSnapMode,
    pub saved_3d_distance_km: f64,
    pub view_half_extent_km: f64,
    settle_anim: Option<QuatAnim>,
    north_anim: Option<QuatAnim>,
    dragging: bool,
}

impl RadarViewState {
    /// Creates an idle radar state initialized for the given body.
    pub fn new(body_id: AstroNodeId, body_radius_km: f64) -> Self {
        let safe_radius = sanitize_radius_km(body_radius_km);
        Self {
            active: false,
            unwrap_t: 0.0,
            body_id,
            body_radius_km: safe_radius,
            frame_q: north_up_frame(DVec3::X),
            center_node: None,
            center_node_unit: None,
            snap_mode: CenterSnapMode::default(),
            saved_3d_distance_km: RteCamera::default_distance_for_radius(safe_radius),
            view_half_extent_km: default_extent_km(safe_radius),
            settle_anim: None,
            north_anim: None,
            dragging: false,
        }
    }

    /// Enters Radar Mode, saving the 3D camera distance if currently disengaged.
    pub fn enter(
        &mut self,
        body_id: AstroNodeId,
        body_radius_km: f64,
        center_node: Option<u32>,
        center_unit: DVec3,
        current_3d_distance_km: f64,
    ) {
        if !self.is_engaged() && current_3d_distance_km.is_finite() && current_3d_distance_km > 0.0
        {
            self.saved_3d_distance_km = current_3d_distance_km;
        }
        let safe_radius = sanitize_radius_km(body_radius_km);
        self.active = true;
        self.body_id = body_id;
        self.body_radius_km = safe_radius;
        self.frame_q = north_up_frame(center_unit);
        self.center_node = center_node;
        self.center_node_unit = center_node.map(|_| safe_unit(center_unit));
        self.view_half_extent_km = default_extent_km(safe_radius);
        self.settle_anim = None;
        self.north_anim = None;
        self.dragging = false;
    }

    /// Begins exiting Radar Mode; `unwrap_t` eases down to `0.0` in `step`.
    pub fn exit(&mut self) {
        self.active = false;
        self.dragging = false;
        self.settle_anim = None;
        self.north_anim = None;
    }

    /// Recenters radar state onto another body while preserving active, unwrap, and 3D distance.
    pub fn recenter_body(
        &mut self,
        body_id: AstroNodeId,
        body_radius_km: f64,
        center_node: Option<u32>,
        center_unit: DVec3,
    ) {
        let safe_radius = sanitize_radius_km(body_radius_km);
        self.body_id = body_id;
        self.body_radius_km = safe_radius;
        self.frame_q = north_up_frame(center_unit);
        self.center_node = center_node;
        self.center_node_unit = center_node.map(|_| safe_unit(center_unit));
        self.view_half_extent_km = default_extent_km(safe_radius);
        self.settle_anim = None;
        self.north_anim = None;
        self.dragging = false;
    }

    /// Updates the resolved center node index and unit vector.
    pub fn update_center_node(&mut self, node_index: Option<u32>, unit_pos: Option<DVec3>) {
        self.center_node = node_index;
        self.center_node_unit = unit_pos.and_then(|v| {
            let n = v.normalize_or_zero();
            (n.length_squared() > 0.5).then_some(n)
        });
    }

    /// Applies logarithmic scroll zoom around the disc center, clamped to body extent bounds.
    pub fn zoom_log(&mut self, scroll_steps: f32) {
        if !scroll_steps.is_finite() || scroll_steps == 0.0 {
            return;
        }
        let (min_km, max_km) = radar_extent_bounds_km(self.body_radius_km);
        let factor = (-f64::from(scroll_steps) * LOG_ZOOM_RATE).exp();
        self.view_half_extent_km = (self.view_half_extent_km * factor).clamp(min_km, max_km);
    }

    /// Advances morph, settle, and North-alignment animations by `dt_sec`.
    pub fn step(&mut self, dt_sec: f64) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let delta = dt_sec / RADAR_MORPH_DURATION_SEC;
        self.unwrap_t = if self.active {
            let next = (self.unwrap_t + delta).min(1.0);
            if next >= 1.0 - ENDPOINT_SNAP_EPS { 1.0 } else { next }
        } else {
            let next = (self.unwrap_t - delta).max(0.0);
            if next <= ENDPOINT_SNAP_EPS { 0.0 } else { next }
        };
        if let Some(mut anim) = self.settle_anim {
            let (q, done) = anim.advance(dt_sec);
            self.frame_q = q;
            self.settle_anim = if done { None } else { Some(anim) };
        }
        if let Some(mut anim) = self.north_anim {
            let (q, done) = anim.advance(dt_sec);
            self.frame_q = q;
            self.north_anim = if done { None } else { Some(anim) };
        }
    }

    /// Applies twist-free geodesic trackball drag so the surface moves with the pointer.
    pub fn apply_drag(
        &mut self,
        delta_px: Vec2,
        cursor_px: Vec2,
        transform: &RadarScreenTransform,
    ) {
        self.settle_anim = None;
        self.north_anim = None;
        self.dragging = true;
        let (cx, cy) = transform.screen_px_to_disc_km(cursor_px);
        let damp = rim_drag_damping(cx.hypot(cy), self.body_radius_km);
        let pan_right_km = f64::from(delta_px.x) * transform.km_per_px;
        let pan_up_km = -f64::from(delta_px.y) * transform.km_per_px;
        if !pan_right_km.is_finite() || !pan_up_km.is_finite() {
            return;
        }
        let (u, v, c) = basis_from_quat(self.frame_q);
        let tangent = u * pan_right_km + v * pan_up_km;
        let dist_km = tangent.length();
        if dist_km > 1.0e-9 {
            let dir = -tangent / dist_km;
            let dtheta = (dist_km / self.body_radius_km.max(1.0e-3)) * damp;
            let axis = c.cross(dir).normalize_or_zero();
            if axis.length_squared() > 0.5 {
                self.frame_q = (DQuat::from_axis_angle(axis, dtheta) * self.frame_q).normalize();
            }
        }
    }

    /// Ends dragging and starts a settle animation when in `SettleOnRelease` mode.
    pub fn on_drag_released(&mut self) {
        self.dragging = false;
        if self.snap_mode == CenterSnapMode::SettleOnRelease
            && let Some(target_c) = self.center_node_unit
        {
            let target_q = (minimal_arc(self.center_unit(), target_c) * self.frame_q).normalize();
            self.north_anim = None;
            self.settle_anim = Some(QuatAnim::new(
                self.frame_q,
                target_q,
                RADAR_SETTLE_DURATION_SEC,
            ));
        }
    }

    /// Starts a North-up slerp alignment animation while preserving the target center.
    pub fn trigger_align_north(&mut self) {
        let target_c = if self.settle_anim.is_some() {
            self.center_node_unit.unwrap_or_else(|| self.center_unit())
        } else {
            self.center_unit()
        };
        self.settle_anim = None;
        self.north_anim = Some(QuatAnim::new(
            self.frame_q,
            north_up_frame(target_c),
            RADAR_NORTH_SLERP_DURATION_SEC,
        ));
    }

    /// Resets zoom to the default disc framing extent and aligns North upward.
    pub fn reset_zoom_and_align_north(&mut self) {
        self.view_half_extent_km = default_extent_km(self.body_radius_km);
        self.trigger_align_north();
    }

    /// Returns whether Radar Mode is active or still unwinding its morph transition.
    pub fn is_engaged(&self) -> bool {
        self.active || self.unwrap_t > 0.0
    }

    /// Returns whether the morph transition has reached the fully unwrapped state.
    pub fn is_fully_unwrapped(&self) -> bool {
        self.unwrap_t >= RADAR_FULLY_UNWRAPPED_EPS
    }

    /// Returns the cubic-smoothstepped morph factor in `[0.0, 1.0]`.
    pub fn eased_unwrap_t(&self) -> f64 {
        cubic_smoothstep(self.unwrap_t)
    }

    /// Returns the active projection frame, applying live node snapping when configured.
    pub fn projection_frame(&self) -> DQuat {
        if self.snap_mode == CenterSnapMode::LiveSnap
            && let Some(node_u) = self.center_node_unit
        {
            return (minimal_arc(self.center_unit(), node_u) * self.frame_q).normalize();
        }
        self.frame_q
    }

    /// Returns the orthonormal `(u, v, c)` basis of `projection_frame`.
    pub fn basis_uvc(&self) -> (DVec3, DVec3, DVec3) {
        basis_from_quat(self.projection_frame())
    }

    /// Returns the continuous accumulator center unit vector (`frame_q * +Z`).
    pub fn center_unit(&self) -> DVec3 {
        (self.frame_q * DVec3::Z).normalize()
    }

    /// Returns the compass bearing of geographic North in disc coordinates.
    pub fn compass_north(&self) -> CompassNorth {
        let (u, v, c) = self.basis_uvc();
        if c.z.abs() >= 1.0_f64.to_radians().cos() {
            return CompassNorth::Pole { is_north: c.z >= 0.0 };
        }
        let dx = DVec3::Z.dot(u);
        let dy = DVec3::Z.dot(v);
        let len = dx.hypot(dy);
        if len <= 1.0e-12 {
            return CompassNorth::Pole { is_north: c.z >= 0.0 };
        }
        CompassNorth::Bearing {
            dir_x: dx / len,
            dir_y: dy / len,
        }
    }

    /// Projects a unit-sphere direction into disc coordinates using `projection_frame`.
    pub fn forward_aeqd(&self, q: DVec3, radius_km: f64) -> AeqdPoint {
        forward_aeqd_with_frame(q, self.projection_frame(), radius_km)
    }

    /// Unprojects disc coordinates into a unit-sphere direction using `projection_frame`.
    pub fn inverse_aeqd(
        &self,
        x_km: f64,
        y_km: f64,
        radius_km: f64,
        limb_margin_rad: f64,
    ) -> Option<DVec3> {
        inverse_aeqd_with_frame(x_km, y_km, self.projection_frame(), radius_km, limb_margin_rad)
    }

    /// Computes the camera distance corresponding to the current radar half-extent.
    pub fn radar_distance_km(&self, viewport_px: Vec2, fov_y_rad: f32) -> f64 {
        radar_distance_for_half_extent(self.view_half_extent_km, viewport_px, fov_y_rad)
    }

    /// Returns the morphed camera distance between `saved_3d_distance_km` and radar distance.
    pub fn effective_camera_distance_km(&self, viewport_px: Vec2, fov_y_rad: f32) -> f64 {
        let t = self.eased_unwrap_t();
        let radar_d = self.radar_distance_km(viewport_px, fov_y_rad);
        self.saved_3d_distance_km + (radar_d - self.saved_3d_distance_km) * t
    }
}

/// Evaluates cubic smoothstep clamped to `[0.0, 1.0]`.
pub fn cubic_smoothstep(t: f64) -> f64 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Builds a right-handed North-up orthonormal frame `(u, v, c)` centered at `center_unit`.
///
/// Matches `sim_core::unit_pos_to_lat_lon_deg` where longitude is `atan2(y, x)` so East is `+Y` at `(1, 0, 0)`.
pub fn north_up_frame(center_unit: DVec3) -> DQuat {
    let c = safe_unit(center_unit);
    let north_proj = DVec3::Z - c * c.z;
    let v = if north_proj.length_squared() > 1.0e-12 {
        north_proj.normalize()
    } else {
        let pole_ref = if c.z >= 0.0 { -DVec3::X } else { DVec3::X };
        (pole_ref - c * c.dot(pole_ref)).normalize()
    };
    let u = v.cross(c).normalize();
    DQuat::from_mat3(&DMat3::from_cols(u, v, c)).normalize()
}

/// Projects a unit-sphere direction into AEQD disc coordinates for an explicit frame quaternion.
pub fn forward_aeqd_with_frame(q: DVec3, frame_q: DQuat, radius_km: f64) -> AeqdPoint {
    let (u, v, c) = basis_from_quat(frame_q);
    let q_norm = q.normalize_or_zero();
    let q_eff = if q_norm.length_squared() < 0.5 { c } else { q_norm };
    let cos_theta = c.dot(q_eff).clamp(-1.0, 1.0);
    let tangent = q_eff - c * cos_theta;
    let tangent_len = tangent.length();
    let theta_rad = tangent_len.atan2(cos_theta);
    let r_scale = if radius_km.is_finite() {
        radius_km.max(0.0)
    } else {
        0.0
    };
    let r_km = r_scale * theta_rad;
    let (x_km, y_km) = if tangent_len > 1.0e-10 {
        let t_hat = tangent / tangent_len;
        (r_km * t_hat.dot(u), r_km * t_hat.dot(v))
    } else if cos_theta >= 0.0 {
        (0.0, 0.0)
    } else {
        (r_km, 0.0)
    };
    AeqdPoint {
        x_km,
        y_km,
        theta_rad,
    }
}

/// Unprojects AEQD disc coordinates to a unit-sphere direction, rejecting points beyond the limb margin.
pub fn inverse_aeqd_with_frame(
    x_km: f64,
    y_km: f64,
    frame_q: DQuat,
    radius_km: f64,
    limb_margin_rad: f64,
) -> Option<DVec3> {
    if !radius_km.is_finite()
        || radius_km <= 0.0
        || !x_km.is_finite()
        || !y_km.is_finite()
        || !limb_margin_rad.is_finite()
    {
        return None;
    }
    let r_km = x_km.hypot(y_km);
    let theta = r_km / radius_km;
    if !r_km.is_finite() || theta > PI + limb_margin_rad.max(0.0) {
        return None;
    }
    let (u, v, c) = basis_from_quat(frame_q);
    if r_km < 1.0e-9 {
        return Some(c.normalize());
    }
    let theta_eff = theta.min(PI);
    let dir_tan = u * (x_km / r_km) + v * (y_km / r_km);
    Some((theta_eff.cos() * c + theta_eff.sin() * dir_tan).normalize())
}

/// Smoothly damps trackball drag sensitivity from `1.0` at `<= 0.75 * pi * R` to `0.25` at `>= pi * R`.
pub fn rim_drag_damping(r_km: f64, radius_km: f64) -> f64 {
    if !r_km.is_finite() || !radius_km.is_finite() || radius_km <= 0.0 {
        return 1.0;
    }
    let disc_r = PI * radius_km;
    let start = 0.75 * disc_r;
    let t = cubic_smoothstep((r_km - start) / (disc_r - start));
    1.0 - 0.75 * t
}

/// Returns `(min_half_extent_km, max_half_extent_km)` for a body of `radius_km`.
pub fn radar_extent_bounds_km(radius_km: f64) -> (f64, f64) {
    let disc_r = PI * sanitize_radius_km(radius_km);
    let floor_km = 150.0_f64.min(0.10 * disc_r);
    let min_km = (0.03 * disc_r).max(floor_km);
    let max_km = disc_r * RADAR_MAX_EXTENT_MULTIPLIER;
    (min_km, max_km)
}

/// Computes camera distance that frames `view_half_extent_km` inside the smaller viewport dimension.
pub fn radar_distance_for_half_extent(
    view_half_extent_km: f64,
    viewport_px: Vec2,
    fov_y_rad: f32,
) -> f64 {
    let w = f64::from(viewport_px.x.max(1.0));
    let h = f64::from(viewport_px.y.max(1.0));
    let min_dim = w.min(h).max(1.0);
    let safe_extent = if view_half_extent_km.is_finite() {
        view_half_extent_km.max(1.0e-3)
    } else {
        1.0
    };
    safe_extent * (h / min_dim) / safe_tan_half_fov(fov_y_rad)
}

/// Computes full-sphere Radar Mode LOD node count, allowing `distance_km <= radius_km`.
pub fn compute_radar_lod_count(
    radius_km: f64,
    distance_km: f64,
    viewport_height_px: f32,
    fov_y_rad: f32,
    min_spacing_px: f32,
    total_nodes: u32,
) -> u32 {
    if !radius_km.is_finite()
        || !distance_km.is_finite()
        || !viewport_height_px.is_finite()
        || !fov_y_rad.is_finite()
        || !min_spacing_px.is_finite()
        || radius_km <= 0.0
        || distance_km <= 0.0
        || viewport_height_px <= 0.0
        || fov_y_rad <= 0.0
        || fov_y_rad >= std::f32::consts::PI
        || min_spacing_px <= 0.0
        || total_nodes == 0
    {
        return 0;
    }
    let half_tan = (f64::from(fov_y_rad) * 0.5).tan();
    if half_tan <= 1.0e-9 {
        return 0;
    }
    let disc_r_px = (PI * radius_km / distance_km) * (f64::from(viewport_height_px) / (2.0 * half_tan));
    let ratio = disc_r_px / f64::from(min_spacing_px);
    let desired = (PI * ratio * ratio).floor();
    desired.clamp(1.0, f64::from(total_nodes)) as u32
}

/// Returns the four concentric range-ring radii (km) for `body_id`.
pub fn radar_range_ring_radii_km(body_id: AstroNodeId, radius_km: f64) -> [f64; 4] {
    let safe_radius = if radius_km.is_finite() {
        radius_km.max(0.0)
    } else {
        0.0
    };
    let disc_r = PI * safe_radius;
    if body_id == sim_data::EARTH_ID {
        [5_000.0, 10_000.0, 15_000.0, disc_r]
    } else {
        [0.25 * disc_r, 0.50 * disc_r, 0.75 * disc_r, disc_r]
    }
}

/// Smoothly fades corridor segments between `172 deg` and `176 deg` from center.
pub fn radar_corridor_antipodal_alpha(theta_rad: f64) -> f32 {
    if !theta_rad.is_finite() {
        return 0.0;
    }
    let start = RADAR_CORRIDOR_FADE_START_DEG.to_radians();
    let end = RADAR_CORRIDOR_FADE_END_DEG.to_radians();
    (1.0 - cubic_smoothstep((theta_rad - start) / (end - start))) as f32
}

/// Smoothly fades icons between `178 deg` and `180 deg` from center.
pub fn radar_icon_antipodal_alpha(theta_rad: f64) -> f32 {
    if !theta_rad.is_finite() {
        return 0.0;
    }
    let start = RADAR_ICON_FADE_START_DEG.to_radians();
    (1.0 - cubic_smoothstep((theta_rad - start) / (PI - start))) as f32
}

fn basis_from_quat(frame_q: DQuat) -> (DVec3, DVec3, DVec3) {
    let q = frame_q.normalize();
    (q * DVec3::X, q * DVec3::Y, q * DVec3::Z)
}

fn safe_unit(v: DVec3) -> DVec3 {
    let n = v.normalize_or_zero();
    if n.length_squared() > 1.0e-12 {
        n
    } else {
        DVec3::X
    }
}

fn sanitize_radius_km(radius_km: f64) -> f64 {
    if radius_km.is_finite() {
        radius_km.max(1.0)
    } else {
        1.0
    }
}

fn default_extent_km(radius_km: f64) -> f64 {
    let safe_radius = sanitize_radius_km(radius_km);
    let (min_km, max_km) = radar_extent_bounds_km(safe_radius);
    (PI * safe_radius * RADAR_DEFAULT_EXTENT_MULTIPLIER).clamp(min_km, max_km)
}

fn safe_tan_half_fov(fov_y_rad: f32) -> f64 {
    let clamped = fov_y_rad.clamp(1.0e-4, std::f32::consts::PI - 1.0e-4);
    (f64::from(clamped) * 0.5).tan().max(1.0e-9)
}

fn minimal_arc(from: DVec3, to: DVec3) -> DQuat {
    let a = from.normalize_or_zero();
    let b = to.normalize_or_zero();
    if a.length_squared() < 0.5 || b.length_squared() < 0.5 {
        return DQuat::IDENTITY;
    }
    let dot = a.dot(b).clamp(-1.0, 1.0);
    if dot > 1.0 - 1.0e-12 {
        return DQuat::IDENTITY;
    }
    if dot < -1.0 + 1.0e-12 {
        let ref_axis = if a.x.abs() < 0.9 { DVec3::X } else { DVec3::Y };
        let axis = a.cross(ref_axis).normalize();
        return DQuat::from_axis_angle(axis, PI);
    }
    DQuat::from_rotation_arc(a, b).normalize()
}

#[cfg(test)]
#[path = "radar_tests.rs"]
mod tests;
