//! Compact bottom-right selection telemetry card with contextual deep-link action chips.

use egui::{Align2, Area, Frame, Id, Margin, ScrollArea, Stroke, Ui};
use sim_core::{AstroNodeId, OrganisationId, SurfaceNodeId};
use sim_data::EARTH_ID;

use crate::picking::PickTarget;
use crate::radar_hud::{RadarHudView, format_radar_footer_line};
use crate::scene::SceneState;
use crate::scene_inspect::{TargetTelemetry, inspect_target};
use crate::time_fmt::format_distance_km;
use crate::ui::theme::{BONE_WHITE, DIM_SLATE, HAIRLINE, PANEL_BG, mono_chip, mono_small, mono_text};
use crate::ui::types::{UiAction, UiTarget, UiWindowKind};

const MAX_CARD_WIDTH: f32 = 308.0;
const MIN_CARD_WIDTH: f32 = 240.0;
const CARD_OFFSET_X: f32 = -6.0;
const CARD_OFFSET_Y: f32 = -6.0;

/// Renders the anchored bottom-right selection card, contextual deep links, and camera footer.
#[allow(clippy::too_many_arguments)]
pub fn draw_selection_card(
    ui: &Ui,
    ctx: &egui::Context,
    hovered: Option<PickTarget>,
    selected: Option<PickTarget>,
    focused_body: AstroNodeId,
    camera_dist_km: f64,
    scene: &SceneState,
    radar: Option<&RadarHudView<'_>>,
    is_pinned: bool,
    out_actions: &mut Vec<UiAction>,
) {
    let selected_info = selected.and_then(|t| inspect_target(scene, t));
    let hovered_info = hovered
        .filter(|h| Some(*h) != selected)
        .and_then(|t| inspect_target(scene, t));

    let focus_name = scene
        .index_of(focused_body)
        .map_or("UNKNOWN", |idx| scene.bodies[idx].node.name);

    let avail = ui.available_rect_before_wrap();
    let cap_w = if avail.width() < 1200.0 { 276.0 } else { MAX_CARD_WIDTH };
    let max_width = (avail.width() - 20.0).clamp(200.0, cap_w);
    let min_width = MIN_CARD_WIDTH.min(max_width);
    let max_scroll_h = if avail.height() < 680.0 {
        (avail.height() * 0.42 - 72.0).max(88.0)
    } else {
        (avail.height() - 120.0).max(72.0)
    };
    let line_count = selected_info.as_ref().map_or(0, |s| s.lines.len() + 2)
        + hovered_info.as_ref().map_or(0, |h| h.lines.len() + 3)
        + usize::from(selected_info.is_none() && hovered_info.is_none()) * 2;
    let use_scroll = (line_count as f32) * 16.0 > max_scroll_h;

    let frame = Frame::new()
        .fill(PANEL_BG)
        .stroke(Stroke::new(1.0, HAIRLINE))
        .inner_margin(Margin::symmetric(10, 8));

    Area::new(Id::unique("telemetry_selection_card"))
        .anchor(Align2::RIGHT_BOTTOM, [CARD_OFFSET_X, CARD_OFFSET_Y])
        .constrain(true)
        .fade_in(false)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.set_min_width(min_width);
                ui.set_max_width(max_width);

                draw_card_telemetry(
                    ui,
                    selected_info.as_ref(),
                    hovered_info.as_ref(),
                    use_scroll,
                    max_scroll_h,
                );

                if let Some(target) = selected {
                    ui.separator();
                    draw_action_strip(ui, scene, target, is_pinned, out_actions);
                }

                ui.separator();
                draw_footer(ui, focus_name, camera_dist_km, radar);
            });
        });
}

fn draw_card_telemetry(
    ui: &mut Ui,
    selected_info: Option<&TargetTelemetry>,
    hovered_info: Option<&TargetTelemetry>,
    use_scroll: bool,
    max_scroll_h: f32,
) {
    let draw_body = |ui: &mut Ui| {
        if let Some(sel) = selected_info {
            draw_telemetry_block(ui, "SELECTED", sel);
        }
        if let Some(hov) = hovered_info {
            if selected_info.is_some() {
                ui.separator();
            }
            draw_telemetry_block(ui, "HOVERED", hov);
        }
        if selected_info.is_none() && hovered_info.is_none() {
            ui.label(mono_small("TELEMETRY INSPECTOR", DIM_SLATE));
            ui.label(mono_text("HOVER OR CLICK TARGET", BONE_WHITE));
        }
    };

    if use_scroll {
        ScrollArea::vertical()
            .id_salt("telemetry_selection_card_scroll")
            .max_height(max_scroll_h)
            .auto_shrink([false, true])
            .show(ui, draw_body);
    } else {
        draw_body(ui);
    }
}

fn draw_telemetry_block(ui: &mut Ui, header: &str, info: &TargetTelemetry) {
    ui.label(mono_small(&format!("{header} // {}", info.subtitle), DIM_SLATE));
    ui.label(mono_text(&info.title, BONE_WHITE));
    for line in &info.lines {
        ui.label(mono_text(line, BONE_WHITE));
    }
}

fn draw_action_strip(
    ui: &mut Ui,
    scene: &SceneState,
    target: PickTarget,
    is_pinned: bool,
    out_actions: &mut Vec<UiAction>,
) {
    let pin_label = if is_pinned { "[UNPIN]" } else { "[PIN]" };
    ui.horizontal_wrapped(|ui| match target {
        PickTarget::SurfaceNode(node_id) => {
            let ui_target = UiTarget::SurfaceNode(node_id);
            if mono_chip(ui, "[MATRIX]", false) {
                out_actions.push(UiAction::OpenWindow {
                    kind: UiWindowKind::Matrix,
                    target: Some(ui_target),
                    lock: true,
                });
            }
            if mono_chip(ui, "[ECON]", false) {
                out_actions.push(UiAction::OpenWindow {
                    kind: UiWindowKind::Econ,
                    target: Some(ui_target),
                    lock: true,
                });
            }
            if mono_chip(ui, "[TRENDS]", false) {
                out_actions.push(UiAction::OpenWindow {
                    kind: UiWindowKind::Trends,
                    target: Some(ui_target),
                    lock: true,
                });
            }
            if let Some(org_id) = surface_node_sovereign_org(scene, node_id)
                && mono_chip(ui, "[ORG ->]", false)
            {
                out_actions.push(UiAction::OpenWindow {
                    kind: UiWindowKind::Org,
                    target: Some(UiTarget::Organisation(org_id)),
                    lock: true,
                });
            }
            if mono_chip(ui, pin_label, is_pinned) {
                out_actions.push(UiAction::ToggleWatchPin(ui_target));
            }
        }
        PickTarget::AstroBeacon(body_id) => {
            let ui_target = UiTarget::AstroBeacon(body_id);
            if mono_chip(ui, "[TRENDS]", false) {
                out_actions.push(UiAction::OpenWindow {
                    kind: UiWindowKind::Trends,
                    target: Some(ui_target),
                    lock: true,
                });
            }
            if mono_chip(ui, pin_label, is_pinned) {
                out_actions.push(UiAction::ToggleWatchPin(ui_target));
            }
        }
    });
}

fn draw_footer(
    ui: &mut Ui,
    focus_name: &str,
    camera_dist_km: f64,
    radar: Option<&RadarHudView<'_>>,
) {
    let cam_line = format!(
        "FOCUS {} // RNG {}",
        focus_name.to_uppercase(),
        format_distance_km(camera_dist_km)
    );
    ui.label(mono_small(&cam_line, DIM_SLATE));
    if let Some(rv) = radar
        && rv.radar.is_engaged()
    {
        ui.label(mono_small(&format_radar_footer_line(rv), DIM_SLATE));
    }
}

fn surface_node_sovereign_org(scene: &SceneState, node_id: SurfaceNodeId) -> Option<OrganisationId> {
    if node_id.body_id != EARTH_ID {
        return None;
    }
    scene
        .earth_telemetry
        .node_meta
        .get(node_id.node_index as usize)?
        .sovereign_org_id
}
