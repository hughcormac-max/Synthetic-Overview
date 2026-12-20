use std::sync::Arc;
use std::time::Instant;

use glam::Vec2;
use sim_core::{AstroNodeId, ChokepointId, OrganisationId, SurfaceNodeId};
use sim_data::EARTH_ID;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::camera::RteCamera;
use crate::gpu_session::GpuSession;
use crate::hud::{HudActions, HudState};
use crate::input::{MouseInputOutcome, PointerController};
use crate::lenses::next_lens;
use crate::overlay_render_cache::OverlayRenderCache;
use crate::picking::{PickBodyRef, PickConfig, PickTarget, pick_scene};
use crate::radar::{RadarScreenTransform, RadarViewState};
use crate::radar_hud::RadarHudView;
use crate::radar_picking::{
    nearest_surface_node, pick_radar_surface_node, select_initial_radar_center,
};
use crate::renderer::FrameDrawLists;
use crate::scene::SceneState;
use crate::scene_render::fill_draw_lists_with_radar_cached;
use crate::ui::org_win::OrgActiveSelection;
use crate::ui::{UiAction, UiTarget, UiWindowKind};

/// Top-level native client state uniting `sim_core` ECS world, RTE camera, picking, and HUD.
#[derive(Debug)]
pub struct ClientApp {
    pub scene: SceneState,
    pub camera: RteCamera,
    pub hud: HudState,
    pub radar: RadarViewState,
    gpu: Option<GpuSession>,
    pointer: PointerController,
    overlay_cache: OverlayRenderCache,
    draw_lists: FrameDrawLists,
    last_frame: Instant,
}

impl Default for ClientApp {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientApp {
    pub fn new() -> Self {
        let scene = SceneState::new();
        let initial_focus = scene
            .index_of(EARTH_ID)
            .map_or_else(|| scene.bodies[0].node.id, |_| EARTH_ID);
        let (focus_pos, focus_radius) = scene
            .body_pos_and_radius(initial_focus)
            .unwrap_or((glam::DVec3::ZERO, 6_371.0));
        let mut camera =
            RteCamera::for_body(initial_focus, RteCamera::default_distance_for_radius(focus_radius));
        camera.focus_pos_km = focus_pos;

        let mut app = Self {
            scene,
            camera,
            hud: HudState::new(initial_focus),
            radar: RadarViewState::new(initial_focus, focus_radius),
            gpu: None,
            pointer: PointerController::default(),
            overlay_cache: OverlayRenderCache::default(),
            draw_lists: FrameDrawLists::default(),
            last_frame: Instant::now(),
        };
        app.sync_ui_telemetry();
        app
    }

    fn current_viewport_px(&self) -> Vec2 {
        self.gpu
            .as_ref()
            .map_or(Vec2::new(1440.0, 900.0), GpuSession::viewport_px)
    }

    /// Enters AEQD Radar Mode for the focused body, preserving any saved 3D distance mid-exit.
    pub fn enter_radar(&mut self) {
        if self.radar.active {
            return;
        }
        let body_id = self.camera.focus_body;
        let Some(idx) = self.scene.index_of(body_id) else {
            return;
        };
        let body = &self.scene.bodies[idx];
        let snap = &self.scene.snapshots[idx];
        let (center_node, center_unit) = select_initial_radar_center(
            self.hud.selected,
            body,
            snap,
            self.camera.eye_pos_km(),
        );
        let saved_3d_distance_km = if self.radar.is_engaged() {
            self.radar.saved_3d_distance_km
        } else {
            self.camera.distance_km
        };
        self.radar.enter(
            body_id,
            body.node.radius_km,
            center_node,
            center_unit,
            saved_3d_distance_km,
        );
    }

    /// Begins exiting Radar Mode back to the 3D Solar System view.
    pub fn exit_radar(&mut self) {
        self.radar.exit();
    }

    /// Toggles AEQD Radar Mode on or off.
    pub fn toggle_radar(&mut self) {
        if self.radar.active {
            self.exit_radar();
        } else {
            self.enter_radar();
        }
    }

    /// Advances Radar Mode morph/settle/North-alignment animations and syncs camera distance.
    pub fn step_radar(&mut self, dt_sec: f64) {
        self.step_radar_with_viewport(dt_sec, self.current_viewport_px());
    }

    /// Advances Radar Mode animations using an explicit viewport size (for headless captures).
    pub fn step_radar_with_viewport(&mut self, dt_sec: f64, viewport_px: Vec2) {
        let was_engaged = self.radar.is_engaged();
        self.radar.step(dt_sec);
        if was_engaged || self.radar.is_engaged() {
            self.camera.distance_km = self
                .radar
                .effective_camera_distance_km(viewport_px, self.camera.fov_y_rad);
        }
    }

    fn refresh_radar_center_node(&mut self) {
        let Some(idx) = self.scene.index_of(self.camera.focus_body) else {
            return;
        };
        let body = &self.scene.bodies[idx];
        match nearest_surface_node(
            self.radar.center_unit(),
            &body.spatial_grid,
            body.node.node_count,
        ) {
            Some((node_idx, unit)) => self.radar.update_center_node(Some(node_idx), Some(unit)),
            None => self.radar.update_center_node(None, None),
        }
    }

    fn recenter_radar_to_index(&mut self, idx: usize) {
        let body = &self.scene.bodies[idx];
        let snap = &self.scene.snapshots[idx];
        let (center_node, center_unit) = select_initial_radar_center(
            self.hud.selected,
            body,
            snap,
            self.camera.eye_pos_km(),
        );
        self.radar
            .recenter_body(body.node.id, body.node.radius_km, center_node, center_unit);
    }

    /// Returns the total number of astronomical bodies loaded into the simulation world.
    pub fn body_count(&self) -> usize {
        self.scene.bodies.len()
    }

    /// Focuses the camera on `body_id` and resets viewing distance cleanly for its radius.
    pub fn focus_body(&mut self, body_id: AstroNodeId, reset_distance: bool) {
        let Some(idx) = self.scene.index_of(body_id) else {
            return;
        };
        let pos_km = self.scene.snapshots[idx].heliocentric_km;
        let radius_km = self.scene.bodies[idx].node.radius_km;
        self.camera.focus_body = body_id;
        self.camera.focus_pos_km = pos_km;
        self.hud.focused_body = body_id;
        if self.radar.active {
            self.recenter_radar_to_index(idx);
            self.camera.distance_km = self
                .radar
                .effective_camera_distance_km(self.current_viewport_px(), self.camera.fov_y_rad);
        } else if self.radar.is_engaged() {
            if reset_distance {
                self.radar.saved_3d_distance_km =
                    RteCamera::default_distance_for_radius(radius_km);
            }
            if self.radar.body_id != body_id {
                self.recenter_radar_to_index(idx);
            }
            self.camera.distance_km = self
                .radar
                .effective_camera_distance_km(self.current_viewport_px(), self.camera.fov_y_rad);
        } else if reset_distance {
            self.camera.distance_km = RteCamera::default_distance_for_radius(radius_km);
        }
    }

    fn toggle_lens(&mut self) {
        self.hud.lens = next_lens(self.hud.lens);
    }

    pub fn apply_hud_actions(&mut self, actions: HudActions) {
        if actions.toggle_pause {
            self.scene.toggle_pause();
        }
        if let Some(scale) = actions.set_time_scale
            && let Err(err) = self.scene.set_time_scale(scale)
        {
            log::warn!("Invalid time scale {scale}: {err}");
        }
        if let Some(lens) = actions.set_lens {
            self.hud.lens = lens;
        }
        if actions.toggle_terminator {
            self.hud.overlays.show_terminator = !self.hud.overlays.show_terminator;
        }
        if actions.toggle_power {
            self.hud.overlays.show_power = !self.hud.overlays.show_power;
        }
        if actions.toggle_overlay_panel {
            self.hud.overlay_panel_open = !self.hud.overlay_panel_open;
        }
        self.hud.apply_overlay_toggles(actions.toggle_logistics, actions.toggle_chokepoints);
        for op in actions.overlay_panel_actions {
            self.hud.apply_overlay_panel_action(op);
        }
        if let Some(body_id) = actions.focus_body {
            self.focus_body(body_id, true);
            self.hud.selected = Some(PickTarget::AstroBeacon(body_id));
        }
        if actions.toggle_radar {
            self.toggle_radar();
        }
        if actions.align_north && self.radar.active {
            self.radar.trigger_align_north();
        }
        let had_ui_actions = !actions.ui_actions.is_empty();
        for ui_action in actions.ui_actions {
            self.apply_ui_action(ui_action);
        }
        if had_ui_actions {
            self.sync_ui_telemetry();
        }
    }

    /// Refreshes watchlist defaults, on-demand open-window ECS caches, and rolling history.
    pub fn sync_ui_telemetry(&mut self) {
        self.hud.ui.watch.seed_defaults_if_needed(&self.scene);
        self.hud.ui.sync_selection_links(self.hud.selected, &self.scene);
        let targets = self.hud.ui.resolve_targets(self.hud.selected, &self.scene);
        if self.hud.ui.window_mgr.is_open(UiWindowKind::Org)
            && let Some(oid) = targets.org_id
        {
            self.scene.ensure_org_detail(oid);
        }
        if self.hud.ui.window_mgr.is_open(UiWindowKind::Econ) {
            if let Some(nid) = targets.econ_node {
                self.scene.ensure_node_economy_detail(nid);
            }
            if let Some(oid) = targets.econ_org {
                self.scene.ensure_org_economy_summary(oid);
            }
        }
        if self.hud.ui.window_mgr.is_open(UiWindowKind::Matrix)
            && let Some(mt) = targets.matrix_target
        {
            self.scene.ensure_cohort_grid_detail(mt);
        }
        self.hud
            .ui
            .history
            .sample_if_needed(&self.scene, targets.trends_org, targets.trends_node);
    }

    /// Focuses and selects a specific surface node, orienting 3D camera or recentering Radar.
    pub fn focus_surface_node(&mut self, node_id: SurfaceNodeId) {
        let Some(b_idx) = self.scene.index_of(node_id.body_id) else {
            return;
        };
        let Some(&unit_local) = self.scene.bodies[b_idx]
            .unit_positions
            .get(node_id.node_index as usize)
        else {
            return;
        };
        self.hud.selected = Some(PickTarget::SurfaceNode(node_id));
        self.focus_body(node_id.body_id, false);
        if self.radar.active {
            let radius_km = self.scene.bodies[b_idx].node.radius_km;
            self.radar
                .recenter_body(node_id.body_id, radius_km, Some(node_id.node_index), unit_local);
        } else {
            let dir = (self.scene.snapshots[b_idx].orientation * unit_local).normalize();
            self.camera.yaw_rad = dir.y.atan2(dir.x);
            self.camera.pitch_rad = dir.z.clamp(-0.98, 0.98).asin();
        }
    }

    /// Focuses the camera toward an Earth chokepoint anchor and selects its resolved node.
    pub fn focus_chokepoint(&mut self, id: ChokepointId) {
        let Some(cp) = self
            .scene
            .earth_telemetry
            .logistics
            .chokepoints
            .iter()
            .find(|c| c.id == id)
        else {
            return;
        };
        let (unit_local, node_idx) = (cp.unit_pos, cp.resolved_edge.0);
        let node_id = SurfaceNodeId {
            body_id: EARTH_ID,
            node_index: node_idx,
        };
        self.hud.selected = Some(PickTarget::SurfaceNode(node_id));
        self.focus_body(EARTH_ID, false);
        if let Some(b_idx) = self.scene.index_of(EARTH_ID) {
            if self.radar.active {
                let radius_km = self.scene.bodies[b_idx].node.radius_km;
                self.radar
                    .recenter_body(EARTH_ID, radius_km, Some(node_idx), unit_local);
            } else {
                let dir = (self.scene.snapshots[b_idx].orientation * unit_local).normalize();
                self.camera.yaw_rad = dir.y.atan2(dir.x);
                self.camera.pitch_rad = dir.z.clamp(-0.98, 0.98).asin();
            }
        }
    }

    fn apply_ui_action(&mut self, action: UiAction) {
        match action {
            UiAction::OpenWindow { kind, target, lock } => {
                self.hud.ui.bind_open_window(kind, target, lock, &self.scene);
            }
            UiAction::ToggleWindow(kind) => self.hud.toggle_window(kind),
            UiAction::SelectTarget(target) => self.apply_select_target(target),
            UiAction::FocusCameraOnNode(nid) => self.focus_surface_node(nid),
            UiAction::FocusCameraOnChokepoint(id) => self.focus_chokepoint(id),
            UiAction::FocusCameraOnBody(bid) => {
                self.focus_body(bid, true);
                self.hud.selected = Some(PickTarget::AstroBeacon(bid));
            }
            UiAction::PinWatch(target) => self.hud.ui.watch.pin(target, &self.scene),
            UiAction::UnpinWatch(target) => self.hud.ui.watch.unpin(target),
            UiAction::ToggleWatchPin(target) => self.hud.ui.watch.toggle_pin(target, &self.scene),
            UiAction::ResetWindowLayout => self.hud.ui.window_mgr.reset_layout(),
        }
    }

    fn apply_select_target(&mut self, target: UiTarget) {
        match target {
            UiTarget::SurfaceNode(nid) => self.hud.selected = Some(PickTarget::SurfaceNode(nid)),
            UiTarget::AstroBeacon(bid) => self.hud.selected = Some(PickTarget::AstroBeacon(bid)),
            UiTarget::Chokepoint(id) => self.focus_chokepoint(id),
            UiTarget::Organisation(oid) => {
                self.hud.ui.org_win.active = Some(OrgActiveSelection::Org(oid));
            }
            UiTarget::Agent(aid) => {
                self.hud.ui.org_win.active = Some(OrgActiveSelection::Agent(aid));
            }
        }
    }

    fn handle_key_event(&mut self, key_event: &KeyEvent) {
        if key_event.state != ElementState::Pressed || key_event.repeat {
            return;
        }
        if let PhysicalKey::Code(code) = key_event.physical_key {
            self.handle_key_code(code);
        }
    }

    /// Dispatches a single non-repeating key press for HUD toggles and camera controls.
    pub fn handle_key_code(&mut self, code: KeyCode) {
        match code {
            KeyCode::Space => self.scene.toggle_pause(),
            KeyCode::KeyL => self.toggle_lens(),
            KeyCode::KeyD => {
                self.hud.overlays.show_terminator = !self.hud.overlays.show_terminator;
            }
            KeyCode::KeyC => self.hud.apply_overlay_toggles(true, false),
            KeyCode::KeyP => {
                self.hud.overlays.show_power = !self.hud.overlays.show_power;
            }
            KeyCode::KeyK => self.hud.apply_overlay_toggles(false, true),
            KeyCode::KeyF => {
                self.hud.overlay_panel_open = !self.hud.overlay_panel_open;
            }
            KeyCode::KeyI => {
                self.hud.overlays.chain_isolation = self.hud.overlays.chain_isolation.next();
            }
            KeyCode::KeyO => {
                self.hud.toggle_window(UiWindowKind::Org);
                self.sync_ui_telemetry();
            }
            KeyCode::KeyE => {
                self.hud.toggle_window(UiWindowKind::Econ);
                self.sync_ui_telemetry();
            }
            KeyCode::KeyM => {
                self.hud.toggle_window(UiWindowKind::Matrix);
                self.sync_ui_telemetry();
            }
            KeyCode::KeyT => {
                self.hud.toggle_window(UiWindowKind::Trends);
                self.sync_ui_telemetry();
            }
            KeyCode::KeyW => {
                self.hud.toggle_window(UiWindowKind::Watch);
                self.sync_ui_telemetry();
            }
            KeyCode::KeyU => self.toggle_radar(),
            KeyCode::Escape if self.radar.active => self.exit_radar(),
            KeyCode::KeyN if self.radar.active => self.radar.trigger_align_north(),
            KeyCode::KeyR => {
                if self.radar.active {
                    self.radar.reset_zoom_and_align_north();
                } else {
                    self.focus_body(self.camera.focus_body, true);
                }
            }
            KeyCode::Tab => self.cycle_focus_body(),
            _ => {}
        }
    }

    fn cycle_focus_body(&mut self) {
        if self.scene.bodies.is_empty() {
            return;
        }
        let current = self.scene.index_of(self.camera.focus_body).unwrap_or(0);
        let next_idx = (current + 1) % self.scene.bodies.len();
        let next_id = self.scene.bodies[next_idx].node.id;
        self.focus_body(next_id, true);
    }

    /// Updates `ORG` window visibility and optional selected organisation ID.
    pub fn set_org_panel_state(&mut self, open: bool, selected_org: Option<OrganisationId>) {
        self.hud.ui.window_mgr.set_open(UiWindowKind::Org, open);
        if let Some(org_id) = selected_org {
            self.hud.ui.org_win.active = Some(OrgActiveSelection::Org(org_id));
        }
        if open {
            self.sync_ui_telemetry();
        }
    }

    /// Builds a read-only `PickBodyRef` for `body_id` aligned with current LOD counts.
    pub fn current_pick_body_ref(&self, body_id: AstroNodeId) -> Option<PickBodyRef<'_>> {
        let idx = self.scene.index_of(body_id)?;
        let body = &self.scene.bodies[idx];
        let snap = &self.scene.snapshots[idx];
        Some(PickBodyRef {
            id: snap.id,
            center_km: snap.heliocentric_km,
            radius_km: body.node.radius_km,
            orientation: snap.orientation,
            visible_lod_count: snap.visible_lod_count,
            spatial_grid: &body.spatial_grid,
        })
    }

    /// Dispatches a cursor move through `PointerController`, orbiting 3D camera or dragging radar.
    pub fn dispatch_cursor_moved(&mut self, pos_px: Vec2, viewport_px: Vec2) {
        if let Some(delta) = self.pointer.on_cursor_moved(pos_px) {
            if self.radar.active {
                let transform = RadarScreenTransform::from_camera(
                    &self.camera,
                    viewport_px,
                    self.radar.body_radius_km,
                );
                self.radar.apply_drag(delta, pos_px, &transform);
                self.refresh_radar_center_node();
            } else if !self.radar.is_engaged() {
                self.camera.orbit(delta);
            }
        }
    }

    /// Dispatches a mouse press/release through `PointerController`, triggering clicks or drag settle.
    pub fn dispatch_mouse_input(
        &mut self,
        state: ElementState,
        button: MouseButton,
        ui_blocking: bool,
        viewport_px: Vec2,
    ) {
        match self
            .pointer
            .on_mouse_input_outcome(state, button, ui_blocking)
        {
            MouseInputOutcome::Click => self.handle_click_pick(viewport_px),
            MouseInputOutcome::DragReleased => {
                if self.radar.active {
                    self.refresh_radar_center_node();
                    self.radar.on_drag_released();
                }
            }
            MouseInputOutcome::None => {}
        }
    }

    /// Dispatches mouse-wheel zoom steps to either Radar Mode or the 3D orbital camera.
    pub fn dispatch_mouse_wheel(&mut self, delta: MouseScrollDelta, ui_blocking: bool) {
        if ui_blocking {
            return;
        }
        let steps = PointerController::scroll_steps(delta);
        if self.radar.active {
            self.radar.zoom_log(steps);
        } else if !self.radar.is_engaged() {
            let focus_radius = self
                .scene
                .body_pos_and_radius(self.camera.focus_body)
                .map_or(6_371.0, |(_, r)| r);
            self.camera.zoom_log(steps, focus_radius);
        }
    }

    /// Advances simulation and radar deterministically by `dt_sec` and builds GPU draw lists
    /// for `viewport_px` (no wall-clock `Instant::now()`).
    pub fn prepare_deterministic_draw_lists(
        &mut self,
        dt_sec: f64,
        viewport_px: Vec2,
        pointer_over_ui: bool,
    ) -> FrameDrawLists {
        let mut lists = FrameDrawLists::default();
        self.fill_frame_draw_lists(dt_sec, viewport_px, pointer_over_ui, &mut lists);
        lists
    }

    fn fill_frame_draw_lists(
        &mut self,
        dt_sec: f64,
        viewport_px: Vec2,
        pointer_over_ui: bool,
        out_lists: &mut FrameDrawLists,
    ) {
        if dt_sec > 0.0 {
            self.scene.step(dt_sec);
        }
        if let Some((pos_km, _)) = self.scene.body_pos_and_radius(self.camera.focus_body) {
            self.camera.focus_pos_km = pos_km;
        }
        self.step_radar_with_viewport(dt_sec, viewport_px);
        self.scene
            .update_lod_counts_with_radar(&self.camera, viewport_px, Some(&self.radar));
        self.sync_ui_telemetry();

        if pointer_over_ui {
            self.hud.hovered = None;
        } else {
            self.update_hover_pick(viewport_px);
        }

        fill_draw_lists_with_radar_cached(
            out_lists,
            Some(&mut self.overlay_cache),
            &self.scene,
            &self.camera,
            viewport_px,
            self.hud.lens,
            &self.hud.overlays,
            self.hud.hovered,
            self.hud.selected,
            Some(&self.radar),
        );
    }

    /// Returns the read-only `RadarHudView` when Radar Mode is engaged.
    pub fn radar_hud_view(&self) -> Option<RadarHudView<'_>> {
        self.radar.is_engaged().then(|| {
            let body_name = self
                .scene
                .index_of(self.camera.focus_body)
                .map_or("UNKNOWN", |idx| self.scene.bodies[idx].node.name);
            RadarHudView {
                radar: &self.radar,
                camera_distance_km: self.camera.distance_km,
                fov_y_rad: self.camera.fov_y_rad,
                body_name,
            }
        })
    }

    fn update_hover_pick(&mut self, viewport_px: Vec2) {
        let Some(cursor_px) = self.pointer.cursor_px else {
            self.hud.hovered = None;
            return;
        };
        if self.radar.unwrap_t >= 0.5 {
            let Some(body_ref) = self.current_pick_body_ref(self.camera.focus_body) else {
                self.hud.hovered = None;
                return;
            };
            self.hud.hovered = pick_radar_surface_node(
                cursor_px,
                viewport_px,
                &self.camera,
                &self.radar,
                &body_ref,
                PickConfig::default(),
            );
        } else {
            let bodies = self.scene.pick_body_refs();
            self.hud.hovered = pick_scene(
                cursor_px,
                viewport_px,
                &self.camera,
                &bodies,
                PickConfig::default(),
            );
        }
    }

    fn handle_click_pick(&mut self, viewport_px: Vec2) {
        self.update_hover_pick(viewport_px);
        self.hud.selected = self.hud.hovered;
        match self.hud.selected {
            Some(PickTarget::AstroBeacon(body_id)) => self.focus_body(body_id, true),
            Some(PickTarget::SurfaceNode(node_id)) if node_id.body_id != self.camera.focus_body => {
                self.focus_body(node_id.body_id, true);
            }
            _ => {}
        }
    }

    fn render_tick(&mut self) {
        let now = Instant::now();
        let dt_sec = (now - self.last_frame).as_secs_f64().clamp(0.0, 0.1);
        self.last_frame = now;

        let Some(viewport_px) = self.gpu.as_ref().map(GpuSession::viewport_px) else {
            self.scene.step(dt_sec);
            if let Some((pos_km, _)) = self.scene.body_pos_and_radius(self.camera.focus_body) {
                self.camera.focus_pos_km = pos_km;
            }
            return;
        };
        let pointer_over_ui = self
            .gpu
            .as_ref()
            .is_some_and(|g| g.egui_ctx.egui_wants_pointer_input());
        let mut draw_lists = std::mem::take(&mut self.draw_lists);
        self.fill_frame_draw_lists(dt_sec, viewport_px, pointer_over_ui, &mut draw_lists);
        let radar_hud_view = self.radar.is_engaged().then(|| {
            let body_name = self
                .scene
                .index_of(self.camera.focus_body)
                .map_or("UNKNOWN", |idx| self.scene.bodies[idx].node.name);
            RadarHudView {
                radar: &self.radar,
                camera_distance_km: self.camera.distance_km,
                fov_y_rad: self.camera.fov_y_rad,
                body_name,
            }
        });

        let actions = if let Some(gpu) = self.gpu.as_mut() {
            gpu.render_frame_with_radar(
                &draw_lists,
                &mut self.hud,
                &self.scene,
                self.camera.distance_km,
                radar_hud_view.as_ref(),
            )
        } else {
            HudActions::default()
        };
        self.draw_lists = draw_lists;
        self.apply_hud_actions(actions);
    }
}

impl ApplicationHandler for ClientApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Synthetic Overview")
            .with_inner_size(LogicalSize::new(1440.0, 900.0));
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                log::error!("Failed to create native window: {err}");
                event_loop.exit();
                return;
            }
        };

        match GpuSession::new(window) {
            Ok(session) => {
                session.window.request_redraw();
                self.gpu = Some(session);
                self.last_frame = Instant::now();
            }
            Err(err) => {
                log::error!("Failed to initialize wgpu session: {err}");
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let (egui_consumed, wants_keyboard, wants_pointer, viewport_px) = match self.gpu.as_mut() {
            Some(gpu) => {
                let resp = gpu.egui_state.on_window_event(&gpu.window, &event);
                (
                    resp.consumed,
                    gpu.egui_ctx.egui_wants_keyboard_input(),
                    gpu.egui_ctx.egui_wants_pointer_input(),
                    gpu.viewport_px(),
                )
            }
            None => return,
        };

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(new_size) => {
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.resize(new_size);
                }
            }
            WindowEvent::RedrawRequested => self.render_tick(),
            WindowEvent::KeyboardInput {
                event: key_event, ..
            } if !wants_keyboard => self.handle_key_event(&key_event),
            WindowEvent::CursorMoved { position, .. } => {
                let next = Vec2::new(position.x as f32, position.y as f32);
                self.dispatch_cursor_moved(next, viewport_px);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.dispatch_mouse_input(state, button, egui_consumed || wants_pointer, viewport_px);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.dispatch_mouse_wheel(delta, egui_consumed || wants_pointer);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(gpu) = self.gpu.as_ref() {
            gpu.window.request_redraw();
        }
    }
}
