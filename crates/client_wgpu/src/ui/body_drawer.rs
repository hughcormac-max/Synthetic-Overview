//! Lean collapsible left `BODIES` catalog drawer.

use egui::{Frame, Margin, Panel, ScrollArea, Stroke, Ui};
use sim_core::{AstroNodeId, BodyKind};

use crate::scene::SceneState;
use crate::ui::theme::{DIM_SLATE, HAIRLINE, PANEL_BG, mono_button, mono_small};

const BODY_DRAWER_WIDTH: f32 = 176.0;

/// Renders the collapsible left body-catalog panel and returns the clicked `AstroNodeId`.
pub fn draw_body_drawer(
    ui: &mut Ui,
    open: bool,
    focused_body: AstroNodeId,
    scene: &SceneState,
) -> Option<AstroNodeId> {
    if !open {
        return None;
    }
    let mut clicked = None;
    let frame = Frame::new()
        .fill(PANEL_BG)
        .stroke(Stroke::new(1.0, HAIRLINE))
        .inner_margin(Margin::symmetric(8, 6));

    Panel::left("body_catalog_panel")
        .resizable(false)
        .exact_size(BODY_DRAWER_WIDTH)
        .frame(frame)
        .show(ui, |ui| {
            ui.label(mono_small("SOLAR SYSTEM CATALOG", DIM_SLATE));
            ui.separator();
            ScrollArea::vertical().show(ui, |ui| {
                for body in &scene.bodies {
                    let focused = body.node.id == focused_body;
                    let label = format_body_row(body.node.name, body.node.kind, focused);
                    if mono_button(ui, &label, focused) {
                        clicked = Some(body.node.id);
                    }
                }
            });
        });

    clicked
}

fn format_body_row(name: &str, kind: BodyKind, focused: bool) -> String {
    let prefix = match kind {
        BodyKind::Star => "",
        BodyKind::Planet => " ",
        BodyKind::Moon => "   ",
    };
    let tag = match kind {
        BodyKind::Star => "STR",
        BodyKind::Planet => "PLN",
        BodyKind::Moon => "MON",
    };
    let marker = if focused { ">" } else { " " };
    format!("{marker}{prefix}{name:<10} {tag}")
}
