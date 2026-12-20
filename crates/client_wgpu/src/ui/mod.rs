//! Shared monotone UI theme primitives, floating telemetry windows, and `UiWorkspace` shell.

pub mod agent_view;
pub mod body_drawer;
pub mod econ_win;
pub mod history;
pub mod matrix_win;
pub mod org_win;
pub mod overlay_panel;
pub mod selection_card;
pub mod theme;
pub mod top_bar;
pub mod trends_win;
pub mod types;
pub mod watch_win;
pub mod window_mgr;
mod workspace_targets;

#[cfg(test)]
mod data_wins_tests;
#[cfg(test)]
mod org_watch_tests;
#[cfg(test)]
mod window_mgr_tests;

pub use types::*;
pub use workspace_targets::ResolvedUiTargets;

use egui::{Rect, Ui};
use sim_core::{AstroNodeId, SimClock, TelemetryLens};

use crate::overlay_state::OverlayState;
use crate::picking::PickTarget;
use crate::radar_hud::{RadarHudView, draw_radar_reticle};
use crate::scene::SceneState;
use crate::ui::body_drawer::draw_body_drawer;
use crate::ui::econ_win::{EconWindowState, draw_econ_window};
use crate::ui::history::HistoryStore;
use crate::ui::matrix_win::{MatrixWindowState, draw_matrix_window};
use crate::ui::org_win::{OrgActiveSelection, OrgWindowState, draw_org_window};
use crate::ui::overlay_panel::draw_overlay_panel;
use crate::ui::selection_card::draw_selection_card;
use crate::ui::top_bar::{TopBarActions, draw_top_bar};
use crate::ui::trends_win::{TrendsWindowState, draw_trends_window};
use crate::ui::watch_win::{WatchState, draw_watch_window};
use crate::ui::window_mgr::{
    WindowHeaderActions, WindowManager, format_short_target_tag, resolve_window_target,
};
use crate::ui::workspace_targets::{
    apply_open_window_binding, org_display_name, pick_to_ui_target, resolve_ui_targets,
    sovereign_org_for_pick,
};

/// Complete floating multi-window telemetry workspace embedded inside `HudState`.
#[derive(Debug, Clone)]
pub struct UiWorkspace {
    pub window_mgr: WindowManager,
    pub org_win: OrgWindowState,
    pub watch: WatchState,
    pub matrix: MatrixWindowState,
    pub econ: EconWindowState,
    pub trends: TrendsWindowState,
    pub history: HistoryStore,
    pub body_drawer_open: bool,
    last_selected_pick: Option<PickTarget>,
}

impl Default for UiWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

impl UiWorkspace {
    /// Creates a clean workspace with all floating windows and the left body drawer closed.
    pub fn new() -> Self {
        Self {
            window_mgr: WindowManager::new(),
            org_win: OrgWindowState::default(),
            watch: WatchState::default(),
            matrix: MatrixWindowState::default(),
            econ: EconWindowState::default(),
            trends: TrendsWindowState::default(),
            history: HistoryStore::new(),
            body_drawer_open: false,
            last_selected_pick: None,
        }
    }

    /// Resolves effective targets for every telemetry window and on-demand ECS cache query.
    pub fn resolve_targets(&self, selected: Option<PickTarget>, scene: &SceneState) -> ResolvedUiTargets {
        resolve_ui_targets(&self.window_mgr, &self.org_win, self.matrix.scope, selected, scene)
    }

    /// Synchronizes `org_win.active` when global selection changes while `ORG` is linked.
    pub fn sync_selection_links(&mut self, selected: Option<PickTarget>, scene: &SceneState) {
        let changed = selected != self.last_selected_pick;
        self.last_selected_pick = selected;
        if self.window_mgr.slot(UiWindowKind::Org).link != TargetLink::LinkSelection {
            return;
        }
        if !changed && self.org_win.active.is_some() {
            return;
        }
        if let Some(oid) = sovereign_org_for_pick(selected, scene) {
            self.org_win.active = Some(OrgActiveSelection::Org(oid));
        }
    }

    /// Applies window target binding, scope switching, and `org_win.active` updates on open.
    pub fn bind_open_window(
        &mut self,
        kind: UiWindowKind,
        target: Option<UiTarget>,
        lock: bool,
        scene: &SceneState,
    ) {
        self.window_mgr.open_with_target(kind, target, lock);
        apply_open_window_binding(
            kind,
            target,
            &mut self.org_win,
            &mut self.matrix.scope,
            &mut self.econ.scope,
            &mut self.trends.tab,
            scene,
        );
    }

    /// Renders the top bar, optional body drawer, selection card, radar reticle, and open windows.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        clock: SimClock,
        lens: TelemetryLens,
        overlays: &OverlayState,
        overlay_panel_open: bool,
        hovered: Option<PickTarget>,
        selected: Option<PickTarget>,
        focused_body: AstroNodeId,
        camera_dist_km: f64,
        scene: &SceneState,
        radar: Option<&RadarHudView<'_>>,
    ) -> TopBarActions {
        self.sync_selection_links(selected, scene);
        if let Some(rv) = radar
            && rv.radar.is_engaged()
        {
            draw_radar_reticle(ui.ctx(), rv);
        }
        let mut actions = draw_top_bar(
            ui, clock, lens, overlays, overlay_panel_open,
            self.body_drawer_open, &self.window_mgr, radar, scene,
        );
        if actions.toggle_body_drawer {
            self.body_drawer_open = !self.body_drawer_open;
        }
        if let Some(body_id) = draw_body_drawer(ui, self.body_drawer_open, focused_body, scene) {
            actions.focus_body = Some(body_id);
        }
        let safe_rect = ui.available_rect_before_wrap().shrink(6.0);
        draw_overlay_panel(
            ui.ctx(),
            overlay_panel_open,
            self.body_drawer_open,
            safe_rect.min.y,
            safe_rect.height() - 16.0,
            overlays,
            selected,
            &mut actions.overlay_panel_actions,
        );
        let sel_pinned = selected.map(pick_to_ui_target).is_some_and(|t| self.watch.is_pinned(t));
        draw_selection_card(
            ui, ui.ctx(), hovered, selected, focused_body, camera_dist_km,
            scene, radar, sel_pinned, &mut actions.ui_actions,
        );
        self.draw_floating_windows(ui.ctx(), safe_rect, selected, scene, &mut actions.ui_actions);
        actions
    }

    fn draw_floating_windows(
        &mut self,
        ctx: &egui::Context,
        safe_rect: Rect,
        selected: Option<PickTarget>,
        scene: &SceneState,
        ui_actions: &mut Vec<UiAction>,
    ) {
        let targets = self.resolve_targets(selected, scene);
        let mut header_updates = Vec::new();
        for kind in UiWindowKind::ALL {
            if !self.window_mgr.is_open(kind) {
                continue;
            }
            let fallback = resolve_window_target(kind, self.window_mgr.slot(kind), selected, scene);
            let tag = fallback.map(format_short_target_tag);
            let hdr = self.draw_single_window(ctx, safe_rect, kind, tag.as_deref(), targets, scene, ui_actions);
            if hdr.close || hdr.toggle_lock {
                header_updates.push((kind, hdr.close, hdr.toggle_lock, fallback));
            }
        }
        for (kind, close, toggle_lock, fallback) in header_updates {
            if close {
                self.window_mgr.set_open(kind, false);
            } else if toggle_lock {
                self.window_mgr.toggle_lock(kind, fallback);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_single_window(
        &mut self,
        ctx: &egui::Context,
        safe_rect: Rect,
        kind: UiWindowKind,
        tag: Option<&str>,
        targets: ResolvedUiTargets,
        scene: &SceneState,
        ui_actions: &mut Vec<UiAction>,
    ) -> WindowHeaderActions {
        let epoch = scene.daily_step_epoch();
        match kind {
            UiWindowKind::Org => {
                let (watch, org_win) = (&self.watch, &mut self.org_win);
                self.window_mgr.show_floating_window(ctx, safe_rect, kind, tag, |ui| {
                    draw_org_window(ui, org_win, scene, scene.cached_org_detail(), &|t| watch.is_pinned(t), ui_actions);
                })
            }
            UiWindowKind::Econ => {
                let econ = &mut self.econ;
                self.window_mgr.show_floating_window(ctx, safe_rect, kind, tag, |ui| {
                    draw_econ_window(ui, econ, scene.cached_node_economy_detail(), scene.cached_org_economy_summary(), ui_actions);
                })
            }
            UiWindowKind::Matrix => {
                let matrix = &mut self.matrix;
                self.window_mgr.show_floating_window(ctx, safe_rect, kind, tag, |ui| {
                    draw_matrix_window(ui, matrix, scene.cached_cohort_grid_detail(), epoch);
                })
            }
            UiWindowKind::Trends => {
                let (trends, history) = (&mut self.trends, &self.history);
                let active_org = targets.trends_org.map(|oid| (oid, org_display_name(scene, oid)));
                let active_node = targets.trends_node.map(|nid| (nid, "SURFACE NODE"));
                self.window_mgr.show_floating_window(ctx, safe_rect, kind, tag, |ui| {
                    draw_trends_window(ui, trends, history, active_org, active_node);
                })
            }
            UiWindowKind::Watch => {
                let watch = &mut self.watch;
                self.window_mgr.show_floating_window(ctx, safe_rect, kind, tag, |ui| {
                    draw_watch_window(ui, watch, scene, ui_actions);
                })
            }
        }
    }
}
