//! Collapsible monotone `FLOW & OVERLAYS` panel: potential metric, chain isolation,
//! `Combine` superposition, tier filter, and 13 color-swatched `ResourceCategory` tickboxes.

use egui::{
    Align2, Area, Color32, CornerRadius, Frame, Id, Margin, ScrollArea, Sense, Stroke, Ui,
};
use sim_core::{ResourceCategory, SurfaceNodeId};
use sim_data::EARTH_ID;

use crate::overlay_state::{
    ChainIsolationMode, OverlayState, PotentialMetric, TierFilter, resource_category_rgb,
    resource_category_short_name,
};
use crate::picking::PickTarget;
use crate::ui::theme::{
    BONE_WHITE, DIM_SLATE, HAIRLINE, PANEL_BG, WIDGET_ACTIVE_BG, WIDGET_BG, mono_chip, mono_small,
    section_header,
};

/// Pure UI intents emitted by `draw_overlay_panel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayPanelAction {
    Close,
    SetPotentialMetric(PotentialMetric),
    SetChainIsolation(ChainIsolationMode),
    ToggleCombine,
    SetTierFilter(TierFilter),
    ToggleResource(ResourceCategory),
    SetAllResources(bool),
}

const PANEL_WIDTH: f32 = 256.0;
const LEFT_OFFSET_CLOSED_DRAWER: f32 = 8.0;
const LEFT_OFFSET_OPEN_DRAWER: f32 = 190.0;

/// Renders the collapsible `FLOW & OVERLAYS` floating panel without overlapping `BODIES`.
#[allow(clippy::too_many_arguments)]
pub fn draw_overlay_panel(
    ctx: &egui::Context,
    open: bool,
    body_drawer_open: bool,
    top_inset_y: f32,
    max_height: f32,
    overlays: &OverlayState,
    selected: Option<PickTarget>,
    out_actions: &mut Vec<OverlayPanelAction>,
) {
    if !open {
        return;
    }
    let x_offset = if body_drawer_open {
        LEFT_OFFSET_OPEN_DRAWER
    } else {
        LEFT_OFFSET_CLOSED_DRAWER
    };
    let y_offset = (top_inset_y + 6.0).max(52.0);
    let estimated_content_h = 385.0_f32;
    let needs_scroll = max_height < estimated_content_h;
    let safe_max_h = max_height.clamp(140.0, 620.0);

    let frame = Frame::new()
        .fill(PANEL_BG)
        .stroke(Stroke::new(1.0, HAIRLINE))
        .inner_margin(Margin::symmetric(8, 6));

    Area::new(Id::unique("flow_overlays_panel"))
        .anchor(Align2::LEFT_TOP, [x_offset, y_offset])
        .constrain(true)
        .fade_in(false)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.set_width(PANEL_WIDTH);
                ui.horizontal(|ui| {
                    ui.label(mono_small("FLOW & OVERLAYS", BONE_WHITE));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if mono_chip(ui, "X", false) {
                            out_actions.push(OverlayPanelAction::Close);
                        }
                    });
                });
                ui.separator();

                let mut draw_body = |ui: &mut Ui| {
                    draw_potential_section(ui, overlays, out_actions);
                    ui.add_space(4.0);
                    draw_chain_section(ui, overlays, selected, out_actions);
                    ui.add_space(4.0);
                    draw_combine_and_tier_section(ui, overlays, out_actions);
                    ui.add_space(4.0);
                    draw_resource_grid(ui, overlays, out_actions);
                };
                if needs_scroll {
                    ScrollArea::vertical()
                        .id_salt("flow_overlays_panel_scroll")
                        .max_height(safe_max_h - 32.0)
                        .auto_shrink([false, true])
                        .show(ui, draw_body);
                } else {
                    draw_body(ui);
                }
            });
        });
}

fn draw_potential_section(
    ui: &mut Ui,
    overlays: &OverlayState,
    out_actions: &mut Vec<OverlayPanelAction>,
) {
    section_header(ui, "POTENTIAL METRIC");
    ui.horizontal(|ui| {
        for metric in [PotentialMetric::Pipeline, PotentialMetric::Spot] {
            if mono_chip(ui, metric.label(), overlays.potential_metric == metric) {
                out_actions.push(OverlayPanelAction::SetPotentialMetric(metric));
            }
        }
    });
}

fn draw_chain_section(
    ui: &mut Ui,
    overlays: &OverlayState,
    selected: Option<PickTarget>,
    out_actions: &mut Vec<OverlayPanelAction>,
) {
    section_header(ui, "CHAIN ISOLATION");
    ui.horizontal_wrapped(|ui| {
        for mode in ChainIsolationMode::ALL {
            if mono_chip(ui, mode.label(), overlays.chain_isolation == mode) {
                out_actions.push(OverlayPanelAction::SetChainIsolation(mode));
            }
        }
    });
    let hint = match selected {
        Some(PickTarget::SurfaceNode(SurfaceNodeId { body_id, node_index }))
            if body_id == EARTH_ID =>
        {
            format!("NODE #{node_index}")
        }
        _ if overlays.chain_isolation != ChainIsolationMode::Off => {
            "SELECT EARTH NODE".to_owned()
        }
        _ => "IDLE (CLICK NODE)".to_owned(),
    };
    ui.label(mono_small(&hint, DIM_SLATE));
}

fn draw_combine_and_tier_section(
    ui: &mut Ui,
    overlays: &OverlayState,
    out_actions: &mut Vec<OverlayPanelAction>,
) {
    section_header(ui, "VECTOR FIELD");
    let combine_label = if overlays.combine_resources {
        "[x] COMBINE NET"
    } else {
        "[ ] COMBINE NET"
    };
    if mono_chip(ui, combine_label, overlays.combine_resources) {
        out_actions.push(OverlayPanelAction::ToggleCombine);
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(mono_small("TIER", DIM_SLATE));
        for tier in TierFilter::ALL {
            if mono_chip(ui, tier.label(), overlays.tier_filter == tier) {
                out_actions.push(OverlayPanelAction::SetTierFilter(tier));
            }
        }
    });
}

fn draw_resource_grid(
    ui: &mut Ui,
    overlays: &OverlayState,
    out_actions: &mut Vec<OverlayPanelAction>,
) {
    section_header(ui, "RESOURCE FIELDS");
    ui.horizontal(|ui| {
        let all_on = overlays.resource_enabled.iter().all(|&v| v);
        let none_on = !overlays.any_resource_enabled();
        if mono_chip(ui, "ALL", all_on) {
            out_actions.push(OverlayPanelAction::SetAllResources(true));
        }
        if mono_chip(ui, "NONE", none_on) {
            out_actions.push(OverlayPanelAction::SetAllResources(false));
        }
    });
    egui::Grid::new("resource_field_tickboxes")
        .num_columns(2)
        .spacing([8.0, 3.0])
        .show(ui, |ui| {
            for (idx, cat) in ResourceCategory::ALL.into_iter().enumerate() {
                let enabled = overlays.is_resource_enabled(cat);
                let rgb = resource_category_rgb(cat);
                let swatch = Color32::from_rgb(
                    (rgb[0] * 255.0) as u8,
                    (rgb[1] * 255.0) as u8,
                    (rgb[2] * 255.0) as u8,
                );
                if draw_resource_chip(ui, resource_category_short_name(cat), swatch, enabled) {
                    out_actions.push(OverlayPanelAction::ToggleResource(cat));
                }
                if idx % 2 == 1 {
                    ui.end_row();
                }
            }
        });
}

fn draw_resource_chip(ui: &mut Ui, label: &str, swatch: Color32, active: bool) -> bool {
    let desired = egui::vec2(112.0, 18.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let fill = if active { WIDGET_ACTIVE_BG } else { WIDGET_BG };
    let border = if active { BONE_WHITE } else { HAIRLINE };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, fill);
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    let sw_rect = egui::Rect::from_min_size(
        egui::pos2(rect.min.x + 4.0, rect.center().y - 4.0),
        egui::vec2(8.0, 8.0),
    );
    let sw_col = if active {
        swatch
    } else {
        Color32::from_rgb(swatch.r() / 3, swatch.g() / 3, swatch.b() / 3)
    };
    painter.rect_filled(sw_rect, CornerRadius::ZERO, sw_col);
    let text_col = if active { BONE_WHITE } else { DIM_SLATE };
    let mark = if active { "x" } else { " " };
    painter.text(
        egui::pos2(rect.min.x + 16.0, rect.center().y),
        Align2::LEFT_CENTER,
        format!("[{mark}] {label}"),
        egui::FontId::monospace(10.0),
        text_col,
    );
    resp.clicked()
}
