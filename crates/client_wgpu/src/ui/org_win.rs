//! Filterable `ORG / AGENT / SUBORG` directory and institutional governance inspector window.

use std::cmp::Ordering;
use egui::{ScrollArea, TextEdit, Ui};
use sim_core::{ActorId, AgentId, DivergenceStatus, OperatingPermit, OrganisationId, OrganisationKind};

use crate::scene::SceneState;
use crate::society_cache::OrgInspectorSnapshot;
use crate::society_fmt::{
    format_cohort_indices_line, format_cohort_pop_unemp_line, format_compact_pop, format_credits,
    format_org_header, format_org_ledger_lines, format_org_policy_line, format_seat_header_line,
    format_top_sectors_line, format_wealth_bar_line, org_kind_tag,
};
use crate::telemetry_detail::{AgentCardSnapshot, OrgDetail};
use crate::ui::agent_view::draw_agent_card;
use crate::ui::theme::{BONE_WHITE, DIM_SLATE, draw_fill_bar, draw_schmitt_bar, mono_button, mono_chip, mono_small, mono_text, section_header};
use crate::ui::types::{UiAction, UiTarget, UiWindowKind};

/// Filter tab selector for the institutional directory list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OrgFilterTab { #[default] All, Nation, Corp, JointVenture, SubOrg, Agent }
impl OrgFilterTab {
    const ALL: [(Self, &str); 6] = [(Self::All, "ALL"), (Self::Nation, "NATION"), (Self::Corp, "CORP"), (Self::JointVenture, "JV"), (Self::SubOrg, "SUBORG"), (Self::Agent, "AGENT")];
}

/// Sort key for organisations in the directory list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OrgSortKey { #[default] Name, Pop, Cash, Divergence }
impl OrgSortKey {
    const ALL: [(Self, &str); 4] = [(Self::Name, "NAME"), (Self::Pop, "POP"), (Self::Cash, "CASH"), (Self::Divergence, "DIV")];
}

/// Currently inspected entity inside the `ORG` window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrgActiveSelection { Org(OrganisationId), Agent(AgentId) }

/// Persistent UI state for the `ORG / AGENT / SUBORG` directory window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrgWindowState {
    pub filter: OrgFilterTab,
    pub sort: OrgSortKey,
    pub search: String,
    pub active: Option<OrgActiveSelection>,
    pub previous_org: Option<OrganisationId>,
}

/// Compact uppercase tag for `DivergenceStatus`.
pub const fn divergence_status_tag(status: DivergenceStatus) -> &'static str {
    match status { DivergenceStatus::Loyal => "LOYAL", DivergenceStatus::Frictional => "FRIC", DivergenceStatus::Autonomous => "AUTO" }
}

/// Pure helper filtering and sorting organisations by tab, search query, and sort key.
pub fn filter_and_sort_orgs<'a>(
    orgs: &'a [OrgInspectorSnapshot], filter: OrgFilterTab, sort: OrgSortKey, search: &str,
) -> Vec<&'a OrgInspectorSnapshot> {
    if filter == OrgFilterTab::Agent { return Vec::new(); }
    let query = search.trim().to_ascii_lowercase();
    let mut rows: Vec<&'a OrgInspectorSnapshot> = orgs.iter()
        .filter(|o| org_matches_tab(o.kind, filter) && org_matches_query(o, &query))
        .collect();
    rows.sort_by(|a, b| compare_orgs(a, b, sort));
    rows
}

/// Pure helper filtering crystallized agents by name, numeric ID, or occupied org name.
pub fn filter_agents<'a>(agents: &'a [AgentCardSnapshot], search: &str) -> Vec<&'a AgentCardSnapshot> {
    let query = search.trim().to_ascii_lowercase();
    if query.is_empty() { return agents.iter().collect(); }
    agents.iter().filter(|a| {
        a.name.to_ascii_lowercase().contains(&query) || a.id.0.to_string().contains(&query)
            || a.seats.iter().any(|s| s.org_name.to_ascii_lowercase().contains(&query))
    }).collect()
}

/// Renders the `ORG / AGENT / SUBORG` directory list and active inspector detail view.
pub fn draw_org_window(
    ui: &mut Ui, state: &mut OrgWindowState, scene: &SceneState, org_detail: Option<&OrgDetail>,
    is_pinned: &impl Fn(UiTarget) -> bool, actions: &mut Vec<UiAction>,
) {
    draw_controls_bar(ui, state);
    ui.separator();
    draw_directory_list(ui, state, scene, actions);
    ui.separator();
    match state.active {
        Some(OrgActiveSelection::Org(oid)) => match scene.earth_telemetry.orgs.iter().find(|o| o.id == oid) {
            Some(org) => draw_org_detail_view(ui, state, scene, org, org_detail.filter(|d| d.org_id == oid), is_pinned, actions),
            None => { ui.label(mono_small(&format!("ORG #{} NOT FOUND", oid.0), DIM_SLATE)); }
        },
        Some(OrgActiveSelection::Agent(aid)) => match scene.earth_telemetry.agents.iter().find(|a| a.id == aid) {
            Some(agent) => if draw_agent_card(ui, agent, state.previous_org, is_pinned(UiTarget::Agent(aid)), actions) {
                state.active = state.previous_org.map(OrgActiveSelection::Org);
                if let Some(prev) = state.previous_org { actions.push(UiAction::SelectTarget(UiTarget::Organisation(prev))); }
            },
            None => { ui.label(mono_small(&format!("AGENT #{} NOT FOUND", aid.0), DIM_SLATE)); }
        },
        None => { ui.label(mono_small("SELECT AN ORG, SUBORG, OR AGENT ABOVE", DIM_SLATE)); }
    }
}

fn draw_controls_bar(ui: &mut Ui, state: &mut OrgWindowState) {
    ui.horizontal_wrapped(|ui| {
        for (tab, label) in OrgFilterTab::ALL { if mono_chip(ui, label, state.filter == tab) { state.filter = tab; } }
    });
    ui.add(TextEdit::singleline(&mut state.search).hint_text("search name / ISO / #id").desired_width((ui.available_width() - 8.0).max(120.0)));
    if state.filter != OrgFilterTab::Agent {
        ui.horizontal_wrapped(|ui| {
            ui.label(mono_small("SORT:", DIM_SLATE));
            for (key, label) in OrgSortKey::ALL { if mono_chip(ui, label, state.sort == key) { state.sort = key; } }
        });
    }
}

fn draw_directory_list(ui: &mut Ui, state: &mut OrgWindowState, scene: &SceneState, actions: &mut Vec<UiAction>) {
    ScrollArea::vertical().id_salt("org_directory_scroll").max_height(145.0).show(ui, |ui| {
        if state.filter == OrgFilterTab::Agent {
            let rows = filter_agents(&scene.earth_telemetry.agents, &state.search);
            if rows.is_empty() { ui.label(mono_small("NO MATCHING AGENTS", DIM_SLATE)); }
            for a in rows {
                let badge = if a.seats.len() >= 2 { " ILK" } else { "" };
                let text = format!("{} #{}  S:{}{badge}", a.name, a.id.0, a.seats.len());
                if mono_button(ui, &text, state.active == Some(OrgActiveSelection::Agent(a.id))) {
                    state.active = Some(OrgActiveSelection::Agent(a.id));
                    actions.push(UiAction::SelectTarget(UiTarget::Agent(a.id)));
                }
            }
            return;
        }
        let rows = filter_and_sort_orgs(&scene.earth_telemetry.orgs, state.filter, state.sort, &state.search);
        if rows.is_empty() { ui.label(mono_small("NO MATCHING ORGANISATIONS", DIM_SLATE)); }
        for o in rows {
            let div = o.divergence.map_or(String::new(), |d| format!(" DIV {:.2} {}", d.divergence_score, divergence_status_tag(d.status)));
            let text = format!("[{}] {}  P:{} C:{}{div}", org_kind_tag(o.kind), o.name, format_compact_pop(o.rollup_pop), format_credits(o.ledger.cash_balance));
            if mono_button(ui, &text, state.active == Some(OrgActiveSelection::Org(o.id))) { select_org(state, o.id, actions); }
        }
    });
}

fn draw_org_detail_view(
    ui: &mut Ui, state: &mut OrgWindowState, scene: &SceneState, org: &OrgInspectorSnapshot,
    detail: Option<&OrgDetail>, is_pinned: &impl Fn(UiTarget) -> bool, actions: &mut Vec<UiAction>,
) {
    let (target, pinned) = (UiTarget::Organisation(org.id), is_pinned(UiTarget::Organisation(org.id)));
    ui.label(mono_text(&format_org_header(org), BONE_WHITE));
    ui.horizontal_wrapped(|ui| {
        for (lbl, kind) in [("MATRIX", UiWindowKind::Matrix), ("ECON", UiWindowKind::Econ), ("TRENDS", UiWindowKind::Trends)] {
            if mono_chip(ui, lbl, false) { actions.push(UiAction::OpenWindow { kind, target: Some(target), lock: false }); }
        }
        if mono_chip(ui, if pinned { "UNPIN" } else { "PIN" }, pinned) { actions.push(UiAction::ToggleWatchPin(target)); }
    });
    let current_day = scene.earth_telemetry.governance_summary.map_or(0, |g| g.day);
    ScrollArea::vertical().id_salt(("org_detail_scroll", org.id.0)).show(ui, |ui| {
        draw_hierarchy_links(ui, state, scene, org, detail, actions);
        if let Some(rec) = detail.and_then(|d| d.divergence).or(org.divergence) {
            section_header(ui, "SUBORG DIVERGENCE");
            draw_schmitt_bar(ui, rec.divergence_score, (ui.available_width() - 12.0).clamp(100.0, 260.0), 10.0);
            ui.label(mono_small(&format!("SCORE {:.2} [{}]  LOCK {}d", rec.divergence_score, divergence_status_tag(rec.status), rec.locked_until_day.saturating_sub(current_day)), BONE_WHITE));
        }
        section_header(ui, "LEDGER & POLICY");
        for line in format_org_ledger_lines(org) { ui.label(mono_small(&line, BONE_WHITE)); }
        ui.label(mono_small(&format_org_policy_line(org), DIM_SLATE));
        if let Some(d) = detail { draw_equity_and_permits(ui, state, org.id, d, actions); }
        draw_priorities(ui, org);
        draw_seats_clickable(ui, state, org, actions);
        draw_nation_rollup(ui, org);
    });
}

fn draw_hierarchy_links(
    ui: &mut Ui, state: &mut OrgWindowState, scene: &SceneState,
    org: &OrgInspectorSnapshot, detail: Option<&OrgDetail>, actions: &mut Vec<UiAction>,
) {
    if let Some(pid) = detail.and_then(|d| d.parent_org_id).or(org.parent_org_id) {
        let pname = detail.and_then(|d| d.parent_name.as_deref())
            .or_else(|| scene.earth_telemetry.orgs.iter().find(|o| o.id == pid).map(|o| o.name.as_str()))
            .unwrap_or("PARENT");
        if mono_chip(ui, &format!("PARENT: {pname}"), false) { select_org(state, pid, actions); }
    }
    let children: Vec<(OrganisationId, String)> = match detail {
        Some(d) => d.child_org_ids.clone(),
        None => org.child_org_ids.iter().map(|&cid| {
            (cid, scene.earth_telemetry.orgs.iter().find(|o| o.id == cid).map_or_else(|| format!("ORG#{}", cid.0), |o| o.name.clone()))
        }).collect(),
    };
    if !children.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label(mono_small("SUB:", DIM_SLATE));
            for (cid, cname) in children { if mono_chip(ui, &cname, false) { select_org(state, cid, actions); } }
        });
    }
}

fn draw_equity_and_permits(ui: &mut Ui, state: &mut OrgWindowState, org_id: OrganisationId, detail: &OrgDetail, actions: &mut Vec<UiAction>) {
    if !detail.equity_shares.is_empty() {
        section_header(ui, "EQUITY HOLDERS");
        for row in &detail.equity_shares {
            if mono_chip(ui, &format!("{} {:>4.1}%", row.label, row.share * 100.0), false) {
                match row.actor {
                    ActorId::Organisation(oid) => select_org(state, oid, actions),
                    ActorId::Agent(aid) => { state.previous_org = Some(org_id); state.active = Some(OrgActiveSelection::Agent(aid)); actions.push(UiAction::SelectTarget(UiTarget::Agent(aid))); }
                }
            }
        }
    }
    if !detail.permits.is_empty() {
        section_header(ui, "OPERATING PERMITS");
        for p in &detail.permits {
            let dir = if p.is_host { "HOST" } else { "EXT" };
            let status = match p.permit {
                OperatingPermit::Open => "OPEN".to_owned(),
                OperatingPermit::TaxedRestricted { surcharge_rate } => format!("TAX {:.0}%", surcharge_rate * 100.0),
                OperatingPermit::Banned => "BANNED".to_owned(),
            };
            if mono_chip(ui, &format!("{dir} {} [{status}]", p.counterpart_name), false) { select_org(state, p.counterpart_org_id, actions); }
        }
    }
}

fn draw_priorities(ui: &mut Ui, org: &OrgInspectorSnapshot) {
    section_header(ui, "PRIORITIES (100%)");
    let (p, bar_w) = (org.priorities, (ui.available_width() - 110.0).clamp(64.0, 180.0));
    for (lbl, w) in [("IND", p.industry_expansion), ("UTL", p.utilities_infra), ("LOG", p.logistics_fleets), ("SOC", p.social_welfare_civic), ("SCI", p.science_compute), ("MIL", p.military_security), ("FIN", p.financial_reserves_ma), ("DIP", p.diplomacy_subsidies)] {
        ui.horizontal(|ui| {
            ui.label(mono_small(&format!("{lbl:<3}"), DIM_SLATE));
            draw_fill_bar(ui, w, bar_w, 7.0);
            ui.label(mono_small(&format!("{:>3.0}%", w.clamp(0.0, 1.0) * 100.0), BONE_WHITE));
        });
    }
}

fn draw_seats_clickable(ui: &mut Ui, state: &mut OrgWindowState, org: &OrgInspectorSnapshot, actions: &mut Vec<UiAction>) {
    section_header(ui, &format!("GOVERNANCE SEATS ({})", org.seats.len()));
    for (idx, seat) in org.seats.iter().enumerate() {
        ui.label(mono_small(&format_seat_header_line(seat, idx == usize::from(org.proposer_seat_index)), BONE_WHITE));
        match seat.agent_id {
            Some(aid) => if mono_chip(ui, &format!("{} (#{})", seat.agent_name, aid.0), false) {
                state.previous_org = Some(org.id);
                state.active = Some(OrgActiveSelection::Agent(aid));
                actions.push(UiAction::SelectTarget(UiTarget::Agent(aid)));
            },
            None => { ui.label(mono_small("  VACANT", DIM_SLATE)); }
        }
    }
}

fn draw_nation_rollup(ui: &mut Ui, org: &OrgInspectorSnapshot) {
    if org.rollup_pop == 0 { return; }
    section_header(ui, "NATION-ORG COHORT ROLL-UP");
    ui.label(mono_small(&format_cohort_pop_unemp_line(org.rollup_pop, org.rollup_unemployment), BONE_WHITE));
    ui.label(mono_small(&format_top_sectors_line(&org.rollup_sectors, org.rollup_pop), BONE_WHITE));
    ui.label(mono_small(&format_wealth_bar_line(&org.rollup_wealth, org.rollup_pop), BONE_WHITE));
    ui.label(mono_small(&format_cohort_indices_line(org.rollup_avg_edu, org.rollup_avg_health, org.rollup_avg_attitude), BONE_WHITE));
}

fn select_org(state: &mut OrgWindowState, id: OrganisationId, actions: &mut Vec<UiAction>) {
    state.active = Some(OrgActiveSelection::Org(id));
    actions.push(UiAction::SelectTarget(UiTarget::Organisation(id)));
}

const fn org_matches_tab(kind: OrganisationKind, filter: OrgFilterTab) -> bool {
    matches!((filter, kind),
        (OrgFilterTab::All, _) | (OrgFilterTab::Nation, OrganisationKind::NationState)
        | (OrgFilterTab::Corp, OrganisationKind::Megacorp) | (OrgFilterTab::JointVenture, OrganisationKind::JointVenture)
        | (OrgFilterTab::SubOrg, OrganisationKind::SubOrg))
}

fn org_matches_query(org: &OrgInspectorSnapshot, query: &str) -> bool {
    query.is_empty() || org.name.to_ascii_lowercase().contains(query)
        || org.id.0.to_string().contains(query)
        || org.iso_code.as_deref().is_some_and(|iso| iso.to_ascii_lowercase().contains(query))
}

fn compare_orgs(a: &OrgInspectorSnapshot, b: &OrgInspectorSnapshot, sort: OrgSortKey) -> Ordering {
    let fdesc = |x: f64, y: f64| {
        let (fx, fy) = (if x.is_finite() { x } else { f64::NEG_INFINITY }, if y.is_finite() { y } else { f64::NEG_INFINITY });
        fy.total_cmp(&fx)
    };
    let cmp = match sort {
        OrgSortKey::Name => a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()),
        OrgSortKey::Pop => b.rollup_pop.cmp(&a.rollup_pop),
        OrgSortKey::Cash => fdesc(a.ledger.cash_balance, b.ledger.cash_balance),
        OrgSortKey::Divergence => fdesc(a.divergence.map_or(-1.0, |d| f64::from(d.divergence_score)), b.divergence.map_or(-1.0, |d| f64::from(d.divergence_score))),
    };
    cmp.then_with(|| a.id.0.cmp(&b.id.0))
}
