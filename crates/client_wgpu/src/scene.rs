use std::collections::HashMap;

use glam::{DQuat, DVec3, Vec2, Vec3};
use sim_core::{
    AstroNode, AstroNodeId, BodyKind, HOURLY_TICK_SEC, OrganisationId, SimClock, SimError,
    SurfaceNodeId, body_orientation,
};
use sim_data::{Earth32kSeedBundle, EarthSeed, SUN_ID, first_pass_solar_system};

use crate::camera::{DEFAULT_MIN_SPACING_PX, RteCamera, compute_surface_lod_count};
use crate::lenses::{BodySolarFrame, EarthTelemetryCache, compute_body_solar_frame};
use crate::picking::PickBodyRef;
use crate::radar::{RadarViewState, compute_radar_lod_count};
use crate::scene_load::{
    build_body_tables, build_fallback_earth_telemetry, build_hydrated_earth_telemetry,
    load_earth_32k_bundle_if_present, load_earth_seed_if_present,
};
use crate::spatial_grid::BodySpatialGrid;
use crate::telemetry_detail::{
    CohortGridSnapshot, MatrixTarget, NodeEconomyDetail, OnDemandDetailCache, OrgDetail,
    OrgEconomySummary,
};
use crate::world_driver::SimWorldHandle;

/// Precomputed static surface-node lattice, progressive LOD order, and orbit samples for one body.
#[derive(Debug)]
pub struct BodyCache {
    pub node: AstroNode,
    pub unit_positions: Vec<DVec3>,
    pub lod_unit_positions: Vec<DVec3>,
    pub lod_unit_positions_f32: Vec<Vec3>,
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

/// Owns the live `sim_core` ECS world, precomputed body point caches, and cached Earth telemetry.
#[derive(Debug)]
pub struct SceneState {
    world: SimWorldHandle,
    pub bodies: Vec<BodyCache>,
    pub snapshots: Vec<BodySnapshot>,
    pub id_to_index: HashMap<AstroNodeId, usize>,
    pub earth_seed: Option<EarthSeed>,
    pub earth_telemetry: EarthTelemetryCache,
    on_demand: OnDemandDetailCache,
    utility_sync_epoch: u64,
    daily_sync_epoch: u64,
    utility_generation: u64,
    logistics_generation: u64,
}

impl Default for SceneState {
    fn default() -> Self {
        Self::new()
    }
}

impl SceneState {
    /// Builds the Solar System ECS world, hydrating Earth 32k if `.soseed` + `.soworld` +
    /// `earth_countries.ron` are all present, or falling back gracefully to `EarthSeed`-only.
    pub fn new() -> Self {
        let bundle = load_earth_32k_bundle_if_present();
        Self::from_earth_bundle(bundle.as_ref())
    }

    /// Builds `SceneState` from an optional preloaded `Earth32kSeedBundle`.
    pub fn from_earth_bundle(bundle: Option<&Earth32kSeedBundle>) -> Self {
        let catalog = first_pass_solar_system();
        let earth_seed = bundle
            .map(|b| b.earth_seed.clone())
            .or_else(load_earth_seed_if_present);
        let (bodies, snapshots, id_to_index) = build_body_tables(&catalog, earth_seed.as_ref());
        let world = SimWorldHandle::new_with_earth_bundle(catalog, bundle);
        let earth_telemetry = match bundle {
            Some(b) => build_hydrated_earth_telemetry(b, world.has_utility_solver()),
            None => build_fallback_earth_telemetry(earth_seed.as_ref()),
        };

        let mut state = Self {
            world,
            bodies,
            snapshots,
            id_to_index,
            earth_seed,
            earth_telemetry,
            on_demand: OnDemandDetailCache::default(),
            utility_sync_epoch: 0,
            daily_sync_epoch: 0,
            utility_generation: 0,
            logistics_generation: 0,
        };
        state.sync_snapshots_from_world();
        state.sync_utility_telemetry_if_needed();
        state.sync_logistics_telemetry();
        state.sync_society_telemetry();
        state
    }

    /// Advances `SimClock`, body ephemeris positions, capped hourly utility sub-steps, and daily economy/logistics.
    pub fn step(&mut self, real_dt_sec: f64) {
        if let Err(err) = self.world.step(real_dt_sec) {
            log::warn!("simulation step error: {err}");
        }
        self.sync_snapshots_from_world();
        self.sync_utility_telemetry_if_needed();
        self.sync_daily_telemetry_if_needed();
    }

    /// Advances exact simulated hours deterministically (bypassing the per-frame 24-hour cap),
    /// preserving the caller's pause flag and time scale afterward.
    pub fn step_fixed_hours(&mut self, hours: u32) -> Result<(), SimError> {
        let saved = self.clock();
        if saved.paused {
            self.toggle_pause();
        }
        self.set_time_scale(1.0)?;
        for _ in 0..hours {
            self.world.step(HOURLY_TICK_SEC)?;
        }
        self.set_time_scale(saved.time_scale)?;
        if saved.paused {
            self.toggle_pause();
        }
        self.sync_snapshots_from_world();
        self.sync_utility_telemetry_if_needed();
        self.sync_daily_telemetry_if_needed();
        Ok(())
    }

    /// Computes the canonical deterministic FNV-1a hash of the live `sim_core` ECS world.
    pub fn compute_state_hash(&mut self) -> u64 {
        self.world.compute_state_hash()
    }

    pub fn clock(&self) -> SimClock {
        self.world.clock()
    }

    pub fn utility_step_epoch(&self) -> u64 {
        self.world.utility_step_epoch()
    }

    pub fn daily_step_epoch(&self) -> u64 {
        self.world.daily_step_epoch()
    }

    /// Monotonic counter bumped whenever Earth utility telemetry is refreshed.
    pub fn utility_generation(&self) -> u64 {
        self.utility_generation
    }

    /// Monotonic counter bumped whenever Earth logistics/potential/recipe telemetry is refreshed.
    pub fn logistics_generation(&self) -> u64 {
        self.logistics_generation
    }

    #[cfg(test)]
    pub fn enable_default_daily_solvers_for_test(&mut self) {
        self.world.enable_default_daily_solvers_for_test();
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

    pub fn sun_pos_km(&self) -> DVec3 {
        self.index_of(SUN_ID)
            .map_or(DVec3::ZERO, |idx| self.snapshots[idx].heliocentric_km)
    }

    /// Computes live body-local solar vector, distance in AU, and parent eclipse factor.
    pub fn body_solar_frame(&self, body_idx: usize) -> BodySolarFrame {
        let body = &self.bodies[body_idx].node;
        let snap = &self.snapshots[body_idx];
        let parent_occluder = body
            .parent_id
            .and_then(|pid| self.index_of(pid))
            .filter(|&pidx| self.bodies[pidx].node.kind != BodyKind::Star)
            .map(|pidx| {
                (
                    self.snapshots[pidx].heliocentric_km,
                    self.bodies[pidx].node.radius_km,
                )
            });
        compute_body_solar_frame(
            body.kind,
            snap.heliocentric_km,
            snap.orientation,
            self.sun_pos_km(),
            parent_occluder,
        )
    }

    pub fn body_pos_and_radius(&self, id: AstroNodeId) -> Option<(DVec3, f64)> {
        let idx = self.index_of(id)?;
        Some((
            self.snapshots[idx].heliocentric_km,
            self.bodies[idx].node.radius_km,
        ))
    }

    /// Updates each body's `visible_lod_count` for the current camera and viewport.
    #[cfg(test)]
    pub fn update_lod_counts(&mut self, camera: &RteCamera, viewport_px: Vec2) {
        self.update_lod_counts_with_radar(camera, viewport_px, None);
    }

    /// Updates each body's `visible_lod_count`, blending the focused body toward full-sphere Radar LOD.
    pub fn update_lod_counts_with_radar(
        &mut self,
        camera: &RteCamera,
        viewport_px: Vec2,
        radar: Option<&RadarViewState>,
    ) {
        let eye_km = camera.eye_pos_km();
        let engaged_radar = radar.filter(|r| r.is_engaged());
        for (body, snap) in self.bodies.iter().zip(self.snapshots.iter_mut()) {
            let r_km = body.node.radius_km;
            let node_count = body.node.node_count;
            if let Some(r) = engaged_radar
                && body.node.id == camera.focus_body
            {
                let k_3d = compute_surface_lod_count(
                    r_km,
                    r.saved_3d_distance_km.max(r_km * 1.05),
                    viewport_px.y,
                    camera.fov_y_rad,
                    DEFAULT_MIN_SPACING_PX,
                    node_count,
                );
                let k_radar = compute_radar_lod_count(
                    r_km,
                    r.radar_distance_km(viewport_px, camera.fov_y_rad),
                    viewport_px.y,
                    camera.fov_y_rad,
                    DEFAULT_MIN_SPACING_PX,
                    node_count,
                );
                let t = r.eased_unwrap_t();
                snap.visible_lod_count = (f64::from(k_3d)
                    + (f64::from(k_radar) - f64::from(k_3d)) * t)
                    .round()
                    .clamp(0.0, f64::from(node_count)) as u32;
            } else {
                let dist_km = (snap.heliocentric_km - eye_km).length();
                snap.visible_lod_count = compute_surface_lod_count(
                    r_km,
                    dist_km,
                    viewport_px.y,
                    camera.fov_y_rad,
                    DEFAULT_MIN_SPACING_PX,
                    node_count,
                );
            }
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

    fn sync_utility_telemetry_if_needed(&mut self) {
        let epoch = self.world.utility_step_epoch();
        if epoch == self.utility_sync_epoch {
            return;
        }
        if self.world.read_earth_utility_snapshots(
            &mut self.earth_telemetry.utility_snapshots,
            &mut self.earth_telemetry.power,
        ) {
            self.utility_sync_epoch = epoch;
            self.utility_generation = self.utility_generation.wrapping_add(1);
        }
    }

    fn sync_daily_telemetry_if_needed(&mut self) {
        let epoch = self.world.daily_step_epoch();
        if epoch == self.daily_sync_epoch {
            return;
        }
        self.sync_logistics_telemetry();
        self.sync_society_telemetry();
        self.daily_sync_epoch = epoch;
    }

    /// Refreshes Earth's Layer 2 logistics overlay, daily flows, potentials, and recipe caches.
    pub fn sync_logistics_telemetry(&mut self) {
        let snap_ctx = self.id_to_index.get(&sim_data::EARTH_ID).map(|&idx| {
            let b = &self.bodies[idx];
            (b.unit_positions.as_slice(), &b.spatial_grid, b.node.radius_km)
        });
        self.world.read_earth_logistics_snapshots(
            snap_ctx,
            &mut self.earth_telemetry.logistics,
            &mut self.earth_telemetry.node_logistics,
            &mut self.earth_telemetry.potentials,
            &mut self.earth_telemetry.recipes,
        );
        self.logistics_generation = self.logistics_generation.wrapping_add(1);
    }

    /// Refreshes Earth's per-node `CohortGrid` snapshots, `Organisation` caches, and summaries.
    pub fn sync_society_telemetry(&mut self) {
        self.world.read_earth_society_snapshots(
            &mut self.earth_telemetry.node_cohorts,
            &mut self.earth_telemetry.orgs,
            &mut self.earth_telemetry.macro_summary,
            &mut self.earth_telemetry.agents,
            &mut self.earth_telemetry.governance_summary,
        );
    }

    /// Ensures the cached `CohortGridSnapshot` matches `(target, daily_step_epoch)`.
    pub fn ensure_cohort_grid_detail(&mut self, target: MatrixTarget) -> Option<&CohortGridSnapshot> {
        let epoch = self.world.daily_step_epoch();
        if !self.on_demand.matches_cohort_grid(target, epoch) {
            let snap = self.world.read_cohort_grid_detail(target)?;
            self.on_demand.store_cohort_grid(target, epoch, snap);
        }
        self.on_demand.cohort_grid()
    }

    /// Ensures the cached `NodeEconomyDetail` matches `(node_id, daily_step_epoch)`.
    pub fn ensure_node_economy_detail(&mut self, node_id: SurfaceNodeId) -> Option<&NodeEconomyDetail> {
        let epoch = self.world.daily_step_epoch();
        if !self.on_demand.matches_node_economy(node_id, epoch) {
            let snap = self.world.read_node_economy_detail(node_id)?;
            self.on_demand.store_node_economy(node_id, epoch, snap);
        }
        self.on_demand.node_economy()
    }

    /// Ensures the cached `OrgEconomySummary` matches `(org_id, daily_step_epoch)`.
    pub fn ensure_org_economy_summary(&mut self, org_id: OrganisationId) -> Option<&OrgEconomySummary> {
        let epoch = self.world.daily_step_epoch();
        if !self.on_demand.matches_org_economy(org_id, epoch) {
            let snap = self.world.read_org_economy_summary(org_id)?;
            self.on_demand.store_org_economy(org_id, epoch, snap);
        }
        self.on_demand.org_economy()
    }

    /// Ensures the cached `OrgDetail` matches `(org_id, daily_step_epoch)`.
    pub fn ensure_org_detail(&mut self, org_id: OrganisationId) -> Option<&OrgDetail> {
        let epoch = self.world.daily_step_epoch();
        if !self.on_demand.matches_org_detail(org_id, epoch) {
            let snap = self.world.read_org_detail(org_id)?;
            self.on_demand.store_org_detail(org_id, epoch, snap);
        }
        self.on_demand.org_detail()
    }

    pub fn cached_cohort_grid_detail(&self) -> Option<&CohortGridSnapshot> {
        self.on_demand.cohort_grid()
    }

    pub fn cached_node_economy_detail(&self) -> Option<&NodeEconomyDetail> {
        self.on_demand.node_economy()
    }

    pub fn cached_org_economy_summary(&self) -> Option<&OrgEconomySummary> {
        self.on_demand.org_economy()
    }

    pub fn cached_org_detail(&self) -> Option<&OrgDetail> {
        self.on_demand.org_detail()
    }
}
