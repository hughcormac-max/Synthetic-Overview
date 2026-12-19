//! GPW v4.11 population raster sampling and exact per-country UN WPP 2030 scaling.

use std::collections::HashMap;

use crate::raster::ElevationRaster;

/// Integrates raw population weights across each node and scales per-country counts
/// to exact `target_pop` integers via largest-remainder rounding (zero country drift).
pub fn scale_country_populations(
    country_assignments: &[Option<usize>],
    raw_weights: &[f64],
    country_targets: &[u64],
) -> Vec<u64> {
    let mut by_country: HashMap<usize, Vec<(usize, f64)>> = HashMap::new();
    for (node_idx, &assignment) in country_assignments.iter().enumerate() {
        if let Some(c_idx) = assignment {
            let w = raw_weights.get(node_idx).copied().unwrap_or(0.0);
            let clean_w = if w.is_finite() && w > 0.0 { w } else { 0.0 };
            by_country.entry(c_idx).or_default().push((node_idx, clean_w));
        }
    }

    let mut out = vec![0u64; country_assignments.len()];
    for (&c_idx, nodes) in &by_country {
        let target = country_targets.get(c_idx).copied().unwrap_or(0);
        if target == 0 || nodes.is_empty() {
            continue;
        }
        let sum_w: f64 = nodes.iter().map(|(_, w)| *w).sum();
        let use_uniform = sum_w <= 0.0;
        let denom = if use_uniform { nodes.len() as f64 } else { sum_w };

        let mut assigned = 0u64;
        let mut rems: Vec<(f64, usize)> = Vec::with_capacity(nodes.len());
        for &(node_idx, w) in nodes {
            let weight = if use_uniform { 1.0 } else { w };
            let exact = (target as f64) * (weight / denom);
            let floor_val = exact.floor() as u64;
            out[node_idx] = floor_val;
            assigned += floor_val;
            rems.push((exact - floor_val as f64, node_idx));
        }

        rems.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let leftover = (target - assigned) as usize;
        for &(_, node_idx) in rems.iter().take(leftover) {
            out[node_idx] += 1;
        }
    }
    out
}

/// Samples a GPW v4.11 population `GeoTIFF` raster at `(lat_deg, lon_deg)`, clamping `NoData` `< 0`.
pub fn sample_gpw_weight(raster: &ElevationRaster, lat_deg: f64, lon_deg: f64) -> f64 {
    let v = f64::from(raster.sample_lat_lon(lat_deg, lon_deg));
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}
