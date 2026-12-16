use glam::Vec2;
use winit::event::{ElementState, MouseButton, MouseScrollDelta};

const DRAG_CLICK_THRESHOLD_PX: f32 = 5.0;

/// Tracks pointer position, orbit dragging, and click-vs-drag disambiguation.
#[derive(Debug, Default)]
pub struct PointerController {
    pub cursor_px: Option<Vec2>,
    dragging_button: Option<MouseButton>,
    press_origin_px: Option<Vec2>,
    dragged_beyond_click: bool,
}

impl PointerController {
    /// Updates pointer position and returns an orbit delta when dragging.
    pub fn on_cursor_moved(&mut self, next: Vec2) -> Option<Vec2> {
        let orbit_delta = if let Some(prev) = self.cursor_px
            && self.dragging_button.is_some()
        {
            if let Some(origin) = self.press_origin_px
                && (next - origin).length() >= DRAG_CLICK_THRESHOLD_PX
            {
                self.dragged_beyond_click = true;
            }
            Some(next - prev)
        } else {
            None
        };
        self.cursor_px = Some(next);
        orbit_delta
    }

    /// Processes left/right mouse button press/release; returns `true` if a clean left-click occurred.
    pub fn on_mouse_input(
        &mut self,
        state: ElementState,
        button: MouseButton,
        ui_blocking: bool,
    ) -> bool {
        if !matches!(button, MouseButton::Left | MouseButton::Right) {
            return false;
        }
        match state {
            ElementState::Pressed if !ui_blocking => {
                self.dragging_button = Some(button);
                self.press_origin_px = self.cursor_px;
                self.dragged_beyond_click = false;
                false
            }
            ElementState::Released if self.dragging_button == Some(button) => {
                let is_click = button == MouseButton::Left && !self.dragged_beyond_click;
                self.dragging_button = None;
                self.press_origin_px = None;
                is_click && !ui_blocking
            }
            _ => false,
        }
    }

    /// Converts a winit scroll delta into normalized scroll steps.
    pub fn scroll_steps(delta: MouseScrollDelta) -> f32 {
        match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(pos) => pos.y as f32 / 40.0,
        }
    }
}
