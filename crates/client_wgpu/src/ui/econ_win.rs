//! On-demand ECON / STOCKS telemetry window (13x4 `StockpileGrid`, cash pools, infra, Class A assets).

use egui::{Grid, ScrollArea, Ui};
use sim_core::{ClassAArchetype, CohortAxis, CommodityTier, HouseholdCashPools, ResourceCategory, StockpileGrid};

use crate::logistics_fmt::resource_category_tag;
use crate::society_fmt::format_credits;
use crate::telemetry_detail::{AssetStackSummaryRow, NodeEconomyDetail, OrgEconomySummary};
use crate::ui::theme::{BONE_WHITE, DIM_SLATE, draw_fill_bar, mono_chip, mono_small, section_header};
use crate::ui::types::{UiAction, UiTarget, UiWindowKind, cohort_axis_bucket_labels};

/// Scope selector switching between inspected `SurfaceNode` and aggregated `Organisation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EconScope {
    #[default]
    Node,
    Org,
}

/// Persistent client-side state for the ECON / STOCKS window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EconWindowState {
    pub scope: EconScope,
    pub show_all_cells: bool,
}

/// Formats `Ps` (spot) vs `Pp` (pipeline) potential gradient using plain ASCII notation.
pub fn format_potential_gradient(spot: f64, pipeline: f64) -> String {
    if !spot.is_finite() || !pipeline.is_finite() { return "Ps:-- Pp:-- (=)".to_owned(); }
    let diff = spot - pipeline;
    let marker = if diff > 0.5 { "^" } else if diff < -0.5 { "v" } else { "=" };
    format!("Ps:{spot:.0} Pp:{pipeline:.0} ({diff:+.0}{marker})")
}

/// Formats stockpile mass and capacity pair compactly (`kt` or `Mt`).
pub fn format_mass_pair(current_kt: f64, max_cap_kt: f64) -> String {
    let cur = if current_kt.is_finite() { current_kt.max(0.0) } else { 0.0 };
    let cap = if max_cap_kt.is_finite() { max_cap_kt.max(0.0) } else { 0.0 };
    if cap >= 1_000.0 || cur >= 1_000.0 { format!("{:.1}/{:.1}Mt", cur / 1_000.0, cap / 1_000.0) }
    else if cap >= 100.0 { format!("{cur:.0}/{cap:.0}kt") }
    else { format!("{cur:.1}/{cap:.1}kt") }
}

/// Draws the ECON / STOCKS window for either a `SurfaceNode` or an `Organisation` summary.
pub fn draw_econ_window(
    ui: &mut Ui, state: &mut EconWindowState, node_detail: Option<&NodeEconomyDetail>,
    org_summary: Option<&OrgEconomySummary>, actions: &mut Vec<UiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        if mono_chip(ui, "NODE", state.scope == EconScope::Node) { state.scope = EconScope::Node; }
        if mono_chip(ui, "ORG", state.scope == EconScope::Org) { state.scope = EconScope::Org; }
        ui.separator();
        if mono_chip(ui, "ACTIVE ONLY", !state.show_all_cells) { state.show_all_cells = false; }
        if mono_chip(ui, "ALL 52 CELLS", state.show_all_cells) { state.show_all_cells = true; }
    });
    ScrollArea::vertical().show(ui, |ui| match state.scope {
        EconScope::Node => match node_detail {
            Some(detail) => draw_node_econ(ui, detail, state.show_all_cells, actions),
            None => { ui.label(mono_small("NO NODE ECONOMY SNAPSHOT AVAILABLE", DIM_SLATE)); }
        },
        EconScope::Org => match org_summary {
            Some(summary) => draw_org_econ(ui, summary, state.show_all_cells),
            None => { ui.label(mono_small("NO ORG ECONOMY SUMMARY AVAILABLE", DIM_SLATE)); }
        },
    });
}

fn draw_node_econ(ui: &mut Ui, detail: &NodeEconomyDetail, show_all: bool, actions: &mut Vec<UiAction>) {
    section_header(ui, &format!("NODE #{} INFRASTRUCTURE", detail.node_id.node_index));
    let infra = &detail.infra;
    let ls_pct = detail.life_support_fulfillment.clamp(0.0, 1.0) * 100.0;
    let cs_pct = detail.consumer_fulfillment.clamp(0.0, 1.0) * 100.0;
    ui.label(mono_small(
        &format!("PWR {:.1}/{:.1} GW   CMP {:.1}/{:.1}   HAB {}", infra.power_gen_gw, infra.power_load_gw, infra.compute_cap, infra.compute_load, infra.habitation_capacity),
        BONE_WHITE,
    ));
    ui.label(mono_small(
        &format!("LS {ls_pct:.0}%   CS {cs_pct:.0}%   GRP {}   LOG TP {:.0}", format_credits(detail.local_grp), detail.local_logistics_throughput),
        DIM_SLATE,
    ));
    ui.add_space(4.0);
    section_header(ui, "STOCKPILE GRID (13 x 4)");
    draw_stockpile_table(ui, &detail.stockpiles, show_all, "econ_node_stk");
    ui.add_space(4.0);
    section_header(ui, "HOUSEHOLD CASH POOLS");
    draw_household_cash(ui, &detail.household_cash);
    ui.add_space(4.0);
    section_header(ui, &format!("CLASS A ASSETS ({})", detail.assets.len()));
    draw_node_assets(ui, &detail.assets, actions);
}

fn draw_org_econ(ui: &mut Ui, summary: &OrgEconomySummary, show_all: bool) {
    section_header(ui, &format!("ORG SUMMARY // {}", summary.org_name));
    ui.label(mono_small(&format!("OWNED NODES {}   TOTAL GRP {}", summary.owned_node_count, format_credits(summary.total_local_grp)), BONE_WHITE));
    ui.add_space(4.0);
    section_header(ui, "AGGREGATE STOCKPILE GRID (13 x 4)");
    draw_stockpile_table(ui, &summary.total_stockpiles, show_all, "econ_org_stk");
    ui.add_space(4.0);
    section_header(ui, "AGGREGATE HOUSEHOLD CASH POOLS");
    draw_household_cash(ui, &summary.total_household_cash);
    ui.add_space(4.0);
    section_header(ui, "CLASS A ASSETS BY ARCHETYPE");
    if summary.asset_counts_by_archetype.is_empty() {
        ui.label(mono_small("NONE", DIM_SLATE));
        return;
    }
    Grid::new("econ_org_assets").num_columns(3).spacing([10.0, 2.0]).show(ui, |ui| {
        for hdr in ["ARCHETYPE", "COUNT", "AVG UTIL"] { ui.label(mono_small(hdr, DIM_SLATE)); }
        ui.end_row();
        for &(arch, count, avg_util) in &summary.asset_counts_by_archetype {
            ui.label(mono_small(archetype_label(arch), BONE_WHITE));
            ui.label(mono_small(&count.to_string(), BONE_WHITE));
            ui.horizontal(|ui| {
                draw_fill_bar(ui, avg_util, 56.0, 8.0);
                ui.label(mono_small(&format!("{:.0}%", avg_util.clamp(0.0, 1.0) * 100.0), DIM_SLATE));
            });
            ui.end_row();
        }
    });
}

fn draw_stockpile_table(ui: &mut Ui, grid: &StockpileGrid, show_all: bool, id_salt: &str) {
    let mut shown = 0_usize;
    Grid::new(id_salt).num_columns(4).spacing([8.0, 2.0]).show(ui, |ui| {
        for hdr in ["CELL", "FILL", "MASS/CAP", "POTENTIAL GRADIENT"] { ui.label(mono_small(hdr, DIM_SLATE)); }
        ui.end_row();
        for category in ResourceCategory::ALL {
            for tier in CommodityTier::ALL {
                let cell = grid.cells[category.index()][tier.index()];
                let active = cell.current_kt > 1.0e-9 || cell.max_cap_kt > 1.0e-9;
                if !show_all && !active { continue; }
                shown += 1;
                let tag = format!("{}.T{}", resource_category_tag(category), tier.tier_number());
                let fill = if cell.max_cap_kt > 1.0e-9 { (cell.current_kt / cell.max_cap_kt).clamp(0.0, 1.0) as f32 } else { 0.0 };
                ui.label(mono_small(&tag, if active { BONE_WHITE } else { DIM_SLATE }));
                draw_fill_bar(ui, fill, 52.0, 8.0);
                ui.label(mono_small(&format_mass_pair(cell.current_kt, cell.max_cap_kt), BONE_WHITE));
                ui.label(mono_small(&format_potential_gradient(cell.potential_spot, cell.potential_pipeline), DIM_SLATE));
                ui.end_row();
            }
        }
    });
    if shown == 0 {
        ui.label(mono_small("NO ACTIVE STOCKPILE CELLS (ENABLE [ALL 52 CELLS])", DIM_SLATE));
    }
}

fn draw_household_cash(ui: &mut Ui, pools: &HouseholdCashPools) {
    let labels = cohort_axis_bucket_labels(CohortAxis::Wealth);
    let total: f64 = pools.by_wealth_bucket.iter().copied().filter(|v| v.is_finite() && *v > 0.0).sum();
    ui.label(mono_small(&format!("TOTAL {}", format_credits(total)), BONE_WHITE));
    for (idx, &cash) in pools.by_wealth_bucket.iter().enumerate() {
        let share = if total > 1.0e-9 && cash.is_finite() { (cash / total).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let label = labels.get(idx).copied().unwrap_or("?");
        ui.horizontal(|ui| {
            ui.label(mono_small(&format!("{label:<10}"), DIM_SLATE));
            draw_fill_bar(ui, share, 90.0, 8.0);
            ui.label(mono_small(&format!("{:>10} ({:>4.1}%)", format_credits(cash), share * 100.0), BONE_WHITE));
        });
    }
}

fn draw_node_assets(ui: &mut Ui, assets: &[AssetStackSummaryRow], actions: &mut Vec<UiAction>) {
    if assets.is_empty() {
        ui.label(mono_small("NO CLASS A ASSET STACKS AT THIS NODE", DIM_SLATE));
        return;
    }
    Grid::new("econ_node_assets").num_columns(5).spacing([8.0, 2.0]).show(ui, |ui| {
        for hdr in ["ARCH", "OWNER", "CNT/UTIL", "HEALTH", "PWR/CMP"] { ui.label(mono_small(hdr, DIM_SLATE)); }
        ui.end_row();
        for row in assets {
            ui.label(mono_small(archetype_label(row.archetype), BONE_WHITE));
            if mono_chip(ui, &row.owner_org_name, false) {
                actions.push(UiAction::OpenWindow {
                    kind: UiWindowKind::Org,
                    target: Some(UiTarget::Organisation(row.owner_org_id)),
                    lock: false,
                });
            }
            ui.label(mono_small(&format!("{} / {:.0}%", row.count, row.utilization.clamp(0.0, 1.0) * 100.0), BONE_WHITE));
            ui.horizontal(|ui| {
                draw_fill_bar(ui, row.avg_condition_health, 42.0, 8.0);
                ui.label(mono_small(&format!("{:.0}%", row.avg_condition_health.clamp(0.0, 1.0) * 100.0), DIM_SLATE));
            });
            ui.label(mono_small(
                &format!("{:.0}%/{:.0}%", row.power_fulfillment.clamp(0.0, 1.0) * 100.0, row.compute_fulfillment.clamp(0.0, 1.0) * 100.0),
                DIM_SLATE,
            ));
            ui.end_row();
        }
    });
}

const fn archetype_label(arch: ClassAArchetype) -> &'static str {
    match arch {
        ClassAArchetype::PowerPlant => "PowerPlant", ClassAArchetype::EnergyStorage => "EnergyStor",
        ClassAArchetype::ComputeNode => "Compute", ClassAArchetype::CommsHub => "CommsHub",
        ClassAArchetype::Extractor => "Extractor", ClassAArchetype::AgriProducer => "AgriProd",
        ClassAArchetype::Processor => "Processor", ClassAArchetype::Manufacturer => "Manufact",
        ClassAArchetype::HeavyYard => "HeavyYard", ClassAArchetype::Construction => "Construct",
        ClassAArchetype::TransportHub => "Transport", ClassAArchetype::Warehouse => "Warehouse",
        ClassAArchetype::Housing => "Housing", ClassAArchetype::Hospital => "Hospital",
        ClassAArchetype::School => "School", ClassAArchetype::CivicAdmin => "CivicAdmin",
        ClassAArchetype::FinancialHub => "FinHub", ClassAArchetype::RetailHub => "RetailHub",
        ClassAArchetype::MediaHub => "MediaHub", ClassAArchetype::ResearchLab => "Research",
        ClassAArchetype::MilitaryBase => "MilBase",
    }
}
