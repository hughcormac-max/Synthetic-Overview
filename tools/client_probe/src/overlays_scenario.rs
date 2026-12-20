//! Built-in vector/flow/distribution overlays visual verification scenario for `client_probe`.

use crate::scenario::{
    NodeSelector, ProbeTextureFormat, RadarPatch, RawInputEvent, ScenarioFile, ScenarioLens,
    ScenarioStep, StatePatch, StepAssertion,
};

/// Builds the overlays capture suite validating static vector flow dashes, zoom dot scaling,
/// co-directional multi-resource lanes, `POTENTIAL`, `DARK + TERM + POWER`, chain isolation,
/// collapsible `FLOW & OVERLAYS` panel (`1440x900` + `960x600`), and Radar Unwrap flows.
#[allow(clippy::too_many_lines)]
pub fn build_overlays_scenario(
    software_adapter: bool,
    format: ProbeTextureFormat,
) -> ScenarioFile {
    let non_blank = StepAssertion::NonBlank {
        min_non_void_frac: 0.005,
        max_non_void_frac: 0.995,
    };
    let suez = NodeSelector::ChokepointSlug("suez_canal".into());
    let rotterdam = NodeSelector::NearestLatLon { lat_deg: 51.9, lon_deg: 4.5 };

    let steps = vec![
        ScenarioStep {
            label: "overlays_geo_orbital_combined".into(),
            width: None,
            height: None,
            pixels_per_point: None,
            advance_hours: 48,
            state: Some(StatePatch {
                focus_body: Some("Earth".into()),
                lens: Some(ScenarioLens::Geography),
                face_node: Some(suez.clone()),
                distance_km: Some(24_000.0),
                show_logistics: Some(true),
                show_power: Some(false),
                show_terminator: Some(false),
                show_chokepoints: Some(true),
                combine_resources: Some(true),
                chain_isolation: Some("off".into()),
                overlay_panel_open: Some(false),
                ..Default::default()
            }),
            inputs: Vec::new(),
            capture: true,
            checks: vec![
                non_blank.clone(),
                StepAssertion::ExpectLens(ScenarioLens::Geography),
                StepAssertion::ExpectMinDashes(100),
            ],
        },
        step_capture("overlays_zoom_close_multires", None, None, Some(StatePatch {
            face_node: Some(rotterdam.clone()),
            distance_km: Some(12_500.0),
            lens: Some(ScenarioLens::Geography),
            show_logistics: Some(true),
            combine_resources: Some(false),
            chain_isolation: Some("off".into()),
            overlay_panel_open: Some(false),
            ..Default::default()
        }), vec![non_blank.clone(), StepAssertion::ExpectMinDashes(100)]),
        step_capture("overlays_potential_pipeline", None, None, Some(StatePatch {
            face_node: Some(suez.clone()),
            distance_km: Some(22_000.0),
            lens: Some(ScenarioLens::Potential),
            potential_spot: Some(false),
            show_logistics: Some(false),
            show_power: Some(false),
            show_terminator: Some(false),
            combine_resources: Some(true),
            ..Default::default()
        }), vec![non_blank.clone(), StepAssertion::ExpectLens(ScenarioLens::Potential)]),
        step_capture("overlays_dark_power_term", None, None, Some(StatePatch {
            face_node: Some(rotterdam.clone()),
            distance_km: Some(16_000.0),
            lens: Some(ScenarioLens::DarkNeutral),
            show_terminator: Some(true),
            show_logistics: Some(false),
            show_power: Some(true),
            ..Default::default()
        }), vec![
            non_blank.clone(),
            StepAssertion::ExpectLens(ScenarioLens::DarkNeutral),
            StepAssertion::ExpectMinDashes(50),
        ]),
        step_capture("overlays_chain_1hop", None, None, Some(StatePatch {
            lens: Some(ScenarioLens::DarkNeutral),
            show_terminator: Some(false),
            show_logistics: Some(true),
            show_power: Some(true),
            combine_resources: Some(false),
            selected_node: Some(rotterdam.clone()),
            face_node: Some(rotterdam.clone()),
            distance_km: Some(18_000.0),
            chain_isolation: Some("1hop".into()),
            overlay_panel_open: Some(true),
            ..Default::default()
        }), vec![non_blank.clone(), StepAssertion::ExpectSelectedAny(true)]),
        step_capture("overlays_chain_full", None, None, Some(StatePatch {
            chain_isolation: Some("full".into()),
            overlay_panel_open: Some(true),
            ..Default::default()
        }), vec![non_blank.clone(), StepAssertion::ExpectSelectedAny(true)]),
        step_capture("overlays_panel_narrow_960x600", Some(960), Some(600), Some(StatePatch {
            chain_isolation: Some("full".into()),
            overlay_panel_open: Some(true),
            ..Default::default()
        }), vec![non_blank.clone()]),
        ScenarioStep {
            label: "overlays_radar_flows".into(),
            width: Some(1440),
            height: Some(900),
            pixels_per_point: None,
            advance_hours: 0,
            state: Some(StatePatch {
                overlay_panel_open: Some(false),
                chain_isolation: Some("off".into()),
                show_power: Some(false),
                show_logistics: Some(true),
                combine_resources: Some(false),
                resource_categories: Some(vec!["ore".into(), "fuel".into(), "metal".into(), "food".into()]),
                lens: Some(ScenarioLens::DarkNeutral),
                radar: Some(RadarPatch {
                    active: true,
                    center: Some(suez),
                    instant_settle: true,
                    zoom_steps: None,
                }),
                ..Default::default()
            }),
            inputs: vec![RawInputEvent::WaitFrames { count: 2, dt_sec: 0.02 }],
            capture: true,
            checks: vec![
                non_blank,
                StepAssertion::ExpectRadarActive(true),
                StepAssertion::ExpectMinDashes(100),
            ],
        },
    ];

    ScenarioFile {
        name: "overlays_visual_pass".into(),
        width: 1440,
        height: 900,
        pixels_per_point: 1.0,
        software_adapter,
        format,
        steps,
    }
}

fn step_capture(
    label: &str,
    width: Option<u32>,
    height: Option<u32>,
    state: Option<StatePatch>,
    checks: Vec<StepAssertion>,
) -> ScenarioStep {
    ScenarioStep {
        label: label.to_string(),
        width,
        height,
        pixels_per_point: None,
        advance_hours: 0,
        state,
        inputs: Vec::new(),
        capture: true,
        checks,
    }
}
