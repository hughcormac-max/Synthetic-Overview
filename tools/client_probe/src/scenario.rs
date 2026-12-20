//! Declarative RON scenario schema, validation, and built-in smoke suite for `client_probe`.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sim_core::TelemetryLens;

/// Surface base mode mirror deriving `Serialize`/`Deserialize` without altering `sim_core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScenarioLens {
    Geography,
    Potential,
    DarkNeutral,
}

impl From<ScenarioLens> for TelemetryLens {
    fn from(value: ScenarioLens) -> Self {
        match value {
            ScenarioLens::Geography => Self::Geography,
            ScenarioLens::Potential => Self::Potential,
            ScenarioLens::DarkNeutral => Self::DarkNeutral,
        }
    }
}

/// Offscreen color target format selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ProbeTextureFormat {
    #[default]
    Rgba8Unorm,
    Bgra8Unorm,
}

impl ProbeTextureFormat {
    pub fn to_wgpu(self) -> wgpu::TextureFormat {
        match self {
            Self::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
            Self::Bgra8Unorm => wgpu::TextureFormat::Bgra8Unorm,
        }
    }
}

/// Mouse button selector for scripted raw input playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProbeMouseButton {
    Left,
    Right,
}

/// Surface node selector supported in scenario patches and pick probes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum NodeSelector {
    Index(u32),
    NearestLatLon { lat_deg: f64, lon_deg: f64 },
    ChokepointSlug(String),
}

/// Optional Radar Mode state patch applied before running a step's raw inputs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RadarPatch {
    pub active: bool,
    pub center: Option<NodeSelector>,
    pub instant_settle: bool,
    pub zoom_steps: Option<f32>,
}

/// Optional declarative state patch applied at the start of a scenario step.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StatePatch {
    pub focus_body: Option<String>,
    pub face_node: Option<NodeSelector>,
    pub yaw_deg: Option<f64>,
    pub pitch_deg: Option<f64>,
    pub distance_km: Option<f64>,
    pub lens: Option<ScenarioLens>,
    pub show_corridors: Option<bool>,
    pub show_chokepoints: Option<bool>,
    #[serde(default)]
    pub show_terminator: Option<bool>,
    #[serde(default)]
    pub show_logistics: Option<bool>,
    #[serde(default)]
    pub show_power: Option<bool>,
    #[serde(default)]
    pub potential_spot: Option<bool>,
    #[serde(default)]
    pub combine_resources: Option<bool>,
    #[serde(default)]
    pub resource_categories: Option<Vec<String>>,
    #[serde(default)]
    pub tier_filter: Option<String>,
    #[serde(default)]
    pub chain_isolation: Option<String>,
    #[serde(default)]
    pub overlay_panel_open: Option<bool>,
    pub body_list_open: Option<bool>,
    pub org_panel_open: Option<bool>,
    pub selected_org_id: Option<u32>,
    pub selected_node: Option<NodeSelector>,
    pub clear_selection: bool,
    pub radar: Option<RadarPatch>,
    #[serde(default)]
    pub open_windows: Option<Vec<String>>,
    #[serde(default)]
    pub select_agent_id: Option<u32>,
    #[serde(default)]
    pub select_frictional_suborg: bool,
    #[serde(default)]
    pub select_interlocking_agent: bool,
    #[serde(default)]
    pub reset_window_layout: bool,
    #[serde(default)]
    pub matrix_scope_org: Option<bool>,
    #[serde(default)]
    pub econ_scope_org: Option<bool>,
    #[serde(default)]
    pub trends_tab: Option<String>,
}

/// Scripted raw input event routed through BOTH `egui::RawInput` and `ClientApp`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RawInputEvent {
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerButton {
        x: f32,
        y: f32,
        button: ProbeMouseButton,
        pressed: bool,
    },
    Click {
        x: f32,
        y: f32,
        button: ProbeMouseButton,
    },
    Drag {
        from_x: f32,
        from_y: f32,
        to_x: f32,
        to_y: f32,
        steps: u32,
        button: ProbeMouseButton,
    },
    Wheel {
        x: f32,
        y: f32,
        delta_y: f32,
    },
    Key {
        code: String,
        pressed: bool,
    },
    Text(String),
    WaitFrames {
        count: u32,
        dt_sec: f64,
    },
}

/// Target kind for automated projection -> pick round-trip probes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PickProbeKind {
    SurfaceNode { body: String, node_index: u32 },
    Chokepoint { slug: String },
    AstroBeacon { body: String },
}

/// Automated assertions evaluated at the end of a scenario step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StepAssertion {
    NonBlank {
        min_non_void_frac: f64,
        max_non_void_frac: f64,
    },
    MeanLuminance {
        min: f64,
        max: f64,
    },
    DiffFromStep {
        other_label: String,
        min_changed_frac: f64,
        max_changed_frac: f64,
        threshold: u8,
    },
    PickRoundTrip {
        kind: PickProbeKind,
        expect_hit: bool,
    },
    ExpectRadarActive(bool),
    ExpectLens(ScenarioLens),
    ExpectOrgPanelOpen(bool),
    ExpectSelectedAny(bool),
    ExpectMinPoints(usize),
    ExpectMinDashes(usize),
    ExpectMinIcons(usize),
}

fn default_true() -> bool {
    true
}

/// Single named step inside a declarative `client_probe` scenario.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScenarioStep {
    pub label: String,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub pixels_per_point: Option<f32>,
    #[serde(default)]
    pub advance_hours: u32,
    #[serde(default)]
    pub state: Option<StatePatch>,
    #[serde(default)]
    pub inputs: Vec<RawInputEvent>,
    #[serde(default = "default_true")]
    pub capture: bool,
    #[serde(default)]
    pub checks: Vec<StepAssertion>,
}

/// Top-level RON scenario file executed by `client_probe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScenarioFile {
    pub name: String,
    pub width: u32,
    pub height: u32,
    #[serde(default = "default_dpi")]
    pub pixels_per_point: f32,
    #[serde(default)]
    pub software_adapter: bool,
    #[serde(default)]
    pub format: ProbeTextureFormat,
    pub steps: Vec<ScenarioStep>,
}

fn default_dpi() -> f32 {
    1.0
}

impl ScenarioFile {
    pub fn load_ron(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("failed to read scenario '{}': {e}", path.display()))?;
        let scenario: Self = ron::from_str(&text)
            .map_err(|e| format!("failed to parse RON scenario '{}': {e}", path.display()))?;
        scenario.validate()?;
        Ok(scenario)
    }

    /// Validates dimensions, DPI, finite coordinates, unique labels, and diff references.
    pub fn validate(&self) -> Result<(), String> {
        if self.width == 0 || self.height == 0 {
            return Err("scenario width and height must be > 0".to_string());
        }
        if !self.pixels_per_point.is_finite() || self.pixels_per_point <= 0.0 {
            return Err("scenario pixels_per_point must be finite and > 0".to_string());
        }
        if self.steps.is_empty() {
            return Err("scenario must contain at least one step".to_string());
        }
        let mut seen_labels = HashSet::new();
        for step in &self.steps {
            if step.label.trim().is_empty() {
                return Err("scenario step label cannot be empty".to_string());
            }
            if !seen_labels.insert(step.label.clone()) {
                return Err(format!("duplicate scenario step label '{}'", step.label));
            }
            if let Some(w) = step.width
                && w == 0
            {
                return Err(format!("step '{}' width must be > 0", step.label));
            }
            if let Some(h) = step.height
                && h == 0
            {
                return Err(format!("step '{}' height must be > 0", step.label));
            }
            if let Some(ppp) = step.pixels_per_point
                && (!ppp.is_finite() || ppp <= 0.0)
            {
                return Err(format!(
                    "step '{}' pixels_per_point must be finite and > 0",
                    step.label
                ));
            }
            for check in &step.checks {
                if let StepAssertion::DiffFromStep { other_label, .. } = check
                    && !seen_labels.contains(other_label)
                {
                    return Err(format!(
                        "step '{}' references unknown or later DiffFromStep label '{other_label}'",
                        step.label
                    ));
                }
            }
            validate_step_inputs(&step.label, &step.inputs)?;
        }
        Ok(())
    }
}

fn validate_step_inputs(label: &str, inputs: &[RawInputEvent]) -> Result<(), String> {
    for ev in inputs {
        let coords_ok = match ev {
            RawInputEvent::PointerMove { x, y }
            | RawInputEvent::PointerButton { x, y, .. }
            | RawInputEvent::Click { x, y, .. } => x.is_finite() && y.is_finite(),
            RawInputEvent::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
                ..
            } => from_x.is_finite() && from_y.is_finite() && to_x.is_finite() && to_y.is_finite(),
            RawInputEvent::Wheel { x, y, delta_y } => {
                x.is_finite() && y.is_finite() && delta_y.is_finite()
            }
            RawInputEvent::WaitFrames { dt_sec, .. } => dt_sec.is_finite() && *dt_sec >= 0.0,
            RawInputEvent::Key { .. } | RawInputEvent::Text(_) => true,
        };
        if !coords_ok {
            return Err(format!("step '{label}' contains non-finite input coordinate"));
        }
    }
    Ok(())
}

/// Builds the canonical multi-view smoke suite validating lenses, overlays, org panel,
/// AEQD radar (1.0x and 1.5x DPI) with raw drag/North-align input, Mars/Phobos/Solar, and picking.
pub fn build_smoke_scenario(software_adapter: bool, format: ProbeTextureFormat) -> ScenarioFile {
    let non_blank = StepAssertion::NonBlank {
        min_non_void_frac: 0.005,
        max_non_void_frac: 0.99,
    };
    let mut steps = smoke_earth_steps(&non_blank);
    steps.extend(smoke_radar_steps(&non_blank));
    steps.extend(smoke_solar_steps(&non_blank));
    ScenarioFile {
        name: "canonical_smoke".to_string(),
        width: 1440,
        height: 900,
        pixels_per_point: 1.0,
        software_adapter,
        format,
        steps,
    }
}

fn smoke_earth_steps(non_blank: &StepAssertion) -> Vec<ScenarioStep> {
    vec![
        ScenarioStep {
            label: "earth_geography".into(),
            width: None,
            height: None,
            pixels_per_point: None,
            advance_hours: 24,
            state: Some(StatePatch {
                focus_body: Some("Earth".into()),
                lens: Some(ScenarioLens::Geography),
                yaw_deg: Some(15.0),
                pitch_deg: Some(32.0),
                distance_km: Some(26_000.0),
                show_logistics: Some(true),
                show_chokepoints: Some(true),
                show_terminator: Some(false),
                show_power: Some(false),
                ..Default::default()
            }),
            inputs: Vec::new(),
            capture: true,
            checks: vec![
                non_blank.clone(),
                StepAssertion::ExpectLens(ScenarioLens::Geography),
                StepAssertion::ExpectMinPoints(1000),
            ],
        },
        step_basic("earth_potential", Some(StatePatch {
            lens: Some(ScenarioLens::Potential),
            ..Default::default()
        }), vec![
            non_blank.clone(),
            StepAssertion::ExpectLens(ScenarioLens::Potential),
            diff_from("earth_geography", 0.002, 1.0, 4),
        ]),
        step_basic("earth_dark_power_term", Some(StatePatch {
            lens: Some(ScenarioLens::DarkNeutral),
            show_terminator: Some(true),
            show_power: Some(true),
            ..Default::default()
        }), vec![
            non_blank.clone(),
            StepAssertion::ExpectLens(ScenarioLens::DarkNeutral),
            diff_from("earth_potential", 0.002, 1.0, 4),
        ]),
        step_basic("earth_corr_on", Some(StatePatch {
            lens: Some(ScenarioLens::Geography),
            show_terminator: Some(false),
            show_power: Some(false),
            show_logistics: Some(true),
            show_chokepoints: Some(true),
            face_node: Some(NodeSelector::ChokepointSlug("suez_canal".into())),
            ..Default::default()
        }), vec![
            non_blank.clone(),
            StepAssertion::PickRoundTrip {
                kind: PickProbeKind::Chokepoint { slug: "suez_canal".into() },
                expect_hit: true,
            },
        ]),
        step_basic("earth_corr_off", Some(StatePatch {
            show_logistics: Some(false),
            show_chokepoints: Some(false),
            ..Default::default()
        }), vec![
            non_blank.clone(),
            diff_from("earth_corr_on", 0.0002, 0.8, 3),
        ]),
        step_basic("earth_org_inspector", Some(StatePatch {
            show_logistics: Some(true),
            show_chokepoints: Some(true),
            org_panel_open: Some(true),
            selected_node: Some(NodeSelector::NearestLatLon { lat_deg: 51.5, lon_deg: -0.1 }),
            ..Default::default()
        }), vec![
            non_blank.clone(),
            StepAssertion::ExpectOrgPanelOpen(true),
            StepAssertion::ExpectSelectedAny(true),
            diff_from("earth_corr_on", 0.02, 0.95, 4),
        ]),
    ]
}

fn smoke_radar_steps(non_blank: &StepAssertion) -> Vec<ScenarioStep> {
    vec![
        ScenarioStep {
            label: "radar_earth_1x".into(),
            width: None,
            height: None,
            pixels_per_point: Some(1.0),
            advance_hours: 0,
            state: Some(StatePatch {
                org_panel_open: Some(false),
                radar: Some(RadarPatch {
                    active: true,
                    center: Some(NodeSelector::NearestLatLon { lat_deg: 51.5, lon_deg: -0.1 }),
                    instant_settle: true,
                    zoom_steps: None,
                }),
                ..Default::default()
            }),
            inputs: vec![RawInputEvent::WaitFrames { count: 2, dt_sec: 0.02 }],
            capture: true,
            checks: vec![
                non_blank.clone(),
                StepAssertion::ExpectRadarActive(true),
                StepAssertion::PickRoundTrip {
                    kind: PickProbeKind::SurfaceNode { body: "Earth".into(), node_index: 0 },
                    expect_hit: true,
                },
            ],
        },
        ScenarioStep {
            label: "radar_after_drag".into(),
            width: None,
            height: None,
            pixels_per_point: None,
            advance_hours: 0,
            state: None,
            inputs: vec![
                RawInputEvent::Drag {
                    from_x: 720.0,
                    from_y: 450.0,
                    to_x: 560.0,
                    to_y: 380.0,
                    steps: 10,
                    button: ProbeMouseButton::Left,
                },
                RawInputEvent::WaitFrames { count: 12, dt_sec: 0.02 },
            ],
            capture: true,
            checks: vec![
                non_blank.clone(),
                StepAssertion::ExpectRadarActive(true),
                diff_from("radar_earth_1x", 0.002, 0.95, 4),
            ],
        },
        ScenarioStep {
            label: "radar_after_north".into(),
            width: None,
            height: None,
            pixels_per_point: None,
            advance_hours: 0,
            state: None,
            inputs: vec![
                RawInputEvent::Key { code: "KeyN".into(), pressed: true },
                RawInputEvent::Key { code: "KeyN".into(), pressed: false },
                RawInputEvent::WaitFrames { count: 18, dt_sec: 0.02 },
            ],
            capture: true,
            checks: vec![non_blank.clone(), StepAssertion::ExpectRadarActive(true)],
        },
        ScenarioStep {
            label: "radar_earth_1p5x".into(),
            width: Some(2160),
            height: Some(1350),
            pixels_per_point: Some(1.5),
            advance_hours: 0,
            state: Some(StatePatch {
                org_panel_open: Some(true),
                ..Default::default()
            }),
            inputs: vec![RawInputEvent::WaitFrames { count: 2, dt_sec: 0.02 }],
            capture: true,
            checks: vec![
                non_blank.clone(),
                StepAssertion::ExpectRadarActive(true),
                StepAssertion::ExpectOrgPanelOpen(true),
            ],
        },
    ]
}

fn smoke_solar_steps(non_blank: &StepAssertion) -> Vec<ScenarioStep> {
    vec![
        step_basic("mars_view", Some(StatePatch {
            org_panel_open: Some(false),
            clear_selection: true,
            radar: Some(RadarPatch {
                active: false,
                center: None,
                instant_settle: true,
                zoom_steps: None,
            }),
            focus_body: Some("Mars".into()),
            lens: Some(ScenarioLens::Geography),
            yaw_deg: Some(25.0),
            pitch_deg: Some(22.0),
            distance_km: Some(14_000.0),
            ..Default::default()
        }), vec![non_blank.clone(), StepAssertion::ExpectRadarActive(false)]),
        step_basic("phobos_view", Some(StatePatch {
            focus_body: Some("Phobos".into()),
            distance_km: Some(50.0),
            ..Default::default()
        }), vec![non_blank.clone()]),
        step_basic("solar_overview", Some(StatePatch {
            focus_body: Some("Sun".into()),
            pitch_deg: Some(38.0),
            distance_km: Some(5.5e8),
            ..Default::default()
        }), vec![
            non_blank.clone(),
            StepAssertion::ExpectMinIcons(10),
            StepAssertion::PickRoundTrip {
                kind: PickProbeKind::AstroBeacon { body: "Venus".into() },
                expect_hit: true,
            },
        ]),
    ]
}

fn step_basic(label: &str, state: Option<StatePatch>, checks: Vec<StepAssertion>) -> ScenarioStep {
    ScenarioStep {
        label: label.to_string(),
        width: None,
        height: None,
        pixels_per_point: None,
        advance_hours: 0,
        state,
        inputs: Vec::new(),
        capture: true,
        checks,
    }
}

fn diff_from(other: &str, min_changed_frac: f64, max_changed_frac: f64, threshold: u8) -> StepAssertion {
    StepAssertion::DiffFromStep {
        other_label: other.to_string(),
        min_changed_frac,
        max_changed_frac,
        threshold,
    }
}
