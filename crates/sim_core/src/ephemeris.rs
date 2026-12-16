use glam::DVec3;

use crate::types::SimError;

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

/// Solves Kepler's equation `E - e * sin(E) = M` for eccentric anomaly `E` (radians).
///
/// Contract stub: to be completed with full Newton-Raphson convergence & wrapping by `@sim-core`.
pub fn solve_kepler_eccentric_anomaly(
    mean_anomaly_rad: f64,
    eccentricity: f64,
) -> Result<f64, SimError> {
    if !(0.0..1.0).contains(&eccentricity) || !mean_anomaly_rad.is_finite() {
        return Err(SimError::InvalidOrbit(
            "bound Keplerian orbit requires finite M and 0 <= e < 1",
        ));
    }

    let mut eccentric = mean_anomaly_rad;
    for _ in 0..32 {
        let f = eccentric - eccentricity * eccentric.sin() - mean_anomaly_rad;
        let f_prime = 1.0 - eccentricity * eccentric.cos();
        let delta = f / f_prime;
        eccentric -= delta;
        if delta.abs() < 1.0e-12 {
            return Ok(eccentric);
        }
    }

    Err(SimError::KeplerConvergenceFailed {
        mean_anomaly_rad,
        eccentricity,
    })
}

/// Evaluates parent-relative position and velocity at `dt_sec` seconds from epoch.
///
/// Contract stub: full 3D perifocal-to-ecliptic rotation and velocity derivation owned by `@sim-core`.
pub fn evaluate_keplerian_state(
    elements: &KeplerianElements,
    dt_sec: f64,
) -> Result<OrbitalState, SimError> {
    if elements.semi_major_axis_km <= 0.0 || elements.mu_parent_km3_s2 <= 0.0 {
        return Err(SimError::InvalidOrbit("a and mu must be strictly positive"));
    }

    let n = (elements.mu_parent_km3_s2 / elements.semi_major_axis_km.powi(3)).sqrt();
    let m = (elements.mean_anomaly_epoch_rad + n * dt_sec).rem_euclid(std::f64::consts::TAU);
    let e_anom = solve_kepler_eccentric_anomaly(m, elements.eccentricity)?;

    let a = elements.semi_major_axis_km;
    let e = elements.eccentricity;
    let x_orb = a * (e_anom.cos() - e);
    let y_orb = a * (1.0 - e * e).sqrt() * e_anom.sin();

    Ok(OrbitalState {
        position_km: DVec3::new(x_orb, y_orb, 0.0),
        velocity_km_s: DVec3::ZERO,
    })
}

/// Samples `num_dots` points along a closed Keplerian orbit spaced by uniform arc-length.
///
/// Contract stub: uniform arc-length re-parameterization owned by `@sim-core`.
pub fn sample_orbit_uniform_arclength(
    elements: &KeplerianElements,
    num_dots: usize,
) -> Result<Vec<DVec3>, SimError> {
    if num_dots == 0 {
        return Ok(Vec::new());
    }
    let period_sec = std::f64::consts::TAU
        * (elements.semi_major_axis_km.powi(3) / elements.mu_parent_km3_s2).sqrt();
    let mut points = Vec::with_capacity(num_dots);
    for idx in 0..num_dots {
        let dt = period_sec * (idx as f64 / num_dots as f64);
        points.push(evaluate_keplerian_state(elements, dt)?.position_km);
    }
    Ok(points)
}
