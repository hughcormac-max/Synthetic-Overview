//! Monotone rolling 365-day sparkline trends window (Global / Org / Node).

use egui::{ScrollArea, Ui};
use sim_core::{OrganisationId, SurfaceNodeId};

use crate::ui::history::{GlobalMacroSample, HistoryStore, NodeHistorySample, OrgHistorySample};
use crate::ui::theme::{DIM_SLATE, draw_sparkline, mono_chip, mono_small, section_header};

/// Active tab selecting which rolling time-series group is displayed in TRENDS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrendsTab {
    #[default]
    Global,
    Org,
    Node,
}

/// Persistent client-side state for the TRENDS / HISTORY window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrendsWindowState {
    pub tab: TrendsTab,
}

/// Draws hand-drawn monotone `egui::Painter` sparklines with min/max/last/delta and hover readout.
pub fn draw_trends_window(
    ui: &mut Ui,
    state: &mut TrendsWindowState,
    history: &HistoryStore,
    active_org: Option<(OrganisationId, &str)>,
    active_node: Option<(SurfaceNodeId, &str)>,
) {
    ui.horizontal_wrapped(|ui| {
        if mono_chip(ui, "GLOBAL", state.tab == TrendsTab::Global) {
            state.tab = TrendsTab::Global;
        }
        if mono_chip(ui, "ORG", state.tab == TrendsTab::Org) {
            state.tab = TrendsTab::Org;
        }
        if mono_chip(ui, "NODE", state.tab == TrendsTab::Node) {
            state.tab = TrendsTab::Node;
        }
    });
    let width = (ui.available_width() - 8.0).max(160.0);
    ScrollArea::vertical().show(ui, |ui| match state.tab {
        TrendsTab::Global => draw_global_trends(ui, history, width),
        TrendsTab::Org => draw_org_trends(ui, history, active_org, width),
        TrendsTab::Node => draw_node_trends(ui, history, active_node, width),
    });
}

fn draw_global_trends(ui: &mut Ui, history: &HistoryStore, width: f32) {
    let series = history.global_series();
    section_header(ui, &format!("GLOBAL MACRO ({} DAYS)", series.len()));
    if series.is_empty() {
        ui.label(mono_small("WAITING FOR FIRST DAILY MACRO SAMPLE", DIM_SLATE));
        return;
    }
    let samples: Vec<GlobalMacroSample> = series.iter().copied().collect();
    let plot_h = 40.0;
    plot_mapped(ui, "GRP (Cr)", &samples, |s| s.grp, width, plot_h);
    plot_mapped(ui, "CPI", &samples, |s| s.cpi, width, plot_h);
    plot_mapped(ui, "R_BASE (%)", &samples, |s| s.r_base * 100.0, width, plot_h);
    plot_mapped(ui, "UNEMP (%)", &samples, |s| s.unemp * 100.0, width, plot_h);
    plot_mapped(ui, "BUILDS QUEUED", &samples, |s| f64::from(s.builds_queued), width, plot_h);
    plot_mapped(ui, "WELFARE (Cr)", &samples, |s| s.welfare, width, plot_h);
    plot_mapped(ui, "FRICTIONAL SUBORGS", &samples, |s| f64::from(s.frictional_suborgs), width, plot_h);
    plot_mapped(ui, "AUTONOMOUS SUBORGS", &samples, |s| f64::from(s.autonomous_suborgs), width, plot_h);
}

fn draw_org_trends(
    ui: &mut Ui,
    history: &HistoryStore,
    active_org: Option<(OrganisationId, &str)>,
    width: f32,
) {
    let Some((org_id, name)) = active_org else {
        ui.label(mono_small("NO ACTIVE ORGANISATION SELECTED", DIM_SLATE));
        return;
    };
    let Some(series) = history.org_series(org_id) else {
        section_header(ui, &format!("ORG // {name}"));
        ui.label(mono_small("NO RECORDED HISTORY FOR THIS ORG YET", DIM_SLATE));
        return;
    };
    section_header(ui, &format!("ORG // {name} ({} DAYS)", series.len()));
    let samples: Vec<OrgHistorySample> = series.iter().copied().collect();
    let plot_h = 40.0;
    plot_mapped(ui, "CASH (Cr)", &samples, |s| s.cash, width, plot_h);
    plot_mapped(ui, "DEBT (Cr)", &samples, |s| s.debt, width, plot_h);
    plot_mapped(ui, "REVENUE (Cr)", &samples, |s| s.revenue, width, plot_h);
    plot_mapped(ui, "NET PROFIT (Cr)", &samples, |s| s.net_profit, width, plot_h);
    plot_mapped(ui, "POPULATION", &samples, |s| s.pop as f64, width, plot_h);
    plot_mapped(ui, "DIVERGENCE", &samples, |s| f64::from(s.divergence_score), width, plot_h);
}

fn draw_node_trends(
    ui: &mut Ui,
    history: &HistoryStore,
    active_node: Option<(SurfaceNodeId, &str)>,
    width: f32,
) {
    let Some((node_id, name)) = active_node else {
        ui.label(mono_small("NO ACTIVE SURFACE NODE SELECTED", DIM_SLATE));
        return;
    };
    let Some(series) = history.node_series(node_id) else {
        section_header(ui, &format!("NODE // {name}"));
        ui.label(mono_small("NO RECORDED HISTORY FOR THIS NODE YET", DIM_SLATE));
        return;
    };
    section_header(ui, &format!("NODE // {name} ({} DAYS)", series.len()));
    let samples: Vec<NodeHistorySample> = series.iter().copied().collect();
    let plot_h = 40.0;
    plot_mapped(ui, "POPULATION", &samples, |s| s.pop as f64, width, plot_h);
    plot_mapped(ui, "GRP (Cr)", &samples, |s| s.grp, width, plot_h);
    plot_mapped(ui, "LIFE SUPPORT (%)", &samples, |s| f64::from(s.life_support) * 100.0, width, plot_h);
    plot_mapped(ui, "CONSUMER (%)", &samples, |s| f64::from(s.consumer) * 100.0, width, plot_h);
    plot_mapped(ui, "UNREST (%)", &samples, |s| f64::from(s.unrest) * 100.0, width, plot_h);
    plot_mapped(ui, "POWER (%)", &samples, |s| f64::from(s.power_fulfillment) * 100.0, width, plot_h);
    plot_mapped(ui, "COMPUTE (%)", &samples, |s| f64::from(s.compute_fulfillment) * 100.0, width, plot_h);
}

fn plot_mapped<T>(
    ui: &mut Ui,
    label: &str,
    samples: &[T],
    extract: impl Fn(&T) -> f64,
    width: f32,
    height: f32,
) {
    let values: Vec<f64> = samples.iter().map(extract).collect();
    draw_sparkline(ui, label, &values, width, height);
    ui.add_space(4.0);
}
