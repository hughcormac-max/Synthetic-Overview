//! Disk seed discovery, body cache construction, and Earth telemetry cache builders.

use std::collections::HashMap;
use std::path::Path;

use glam::DVec3;
use sim_core::{
    AdminStatus, AstroNode, AstroNodeId, BodyKind, OrganisationId, body_orientation,
    compute_progressive_lod_order, generate_fibonacci_lattice, sample_orbit_uniform_arclength,
};
use sim_data::{
    EARTH_ID, Earth32kSeedBundle, EarthSeed, NO_SOVEREIGN_COUNTRY, load_earth_32k_bundle,
};

use crate::lenses::{CountryLabel, EarthNodeMeta, EarthTelemetryCache};
use crate::logistics_cache::LogisticsOverlayCache;
use crate::scene::{BodyCache, BodySnapshot};
use crate::spatial_grid::BodySpatialGrid;

/// Loads the paired 32k Earth bundle (`SOEARTH1` + `SOWORLD1` + `earth_countries.ron`) if present.
pub fn load_earth_32k_bundle_if_present() -> Option<Earth32kSeedBundle> {
    const SEED_DIRS: [&str; 2] = ["assets/seeds", "../../assets/seeds"];
    for dir in SEED_DIRS {
        let base = Path::new(dir);
        let geo = base.join("earth_32000.soseed");
        let world = base.join("earth_32000_trial1.soworld");
        let countries = base.join("earth_countries.ron");
        if geo.exists() && world.exists() && countries.exists() {
            match load_earth_32k_bundle(&geo, &world, &countries) {
                Ok(bundle) => {
                    log::info!(
                        "Loaded Earth32kSeedBundle ({} nodes, {} countries) from {}",
                        bundle.earth_seed.node_count,
                        bundle.countries.countries.len(),
                        base.display()
                    );
                    return Some(bundle);
                }
                Err(err) => {
                    log::warn!("Failed to load Earth32kSeedBundle in {}: {err}", base.display());
                }
            }
        }
    }
    None
}

/// Loads `earth_32000.soseed` alone as a graceful fallback when `.soworld` is absent.
pub fn load_earth_seed_if_present() -> Option<EarthSeed> {
    const CANDIDATE_PATHS: [&str; 2] = [
        "assets/seeds/earth_32000.soseed",
        "../../assets/seeds/earth_32000.soseed",
    ];
    for raw in CANDIDATE_PATHS {
        let path = Path::new(raw);
        if path.exists() {
            match EarthSeed::read_from_path(path) {
                Ok(seed) => {
                    log::info!(
                        "Loaded EarthSeed ({} nodes) from {}",
                        seed.node_count,
                        path.display()
                    );
                    return Some(seed);
                }
                Err(err) => log::warn!("Failed to read EarthSeed at {}: {err}", path.display()),
            }
        }
    }
    None
}

/// Builds static body caches, initial snapshots, and ID index table for the Solar System.
pub fn build_body_tables(
    catalog: &[AstroNode],
    earth_seed: Option<&EarthSeed>,
) -> (Vec<BodyCache>, Vec<BodySnapshot>, HashMap<AstroNodeId, usize>) {
    let mut bodies = Vec::with_capacity(catalog.len());
    let mut snapshots = Vec::with_capacity(catalog.len());
    let mut id_to_index = HashMap::with_capacity(catalog.len());
    for (idx, node) in catalog.iter().enumerate() {
        id_to_index.insert(node.id, idx);
        bodies.push(build_body_cache(node, earth_seed));
        snapshots.push(BodySnapshot {
            id: node.id,
            heliocentric_km: DVec3::ZERO,
            velocity_km_s: DVec3::ZERO,
            spin_angle_rad: 0.0,
            orientation: body_orientation(node.axial_tilt_rad, 0.0),
            visible_lod_count: 0,
        });
    }
    (bodies, snapshots, id_to_index)
}

/// Builds O(1)-indexed Earth socio-political and environmental metadata from a hydrated bundle.
pub fn build_hydrated_earth_telemetry(
    bundle: &Earth32kSeedBundle,
    hydrated: bool,
) -> EarthTelemetryCache {
    let country_count = bundle.countries.countries.len();
    let mut country_labels = HashMap::with_capacity(country_count);
    for (idx, profile) in bundle.countries.countries.iter().enumerate() {
        country_labels.insert(
            OrganisationId(idx as u32),
            CountryLabel {
                iso_a3: String::from_utf8_lossy(&profile.iso_a3).into_owned(),
                name: profile.name.clone(),
            },
        );
    }
    let node_meta = bundle
        .earth_seed
        .records
        .iter()
        .zip(bundle.world_seed.records.iter())
        .map(|(geo, wrec)| {
            let c_idx = wrec.sovereign_country_idx;
            let sovereign_org_id =
                (c_idx != NO_SOVEREIGN_COUNTRY && usize::from(c_idx) < country_count)
                    .then_some(OrganisationId(u32::from(c_idx)));
            EarthNodeMeta {
                sovereign_org_id,
                admin_status: wrec.admin_status,
                population: wrec.population,
                land_fraction: geo.land_fraction,
                local_insolation_factor: wrec.local_insolation_factor,
            }
        })
        .collect();
    EarthTelemetryCache {
        hydrated,
        node_meta,
        utility_snapshots: Vec::new(),
        country_labels,
        logistics: LogisticsOverlayCache::default(),
        node_logistics: Vec::new(),
        power: crate::overlay_caches::PowerOverlayCache::default(),
        potentials: crate::overlay_caches::NodePotentialTable::default(),
        recipes: crate::overlay_caches::EarthRecipeCache::default(),
        node_cohorts: Vec::new(),
        orgs: Vec::new(),
        macro_summary: None,
        agents: Vec::new(),
        governance_summary: None,
    }
}

/// Builds fallback Earth metadata from `EarthSeed` alone when `.soworld` is absent.
pub fn build_fallback_earth_telemetry(earth_seed: Option<&EarthSeed>) -> EarthTelemetryCache {
    let Some(seed) = earth_seed else {
        return EarthTelemetryCache::default();
    };
    let node_meta = seed
        .records
        .iter()
        .map(|rec| EarthNodeMeta {
            sovereign_org_id: None,
            admin_status: AdminStatus::Core,
            population: 0,
            land_fraction: rec.land_fraction,
            local_insolation_factor: 1.0,
        })
        .collect();
    EarthTelemetryCache {
        hydrated: false,
        node_meta,
        utility_snapshots: Vec::new(),
        country_labels: HashMap::new(),
        logistics: LogisticsOverlayCache::default(),
        node_logistics: Vec::new(),
        power: crate::overlay_caches::PowerOverlayCache::default(),
        potentials: crate::overlay_caches::NodePotentialTable::default(),
        recipes: crate::overlay_caches::EarthRecipeCache::default(),
        node_cohorts: Vec::new(),
        orgs: Vec::new(),
        macro_summary: None,
        agents: Vec::new(),
        governance_summary: None,
    }
}

fn build_body_cache(node: &AstroNode, earth_seed: Option<&EarthSeed>) -> BodyCache {
    let unit_positions = generate_fibonacci_lattice(node.node_count);
    let lod_order = compute_progressive_lod_order(&unit_positions);
    let spatial_grid = BodySpatialGrid::from_lod_order(&unit_positions, &lod_order);
    let default_f32 = rgb_u8_to_f32(node.default_rgb);
    let use_earth_seed =
        node.id == EARTH_ID && earth_seed.is_some_and(|seed| seed.node_count == node.node_count);

    let mut lod_unit_positions = Vec::with_capacity(lod_order.len());
    let mut lod_unit_positions_f32 = Vec::with_capacity(lod_order.len());
    let mut lod_node_indices = Vec::with_capacity(lod_order.len());
    let mut lod_geo_rgb = Vec::with_capacity(lod_order.len());
    for &node_index in &lod_order {
        let Some(&u) = unit_positions.get(node_index as usize) else {
            continue;
        };
        lod_unit_positions.push(u);
        lod_unit_positions_f32.push(u.as_vec3());
        lod_node_indices.push(node_index);
        let rgb = if use_earth_seed
            && let Some(rec) = earth_seed.and_then(|s| s.records.get(node_index as usize))
        {
            rgb_u8_to_f32(rec.geo_rgb)
        } else {
            default_f32
        };
        lod_geo_rgb.push(rgb);
    }

    let orbit_points_rel_km = match &node.orbit {
        Some(orbit) => {
            let dot_count = if node.kind == BodyKind::Moon { 96 } else { 240 };
            sample_orbit_uniform_arclength(orbit, dot_count).unwrap_or_default()
        }
        None => Vec::new(),
    };
    BodyCache {
        node: node.clone(),
        unit_positions,
        lod_unit_positions,
        lod_unit_positions_f32,
        lod_node_indices,
        lod_geo_rgb,
        spatial_grid,
        orbit_points_rel_km,
    }
}

fn rgb_u8_to_f32(rgb: [u8; 3]) -> [f32; 3] {
    [
        f32::from(rgb[0]) / 255.0,
        f32::from(rgb[1]) / 255.0,
        f32::from(rgb[2]) / 255.0,
    ]
}
