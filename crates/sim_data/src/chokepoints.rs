//! Deterministic maritime chokepoint resolution onto a Fibonacci `SurfaceNode` mesh.

use glam::DVec3;
use sim_core::{
    AstroNodeId, ChokepointId, ChokepointInstance, EARTH_RADIUS_KM, OrganisationId, SurfaceDomain,
    SurfaceNodeId, generate_fibonacci_lattice,
};
use smallvec::SmallVec;

use crate::balance::ChokepointSpec;
use crate::earth_seed::{DataError, EarthSeed};

/// Converts `(lat_deg, lon_deg)` to a `+Z`-North unit sphere vector.
pub fn lat_lon_deg_to_unit_pos(lat_deg: f64, lon_deg: f64) -> DVec3 {
    let lat = lat_deg.clamp(-90.0, 90.0).to_radians();
    let lon = lon_deg.to_radians();
    let cos_lat = lat.cos();
    DVec3::new(cos_lat * lon.cos(), cos_lat * lon.sin(), lat.sin())
}

/// Great-circle surface distance in km between two unit vectors on a sphere of radius `radius_km`.
pub fn geodesic_distance_km(a: DVec3, b: DVec3, radius_km: f64) -> f64 {
    let dot = a.normalize_or_zero().dot(b.normalize_or_zero()).clamp(-1.0, 1.0);
    dot.acos() * radius_km
}

/// Resolves all `ChokepointSpec` entries deterministically onto `Hydrospheric` nodes of `seed`.
///
/// - Snaps `approach_a` and `approach_b` to distinct nearest `Hydrospheric` nodes within `max_snap_km`.
/// - Marks `injected_synthetic_edge = true` when no direct natural ocean edge joins `(a, b)`.
/// - Tags every natural `Hydrospheric <-> Hydrospheric` edge whose midpoint falls within
///   `gate_radius_km` of the anchor in `gated_edges` to prevent A* bypass leaks.
pub fn resolve_chokepoints(
    body_id: AstroNodeId,
    seed: &EarthSeed,
    neighbors: Option<&[Vec<u32>]>,
    specs: &[ChokepointSpec],
    max_snap_km: f64,
    iso_to_org: impl Fn(&str) -> Option<OrganisationId>,
) -> Result<Vec<ChokepointInstance>, DataError> {
    let lattice = generate_fibonacci_lattice(seed.node_count);
    let ocean_indices: Vec<u32> = seed
        .records
        .iter()
        .enumerate()
        .filter(|(_, rec)| rec.substrate == SurfaceDomain::Hydrospheric)
        .map(|(idx, _)| idx as u32)
        .collect();

    if ocean_indices.len() < 2 {
        return Err(DataError::ChokepointResolution(
            "fewer than 2 Hydrospheric nodes available".to_string(),
        ));
    }

    let mean_spacing_km = (4.0 * std::f64::consts::PI * EARTH_RADIUS_KM * EARTH_RADIUS_KM
        / f64::from(seed.node_count.max(1)))
    .sqrt();
    let natural_edges = collect_natural_ocean_edges(&lattice, seed, neighbors, mean_spacing_km);

    let mut instances = Vec::with_capacity(specs.len());
    for spec in specs {
        let a_unit = lat_lon_deg_to_unit_pos(spec.approach_a_lat_deg, spec.approach_a_lon_deg);
        let b_unit = lat_lon_deg_to_unit_pos(spec.approach_b_lat_deg, spec.approach_b_lon_deg);
        let anchor_unit = lat_lon_deg_to_unit_pos(spec.anchor_lat_deg, spec.anchor_lon_deg);

        let (node_a, dist_a) = find_nearest_ocean(&lattice, &ocean_indices, a_unit, None);
        if dist_a > max_snap_km {
            return Err(DataError::ChokepointResolution(format!(
                "{}: approach A snap distance {dist_a:.1} km exceeds {max_snap_km:.1} km",
                spec.slug
            )));
        }
        let (node_b, dist_b) = find_nearest_ocean(&lattice, &ocean_indices, b_unit, Some(node_a));
        if dist_b > max_snap_km {
            return Err(DataError::ChokepointResolution(format!(
                "{}: approach B snap distance {dist_b:.1} km exceeds {max_snap_km:.1} km",
                spec.slug
            )));
        }

        let canonical_edge = ordered_pair(node_a, node_b);
        let has_natural_direct = natural_edges
            .binary_search(&canonical_edge)
            .is_ok();
        let injected_synthetic_edge = !has_natural_direct;

        let mut gated_edges = Vec::new();
        for &(u, v) in &natural_edges {
            let mid = (lattice[u as usize] + lattice[v as usize]).normalize_or_zero();
            if geodesic_distance_km(mid, anchor_unit, EARTH_RADIUS_KM) <= spec.gate_radius_km {
                gated_edges.push((
                    SurfaceNodeId { body_id, node_index: u },
                    SurfaceNodeId { body_id, node_index: v },
                ));
            }
        }

        let sovereign_orgs: SmallVec<[OrganisationId; 3]> = spec
            .sovereign_isos
            .iter()
            .filter_map(|iso| iso_to_org(iso))
            .collect();

        instances.push(ChokepointInstance {
            id: ChokepointId(spec.id),
            slug: spec.slug.clone(),
            kind: spec.kind,
            anchor_lat_deg: spec.anchor_lat_deg,
            anchor_lon_deg: spec.anchor_lon_deg,
            resolved_edge: (
                SurfaceNodeId { body_id, node_index: node_a },
                SurfaceNodeId { body_id, node_index: node_b },
            ),
            injected_synthetic_edge,
            gated_edges,
            sovereign_orgs,
            daily_cap_kt: spec.daily_cap_kt,
            toll_credits_per_kt: spec.toll_credits_per_kt,
            transit_delay_days: spec.transit_delay_days,
            status: spec.default_status,
        });
    }

    Ok(instances)
}

fn find_nearest_ocean(
    lattice: &[DVec3],
    ocean_indices: &[u32],
    target: DVec3,
    exclude: Option<u32>,
) -> (u32, f64) {
    let mut best_idx = ocean_indices[0];
    let mut best_dist = f64::INFINITY;
    for &idx in ocean_indices {
        if exclude == Some(idx) {
            continue;
        }
        let d = geodesic_distance_km(lattice[idx as usize], target, EARTH_RADIUS_KM);
        if d < best_dist {
            best_dist = d;
            best_idx = idx;
        }
    }
    (best_idx, best_dist)
}

fn ordered_pair(a: u32, b: u32) -> (u32, u32) {
    if a <= b { (a, b) } else { (b, a) }
}

fn collect_natural_ocean_edges(
    lattice: &[DVec3],
    seed: &EarthSeed,
    neighbors: Option<&[Vec<u32>]>,
    mean_spacing_km: f64,
) -> Vec<(u32, u32)> {
    let mut edges = Vec::new();
    if let Some(adj) = neighbors {
        for (u, nbrs) in adj.iter().enumerate() {
            if seed.records[u].substrate != SurfaceDomain::Hydrospheric {
                continue;
            }
            for &v in nbrs {
                if seed.records[v as usize].substrate == SurfaceDomain::Hydrospheric {
                    edges.push(ordered_pair(u as u32, v));
                }
            }
        }
    } else {
        // Latitude-sorted bucket scan for fast O(N) ocean adjacency estimation when neighbors are absent.
        let max_edge_km = mean_spacing_km * 1.45;
        let max_dlat = (max_edge_km / EARTH_RADIUS_KM).to_degrees();
        let mut by_lat: Vec<(f64, u32)> = seed
            .records
            .iter()
            .enumerate()
            .filter(|(_, r)| r.substrate == SurfaceDomain::Hydrospheric)
            .map(|(i, _)| {
                let lat = lattice[i].z.clamp(-1.0, 1.0).asin().to_degrees();
                (lat, i as u32)
            })
            .collect();
        by_lat.sort_by(|a, b| a.0.total_cmp(&b.0));

        for i in 0..by_lat.len() {
            let (lat_i, u) = by_lat[i];
            for &(lat_j, v) in &by_lat[i + 1..] {
                if lat_j - lat_i > max_dlat {
                    break;
                }
                if geodesic_distance_km(lattice[u as usize], lattice[v as usize], EARTH_RADIUS_KM)
                    <= max_edge_km
                {
                    edges.push(ordered_pair(u, v));
                }
            }
        }
    }
    edges.sort_unstable();
    edges.dedup();
    edges
}
