use std::f64::consts::{PI, TAU};

use bytemuck::{Pod, Zeroable};
use glam::DVec3;

use crate::renderer::PointInstance;

/// Vertex for the procedural Pass 1 unit occlusion sphere.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct SphereVertex {
    pub unit_pos: [f32; 3],
}

/// Per-body instance for the Pass 1 invisible depth-only occlusion sphere.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct OccluderInstance {
    pub center_rte: [f32; 3],
    pub radius_km: f32,
}

/// Indexed procedural unit sphere mesh (`+Z` North Pole, CCW outward faces).
#[derive(Debug, Clone)]
pub struct UnitSphereMesh {
    pub vertices: Vec<SphereVertex>,
    pub indices: Vec<u32>,
}

/// Generates a unit sphere (`radius = 1.0`) with outward CCW winding (`+Z` North Pole).
pub fn generate_unit_sphere(stacks: u32, slices: u32) -> UnitSphereMesh {
    let stacks = stacks.max(6);
    let slices = slices.max(12);

    let mut vertices = Vec::with_capacity(((stacks + 1) * (slices + 1)) as usize);
    for r in 0..=stacks {
        let phi = PI * (f64::from(r) / f64::from(stacks));
        let sin_phi = phi.sin();
        let cos_phi = phi.cos();
        for c in 0..=slices {
            let theta = TAU * (f64::from(c) / f64::from(slices));
            let x = (sin_phi * theta.cos()) as f32;
            let y = (sin_phi * theta.sin()) as f32;
            let z = cos_phi as f32;
            vertices.push(SphereVertex {
                unit_pos: [x, y, z],
            });
        }
    }

    let stride = slices + 1;
    let mut indices = Vec::with_capacity((stacks * slices * 6) as usize);
    for r in 0..stacks {
        for c in 0..slices {
            let a = r * stride + c;
            let b = (r + 1) * stride + c;
            let c_idx = (r + 1) * stride + (c + 1);
            let d = r * stride + (c + 1);

            if r > 0 {
                indices.extend_from_slice(&[a, b, d]);
            }
            if r + 1 < stacks {
                indices.extend_from_slice(&[b, c_idx, d]);
            }
        }
    }

    UnitSphereMesh { vertices, indices }
}

/// Appends adaptive scale-snapped ecliptic plane (`z = 0`) reference grid dots.
pub fn append_ecliptic_grid_dots(
    out: &mut Vec<PointInstance>,
    focus_pos_km: DVec3,
    eye_pos_km: DVec3,
    camera_distance_km: f64,
) {
    let log_scale = (camera_distance_km.max(1_000.0) * 0.18).log10().floor();
    let spacing_km = 10.0_f64.powf(log_scale).max(1_000.0);
    let half_count: i32 = 12;

    let origin_x = (focus_pos_km.x / spacing_km).round() * spacing_km;
    let origin_y = (focus_pos_km.y / spacing_km).round() * spacing_km;
    let max_radius = spacing_km * f64::from(half_count) * 1.05;

    for iy in -half_count..=half_count {
        for ix in -half_count..=half_count {
            let wx = origin_x + f64::from(ix) * spacing_km;
            let wy = origin_y + f64::from(iy) * spacing_km;
            let dx = wx - focus_pos_km.x;
            let dy = wy - focus_pos_km.y;
            let radial = (dx * dx + dy * dy).sqrt();
            if radial > max_radius {
                continue;
            }

            let fade = (1.0 - (radial / max_radius)).clamp(0.0, 1.0) as f32;
            let is_major = ix % 4 == 0 && iy % 4 == 0;
            let alpha = fade * if is_major { 0.32 } else { 0.16 };
            if alpha < 0.02 {
                continue;
            }

            let pos_rte = (DVec3::new(wx, wy, 0.0) - eye_pos_km).as_vec3();
            out.push(PointInstance {
                pos_rte: pos_rte.to_array(),
                size_px: if is_major { 2.4 } else { 1.7 },
                normal_world: [0.0, 0.0, 0.0],
                node_id: 0,
                color_rgba: [0.58, 0.61, 0.64, alpha],
            });
        }
    }
}

/// Appends vertical drop-line dots connecting a body at `(x, y, z)` to `(x, y, 0)` on the ecliptic.
pub fn append_drop_line_dots(
    out: &mut Vec<PointInstance>,
    body_pos_km: DVec3,
    eye_pos_km: DVec3,
    dot_count: usize,
    color_rgba: [f32; 4],
) {
    if body_pos_km.z.abs() < 1.0 || dot_count == 0 {
        return;
    }

    let steps = dot_count.clamp(4, 32);
    for idx in 0..=steps {
        let t = idx as f64 / steps as f64;
        let world_pos = DVec3::new(body_pos_km.x, body_pos_km.y, body_pos_km.z * (1.0 - t));
        let pos_rte = (world_pos - eye_pos_km).as_vec3();
        let is_foot = idx == steps;
        out.push(PointInstance {
            pos_rte: pos_rte.to_array(),
            size_px: if is_foot { 2.8 } else { 1.6 },
            normal_world: [0.0, 0.0, 0.0],
            node_id: 0,
            color_rgba: [
                color_rgba[0],
                color_rgba[1],
                color_rgba[2],
                if is_foot {
                    (color_rgba[3] * 1.4).min(0.85)
                } else {
                    color_rgba[3]
                },
            ],
        });
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    #[test]
    fn unit_sphere_triangles_have_outward_ccw_winding() {
        let mesh = generate_unit_sphere(12, 24);
        assert!(!mesh.indices.is_empty());
        assert_eq!(mesh.indices.len() % 3, 0);

        for tri in mesh.indices.chunks_exact(3) {
            let a = Vec3::from(mesh.vertices[tri[0] as usize].unit_pos);
            let b = Vec3::from(mesh.vertices[tri[1] as usize].unit_pos);
            let c = Vec3::from(mesh.vertices[tri[2] as usize].unit_pos);
            let normal = (b - a).cross(c - a);
            let centroid = (a + b + c) / 3.0;
            assert!(
                normal.dot(centroid) > 0.0,
                "triangle winding must face outward: normal={normal:?}, centroid={centroid:?}"
            );
        }
    }
}
