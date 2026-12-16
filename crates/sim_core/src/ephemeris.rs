use std::f64::consts::{PI, TAU};

use glam::{DVec2, DVec3};

use crate::types::SimError;

const KEPLER_MAX_ITERATIONS: usize = 64;
const KEPLER_TOLERANCE: f64 = 1.0e-13;

/// Classical Keplerian orbital elements relative to a parent body in J2000 Ecliptic (`+Z` North).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeplerianElements {
    /// Semi-major axis `a` in km.
    pub semi_major_axis_km: f64,
    /// Orbital eccentricity `e` (`0.0 <= e < 1.0` for bound orbits).
    pub eccentricity: f64,
    /// Inclination `i` in radians.
    pub inclination_rad: f64,
    /// Longitude of ascending node `Omega` in radians.
    pub lon_asc_node_rad: f64,
    /// Argument of periapsis `omega` in radians.
    pub arg_periapsis_rad: f64,
    /// Mean anomaly `M0` at epoch in radians.
    pub mean_anomaly_epoch_rad: f64,
    /// Standard gravitational parameter `mu = G * M_parent` in `km^3 / s^2`.
    pub mu_parent_km3_s2: f64,
}

/// Evaluated Cartesian position and velocity relative to the parent body.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OrbitalState {
    pub position_km: DVec3,
    pub velocity_km_s: DVec3,
}

fn validate_orbit_elements(elements: &KeplerianElements) -> Result<(), SimError> {
    let finite_angles = elements.inclination_rad.is_finite()
        && elements.lon_asc_node_rad.is_finite()
        && elements.arg_periapsis_rad.is_finite()
        && elements.mean_anomaly_epoch_rad.is_finite();

    if !elements.semi_major_axis_km.is_finite()
        || elements.semi_major_axis_km <= 0.0
        || !elements.mu_parent_km3_s2.is_finite()
        || elements.mu_parent_km3_s2 <= 0.0
        || !elements.eccentricity.is_finite()
        || !(0.0..1.0).contains(&elements.eccentricity)
        || !finite_angles
    {
        return Err(SimError::InvalidOrbit(
            "bound orbit requires finite angles, a > 0, mu > 0, and 0 <= e < 1",
        ));
    }
    Ok(())
}

/// Computes orthonormal perifocal basis vectors `(P, Q)` in the J2000 Ecliptic frame
/// via `R_z(Omega) * R_x(i) * R_z(omega)`.
fn perifocal_basis(elements: &KeplerianElements) -> (DVec3, DVec3) {
    let (sin_o, cos_o) = elements.lon_asc_node_rad.sin_cos();
    let (sin_i, cos_i) = elements.inclination_rad.sin_cos();
    let (sin_w, cos_w) = elements.arg_periapsis_rad.sin_cos();

    let p_vec = DVec3::new(
        cos_o * cos_w - sin_o * sin_w * cos_i,
        sin_o * cos_w + cos_o * sin_w * cos_i,
        sin_w * sin_i,
    );
    let q_vec = DVec3::new(
        -cos_o * sin_w - sin_o * cos_w * cos_i,
        -sin_o * sin_w + cos_o * cos_w * cos_i,
        cos_w * sin_i,
    );
    (p_vec, q_vec)
}

fn newton_solve_half_orbit(m_abs: f64, eccentricity: f64) -> Option<f64> {
    let mut lo = 0.0_f64;
    let mut hi = PI;
    let mut eccentric = (m_abs + 0.85 * eccentricity).min(PI);

    for _ in 0..KEPLER_MAX_ITERATIONS {
        let (sin_e, cos_e) = eccentric.sin_cos();
        let residual = eccentric - eccentricity * sin_e - m_abs;
        if residual.abs() <= KEPLER_TOLERANCE {
            return Some(eccentric);
        }

        if residual < 0.0 {
            lo = eccentric;
        } else {
            hi = eccentric;
        }

        let candidate = eccentric - residual / (1.0 - eccentricity * cos_e);
        let next = if candidate > lo && candidate < hi && candidate.is_finite() {
            candidate
        } else {
            0.5 * (lo + hi)
        };

        let step = (next - eccentric).abs();
        eccentric = next;
        if step <= KEPLER_TOLERANCE || (hi - lo) <= KEPLER_TOLERANCE {
            return Some(eccentric);
        }
    }
    None
}

/// Solves Kepler's equation `E - e * sin(E) = M` for eccentric anomaly `E` (radians)
/// across all bound eccentricities `0 <= e < 1` using bracket-safeguarded Newton-Raphson.
pub fn solve_kepler_eccentric_anomaly(
    mean_anomaly_rad: f64,
    eccentricity: f64,
) -> Result<f64, SimError> {
    if !eccentricity.is_finite()
        || !(0.0..1.0).contains(&eccentricity)
        || !mean_anomaly_rad.is_finite()
    {
        return Err(SimError::InvalidOrbit(
            "bound Keplerian orbit requires finite M and 0 <= e < 1",
        ));
    }
    if eccentricity == 0.0 {
        return Ok(mean_anomaly_rad);
    }

    let turns = (mean_anomaly_rad / TAU).round();
    let m_reduced = mean_anomaly_rad - turns * TAU;
    let m_abs = m_reduced.abs();
    if m_abs == 0.0 {
        return Ok(turns * TAU);
    }

    let e_abs =
        newton_solve_half_orbit(m_abs, eccentricity).ok_or(SimError::KeplerConvergenceFailed {
            mean_anomaly_rad,
            eccentricity,
        })?;
    Ok(e_abs.copysign(m_reduced) + turns * TAU)
}

/// Evaluates parent-relative 3D J2000 Ecliptic position (`km`) and velocity (`km/s`)
/// at `dt_sec` seconds from epoch.
pub fn evaluate_keplerian_state(
    elements: &KeplerianElements,
    dt_sec: f64,
) -> Result<OrbitalState, SimError> {
    validate_orbit_elements(elements)?;
    if !dt_sec.is_finite() {
        return Err(SimError::InvalidOrbit("dt_sec must be finite"));
    }

    let a = elements.semi_major_axis_km;
    let e = elements.eccentricity;
    let mu = elements.mu_parent_km3_s2;

    let mean_motion = (mu / (a * a * a)).sqrt();
    let mean_anom = (elements.mean_anomaly_epoch_rad + mean_motion * dt_sec).rem_euclid(TAU);
    let e_anom = solve_kepler_eccentric_anomaly(mean_anom, e)?;

    let (sin_e, cos_e) = e_anom.sin_cos();
    let sqrt_one_minus_e2 = (1.0 - e * e).sqrt();
    let radius_km = a * (1.0 - e * cos_e);

    let pos_p = a * (cos_e - e);
    let pos_q = a * sqrt_one_minus_e2 * sin_e;

    let vel_scale = (mu * a).sqrt() / radius_km;
    let vel_p = -vel_scale * sin_e;
    let vel_q = vel_scale * sqrt_one_minus_e2 * cos_e;

    let (p_vec, q_vec) = perifocal_basis(elements);

    Ok(OrbitalState {
        position_km: p_vec * pos_p + q_vec * pos_q,
        velocity_km_s: p_vec * vel_p + q_vec * vel_q,
    })
}

fn build_cumulative_arclength(a: f64, b: f64, e: f64, oversamples: usize) -> Vec<f64> {
    let d_anom = TAU / oversamples as f64;
    let mut cum_len = Vec::with_capacity(oversamples + 1);
    cum_len.push(0.0_f64);

    let mut prev_pt = DVec2::new(a * (1.0 - e), 0.0);
    let mut running_len = 0.0_f64;

    for step in 1..=oversamples {
        let (sin_e, cos_e) = (d_anom * step as f64).sin_cos();
        let cur_pt = DVec2::new(a * (cos_e - e), b * sin_e);
        running_len += (cur_pt - prev_pt).length();
        cum_len.push(running_len);
        prev_pt = cur_pt;
    }
    cum_len
}

/// Samples `num_dots` points along a closed Keplerian orbit spaced by uniform arc-length.
pub fn sample_orbit_uniform_arclength(
    elements: &KeplerianElements,
    num_dots: usize,
) -> Result<Vec<DVec3>, SimError> {
    validate_orbit_elements(elements)?;
    if num_dots == 0 {
        return Ok(Vec::new());
    }

    let a = elements.semi_major_axis_km;
    let e = elements.eccentricity;
    let b = a * (1.0 - e * e).sqrt();
    let (p_vec, q_vec) = perifocal_basis(elements);

    let oversamples = num_dots.saturating_mul(16).clamp(1_024, 16_384);
    let d_anom = TAU / oversamples as f64;
    let cum_len = build_cumulative_arclength(a, b, e, oversamples);
    let total_len = cum_len[oversamples];

    let mut points = Vec::with_capacity(num_dots);
    let mut seg = 0usize;

    for dot_idx in 0..num_dots {
        let target_s = total_len * (dot_idx as f64 / num_dots as f64);
        while seg + 1 < oversamples && cum_len[seg + 1] < target_s {
            seg += 1;
        }
        let s0 = cum_len[seg];
        let s1 = cum_len[seg + 1];
        let alpha = if s1 > s0 {
            ((target_s - s0) / (s1 - s0)).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let (sin_e, cos_e) = (d_anom * (seg as f64 + alpha)).sin_cos();
        points.push(p_vec * (a * (cos_e - e)) + q_vec * (b * sin_e));
    }

    Ok(points)
}
