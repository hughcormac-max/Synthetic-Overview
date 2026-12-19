//! Shared monotone charcoal/slate/bone-white `egui` theme constants and Painter primitives.

use std::path::PathBuf;
use std::sync::Arc;

use egui::{
    Button, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect,
    RichText, Sense, Shadow, Stroke, Ui, Visuals,
};

pub const PANEL_BG: Color32 = Color32::from_rgba_premultiplied(12, 14, 18, 244);
pub const WIDGET_BG: Color32 = Color32::from_rgb(22, 26, 32);
pub const WIDGET_HOVER_BG: Color32 = Color32::from_rgb(36, 41, 49);
pub const WIDGET_ACTIVE_BG: Color32 = Color32::from_rgb(56, 62, 70);
pub const HAIRLINE: Color32 = Color32::from_rgb(74, 80, 88);
pub const BONE_WHITE: Color32 = Color32::from_rgb(235, 230, 217);
pub const DIM_SLATE: Color32 = Color32::from_rgb(152, 156, 162);
pub const CELL_DARK: Color32 = Color32::from_rgb(18, 22, 28);
pub const CELL_BRIGHT: Color32 = Color32::from_rgb(218, 213, 198);
pub const BAR_TRACK: Color32 = Color32::from_rgb(28, 32, 38);
pub const BAR_FILL: Color32 = Color32::from_rgb(196, 192, 180);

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

/// Standard monospace telemetry text (`11.5 px`).
pub fn mono_text(text: &str, color: Color32) -> RichText {
    RichText::new(text).font(FontId::monospace(11.5)).color(color)
}

/// Compact monospace label text (`10.0 px`).
pub fn mono_small(text: &str, color: Color32) -> RichText {
    RichText::new(text).font(FontId::monospace(10.0)).color(color)
}

/// Monotone square-cornered button with hairline border; returns `true` when clicked.
pub fn mono_button(ui: &mut Ui, label: &str, active: bool) -> bool {
    let fill = if active { WIDGET_ACTIVE_BG } else { WIDGET_BG };
    let stroke = Stroke::new(1.0, if active { BONE_WHITE } else { HAIRLINE });
    let btn = Button::new(mono_text(label, BONE_WHITE))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::ZERO);
    ui.add(btn).clicked()
}

/// Compact square-cornered chip toggle button; returns `true` when clicked.
pub fn mono_chip(ui: &mut Ui, label: &str, active: bool) -> bool {
    let fill = if active { WIDGET_ACTIVE_BG } else { WIDGET_BG };
    let color = if active { BONE_WHITE } else { DIM_SLATE };
    let stroke = Stroke::new(1.0, if active { BONE_WHITE } else { HAIRLINE });
    let btn = Button::new(mono_small(label, color))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::ZERO);
    ui.add(btn).clicked()
}

/// Uppercase dim-slate section header followed by a subtle hairline rule.
pub fn section_header(ui: &mut Ui, title: &str) {
    ui.label(mono_small(title, DIM_SLATE));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(40.0), 2.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, HAIRLINE));
}

/// Paints a normalized `0.0..=1.0` horizontal fill bar in monotone slate/bone tones.
pub fn draw_fill_bar(ui: &mut Ui, fraction: f32, width: f32, height: f32) {
    let frac = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.0 };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width.max(4.0), height.max(4.0)), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, BAR_TRACK);
    if frac > 0.0 {
        let filled = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.min.x + rect.width() * frac, rect.max.y),
        );
        painter.rect_filled(filled, CornerRadius::ZERO, BAR_FILL);
    }
    painter.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, HAIRLINE), egui::StrokeKind::Inside);
}

/// Paints a center-zero bipolar bar representing values in `-1.0..=+1.0`.
pub fn draw_bipolar_bar(ui: &mut Ui, value: f32, width: f32, height: f32) {
    let v = if value.is_finite() { value.clamp(-1.0, 1.0) } else { 0.0 };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width.max(8.0), height.max(4.0)), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, BAR_TRACK);
    let mid_x = rect.center().x;
    let half_w = rect.width() * 0.5;
    if v.abs() > 0.0 {
        let (x0, x1) = if v >= 0.0 { (mid_x, mid_x + half_w * v) } else { (mid_x + half_w * v, mid_x) };
        let filled = Rect::from_min_max(Pos2::new(x0, rect.min.y), Pos2::new(x1, rect.max.y));
        painter.rect_filled(filled, CornerRadius::ZERO, BAR_FILL);
    }
    painter.vline(mid_x, rect.y_range(), Stroke::new(1.0, BONE_WHITE));
    painter.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, HAIRLINE), egui::StrokeKind::Inside);
}

/// Paints a `0.0..=1.0` Schmitt-trigger divergence bar with vertical ticks at `0.35` and `0.65`.
pub fn draw_schmitt_bar(ui: &mut Ui, score: f32, width: f32, height: f32) {
    let s = if score.is_finite() { score.clamp(0.0, 1.0) } else { 0.0 };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width.max(8.0), height.max(6.0)), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, BAR_TRACK);
    if s > 0.0 {
        let filled = Rect::from_min_max(rect.min, Pos2::new(rect.min.x + rect.width() * s, rect.max.y));
        painter.rect_filled(filled, CornerRadius::ZERO, BAR_FILL);
    }
    for tick in [0.35_f32, 0.65_f32] {
        let x = rect.min.x + rect.width() * tick;
        painter.vline(x, rect.y_range(), Stroke::new(1.0, BONE_WHITE));
    }
    painter.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, HAIRLINE), egui::StrokeKind::Inside);
}

/// Paints a monotone sparkline with min/max/last/delta footer and interactive hover tooltip.
pub fn draw_sparkline(ui: &mut Ui, label: &str, values: &[f64], width: f32, height: f32) {
    let size = egui::vec2(width.max(48.0), height.max(20.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, CELL_DARK);
    painter.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, HAIRLINE), egui::StrokeKind::Inside);

    let finite: Vec<(usize, f64)> = values.iter().copied().enumerate().filter(|(_, v)| v.is_finite()).collect();
    if finite.is_empty() {
        ui.label(mono_small(&format!("{label}: NO DATA"), DIM_SLATE));
        return;
    }
    let (min_v, max_v) = finite.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &(_, v)| (lo.min(v), hi.max(v)));
    let span = (max_v - min_v).max(1.0e-12);
    let pad = 3.0;
    let plot = rect.shrink(pad);
    let denom = (values.len().saturating_sub(1)).max(1) as f32;
    let to_pos = |idx: usize, val: f64| {
        let x = plot.min.x + plot.width() * (idx as f32 / denom);
        let t = ((val - min_v) / span).clamp(0.0, 1.0) as f32;
        Pos2::new(x, plot.max.y - plot.height() * t)
    };
    let points: Vec<Pos2> = finite.iter().map(|&(i, v)| to_pos(i, v)).collect();
    if points.len() >= 2 {
        painter.add(egui::Shape::line(points, Stroke::new(1.25, BONE_WHITE)));
    } else if let Some(&pt) = points.first() {
        painter.circle_filled(pt, 2.0, BONE_WHITE);
    }

    if let Some(pos) = response.hover_pos() && values.len() > 1 {
        let t = ((pos.x - plot.min.x) / plot.width().max(1.0)).clamp(0.0, 1.0);
        let idx = ((t * denom).round() as usize).min(values.len() - 1);
        let val = values[idx];
        if val.is_finite() {
            let pt = to_pos(idx, val);
            painter.vline(pt.x, plot.y_range(), Stroke::new(1.0, HAIRLINE));
            painter.circle_filled(pt, 2.5, BONE_WHITE);
            response.on_hover_text(format!("{label} [{idx}] = {}", format_compact_metric(val)));
        }
    }

    let first = finite.first().map_or(0.0, |&(_, v)| v);
    let last = finite.last().map_or(0.0, |&(_, v)| v);
    let delta = last - first;
    let summary = format!(
        "{label}  MIN {}  MAX {}  LAST {}  D {}",
        format_compact_metric(min_v),
        format_compact_metric(max_v),
        format_compact_metric(last),
        format_compact_delta(delta),
    );
    ui.label(mono_small(&summary, DIM_SLATE));
}

/// Formats sparkline metrics compactly (`T`/`B`/`M`/`k` for large values, 3 decimals otherwise).
pub fn format_compact_metric(value: f64) -> String {
    if !value.is_finite() {
        return "--".to_owned();
    }
    let abs = value.abs();
    if abs >= 1.0e12 {
        format!("{:.2}T", value / 1.0e12)
    } else if abs >= 1.0e9 {
        format!("{:.2}B", value / 1.0e9)
    } else if abs >= 1.0e6 {
        format!("{:.2}M", value / 1.0e6)
    } else if abs >= 1.0e4 {
        format!("{:.1}k", value / 1.0e3)
    } else {
        format!("{value:.3}")
    }
}

fn format_compact_delta(delta: f64) -> String {
    if !delta.is_finite() {
        return "--".to_owned();
    }
    if delta == 0.0 {
        return "0".to_owned();
    }
    let sign = if delta > 0.0 { "+" } else { "-" };
    format!("{sign}{}", format_compact_metric(delta.abs()))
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
