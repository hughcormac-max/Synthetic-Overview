use std::path::PathBuf;
use std::sync::Arc;

use egui::{
    Align2, Area, Button, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Id, Margin, Panel, RichText, ScrollArea, Shadow, Stroke, Ui, Visuals,
};
use sim_core::{AstroNodeId, BodyKind, SimClock, TelemetryLens};

use crate::lenses::LENS_BUTTONS;
use crate::org_panel::{ORG_PANEL_WIDTH, OrgPanelState, draw_org_panel};
use crate::picking::PickTarget;
use crate::radar_hud::{RadarHudView, draw_radar_reticle, format_radar_footer_line};
use crate::scene::SceneState;
use crate::scene_inspect::{TargetTelemetry, inspect_target};
use crate::time_fmt::{format_distance_km, format_sim_utc};

pub(crate) const PANEL_BG: Color32 = Color32::from_rgba_premultiplied(12, 14, 18, 228);
const WIDGET_BG: Color32 = Color32::from_rgb(22, 26, 32);
const WIDGET_HOVER_BG: Color32 = Color32::from_rgb(36, 41, 49);
const WIDGET_ACTIVE_BG: Color32 = Color32::from_rgb(56, 62, 70);
pub(crate) const HAIRLINE: Color32 = Color32::from_rgb(74, 80, 88);
pub(crate) const BONE_WHITE: Color32 = Color32::from_rgb(235, 230, 217);
pub(crate) const DIM_SLATE: Color32 = Color32::from_rgb(152, 156, 162);

/// Time-dilation presets spanning `1 ms/s .. 1 d/s`.
const TIME_PRESETS: [(&str, f64); 6] = [
    ("1ms/s", 0.001),
    ("1s/s", 1.0),
    ("1m/s", 60.0),
    ("1h/s", 3_600.0),
    ("6h/s", 21_600.0),
    ("1d/s", 86_400.0),
];

/// State for the strictly monotone `egui-wgpu` telemetry overlay.
#[derive(Debug, Clone)]
pub struct HudState {
    pub lens: TelemetryLens,
    pub show_corridors: bool,
    pub show_chokepoints: bool,
    pub focused_body: AstroNodeId,
    pub hovered: Option<PickTarget>,
    pub selected: Option<PickTarget>,
    pub body_list_open: bool,
    pub org_panel: OrgPanelState,
}

/// User actions emitted by the HUD for `ClientApp` to apply cleanly.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct HudActions {
    pub toggle_pause: bool,
    pub set_time_scale: Option<f64>,
    pub set_lens: Option<TelemetryLens>,
    pub toggle_corridors: bool,
    pub toggle_chokepoints: bool,
    pub focus_body: Option<AstroNodeId>,
    pub toggle_radar: bool,
    pub align_north: bool,
}

impl HudState {
    pub fn new(focused_body: AstroNodeId) -> Self {
        Self {
            lens: TelemetryLens::BoneWhite,
            show_corridors: true,
            show_chokepoints: true,
            focused_body,
            hovered: None,
            selected: None,
            body_list_open: true,
            org_panel: OrgPanelState::default(),
        }
    }

    /// Toggles the read-only `Organisation / GovernanceStructure` inspector panel (`ORG` / `KeyO`).
    pub fn toggle_org_panel(&mut self) {
        self.org_panel.toggle();
    }

    /// Toggles Layer 2 corridor dot-chains and chokepoint/stalled-cargo icon overlays.
    pub fn apply_overlay_toggles(&mut self, toggle_corridors: bool, toggle_chokepoints: bool) {
        if toggle_corridors {
            self.show_corridors = !self.show_corridors;
        }
        if toggle_chokepoints {
            self.show_chokepoints = !self.show_chokepoints;
        }
    }

    /// Applies strictly monotone dark charcoal/slate/bone-white telemetry styling to `egui`.
    pub fn configure_style(ctx: &egui::Context) {
        let mut visuals = Visuals::dark();
        visuals.override_text_color = Some(BONE_WHITE);
        visuals.panel_fill = PANEL_BG;
        visuals.window_fill = PANEL_BG;
        visuals.window_stroke = Stroke::new(1.0, HAIRLINE);
        visuals.window_corner_radius = CornerRadius::ZERO;
        visuals.window_shadow = Shadow::NONE;
        visuals.popup_shadow = Shadow::NONE;
        visuals.selection.bg_fill = WIDGET_ACTIVE_BG;
        visuals.selection.stroke = Stroke::new(1.0, BONE_WHITE);

        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.corner_radius = CornerRadius::ZERO;
            widget.bg_stroke = Stroke::new(1.0, HAIRLINE);
            widget.fg_stroke = Stroke::new(1.0, BONE_WHITE);
        }
        visuals.widgets.noninteractive.bg_fill = PANEL_BG;
        visuals.widgets.inactive.bg_fill = WIDGET_BG;
        visuals.widgets.hovered.bg_fill = WIDGET_HOVER_BG;
        visuals.widgets.active.bg_fill = WIDGET_ACTIVE_BG;
        visuals.widgets.open.bg_fill = WIDGET_ACTIVE_BG;

        ctx.set_visuals(visuals);
        configure_system_fonts(ctx);
    }

    /// Renders the top telemetry bar, collapsible left body catalog, and bottom-right inspector.
    #[cfg(test)]
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        clock: SimClock,
        camera_dist_km: f64,
        scene: &SceneState,
    ) -> HudActions {
        self.draw_with_radar(ui, clock, camera_dist_km, scene, None)
    }

    /// Renders the HUD and, when `radar` is engaged, the monotone AEQD reticle and footer line.
    pub fn draw_with_radar(
        &mut self,
        ui: &mut Ui,
        clock: SimClock,
        camera_dist_km: f64,
        scene: &SceneState,
        radar: Option<&RadarHudView<'_>>,
    ) -> HudActions {
        let mut actions = HudActions::default();
        if let Some(rv) = radar
            && rv.radar.is_engaged()
        {
            draw_radar_reticle(ui.ctx(), rv);
        }
        self.draw_top_bar(ui, clock, radar, &mut actions);
        if self.body_list_open {
            self.draw_body_list(ui, scene, &mut actions);
        }
        draw_org_panel(&mut self.org_panel, ui, self.selected, scene);
        self.draw_inspector(ui, camera_dist_km, scene, radar);
        actions
    }

    fn draw_top_bar(
        &mut self,
        ui: &mut Ui,
        clock: SimClock,
        radar: Option<&RadarHudView<'_>>,
        actions: &mut HudActions,
    ) {
        let frame = Frame::new().fill(PANEL_BG).stroke(Stroke::new(1.0, HAIRLINE)).inner_margin(Margin::symmetric(8, 4));
        Panel::top("telemetry_top_bar").resizable(false).frame(frame).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let toggle_lbl = if self.body_list_open { "[-] BODIES" } else { "[+] BODIES" };
                if mono_button(ui, toggle_lbl, self.body_list_open) {
                    self.body_list_open = !self.body_list_open;
                }
                ui.separator();
                ui.label(mono_text(&format_sim_utc(clock.sim_time_sec), BONE_WHITE));
                if mono_button(ui, if clock.paused { "PAUSED" } else { "LIVE" }, clock.paused) {
                    actions.toggle_pause = true;
                }
                ui.separator();
                for (label, scale) in TIME_PRESETS {
                    let active = (clock.time_scale - scale).abs() <= scale * 1.0e-6;
                    if mono_button(ui, label, active) {
                        actions.set_time_scale = Some(scale);
                    }
                }
                ui.separator();
                for (label, lens) in LENS_BUTTONS {
                    if mono_button(ui, label, self.lens == lens) {
                        actions.set_lens = Some(lens);
                    }
                }
                ui.separator();
                if mono_button(ui, "CORR", self.show_corridors) {
                    actions.toggle_corridors = true;
                }
                if mono_button(ui, "CHOKE", self.show_chokepoints) {
                    actions.toggle_chokepoints = true;
                }
                if mono_button(ui, "ORG", self.org_panel.open) {
                    self.toggle_org_panel();
                }
                let radar_active = radar.is_some_and(|r| r.radar.active);
                ui.separator();
                if mono_button(ui, "RADAR", radar_active) {
                    actions.toggle_radar = true;
                }
                if radar_active && mono_button(ui, "NORTH", false) {
                    actions.align_north = true;
                }
            });
        });
    }

    fn draw_body_list(&self, ui: &mut Ui, scene: &SceneState, actions: &mut HudActions) {
        let frame = Frame::new().fill(PANEL_BG).stroke(Stroke::new(1.0, HAIRLINE)).inner_margin(Margin::symmetric(8, 6));
        Panel::left("body_catalog_panel").resizable(false).exact_size(188.0).frame(frame).show(ui, |ui| {
                ui.label(mono_text("SOLAR SYSTEM CATALOG", DIM_SLATE));
                ui.separator();
                ScrollArea::vertical().show(ui, |ui| {
                    for body in &scene.bodies {
                        let focused = body.node.id == self.focused_body;
                        let prefix = match body.node.kind {
                            BodyKind::Star => "",
                            BodyKind::Planet => " ",
                            BodyKind::Moon => "   ",
                        };
                        let marker = if focused { ">" } else { " " };
                        let tag = match body.node.kind {
                            BodyKind::Star => "STR",
                            BodyKind::Planet => "PLN",
                            BodyKind::Moon => "MON",
                        };
                        let label = format!("{marker}{prefix}{:<10} {tag}", body.node.name);
                        if mono_button(ui, &label, focused) {
                            actions.focus_body = Some(body.node.id);
                        }
                    }
                });
            });
    }

    fn draw_inspector(
        &self,
        ui: &Ui,
        camera_dist_km: f64,
        scene: &SceneState,
        radar: Option<&RadarHudView<'_>>,
    ) {
        let selected_info = self.selected.and_then(|t| inspect_target(scene, t));
        let hovered_info = self
            .hovered
            .filter(|h| Some(*h) != self.selected)
            .and_then(|t| inspect_target(scene, t));

        let focus_name = scene
            .index_of(self.focused_body)
            .map_or("UNKNOWN", |idx| scene.bodies[idx].node.name);

        let avail = ui.available_rect_before_wrap();
        let max_width = (avail.width() - 24.0).clamp(220.0, 320.0);
        let min_width = 260.0_f32.min(max_width);
        let max_scroll_h = (avail.height() - 92.0).max(80.0);
        let line_count = selected_info.as_ref().map_or(0, |s| s.lines.len() + 2)
            + hovered_info.as_ref().map_or(0, |h| h.lines.len() + 3)
            + usize::from(selected_info.is_none() && hovered_info.is_none()) * 2;
        let use_scroll = (line_count as f32) * 16.5 > max_scroll_h;

        let frame = Frame::new().fill(PANEL_BG).stroke(Stroke::new(1.0, HAIRLINE)).inner_margin(Margin::symmetric(10, 8));
        let right_offset = if self.org_panel.open { -(ORG_PANEL_WIDTH + 20.0) } else { -12.0 };
        Area::new(Id::unique("telemetry_inspector"))
            .anchor(Align2::RIGHT_BOTTOM, [right_offset, -12.0])
            .constrain(true)
            .show(ui.ctx(), |ui| {
                frame.show(ui, |ui| {
                    ui.set_min_width(min_width);
                    ui.set_max_width(max_width);

                    let draw_body = |ui: &mut Ui| {
                        if let Some(sel) = &selected_info {
                            draw_telemetry_block(ui, "SELECTED", sel);
                        }
                        if let Some(hov) = &hovered_info {
                            if selected_info.is_some() {
                                ui.separator();
                            }
                            draw_telemetry_block(ui, "HOVERED", hov);
                        }
                        if selected_info.is_none() && hovered_info.is_none() {
                            ui.label(mono_text("TELEMETRY INSPECTOR", DIM_SLATE));
                            ui.label(mono_text("HOVER OR CLICK TARGET", BONE_WHITE));
                        }
                    };

                    if use_scroll {
                        ScrollArea::vertical()
                            .id_salt("telemetry_inspector_scroll")
                            .max_height(max_scroll_h)
                            .auto_shrink([false, true])
                            .show(ui, draw_body);
                    } else {
                        draw_body(ui);
                    }

                    ui.separator();
                    let cam_line = format!(
                        "FOCUS {} // RNG {}",
                        focus_name.to_uppercase(),
                        format_distance_km(camera_dist_km)
                    );
                    ui.label(mono_text(&cam_line, DIM_SLATE));
                    if let Some(rv) = radar
                        && rv.radar.is_engaged()
                    {
                        ui.label(mono_text(&format_radar_footer_line(rv), DIM_SLATE));
                    }
                });
            });
    }
}

fn draw_telemetry_block(ui: &mut Ui, header: &str, info: &TargetTelemetry) {
    ui.label(mono_text(
        &format!("{header} // {}", info.subtitle),
        DIM_SLATE,
    ));
    ui.label(mono_text(&info.title, BONE_WHITE));
    for line in &info.lines {
        ui.label(mono_text(line, BONE_WHITE));
    }
}

pub(crate) fn mono_text(text: &str, color: Color32) -> RichText {
    RichText::new(text).font(FontId::monospace(11.5)).color(color)
}

pub(crate) fn mono_button(ui: &mut Ui, label: &str, active: bool) -> bool {
    let fill = if active { WIDGET_ACTIVE_BG } else { WIDGET_BG };
    let stroke = Stroke::new(1.0, if active { BONE_WHITE } else { HAIRLINE });
    let btn = Button::new(mono_text(label, BONE_WHITE))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::ZERO);
    ui.add(btn).clicked()
}

fn configure_system_fonts(ctx: &egui::Context) {
    let win_dir = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let fonts_dir = win_dir.join("Fonts");
    for name in ["CascadiaMono.ttf", "consola.ttf", "lucon.ttf"] {
        let path = fonts_dir.join(name);
        if let Ok(bytes) = std::fs::read(&path) {
            let mut defs = FontDefinitions::default();
            defs.font_data.insert("telemetry_mono".to_owned(), Arc::new(FontData::from_owned(bytes)));
            for family in [FontFamily::Monospace, FontFamily::Proportional] {
                defs.families.entry(family).or_default().insert(0, "telemetry_mono".to_owned());
            }
            ctx.set_fonts(defs);
            log::info!("Loaded HUD telemetry font from {}", path.display());
            return;
        }
    }
    log::warn!("No Windows monospace system font found under {}", fonts_dir.display());
}
