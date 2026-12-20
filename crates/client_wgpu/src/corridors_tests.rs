use std::collections::VecDeque;

use glam::{DQuat, DVec3, Vec2};
use sim_core::{
    CargoBatch, ChokepointId, ChokepointInstance, ChokepointKind, ChokepointStatus, CommodityId,
    CommodityTier, CorridorId, EARTH_RADIUS_KM, OrganisationId, ResourceCategory,
    StalledCargoEntry, StalledCargoKey, StockpileGrid, SurfaceLogisticsGraph, SurfaceNodeId,
    TelemetryLens, TransportCorridor, TransportMode,
};
use sim_data::{EARTH_ID, lat_lon_deg_to_unit_pos};

use crate::camera::RteCamera;
use crate::corridors::{
    AIR_CORRIDOR_LIFT, STALLED_CARGO_RGBA, SURFACE_CORRIDOR_LIFT,
    append_earth_chokepoint_and_stalled_icons, append_earth_corridor_dots, chokepoint_status_rgba,
    corridor_mode_style,
};
use crate::hud::{HudActions, HudState};
use crate::logistics_cache::{
    CachedChokepoint, CachedCorridor, CachedStalledCargo, LogisticsOverlayCache,
    apply_graph_to_node_snapshots, extract_logistics_overlay, extract_top_stockpiles,
};
use crate::picking::PickTarget;
use crate::renderer::{ICON_KIND_CHOKEPOINT, ICON_KIND_STALLED_CARGO, IconInstance, PointInstance};
use crate::scene::SceneState;
use crate::scene_inspect::inspect_target;
use crate::scene_render::{OverlayVisibility, build_draw_lists};

fn rgba_close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() < 1.0e-5)
}

fn sample_unit_positions() -> Vec<DVec3> {
    vec![
        lat_lon_deg_to_unit_pos(0.0, 0.0),
        lat_lon_deg_to_unit_pos(0.0, 15.0),
        lat_lon_deg_to_unit_pos(0.0, 30.0),
        lat_lon_deg_to_unit_pos(0.0, 180.0),
    ]
}

#[test]
#[allow(clippy::too_many_lines)]
fn corridor_dot_chains_filter_modes_orient_normals_and_lift_air_cargo_arcs() {
    let units = sample_unit_positions();
    let center = DVec3::ZERO;
    let radius = EARTH_RADIUS_KM;
    let eye = DVec3::new(radius * 4.0, 0.0, 0.0);

    assert!(corridor_mode_style(TransportMode::LocalFeeder).is_none());
    let rail_style = corridor_mode_style(TransportMode::Rail).expect("rail style");
    let pipe_style = corridor_mode_style(TransportMode::Pipeline).expect("pipeline style");
    let sea_style = corridor_mode_style(TransportMode::Maritime).expect("maritime style");
    let air_style = corridor_mode_style(TransportMode::AirCargo).expect("air style");
    assert!(!rgba_close(rail_style.color_rgba, pipe_style.color_rgba));
    assert!(!rgba_close(pipe_style.color_rgba, sea_style.color_rgba));
    assert!((sea_style.dot_spacing_km - air_style.dot_spacing_km).abs() > 1.0);

    let overlay = LogisticsOverlayCache {
        corridors: vec![
            CachedCorridor {
                id: CorridorId(1),
                mode: TransportMode::LocalFeeder,
                origin_node: 0,
                dest_node: 1,
                path_nodes: vec![0, 1],
                distance_km: 500.0,
                delay_days: 1,
                in_transit_kt: 0.0,
                flows: Vec::new(),
            },
            CachedCorridor {
                id: CorridorId(2),
                mode: TransportMode::Rail,
                origin_node: 0,
                dest_node: 2,
                path_nodes: vec![0, 1, 2],
                distance_km: 3_300.0,
                delay_days: 2,
                in_transit_kt: 40.0,
                flows: Vec::new(),
            },
        ],
        ..Default::default()
    };

    let mut rail_dots: Vec<PointInstance> = Vec::new();
    append_earth_corridor_dots(
        &mut rail_dots,
        &overlay,
        &units,
        center,
        radius,
        DQuat::IDENTITY,
        eye,
    );
    assert!(rail_dots.len() > 10, "rail path should emit dense dot-chain");
    for dot in &rail_dots {
        let world_pos = DVec3::new(
            f64::from(dot.pos_rte[0]) + eye.x,
            f64::from(dot.pos_rte[1]) + eye.y,
            f64::from(dot.pos_rte[2]) + eye.z,
        );
        let radial_ratio = world_pos.length() / radius;
        assert!(
            (radial_ratio - SURFACE_CORRIDOR_LIFT).abs() < 5.0e-4,
            "surface corridor lift mismatch: {radial_ratio}"
        );
        let n = DVec3::new(
            f64::from(dot.normal_world[0]),
            f64::from(dot.normal_world[1]),
            f64::from(dot.normal_world[2]),
        );
        assert!((n.length() - 1.0).abs() < 1.0e-3);
        assert!(n.dot(world_pos.normalize()) > 0.999);
    }

    let air_overlay = LogisticsOverlayCache {
        corridors: vec![CachedCorridor {
            id: CorridorId(3),
            mode: TransportMode::AirCargo,
            origin_node: 0,
            dest_node: 2,
            path_nodes: vec![0, 2],
            distance_km: 3_300.0,
            delay_days: 1,
            in_transit_kt: 12.0,
            flows: Vec::new(),
        }],
        ..Default::default()
    };
    let mut air_dots: Vec<PointInstance> = Vec::new();
    append_earth_corridor_dots(
        &mut air_dots,
        &air_overlay,
        &units,
        center,
        radius,
        DQuat::IDENTITY,
        eye,
    );
    assert!(air_dots.len() >= 3);
    let max_air_ratio = air_dots
        .iter()
        .map(|dot| {
            let world_pos = DVec3::new(
                f64::from(dot.pos_rte[0]) + eye.x,
                f64::from(dot.pos_rte[1]) + eye.y,
                f64::from(dot.pos_rte[2]) + eye.z,
            );
            world_pos.length() / radius
        })
        .fold(0.0_f64, f64::max);
    assert!(
        (max_air_ratio - AIR_CORRIDOR_LIFT).abs() < 5.0e-4,
        "air cargo arc apex should reach {AIR_CORRIDOR_LIFT}, got {max_air_ratio}"
    );
}

#[test]
fn chokepoint_status_colors_hemisphere_culling_and_stalled_cargo_icons() {
    let open = chokepoint_status_rgba(ChokepointStatus::Open);
    let restricted = chokepoint_status_rgba(ChokepointStatus::Restricted);
    let closed = chokepoint_status_rgba(ChokepointStatus::Closed);
    let blockaded = chokepoint_status_rgba(ChokepointStatus::Blockaded);
    assert!(open[0] > 0.85 && open[1] > 0.85 && open[2] > 0.80);
    assert!(restricted[0] > restricted[2] + 0.40);
    assert!(closed[0] > closed[1] + 0.35);
    assert!(blockaded[0] > closed[0] && blockaded[0] > blockaded[1] + 0.55);

    let units = sample_unit_positions();
    let overlay = LogisticsOverlayCache {
        corridors: Vec::new(),
        feeder_flows: Vec::new(),
        chokepoints: vec![
            CachedChokepoint {
                id: ChokepointId(1),
                slug: "front_gate".to_owned(),
                anchor_lat_deg: 0.0,
                anchor_lon_deg: 0.0,
                unit_pos: units[0],
                kind: ChokepointKind::Strait,
                status: ChokepointStatus::Blockaded,
                sovereign_orgs: vec![OrganisationId(1)],
                resolved_edge: (0, 1),
            },
            CachedChokepoint {
                id: ChokepointId(2),
                slug: "back_gate".to_owned(),
                anchor_lat_deg: 0.0,
                anchor_lon_deg: 180.0,
                unit_pos: units[3],
                kind: ChokepointKind::Canal,
                status: ChokepointStatus::Open,
                sovereign_orgs: Vec::new(),
                resolved_edge: (2, 3),
            },
        ],
        stalled_cargo: vec![
            CachedStalledCargo {
                node_index: 1,
                corridor_id: CorridorId(9),
                mass_kt: 120.0,
                stalled_since_day: 4,
            },
            CachedStalledCargo {
                node_index: 3,
                corridor_id: CorridorId(10),
                mass_kt: 50.0,
                stalled_since_day: 5,
            },
        ],
    };

    let eye = DVec3::new(EARTH_RADIUS_KM * 4.0, 0.0, 0.0);
    let mut icons: Vec<IconInstance> = Vec::new();
    append_earth_chokepoint_and_stalled_icons(
        &mut icons,
        &overlay,
        &units,
        DVec3::ZERO,
        EARTH_RADIUS_KM,
        DQuat::IDENTITY,
        eye,
    );

    let choke_icons: Vec<&IconInstance> =
        icons.iter().filter(|i| i.kind == ICON_KIND_CHOKEPOINT).collect();
    let stalled_icons: Vec<&IconInstance> =
        icons.iter().filter(|i| i.kind == ICON_KIND_STALLED_CARGO).collect();
    assert_eq!(choke_icons.len(), 1, "far-side chokepoint must be culled");
    assert!(rgba_close(choke_icons[0].color_rgba, blockaded));
    assert_eq!(stalled_icons.len(), 1, "far-side stalled cargo must be culled");
    assert!(rgba_close(stalled_icons[0].color_rgba, STALLED_CARGO_RGBA));
}

#[test]
#[allow(clippy::default_trait_access)]
fn node_inspector_formats_stockpiles_potentials_corridors_chokepoints_and_stalled_cargo() {
    let mut grid = StockpileGrid::default();
    let set_cell = |g: &mut StockpileGrid, cat, tier, cur, cap, ps, pp| {
        let c = g.get_mut(CommodityId::new(cat, tier));
        c.current_kt = cur;
        c.max_cap_kt = cap;
        c.potential_spot = ps;
        c.potential_pipeline = pp;
    };
    set_cell(&mut grid, ResourceCategory::Fuel, CommodityTier::T1, 420.0, 630.0, 108.0, 102.0);
    set_cell(&mut grid, ResourceCategory::Food, CommodityTier::T2, 150.0, 200.0, 145.0, 130.0);
    set_cell(&mut grid, ResourceCategory::Metal, CommodityTier::T1, 1_500.0, 2_000.0, 95.0, 92.0);
    set_cell(&mut grid, ResourceCategory::Ore, CommodityTier::T1, 12.0, 50.0, 220.0, 210.0);

    let top = extract_top_stockpiles(&grid);
    assert_eq!(top.len(), 3);
    assert_eq!(top[0].category, ResourceCategory::Metal);
    assert_eq!(top[1].category, ResourceCategory::Fuel);
    assert_eq!(top[2].category, ResourceCategory::Food);

    let mut graph = SurfaceLogisticsGraph::default();
    let n0 = SurfaceNodeId { body_id: EARTH_ID, node_index: 0 };
    let n1 = SurfaceNodeId { body_id: EARTH_ID, node_index: 1 };
    for (id, mode) in [
        (1, TransportMode::Rail),
        (2, TransportMode::Pipeline),
        (3, TransportMode::Maritime),
        (4, TransportMode::AirCargo),
    ] {
        graph.insert_corridor(TransportCorridor {
            id: CorridorId(id),
            mode,
            origin: n0,
            destination: n1,
            path: vec![n0, n1],
            distance_km: 1_200.0,
            capacity_kt_day: 250.0,
            conductance_k: 1.0,
            delay_days: 2,
            transit_orgs: Default::default(),
            chokepoints_crossed: Default::default(),
            in_transit: VecDeque::new(),
        });
    }
    graph.chokepoints.push(ChokepointInstance {
        id: ChokepointId(7),
        slug: "strait_of_hormuz".to_owned(),
        kind: ChokepointKind::Strait,
        anchor_lat_deg: 26.5,
        anchor_lon_deg: 56.3,
        resolved_edge: (n0, n1),
        injected_synthetic_edge: false,
        gated_edges: Vec::new(),
        sovereign_orgs: Default::default(),
        daily_cap_kt: 1000.0,
        toll_credits_per_kt: 1.0,
        transit_delay_days: 1,
        status: ChokepointStatus::Restricted,
    });
    graph.stalled_cargo.insert(
        StalledCargoKey { last_unblocked_node: n0, corridor_id: CorridorId(3) },
        StalledCargoEntry {
            batches: vec![CargoBatch {
                commodity: CommodityId::new(ResourceCategory::Fuel, CommodityTier::T2),
                mass_kt: 87.5,
                origin_node: n0,
                owner_org: OrganisationId(1),
                fleet_pool_id: None,
                locked_fleet_kt_km_day: 0.0,
            }],
            stalled_since_day: 3,
        },
    );

    let mut overlay = LogisticsOverlayCache::default();
    extract_logistics_overlay(&graph, &mut overlay);
    assert_eq!(overlay.corridors.len(), 4);
    assert_eq!(overlay.chokepoints.len(), 1);
    assert_eq!(overlay.stalled_cargo.len(), 1);

    let mut scene = SceneState::new();
    let mut node_snaps = Vec::new();
    apply_graph_to_node_snapshots(&graph, &mut node_snaps);
    node_snaps[0].top_stockpiles = top;
    node_snaps[0].local_logistics_throughput = 240.0;
    node_snaps[0].life_support_fulfillment = 0.98;
    node_snaps[0].consumer_fulfillment = 0.85;
    scene.earth_telemetry.node_logistics = node_snaps;

    let info = inspect_target(&scene, PickTarget::SurfaceNode(n0)).expect("inspected node");
    assert!(info.lines.iter().any(|l| l.contains("LOG") && l.contains("TP  240") && l.contains("LS  98%") && l.contains("CS  85%")));
    assert!(info.lines.iter().any(|l| l == "COR  R:1 P:1 M:1 A:1"));
    assert!(info.lines.iter().any(|l| l.contains("STK  MTL.T1 1.5/2.0Mt Ps:95 Pp:92")));
    assert!(info.lines.iter().any(|l| l.contains("STK  FUL.T1 420/630kt Ps:108 Pp:102")));
    assert!(info.lines.iter().any(|l| l.contains("STK  FOD.T2 150/200kt Ps:145 Pp:130")));
    assert!(info.lines.iter().any(|l| l == "CHK  strait_of_hormuz [RESTRICTED]"));
    assert!(info.lines.iter().any(|l| l == "STL  87.5 kt STALLED"));
    for line in &info.lines {
        assert!(line.len() <= 40, "inspector line exceeds width budget: {line}");
    }
}

#[test]
fn corr_and_choke_toggles_gate_overlay_state_and_draw_lists() {
    let mut hud = HudState::new(EARTH_ID);
    assert!(hud.overlays.show_logistics);
    assert!(hud.overlays.show_chokepoints);

    let actions = HudActions {
        toggle_logistics: true,
        toggle_chokepoints: false,
        ..HudActions::default()
    };
    hud.apply_overlay_toggles(actions.toggle_logistics, actions.toggle_chokepoints);
    assert!(!hud.overlays.show_logistics);
    assert!(hud.overlays.show_chokepoints);

    hud.apply_overlay_toggles(false, true);
    assert!(!hud.overlays.show_logistics);
    assert!(!hud.overlays.show_chokepoints);

    hud.apply_overlay_toggles(true, true);
    assert!(hud.overlays.show_logistics);
    assert!(hud.overlays.show_chokepoints);

    let mut scene = SceneState::new();
    let earth_idx = scene.index_of(EARTH_ID).expect("earth exists");
    let (focus_pos, focus_radius) = scene.body_pos_and_radius(EARTH_ID).expect("earth pos");
    let mut cam = RteCamera::for_body(EARTH_ID, focus_radius * 3.5);
    cam.focus_pos_km = focus_pos;
    let viewport = Vec2::new(1280.0, 720.0);
    scene.update_lod_counts(&cam, viewport);

    let eye = cam.eye_pos_km();
    let orient = scene.snapshots[earth_idx].orientation;
    let front_dir_local = (orient.conjugate() * (eye - focus_pos).normalize()).normalize();
    let front_node = scene.bodies[earth_idx]
        .unit_positions
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.dot(front_dir_local).total_cmp(&b.dot(front_dir_local)))
        .map(|(i, _)| i as u32)
        .expect("front node");
    let neighbor_node = (front_node + 1) % scene.bodies[earth_idx].node.node_count;

    scene.earth_telemetry.logistics = LogisticsOverlayCache {
        corridors: vec![CachedCorridor {
            id: CorridorId(1),
            mode: TransportMode::Maritime,
            origin_node: front_node,
            dest_node: neighbor_node,
            path_nodes: vec![front_node, neighbor_node],
            distance_km: 500.0,
            delay_days: 1,
            in_transit_kt: 10.0,
            flows: Vec::new(),
        }],
        feeder_flows: Vec::new(),
        chokepoints: vec![CachedChokepoint {
            id: ChokepointId(1),
            slug: "test_strait".to_owned(),
            anchor_lat_deg: 0.0,
            anchor_lon_deg: 0.0,
            unit_pos: front_dir_local,
            kind: ChokepointKind::Strait,
            status: ChokepointStatus::Open,
            sovereign_orgs: Vec::new(),
            resolved_edge: (front_node, neighbor_node),
        }],
        stalled_cargo: vec![CachedStalledCargo {
            node_index: front_node,
            corridor_id: CorridorId(1),
            mass_kt: 15.0,
            stalled_since_day: 2,
        }],
    };

    let both_on = build_draw_lists(
        &scene,
        &cam,
        viewport,
        TelemetryLens::Geography,
        OverlayVisibility { show_corridors: true, show_chokepoints: true },
        None,
        None,
    );
    let both_off = build_draw_lists(
        &scene,
        &cam,
        viewport,
        TelemetryLens::Geography,
        OverlayVisibility { show_corridors: false, show_chokepoints: false },
        None,
        None,
    );

    assert!(both_on.points.len() > both_off.points.len());
    assert!(both_on.icons.iter().any(|i| i.kind == ICON_KIND_CHOKEPOINT));
    assert!(both_on.icons.iter().any(|i| i.kind == ICON_KIND_STALLED_CARGO));
    assert!(!both_off.icons.iter().any(|i| i.kind == ICON_KIND_CHOKEPOINT));
    assert!(!both_off.icons.iter().any(|i| i.kind == ICON_KIND_STALLED_CARGO));
}
