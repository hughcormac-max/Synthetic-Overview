//! Radar Mode AEQD draw-list projection, morphing, and concentric range rings.

use std::f64::consts::TAU;

use glam::{DQuat, DVec3, Vec3};
use sim_core::AstroNodeId;

use crate::camera::CameraBasis;
use crate::radar::{RadarViewState, radar_range_ring_radii_km};
use crate::renderer::PointInstance;

const RING_COLOR_RGB: [f32; 3] = [0.68, 0.70, 0.72];
const RING_INNER_ALPHA: f32 = 0.24;
const RING_OUTER_ALPHA: f32 = 0.42;
const RING_MIN_DOTS: f64 = 120.0;
const RING_EXTRA_DOTS: f64 = 240.0;

/// Per-frame camera and morph context shared by Radar Mode draw-list emitters.
#[derive(Debug, Clone, Copy)]
pub struct RadarRenderContext<'a> {
    pub radar: &'a RadarViewState,
    pub morph: f64,
    pub basis: CameraBasis,
    pub focus_pos_km: DVec3,
    pub eye_km: DVec3,
}

impl RadarRenderContext<'_> {
    /// Blends a lifted body-local surface point from 3D RTE position onto the flat AEQD disc plane.
    ///
    /// Returns `(pos_rte, theta_rad)` where `theta_rad` is the geodesic angle from the disc center.
    pub fn morph_surface_pos_rte(
        &self,
        unit_pos: DVec3,
        body_center_km: DVec3,
        radius_km: f64,
        lift_factor: f64,
        orient: DQuat,
    ) -> (Vec3, f64) {
        let pos_3d_rte =
            (body_center_km + (orient * unit_pos) * (radius_km * lift_factor) - self.eye_km)
                .as_vec3();
        let aeqd = self.radar.forward_aeqd(unit_pos, radius_km);
        let pos_2d_rte = self.aeqd_disc_pos_rte(aeqd.x_km, aeqd.y_km);
        (pos_3d_rte.lerp(pos_2d_rte, self.morph as f32), aeqd.theta_rad)
    }

    /// Maps flat AEQD disc coordinates (km) onto the camera-facing plane in RTE space.
    pub fn aeqd_disc_pos_rte(&self, x_km: f64, y_km: f64) -> Vec3 {
        ((self.focus_pos_km + self.basis.right * x_km + self.basis.up * y_km) - self.eye_km)
            .as_vec3()
    }
}

/// Appends the four concentric AEQD range-ring dot-chains scaled by `ctx.morph`.
pub fn append_radar_range_rings(
    out: &mut Vec<PointInstance>,
    ctx: &RadarRenderContext<'_>,
    body_id: AstroNodeId,
    radius_km: f64,
) {
    if ctx.morph <= 0.0 || !radius_km.is_finite() || radius_km <= 0.0 {
        return;
    }
    let radii = radar_range_ring_radii_km(body_id, radius_km);
    let max_r = radii[3].max(1.0);
    let morph_f32 = ctx.morph.clamp(0.0, 1.0) as f32;
    for (idx, &ring_r_km) in radii.iter().enumerate() {
        if !ring_r_km.is_finite() || ring_r_km <= 0.0 {
            continue;
        }
        let is_outer = idx + 1 == radii.len();
        let frac = (ring_r_km / max_r).clamp(0.0, 1.0);
        let dot_count = (RING_MIN_DOTS + RING_EXTRA_DOTS * frac).round().clamp(120.0, 360.0) as usize;
        let alpha = (if is_outer { RING_OUTER_ALPHA } else { RING_INNER_ALPHA }) * morph_f32;
        let size_px = if is_outer { 2.0 } else { 1.4 };
        let color_rgba = [RING_COLOR_RGB[0], RING_COLOR_RGB[1], RING_COLOR_RGB[2], alpha];
        out.reserve(dot_count);
        for i in 0..dot_count {
            let angle = TAU * (i as f64 / dot_count as f64);
            let pos_rte = ctx.aeqd_disc_pos_rte(ring_r_km * angle.cos(), ring_r_km * angle.sin());
            out.push(PointInstance {
                pos_rte: pos_rte.to_array(),
                size_px,
                normal_world: [0.0, 0.0, 0.0],
                node_id: 0,
                color_rgba,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use sim_core::{
        ChokepointId, ChokepointKind, ChokepointStatus, CorridorId, EARTH_RADIUS_KM,
        SurfaceNodeId, TelemetryLens, TransportMode,
    };
    use sim_data::{EARTH_ID, MARS_ID, lat_lon_deg_to_unit_pos};

    use super::*;
    use crate::camera::RteCamera;
    use crate::corridors::{
        append_earth_chokepoint_and_stalled_icons,
        append_earth_chokepoint_and_stalled_icons_radar, append_earth_corridor_dots_radar,
    };
    use crate::overlay_state::OverlayState;
    use crate::logistics_cache::{
        CachedChokepoint, CachedCorridor, CachedStalledCargo, LogisticsOverlayCache,
    };
    use crate::picking::PickTarget;
    use crate::renderer::{ICON_KIND_CHOKEPOINT, ICON_KIND_SELECTED, ICON_KIND_STALLED_CARGO};
    use crate::scene::SceneState;
    use crate::scene_render::{build_draw_lists, build_draw_lists_with_radar};

    fn make_radar(body_id: AstroNodeId, radius_km: f64, unwrap_t: f64) -> RadarViewState {
        let mut r = RadarViewState::new(body_id, radius_km);
        r.enter(body_id, radius_km, None, DVec3::X, radius_km * 3.5);
        r.unwrap_t = unwrap_t;
        r
    }

    fn make_ctx<'a>(radar: &'a RadarViewState, cam: &RteCamera) -> RadarRenderContext<'a> {
        RadarRenderContext {
            radar,
            morph: radar.eased_unwrap_t(),
            basis: cam.basis(),
            focus_pos_km: cam.focus_pos_km,
            eye_km: cam.eye_pos_km(),
        }
    }

    fn is_zero_normal(n: [f32; 3]) -> bool {
        n.iter().all(|&c| c.abs() < 1.0e-6)
    }

    fn sample_antipodal_overlay() -> (Vec<DVec3>, LogisticsOverlayCache) {
        let units = vec![
            DVec3::X,
            lat_lon_deg_to_unit_pos(0.0, 170.0),
            lat_lon_deg_to_unit_pos(0.0, 177.0),
            lat_lon_deg_to_unit_pos(0.0, 179.5),
            -DVec3::X,
        ];
        let overlay = LogisticsOverlayCache {
            corridors: vec![CachedCorridor {
                id: CorridorId(1),
                mode: TransportMode::Rail,
                origin_node: 1,
                dest_node: 4,
                path_nodes: vec![1, 4],
                distance_km: 1_100.0,
                delay_days: 1,
                in_transit_kt: 10.0,
                flows: Vec::new(),
            }],
            feeder_flows: Vec::new(),
            chokepoints: vec![
                CachedChokepoint {
                    id: ChokepointId(1),
                    slug: "mid".to_owned(),
                    anchor_lat_deg: 0.0,
                    anchor_lon_deg: 170.0,
                    unit_pos: units[1],
                    kind: ChokepointKind::Strait,
                    status: ChokepointStatus::Open,
                    sovereign_orgs: Vec::new(),
                    resolved_edge: (0, 1),
                },
                CachedChokepoint {
                    id: ChokepointId(2),
                    slug: "anti".to_owned(),
                    anchor_lat_deg: 0.0,
                    anchor_lon_deg: 180.0,
                    unit_pos: units[4],
                    kind: ChokepointKind::Canal,
                    status: ChokepointStatus::Open,
                    sovereign_orgs: Vec::new(),
                    resolved_edge: (3, 4),
                },
            ],
            stalled_cargo: vec![CachedStalledCargo {
                node_index: 3,
                corridor_id: CorridorId(1),
                mass_kt: 20.0,
                stalled_since_day: 1,
            }],
        };
        (units, overlay)
    }

    #[test]
    fn range_rings_emit_four_concentric_rings_and_skip_when_morph_zero() {
        let cam = RteCamera::for_body(EARTH_ID, EARTH_RADIUS_KM * 4.0);
        let r0 = make_radar(EARTH_ID, EARTH_RADIUS_KM, 0.0);
        let mut pts = Vec::new();
        append_radar_range_rings(&mut pts, &make_ctx(&r0, &cam), EARTH_ID, EARTH_RADIUS_KM);
        assert!(pts.is_empty());

        let r1 = make_radar(EARTH_ID, EARTH_RADIUS_KM, 1.0);
        let earth_ctx = make_ctx(&r1, &cam);
        append_radar_range_rings(&mut pts, &earth_ctx, EARTH_ID, EARTH_RADIUS_KM);
        let expected_radii = radar_range_ring_radii_km(EARTH_ID, EARTH_RADIUS_KM);
        let expected_total: usize = expected_radii
            .iter()
            .map(|&rk| {
                (RING_MIN_DOTS + RING_EXTRA_DOTS * (rk / expected_radii[3]).clamp(0.0, 1.0)).round()
                    as usize
            })
            .sum();
        assert_eq!(pts.len(), expected_total);
        for p in &pts {
            assert!(is_zero_normal(p.normal_world));
            assert_eq!(p.node_id, 0);
            assert!(p.color_rgba[3] > 0.0 && p.color_rgba[3] <= RING_OUTER_ALPHA + 1.0e-5);
        }

        let mut mars_pts = Vec::new();
        let rm = make_radar(MARS_ID, 3_389.5, 0.5);
        let mars_ctx = make_ctx(&rm, &cam);
        append_radar_range_rings(&mut mars_pts, &mars_ctx, MARS_ID, 3_389.5);
        assert!(!mars_pts.is_empty());
        assert!(mars_pts.iter().all(|p| p.color_rgba[3] < RING_OUTER_ALPHA * 0.6));
    }

    #[test]
    fn corridors_and_icons_morph_disable_culling_and_fade_at_antipode() {
        let (units, overlay) = sample_antipodal_overlay();
        let mut cam = RteCamera::for_body(EARTH_ID, EARTH_RADIUS_KM * 4.0);
        cam.yaw_rad = 0.0;
        cam.pitch_rad = 0.0;
        let eye = cam.eye_pos_km();

        let mut icons_3d = Vec::new();
        append_earth_chokepoint_and_stalled_icons(
            &mut icons_3d,
            &overlay,
            &units,
            DVec3::ZERO,
            EARTH_RADIUS_KM,
            DQuat::IDENTITY,
            eye,
        );
        assert!(icons_3d.is_empty(), "all far-side icons culled in 3D");

        let r1 = make_radar(EARTH_ID, EARTH_RADIUS_KM, 1.0);
        let ctx = make_ctx(&r1, &cam);
        let mut dots = Vec::new();
        append_earth_corridor_dots_radar(
            &mut dots,
            &overlay,
            &units,
            DVec3::ZERO,
            EARTH_RADIUS_KM,
            DQuat::IDENTITY,
            eye,
            Some(&ctx),
        );
        assert!(!dots.is_empty());
        assert!(dots.iter().all(|d| is_zero_normal(d.normal_world)));
        let max_r_km = dots
            .iter()
            .map(|d| f64::from((Vec3::from(d.pos_rte) + eye.as_vec3()).length()))
            .fold(0.0_f64, f64::max);
        assert!(max_r_km < EARTH_RADIUS_KM * 176.0_f64.to_radians());

        let mut icons_r = Vec::new();
        append_earth_chokepoint_and_stalled_icons_radar(
            &mut icons_r,
            &overlay,
            &units,
            DVec3::ZERO,
            EARTH_RADIUS_KM,
            DQuat::IDENTITY,
            eye,
            Some(&ctx),
        );
        assert_eq!(icons_r.iter().filter(|i| i.kind == ICON_KIND_CHOKEPOINT).count(), 1);
        assert_eq!(icons_r.iter().filter(|i| i.kind == ICON_KIND_STALLED_CARGO).count(), 1);
        let expected_mid = ctx.aeqd_disc_pos_rte(
            r1.forward_aeqd(units[1], EARTH_RADIUS_KM).x_km,
            r1.forward_aeqd(units[1], EARTH_RADIUS_KM).y_km,
        );
        let mid_icon = icons_r.iter().find(|i| i.kind == ICON_KIND_CHOKEPOINT).expect("mid choke");
        assert!((Vec3::from(mid_icon.pos_rte) - expected_mid).length() < 1.0);
        assert!(mid_icon.pos_rte.iter().all(|v| v.is_finite()));
        let stalled = icons_r.iter().find(|i| i.kind == ICON_KIND_STALLED_CARGO).expect("stalled");
        assert!(stalled.color_rgba[3] < 0.5, "stalled icon near antipode should fade");
    }

    #[test]
    fn scene_lod_and_draw_lists_blend_cleanly_across_disengaged_morph_and_full_radar() {
        let mut scene = SceneState::new();
        let (focus_pos, focus_r) = scene.body_pos_and_radius(EARTH_ID).expect("earth");
        let earth_idx = scene.index_of(EARTH_ID).expect("earth idx");
        let mut cam = RteCamera::for_body(EARTH_ID, focus_r * 3.5);
        cam.focus_pos_km = focus_pos;
        let vp = Vec2::new(1280.0, 720.0);

        scene.update_lod_counts(&cam, vp);
        let baseline_lod = scene.snapshots[earth_idx].visible_lod_count;
        let baseline_draws = build_draw_lists(
            &scene,
            &cam,
            vp,
            TelemetryLens::Geography,
            crate::corridors::OverlayVisibility::default(),
            None,
            None,
        );

        let mut disengaged = make_radar(EARTH_ID, focus_r, 0.0);
        disengaged.exit();
        scene.update_lod_counts_with_radar(&cam, vp, Some(&disengaged));
        assert_eq!(scene.snapshots[earth_idx].visible_lod_count, baseline_lod);
        let default_ov = OverlayState::default();
        let disengaged_draws = build_draw_lists_with_radar(
            &scene,
            &cam,
            vp,
            TelemetryLens::Geography,
            &default_ov,
            None,
            None,
            Some(&disengaged),
        );
        assert_eq!(disengaged_draws.occluders.len(), baseline_draws.occluders.len());
        assert_eq!(disengaged_draws.points.len(), baseline_draws.points.len());
        assert_eq!(disengaged_draws.icons.len(), baseline_draws.icons.len());

        let morphing = make_radar(EARTH_ID, focus_r, 0.5);
        scene.update_lod_counts_with_radar(&cam, vp, Some(&morphing));
        let morph_lod = scene.snapshots[earth_idx].visible_lod_count;
        let morph_draws = build_draw_lists_with_radar(
            &scene,
            &cam,
            vp,
            TelemetryLens::Geography,
            &default_ov,
            None,
            Some(PickTarget::SurfaceNode(SurfaceNodeId { body_id: EARTH_ID, node_index: 0 })),
            Some(&morphing),
        );
        assert!(morph_draws.occluders.is_empty(), "occluders omitted while morphing");
        assert!(morph_draws.icons.len() > 1, "distant beacons fade instead of vanishing at t=0.5");

        let full = make_radar(EARTH_ID, focus_r, 1.0);
        scene.update_lod_counts_with_radar(&cam, vp, Some(&full));
        let full_lod = scene.snapshots[earth_idx].visible_lod_count;
        let expected_full_lod = crate::radar::compute_radar_lod_count(
            focus_r,
            full.radar_distance_km(vp, cam.fov_y_rad),
            vp.y,
            cam.fov_y_rad,
            crate::camera::DEFAULT_MIN_SPACING_PX,
            scene.bodies[earth_idx].node.node_count,
        );
        assert_eq!(full_lod, expected_full_lod);
        let lo = baseline_lod.min(full_lod);
        let hi = baseline_lod.max(full_lod);
        assert!((lo..=hi).contains(&morph_lod), "morph LOD must blend between 3D and radar");
        let full_draws = build_draw_lists_with_radar(
            &scene,
            &cam,
            vp,
            TelemetryLens::Geography,
            &default_ov,
            None,
            Some(PickTarget::SurfaceNode(SurfaceNodeId { body_id: EARTH_ID, node_index: 0 })),
            Some(&full),
        );
        assert!(full_draws.occluders.is_empty());
        assert!(full_draws.points.iter().all(|p| is_zero_normal(p.normal_world)));
        let selected_icons: Vec<_> =
            full_draws.icons.iter().filter(|i| i.kind == ICON_KIND_SELECTED).collect();
        assert_eq!(selected_icons.len(), 1);
        let full_ctx = make_ctx(&full, &cam);
        let node0_unit = scene.bodies[earth_idx].unit_positions[0];
        let node0_aeqd = full.forward_aeqd(node0_unit, focus_r);
        let expected_sel = full_ctx.aeqd_disc_pos_rte(node0_aeqd.x_km, node0_aeqd.y_km);
        assert!((Vec3::from(selected_icons[0].pos_rte) - expected_sel).length() < 1.0);
        assert!(full_draws.icons.iter().all(|i| {
            i.kind == ICON_KIND_SELECTED
                || i.kind == ICON_KIND_CHOKEPOINT
                || i.kind == ICON_KIND_STALLED_CARGO
        }));
    }
}
