//! Persistent `WATCHLIST` pin tracker with curated starter seeding, live delta readouts,
//! status badges, one-click focus/open jumps, and unpin controls.

use egui::{ScrollArea, Ui};
use sim_core::{AU_KM, ChokepointStatus, DivergenceStatus, OrganisationKind};
use sim_data::EARTH_ID;

use crate::logistics_fmt::chokepoint_status_tag;
use crate::scene::SceneState;
use crate::society_fmt::{format_compact_pop, format_credits};
use crate::ui::theme::{BONE_WHITE, DIM_SLATE, mono_chip, mono_small, mono_text, section_header};
use crate::ui::types::{UiAction, UiTarget, UiWindowKind};

const PREFERRED_SUBORGS: [&str; 3] = [
    "Pacific Maritime Command",
    "SiliconForge Frontier AI",
    "Sino-Grid State Bureau",
];

/// Single pinned telemetry watch item capturing its baseline snapshot on pin/seed.
#[derive(Debug, Clone, PartialEq)]
pub struct WatchEntry {
    pub target: UiTarget,
    pub baseline_value: f64,
    pub baseline_day: u64,
    pub label: String,
}

/// Persistent pin tracker backing the `WATCHLIST` telemetry window.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WatchState {
    pub entries: Vec<WatchEntry>,
    seeded: bool,
}

impl WatchState {
    /// Returns `true` when `target` is currently pinned in the watchlist.
    pub fn is_pinned(&self, target: UiTarget) -> bool { self.entries.iter().any(|e| e.target == target) }

    /// Pins `target` with its live baseline value and label (idempotent).
    pub fn pin(&mut self, target: UiTarget, scene: &SceneState) {
        if self.is_pinned(target) { return; }
        let (label, baseline_value) = snapshot_label_and_baseline(target, scene);
        let baseline_day = scene.earth_telemetry.governance_summary.map_or(0, |g| g.day);
        self.entries.push(WatchEntry { target, baseline_value, baseline_day, label });
    }

    /// Removes `target` from the watchlist if present.
    pub fn unpin(&mut self, target: UiTarget) { self.entries.retain(|e| e.target != target); }

    /// Toggles pin state for `target`, capturing live baseline on pin.
    pub fn toggle_pin(&mut self, target: UiTarget, scene: &SceneState) {
        if self.is_pinned(target) { self.unpin(target); } else { self.pin(target, scene); }
    }

    /// Seeds the curated starter watchlist once hydrated Earth telemetry becomes available.
    pub fn seed_defaults_if_needed(&mut self, scene: &SceneState) {
        if self.seeded { return; }
        let t = &scene.earth_telemetry;
        if !(t.hydrated || !t.orgs.is_empty() || !t.logistics.chokepoints.is_empty() || !t.agents.is_empty()) {
            return;
        }
        self.seeded = true;
        seed_chokepoints(self, scene);
        seed_suborgs(self, scene);
        seed_interlocking_agents(self, scene);
    }
}

/// Computes live `(headline_text, delta_text, status_tags)` for one pinned `WatchEntry`.
pub fn format_watch_entry_display(entry: &WatchEntry, scene: &SceneState) -> (String, String, Vec<&'static str>) {
    match entry.target {
        UiTarget::Organisation(id) => format_org_watch(entry, id, scene),
        UiTarget::Agent(id) => format_agent_watch(entry, id, scene),
        UiTarget::SurfaceNode(nid) => format_node_watch(entry, nid, scene),
        UiTarget::Chokepoint(id) => format_chokepoint_watch(entry, id, scene),
        UiTarget::AstroBeacon(id) => match scene.index_of(id) {
            Some(idx) => {
                let dist_au = scene.snapshots[idx].heliocentric_km.length() / AU_KM;
                (format!("DIST {dist_au:.3} AU"), format!("D {:+.3} AU", dist_au - entry.baseline_value), Vec::new())
            }
            None => missing_entry(),
        },
    }
}

/// Renders the compact `WATCHLIST` window with jump actions and unpin buttons.
pub fn draw_watch_window(ui: &mut Ui, state: &mut WatchState, scene: &SceneState, actions: &mut Vec<UiAction>) {
    state.seed_defaults_if_needed(scene);
    section_header(ui, &format!("PINNED ({})", state.entries.len()));
    if state.entries.is_empty() { ui.label(mono_small("NO PINNED TARGETS", DIM_SLATE)); return; }

    let mut to_unpin = Vec::new();
    ScrollArea::vertical().id_salt("watch_list_scroll").show(ui, |ui| {
        for entry in &state.entries {
            let (headline, delta, tags) = format_watch_entry_display(entry, scene);
            ui.horizontal_wrapped(|ui| {
                ui.label(mono_text(&entry.label, BONE_WHITE));
                for tag in tags { ui.label(mono_small(&format!("[{tag}]"), BONE_WHITE)); }
            });
            ui.label(mono_small(&format!("{headline}  {delta}"), DIM_SLATE));
            ui.horizontal(|ui| {
                if let Some(act) = focus_action_for(entry.target) && mono_chip(ui, "FOCUS", false) { actions.push(act); }
                if mono_chip(ui, "OPEN", false) { actions.push(open_action_for(entry.target)); }
                if mono_chip(ui, "X", false) { to_unpin.push(entry.target); }
            });
            ui.separator();
        }
    });
    for target in to_unpin { state.unpin(target); actions.push(UiAction::UnpinWatch(target)); }
}

fn format_org_watch(entry: &WatchEntry, id: sim_core::OrganisationId, scene: &SceneState) -> (String, String, Vec<&'static str>) {
    let Some(org) = scene.earth_telemetry.orgs.iter().find(|o| o.id == id) else { return missing_entry(); };
    let delta = format!("D {} (D{})", format_signed_credits(org.ledger.cash_balance - entry.baseline_value), entry.baseline_day);
    let mut tags = Vec::new();
    let headline = if let Some(div) = org.divergence {
        match div.status {
            DivergenceStatus::Frictional => tags.push("FRIC"),
            DivergenceStatus::Autonomous => tags.push("AUTO"),
            DivergenceStatus::Loyal => {}
        }
        format!("CASH {}  DIV {:.2}", format_credits(org.ledger.cash_balance), div.divergence_score)
    } else {
        format!("CASH {}  POP {}", format_credits(org.ledger.cash_balance), format_compact_pop(org.rollup_pop))
    };
    (headline, delta, tags)
}

fn format_agent_watch(entry: &WatchEntry, id: sim_core::AgentId, scene: &SceneState) -> (String, String, Vec<&'static str>) {
    let Some(agent) = scene.earth_telemetry.agents.iter().find(|a| a.id == id) else { return missing_entry(); };
    let tags = if agent.seats.len() >= 2 { vec!["INTERLOCK"] } else { Vec::new() };
    let delta = format!("D {} (D{})", format_signed_credits(agent.ledger.cash_balance - entry.baseline_value), entry.baseline_day);
    (format!("CASH {}  SEATS {}", format_credits(agent.ledger.cash_balance), agent.seats.len()), delta, tags)
}

fn format_node_watch(entry: &WatchEntry, nid: sim_core::SurfaceNodeId, scene: &SceneState) -> (String, String, Vec<&'static str>) {
    if nid.body_id != EARTH_ID { return missing_entry(); }
    let idx = nid.node_index as usize;
    let cohort = scene.earth_telemetry.node_cohorts.get(idx);
    let logi = scene.earth_telemetry.node_logistics.get(idx);
    let pop = cohort.map_or(0, |c| c.total_pop);
    let ls = logi.map_or_else(|| "--".to_owned(), |l| format!("{:.0}%", l.life_support_fulfillment.clamp(0.0, 1.0) * 100.0));
    let mut tags = Vec::new();
    if let Some(l) = logi && (l.has_telemetry() || pop > 0) && l.life_support_fulfillment < 0.80 { tags.push("LOW LS"); }
    if cohort.is_some_and(|c| c.local_unrest >= 0.45) { tags.push("HIGH UNR"); }
    let delta = format!("D {:+.0} (D{})", pop as f64 - entry.baseline_value, entry.baseline_day);
    (format!("POP {}  LS {ls}", format_compact_pop(pop)), delta, tags)
}

fn format_chokepoint_watch(entry: &WatchEntry, id: sim_core::ChokepointId, scene: &SceneState) -> (String, String, Vec<&'static str>) {
    let Some(cp) = scene.earth_telemetry.logistics.chokepoints.iter().find(|c| c.id == id) else { return missing_entry(); };
    let tags = match cp.status {
        ChokepointStatus::Blockaded => vec!["BLOCKED"],
        ChokepointStatus::Closed => vec!["CLOSED"],
        ChokepointStatus::Restricted => vec!["RESTR"],
        ChokepointStatus::Open => Vec::new(),
    };
    let diff = f64::from(chokepoint_status_code(cp.status)) - entry.baseline_value;
    let delta = if diff.abs() < 0.5 { "UNCH".to_owned() } else { format!("D{diff:+.0}") };
    (format!("CHK {}", chokepoint_status_tag(cp.status)), delta, tags)
}

fn seed_chokepoints(state: &mut WatchState, scene: &SceneState) {
    let cps = &scene.earth_telemetry.logistics.chokepoints;
    for needle in ["suez", "hormuz"] {
        if let Some(cp) = cps.iter().find(|c| c.slug.contains(needle)) {
            state.pin(UiTarget::Chokepoint(cp.id), scene);
        }
    }
}

fn seed_suborgs(state: &mut WatchState, scene: &SceneState) {
    let mut picked = 0_usize;
    for pref in PREFERRED_SUBORGS {
        if picked >= 2 { break; }
        if let Some(org) = scene.earth_telemetry.orgs.iter().find(|o| o.name == pref) {
            state.pin(UiTarget::Organisation(org.id), scene);
            picked += 1;
        }
    }
    if picked >= 2 { return; }
    let mut subs: Vec<_> = scene.earth_telemetry.orgs.iter()
        .filter(|o| o.kind == OrganisationKind::SubOrg && !state.is_pinned(UiTarget::Organisation(o.id)))
        .collect();
    subs.sort_by(|a, b| b.divergence.map_or(-1.0, |d| d.divergence_score).total_cmp(&a.divergence.map_or(-1.0, |d| d.divergence_score)).then_with(|| a.id.0.cmp(&b.id.0)));
    for org in subs.into_iter().take(2 - picked) { state.pin(UiTarget::Organisation(org.id), scene); }
}

fn seed_interlocking_agents(state: &mut WatchState, scene: &SceneState) {
    let mut agents: Vec<_> = scene.earth_telemetry.agents.iter().filter(|a| a.seats.len() >= 2).collect();
    agents.sort_by(|a, b| b.seats.len().cmp(&a.seats.len()).then_with(|| a.id.0.cmp(&b.id.0)));
    for agent in agents.into_iter().take(2) { state.pin(UiTarget::Agent(agent.id), scene); }
}

fn snapshot_label_and_baseline(target: UiTarget, scene: &SceneState) -> (String, f64) {
    match target {
        UiTarget::Organisation(id) => scene.earth_telemetry.orgs.iter().find(|o| o.id == id).map_or_else(|| (format!("ORG #{}", id.0), 0.0), |o| (o.name.clone(), o.ledger.cash_balance)),
        UiTarget::Agent(id) => scene.earth_telemetry.agents.iter().find(|a| a.id == id).map_or_else(|| (format!("AGENT #{}", id.0), 0.0), |a| (a.name.clone(), a.ledger.cash_balance)),
        UiTarget::SurfaceNode(nid) => (format!("NODE #{}", nid.node_index), scene.earth_telemetry.node_cohorts.get(nid.node_index as usize).map_or(0.0, |c| c.total_pop as f64)),
        UiTarget::Chokepoint(id) => scene.earth_telemetry.logistics.chokepoints.iter().find(|c| c.id == id).map_or_else(|| (format!("CHK #{}", id.0), 0.0), |c| (c.slug.clone(), f64::from(chokepoint_status_code(c.status)))),
        UiTarget::AstroBeacon(id) => scene.index_of(id).map_or_else(|| (format!("BODY #{}", id.0), 0.0), |idx| (scene.bodies[idx].node.name.to_owned(), scene.snapshots[idx].heliocentric_km.length() / AU_KM)),
    }
}

const fn chokepoint_status_code(status: ChokepointStatus) -> u8 {
    match status { ChokepointStatus::Open => 0, ChokepointStatus::Restricted => 1, ChokepointStatus::Closed => 2, ChokepointStatus::Blockaded => 3 }
}

fn missing_entry() -> (String, String, Vec<&'static str>) { ("MISSING".to_owned(), String::new(), Vec::new()) }

fn format_signed_credits(delta: f64) -> String {
    if !delta.is_finite() || delta.abs() < 0.5 { "0 Cr".to_owned() } else if delta > 0.0 { format!("+{}", format_credits(delta)) } else { format_credits(delta) }
}

const fn focus_action_for(target: UiTarget) -> Option<UiAction> {
    match target {
        UiTarget::SurfaceNode(id) => Some(UiAction::FocusCameraOnNode(id)),
        UiTarget::Chokepoint(id) => Some(UiAction::FocusCameraOnChokepoint(id)),
        UiTarget::AstroBeacon(id) => Some(UiAction::FocusCameraOnBody(id)),
        UiTarget::Organisation(_) | UiTarget::Agent(_) => None,
    }
}

const fn open_action_for(target: UiTarget) -> UiAction {
    match target {
        UiTarget::Organisation(_) | UiTarget::Agent(_) => UiAction::OpenWindow { kind: UiWindowKind::Org, target: Some(target), lock: false },
        UiTarget::SurfaceNode(_) => UiAction::OpenWindow { kind: UiWindowKind::Econ, target: Some(target), lock: false },
        UiTarget::Chokepoint(_) | UiTarget::AstroBeacon(_) => UiAction::SelectTarget(target),
    }
}
