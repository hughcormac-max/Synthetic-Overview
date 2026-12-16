use std::f64::consts::PI;

use glam::DVec3;

/// Reference Earth mean radius in km.
pub const EARTH_RADIUS_KM: f64 = 6_371.0;

/// Committed Earth surface node count baseline.
pub const EARTH_NODE_COUNT: u32 = 8_000;

/// Curve A sub-linear radius scaling exponent (`(R_Jupiter / R_Earth)^0.58 ~= 4.0`).
pub const CURVE_A_ALPHA: f64 = 0.58;

/// Maximum Curve A node cap (`4x Earth = 32,000`).
pub const MAX_SURFACE_NODES: u32 = 32_000;

/// Physical minimum surface node footprint area in km^2 (`~15 km x 15 km`).
pub const MIN_NODE_AREA_KM2: f64 = 220.0;

/// Golden angle in radians: `pi * (3 - sqrt(5))`.
pub const GOLDEN_ANGLE_RAD: f64 = 2.399_963_229_728_653_3;

/// Computes the Curve A Fibonacci `SurfaceNode` count for a body of radius `radius_km`:
/// `N_nodes = min(clamp(round(8000 * (R_km / 6371)^0.58), 1, 32000), max(1, round(4 * pi * R_km^2 / 220)))`.
pub fn curve_a_node_count(radius_km: f64) -> u32 {
    if !radius_km.is_finite() || radius_km <= 0.0 {
        return 1;
    }

    let scaled = (f64::from(EARTH_NODE_COUNT) * (radius_km / EARTH_RADIUS_KM).powf(CURVE_A_ALPHA))
        .round()
        .clamp(1.0, f64::from(MAX_SURFACE_NODES));

    let area_km2 = 4.0 * PI * radius_km * radius_km;
    let area_cap = (area_km2 / MIN_NODE_AREA_KM2).round().max(1.0);

    scaled.min(area_cap) as u32
}

/// Deterministic unit-sphere position (`+Z` North Pole) for `node_index` in `0..total_nodes`.
///
/// Uses `theta = golden_angle * i`, `z = 1 - 2 * (i + 0.5) / N`, `r = sqrt(1 - z^2)`.
pub fn fibonacci_unit_pos(node_index: u32, total_nodes: u32) -> DVec3 {
    debug_assert!(total_nodes > 0 && node_index < total_nodes);
    let n = f64::from(total_nodes.max(1));
    let i = f64::from(node_index.min(total_nodes.saturating_sub(1)));

    let z = (1.0 - 2.0 * (i + 0.5) / n).clamp(-1.0, 1.0);
    let r = (1.0 - z * z).max(0.0).sqrt();
    let theta = GOLDEN_ANGLE_RAD * i;

    DVec3::new(r * theta.cos(), r * theta.sin(), z)
}

/// Converts a `+Z`-North unit sphere vector to `(lat_deg, lon_deg)`.
/// `lat_deg` is in `[-90, +90]`, `lon_deg` is in `[-180, +180]`.
pub fn unit_pos_to_lat_lon_deg(unit_pos: DVec3) -> (f64, f64) {
    let p = unit_pos.normalize_or_zero();
    let lat_deg = p.z.clamp(-1.0, 1.0).asin().to_degrees();
    let lon_deg = p.y.atan2(p.x).to_degrees();
    (lat_deg, lon_deg)
}

/// Generates the full canonical Fibonacci lattice (`0..total_nodes`).
pub fn generate_fibonacci_lattice(total_nodes: u32) -> Vec<DVec3> {
    (0..total_nodes)
        .map(|i| fibonacci_unit_pos(i, total_nodes))
        .collect()
}

/// Computes a deterministic progressive spatial permutation of `0..unit_positions.len()`
/// so any prefix `order[0..k]` evenly covers the sphere for iterative LOD thinning.
///
/// Contract stub: to be upgraded by `@sim-core` to full BFS Cube-Face Quadtree progressive ordering.
pub fn compute_progressive_lod_order(unit_positions: &[DVec3]) -> Vec<u32> {
    (0..unit_positions.len() as u32).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_a_matches_canonical_reference_bodies() {
        assert_eq!(curve_a_node_count(6_371.0), 8_000); // Earth
        assert_eq!(curve_a_node_count(69_911.0), 32_000); // Jupiter ceiling
        assert_eq!(curve_a_node_count(11.0), 7); // Phobos 220 km^2 floor
        assert_eq!(curve_a_node_count(1_737.0), 3_765); // Luna
    }
}
