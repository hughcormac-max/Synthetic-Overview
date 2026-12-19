#![allow(dead_code)]

//! Radar Mode monotone `egui` reticle overlay and inspector footer telemetry.

use std::f32::consts::FRAC_1_SQRT_2;

use egui::{Align2, Color32, CornerRadius, FontId, Id, LayerId, Order, Painter, Pos2, Rect, Stroke};
use glam::Vec2;
use sim_core::unit_pos_to_lat_lon_deg;

use crate::hud::{BONE_WHITE, DIM_SLATE, HAIRLINE, PANEL_BG};
use crate::radar::{
    CompassNorth, RadarScreenTransform, RadarViewState, radar_range_ring_radii_km,
};
use crate::time_fmt::format_distance_km;

const CROSSHAIR_INNER_PX: f32 = 4.0;
const CROSSHAIR_OUTER_PX: f32 = 12.0;
const NORTH_CLAMP_MARGIN_PX: f32 = 36.0;
const ANTIPODAL_MARGIN_PX: f32 = 24.0;
const RING_LABEL_MIN_OFFSET_PX: f32 = 42.0;
const RING_LABEL_RIGHT_MARGIN_PX: f32 = 28.0;
const RING_LABEL_VERTICAL_MARGIN_PX: f32 = 40.0;
const RING_LABEL_MIN_GAP_PX: f32 = 4.0;
const MIN_VISIBLE_ALPHA: f32 = 0.01;

/// Read-only view parameters for rendering the Radar Mode reticle and footer telemetry.
#[derive(Debug, Clone, Copy)]
pub struct RadarHudView<'a> {
    pub radar: &'a RadarViewState,
    pub camera_distance_km: f64,
    pub fov_y_rad: f32,
    pub body_name: &'a str,
}

/// Draws the strictly monotone AEQD reticle, compass tick, antipodal badge, and ring labels.
pub fn draw_radar_reticle(ctx: &egui::Context, view: &RadarHudView<'_>) {
    if !view.radar.is_engaged() {
        return;
    }
    let alpha = view.radar.eased_unwrap_t() as f32;
    if !alpha.is_finite() || alpha <= MIN_VISIBLE_ALPHA {
        return;
    }
    let screen_rect = ctx.content_rect();
    if screen_rect.width() <= 1.0 || screen_rect.height() <= 1.0 {
        return;
    }
    let transform = RadarScreenTransform::from_distance(
        Vec2::new(screen_rect.width(), screen_rect.height()),
        view.camera_distance_km,
        view.fov_y_rad,
        view.radar.body_radius_km,
    );
    let center = screen_rect.center();
    let painter = ctx
        .layer_painter(LayerId::new(
            Order::Background,
            Id::unique("radar_reticle_overlay"),
        ))
        .with_clip_rect(screen_rect);

    draw_center_crosshair(&painter, center, alpha);
    draw_compass_north(&painter, screen_rect, center, &transform, view.radar, alpha);
    draw_antipodal_badge(&painter, screen_rect, center, &transform, alpha);
    draw_range_ring_labels(&painter, screen_rect, center, &transform, view.radar, alpha);
}

/// Formats the single-line Radar Mode footer appended beneath the inspector camera readout.
pub fn format_radar_footer_line(view: &RadarHudView<'_>) -> String {
    let unit = view
        .radar
        .center_node_unit
        .unwrap_or_else(|| view.radar.center_unit());
    let (raw_lat, raw_lon) = unit_pos_to_lat_lon_deg(unit);
    let lat_deg = normalize_signed_zero(raw_lat);
    let lon_deg = normalize_signed_zero(raw_lon);
    let ctr_label = match view.radar.center_node {
        Some(idx) => format!("#{idx}"),
        None => "---".to_owned(),
    };
    format!(
        "RADAR {} // CTR {ctr_label} {lat_deg:+05.1},{lon_deg:+06.1} // VIEW {}",
        view.body_name.to_uppercase(),
        format_distance_km(view.radar.view_half_extent_km),
    )
}

fn draw_center_crosshair(painter: &Painter, center: Pos2, alpha: f32) {
    let stroke = Stroke::new(1.0, scale_opaque_alpha(DIM_SLATE, alpha));
    painter.line_segment(
        [
            Pos2::new(center.x - CROSSHAIR_OUTER_PX, center.y),
            Pos2::new(center.x - CROSSHAIR_INNER_PX, center.y),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x + CROSSHAIR_INNER_PX, center.y),
            Pos2::new(center.x + CROSSHAIR_OUTER_PX, center.y),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - CROSSHAIR_OUTER_PX),
            Pos2::new(center.x, center.y - CROSSHAIR_INNER_PX),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x, center.y + CROSSHAIR_INNER_PX),
            Pos2::new(center.x, center.y + CROSSHAIR_OUTER_PX),
        ],
        stroke,
    );
}

fn draw_compass_north(
    painter: &Painter,
    screen_rect: Rect,
    center: Pos2,
    transform: &RadarScreenTransform,
    radar: &RadarViewState,
    alpha: f32,
) {
    match radar.compass_north() {
        CompassNorth::Bearing { dir_x, dir_y } => {
            let dir = Vec2::new(dir_x as f32, -(dir_y as f32)).normalize_or_zero();
            if dir.length_squared() <= 0.5 {
                return;
            }
            let bounds = screen_rect.shrink(NORTH_CLAMP_MARGIN_PX);
            if !bounds.is_positive() {
                return;
            }
            let rim_pt = clamp_ray_to_rect(center, dir, transform.disc_radius_px as f32, bounds);
            let tick_stroke = Stroke::new(1.0, scale_opaque_alpha(BONE_WHITE, alpha));
            painter.line_segment(
                [
                    Pos2::new(rim_pt.x - dir.x * 6.0, rim_pt.y - dir.y * 6.0),
                    Pos2::new(rim_pt.x + dir.x * 4.0, rim_pt.y + dir.y * 4.0),
                ],
                tick_stroke,
            );
            let label_pos = Pos2::new(rim_pt.x + dir.x * 13.0, rim_pt.y + dir.y * 13.0);
            painter.text(
                label_pos,
                Align2::CENTER_CENTER,
                "N",
                FontId::monospace(11.0),
                scale_opaque_alpha(BONE_WHITE, alpha),
            );
        }
        CompassNorth::Pole { is_north } => {
            let label = if is_north { "NP" } else { "SP" };
            let badge_center = Pos2::new(center.x, center.y - 24.0);
            let badge_rect = Rect::from_center_size(badge_center, egui::vec2(22.0, 14.0));
            let bg = scale_premul_alpha(PANEL_BG, alpha);
            let border = Stroke::new(1.0, scale_opaque_alpha(HAIRLINE, alpha));
            painter.rect(
                badge_rect,
                CornerRadius::ZERO,
                bg,
                border,
                egui::StrokeKind::Inside,
            );
            painter.text(
                badge_center,
                Align2::CENTER_CENTER,
                label,
                FontId::monospace(10.0),
                scale_opaque_alpha(DIM_SLATE, alpha),
            );
        }
    }
}

fn draw_antipodal_badge(
    painter: &Painter,
    screen_rect: Rect,
    center: Pos2,
    transform: &RadarScreenTransform,
    alpha: f32,
) {
    let bounds = screen_rect.shrink(ANTIPODAL_MARGIN_PX);
    if !bounds.is_positive() {
        return;
    }
    let dir = Vec2::new(-FRAC_1_SQRT_2, FRAC_1_SQRT_2);
    let r_px = transform.disc_radius_px as f32;
    let rim_pt = Pos2::new(center.x + dir.x * r_px, center.y + dir.y * r_px);
    if !bounds.contains(rim_pt) {
        return;
    }
    let tick_stroke = Stroke::new(1.0, scale_opaque_alpha(HAIRLINE, alpha));
    painter.line_segment(
        [
            Pos2::new(rim_pt.x - dir.x * 4.0, rim_pt.y - dir.y * 4.0),
            Pos2::new(rim_pt.x + dir.x * 4.0, rim_pt.y + dir.y * 4.0),
        ],
        tick_stroke,
    );
    let label_pos = Pos2::new(rim_pt.x - 4.0, rim_pt.y + 4.0);
    painter.text(
        label_pos,
        Align2::RIGHT_TOP,
        "-p0",
        FontId::monospace(10.0),
        scale_opaque_alpha(DIM_SLATE, alpha),
    );
}

fn draw_range_ring_labels(
    painter: &Painter,
    screen_rect: Rect,
    center: Pos2,
    transform: &RadarScreenTransform,
    radar: &RadarViewState,
    alpha: f32,
) {
    let label_bounds = Rect::from_min_max(
        Pos2::new(
            center.x + RING_LABEL_MIN_OFFSET_PX,
            screen_rect.min.y + RING_LABEL_VERTICAL_MARGIN_PX,
        ),
        Pos2::new(
            screen_rect.max.x - RING_LABEL_RIGHT_MARGIN_PX,
            screen_rect.max.y - RING_LABEL_VERTICAL_MARGIN_PX,
        ),
    );
    if !label_bounds.is_positive() {
        return;
    }
    let tick_stroke = Stroke::new(1.0, scale_opaque_alpha(HAIRLINE, alpha));
    let text_color = scale_opaque_alpha(DIM_SLATE, alpha);
    let font = FontId::monospace(9.5);
    let mut prev_right_x = center.x + CROSSHAIR_OUTER_PX + RING_LABEL_MIN_GAP_PX;

    for r_km in radar_range_ring_radii_km(radar.body_id, radar.body_radius_km) {
        let tick_x = center.x + (r_km * transform.px_per_km) as f32;
        if tick_x < label_bounds.min.x || tick_x > label_bounds.max.x {
            continue;
        }
        let text = format_ring_km(r_km);
        let galley = painter.layout_no_wrap(text, font.clone(), text_color);
        let label_right_x = tick_x - 3.0;
        let label_left_x = label_right_x - galley.size().x;
        if label_left_x < prev_right_x + RING_LABEL_MIN_GAP_PX {
            continue;
        }
        painter.line_segment(
            [
                Pos2::new(tick_x, center.y - 3.0),
                Pos2::new(tick_x, center.y + 3.0),
            ],
            tick_stroke,
        );
        let pos = Pos2::new(label_left_x, center.y - 3.0 - galley.size().y);
        painter.galley(pos, galley, text_color);
        prev_right_x = label_right_x;
    }
}

fn clamp_ray_to_rect(center: Pos2, dir: Vec2, dist: f32, bounds: Rect) -> Pos2 {
    let safe_dist = if dist.is_finite() { dist.max(0.0) } else { 0.0 };
    let tx = if dir.x > 1.0e-6 {
        (bounds.max.x - center.x) / dir.x
    } else if dir.x < -1.0e-6 {
        (bounds.min.x - center.x) / dir.x
    } else {
        f32::INFINITY
    };
    let ty = if dir.y > 1.0e-6 {
        (bounds.max.y - center.y) / dir.y
    } else if dir.y < -1.0e-6 {
        (bounds.min.y - center.y) / dir.y
    } else {
        f32::INFINITY
    };
    let t = safe_dist.min(tx).min(ty).max(0.0);
    Pos2::new(center.x + dir.x * t, center.y + dir.y * t)
}

fn format_ring_km(km: f64) -> String {
    if !km.is_finite() || km <= 0.0 {
        return "0 km".to_owned();
    }
    if km >= 1_000.0 {
        let rounded = km.round() as u64;
        format!("{} km", format_u64_commas(rounded))
    } else if km >= 10.0 {
        format!("{km:.0} km")
    } else {
        format!("{km:.1} km")
    }
}

fn format_u64_commas(value: u64) -> String {
    let digits = value.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn normalize_signed_zero(deg: f64) -> f64 {
    if deg.abs() < 0.05 { 0.0 } else { deg }
}

fn scale_opaque_alpha(color: Color32, alpha: f32) -> Color32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a)
}

fn scale_premul_alpha(color: Color32, alpha: f32) -> Color32 {
    let factor = alpha.clamp(0.0, 1.0);
    let r = (f32::from(color.r()) * factor).round() as u8;
    let g = (f32::from(color.g()) * factor).round() as u8;
    let b = (f32::from(color.b()) * factor).round() as u8;
    let a = (f32::from(color.a()) * factor).round() as u8;
    Color32::from_rgba_premultiplied(r, g, b, a)
}

#[cfg(test)]
mod tests {
    use glam::DVec3;
    use sim_data::{EARTH_ID, MARS_ID};

    use super::*;

    fn unit_from_lat_lon(lat_deg: f64, lon_deg: f64) -> DVec3 {
        let lat = lat_deg.to_radians();
        let lon = lon_deg.to_radians();
        DVec3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()).normalize()
    }

    #[test]
    fn footer_line_formats_earth_snapped_node() {
        let mut radar = RadarViewState::new(EARTH_ID, 6_371.0);
        radar.enter(
            EARTH_ID,
            6_371.0,
            Some(1234),
            unit_from_lat_lon(12.3, -45.6),
            20_000.0,
        );
        radar.view_half_extent_km = 23_017.0;
        let view = RadarHudView {
            radar: &radar,
            camera_distance_km: 40_000.0,
            fov_y_rad: 0.75,
            body_name: "Earth",
        };
        assert_eq!(
            format_radar_footer_line(&view),
            "RADAR EARTH // CTR #1234 +12.3,-045.6 // VIEW 23017 km"
        );
    }

    #[test]
    fn footer_line_formats_mars_and_missing_center_node() {
        let mut mars = RadarViewState::new(MARS_ID, 3_389.5);
        mars.enter(
            MARS_ID,
            3_389.5,
            Some(42),
            unit_from_lat_lon(-4.2, 137.4),
            12_000.0,
        );
        mars.view_half_extent_km = 12_253.0;
        let mars_view = RadarHudView {
            radar: &mars,
            camera_distance_km: 25_000.0,
            fov_y_rad: 0.75,
            body_name: "Mars",
        };
        assert_eq!(
            format_radar_footer_line(&mars_view),
            "RADAR MARS // CTR #42 -04.2,+137.4 // VIEW 12253 km"
        );

        let mut none_ctr = RadarViewState::new(EARTH_ID, 6_371.0);
        none_ctr.enter(EARTH_ID, 6_371.0, None, DVec3::X, 20_000.0);
        none_ctr.view_half_extent_km = 23_017.0;
        let none_view = RadarHudView {
            radar: &none_ctr,
            camera_distance_km: 40_000.0,
            fov_y_rad: 0.75,
            body_name: "Earth",
        };
        assert_eq!(
            format_radar_footer_line(&none_view),
            "RADAR EARTH // CTR --- +00.0,+000.0 // VIEW 23017 km"
        );
    }

    #[test]
    fn ring_km_formatter_adds_commas_and_handles_small_bodies() {
        assert_eq!(format_ring_km(5_000.0), "5,000 km");
        assert_eq!(format_ring_km(20_015.086), "20,015 km");
        assert_eq!(format_ring_km(250.4), "250 km");
        assert_eq!(format_ring_km(4.25), "4.2 km");
    }
}
