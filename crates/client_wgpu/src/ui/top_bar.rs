//! Lean single top telemetry bar with clock, map overlays, window toggles, and global pulse.

use egui::{Frame, Margin, Panel, Stroke, Ui};
use sim_core::{AstroNodeId, SimClock, TelemetryLens};

use crate::lenses::LENS_BUTTONS;
use crate::overlay_state::OverlayState;
use crate::radar_hud::RadarHudView;
use crate::scene::SceneState;
use crate::society_cache::MacroSummarySnapshot;
use crate::society_fmt::format_credits;
use crate::telemetry_detail::GovernanceSummarySnapshot;
use crate::time_fmt::format_sim_utc;
use crate::ui::theme::{BONE_WHITE, DIM_SLATE, HAIRLINE, PANEL_BG, mono_button, mono_chip, mono_small, mono_text};
use crate::ui::types::{UiAction, UiWindowKind};
use crate::ui::window_mgr::WindowManager;

/// Time-dilation presets spanning `1 ms/s .. 1 d/s`.
const TIME_PRESETS: [(&str, f64); 6] = [
    ("1ms/s", 0.001),
    ("1s/s", 1.0),
    ("1m/s", 60.0),
    ("1h/s", 3_600.0),
    ("6h/s", 21_600.0),
    ("1d/s", 86_400.0),
];

/// Actions emitted by `draw_top_bar` for the client shell to apply.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Default, Clone, PartialEq)]
pub struct TopBarActions {
    pub toggle_pause: bool,
    pub set_time_scale: Option<f64>,
    pub set_lens: Option<TelemetryLens>,
    pub toggle_terminator: bool,
    pub toggle_logistics: bool,
    pub toggle_power: bool,
    pub toggle_chokepoints: bool,
    pub toggle_overlay_panel: bool,
    pub focus_body: Option<AstroNodeId>,
    pub toggle_radar: bool,
    pub align_north: bool,
    pub toggle_body_drawer: bool,
    pub ui_actions: Vec<UiAction>,
    pub overlay_panel_actions: Vec<crate::ui::overlay_panel::OverlayPanelAction>,
}

/// Renders the lean monotone top bar using `horizontal_wrapped` so `960x600` never clips.
#[allow(clippy::too_many_arguments)]
pub fn draw_top_bar(
    ui: &mut Ui,
    clock: SimClock,
    lens: TelemetryLens,
    overlays: &OverlayState,
    overlay_panel_open: bool,
    body_drawer_open: bool,
    window_mgr: &WindowManager,
    radar: Option<&RadarHudView<'_>>,
    scene: &SceneState,
) -> TopBarActions {
    let mut actions = TopBarActions::default();
    let frame = Frame::new()
        .fill(PANEL_BG)
        .stroke(Stroke::new(1.0, HAIRLINE))
        .inner_margin(Margin::symmetric(8, 4));

    Panel::top("telemetry_top_bar")
        .resizable(false)
        .frame(frame)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.horizontal_wrapped(|ui| {
                draw_clock_cluster(ui, clock, &mut actions);
                ui.separator();
                draw_map_cluster(
                    ui,
                    lens,
                    overlays,
                    overlay_panel_open,
                    body_drawer_open,
                    radar,
                    &mut actions,
                );
            });
            ui.horizontal_wrapped(|ui| {
                draw_window_cluster(ui, window_mgr, &mut actions);
                ui.separator();
                draw_global_pulse_button(ui, scene, &mut actions);
            });
        });

    actions
}

fn draw_clock_cluster(ui: &mut Ui, clock: SimClock, actions: &mut TopBarActions) {
    ui.label(mono_text(&format_sim_utc(clock.sim_time_sec), BONE_WHITE));
    if mono_button(ui, if clock.paused { "PAUSED" } else { "LIVE" }, clock.paused) {
        actions.toggle_pause = true;
    }
    for (label, scale) in TIME_PRESETS {
        let active = (clock.time_scale - scale).abs() <= scale * 1.0e-6;
        if mono_chip(ui, label, active) {
            actions.set_time_scale = Some(scale);
        }
    }
}

fn draw_map_cluster(
    ui: &mut Ui,
    lens: TelemetryLens,
    overlays: &OverlayState,
    overlay_panel_open: bool,
    body_drawer_open: bool,
    radar: Option<&RadarHudView<'_>>,
    actions: &mut TopBarActions,
) {
    ui.label(mono_small("MAP", DIM_SLATE));
    if mono_chip(ui, "BODIES", body_drawer_open) {
        actions.toggle_body_drawer = true;
    }
    for (label, btn_lens) in LENS_BUTTONS {
        if mono_chip(ui, label, lens == btn_lens) {
            actions.set_lens = Some(btn_lens);
        }
    }
    ui.separator();
    if mono_chip(ui, "TERM", overlays.show_terminator) {
        actions.toggle_terminator = true;
    }
    if mono_chip(ui, "FLOW", overlays.show_logistics) {
        actions.toggle_logistics = true;
    }
    if mono_chip(ui, "PWR", overlays.show_power) {
        actions.toggle_power = true;
    }
    if mono_chip(ui, "CHOKE", overlays.show_chokepoints) {
        actions.toggle_chokepoints = true;
    }
    if mono_chip(ui, "FILTERS", overlay_panel_open) {
        actions.toggle_overlay_panel = true;
    }
    let radar_active = radar.is_some_and(|r| r.radar.active);
    if mono_chip(ui, "RADAR", radar_active) {
        actions.toggle_radar = true;
    }
    if radar_active && mono_chip(ui, "NORTH", false) {
        actions.align_north = true;
    }
}

fn draw_window_cluster(ui: &mut Ui, window_mgr: &WindowManager, actions: &mut TopBarActions) {
    ui.label(mono_small("WINDOWS", DIM_SLATE));
    for kind in UiWindowKind::ALL {
        let active = window_mgr.is_open(kind);
        if mono_chip(ui, kind.shortcut_tag(), active) {
            actions.ui_actions.push(UiAction::ToggleWindow(kind));
        }
    }
    if mono_chip(ui, "RESET", false) {
        actions.ui_actions.push(UiAction::ResetWindowLayout);
    }
}

fn draw_global_pulse_button(ui: &mut Ui, scene: &SceneState, actions: &mut TopBarActions) {
    let label = format_global_pulse_label(
        scene.earth_telemetry.macro_summary,
        scene.earth_telemetry.governance_summary,
    );
    if mono_chip(ui, &label, false) {
        actions.ui_actions.push(UiAction::OpenWindow {
            kind: UiWindowKind::Trends,
            target: None,
            lock: false,
        });
    }
}

/// Formats the compact global macro + sub-org divergence pulse indicator in the top bar.
pub fn format_global_pulse_label(
    macro_summary: Option<MacroSummarySnapshot>,
    gov_summary: Option<GovernanceSummarySnapshot>,
) -> String {
    let (grp, unemp, cpi) = match macro_summary {
        Some(m) => (
            format_credits(m.total_global_grp),
            format!("{:.1}%", m.unemployment_rate * 100.0),
            format!("{:.2}", m.cpi),
        ),
        None => ("--".to_owned(), "--".to_owned(), "--".to_owned()),
    };
    let (fric, auto) = gov_summary.map_or((0, 0), |g| (g.frictional_suborgs, g.autonomous_suborgs));
    format!("GRP {grp} | UNEMP {unemp} | CPI {cpi} | SUB F:{fric}/A:{auto}")
}
