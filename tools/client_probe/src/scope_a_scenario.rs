//! Built-in Scope A multi-window telemetry UI verification scenario for `client_probe`.

use crate::scenario::{
    NodeSelector, ProbeTextureFormat, ScenarioFile, ScenarioLens, ScenarioStep, StatePatch,
    StepAssertion,
};

/// Builds the Scope A UI capture suite covering clean HUD, ORG/SubOrg, Agent, MATRIX, ECON,
/// TRENDS (after 3 daily steps / 72h), WATCH, 1440x900 cascade, and 960x600 narrow clamping.
pub fn build_scope_a_scenario(software_adapter: bool, format: ProbeTextureFormat) -> ScenarioFile {
    let non_blank = StepAssertion::NonBlank {
        min_non_void_frac: 0.005,
        max_non_void_frac: 0.995,
    };
    let london = NodeSelector::NearestLatLon { lat_deg: 51.5, lon_deg: -0.1 };
    let steps = vec![
        step_hours("scope_a_prime_day1", 24, Some(earth_base_patch(london.clone())), false, vec![]),
        step_hours("scope_a_prime_day2", 24, None, false, vec![]),
        step_hours("scope_a_prime_day3", 24, None, false, vec![]),
        step_capture("scope_a_clean_hud", None, None, Some(StatePatch {
            body_list_open: Some(false),
            open_windows: Some(vec![]),
            selected_node: Some(london.clone()),
            ..Default::default()
        }), vec![non_blank.clone(), StepAssertion::ExpectSelectedAny(true)]),
        step_capture("scope_a_org_suborg", None, None, Some(StatePatch {
            open_windows: Some(vec!["org".into()]),
            select_frictional_suborg: true,
            reset_window_layout: true,
            ..Default::default()
        }), vec![non_blank.clone(), StepAssertion::ExpectOrgPanelOpen(true)]),
        step_capture("scope_a_agent", None, None, Some(StatePatch {
            open_windows: Some(vec!["org".into()]),
            select_interlocking_agent: true,
            ..Default::default()
        }), vec![non_blank.clone(), StepAssertion::ExpectOrgPanelOpen(true)]),
        step_capture("scope_a_matrix", None, None, Some(StatePatch {
            open_windows: Some(vec!["matrix".into()]),
            selected_node: Some(london.clone()),
            matrix_scope_org: Some(false),
            reset_window_layout: true,
            ..Default::default()
        }), vec![non_blank.clone()]),
        step_capture("scope_a_econ", None, None, Some(StatePatch {
            open_windows: Some(vec!["econ".into()]),
            selected_node: Some(london),
            econ_scope_org: Some(false),
            reset_window_layout: true,
            ..Default::default()
        }), vec![non_blank.clone()]),
        step_capture("scope_a_trends", None, None, Some(StatePatch {
            open_windows: Some(vec!["trends".into()]),
            trends_tab: Some("global".into()),
            reset_window_layout: true,
            ..Default::default()
        }), vec![non_blank.clone()]),
        step_capture("scope_a_watch", None, None, Some(StatePatch {
            open_windows: Some(vec!["watch".into()]),
            reset_window_layout: true,
            ..Default::default()
        }), vec![non_blank.clone()]),
        step_capture("scope_a_cascade_1440", Some(1440), Some(900), Some(StatePatch {
            open_windows: Some(vec!["org".into(), "econ".into(), "matrix".into(), "trends".into(), "watch".into()]),
            select_frictional_suborg: true,
            trends_tab: Some("global".into()),
            matrix_scope_org: Some(false),
            econ_scope_org: Some(false),
            reset_window_layout: true,
            ..Default::default()
        }), vec![non_blank.clone(), StepAssertion::ExpectOrgPanelOpen(true)]),
        step_capture("scope_a_narrow_960x600", Some(960), Some(600), Some(StatePatch {
            open_windows: Some(vec!["org".into(), "econ".into(), "matrix".into(), "trends".into(), "watch".into()]),
            reset_window_layout: true,
            ..Default::default()
        }), vec![non_blank, StepAssertion::ExpectOrgPanelOpen(true)]),
    ];
    ScenarioFile {
        name: "scope_a_telemetry_ui".into(),
        width: 1440,
        height: 900,
        pixels_per_point: 1.0,
        software_adapter,
        format,
        steps,
    }
}

fn earth_base_patch(london: NodeSelector) -> StatePatch {
    StatePatch {
        focus_body: Some("Earth".into()),
        lens: Some(ScenarioLens::Geography),
        face_node: Some(london.clone()),
        distance_km: Some(24_000.0),
        show_corridors: Some(true),
        show_chokepoints: Some(true),
        body_list_open: Some(false),
        selected_node: Some(london),
        open_windows: Some(vec![]),
        ..Default::default()
    }
}

fn step_hours(
    label: &str,
    advance_hours: u32,
    state: Option<StatePatch>,
    capture: bool,
    checks: Vec<StepAssertion>,
) -> ScenarioStep {
    ScenarioStep {
        label: label.to_string(),
        width: None,
        height: None,
        pixels_per_point: None,
        advance_hours,
        state,
        inputs: Vec::new(),
        capture,
        checks,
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
