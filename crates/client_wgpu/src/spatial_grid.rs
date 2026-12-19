use std::f64::consts::PI;

use glam::DVec3;

/// Per-face grid resolution (`6 * 16 * 16 = 1,536` spatial cells per body).
const GRID_RES: usize = 16;
const TOTAL_CELLS: usize = 6 * GRID_RES * GRID_RES;

/// Conservative max angular radius (rad) from any `16 x 16` cube-face cell center to its corners
/// (strictly above `atan(sqrt(2) / 16) = 0.08816 rad` at the face center).
const CELL_MAX_RADIUS_RAD: f64 = 0.095;

/// Threshold below which direct prefix iteration over `lod_ordered` beats cell filtering.
const DIRECT_SCAN_LOD_THRESHOLD: u32 = 128;

/// Spatial index entry for one canonical Fibonacci `SurfaceNode`.
#[derive(Debug, Clone, Copy)]
pub struct GridNodeEntry {
    pub node_index: u32,
    pub lod_rank: u32,
    pub unit_pos: DVec3,
}

/// Cube-face spatial lookup grid partitioned by progressive LOD rank for `O(1)` surface picking.
#[derive(Debug, Clone)]
pub struct BodySpatialGrid {
    cells: Vec<Vec<GridNodeEntry>>,
    cell_centers: Vec<DVec3>,
    lod_ordered: Vec<GridNodeEntry>,
}

impl BodySpatialGrid {
    /// Builds a cube-face spatial grid from canonical `unit_positions` and their progressive `lod_order`.
    pub fn from_lod_order(unit_positions: &[DVec3], lod_order: &[u32]) -> Self {
        let mut cells: Vec<Vec<GridNodeEntry>> = (0..TOTAL_CELLS).map(|_| Vec::new()).collect();
        let cell_centers = build_cell_centers();
        let mut lod_ordered = Vec::with_capacity(lod_order.len());

        for (rank, &node_index) in lod_order.iter().enumerate() {
            let Some(&unit_pos) = unit_positions.get(node_index as usize) else {
                continue;
            };
            let entry = GridNodeEntry {
                node_index,
                lod_rank: rank as u32,
                unit_pos: unit_pos.normalize_or_zero(),
            };
            let idx = cell_index(entry.unit_pos);
            cells[idx].push(entry);
            lod_ordered.push(entry);
        }

        Self {
            cells,
            cell_centers,
            lod_ordered,
        }
    }

    /// Visits candidate nodes with `lod_rank < visible_lod_count` within `angular_radius_rad`
    /// of `hit_dir_local`, crossing cube-face seams and corners without allocating.
    pub fn query_visible(
        &self,
        hit_dir_local: DVec3,
        angular_radius_rad: f64,
        visible_lod_count: u32,
        mut visit: impl FnMut(&GridNodeEntry),
    ) {
        if visible_lod_count == 0 || self.lod_ordered.is_empty() {
            return;
        }

        let limit = (visible_lod_count as usize).min(self.lod_ordered.len());
        if visible_lod_count <= DIRECT_SCAN_LOD_THRESHOLD {
            for entry in &self.lod_ordered[..limit] {
                visit(entry);
            }
            return;
        }

        let dir = hit_dir_local.normalize_or_zero();
        if !dir.is_finite() || dir.length_squared() < 0.5 || !angular_radius_rad.is_finite() {
            return;
        }

        let cos_thresh = (angular_radius_rad.max(0.0) + CELL_MAX_RADIUS_RAD)
            .min(PI)
            .cos();

        for (cell, &cell_center) in self.cells.iter().zip(&self.cell_centers) {
            if cell.is_empty() || cell_center.dot(dir) < cos_thresh {
                continue;
            }
            // Entries in each cell are inserted in strictly increasing `lod_rank` order.
            for entry in cell {
                if entry.lod_rank >= visible_lod_count {
                    break;
                }
                visit(entry);
            }
        }
    }
}

fn build_cell_centers() -> Vec<DVec3> {
    let mut centers = Vec::with_capacity(TOTAL_CELLS);
    for face in 0..6 {
        for iv in 0..GRID_RES {
            let v_mid = ((iv as f64 + 0.5) / GRID_RES as f64) * 2.0 - 1.0;
            for iu in 0..GRID_RES {
                let u_mid = ((iu as f64 + 0.5) / GRID_RES as f64) * 2.0 - 1.0;
                centers.push(cube_face_dir(face, u_mid, v_mid));
            }
        }
    }
    centers
}

fn cube_face_dir(face: usize, u: f64, v: f64) -> DVec3 {
    let raw = match face {
        0 => DVec3::new(1.0, -v, -u),
        1 => DVec3::new(-1.0, -v, u),
        2 => DVec3::new(u, 1.0, v),
        3 => DVec3::new(u, -1.0, -v),
        4 => DVec3::new(u, -v, 1.0),
        _ => DVec3::new(u, v, -1.0),
    };
    raw.normalize()
}

fn cell_index(dir: DVec3) -> usize {
    let (face, u, v) = cube_face_uv(dir);
    let max_idx = (GRID_RES - 1).cast_signed();
    let iu = (((u * 0.5 + 0.5) * GRID_RES as f64).floor() as isize).clamp(0, max_idx) as usize;
    let iv = (((v * 0.5 + 0.5) * GRID_RES as f64).floor() as isize).clamp(0, max_idx) as usize;
    (face * GRID_RES + iv) * GRID_RES + iu
}

fn cube_face_uv(dir: DVec3) -> (usize, f64, f64) {
    let ax = dir.x.abs();
    let ay = dir.y.abs();
    let az = dir.z.abs();

    if ax >= ay && ax >= az {
        let denom = ax.max(1.0e-12);
        if dir.x >= 0.0 {
            (0, -dir.z / denom, -dir.y / denom)
        } else {
            (1, dir.z / denom, -dir.y / denom)
        }
    } else if ay >= ax && ay >= az {
        let denom = ay.max(1.0e-12);
        if dir.y >= 0.0 {
            (2, dir.x / denom, dir.z / denom)
        } else {
            (3, dir.x / denom, -dir.z / denom)
        }
    } else {
        let denom = az.max(1.0e-12);
        if dir.z >= 0.0 {
            (4, dir.x / denom, -dir.y / denom)
        } else {
            (5, dir.x / denom, dir.y / denom)
        }
    }
}
