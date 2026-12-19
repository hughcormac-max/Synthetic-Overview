use glam::Vec2;
use sim_core::{
    AdminStatus, EARTH_NODE_COUNT, HOURLY_TICK_SEC, NodeUtilitySnapshot, OrganisationId,
    SurfaceDomain, SurfaceNodeId, TelemetryLens,
};
use sim_data::{
    CountryProvenance, CountrySeedProfile, CountrySeedTable, DataProvenance, EARTH_ID,
    Earth32kSeedBundle, EarthSeed, EarthWorldNodeRecord, EarthWorldSeed, NO_SOVEREIGN_COUNTRY,
    RegimeArchetype,
};

use crate::camera::RteCamera;
use crate::lenses::{CountryLabel, EarthNodeMeta};
use crate::picking::PickTarget;
use crate::renderer::{FrameDrawLists, ICON_KIND_HOVER, ICON_KIND_SELECTED, PointInstance};
use crate::scene::SceneState;
use crate::scene_inspect::inspect_target;
use crate::scene_render::{
    BONE_WHITE_RGB, OverlayVisibility, SURFACE_NODE_DOT_SIZE_PX, build_draw_lists,
};

fn first_surface_node(lists: &FrameDrawLists) -> &PointInstance {
    lists
        .points
        .iter()
        .find(|p| p.normal_world[0].hypot(p.normal_world[1]).hypot(p.normal_world[2]) > 0.5)
        .expect("at least one visible surface node")
}

fn surface_color_signature(lists: &FrameDrawLists) -> Vec<[f32; 3]> {
    lists
        .points
        .iter()
        .filter(|p| p.normal_world[0].hypot(p.normal_world[1]).hypot(p.normal_world[2]) > 0.5)
        .map(|p| {
            assert!(p.color_rgba.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c)));
            assert!(p.pos_rte.iter().all(|x| x.is_finite()));
            [p.color_rgba[0], p.color_rgba[1], p.color_rgba[2]]
        })
        .collect()
}

fn mean_abs_rgb_diff(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    assert_eq!(a.len(), b.len());
    assert!(!a.is_empty());
    let total: f32 = a
        .iter()
        .zip(b.iter())
        .map(|(x, y)| (x[0] - y[0]).abs() + (x[1] - y[1]).abs() + (x[2] - y[2]).abs())
        .sum();
    total / a.len() as f32
}

fn synthetic_country(iso_a3: [u8; 3], name: &str) -> CountrySeedProfile {
    let prov = CountryProvenance {
        labor_sector: DataProvenance::RegionalArchetype,
        education: DataProvenance::RegionalArchetype,
        wealth: DataProvenance::RegionalArchetype,
        health: DataProvenance::RegionalArchetype,
        age_and_pop: DataProvenance::RegionalArchetype,
    };
    CountrySeedProfile {
        iso_a3,
        name: name.to_owned(),
        regime_archetype: RegimeArchetype::Democracy,
        gdp_per_capita_ppp: 50_000.0,
        target_pop_2030: 50_000_000,
        employment_status: [0.25, 0.70, 0.05],
        sector: [0.05, 0.05, 0.20, 0.25, 0.15, 0.10, 0.10, 0.10],
        qualification: [0.15, 0.30, 0.30, 0.20, 0.05],
        education: [0.10, 0.25, 0.30, 0.25, 0.10],
        wealth: [0.15, 0.25, 0.30, 0.20, 0.10],
        civic_attitude: [0.15, 0.20, 0.30, 0.20, 0.15],
        health: [0.05, 0.10, 0.35, 0.35, 0.15],
        age_bracket: [0.18, 0.22, 0.25, 0.20, 0.15],
        legal_status: [0.05, 0.10, 0.15, 0.20, 0.50],
        cultural_integration: [0.10, 0.20, 0.70],
        provenance: prov,
    }
}

fn build_synthetic_earth_bundle(earth_seed: EarthSeed) -> Earth32kSeedBundle {
    let countries = CountrySeedTable {
        countries: vec![
            synthetic_country(*b"USA", "United States"),
            synthetic_country(*b"DEU", "Germany"),
        ],
    };
    let mut inhabited = 0u32;
    let records = earth_seed
        .records
        .iter()
        .enumerate()
        .map(|(i, geo)| {
            let is_land = geo.substrate == SurfaceDomain::Lithic;
            let pop = if is_land && inhabited < 16 {
                inhabited += 1;
                2_500_000
            } else {
                0
            };
            let sov = if is_land { (i % 2) as u16 } else { NO_SOVEREIGN_COUNTRY };
            EarthWorldNodeRecord {
                sovereign_country_idx: sov,
                primary_culture_idx: if is_land { sov } else { 0 },
                admin_status: AdminStatus::Core,
                flags: 0,
                population: pop,
                biosphere_fertility: if is_land { 0.7 } else { 0.0 },
                local_insolation_factor: 0.9,
                geothermal_kinetic_potential: 0.2,
                wind_capacity_factor: 0.35,
                hydro_potential: 0.25,
                deposit_grades: [0.4; 9],
            }
        })
        .collect();
    let world_seed = EarthWorldSeed {
        node_count: earth_seed.node_count,
        records,
    };
    Earth32kSeedBundle {
        earth_seed,
        world_seed,
        countries,
    }
}

fn earth_camera(scene: &mut SceneState) -> (RteCamera, Vec2) {
    let (focus_pos, focus_radius) = scene
        .body_pos_and_radius(EARTH_ID)
        .expect("earth position exists");
    let mut cam = RteCamera::for_body(EARTH_ID, focus_radius * 3.5);
    cam.focus_pos_km = focus_pos;
    let viewport = Vec2::new(1280.0, 720.0);
    scene.update_lod_counts(&cam, viewport);
    (cam, viewport)
}

fn assert_all_four_lenses_distinct(scene: &SceneState, cam: &RteCamera, viewport: Vec2) {
    let hovered = Some(PickTarget::SurfaceNode(SurfaceNodeId { body_id: EARTH_ID, node_index: 0 }));
    let selected = Some(PickTarget::AstroBeacon(EARTH_ID));
    let lenses = [
        TelemetryLens::BoneWhite,
        TelemetryLens::Geography,
        TelemetryLens::SovereigntyPop,
        TelemetryLens::SolarPowerGrid,
    ];
    let draws: Vec<FrameDrawLists> = lenses
        .iter()
        .map(|&lens| {
            build_draw_lists(scene, cam, viewport, lens, OverlayVisibility::default(), hovered, selected)
        })
        .collect();

    assert!(!draws[0].occluders.is_empty());
    assert!(draws[0].icons.iter().any(|i| i.kind == ICON_KIND_HOVER));
    assert!(draws[0].icons.iter().any(|i| i.kind == ICON_KIND_SELECTED));

    let bone = first_surface_node(&draws[0]);
    assert!((bone.size_px - SURFACE_NODE_DOT_SIZE_PX).abs() < 1.0e-5);
    assert!((SURFACE_NODE_DOT_SIZE_PX - 2.0).abs() < 1.0e-5);
    for (actual, expected) in bone.color_rgba.iter().zip(BONE_WHITE_RGB.iter()) {
        assert!((actual - expected).abs() < 1.0e-5);
    }

    let sigs: Vec<Vec<[f32; 3]>> = draws.iter().map(surface_color_signature).collect();
    for i in 0..sigs.len() {
        for j in (i + 1)..sigs.len() {
            let diff = mean_abs_rgb_diff(&sigs[i], &sigs[j]);
            assert!(diff > 0.05, "lenses {:?} and {:?} diff={diff}", lenses[i], lenses[j]);
        }
    }
}

fn seed_mock_inspector_telemetry(scene: &mut SceneState) {
    let org = OrganisationId(42);
    scene.earth_telemetry.hydrated = true;
    scene.earth_telemetry.country_labels.insert(
        org,
        CountryLabel { iso_a3: "USA".to_owned(), name: "United States".to_owned() },
    );
    if scene.earth_telemetry.node_meta.len() < 3 {
        scene.earth_telemetry.node_meta.resize(3, EarthNodeMeta::default());
    }
    scene.earth_telemetry.node_meta[0] = EarthNodeMeta {
        sovereign_org_id: Some(org),
        admin_status: AdminStatus::Core,
        population: 1_240_500,
        land_fraction: 0.95,
        local_insolation_factor: 1.0,
    };
    if scene.earth_telemetry.utility_snapshots.len() < 3 {
        scene.earth_telemetry.utility_snapshots.resize(3, NodeUtilitySnapshot::default());
    }
    for (idx, layer) in [(0usize, 0u8), (1usize, 1u8), (2usize, 2u8)] {
        scene.earth_telemetry.utility_snapshots[idx] = NodeUtilitySnapshot {
            solar_irradiance_w_m2: 640.0,
            cos_zenith: 0.5,
            local_solar_hour: 13.5,
            grid_id: 7,
            power_gen_gw: 2.50,
            power_load_gw: 2.10,
            power_fulfillment: 0.98,
            storage_soc_frac: 0.65,
            compute_gen: 120.0,
            compute_load: 95.5,
            compute_fulfillment: 0.96,
            dominant_comms_layer: layer,
        };
    }
}

#[test]
fn draw_lists_switch_all_four_lenses_and_emit_valid_distinct_passes() {
    let mut scene = SceneState::new();
    let earth_idx = scene.index_of(EARTH_ID).expect("earth exists");
    assert_eq!(scene.bodies[earth_idx].node.node_count, EARTH_NODE_COUNT);
    let (cam, viewport) = earth_camera(&mut scene);
    assert_all_four_lenses_distinct(&scene, &cam, viewport);
}

#[test]
fn hydrated_earth_bundle_runs_hourly_utilities_and_populates_telemetry_cache() {
    let base_scene = SceneState::new();
    let Some(earth_seed) = base_scene.earth_seed else {
        return;
    };
    let bundle = build_synthetic_earth_bundle(earth_seed);
    let inhabited_idx = bundle
        .world_seed
        .records
        .iter()
        .position(|r| r.population > 0)
        .expect("at least one inhabited node") as u32;

    let mut scene = SceneState::from_earth_bundle(Some(&bundle));
    assert!(scene.earth_telemetry.hydrated);
    assert_eq!(scene.utility_step_epoch(), 1);
    assert_eq!(scene.earth_telemetry.utility_snapshots.len(), EARTH_NODE_COUNT as usize);
    assert_eq!(scene.earth_telemetry.logistics.chokepoints.len(), 13);
    assert_eq!(scene.earth_telemetry.node_logistics.len(), EARTH_NODE_COUNT as usize);

    scene.set_time_scale(HOURLY_TICK_SEC).expect("valid scale");
    scene.step(1.5);
    assert_eq!(scene.utility_step_epoch(), 2);

    let (cam, viewport) = earth_camera(&mut scene);
    assert_all_four_lenses_distinct(&scene, &cam, viewport);

    let target = PickTarget::SurfaceNode(SurfaceNodeId { body_id: EARTH_ID, node_index: inhabited_idx });
    let info = inspect_target(&scene, target).expect("hydrated earth node telemetry");
    for prefix in ["SOV  ", "POP  ", "SOL  ", "PWR  ", "CMP  ", "LOG  ", "COR  "] {
        assert!(info.lines.iter().any(|l| l.starts_with(prefix)), "missing {prefix}");
    }
}

#[test]
fn daily_economy_and_logistics_trigger_every_twenty_four_hourly_steps_and_refresh_cache() {
    let base_scene = SceneState::new();
    let Some(earth_seed) = base_scene.earth_seed else {
        return;
    };
    let bundle = build_synthetic_earth_bundle(earth_seed);
    let mut scene = SceneState::from_earth_bundle(Some(&bundle));
    scene.enable_default_daily_solvers_for_test();
    assert_eq!(scene.daily_step_epoch(), 0);
    assert_eq!(scene.earth_telemetry.logistics.chokepoints.len(), 13);

    scene.set_time_scale(HOURLY_TICK_SEC).expect("valid hourly scale");
    for _ in 0..23 {
        scene.step(1.0);
    }
    assert_eq!(scene.daily_step_epoch(), 0, "daily step must wait until 24th hourly tick");

    scene.step(1.0);
    assert_eq!(scene.daily_step_epoch(), 1, "daily step must fire on 24th hourly tick");
    assert_eq!(scene.earth_telemetry.logistics.chokepoints.len(), 13);
    assert_eq!(scene.earth_telemetry.node_logistics.len(), EARTH_NODE_COUNT as usize);
    for snap in &scene.earth_telemetry.node_logistics {
        assert!(snap.local_logistics_throughput.is_finite());
        assert!(snap.stalled_cargo_kt.is_finite() && snap.stalled_cargo_kt >= 0.0);
        for cell in &snap.top_stockpiles {
            assert!(cell.current_kt.is_finite() && cell.current_kt >= 0.0);
            assert!(cell.potential_spot.is_finite() && cell.potential_pipeline.is_finite());
        }
    }
}

#[test]
fn node_inspector_formats_slice1_sovereignty_solar_power_and_compute_fields() {
    let mut scene = SceneState::new();
    seed_mock_inspector_telemetry(&mut scene);

    let inspect = |node_index: u32| {
        inspect_target(
            &scene,
            PickTarget::SurfaceNode(SurfaceNodeId { body_id: EARTH_ID, node_index }),
        )
        .expect("earth node telemetry")
    };

    let pub_info = inspect(0);
    assert!(pub_info.lines.iter().any(|l| l.contains("SOV") && l.contains("USA") && l.contains("[CORE]")));
    assert!(pub_info.lines.iter().any(|l| l.contains("POP") && l.contains("1,240,500")));
    assert!(pub_info.lines.iter().any(|l| l.contains("SOL") && l.contains("W/m^2")));
    assert!(pub_info.lines.iter().any(|l| l.contains("PWR") && l.contains("2.50/2.10 GW") && l.contains("G#7")));
    assert!(pub_info.lines.iter().any(|l| l.contains("CMP") && l.contains("120.0/95.5") && l.contains("PUBLIC")));
    assert!(inspect(1).lines.iter().any(|l| l.contains("CMP") && l.contains("PRIVATE")));
    assert!(inspect(2).lines.iter().any(|l| l.contains("CMP") && l.contains("AIRGAP")));
}
