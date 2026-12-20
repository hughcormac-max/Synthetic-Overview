//! Focused unit tests for zoom-scaled dots, Fibonacci-snapped lifted `AirCargo`,
//! co-directional lane offsets, `Combine` superposition, chain isolation, and Radar dashes.

use std::f64::consts::PI;

use glam::{DQuat, DVec3};
use sim_core::{
    CommodityId, CommodityTier, CorridorId, EARTH_NODE_COUNT, EARTH_RADIUS_KM, ResourceCategory,
    TransportMode, compute_progressive_lod_order, generate_fibonacci_lattice,
};
use sim_data::{EARTH_ID, lat_lon_deg_to_unit_pos};

use crate::corridors::{AIR_CORRIDOR_LIFT, append_earth_corridor_dots};
use crate::flow_chain::{ChainIsolationMask, compute_chain_isolation_mask};
use crate::flow_dashes::{
    CO_DIRECTIONAL_LANE_SPACING_PX, CO_DIRECTIONAL_THRESHOLD_RAD, append_earth_flow_dashes_radar,
    assign_codirectional_lane_offsets,
};
use crate::logistics_cache::{
    CachedCorridor, CachedFeederFlow, CorridorCommodityFlow, LogisticsOverlayCache,
    snap_air_cargo_path_nodes,
};
use crate::overlay_caches::{CachedPowerEdge, EarthRecipeCache, NodeRecipeBitmask, PowerOverlayCache};
use crate::overlay_state::{
    COMBINED_TRUNK_RGB, ChainIsolationMode, OverlayState, resource_category_rgb,
};
use crate::radar::RadarViewState;
use crate::radar_render::RadarRenderContext;
use crate::renderer::PointInstance;
use crate::scene_render::{
    SURFACE_NODE_DOT_SIZE_PX, SURFACE_NODE_MAX_DOT_SIZE_PX, compute_surface_dot_size_px,
};
use crate::spatial_grid::BodySpatialGrid;

fn cid(cat: ResourceCategory) -> CommodityId {
    CommodityId::new(cat, CommodityTier::T1)
}

#[test]
fn zoom_dot_size_scales_smoothly_and_respects_floor_cap_and_radar() {
    let fov = 45.0_f32.to_radians();
    // Orbital view with dense nodes stays at 2.0 px floor.
    let orbital = compute_surface_dot_size_px(EARTH_RADIUS_KM, 30_000.0, 900.0, fov, 24_000, 0.0);
    assert!((orbital - SURFACE_NODE_DOT_SIZE_PX).abs() < 1.0e-5);

    // Zoomed-in regional view grows above 2.0 px and stays <= 7.5 px max.
    let mid = compute_surface_dot_size_px(EARTH_RADIUS_KM, 12_000.0, 900.0, fov, 32_000, 0.0);
    let close = compute_surface_dot_size_px(EARTH_RADIUS_KM, 7_200.0, 900.0, fov, 32_000, 0.0);
    assert!(mid >= SURFACE_NODE_DOT_SIZE_PX);
    assert!(close >= mid);
    assert!(close <= SURFACE_NODE_MAX_DOT_SIZE_PX + 1.0e-5);

    // Verify 0.45 * node_spacing_px cap holds.
    let r_px = (EARTH_RADIUS_KM / 10_000.0) * (900.0 / (2.0 * f64::from((fov * 0.5).tan())));
    let spacing_px = (2.0 * PI * r_px * r_px / 32_000.0).sqrt();
    let s = compute_surface_dot_size_px(EARTH_RADIUS_KM, 10_000.0, 900.0, fov, 32_000, 0.0);
    assert!(f64::from(s) <= spacing_px * 0.45 + 1.0e-3 || s == SURFACE_NODE_DOT_SIZE_PX);

    // Radar morph expands effective area (same k spreads over PI^3*r^2 vs 2*PI*r^2).
    let r_3d = compute_surface_dot_size_px(EARTH_RADIUS_KM, 22_000.0, 900.0, fov, 16_000, 0.0);
    let r_radar = compute_surface_dot_size_px(EARTH_RADIUS_KM, 22_000.0, 900.0, fov, 16_000, 1.0);
    assert!(r_radar >= r_3d);
    assert!(r_radar <= SURFACE_NODE_MAX_DOT_SIZE_PX + 1.0e-5);
}

#[test]
fn air_cargo_snaps_to_fibonacci_nodes_and_lifts_mid_arc() {
    let lattice = generate_fibonacci_lattice(2_500);
    let lod = compute_progressive_lod_order(&lattice);
    let grid = BodySpatialGrid::from_lod_order(&lattice, &lod);

    let origin = 100u32;
    let dest = 900u32;
    let snapped = snap_air_cargo_path_nodes(origin, dest, &lattice, &grid, EARTH_RADIUS_KM);
    assert!(snapped.len() > 2, "long-haul AirCargo should snap through intermediate nodes");
    assert_eq!(snapped.first().copied(), Some(origin));
    assert_eq!(snapped.last().copied(), Some(dest));
    assert!(snapped.windows(2).all(|w| w[0] != w[1]), "consecutive duplicates must be stripped");

    let overlay = LogisticsOverlayCache {
        corridors: vec![CachedCorridor {
            id: CorridorId(42),
            mode: TransportMode::AirCargo,
            origin_node: origin,
            dest_node: dest,
            path_nodes: snapped,
            distance_km: 8_000.0,
            delay_days: 1,
            in_transit_kt: 5.0,
            flows: Vec::new(),
        }],
        ..LogisticsOverlayCache::default()
    };
    let eye = (lattice[origin as usize] + lattice[dest as usize]).normalize() * (EARTH_RADIUS_KM * 4.0);
    let mut dots: Vec<PointInstance> = Vec::new();
    append_earth_corridor_dots(&mut dots, &overlay, &lattice, DVec3::ZERO, EARTH_RADIUS_KM, DQuat::IDENTITY, eye);
    assert!(dots.len() > 5);
    let max_ratio = dots
        .iter()
        .map(|d| (DVec3::from(d.pos_rte.map(f64::from)) + eye).length() / EARTH_RADIUS_KM)
        .fold(0.0_f64, f64::max);
    assert!(
        (max_ratio - AIR_CORRIDOR_LIFT).abs() < 8.0e-4,
        "snapped AirCargo arc apex expected ~{AIR_CORRIDOR_LIFT}, got {max_ratio}"
    );
}

#[test]
fn codirectional_lane_offsets_separate_close_bearings_including_wraparound_only() {
    // 355 deg and 4 deg are 9 deg apart across 0/360 wrap -> must offset symmetrically.
    let wrap = [355.0_f64.to_radians(), 4.0_f64.to_radians()];
    let off_wrap = assign_codirectional_lane_offsets(&wrap, CO_DIRECTIONAL_THRESHOLD_RAD, CO_DIRECTIONAL_LANE_SPACING_PX);
    assert!((off_wrap[0].abs() - CO_DIRECTIONAL_LANE_SPACING_PX * 0.5).abs() < 1.0e-5);
    assert!((off_wrap[1].abs() - CO_DIRECTIONAL_LANE_SPACING_PX * 0.5).abs() < 1.0e-5);
    assert!((off_wrap[0] + off_wrap[1]).abs() < 1.0e-5);

    // Three fanned vectors (0, 90, 210 deg) -> strictly zero offset on all.
    let fanned = [0.0_f64, 90.0_f64.to_radians(), 210.0_f64.to_radians()];
    let off_fanned = assign_codirectional_lane_offsets(&fanned, CO_DIRECTIONAL_THRESHOLD_RAD, CO_DIRECTIONAL_LANE_SPACING_PX);
    assert!(off_fanned.iter().all(|&o| o == 0.0));

    // Mixed: two co-directional (20, 25 deg) + one fanned (140 deg).
    let mixed = [20.0_f64.to_radians(), 25.0_f64.to_radians(), 140.0_f64.to_radians()];
    let off_mixed = assign_codirectional_lane_offsets(&mixed, CO_DIRECTIONAL_THRESHOLD_RAD, CO_DIRECTIONAL_LANE_SPACING_PX);
    assert!(off_mixed[0].abs() > 0.5 && off_mixed[1].abs() > 0.5);
    assert!(off_mixed[2].abs() < 1.0e-6);
}

#[test]
fn combine_vs_separate_resource_dashes_power_signs_and_radar_antipodal_fade() {
    let units = vec![
        lat_lon_deg_to_unit_pos(0.0, 0.0),
        lat_lon_deg_to_unit_pos(0.0, 10.0),
        lat_lon_deg_to_unit_pos(0.0, 178.0),
        lat_lon_deg_to_unit_pos(0.0, 179.0),
    ];
    let logistics = LogisticsOverlayCache {
        corridors: vec![
            CachedCorridor {
                id: CorridorId(1),
                mode: TransportMode::Rail,
                origin_node: 0,
                dest_node: 1,
                path_nodes: vec![0, 1],
                distance_km: 1_100.0,
                delay_days: 1,
                in_transit_kt: 50.0,
                flows: vec![
                    CorridorCommodityFlow { commodity: cid(ResourceCategory::Ore), forward_kt: 30.0, reverse_kt: 0.0 },
                    CorridorCommodityFlow { commodity: cid(ResourceCategory::Fuel), forward_kt: 20.0, reverse_kt: 0.0 },
                ],
            },
            CachedCorridor {
                id: CorridorId(2),
                mode: TransportMode::Rail,
                origin_node: 2,
                dest_node: 3,
                path_nodes: vec![2, 3],
                distance_km: 110.0,
                delay_days: 1,
                in_transit_kt: 10.0,
                flows: vec![CorridorCommodityFlow {
                    commodity: cid(ResourceCategory::Metal),
                    forward_kt: 10.0,
                    reverse_kt: 0.0,
                }],
            },
        ],
        feeder_flows: vec![CachedFeederFlow {
            origin: 1,
            dest: 0,
            commodity: cid(ResourceCategory::Food),
            mass_kt: 5.0,
        }],
        ..LogisticsOverlayCache::default()
    };
    let power = PowerOverlayCache {
        edges: vec![CachedPowerEdge {
            corridor_id: CorridorId(99),
            node_a: 0,
            node_b: 1,
            flow_gw: -12.0, // flows 1 -> 0
            capacity_gw: 50.0,
            operational: true,
        }],
    };
    let eye = DVec3::new(EARTH_RADIUS_KM * 4.0, 0.0, 0.0);
    let mask = ChainIsolationMask::default();

    // Combine = true: node 0 emits 1 combined trunk dash with zero lane offset.
    let mut ov = OverlayState { combine_resources: true, show_power: false, ..OverlayState::default() };
    let mut combined = Vec::new();
    append_earth_flow_dashes_radar(&mut combined, &ov, &logistics, &power, &mask, &units, DVec3::ZERO, EARTH_RADIUS_KM, DQuat::IDENTITY, eye, None);
    let n0_pos = ((units[0] * (EARTH_RADIUS_KM * 1.003)) - eye).as_vec3();
    let n0_combined: Vec<_> = combined.iter().filter(|d| (glam::Vec3::from(d.anchor_rte) - n0_pos).length() < 5.0).collect();
    assert_eq!(n0_combined.len(), 1);
    assert!(n0_combined[0].perp_offset_px.abs() < 1.0e-6);
    assert!((n0_combined[0].color_rgba[0] - COMBINED_TRUNK_RGB[0]).abs() < 1.0e-5);

    // Combine = false: node 0 emits 2 co-directional colored trunk dashes with non-zero lane offsets; feeder is softer.
    ov.combine_resources = false;
    let mut separate = Vec::new();
    append_earth_flow_dashes_radar(&mut separate, &ov, &logistics, &power, &mask, &units, DVec3::ZERO, EARTH_RADIUS_KM, DQuat::IDENTITY, eye, None);
    let n0_sep: Vec<_> = separate.iter().filter(|d| (glam::Vec3::from(d.anchor_rte) - n0_pos).length() < 5.0).collect();
    assert_eq!(n0_sep.len(), 2);
    assert!(n0_sep.iter().all(|d| d.perp_offset_px.abs() > 0.5));
    let n1_pos = ((units[1] * (EARTH_RADIUS_KM * 1.003)) - eye).as_vec3();
    let n1_feeder = separate.iter().find(|d| (glam::Vec3::from(d.anchor_rte) - n1_pos).length() < 5.0).expect("feeder dash");
    assert!(n0_sep[0].color_rgba[3] > n1_feeder.color_rgba[3], "trunk dashes must be brighter than feeders");
    let ore_rgb = resource_category_rgb(ResourceCategory::Ore);
    assert!(n0_sep.iter().any(|d| (d.color_rgba[0] - ore_rgb[0]).abs() < 1.0e-5));

    // Power-only: negative flow_gw anchors at node_b (node 1), not node 0.
    let ov_pwr = OverlayState { show_logistics: false, show_power: true, ..OverlayState::default() };
    let mut pwr_dashes = Vec::new();
    append_earth_flow_dashes_radar(&mut pwr_dashes, &ov_pwr, &logistics, &power, &mask, &units, DVec3::ZERO, EARTH_RADIUS_KM, DQuat::IDENTITY, eye, None);
    assert_eq!(pwr_dashes.len(), 1);
    assert!((glam::Vec3::from(pwr_dashes[0].anchor_rte) - n1_pos).length() < 5.0);

    // Radar Mode: zeroes normal_world and skips node 2 at 178 deg (>= 176 deg antipodal cutoff).
    let mut radar = RadarViewState::new(EARTH_ID, EARTH_RADIUS_KM);
    radar.enter(EARTH_ID, EARTH_RADIUS_KM, Some(0), DVec3::X, EARTH_RADIUS_KM * 4.0);
    radar.unwrap_t = 1.0;
    let cam = crate::camera::RteCamera::for_body(EARTH_ID, EARTH_RADIUS_KM * 4.0);
    let rctx = RadarRenderContext {
        radar: &radar,
        morph: 1.0,
        basis: cam.basis(),
        focus_pos_km: DVec3::ZERO,
        eye_km: eye,
    };
    let mut radar_dashes = Vec::new();
    append_earth_flow_dashes_radar(&mut radar_dashes, &ov, &logistics, &power, &mask, &units, DVec3::ZERO, EARTH_RADIUS_KM, DQuat::IDENTITY, eye, Some(&rctx));
    assert!(!radar_dashes.is_empty());
    assert!(radar_dashes.iter().all(|d| d.normal_world == [0.0, 0.0, 0.0]));
    // Only nodes 0 and 1 should survive (node 2 at 178 deg is culled).
    assert_eq!(radar_dashes.len(), 3);
}

#[test]
fn chain_isolation_modes_off_one_hop_and_full_chain_with_recipes_and_power() {
    // Chain: 0 --(Ore)--> 1 [produces Metal from Ore] --(Metal)--> 2 [selected] --(Goods)--> 3
    // Unrelated: 10 --(Ore)--> 11
    let logistics = LogisticsOverlayCache {
        corridors: vec![
            CachedCorridor {
                id: CorridorId(1),
                mode: TransportMode::Rail,
                origin_node: 0,
                dest_node: 1,
                path_nodes: vec![0, 1],
                distance_km: 500.0,
                delay_days: 1,
                in_transit_kt: 10.0,
                flows: vec![CorridorCommodityFlow { commodity: cid(ResourceCategory::Ore), forward_kt: 10.0, reverse_kt: 0.0 }],
            },
            CachedCorridor {
                id: CorridorId(2),
                mode: TransportMode::Rail,
                origin_node: 1,
                dest_node: 2,
                path_nodes: vec![1, 2],
                distance_km: 500.0,
                delay_days: 1,
                in_transit_kt: 10.0,
                flows: vec![CorridorCommodityFlow { commodity: cid(ResourceCategory::Metal), forward_kt: 10.0, reverse_kt: 0.0 }],
            },
            CachedCorridor {
                id: CorridorId(3),
                mode: TransportMode::Rail,
                origin_node: 2,
                dest_node: 3,
                path_nodes: vec![2, 3],
                distance_km: 500.0,
                delay_days: 1,
                in_transit_kt: 10.0,
                flows: vec![CorridorCommodityFlow { commodity: cid(ResourceCategory::Goods), forward_kt: 10.0, reverse_kt: 0.0 }],
            },
            CachedCorridor {
                id: CorridorId(4),
                mode: TransportMode::Rail,
                origin_node: 10,
                dest_node: 11,
                path_nodes: vec![10, 11],
                distance_km: 500.0,
                delay_days: 1,
                in_transit_kt: 10.0,
                flows: vec![CorridorCommodityFlow { commodity: cid(ResourceCategory::Ore), forward_kt: 10.0, reverse_kt: 0.0 }],
            },
        ],
        ..LogisticsOverlayCache::default()
    };
    let power = PowerOverlayCache {
        edges: vec![
            CachedPowerEdge { corridor_id: CorridorId(100), node_a: 0, node_b: 1, flow_gw: 5.0, capacity_gw: 20.0, operational: true },
            CachedPowerEdge { corridor_id: CorridorId(101), node_a: 1, node_b: 2, flow_gw: 5.0, capacity_gw: 20.0, operational: true },
            CachedPowerEdge { corridor_id: CorridorId(102), node_a: 10, node_b: 11, flow_gw: 5.0, capacity_gw: 20.0, operational: true },
        ],
    };
    let mut recipes = EarthRecipeCache {
        nodes: vec![NodeRecipeBitmask::default(); EARTH_NODE_COUNT as usize],
        category_inputs: [0; 13],
        category_outputs: [0; 13],
    };
    recipes.category_inputs[ResourceCategory::Metal.index()] = 1u16 << ResourceCategory::Ore.index();
    recipes.nodes[1] = NodeRecipeBitmask {
        produced_mask: 1u16 << ResourceCategory::Metal.index(),
        consumed_mask: 1u16 << ResourceCategory::Ore.index(),
    };

    // Off: inactive, everything highlighted.
    let ov_off = OverlayState { chain_isolation: ChainIsolationMode::Off, show_power: true, ..OverlayState::default() };
    let m_off = compute_chain_isolation_mask(Some(2), &ov_off, &logistics, &power, &recipes);
    assert!(!m_off.active);
    assert!(m_off.corridor_highlighted(CorridorId(4)));

    // OneHop: corridors 2 & 3 and power edge 101 only.
    let ov_1 = OverlayState { chain_isolation: ChainIsolationMode::OneHop, show_power: true, ..OverlayState::default() };
    let m_1 = compute_chain_isolation_mask(Some(2), &ov_1, &logistics, &power, &recipes);
    assert!(m_1.active);
    assert!(m_1.corridor_highlighted(CorridorId(2)));
    assert!(m_1.corridor_highlighted(CorridorId(3)));
    assert!(!m_1.corridor_highlighted(CorridorId(1)));
    assert!(!m_1.corridor_highlighted(CorridorId(4)));
    assert!(m_1.power_edge_highlighted(CorridorId(101)));
    assert!(!m_1.power_edge_highlighted(CorridorId(100)));

    // FullChain: recipe expansion pulls upstream Ore corridor 1 AND upstream power edge 100, excluding 4 and 102.
    let ov_full = OverlayState { chain_isolation: ChainIsolationMode::FullChain, show_power: true, ..OverlayState::default() };
    let m_full = compute_chain_isolation_mask(Some(2), &ov_full, &logistics, &power, &recipes);
    assert!(m_full.corridor_highlighted(CorridorId(1)));
    assert!(m_full.corridor_highlighted(CorridorId(2)));
    assert!(m_full.corridor_highlighted(CorridorId(3)));
    assert!(!m_full.corridor_highlighted(CorridorId(4)));
    assert!(m_full.power_edge_highlighted(CorridorId(100)));
    assert!(m_full.power_edge_highlighted(CorridorId(101)));
    assert!(!m_full.power_edge_highlighted(CorridorId(102)));
}

#[test]
fn none_resource_selection_hides_all_logistics_flows_and_chain_highlights() {
    let units = vec![
        lat_lon_deg_to_unit_pos(0.0, 0.0),
        lat_lon_deg_to_unit_pos(0.0, 10.0),
    ];
    let logistics = LogisticsOverlayCache {
        corridors: vec![CachedCorridor {
            id: CorridorId(1),
            mode: TransportMode::Rail,
            origin_node: 0,
            dest_node: 1,
            path_nodes: vec![0, 1],
            distance_km: 1_100.0,
            delay_days: 1,
            in_transit_kt: 50.0,
            flows: vec![CorridorCommodityFlow {
                commodity: cid(ResourceCategory::Ore),
                forward_kt: 30.0,
                reverse_kt: 0.0,
            }],
        }],
        feeder_flows: vec![CachedFeederFlow {
            origin: 1,
            dest: 0,
            commodity: cid(ResourceCategory::Food),
            mass_kt: 5.0,
        }],
        ..LogisticsOverlayCache::default()
    };
    let power = PowerOverlayCache {
        edges: vec![CachedPowerEdge {
            corridor_id: CorridorId(99),
            node_a: 0,
            node_b: 1,
            flow_gw: 15.0,
            capacity_gw: 50.0,
            operational: true,
        }],
    };
    let recipes = EarthRecipeCache::default();
    let eye = DVec3::new(EARTH_RADIUS_KM * 4.0, 0.0, 0.0);

    // NONE resources, power off: zero dashes and has_active_flow_overlay() == false.
    let mut ov = OverlayState {
        show_logistics: true,
        show_power: false,
        combine_resources: true,
        chain_isolation: ChainIsolationMode::FullChain,
        ..OverlayState::default()
    };
    ov.set_all_resources(false);
    assert!(!ov.has_active_flow_overlay());

    let mask = compute_chain_isolation_mask(Some(0), &ov, &logistics, &power, &recipes);
    assert!(mask.active);
    assert!(!mask.corridor_highlighted(CorridorId(1)));
    assert!(!mask.feeder_highlighted(1, 0));

    let mut dashes = Vec::new();
    append_earth_flow_dashes_radar(
        &mut dashes, &ov, &logistics, &power, &mask, &units, DVec3::ZERO, EARTH_RADIUS_KM,
        DQuat::IDENTITY, eye, None,
    );
    assert!(dashes.is_empty(), "NONE must hide combined logistics dashes");

    ov.combine_resources = false;
    dashes.clear();
    append_earth_flow_dashes_radar(
        &mut dashes, &ov, &logistics, &power, &mask, &units, DVec3::ZERO, EARTH_RADIUS_KM,
        DQuat::IDENTITY, eye, None,
    );
    assert!(dashes.is_empty(), "NONE must hide separate logistics dashes");

    // Enabling POWER while resources remain NONE shows only the power dash.
    ov.show_power = true;
    assert!(ov.has_active_flow_overlay());
    let mask_pwr = compute_chain_isolation_mask(Some(0), &ov, &logistics, &power, &recipes);
    assert!(!mask_pwr.corridor_highlighted(CorridorId(1)));
    assert!(mask_pwr.power_edge_highlighted(CorridorId(99)));
    dashes.clear();
    append_earth_flow_dashes_radar(
        &mut dashes, &ov, &logistics, &power, &mask_pwr, &units, DVec3::ZERO, EARTH_RADIUS_KM,
        DQuat::IDENTITY, eye, None,
    );
    assert_eq!(dashes.len(), 1);
}

fn assert_draw_lists_close(a: &crate::renderer::FrameDrawLists, b: &crate::renderer::FrameDrawLists) {
    assert_eq!(a.points.len(), b.points.len());
    assert_eq!(a.dashes.len(), b.dashes.len());
    assert_eq!(a.icons.len(), b.icons.len());
    for (pa, pb) in a.points.iter().zip(b.points.iter()) {
        assert_eq!(pa.node_id, pb.node_id);
        for k in 0..3 {
            assert!((pa.pos_rte[k] - pb.pos_rte[k]).abs() < 1.0e-3);
        }
        for k in 0..4 {
            assert!((pa.color_rgba[k] - pb.color_rgba[k]).abs() < 1.0e-5);
        }
    }
    for (da, db) in a.dashes.iter().zip(b.dashes.iter()) {
        for k in 0..3 {
            assert!((da.anchor_rte[k] - db.anchor_rte[k]).abs() < 1.0e-3);
            assert!((da.tip_offset_rte[k] - db.tip_offset_rte[k]).abs() < 1.0e-3);
        }
        for k in 0..4 {
            assert!((da.color_rgba[k] - db.color_rgba[k]).abs() < 1.0e-5);
        }
    }
}

#[test]
fn overlay_render_cache_matches_stateless_and_hits_on_steady_state_frames() {
    use glam::Vec2;
    use sim_core::{SurfaceNodeId, TelemetryLens};

    use crate::camera::RteCamera;
    use crate::overlay_render_cache::OverlayRenderCache;
    use crate::picking::PickTarget;
    use crate::renderer::FrameDrawLists;
    use crate::scene::SceneState;
    use crate::scene_render::{build_draw_lists_with_radar, fill_draw_lists_with_radar_cached};

    let mut scene = SceneState::new();
    let (earth_pos, earth_r) = scene.body_pos_and_radius(EARTH_ID).expect("earth");
    let mut cam = RteCamera::for_body(EARTH_ID, earth_r * 3.0);
    cam.focus_pos_km = earth_pos;
    let vp = Vec2::new(1280.0, 720.0);
    scene.update_lod_counts(&cam, vp);
    let sel = Some(PickTarget::SurfaceNode(SurfaceNodeId { body_id: EARTH_ID, node_index: 0 }));
    let mut radar = RadarViewState::new(EARTH_ID, earth_r);
    radar.enter(EARTH_ID, earth_r, Some(0), DVec3::X, earth_r * 3.0);
    radar.unwrap_t = 1.0;

    let mut cache = OverlayRenderCache::default();
    let mut cached_lists = FrameDrawLists::default();
    let cases = [
        (TelemetryLens::Geography, OverlayState::default(), None),
        (TelemetryLens::Potential, OverlayState { combine_resources: false, ..OverlayState::default() }, None),
        (TelemetryLens::DarkNeutral, OverlayState {
            show_terminator: true, show_power: true, combine_resources: false,
            chain_isolation: ChainIsolationMode::OneHop, ..OverlayState::default()
        }, None),
        (TelemetryLens::DarkNeutral, OverlayState {
            show_power: true, chain_isolation: ChainIsolationMode::FullChain, ..OverlayState::default()
        }, Some(&radar)),
    ];

    for (lens, ov, maybe_radar) in cases {
        let stateless = build_draw_lists_with_radar(&scene, &cam, vp, lens, &ov, None, sel, maybe_radar);
        fill_draw_lists_with_radar_cached(
            &mut cached_lists, Some(&mut cache), &scene, &cam, vp, lens, &ov, None, sel, maybe_radar,
        );
        assert_draw_lists_close(&cached_lists, &stateless);
    }

    let ov = OverlayState { show_power: true, combine_resources: false, ..OverlayState::default() };
    fill_draw_lists_with_radar_cached(
        &mut cached_lists, Some(&mut cache), &scene, &cam, vp, TelemetryLens::Geography, &ov, None, sel, None,
    );
    let before = cache.stats;
    cam.yaw_rad += 0.4;
    cam.pitch_rad += 0.15;
    fill_draw_lists_with_radar_cached(
        &mut cached_lists, Some(&mut cache), &scene, &cam, vp, TelemetryLens::Geography, &ov, None, sel, None,
    );
    let after = cache.stats;
    assert_eq!(after.chain_rebuilds, before.chain_rebuilds);
    assert_eq!(after.dash_rebuilds, before.dash_rebuilds);
    assert_eq!(after.idle_dot_rebuilds, before.idle_dot_rebuilds);
    assert_eq!(after.node_color_rebuilds, before.node_color_rebuilds);
    assert_eq!(after.chain_hits, before.chain_hits + 1);
    assert_eq!(after.dash_hits, before.dash_hits + 1);
    assert_eq!(after.idle_dot_hits, before.idle_dot_hits + 1);
    assert_eq!(after.node_color_hits, before.node_color_hits + 1);
}
