//! Monotone telemetry HUD facade delegating layout and window chrome to `crate::ui`.

use egui::Ui;
use sim_core::{AstroNodeId, SimClock, TelemetryLens};

use crate::picking::PickTarget;
use crate::radar_hud::RadarHudView;
use crate::scene::SceneState;
use crate::ui::top_bar::TopBarActions;
use crate::ui::{UiAction, UiWindowKind, UiWorkspace, theme};

/// State for the strictly monotone `egui-wgpu` telemetry overlay.
#[derive(Debug, Clone)]
pub struct HudState {
    pub lens: TelemetryLens,
    pub show_corridors: bool,
    pub show_chokepoints: bool,
    pub focused_body: AstroNodeId,
    pub hovered: Option<PickTarget>,
    pub selected: Option<PickTarget>,
    pub ui: UiWorkspace,
}

/// User actions emitted by the HUD for `ClientApp` to apply cleanly.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Default, Clone, PartialEq)]
pub struct HudActions {
    pub toggle_pause: bool,
    pub set_time_scale: Option<f64>,
    pub set_lens: Option<TelemetryLens>,
    pub toggle_corridors: bool,
    pub toggle_chokepoints: bool,
    pub focus_body: Option<AstroNodeId>,
    pub toggle_radar: bool,
    pub align_north: bool,
    pub ui_actions: Vec<UiAction>,
}

impl From<TopBarActions> for HudActions {
    fn from(value: TopBarActions) -> Self {
        Self {
            toggle_pause: value.toggle_pause,
            set_time_scale: value.set_time_scale,
            set_lens: value.set_lens,
            toggle_corridors: value.toggle_corridors,
            toggle_chokepoints: value.toggle_chokepoints,
            focus_body: value.focus_body,
            toggle_radar: value.toggle_radar,
            align_north: value.align_north,
            ui_actions: value.ui_actions,
        }
    }
}

impl HudState {
    pub fn new(focused_body: AstroNodeId) -> Self {
        Self {
            lens: TelemetryLens::BoneWhite,
            show_corridors: true,
            show_chokepoints: true,
            focused_body,
            hovered: None,
            selected: None,
            ui: UiWorkspace::new(),
        }
    }

    /// Returns whether the specified floating telemetry window is currently open.
    pub fn is_window_open(&self, kind: UiWindowKind) -> bool {
        self.ui.window_mgr.is_open(kind)
    }

    /// Toggles the specified floating telemetry window open or closed.
    pub fn toggle_window(&mut self, kind: UiWindowKind) {
        self.ui.window_mgr.toggle(kind);
    }

    /// Toggles the read-only `Organisation / GovernanceStructure` window (`ORG` / `KeyO`).
    pub fn toggle_org_panel(&mut self) {
        self.toggle_window(UiWindowKind::Org);
    }

    /// Toggles Layer 2 corridor dot-chains and chokepoint/stalled-cargo icon overlays.
    pub fn apply_overlay_toggles(&mut self, toggle_corridors: bool, toggle_chokepoints: bool) {
        if toggle_corridors {
            self.show_corridors = !self.show_corridors;
        }
        if toggle_chokepoints {
            self.show_chokepoints = !self.show_chokepoints;
        }
    }

    /// Applies strictly monotone dark charcoal/slate/bone-white telemetry styling to `egui`.
    pub fn configure_style(ctx: &egui::Context) {
        theme::configure_style(ctx);
    }

    /// Renders the HUD without radar reticle (used by unit tests).
    #[cfg(test)]
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        clock: SimClock,
        camera_dist_km: f64,
        scene: &SceneState,
    ) -> HudActions {
        self.draw_with_radar(ui, clock, camera_dist_km, scene, None)
    }

    /// Renders the top bar, optional body drawer, selection card, radar reticle, and open windows.
    pub fn draw_with_radar(
        &mut self,
        ui: &mut Ui,
        clock: SimClock,
        camera_dist_km: f64,
        scene: &SceneState,
        radar: Option<&RadarHudView<'_>>,
    ) -> HudActions {
        self.ui
            .draw(
                ui,
                clock,
                self.lens,
                self.show_corridors,
                self.show_chokepoints,
                self.hovered,
                self.selected,
                self.focused_body,
                camera_dist_km,
                scene,
                radar,
            )
            .into()
    }
}
