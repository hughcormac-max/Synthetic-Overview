//! On-demand 45-pair `CohortGrid` heatmap matrix window (`M01..M45`).

use egui::{Align2, Color32, ComboBox, CornerRadius, FontId, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui};
use sim_core::CohortAxis;

use crate::telemetry_detail::{CohortGridSnapshot, MatrixTarget};
use crate::ui::theme::{BONE_WHITE, CELL_BRIGHT, CELL_DARK, DIM_SLATE, HAIRLINE, mono_chip, mono_small, section_header};
use crate::ui::types::{cohort_axis_bucket_labels, cohort_axis_name, cohort_axis_short_tag, pair_matrix_number};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MatrixScope { #[default] Node, Org }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MatrixNorm { #[default] Global, Row, Col }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MatrixMode { #[default] Count, Percent, DeltaPrev, DeltaPin }

/// Diagnostic preset chips mapped directly to canonical unordered pair indices.
pub const MATRIX_PRESETS: [(&str, CohortAxis, CohortAxis); 6] = [
    ("M01 Emp x Sec", CohortAxis::EmploymentStatus, CohortAxis::Sector),
    ("M13 Sec x Att", CohortAxis::Sector, CohortAxis::CivicAttitude),
    ("M18 Qual x Edu", CohortAxis::Qualification, CohortAxis::Education),
    ("M31 Wlt x Att", CohortAxis::Wealth, CohortAxis::CivicAttitude),
    ("M38 Leg x Att", CohortAxis::LegalStatus, CohortAxis::CivicAttitude),
    ("M45 Leg x Int", CohortAxis::LegalStatus, CohortAxis::CulturalIntegration),
];

/// Persistent client-side state for the MATRIX telemetry window (zero ECS mutation).
#[derive(Debug, Clone)]
pub struct MatrixWindowState {
    pub scope: MatrixScope,
    pub axis_x: CohortAxis,
    pub axis_y: CohortAxis,
    pub norm: MatrixNorm,
    pub mode: MatrixMode,
    pub prev_grid: Option<CohortGridSnapshot>,
    pub pinned_grid: Option<CohortGridSnapshot>,
    curr_grid: Option<CohortGridSnapshot>,
    last_target: Option<MatrixTarget>,
    last_epoch: u64,
}

impl Default for MatrixWindowState {
    fn default() -> Self {
        Self {
            scope: MatrixScope::Node, axis_x: CohortAxis::Sector, axis_y: CohortAxis::EmploymentStatus,
            norm: MatrixNorm::Global, mode: MatrixMode::Count, prev_grid: None, pinned_grid: None,
            curr_grid: None, last_target: None, last_epoch: 0,
        }
    }
}

impl MatrixWindowState {
    /// Saves the prior snapshot into `prev_grid` when `epoch` advances for the same target; clears on target change.
    pub fn observe_snapshot(&mut self, snap: &CohortGridSnapshot, epoch: u64) {
        if self.last_target != Some(snap.target) {
            self.prev_grid = None;
            self.curr_grid = Some(snap.clone());
            self.last_target = Some(snap.target);
            self.last_epoch = epoch;
        } else if epoch > self.last_epoch {
            self.prev_grid = self.curr_grid.take();
            self.curr_grid = Some(snap.clone());
            self.last_epoch = epoch;
        } else if self.curr_grid.is_none() {
            self.curr_grid = Some(snap.clone());
        }
    }

    fn set_axis(&mut self, is_x: bool, next: CohortAxis) {
        if is_x {
            if next == self.axis_y { self.axis_y = self.axis_x; }
            self.axis_x = next;
        } else {
            if next == self.axis_x { self.axis_x = self.axis_y; }
            self.axis_y = next;
        }
    }
}

/// Computes normalized cell share in `0.0..=1.0` under the selected denominator.
pub fn matrix_cell_ratio(count: u64, row_total: u64, col_total: u64, global_total: u64, norm: MatrixNorm) -> f64 {
    let denom = match norm { MatrixNorm::Global => global_total, MatrixNorm::Row => row_total, MatrixNorm::Col => col_total };
    if denom == 0 { 0.0 } else { (count as f64 / denom as f64).clamp(0.0, 1.0) }
}

/// Computes signed headcount delta against an optional baseline cell count.
pub const fn matrix_cell_delta(current: u64, baseline: Option<u64>) -> i128 {
    match baseline { Some(base) => (current as i128) - (base as i128), None => 0 }
}

/// Formats a non-negative cell count compactly (`1.2B`, `3.4M`, `12k`, `420`).
pub fn format_cell_compact(value: u64) -> String {
    if value >= 1_000_000_000 { format!("{:.1}B", value as f64 / 1.0e9) }
    else if value >= 1_000_000 { format!("{:.1}M", value as f64 / 1.0e6) }
    else if value >= 1_000 { format!("{:.0}k", value as f64 / 1.0e3) }
    else { value.to_string() }
}

/// Formats a signed cell delta compactly (`+2k`, `-45`, `0`).
pub fn format_delta_compact(delta: i128) -> String {
    if delta == 0 { return "0".to_owned(); }
    let sign = if delta > 0 { "+" } else { "-" };
    format!("{sign}{}", format_cell_compact(delta.unsigned_abs() as u64))
}

/// Draws the interactive `CohortGrid` pair-matrix heatmap window.
pub fn draw_matrix_window(ui: &mut Ui, state: &mut MatrixWindowState, snapshot: Option<&CohortGridSnapshot>, epoch: u64) {
    if let Some(snap) = snapshot { state.observe_snapshot(snap, epoch); }
    draw_controls(ui, state, snapshot);
    let Some(snap) = snapshot else {
        ui.label(mono_small("NO COHORT MATRIX SNAPSHOT AVAILABLE", DIM_SLATE));
        return;
    };
    section_header(ui, &format!("{}  |  POP {}", snap.label, format_cell_compact(snap.total_headcount)));
    let prev = state.prev_grid.as_ref().filter(|g| g.target == snap.target);
    let pin = state.pinned_grid.as_ref().filter(|g| g.target == snap.target);
    if state.mode == MatrixMode::DeltaPrev && prev.is_none() {
        ui.label(mono_small("D-PREV: WAITING FOR NEXT DAILY EPOCH ADVANCE", DIM_SLATE));
    } else if state.mode == MatrixMode::DeltaPin && pin.is_none() {
        ui.label(mono_small("D-PIN: CLICK [PIN BASELINE] ON THIS TARGET", DIM_SLATE));
    }
    ScrollArea::both().show(ui, |ui| draw_heatmap(ui, state, snap, prev, pin));
}

fn draw_controls(ui: &mut Ui, state: &mut MatrixWindowState, snapshot: Option<&CohortGridSnapshot>) {
    ui.horizontal_wrapped(|ui| {
        if mono_chip(ui, "NODE", state.scope == MatrixScope::Node) { state.scope = MatrixScope::Node; }
        if mono_chip(ui, "ORG", state.scope == MatrixScope::Org) { state.scope = MatrixScope::Org; }
        ui.separator();
        for (lbl, n) in [("GLOBAL", MatrixNorm::Global), ("ROW", MatrixNorm::Row), ("COL", MatrixNorm::Col)] {
            if mono_chip(ui, lbl, state.norm == n) { state.norm = n; }
        }
        ui.separator();
        for (lbl, m) in [("COUNT", MatrixMode::Count), ("%", MatrixMode::Percent), ("D-PREV", MatrixMode::DeltaPrev), ("D-PIN", MatrixMode::DeltaPin)] {
            if mono_chip(ui, lbl, state.mode == m) { state.mode = m; }
        }
    });
    draw_axis_and_pin_bar(ui, state, snapshot);
    ui.horizontal_wrapped(|ui| {
        for &(label, ay, ax) in &MATRIX_PRESETS {
            let active = (state.axis_y == ay && state.axis_x == ax) || (state.axis_y == ax && state.axis_x == ay);
            if mono_chip(ui, label, active) { state.axis_y = ay; state.axis_x = ax; }
        }
    });
}

fn draw_axis_and_pin_bar(ui: &mut Ui, state: &mut MatrixWindowState, snapshot: Option<&CohortGridSnapshot>) {
    ui.horizontal_wrapped(|ui| {
        for (salt, prefix, is_x) in [("mtx_axis_y", "Y", false), ("mtx_axis_x", "X", true)] {
            let current = if is_x { state.axis_x } else { state.axis_y };
            let mut chosen = current;
            ComboBox::from_id_salt(salt)
                .selected_text(format!("{prefix}:{}", cohort_axis_short_tag(current)))
                .show_ui(ui, |ui| {
                    for axis in CohortAxis::ALL { ui.selectable_value(&mut chosen, axis, cohort_axis_name(axis)); }
                });
            if chosen != current { state.set_axis(is_x, chosen); }
        }
        let badge = pair_matrix_number(state.axis_x, state.axis_y).map_or_else(|| "M--".to_owned(), |n| format!("M{n:02}"));
        ui.label(mono_small(&badge, BONE_WHITE));
        ui.separator();
        if let Some(snap) = snapshot && mono_chip(ui, "PIN BASELINE", state.pinned_grid.is_some()) {
            state.pinned_grid = Some(snap.clone());
        }
        if state.pinned_grid.is_some() && mono_chip(ui, "CLEAR PIN", false) { state.pinned_grid = None; }
    });
}

struct GridLayout { origin: Pos2, label_w: f32, cell_w: f32, cell_h: f32, tot_w: f32, rows: usize, cols: usize }

impl GridLayout {
    fn cell_rect(&self, row: usize, col: usize) -> Rect {
        Rect::from_min_size(Pos2::new(self.origin.x + self.label_w + col as f32 * self.cell_w, self.origin.y + (row + 1) as f32 * self.cell_h), egui::vec2(self.cell_w, self.cell_h))
    }
    fn col_hdr(&self, col: usize) -> Rect {
        Rect::from_min_size(Pos2::new(self.origin.x + self.label_w + col as f32 * self.cell_w, self.origin.y), egui::vec2(self.cell_w, self.cell_h))
    }
    fn row_hdr(&self, row: usize) -> Rect {
        Rect::from_min_size(Pos2::new(self.origin.x, self.origin.y + (row + 1) as f32 * self.cell_h), egui::vec2(self.label_w - 4.0, self.cell_h))
    }
    fn sum_rect(&self, row: usize) -> Rect {
        Rect::from_min_size(Pos2::new(self.origin.x + self.label_w + self.cols as f32 * self.cell_w, self.origin.y + (row + 1) as f32 * self.cell_h), egui::vec2(self.tot_w, self.cell_h))
    }
    fn col_sum_rect(&self, col: usize) -> Rect {
        Rect::from_min_size(Pos2::new(self.origin.x + self.label_w + col as f32 * self.cell_w, self.origin.y + (self.rows + 1) as f32 * self.cell_h), egui::vec2(self.cell_w, self.cell_h))
    }
}

fn draw_heatmap(
    ui: &mut Ui, state: &MatrixWindowState, snap: &CohortGridSnapshot,
    prev: Option<&CohortGridSnapshot>, pin: Option<&CohortGridSnapshot>,
) {
    let (ax_x, ax_y) = (state.axis_x, state.axis_y);
    let (row_labels, col_labels) = (cohort_axis_bucket_labels(ax_y), cohort_axis_bucket_labels(ax_x));
    let (row_m, col_m) = (snap.marginal(ax_y), snap.marginal(ax_x));
    let (rows, cols) = (row_labels.len(), col_labels.len());
    let (label_w, cell_w, cell_h, tot_w) = (74.0_f32, 55.0_f32, 24.0_f32, 48.0_f32);
    let (origin_rect, _) = ui.allocate_exact_size(egui::vec2(label_w + cols as f32 * cell_w + tot_w, (rows + 2) as f32 * cell_h), Sense::hover());
    let g = GridLayout { origin: origin_rect.min, label_w, cell_w, cell_h, tot_w, rows, cols };
    let painter = ui.painter().clone();
    let baseline = match state.mode { MatrixMode::DeltaPrev => prev, MatrixMode::DeltaPin => pin, _ => None };
    let max_abs_delta = compute_max_abs_delta(snap, baseline, ax_y, ax_x, rows, cols);

    for (c, &name) in col_labels.iter().enumerate() {
        painter.text(g.col_hdr(c).center(), Align2::CENTER_CENTER, short_label(name, 8), FontId::monospace(9.5), DIM_SLATE);
    }
    painter.text(g.sum_rect(0).translate(egui::vec2(0.0, -cell_h)).center(), Align2::CENTER_CENTER, "SUM", FontId::monospace(9.5), BONE_WHITE);
    for (ry, &rname) in row_labels.iter().enumerate() {
        painter.text(g.row_hdr(ry).right_center(), Align2::RIGHT_CENTER, short_label(rname, 10), FontId::monospace(9.5), DIM_SLATE);
        for (cx, &cname) in col_labels.iter().enumerate() {
            let val = snap.pair_cell(ax_y, ry, ax_x, cx);
            let ctx = CellDrawCtx { val, row_t: row_m[ry], col_t: col_m[cx], glob_t: snap.total_headcount, prev_v: prev.map(|p| p.pair_cell(ax_y, ry, ax_x, cx)), pin_v: pin.map(|p| p.pair_cell(ax_y, ry, ax_x, cx)), max_abs_delta, rname, cname };
            paint_cell(ui, g.cell_rect(ry, cx), state, &ctx);
        }
        painter.text(g.sum_rect(ry).center(), Align2::CENTER_CENTER, format_cell_compact(row_m[ry]), FontId::monospace(9.5), DIM_SLATE);
    }
    painter.text(Pos2::new(g.origin.x + label_w - 4.0, g.origin.y + (rows + 1) as f32 * cell_h + cell_h * 0.5), Align2::RIGHT_CENTER, "SUM", FontId::monospace(9.5), BONE_WHITE);
    for (cx, &total) in col_m.iter().enumerate() {
        painter.text(g.col_sum_rect(cx).center(), Align2::CENTER_CENTER, format_cell_compact(total), FontId::monospace(9.5), DIM_SLATE);
    }
    painter.text(g.sum_rect(rows).center(), Align2::CENTER_CENTER, format_cell_compact(snap.total_headcount), FontId::monospace(9.5), BONE_WHITE);
}

struct CellDrawCtx<'a> {
    val: u64, row_t: u64, col_t: u64, glob_t: u64, prev_v: Option<u64>, pin_v: Option<u64>,
    max_abs_delta: i128, rname: &'a str, cname: &'a str,
}

fn paint_cell(ui: &mut Ui, rect: Rect, state: &MatrixWindowState, c: &CellDrawCtx<'_>) {
    let ratio = matrix_cell_ratio(c.val, c.row_t, c.col_t, c.glob_t, state.norm);
    let delta = match state.mode { MatrixMode::DeltaPrev => matrix_cell_delta(c.val, c.prev_v), MatrixMode::DeltaPin => matrix_cell_delta(c.val, c.pin_v), _ => 0 };
    let is_delta = matches!(state.mode, MatrixMode::DeltaPrev | MatrixMode::DeltaPin);
    let intensity = if is_delta {
        if c.max_abs_delta == 0 { 0.0 } else { (delta.unsigned_abs() as f32 / c.max_abs_delta as f32).clamp(0.0, 1.0) }
    } else { ratio as f32 };
    let fill = lerp_color(CELL_DARK, CELL_BRIGHT, intensity);
    let painter = ui.painter().clone();
    painter.rect_filled(rect, CornerRadius::ZERO, fill);
    let border = if is_delta && delta > 0 { Stroke::new(1.2, BONE_WHITE) }
        else if is_delta && delta < 0 { Stroke::new(1.2, Color32::from_rgb(44, 48, 54)) }
        else { Stroke::new(0.75, HAIRLINE) };
    painter.rect_stroke(rect, CornerRadius::ZERO, border, StrokeKind::Inside);
    let lum = 0.2126 * f32::from(fill.r()) + 0.7152 * f32::from(fill.g()) + 0.0722 * f32::from(fill.b());
    let fg = if lum > 118.0 { Color32::from_rgb(14, 16, 20) } else { BONE_WHITE };
    let text = match state.mode {
        MatrixMode::Count => format_cell_compact(c.val),
        MatrixMode::Percent => format!("{:.1}%", ratio * 100.0),
        MatrixMode::DeltaPrev => if c.prev_v.is_some() { format_delta_compact(delta) } else { "--".to_owned() },
        MatrixMode::DeltaPin => if c.pin_v.is_some() { format_delta_compact(delta) } else { "--".to_owned() },
    };
    painter.text(rect.center(), Align2::CENTER_CENTER, text, FontId::monospace(9.5), fg);
    let resp = ui.interact(rect, ui.scope_id().with((c.rname, c.cname)), Sense::hover());
    resp.on_hover_text(format!(
        "{} x {}\nCount: {}\n% Global: {:.2}%  % Row: {:.2}%  % Col: {:.2}%\nD-Prev: {}  D-Pin: {}",
        c.rname, c.cname, c.val,
        matrix_cell_ratio(c.val, c.row_t, c.col_t, c.glob_t, MatrixNorm::Global) * 100.0,
        matrix_cell_ratio(c.val, c.row_t, c.col_t, c.glob_t, MatrixNorm::Row) * 100.0,
        matrix_cell_ratio(c.val, c.row_t, c.col_t, c.glob_t, MatrixNorm::Col) * 100.0,
        c.prev_v.map_or_else(|| "N/A".to_owned(), |p| format_delta_compact(matrix_cell_delta(c.val, Some(p)))),
        c.pin_v.map_or_else(|| "N/A".to_owned(), |p| format_delta_compact(matrix_cell_delta(c.val, Some(p)))),
    ));
}

fn compute_max_abs_delta(snap: &CohortGridSnapshot, base: Option<&CohortGridSnapshot>, ax_y: CohortAxis, ax_x: CohortAxis, rows: usize, cols: usize) -> i128 {
    let Some(b) = base else { return 0; };
    let mut best = 0_i128;
    for ry in 0..rows {
        for cx in 0..cols {
            best = best.max(matrix_cell_delta(snap.pair_cell(ax_y, ry, ax_x, cx), Some(b.pair_cell(ax_y, ry, ax_x, cx))).abs());
        }
    }
    best
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let s = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * s).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(ch(a.r(), b.r()), ch(a.g(), b.g()), ch(a.b(), b.b()))
}

fn short_label(text: &str, max_chars: usize) -> String {
    let abbrev = match text {
        "Extractive" => "Extract",
        "Industrial" => "Indust",
        "Logistics" => "Logist",
        "Corporate" => "Corp",
        "Scientific" => "Scient",
        "Unemployed" => "Unemp",
        "Dependent" => "Depend",
        "Non-Citizen" => "NonCit",
        "Permanent" => "Perm",
        other => other,
    };
    abbrev.chars().take(max_chars).collect()
}
