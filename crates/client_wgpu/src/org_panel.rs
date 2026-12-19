//! Read-only docked monotone `Organisation` / `GovernanceStructure` inspector panel (`ORG` / `KeyO`).

use egui::{Frame, Margin, Panel, ScrollArea, Stroke, Ui};
use sim_core::{OrganisationId, SurfaceNodeId};
use sim_data::EARTH_ID;

use crate::hud::{BONE_WHITE, DIM_SLATE, HAIRLINE, PANEL_BG, mono_button, mono_text};
use crate::lenses::EarthNodeMeta;
use crate::picking::PickTarget;
use crate::scene::SceneState;
use crate::society_cache::{MacroSummarySnapshot, OrgInspectorSnapshot};
use crate::society_fmt::{
    format_cohort_indices_line, format_cohort_pop_unemp_line, format_macro_summary_line,
    format_org_header, format_org_ledger_lines, format_org_policy_line, format_priority_bar_lines,
    format_seat_header_line, format_seat_occupant_line, format_top_sectors_line,
    format_wealth_bar_line,
};

/// Docked width of the right-side `ORG` inspector panel in logical pixels.
pub const ORG_PANEL_WIDTH: f32 = 316.0;

/// Read-only selection and visibility state for the monotone `ORG` inspector panel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrgPanelState {
    pub open: bool,
    pub selected_org: Option<OrganisationId>,
    last_synced_node: Option<SurfaceNodeId>,
}

impl OrgPanelState {
    /// Toggles panel visibility; re-syncs default org on open if a sovereign node is selected.
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.last_synced_node = None;
        }
    }

    /// Resolves the active index into `orgs`, defaulting to a newly selected Earth node's sovereign org.
    pub fn resolve_active_index(
        &mut self,
        orgs: &[OrgInspectorSnapshot],
        selected_target: Option<PickTarget>,
        node_meta: &[EarthNodeMeta],
    ) -> Option<usize> {
        if orgs.is_empty() {
            self.selected_org = None;
            return None;
        }
        if let Some(PickTarget::SurfaceNode(node_id)) = selected_target
            && self.last_synced_node != Some(node_id)
        {
            self.last_synced_node = Some(node_id);
            if node_id.body_id == EARTH_ID
                && let Some(org_id) = node_meta
                    .get(node_id.node_index as usize)
                    .and_then(|m| m.sovereign_org_id)
                && orgs.iter().any(|o| o.id == org_id)
            {
                self.selected_org = Some(org_id);
            }
        }
        let idx = self
            .selected_org
            .and_then(|id| orgs.iter().position(|o| o.id == id))
            .unwrap_or(0);
        self.selected_org = Some(orgs[idx].id);
        Some(idx)
    }

    /// Cycles the active organisation backward (`-1`) or forward (`+1`) with wraparound.
    pub fn cycle(&mut self, orgs: &[OrgInspectorSnapshot], delta: isize) {
        if orgs.is_empty() {
            self.selected_org = None;
            return;
        }
        let len = orgs.len();
        let current = self
            .selected_org
            .and_then(|id| orgs.iter().position(|o| o.id == id))
            .unwrap_or(0);
        let step = delta.unsigned_abs() % len;
        let next = if delta >= 0 {
            (current + step) % len
        } else {
            (current + len - step) % len
        };
        self.selected_org = Some(orgs[next].id);
    }
}

/// Renders the docked right-side read-only `Organisation / GovernanceStructure` panel when open.
pub fn draw_org_panel(
    state: &mut OrgPanelState,
    ui: &mut Ui,
    selected_target: Option<PickTarget>,
    scene: &SceneState,
) {
    if !state.open {
        return;
    }
    let orgs = &scene.earth_telemetry.orgs;
    let active_idx =
        state.resolve_active_index(orgs, selected_target, &scene.earth_telemetry.node_meta);

    let frame = Frame::new()
        .fill(PANEL_BG)
        .stroke(Stroke::new(1.0, HAIRLINE))
        .inner_margin(Margin::symmetric(10, 8));

    Panel::right("org_inspector_panel")
        .resizable(false)
        .exact_size(ORG_PANEL_WIDTH)
        .frame(frame)
        .show(ui, |ui| {
            draw_panel_header(state, ui, orgs, active_idx);
            ui.separator();
            draw_global_macro_block(ui, scene.earth_telemetry.macro_summary);
            ui.separator();
            let Some(idx) = active_idx.and_then(|_| {
                state
                    .selected_org
                    .and_then(|id| orgs.iter().position(|o| o.id == id))
            }) else {
                ui.label(mono_text("NO HYDRATED ORGANISATIONS", DIM_SLATE));
                return;
            };
            ScrollArea::vertical().show(ui, |ui| {
                draw_org_body(ui, &orgs[idx]);
            });
        });
}

fn draw_panel_header(
    state: &mut OrgPanelState,
    ui: &mut Ui,
    orgs: &[OrgInspectorSnapshot],
    active_idx: Option<usize>,
) {
    ui.horizontal(|ui| {
        let count_lbl = match active_idx {
            Some(i) => format!("ORG INSPECTOR  {}/{}", i + 1, orgs.len()),
            None => "ORG INSPECTOR  0/0".to_owned(),
        };
        ui.label(mono_text(&count_lbl, DIM_SLATE));
        if mono_button(ui, "X", false) {
            state.open = false;
        }
    });
    if !orgs.is_empty() {
        ui.horizontal(|ui| {
            if mono_button(ui, "< PREV", false) {
                state.cycle(orgs, -1);
            }
            if mono_button(ui, "NEXT >", false) {
                state.cycle(orgs, 1);
            }
        });
    }
}

fn draw_global_macro_block(ui: &mut Ui, summary: Option<MacroSummarySnapshot>) {
    ui.label(mono_text("GLOBAL MACRO", DIM_SLATE));
    let color = if summary.is_some() { BONE_WHITE } else { DIM_SLATE };
    ui.label(mono_text(&format_macro_summary_line(summary), color));
}

fn draw_org_body(ui: &mut Ui, org: &OrgInspectorSnapshot) {
    ui.label(mono_text(&format_org_header(org), BONE_WHITE));
    ui.separator();

    ui.label(mono_text("LEDGER & FLOWS", DIM_SLATE));
    for line in format_org_ledger_lines(org) {
        ui.label(mono_text(&line, BONE_WHITE));
    }
    ui.label(mono_text(&format_org_policy_line(org), BONE_WHITE));

    ui.separator();
    ui.label(mono_text("PRIORITIES (100%)", DIM_SLATE));
    for line in format_priority_bar_lines(org.priorities, 10) {
        ui.label(mono_text(&line, BONE_WHITE));
    }

    ui.separator();
    draw_governance_seats(ui, org);

    ui.separator();
    draw_cohort_rollup(ui, org);
}

fn draw_governance_seats(ui: &mut Ui, org: &OrgInspectorSnapshot) {
    ui.label(mono_text(
        &format!("GOVERNANCE SEATS ({})", org.seats.len()),
        DIM_SLATE,
    ));
    if org.seats.is_empty() {
        ui.label(mono_text("NO SEATS CONFIGURED", DIM_SLATE));
        return;
    }
    for (idx, seat) in org.seats.iter().enumerate() {
        let is_proposer = idx == usize::from(org.proposer_seat_index);
        ui.label(mono_text(&format_seat_header_line(seat, is_proposer), BONE_WHITE));
        ui.label(mono_text(&format_seat_occupant_line(seat), DIM_SLATE));
    }
}

fn draw_cohort_rollup(ui: &mut Ui, org: &OrgInspectorSnapshot) {
    ui.label(mono_text("NATION-ORG COHORT ROLL-UP", DIM_SLATE));
    if org.rollup_pop == 0 {
        ui.label(mono_text("NO SOVEREIGN COHORT NODES", DIM_SLATE));
        return;
    }
    ui.label(mono_text(
        &format_cohort_pop_unemp_line(org.rollup_pop, org.rollup_unemployment),
        BONE_WHITE,
    ));
    ui.label(mono_text(
        &format_top_sectors_line(&org.rollup_sectors, org.rollup_pop),
        BONE_WHITE,
    ));
    ui.label(mono_text(
        &format_wealth_bar_line(&org.rollup_wealth, org.rollup_pop),
        BONE_WHITE,
    ));
    ui.label(mono_text(
        &format_cohort_indices_line(
            org.rollup_avg_edu,
            org.rollup_avg_health,
            org.rollup_avg_attitude,
        ),
        BONE_WHITE,
    ));
}
