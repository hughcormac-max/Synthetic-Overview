use glam::{DQuat, DVec3, Vec2};
use sim_core::{AstroNodeId, SurfaceNodeId};

use crate::camera::RteCamera;
use crate::spatial_grid::BodySpatialGrid;

/// Result of an accurate `f64` cursor pick against the 3D scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickTarget {
    SurfaceNode(SurfaceNodeId),
    AstroBeacon(AstroNodeId),
}

/// Configuration for `f64` analytical ray-sphere + screen-space pixel verification picking.
#[derive(Debug, Clone, Copy)]
pub struct PickConfig {
    pub pick_radius_px: f32,
    pub limb_margin_px: f32,
}

impl Default for PickConfig {
    fn default() -> Self {
        Self {
            pick_radius_px: 10.0,
            limb_margin_px: 4.0,
        }
    }
}

/// Double-precision world ray originating from the camera eye.
#[derive(Debug, Clone, Copy)]
pub struct Ray64 {
    pub origin_km: DVec3,
    pub dir: DVec3,
}

/// Read-only per-body snapshot supplied to `pick_scene`.
#[derive(Debug, Clone, Copy)]
pub struct PickBodyRef<'a> {
    pub id: AstroNodeId,
    pub center_km: DVec3,
    pub radius_km: f64,
    pub orientation: DQuat,
    pub visible_lod_count: u32,
    pub spatial_grid: &'a BodySpatialGrid,
}

/// Deterministic body orientation combining axial obliquity and sidereal spin (`+Z` North).
pub fn body_orientation(axial_tilt_rad: f64, spin_angle_rad: f64) -> DQuat {
    DQuat::from_rotation_x(axial_tilt_rad) * DQuat::from_rotation_z(spin_angle_rad)
}

/// Analytical `f64` ray-sphere intersection returning the nearest non-negative hit distance `t`.
pub fn ray_sphere_intersect(ray: Ray64, center_km: DVec3, radius_km: f64) -> Option<f64> {
    if radius_km <= 0.0 {
        return None;
    }
    let oc = ray.origin_km - center_km;
    let b = oc.dot(ray.dir);
    let c = oc.length_squared() - radius_km * radius_km;
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let sqrt_disc = disc.sqrt();
    let t_near = -b - sqrt_disc;
    if t_near >= 0.0 {
        return Some(t_near);
    }
    let t_far = -b + sqrt_disc;
    if t_far >= 0.0 { Some(0.0) } else { None }
}

struct SphereCandidate {
    body_idx: usize,
    t_sort: f64,
    exact_t: Option<f64>,
    t_closest: f64,
    px_to_km: f64,
}

/// Performs depth-occluded `f64` analytical picking across all bodies and visible `SurfaceNode`s.
pub fn pick_scene(
    cursor_px: Vec2,
    viewport_px: Vec2,
    camera: &RteCamera,
    bodies: &[PickBodyRef<'_>],
    config: PickConfig,
) -> Option<PickTarget> {
    let ray = camera.screen_to_ray64(cursor_px, viewport_px);
    let eye_km = camera.eye_pos_km();
    let tan_half_fov = (f64::from(camera.fov_y_rad) * 0.5).tan();
    let inv_vh = 1.0 / f64::from(viewport_px.y.max(1.0));

    let mut candidates = collect_sphere_candidates(ray, bodies, config, tan_half_fov, inv_vh);
    candidates.sort_by(|a, b| a.t_sort.total_cmp(&b.t_sort));

    let mut nearest_occluder_t = f64::INFINITY;
    for cand in &candidates {
        if cand.t_sort > nearest_occluder_t {
            break;
        }
        let body = &bodies[cand.body_idx];
        if body.visible_lod_count > 0 {
            if let Some(hit) = pick_body_surface_node(
                body,
                cand,
                ray,
                eye_km,
                cursor_px,
                viewport_px,
                camera,
                config,
            ) {
                return Some(hit);
            }
        } else if let Some(screen_px) =
            camera.project_world_to_screen_px(body.center_km, viewport_px)
            && (screen_px - cursor_px).length() <= config.pick_radius_px
        {
            return Some(PickTarget::AstroBeacon(body.id));
        }

        if let Some(exact_t) = cand.exact_t {
            nearest_occluder_t = nearest_occluder_t.min(exact_t);
        }
    }

    pick_beacon_fallback(
        cursor_px,
        viewport_px,
        camera,
        bodies,
        config,
        nearest_occluder_t,
    )
}

fn collect_sphere_candidates(
    ray: Ray64,
    bodies: &[PickBodyRef<'_>],
    config: PickConfig,
    tan_half_fov: f64,
    inv_vh: f64,
) -> Vec<SphereCandidate> {
    let mut candidates = Vec::new();
    for (body_idx, body) in bodies.iter().enumerate() {
        let oc = ray.origin_km - body.center_km;
        let t_closest = -oc.dot(ray.dir);
        if t_closest + body.radius_km < 0.0 {
            continue;
        }

        let px_to_km = t_closest.max(1.0) * 2.0 * tan_half_fov * inv_vh;
        let exact_t = ray_sphere_intersect(ray, body.center_km, body.radius_km);
        let r_eff = body.radius_km + px_to_km * f64::from(config.limb_margin_px.max(0.0));
        let Some(limb_t) = ray_sphere_intersect(ray, body.center_km, r_eff) else {
            continue;
        };

        candidates.push(SphereCandidate {
            body_idx,
            t_sort: exact_t.unwrap_or(limb_t),
            exact_t,
            t_closest,
            px_to_km,
        });
    }
    candidates
}

#[allow(clippy::too_many_arguments)]
fn pick_body_surface_node(
    body: &PickBodyRef<'_>,
    cand: &SphereCandidate,
    ray: Ray64,
    eye_km: DVec3,
    cursor_px: Vec2,
    viewport_px: Vec2,
    camera: &RteCamera,
    config: PickConfig,
) -> Option<PickTarget> {
    let hit_point = match cand.exact_t {
        Some(t) => ray.origin_km + ray.dir * t,
        None => ray.origin_km + ray.dir * cand.t_closest.max(0.0),
    };
    let hit_dir_world = (hit_point - body.center_km).normalize_or_zero();
    if hit_dir_world.length_squared() < 0.5 {
        return None;
    }

    let hit_dir_local = body.orientation.conjugate() * hit_dir_world;
    let cos_inc = hit_dir_world.dot(-ray.dir).max(0.15);
    let km_radius = cand.px_to_km * f64::from(config.pick_radius_px);
    let angular_rad = (km_radius / (body.radius_km.max(1.0) * cos_inc)).clamp(0.06, 0.9);

    let mut best: Option<(u32, f32)> = None;
    body.spatial_grid.query_visible(
        hit_dir_local,
        angular_rad,
        body.visible_lod_count,
        |entry| {
            let n_world = body.orientation * entry.unit_pos;
            let node_world = body.center_km + n_world * body.radius_km;
            if n_world.dot(eye_km - node_world) < 0.0 {
                return;
            }
            let Some(screen_px) = camera.project_world_to_screen_px(node_world, viewport_px) else {
                return;
            };
            let px_dist = (screen_px - cursor_px).length();
            if px_dist <= config.pick_radius_px && best.is_none_or(|(_, d)| px_dist < d) {
                best = Some((entry.node_index, px_dist));
            }
        },
    );

    best.map(|(node_index, _)| {
        PickTarget::SurfaceNode(SurfaceNodeId {
            body_id: body.id,
            node_index,
        })
    })
}

fn pick_beacon_fallback(
    cursor_px: Vec2,
    viewport_px: Vec2,
    camera: &RteCamera,
    bodies: &[PickBodyRef<'_>],
    config: PickConfig,
    nearest_occluder_t: f64,
) -> Option<PickTarget> {
    let eye_km = camera.eye_pos_km();
    let mut best: Option<(AstroNodeId, f32, f64)> = None;

    for body in bodies {
        if body.visible_lod_count > 0 {
            continue;
        }
        let dist_km = (body.center_km - eye_km).length();
        if dist_km > nearest_occluder_t {
            continue;
        }
        let Some(screen_px) = camera.project_world_to_screen_px(body.center_km, viewport_px) else {
            continue;
        };
        let px_dist = (screen_px - cursor_px).length();
        if px_dist <= config.pick_radius_px {
            let better = match best {
                None => true,
                Some((_, best_px, best_dist)) => {
                    px_dist < best_px - 0.5
                        || ((px_dist - best_px).abs() <= 0.5 && dist_km < best_dist)
                }
            };
            if better {
                best = Some((body.id, px_dist, dist_km));
            }
        }
    }

    best.map(|(id, _, _)| PickTarget::AstroBeacon(id))
}

#[cfg(test)]
#[path = "picking_tests.rs"]
mod tests;
