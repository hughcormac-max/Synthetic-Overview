//! Dirty-keyed CPU caches for Earth chain isolation, flow dashes, idle dots, and base node colors.

use sim_core::{RESOURCE_CATEGORY_COUNT, TelemetryLens};
use sim_data::EARTH_ID;

use crate::corridors::{PrecomputedIdleDotLocal, build_earth_idle_dots_local};
use crate::flow_chain::{ChainIsolationMask, compute_chain_isolation_mask};
use crate::flow_dashes::{PrecomputedDashLocal, build_earth_flow_dashes_local};
use crate::lenses::{
    DARK_LAND_RGB, DARK_OCEAN_RGB, POTENTIAL_INACTIVE_RGB, apply_geo_overlay_dim,
    potential_ratio_color,
};
use crate::overlay_state::{ChainIsolationMode, OverlayState, PotentialMetric, TierFilter};
use crate::scene::SceneState;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ChainCacheKey {
    logistics_gen: u64,
    utility_gen: u64,
    corr_len: usize,
    feeder_len: usize,
    power_len: usize,
    show_logistics: bool,
    show_power: bool,
    resource_enabled: [bool; RESOURCE_CATEGORY_COUNT],
    tier_filter: TierFilter,
    chain_isolation: ChainIsolationMode,
    selected_earth_node: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DashCacheKey {
    chain_key: ChainCacheKey,
    combine_resources: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IdleDotCacheKey {
    logistics_gen: u64,
    utility_gen: u64,
    corr_len: usize,
    power_len: usize,
    show_logistics: bool,
    show_power: bool,
    chain_isolation: ChainIsolationMode,
    selected_earth_node: Option<u32>,
    resource_enabled: [bool; RESOURCE_CATEGORY_COUNT],
    tier_filter: TierFilter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NodeColorCacheKey {
    logistics_gen: u64,
    lens: TelemetryLens,
    potential_metric: PotentialMetric,
    resource_enabled: [bool; RESOURCE_CATEGORY_COUNT],
    tier_filter: TierFilter,
    has_active_flow: bool,
    earth_lod_len: usize,
}

/// Lightweight telemetry counters tracking steady-state cache reuse.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OverlayCacheStats {
    pub chain_hits: u64,
    pub chain_rebuilds: u64,
    pub dash_hits: u64,
    pub dash_rebuilds: u64,
    pub idle_dot_hits: u64,
    pub idle_dot_rebuilds: u64,
    pub node_color_hits: u64,
    pub node_color_rebuilds: u64,
}

/// Holds dirty-keyed body-local Earth overlay caches so camera orbit/zoom frames stay O(visible).
#[derive(Debug, Default)]
pub struct OverlayRenderCache {
    chain_key: Option<ChainCacheKey>,
    pub chain_mask: ChainIsolationMask,
    dash_key: Option<DashCacheKey>,
    pub dashes_local: Vec<PrecomputedDashLocal>,
    idle_dot_key: Option<IdleDotCacheKey>,
    pub idle_dots_local: Vec<PrecomputedIdleDotLocal>,
    node_color_key: Option<NodeColorCacheKey>,
    pub earth_lod_base_rgb: Vec<[f32; 3]>,
    pub stats: OverlayCacheStats,
}

impl OverlayRenderCache {
    /// Refreshes any stale Earth overlay caches for `(scene, lens, overlays, selected_earth_node)`.
    pub fn ensure_synced(
        &mut self,
        scene: &SceneState,
        lens: TelemetryLens,
        overlays: &OverlayState,
        selected_earth_node: Option<u32>,
    ) {
        let Some(earth_idx) = scene.index_of(EARTH_ID) else {
            return;
        };
        let earth_body = &scene.bodies[earth_idx];
        let tel = &scene.earth_telemetry;
        let logistics_gen = scene.logistics_generation();
        let utility_gen = scene.utility_generation();

        let next_chain_key = ChainCacheKey {
            logistics_gen,
            utility_gen,
            corr_len: tel.logistics.corridors.len(),
            feeder_len: tel.logistics.feeder_flows.len(),
            power_len: tel.power.edges.len(),
            show_logistics: overlays.show_logistics,
            show_power: overlays.show_power,
            resource_enabled: overlays.resource_enabled,
            tier_filter: overlays.tier_filter,
            chain_isolation: overlays.chain_isolation,
            selected_earth_node,
        };
        let chain_dirty = self.chain_key.as_ref() != Some(&next_chain_key);
        if chain_dirty {
            self.chain_mask = compute_chain_isolation_mask(
                selected_earth_node,
                overlays,
                &tel.logistics,
                &tel.power,
                &tel.recipes,
            );
            self.chain_key = Some(next_chain_key.clone());
            self.stats.chain_rebuilds += 1;
        } else {
            self.stats.chain_hits += 1;
        }

        let next_dash_key = DashCacheKey {
            chain_key: next_chain_key,
            combine_resources: overlays.combine_resources,
        };
        if chain_dirty || self.dash_key.as_ref() != Some(&next_dash_key) {
            build_earth_flow_dashes_local(
                &mut self.dashes_local,
                overlays,
                &tel.logistics,
                &tel.power,
                &self.chain_mask,
                &earth_body.unit_positions,
                earth_body.node.radius_km,
            );
            self.dash_key = Some(next_dash_key);
            self.stats.dash_rebuilds += 1;
        } else {
            self.stats.dash_hits += 1;
        }

        let next_idle_key = IdleDotCacheKey {
            logistics_gen,
            utility_gen,
            corr_len: tel.logistics.corridors.len(),
            power_len: tel.power.edges.len(),
            show_logistics: overlays.show_logistics,
            show_power: overlays.show_power,
            chain_isolation: overlays.chain_isolation,
            selected_earth_node,
            resource_enabled: overlays.resource_enabled,
            tier_filter: overlays.tier_filter,
        };
        if chain_dirty || self.idle_dot_key.as_ref() != Some(&next_idle_key) {
            build_earth_idle_dots_local(
                &mut self.idle_dots_local,
                &tel.logistics,
                &tel.power,
                &self.chain_mask,
                &earth_body.unit_positions,
                earth_body.node.radius_km,
                overlays,
            );
            self.idle_dot_key = Some(next_idle_key);
            self.stats.idle_dot_rebuilds += 1;
        } else {
            self.stats.idle_dot_hits += 1;
        }

        let has_active_flow = overlays.has_active_flow_overlay();
        let next_color_key = NodeColorCacheKey {
            logistics_gen,
            lens,
            potential_metric: overlays.potential_metric,
            resource_enabled: overlays.resource_enabled,
            tier_filter: overlays.tier_filter,
            has_active_flow,
            earth_lod_len: earth_body.lod_node_indices.len(),
        };
        if self.node_color_key.as_ref() == Some(&next_color_key) {
            self.stats.node_color_hits += 1;
        } else {
            self.rebuild_earth_lod_base_rgb(scene, earth_idx, lens, overlays, has_active_flow);
            self.node_color_key = Some(next_color_key);
            self.stats.node_color_rebuilds += 1;
        }
    }

    fn rebuild_earth_lod_base_rgb(
        &mut self,
        scene: &SceneState,
        earth_idx: usize,
        lens: TelemetryLens,
        overlays: &OverlayState,
        has_active_flow: bool,
    ) {
        let body = &scene.bodies[earth_idx];
        let tel = &scene.earth_telemetry;
        let len = body.lod_node_indices.len();
        self.earth_lod_base_rgb.clear();
        self.earth_lod_base_rgb.reserve(len);

        for rank in 0..len {
            let node_index = body.lod_node_indices[rank];
            let meta = tel.node_meta.get(node_index as usize);
            let rgb = match lens {
                TelemetryLens::Geography => {
                    let geo = body.lod_geo_rgb[rank];
                    if has_active_flow { apply_geo_overlay_dim(geo) } else { geo }
                }
                TelemetryLens::Potential => {
                    let ratio = tel.potentials.evaluate_node_ratio(
                        node_index as usize,
                        overlays.potential_metric,
                        &overlays.resource_enabled,
                        overlays.tier_filter,
                    );
                    if let Some(m) = meta
                        && m.land_fraction < 0.5
                        && ratio.is_none()
                    {
                        POTENTIAL_INACTIVE_RGB
                    } else {
                        potential_ratio_color(ratio)
                    }
                }
                TelemetryLens::DarkNeutral => meta.map_or(DARK_LAND_RGB, |m| {
                    if m.land_fraction < 0.5 { DARK_OCEAN_RGB } else { DARK_LAND_RGB }
                }),
            };
            self.earth_lod_base_rgb.push(rgb);
        }
    }
}
