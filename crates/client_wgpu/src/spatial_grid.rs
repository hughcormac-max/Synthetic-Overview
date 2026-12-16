use glam::DVec3;

/// Per-face grid resolution (`6 * 16 * 16 = 1,536` spatial cells per body).
const GRID_RES: usize = 16;
const TOTAL_CELLS: usize = 6 * GRID_RES * GRID_RES;

/// Threshold below which direct prefix iteration over `lod_ordered` beats cell sampling.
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
    lod_ordered: Vec<GridNodeEntry>,
}

impl BodySpatialGrid {
    /// Builds a cube-face spatial grid from canonical `unit_positions` and their progressive `lod_order`.
    pub fn from_lod_order(unit_positions: &[DVec3], lod_order: &[u32]) -> Self {
        let mut cells: Vec<Vec<GridNodeEntry>> = (0..TOTAL_CELLS).map(|_| Vec::new()).collect();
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

        Self { cells, lod_ordered }
    }

    /// Visits candidate nodes with `lod_rank < visible_lod_count` within `angular_radius_rad`
    /// of `hit_dir_local`, crossing cube-face seams smoothly without allocating.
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
        if dir.length_squared() < 0.5 {
            return;
        }

        let (t1, t2) = tangent_basis(dir);
        let cell_step = 1.4 / GRID_RES as f64;
        let half_steps = ((angular_radius_rad / cell_step).ceil() as i32).clamp(1, 5);
        let mut visited = [false; TOTAL_CELLS];

        for iy in -half_steps..=half_steps {
            for ix in -half_steps..=half_steps {
                let sample =
                    (dir + t1 * (f64::from(ix) * cell_step) + t2 * (f64::from(iy) * cell_step))
                        .normalize();
                let idx = cell_index(sample);
                if visited[idx] {
                    continue;
                }
                visited[idx] = true;

                // Entries in each cell are inserted in strictly increasing `lod_rank` order.
                for entry in &self.cells[idx] {
                    if entry.lod_rank >= visible_lod_count {
                        break;
                    }
                    visit(entry);
                }
            }
        }
    }
}

fn tangent_basis(dir: DVec3) -> (DVec3, DVec3) {
    let ref_axis = if dir.z.abs() < 0.9 {
        DVec3::Z
    } else {
        DVec3::X
    };
    let t1 = dir.cross(ref_axis).normalize();
    let t2 = dir.cross(t1).normalize();
    (t1, t2)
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
