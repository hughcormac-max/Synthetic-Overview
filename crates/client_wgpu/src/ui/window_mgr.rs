//! Floating telemetry window state, default cascade layout, viewport clamping, and header chrome.

use egui::{CornerRadius, Frame, Id, Margin, Pos2, Rect, Stroke, Ui, Vec2, Window};
use sim_data::EARTH_ID;

use crate::picking::PickTarget;
use crate::scene::SceneState;
use crate::ui::theme::{DIM_SLATE, HAIRLINE, PANEL_BG, mono_chip, mono_small};
use crate::ui::types::{TargetLink, UiTarget, UiWindowKind};

const SAFE_MARGIN_PX: f32 = 6.0;
const TOP_BAR_FALLBACK_PX: f32 = 30.0;
const MIN_WINDOW_W: f32 = 220.0;
const MIN_WINDOW_H: f32 = 120.0;

/// Per-window open/closed flag and selection-linking mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSlot {
    pub open: bool,
    pub link: TargetLink,
}

impl Default for WindowSlot {
    fn default() -> Self {
        Self {
            open: false,
            link: TargetLink::LinkSelection,
        }
    }
}

/// Actions emitted by a floating window's monotone header strip.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WindowHeaderActions {
    pub toggle_lock: bool,
    pub close: bool,
}

/// Tracks open state, target-link mode, viewport bounds, and layout reset nonce for all 5 windows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowManager {
    slots: [WindowSlot; 5],
    pub reset_nonce: u64,
    pub active_viewport: Rect,
}

impl Default for WindowManager {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowManager {
    /// Creates a window manager with all 5 telemetry windows closed and linked to selection.
    pub fn new() -> Self {
        Self {
            slots: [WindowSlot::default(); 5],
            reset_nonce: 0,
            active_viewport: Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0)),
        }
    }

    /// Returns the immutable `WindowSlot` for `kind`.
    pub fn slot(&self, kind: UiWindowKind) -> WindowSlot {
        self.slots[window_index(kind)]
    }

    /// Returns whether `kind` is currently open.
    pub fn is_open(&self, kind: UiWindowKind) -> bool {
        self.slots[window_index(kind)].open
    }

    /// Explicitly sets whether `kind` is open.
    pub fn set_open(&mut self, kind: UiWindowKind, open: bool) {
        self.slots[window_index(kind)].open = open;
    }

    /// Toggles `kind` open/closed.
    pub fn toggle(&mut self, kind: UiWindowKind) {
        let slot = &mut self.slots[window_index(kind)];
        slot.open = !slot.open;
    }

    /// Opens `kind`, optionally locking it to `target` or returning it to `LinkSelection`.
    pub fn open_with_target(&mut self, kind: UiWindowKind, target: Option<UiTarget>, lock: bool) {
        let slot = &mut self.slots[window_index(kind)];
        slot.open = true;
        if lock {
            if let Some(t) = target {
                slot.link = TargetLink::Lock(t);
            }
        } else {
            slot.link = TargetLink::LinkSelection;
        }
    }

    /// Sets `kind`'s target link directly (`Some(t)` locks to `t`, `None` returns to `LinkSelection`).
    pub fn set_lock(&mut self, kind: UiWindowKind, target: Option<UiTarget>) {
        self.slots[window_index(kind)].link = match target {
            Some(t) => TargetLink::Lock(t),
            None => TargetLink::LinkSelection,
        };
    }

    /// Toggles between `Lock` and `LinkSelection`, locking onto `fallback_target` when unlocking->locking.
    pub fn toggle_lock(&mut self, kind: UiWindowKind, fallback_target: Option<UiTarget>) {
        let slot = &mut self.slots[window_index(kind)];
        slot.link = match slot.link {
            TargetLink::Lock(_) => TargetLink::LinkSelection,
            TargetLink::LinkSelection => fallback_target.map_or(TargetLink::LinkSelection, TargetLink::Lock),
        };
    }

    /// Increments `reset_nonce` so all floating windows snap back to their default clamped rects.
    pub fn reset_layout(&mut self) {
        self.reset_nonce = self.reset_nonce.wrapping_add(1);
    }

    /// Computes a safe floating-window rect inside `ctx`'s content rect below the top bar.
    pub fn safe_rect_for(&self, ctx: &egui::Context) -> Rect {
        let content = ctx.content_rect();
        let min_x = content.min.x + SAFE_MARGIN_PX;
        let max_x = (content.max.x - SAFE_MARGIN_PX).max(min_x + 1.0);
        let min_y = content.min.y + TOP_BAR_FALLBACK_PX + SAFE_MARGIN_PX;
        let max_y = (content.max.y - SAFE_MARGIN_PX).max(min_y + 1.0);
        Rect::from_min_max(Pos2::new(min_x, min_y), Pos2::new(max_x, max_y))
    }

    /// Renders a clamped monotone floating window for `kind` with link/lock + close header controls.
    pub fn show_floating_window(
        &self,
        ctx: &egui::Context,
        safe_rect: Rect,
        kind: UiWindowKind,
        target_label: Option<&str>,
        body_fn: impl FnOnce(&mut Ui),
    ) -> WindowHeaderActions {
        let slot = self.slot(kind);
        if !slot.open {
            return WindowHeaderActions::default();
        }
        let clamped = responsive_window_rect(kind, safe_rect);
        let narrow = safe_rect.width() < 1200.0 || safe_rect.height() < 700.0;
        let max_size = if narrow { clamped.size() } else { safe_rect.size() };
        let min_size = Vec2::new(
            MIN_WINDOW_W.min(clamped.width().max(1.0)),
            MIN_WINDOW_H.min(clamped.height().max(1.0)),
        );
        let frame = Frame::new()
            .fill(PANEL_BG)
            .stroke(Stroke::new(1.0, HAIRLINE))
            .corner_radius(CornerRadius::ZERO)
            .inner_margin(Margin::symmetric(8, 6));

        let (link_label, is_locked) = format_link_chip(slot.link, target_label);
        let mut actions = WindowHeaderActions::default();
        let win_id = Id::unique(format!("ui_float_{}_{}", window_index(kind), self.reset_nonce));

        Window::new(kind.title())
            .id(win_id)
            .title_bar(false)
            .collapsible(false)
            .resizable(true)
            .fade_in(false)
            .fade_out(false)
            .constrain_to(safe_rect)
            .default_pos(clamped.min)
            .default_size(clamped.size())
            .min_size(min_size)
            .max_size(max_size)
            .frame(frame)
            .show(ctx, |ui| {
                actions = draw_window_header(ui, kind.title(), &link_label, is_locked);
                ui.separator();
                body_fn(ui);
            });
        actions
    }
}

/// Returns the non-overlapping default cascade rect for `kind` on a `1440x900` logical viewport.
pub const fn default_window_rect(kind: UiWindowKind) -> Rect {
    let (x, y, w, h) = match kind {
        UiWindowKind::Org => (12.0, 42.0, 368.0, 520.0),
        UiWindowKind::Trends => (12.0, 572.0, 368.0, 316.0),
        UiWindowKind::Matrix => (390.0, 42.0, 610.0, 440.0),
        UiWindowKind::Econ => (390.0, 492.0, 610.0, 396.0),
        UiWindowKind::Watch => (1120.0, 42.0, 308.0, 280.0),
    };
    Rect { min: Pos2 { x, y }, max: Pos2 { x: x + w, y: y + h } }
}

/// Computes a non-overlapping default rect tailored to `safe_rect` (scaled 3-col on narrow screens).
pub fn responsive_window_rect(kind: UiWindowKind, safe_rect: Rect) -> Rect {
    if safe_rect.width() >= 1200.0 && safe_rect.height() >= 700.0 {
        let def = default_window_rect(kind);
        return clamp_window_rect(def.min, def.size(), safe_rect);
    }
    let gap = 6.0_f32;
    let total_w = (safe_rect.width() - gap * 2.0).max(3.0);
    let total_h = (safe_rect.height() - gap).max(2.0);
    let col3_w = (total_w * 0.325).clamp(240.0_f32.min(total_w * 0.35), 308.0);
    let col1_w = ((total_w - col3_w) * 0.49).floor();
    let col2_w = (total_w - col3_w - col1_w).max(1.0);
    let x1 = safe_rect.min.x;
    let x2 = x1 + col1_w + gap;
    let x3 = x2 + col2_w + gap;
    let y0 = safe_rect.min.y;
    let (org_h, mtx_h, watch_h) = ((total_h * 0.54).floor(), (total_h * 0.50).floor(), (total_h * 0.42).floor());
    let (x, y, w, h) = match kind {
        UiWindowKind::Org => (x1, y0, col1_w, org_h),
        UiWindowKind::Trends => (x1, y0 + org_h + gap, col1_w, total_h - org_h),
        UiWindowKind::Matrix => (x2, y0, col2_w, mtx_h),
        UiWindowKind::Econ => (x2, y0 + mtx_h + gap, col2_w, total_h - mtx_h),
        UiWindowKind::Watch => (x3, y0, col3_w, watch_h),
    };
    clamp_window_rect(Pos2::new(x, y), Vec2::new(w, h), safe_rect)
}

/// Clamps a floating window position and size strictly inside `safe_rect`.
pub fn clamp_window_rect(default_pos: Pos2, default_size: Vec2, safe_rect: Rect) -> Rect {
    let safe_w = safe_rect.width().max(1.0);
    let safe_h = safe_rect.height().max(1.0);
    let w = default_size.x.max(1.0).min(safe_w);
    let h = default_size.y.max(1.0).min(safe_h);
    let max_x = (safe_rect.max.x - w).max(safe_rect.min.x);
    let max_y = (safe_rect.max.y - h).max(safe_rect.min.y);
    let x = default_pos.x.clamp(safe_rect.min.x, max_x);
    let y = default_pos.y.clamp(safe_rect.min.y, max_y);
    Rect { min: Pos2 { x, y }, max: Pos2 { x: x + w, y: y + h } }
}

/// Resolves the effective `UiTarget` for a window slot from lock state or global selection.
pub fn resolve_window_target(
    kind: UiWindowKind,
    slot: WindowSlot,
    selected: Option<PickTarget>,
    scene: &SceneState,
) -> Option<UiTarget> {
    if let TargetLink::Lock(locked) = slot.link {
        return Some(locked);
    }
    let pick = selected?;
    match pick {
        PickTarget::AstroBeacon(body_id) => Some(UiTarget::AstroBeacon(body_id)),
        PickTarget::SurfaceNode(node_id) => {
            if kind == UiWindowKind::Org && node_id.body_id == EARTH_ID
                && let Some(org_id) = scene
                    .earth_telemetry
                    .node_meta
                    .get(node_id.node_index as usize)
                    .and_then(|meta| meta.sovereign_org_id)
            {
                return Some(UiTarget::Organisation(org_id));
            }
            Some(UiTarget::SurfaceNode(node_id))
        }
    }
}

/// Formats a compact ASCII target tag suitable for window header lock chips.
pub fn format_short_target_tag(target: UiTarget) -> String {
    match target {
        UiTarget::SurfaceNode(id) if id.body_id == EARTH_ID => format!("N#{}", id.node_index),
        UiTarget::SurfaceNode(id) => format!("B{}:N#{}", id.body_id.0, id.node_index),
        UiTarget::Organisation(id) => format!("ORG#{}", id.0),
        UiTarget::Agent(id) => format!("AGT#{}", id.0),
        UiTarget::Chokepoint(id) => format!("CHK#{}", id.0),
        UiTarget::AstroBeacon(id) => format!("BDY#{}", id.0),
    }
}

/// Renders the per-window header bar with `LINK: SEL` / `LOCK: <tag>` toggle and `[X]` close.
pub fn draw_window_header(
    ui: &mut Ui,
    title: &str,
    link_label: &str,
    is_locked: bool,
) -> WindowHeaderActions {
    let mut actions = WindowHeaderActions::default();
    ui.horizontal(|ui| {
        ui.label(mono_small(title, DIM_SLATE));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if mono_chip(ui, "[X]", false) {
                actions.close = true;
            }
            if mono_chip(ui, link_label, is_locked) {
                actions.toggle_lock = true;
            }
        });
    });
    actions
}

fn format_link_chip(link: TargetLink, target_label: Option<&str>) -> (String, bool) {
    match link {
        TargetLink::LinkSelection => ("LINK: SEL".to_owned(), false),
        TargetLink::Lock(target) => {
            let tag = target_label
                .filter(|s| !s.is_empty())
                .map_or_else(|| format_short_target_tag(target), ToOwned::to_owned);
            (format!("LOCK: {tag}"), true)
        }
    }
}

const fn window_index(kind: UiWindowKind) -> usize {
    match kind {
        UiWindowKind::Org => 0,
        UiWindowKind::Econ => 1,
        UiWindowKind::Matrix => 2,
        UiWindowKind::Trends => 3,
        UiWindowKind::Watch => 4,
    }
}
