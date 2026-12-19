//! Translates declarative `RawInputEvent`s into BOTH logical-point `egui::Event`s
//! and physical-pixel `ClientApp` pointer/keyboard dispatch calls.

use client_wgpu::ClientApp;
use glam::Vec2;
use winit::event::{ElementState, MouseButton, MouseScrollDelta};
use winit::keyboard::KeyCode;

use crate::scenario::{ProbeMouseButton, RawInputEvent};

/// Single expanded per-frame input bundle applied identically to `egui` and `ClientApp`.
#[derive(Debug, Clone)]
pub struct ExpandedInputFrame {
    pub egui_events: Vec<egui::Event>,
    pub cursor_px: Option<Vec2>,
    pub mouse_buttons: Vec<(MouseButton, ElementState)>,
    pub wheel_delta_y: Option<f32>,
    pub keys_pressed: Vec<KeyCode>,
    pub dt_sec: f64,
}

impl Default for ExpandedInputFrame {
    fn default() -> Self {
        Self {
            egui_events: Vec::new(),
            cursor_px: None,
            mouse_buttons: Vec::new(),
            wheel_delta_y: None,
            keys_pressed: Vec::new(),
            dt_sec: 1.0 / 60.0,
        }
    }
}

/// Expands a list of high-level scripted events (including `Click`/`Drag` sugar) into frame steps.
pub fn expand_input_events(
    events: &[RawInputEvent],
    pixels_per_point: f32,
) -> Result<Vec<ExpandedInputFrame>, String> {
    let ppp = pixels_per_point.max(0.1);
    let mut frames = Vec::new();
    for ev in events {
        expand_single_event(ev, ppp, &mut frames)?;
    }
    Ok(frames)
}

fn expand_single_event(
    ev: &RawInputEvent,
    ppp: f32,
    frames: &mut Vec<ExpandedInputFrame>,
) -> Result<(), String> {
    match ev {
        RawInputEvent::PointerMove { x, y } => {
            let px = Vec2::new(*x, *y);
            frames.push(ExpandedInputFrame {
                egui_events: vec![egui::Event::PointerMoved(to_egui_pos(px, ppp))],
                cursor_px: Some(px),
                ..Default::default()
            });
        }
        RawInputEvent::PointerButton { x, y, button, pressed } => {
            push_pointer_button(frames, Vec2::new(*x, *y), *button, *pressed, ppp, true);
        }
        RawInputEvent::Click { x, y, button } => {
            let px = Vec2::new(*x, *y);
            frames.push(ExpandedInputFrame {
                egui_events: vec![egui::Event::PointerMoved(to_egui_pos(px, ppp))],
                cursor_px: Some(px),
                ..Default::default()
            });
            push_pointer_button(frames, px, *button, true, ppp, false);
            push_pointer_button(frames, px, *button, false, ppp, false);
        }
        RawInputEvent::Drag { from_x, from_y, to_x, to_y, steps, button } => {
            push_drag_frames(
                frames,
                Vec2::new(*from_x, *from_y),
                Vec2::new(*to_x, *to_y),
                *steps,
                *button,
                ppp,
            );
        }
        RawInputEvent::Wheel { x, y, delta_y } => {
            let px = Vec2::new(*x, *y);
            frames.push(ExpandedInputFrame {
                egui_events: vec![
                    egui::Event::PointerMoved(to_egui_pos(px, ppp)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Line,
                        delta: egui::Vec2::new(0.0, *delta_y),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                cursor_px: Some(px),
                wheel_delta_y: Some(*delta_y),
                ..Default::default()
            });
        }
        RawInputEvent::Key { code, pressed } => {
            let (ek, wk) = map_key(code)?;
            frames.push(ExpandedInputFrame {
                egui_events: vec![egui::Event::Key {
                    key: ek,
                    physical_key: Some(ek),
                    pressed: *pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                keys_pressed: if *pressed { vec![wk] } else { Vec::new() },
                ..Default::default()
            });
        }
        RawInputEvent::Text(text) => {
            frames.push(ExpandedInputFrame {
                egui_events: vec![egui::Event::Text(text.clone())],
                ..Default::default()
            });
        }
        RawInputEvent::WaitFrames { count, dt_sec } => {
            for _ in 0..(*count).max(1) {
                frames.push(ExpandedInputFrame {
                    dt_sec: *dt_sec,
                    ..Default::default()
                });
            }
        }
    }
    Ok(())
}

fn push_pointer_button(
    frames: &mut Vec<ExpandedInputFrame>,
    px: Vec2,
    button: ProbeMouseButton,
    pressed: bool,
    ppp: f32,
    include_move: bool,
) {
    let (eb, wb) = map_button(button);
    let pos = to_egui_pos(px, ppp);
    let mut egui_events = Vec::with_capacity(2);
    if include_move {
        egui_events.push(egui::Event::PointerMoved(pos));
    }
    egui_events.push(egui::Event::PointerButton {
        pos,
        button: eb,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
    frames.push(ExpandedInputFrame {
        egui_events,
        cursor_px: Some(px),
        mouse_buttons: vec![(
            wb,
            if pressed {
                ElementState::Pressed
            } else {
                ElementState::Released
            },
        )],
        ..Default::default()
    });
}

fn push_drag_frames(
    frames: &mut Vec<ExpandedInputFrame>,
    from: Vec2,
    to: Vec2,
    steps: u32,
    button: ProbeMouseButton,
    ppp: f32,
) {
    let n = steps.max(2);
    frames.push(ExpandedInputFrame {
        egui_events: vec![egui::Event::PointerMoved(to_egui_pos(from, ppp))],
        cursor_px: Some(from),
        ..Default::default()
    });
    push_pointer_button(frames, from, button, true, ppp, false);
    for i in 1..=n {
        let px = from.lerp(to, i as f32 / n as f32);
        frames.push(ExpandedInputFrame {
            egui_events: vec![egui::Event::PointerMoved(to_egui_pos(px, ppp))],
            cursor_px: Some(px),
            ..Default::default()
        });
    }
    push_pointer_button(frames, to, button, false, ppp, false);
}

/// Applies the `ClientApp` side of an expanded input frame, honoring `egui` capture flags.
pub fn dispatch_to_app(
    app: &mut ClientApp,
    frame: &ExpandedInputFrame,
    viewport_px: Vec2,
    egui_wants_pointer: bool,
    egui_wants_keyboard: bool,
) {
    if !egui_wants_keyboard {
        for &code in &frame.keys_pressed {
            app.handle_key_code(code);
        }
    }
    if let Some(pos_px) = frame.cursor_px {
        app.dispatch_cursor_moved(pos_px, viewport_px);
    }
    for &(button, state) in &frame.mouse_buttons {
        app.dispatch_mouse_input(state, button, egui_wants_pointer, viewport_px);
    }
    if let Some(delta_y) = frame.wheel_delta_y {
        app.dispatch_mouse_wheel(
            MouseScrollDelta::LineDelta(0.0, delta_y),
            egui_wants_pointer,
        );
    }
}

fn to_egui_pos(px: Vec2, pixels_per_point: f32) -> egui::Pos2 {
    egui::Pos2::new(px.x / pixels_per_point, px.y / pixels_per_point)
}

fn map_button(button: ProbeMouseButton) -> (egui::PointerButton, MouseButton) {
    match button {
        ProbeMouseButton::Left => (egui::PointerButton::Primary, MouseButton::Left),
        ProbeMouseButton::Right => (egui::PointerButton::Secondary, MouseButton::Right),
    }
}

/// Maps key-code strings (matching `winit::keyboard::KeyCode`) to `(egui::Key, KeyCode)`.
pub fn map_key(code: &str) -> Result<(egui::Key, KeyCode), String> {
    let pair = match code {
        "Space" => (egui::Key::Space, KeyCode::Space),
        "Escape" => (egui::Key::Escape, KeyCode::Escape),
        "Tab" => (egui::Key::Tab, KeyCode::Tab),
        "Enter" => (egui::Key::Enter, KeyCode::Enter),
        "Backspace" => (egui::Key::Backspace, KeyCode::Backspace),
        "ArrowUp" => (egui::Key::ArrowUp, KeyCode::ArrowUp),
        "ArrowDown" => (egui::Key::ArrowDown, KeyCode::ArrowDown),
        "ArrowLeft" => (egui::Key::ArrowLeft, KeyCode::ArrowLeft),
        "ArrowRight" => (egui::Key::ArrowRight, KeyCode::ArrowRight),
        "KeyC" | "C" => (egui::Key::C, KeyCode::KeyC),
        "KeyE" | "E" => (egui::Key::E, KeyCode::KeyE),
        "KeyK" | "K" => (egui::Key::K, KeyCode::KeyK),
        "KeyL" | "L" => (egui::Key::L, KeyCode::KeyL),
        "KeyM" | "M" => (egui::Key::M, KeyCode::KeyM),
        "KeyN" | "N" => (egui::Key::N, KeyCode::KeyN),
        "KeyO" | "O" => (egui::Key::O, KeyCode::KeyO),
        "KeyR" | "R" => (egui::Key::R, KeyCode::KeyR),
        "KeyT" | "T" => (egui::Key::T, KeyCode::KeyT),
        "KeyU" | "U" => (egui::Key::U, KeyCode::KeyU),
        "KeyW" | "W" => (egui::Key::W, KeyCode::KeyW),
        other => return Err(format!("unsupported key code '{other}'")),
    };
    Ok(pair)
}
