use std::sync::Arc;
use std::time::Instant;

use glam::Vec2;
use sim_core::AstroNodeId;
use sim_data::EARTH_ID;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::camera::RteCamera;
use crate::gpu_session::GpuSession;
use crate::hud::{HudActions, HudState};
use crate::input::PointerController;
use crate::lenses::next_lens;
use crate::picking::{PickConfig, PickTarget, pick_scene};
use crate::scene::SceneState;
use crate::scene_render::{OverlayVisibility, build_draw_lists};

/// Top-level native client state uniting `sim_core` ECS world, RTE camera, picking, and HUD.
#[derive(Debug)]
pub struct ClientApp {
    pub scene: SceneState,
    pub camera: RteCamera,
    pub hud: HudState,
    gpu: Option<GpuSession>,
    pointer: PointerController,
    last_frame: Instant,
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

        Self {
            scene,
            camera,
            hud: HudState::new(initial_focus),
            gpu: None,
            pointer: PointerController::default(),
            last_frame: Instant::now(),
        }
    }

    /// Returns the total number of astronomical bodies loaded into the simulation world.
    pub fn body_count(&self) -> usize {
        self.scene.bodies.len()
    }

    /// Focuses the camera on `body_id` and resets viewing distance cleanly for its radius.
    pub fn focus_body(&mut self, body_id: AstroNodeId, reset_distance: bool) {
        let Some((pos_km, radius_km)) = self.scene.body_pos_and_radius(body_id) else {
            return;
        };
        self.camera.focus_body = body_id;
        self.camera.focus_pos_km = pos_km;
        self.hud.focused_body = body_id;
        if reset_distance {
            self.camera.distance_km = RteCamera::default_distance_for_radius(radius_km);
        }
    }

    fn toggle_lens(&mut self) {
        self.hud.lens = next_lens(self.hud.lens);
    }

    pub(crate) fn apply_hud_actions(&mut self, actions: HudActions) {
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
        self.hud.apply_overlay_toggles(actions.toggle_corridors, actions.toggle_chokepoints);
        if let Some(body_id) = actions.focus_body {
            self.focus_body(body_id, true);
            self.hud.selected = Some(PickTarget::AstroBeacon(body_id));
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
            KeyCode::KeyC => self.hud.apply_overlay_toggles(true, false),
            KeyCode::KeyK => self.hud.apply_overlay_toggles(false, true),
            KeyCode::KeyO => self.hud.toggle_org_panel(),
            KeyCode::KeyR => self.focus_body(self.camera.focus_body, true),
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

    fn update_hover_pick(&mut self, viewport_px: Vec2) {
        let Some(cursor_px) = self.pointer.cursor_px else {
            self.hud.hovered = None;
            return;
        };
        let bodies = self.scene.pick_body_refs();
        self.hud.hovered = pick_scene(
            cursor_px,
            viewport_px,
            &self.camera,
            &bodies,
            PickConfig::default(),
        );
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

        self.scene.step(dt_sec);
        if let Some((pos_km, _)) = self.scene.body_pos_and_radius(self.camera.focus_body) {
            self.camera.focus_pos_km = pos_km;
        }

        let Some(viewport_px) = self.gpu.as_ref().map(GpuSession::viewport_px) else {
            return;
        };
        self.scene.update_lod_counts(&self.camera, viewport_px);

        let pointer_over_ui = self
            .gpu
            .as_ref()
            .is_some_and(|g| g.egui_ctx.egui_wants_pointer_input());
        if pointer_over_ui {
            self.hud.hovered = None;
        } else {
            self.update_hover_pick(viewport_px);
        }

        let draw_lists = build_draw_lists(
            &self.scene,
            &self.camera,
            viewport_px,
            self.hud.lens,
            OverlayVisibility {
                show_corridors: self.hud.show_corridors,
                show_chokepoints: self.hud.show_chokepoints,
            },
            self.hud.hovered,
            self.hud.selected,
        );

        let actions = if let Some(gpu) = self.gpu.as_mut() {
            gpu.render_frame(&draw_lists, &mut self.hud, &self.scene, self.camera.distance_km)
        } else {
            HudActions::default()
        };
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
                if let Some(delta) = self.pointer.on_cursor_moved(next) {
                    self.camera.orbit(delta);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if self
                    .pointer
                    .on_mouse_input(state, button, egui_consumed || wants_pointer)
                {
                    self.handle_click_pick(viewport_px);
                }
            }
            WindowEvent::MouseWheel { delta, .. } if !egui_consumed && !wants_pointer => {
                let focus_radius = self
                    .scene
                    .body_pos_and_radius(self.camera.focus_body)
                    .map_or(6_371.0, |(_, r)| r);
                self.camera
                    .zoom_log(PointerController::scroll_steps(delta), focus_radius);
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
