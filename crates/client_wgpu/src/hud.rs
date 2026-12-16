use sim_core::{AstroNodeId, TelemetryLens};

use crate::picking::PickTarget;

/// State for the strictly monotone `egui-wgpu` telemetry overlay.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct HudState {
    pub lens: TelemetryLens,
    pub focused_body: AstroNodeId,
    pub hovered: Option<PickTarget>,
    pub selected: Option<PickTarget>,
}

impl HudState {
    pub fn new(focused_body: AstroNodeId) -> Self {
        Self {
            lens: TelemetryLens::BoneWhite,
            focused_body,
            hovered: None,
            selected: None,
        }
    }
}
