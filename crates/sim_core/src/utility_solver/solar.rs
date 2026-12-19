//! Analytical J2000 solar irradiance, planetary spin alignment, eclipse occlusion,
//! and local solar hour helpers matching `client_wgpu::picking::body_orientation`.

use std::collections::HashMap;
use std::f64::consts::PI;

use glam::{DQuat, DVec3};

use crate::types::{AstroNodeId, BodyKind};

/// Astronomical Unit in km (`149,597,870.7 km`).
pub const AU_KM: f64 = 149_597_870.7;

const SOLAR_RADIUS_KM: f64 = 696_340.0;

/// Deterministic body orientation combining axial obliquity and sidereal spin (`+Z` North).
///
/// Exact match with `client_wgpu::picking::body_orientation`.
pub fn body_orientation(axial_tilt_rad: f64, spin_angle_rad: f64) -> DQuat {
    DQuat::from_rotation_x(axial_tilt_rad) * DQuat::from_rotation_z(spin_angle_rad)
}

/// Computes the unobstructed solar flux fraction in `[0.0, 1.0]` for a body at
/// `body_pos_km` given an occluder sphere of radius `occluder_radius_km`.
pub fn compute_eclipse_factor(
    body_pos_km: DVec3,
    sun_pos_km: DVec3,
    occluder_pos_km: DVec3,
    occluder_radius_km: f64,
) -> f64 {
    if !occluder_radius_km.is_finite() || occluder_radius_km <= 0.0 {
        return 1.0;
    }
    let to_sun = sun_pos_km - body_pos_km;
    let dist_sun = to_sun.length();
    if !dist_sun.is_finite() || dist_sun <= 1.0e-6 {
        return 1.0;
    }
    let dir_sun = to_sun / dist_sun;
    let to_occ = occluder_pos_km - body_pos_km;
    let t = to_occ.dot(dir_sun);
    if t <= 0.0 || t >= dist_sun {
        return 1.0;
    }
    let dist_occ = to_occ.length();
    if dist_occ <= occluder_radius_km {
        return 0.0;
    }

    let r_sun = (SOLAR_RADIUS_KM / dist_sun).atan();
    let r_occ = (occluder_radius_km / dist_occ).clamp(-1.0, 1.0).asin();
    let perp = (to_occ - dir_sun * t).length();
    let sep = (perp / t).atan();
    disk_unoccluded_fraction(r_sun, r_occ, sep)
}

fn disk_unoccluded_fraction(r_sun: f64, r_occ: f64, sep: f64) -> f64 {
    if sep >= r_sun + r_occ || r_sun <= 0.0 {
        return 1.0;
    }
    if r_occ >= r_sun && sep <= r_occ - r_sun {
        return 0.0;
    }
    if r_sun > r_occ && sep <= r_sun - r_occ {
        return (1.0 - (r_occ / r_sun).powi(2)).clamp(0.0, 1.0);
    }

    let c1 = ((sep * sep + r_sun * r_sun - r_occ * r_occ) / (2.0 * sep * r_sun)).clamp(-1.0, 1.0);
    let c2 = ((sep * sep + r_occ * r_occ - r_sun * r_sun) / (2.0 * sep * r_occ)).clamp(-1.0, 1.0);
    let term = ((-sep + r_sun + r_occ)
        * (sep + r_sun - r_occ)
        * (sep - r_sun + r_occ)
        * (sep + r_sun + r_occ))
        .max(0.0)
        .sqrt();
    let overlap = r_sun * r_sun * c1.acos() + r_occ * r_occ * c2.acos() - 0.5 * term;
    (1.0 - overlap / (PI * r_sun * r_sun)).clamp(0.0, 1.0)
}

/// Evaluates surface solar irradiance (`W/m^2`) and clamped zenith cosine (`[0.0, 1.0]`).
///
/// Formula: `I_solar = (solar_constant / r_au^2) * cos_zenith * local_insolation_factor * eclipse_factor`.
pub fn compute_solar_irradiance(
    unit_pos: DVec3,
    sun_local_dir: DVec3,
    r_au: f64,
    local_insolation_factor: f64,
    eclipse_factor: f64,
    solar_constant_w_m2: f64,
) -> (f64, f64) {
    let p = unit_pos.normalize_or_zero();
    let s = sun_local_dir.normalize_or_zero();
    let cos_zenith = p.dot(s).clamp(0.0, 1.0);
    if !r_au.is_finite()
        || r_au <= 0.0
        || !solar_constant_w_m2.is_finite()
        || solar_constant_w_m2 <= 0.0
    {
        return (0.0, cos_zenith);
    }
    let insol = if local_insolation_factor.is_finite() {
        local_insolation_factor.max(0.0)
    } else {
        0.0
    };
    let ecl = if eclipse_factor.is_finite() {
        eclipse_factor.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let irradiance_w_m2 = (solar_constant_w_m2 / (r_au * r_au)) * cos_zenith * insol * ecl;
    (irradiance_w_m2.max(0.0), cos_zenith)
}

/// Evaluates local solar hour in `[0.0, 24.0)` with solar noon (`12.0`) at the subsolar meridian.
pub fn compute_local_solar_hour(unit_pos: DVec3, sun_local_dir: DVec3) -> f64 {
    let lon_node = unit_pos.y.atan2(unit_pos.x);
    let lon_sun = sun_local_dir.y.atan2(sun_local_dir.x);
    (12.0 + (lon_node - lon_sun) * (12.0 / PI)).rem_euclid(24.0)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct BodySolarInput {
    pub id: AstroNodeId,
    pub kind: BodyKind,
    pub parent_id: Option<AstroNodeId>,
    pub radius_km: f64,
    pub axial_tilt_rad: f64,
    pub node_count: u32,
    pub heliocentric_km: DVec3,
    pub spin_angle_rad: f64,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct BodySolarFrame {
    pub sun_local_dir: DVec3,
    pub sun_lon_deg: f64,
    pub inv_r_au_sq_ecl: f64,
}

pub(super) fn resolve_body_solar_frames(
    bodies: &[BodySolarInput],
) -> HashMap<AstroNodeId, BodySolarFrame> {
    let sun_pos = bodies
        .iter()
        .find(|b| b.kind == BodyKind::Star)
        .map_or(DVec3::ZERO, |s| s.heliocentric_km);
    let by_id: HashMap<AstroNodeId, &BodySolarInput> = bodies.iter().map(|b| (b.id, b)).collect();

    let mut out = HashMap::with_capacity(bodies.len());
    for b in bodies {
        let to_sun = sun_pos - b.heliocentric_km;
        let dist_km = to_sun.length();
        if b.kind == BodyKind::Star || dist_km <= 1.0e-6 {
            out.insert(
                b.id,
                BodySolarFrame {
                    sun_local_dir: DVec3::Z,
                    sun_lon_deg: 0.0,
                    inv_r_au_sq_ecl: 1.0,
                },
            );
            continue;
        }
        let orient = body_orientation(b.axial_tilt_rad, b.spin_angle_rad);
        let sun_local_dir = (orient.conjugate() * (to_sun / dist_km)).normalize_or_zero();
        let sun_lon_deg = sun_local_dir.y.atan2(sun_local_dir.x).to_degrees();
        let r_au = dist_km / AU_KM;
        let eclipse_factor = b
            .parent_id
            .and_then(|pid| by_id.get(&pid))
            .filter(|p| p.kind != BodyKind::Star)
            .map_or(1.0, |p| {
                compute_eclipse_factor(b.heliocentric_km, sun_pos, p.heliocentric_km, p.radius_km)
            });
        out.insert(
            b.id,
            BodySolarFrame {
                sun_local_dir,
                sun_lon_deg,
                inv_r_au_sq_ecl: eclipse_factor / (r_au * r_au),
            },
        );
    }
    out
}
