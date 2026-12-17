use std::collections::HashMap;
use std::path::Path;

use glam::{DQuat, DVec3, Vec2};
use sim_core::{
    AstroNode, AstroNodeId, BodyKind, SimClock, SimError, compute_progressive_lod_order,
    generate_fibonacci_lattice, sample_orbit_uniform_arclength,
};
use sim_data::{EARTH_ID, EarthSeed, first_pass_solar_system};

use crate::camera::{DEFAULT_MIN_SPACING_PX, RteCamera, compute_surface_lod_count};
use crate::picking::{PickBodyRef, body_orientation};
use crate::spatial_grid::BodySpatialGrid;
use crate::world_driver::SimWorldHandle;

/// Precomputed static surface-node lattice, progressive LOD order, and orbit samples for one body.
#[derive(Debug)]
pub struct BodyCache {
    pub node: AstroNode,
    pub unit_positions: Vec<DVec3>,
    pub lod_unit_positions: Vec<DVec3>,
    pub lod_node_indices: Vec<u32>,
    pub lod_geo_rgb: Vec<[f32; 3]>,
    pub spatial_grid: BodySpatialGrid,
    pub orbit_points_rel_km: Vec<DVec3>,
}

/// Live per-frame ephemeris state for one body.
#[derive(Debug, Clone, Copy)]
pub struct BodySnapshot {
    pub id: AstroNodeId,
    pub heliocentric_km: DVec3,
    pub velocity_km_s: DVec3,
    pub spin_angle_rad: f64,
    pub orientation: DQuat,
    pub visible_lod_count: u32,
}

/// Owns the live `sim_core` ECS world, precomputed body point caches, and optional `EarthSeed`.
#[derive(Debug)]
pub struct SceneState {
    world: SimWorldHandle,
    pub bodies: Vec<BodyCache>,
    pub snapshots: Vec<BodySnapshot>,
    pub id_to_index: HashMap<AstroNodeId, usize>,
    pub earth_seed: Option<EarthSeed>,
}

impl SceneState {
    /// Builds the Solar System ECS world, progressive LOD caches, and loads `earth_32000.soseed` if present.
    pub fn new() -> Self {
        let catalog = first_pass_solar_system();
        let earth_seed = load_earth_seed_if_present();

        let mut bodies = Vec::with_capacity(catalog.len());
        let mut snapshots = Vec::with_capacity(catalog.len());
        let mut id_to_index = HashMap::with_capacity(catalog.len());

        for (idx, node) in catalog.iter().enumerate() {
            id_to_index.insert(node.id, idx);
            bodies.push(build_body_cache(node, earth_seed.as_ref()));
            snapshots.push(BodySnapshot {
                id: node.id,
                heliocentric_km: DVec3::ZERO,
                velocity_km_s: DVec3::ZERO,
                spin_angle_rad: 0.0,
                orientation: body_orientation(node.axial_tilt_rad, 0.0),
                visible_lod_count: 0,
            });
        }

        let mut world = SimWorldHandle::new(catalog);
        if let Err(err) = world.step(0.0) {
            log::warn!("Initial step_ephemeris failed: {err}");
        }

        let mut state = Self {
            world,
            bodies,
            snapshots,
            id_to_index,
            earth_seed,
        };
        state.sync_snapshots_from_world();
        state
    }

    /// Advances `SimClock` and updates all body ephemeris positions.
    pub fn step(&mut self, real_dt_sec: f64) {
        if let Err(err) = self.world.step(real_dt_sec) {
            log::warn!("step_ephemeris error: {err}");
        }
        self.sync_snapshots_from_world();
    }

    pub fn clock(&self) -> SimClock {
        self.world.clock()
    }

    pub fn toggle_pause(&mut self) {
        self.world.toggle_pause();
    }

    pub fn set_time_scale(&mut self, scale: f64) -> Result<(), SimError> {
        self.world.set_time_scale(scale)
    }

    pub fn index_of(&self, id: AstroNodeId) -> Option<usize> {
        self.id_to_index.get(&id).copied()
    }

    pub fn body_pos_and_radius(&self, id: AstroNodeId) -> Option<(DVec3, f64)> {
        let idx = self.index_of(id)?;
        Some((
            self.snapshots[idx].heliocentric_km,
            self.bodies[idx].node.radius_km,
        ))
    }

    /// Updates each body's `visible_lod_count` for the current camera and viewport.
    pub fn update_lod_counts(&mut self, camera: &RteCamera, viewport_px: Vec2) {
        let eye_km = camera.eye_pos_km();
        for (body, snap) in self.bodies.iter().zip(self.snapshots.iter_mut()) {
            let dist_km = (snap.heliocentric_km - eye_km).length();
            snap.visible_lod_count = compute_surface_lod_count(
                body.node.radius_km,
                dist_km,
                viewport_px.y,
                camera.fov_y_rad,
                DEFAULT_MIN_SPACING_PX,
                body.node.node_count,
            );
        }
    }

    /// Builds read-only `PickBodyRef` entries aligned with the current frame's LOD counts.
    pub fn pick_body_refs(&self) -> Vec<PickBodyRef<'_>> {
        self.bodies
            .iter()
            .zip(self.snapshots.iter())
            .map(|(body, snap)| PickBodyRef {
                id: snap.id,
                center_km: snap.heliocentric_km,
                radius_km: body.node.radius_km,
                orientation: snap.orientation,
                visible_lod_count: snap.visible_lod_count,
                spatial_grid: &body.spatial_grid,
            })
            .collect()
    }

    fn sync_snapshots_from_world(&mut self) {
        for &(body_id, pos) in self.world.read_positions() {
            if let Some(&idx) = self.id_to_index.get(&body_id) {
                let tilt = self.bodies[idx].node.axial_tilt_rad;
                let snap = &mut self.snapshots[idx];
                snap.heliocentric_km = pos.heliocentric_km;
                snap.velocity_km_s = pos.velocity_km_s;
                snap.spin_angle_rad = pos.spin_angle_rad;
                snap.orientation = body_orientation(tilt, pos.spin_angle_rad);
            }
        }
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
    let mut lod_node_indices = Vec::with_capacity(lod_order.len());
    let mut lod_geo_rgb = Vec::with_capacity(lod_order.len());

    for &node_index in &lod_order {
        let Some(&u) = unit_positions.get(node_index as usize) else {
            continue;
        };
        lod_unit_positions.push(u);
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
        lod_node_indices,
        lod_geo_rgb,
        spatial_grid,
        orbit_points_rel_km,
    }
}

fn load_earth_seed_if_present() -> Option<EarthSeed> {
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
                Err(err) => {
                    log::warn!("Failed to read EarthSeed at {}: {err}", path.display());
                }
            }
        }
    }
    None
}

fn rgb_u8_to_f32(rgb: [u8; 3]) -> [f32; 3] {
    [
        f32::from(rgb[0]) / 255.0,
        f32::from(rgb[1]) / 255.0,
        f32::from(rgb[2]) / 255.0,
    ]
}
