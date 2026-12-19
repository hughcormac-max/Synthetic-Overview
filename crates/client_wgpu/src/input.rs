use glam::Vec2;
use winit::event::{ElementState, MouseButton, MouseScrollDelta};

const DRAG_CLICK_THRESHOLD_PX: f32 = 5.0;

/// Outcome of a mouse button press/release event for click, drag-release, and camera tracking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseInputOutcome {
    None,
    Click,
    DragReleased,
}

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
    #[cfg(test)]
    pub fn on_mouse_input(
        &mut self,
        state: ElementState,
        button: MouseButton,
        ui_blocking: bool,
    ) -> bool {
        matches!(
            self.on_mouse_input_outcome(state, button, ui_blocking),
            MouseInputOutcome::Click
        )
    }

    /// Processes left/right mouse button press/release and reports clicks or completed drags.
    pub fn on_mouse_input_outcome(
        &mut self,
        state: ElementState,
        button: MouseButton,
        ui_blocking: bool,
    ) -> MouseInputOutcome {
        if !matches!(button, MouseButton::Left | MouseButton::Right) {
            return MouseInputOutcome::None;
        }
        match state {
            ElementState::Pressed if !ui_blocking => {
                self.dragging_button = Some(button);
                self.press_origin_px = self.cursor_px;
                self.dragged_beyond_click = false;
                MouseInputOutcome::None
            }
            ElementState::Released if self.dragging_button == Some(button) => {
                let was_drag = self.dragged_beyond_click;
                self.dragging_button = None;
                self.press_origin_px = None;
                self.dragged_beyond_click = false;
                if was_drag {
                    MouseInputOutcome::DragReleased
                } else if button == MouseButton::Left && !ui_blocking {
                    MouseInputOutcome::Click
                } else {
                    MouseInputOutcome::None
                }
            }
            _ => MouseInputOutcome::None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_left_click_reports_click() {
        let mut ctrl = PointerController::default();
        assert_eq!(ctrl.on_cursor_moved(Vec2::new(100.0, 100.0)), None);
        assert_eq!(
            ctrl.on_mouse_input_outcome(ElementState::Pressed, MouseButton::Left, false),
            MouseInputOutcome::None
        );
        assert_eq!(
            ctrl.on_cursor_moved(Vec2::new(102.0, 101.0)),
            Some(Vec2::new(2.0, 1.0))
        );
        assert_eq!(
            ctrl.on_mouse_input_outcome(ElementState::Released, MouseButton::Left, false),
            MouseInputOutcome::Click
        );

        assert!(!ctrl.on_mouse_input(ElementState::Pressed, MouseButton::Left, false));
        assert!(ctrl.on_mouse_input(ElementState::Released, MouseButton::Left, false));
    }

    #[test]
    fn drag_then_release_reports_drag_released_and_clears_state() {
        let mut ctrl = PointerController::default();
        ctrl.on_cursor_moved(Vec2::new(50.0, 50.0));
        assert_eq!(
            ctrl.on_mouse_input_outcome(ElementState::Pressed, MouseButton::Left, false),
            MouseInputOutcome::None
        );
        assert_eq!(
            ctrl.on_cursor_moved(Vec2::new(60.0, 50.0)),
            Some(Vec2::new(10.0, 0.0))
        );
        assert_eq!(
            ctrl.on_mouse_input_outcome(ElementState::Released, MouseButton::Left, false),
            MouseInputOutcome::DragReleased
        );
        assert_eq!(ctrl.on_cursor_moved(Vec2::new(65.0, 50.0)), None);
    }

    #[test]
    fn drag_released_over_ui_still_reports_drag_released_and_clears_state() {
        let mut ctrl = PointerController::default();
        ctrl.on_cursor_moved(Vec2::new(20.0, 20.0));
        assert_eq!(
            ctrl.on_mouse_input_outcome(ElementState::Pressed, MouseButton::Left, false),
            MouseInputOutcome::None
        );
        assert_eq!(
            ctrl.on_cursor_moved(Vec2::new(30.0, 25.0)),
            Some(Vec2::new(10.0, 5.0))
        );
        assert_eq!(
            ctrl.on_mouse_input_outcome(ElementState::Released, MouseButton::Left, true),
            MouseInputOutcome::DragReleased
        );
        assert_eq!(ctrl.on_cursor_moved(Vec2::new(40.0, 25.0)), None);
        assert_eq!(
            ctrl.on_mouse_input_outcome(ElementState::Released, MouseButton::Left, true),
            MouseInputOutcome::None
        );
    }

    #[test]
    fn right_click_returns_none_and_clears_state() {
        let mut ctrl = PointerController::default();
        ctrl.on_cursor_moved(Vec2::new(80.0, 80.0));
        assert_eq!(
            ctrl.on_mouse_input_outcome(ElementState::Pressed, MouseButton::Right, false),
            MouseInputOutcome::None
        );
        assert_eq!(
            ctrl.on_mouse_input_outcome(ElementState::Released, MouseButton::Right, false),
            MouseInputOutcome::None
        );
        assert_eq!(ctrl.on_cursor_moved(Vec2::new(90.0, 80.0)), None);
    }
}
