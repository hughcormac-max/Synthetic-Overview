use std::f64::consts::PI;

use glam::DVec3;

use crate::types::BodyTier;

/// Reference Earth mean radius in km.
pub const EARTH_RADIUS_KM: f64 = 6_371.0;

/// Host star photosphere telemetry node count (`BodyTier::Star`).
pub const STAR_NODE_COUNT: u32 = 36_000;

/// Committed Earth homeworld surface node count (`BodyTier::Homeworld`, `~126 km` spacing).
pub const EARTH_NODE_COUNT: u32 = 32_000;

/// Primary expansion worlds, Venus, and gas/ice giants (`BodyTier::PrimaryWorld`).
pub const PRIMARY_WORLD_NODE_COUNT: u32 = 12_000;

/// Secondary moons and dwarf planets (`BodyTier::SecondaryBody`).
pub const SECONDARY_BODY_NODE_COUNT: u32 = 2_500;

/// Maximum node cap for small bodies (`BodyTier::SmallBody`).
pub const SMALL_BODY_MAX_NODES: u32 = 50;

/// Maximum surface node count across all tiers (`STAR_NODE_COUNT = 36,000`).
pub const MAX_SURFACE_NODES: u32 = STAR_NODE_COUNT;

/// Physical minimum surface node footprint area in km^2 (`~15 km x 15 km`).
pub const MIN_NODE_AREA_KM2: f64 = 220.0;

/// Golden angle in radians: `pi * (3 - sqrt(5))`.
pub const GOLDEN_ANGLE_RAD: f64 = 2.399_963_229_728_653_3;

/// Computes the `BodyTier::SmallBody` Fibonacci node count from physical surface area:
/// `clamp(round(4 * pi * R_km^2 / 220), 1, 50)`.
pub fn small_body_node_count(radius_km: f64) -> u32 {
    if !radius_km.is_finite() || radius_km <= 0.0 {
        return 1;
    }

    let area_km2 = 4.0 * PI * radius_km * radius_km;
    (area_km2 / MIN_NODE_AREA_KM2)
        .round()
        .clamp(1.0, f64::from(SMALL_BODY_MAX_NODES)) as u32
}

/// Resolves the canonical Fibonacci `SurfaceNode` count for a body's `BodyTier` and `radius_km`.
pub fn tier_node_count(tier: BodyTier, radius_km: f64) -> u32 {
    match tier {
        BodyTier::Star => STAR_NODE_COUNT,
        BodyTier::Homeworld => EARTH_NODE_COUNT,
        BodyTier::PrimaryWorld => PRIMARY_WORLD_NODE_COUNT,
        BodyTier::SecondaryBody => SECONDARY_BODY_NODE_COUNT,
        BodyTier::SmallBody => small_body_node_count(radius_km),
    }
}

/// Deterministic unit-sphere position (`+Z` North Pole) for `node_index` in `0..total_nodes`.
///
/// Uses `theta = golden_angle * i`, `z = 1 - 2 * (i + 0.5) / N`, `r = sqrt(1 - z^2)`.
pub fn fibonacci_unit_pos(node_index: u32, total_nodes: u32) -> DVec3 {
    debug_assert!(total_nodes > 0 && node_index < total_nodes);
    let n = f64::from(total_nodes.max(1));
    let i = f64::from(node_index.min(total_nodes.saturating_sub(1)));

    let z = (1.0 - 2.0 * (i + 0.5) / n).clamp(-1.0, 1.0);
    let r = (1.0 - z * z).max(0.0).sqrt();
    let theta = GOLDEN_ANGLE_RAD * i;

    DVec3::new(r * theta.cos(), r * theta.sin(), z)
}

/// Converts a `+Z`-North unit sphere vector to `(lat_deg, lon_deg)`.
/// `lat_deg` is in `[-90, +90]`, `lon_deg` is in `[-180, +180]`.
pub fn unit_pos_to_lat_lon_deg(unit_pos: DVec3) -> (f64, f64) {
    let p = unit_pos.normalize_or_zero();
    let lat_deg = p.z.clamp(-1.0, 1.0).asin().to_degrees();
    let lon_deg = p.y.atan2(p.x).to_degrees();
    (lat_deg, lon_deg)
}

/// Generates the full canonical Fibonacci lattice (`0..total_nodes`).
pub fn generate_fibonacci_lattice(total_nodes: u32) -> Vec<DVec3> {
    (0..total_nodes)
        .map(|i| fibonacci_unit_pos(i, total_nodes))
        .collect()
}

const MAX_QUADTREE_DEPTH: usize = 20;

#[derive(Debug, Clone, Copy)]
struct CubePoint {
    idx: u32,
    s: f32,
    t: f32,
}

#[derive(Debug, Clone, Copy)]
struct QuadCell {
    start: usize,
    end: usize,
    s0: f32,
    s1: f32,
    t0: f32,
    t1: f32,
}

/// Projects a unit-sphere vector onto one of 6 cube faces (`0..6`) with coordinates
/// `(s, t)` in `[0.0, 1.0]^2` using a branch-light cube-map projection.
fn project_to_cube_face(unit_pos: DVec3) -> (usize, f32, f32) {
    let ax = unit_pos.x.abs();
    let ay = unit_pos.y.abs();
    let az = unit_pos.z.abs();
    let max_axis = ax.max(ay).max(az);
    if !max_axis.is_finite() || max_axis == 0.0 {
        return (0, 0.5, 0.5);
    }

    let (face, u, v) = if ax >= ay && ax >= az {
        if unit_pos.x >= 0.0 {
            (0, unit_pos.y / ax, unit_pos.z / ax)
        } else {
            (1, -unit_pos.y / ax, unit_pos.z / ax)
        }
    } else if ay >= az {
        if unit_pos.y >= 0.0 {
            (2, -unit_pos.x / ay, unit_pos.z / ay)
        } else {
            (3, unit_pos.x / ay, unit_pos.z / ay)
        }
    } else if unit_pos.z >= 0.0 {
        (4, unit_pos.x / az, unit_pos.y / az)
    } else {
        (5, unit_pos.x / az, -unit_pos.y / az)
    };

    let s = ((u + 1.0) * 0.5).clamp(0.0, 1.0) as f32;
    let t = ((v + 1.0) * 0.5).clamp(0.0, 1.0) as f32;
    (face, s, t)
}

fn build_face_buckets(unit_positions: &[DVec3]) -> (Vec<CubePoint>, Vec<QuadCell>) {
    let mut face_counts = [0usize; 6];
    let mut faces = Vec::with_capacity(unit_positions.len());
    let mut scratch = Vec::with_capacity(unit_positions.len());

    for (idx, &pos) in unit_positions.iter().enumerate() {
        let (face, s, t) = project_to_cube_face(pos);
        face_counts[face] += 1;
        faces.push(face as u8);
        scratch.push(CubePoint {
            idx: idx as u32,
            s,
            t,
        });
    }

    let mut offsets = [0usize; 6];
    for face in 1..6 {
        offsets[face] = offsets[face - 1] + face_counts[face - 1];
    }

    let zero_pt = CubePoint {
        idx: 0,
        s: 0.0,
        t: 0.0,
    };
    let mut points = vec![zero_pt; unit_positions.len()];
    let mut write_pos = offsets;
    for (face_u8, pt) in faces.into_iter().zip(scratch) {
        let face = usize::from(face_u8);
        points[write_pos[face]] = pt;
        write_pos[face] += 1;
    }

    let roots = (0..6)
        .filter(|&face| face_counts[face] > 0)
        .map(|face| QuadCell {
            start: offsets[face],
            end: offsets[face] + face_counts[face],
            s0: 0.0,
            s1: 1.0,
            t0: 0.0,
            t1: 1.0,
        })
        .collect();

    (points, roots)
}

fn pick_center_representative(slice: &[CubePoint], sc: f32, tc: f32) -> usize {
    let mut best_pos = 0usize;
    let mut best_key = (u32::MAX, u32::MAX);

    for (pos, pt) in slice.iter().enumerate() {
        let ds = pt.s - sc;
        let dt = pt.t - tc;
        // Non-negative finite f32 bit patterns preserve exact numeric ordering.
        let key = ((ds * ds + dt * dt).to_bits(), pt.idx);
        if key < best_key {
            best_pos = pos;
            best_key = key;
        }
    }
    best_pos
}

fn partition_by<F>(slice: &mut [CubePoint], pred: F) -> usize
where
    F: Fn(&CubePoint) -> bool,
{
    let mut left = 0usize;
    let mut right = slice.len();
    while left < right {
        while left < right && pred(&slice[left]) {
            left += 1;
        }
        while left < right && !pred(&slice[right - 1]) {
            right -= 1;
        }
        if left < right {
            right -= 1;
            slice.swap(left, right);
            left += 1;
        }
    }
    left
}

fn subdivide_cell(pts: &mut [CubePoint], cell: QuadCell, next_q: &mut [Vec<QuadCell>; 4]) {
    let rem_start = cell.start + 1;
    if rem_start >= cell.end {
        return;
    }
    let sc = 0.5 * (cell.s0 + cell.s1);
    let tc = 0.5 * (cell.t0 + cell.t1);

    let mid_s = rem_start + partition_by(&mut pts[rem_start..cell.end], |p| p.s < sc);
    let q0_end = rem_start + partition_by(&mut pts[rem_start..mid_s], |p| p.t < tc);
    let q3_end = mid_s + partition_by(&mut pts[mid_s..cell.end], |p| p.t < tc);

    // Diagonal-first quadrant order (BL, TR, TL, BR) spreads mid-level prefixes evenly.
    let children = [
        (rem_start, q0_end, cell.s0, sc, cell.t0, tc),
        (q3_end, cell.end, sc, cell.s1, tc, cell.t1),
        (q0_end, mid_s, cell.s0, sc, tc, cell.t1),
        (mid_s, q3_end, sc, cell.s1, cell.t0, tc),
    ];

    for (q_idx, (start, end, s0, s1, t0, t1)) in children.into_iter().enumerate() {
        if start < end {
            next_q[q_idx].push(QuadCell {
                start,
                end,
                s0,
                s1,
                t0,
                t1,
            });
        }
    }
}

/// Computes a deterministic progressive spatial permutation of `0..unit_positions.len()`
/// using a level-interleaved BFS Cube-Face Quadtree so any prefix `order[0..k]` evenly
/// covers the sphere with zero polar clustering and zero spiral banding.
pub fn compute_progressive_lod_order(unit_positions: &[DVec3]) -> Vec<u32> {
    if unit_positions.len() <= 1 {
        return (0..unit_positions.len() as u32).collect();
    }

    let (mut pts, mut current_level) = build_face_buckets(unit_positions);
    let mut order = Vec::with_capacity(unit_positions.len());
    let mut next_q: [Vec<QuadCell>; 4] = Default::default();
    let mut depth = 0usize;

    while !current_level.is_empty() {
        for &cell in &current_level {
            if cell.end - cell.start == 1 {
                order.push(pts[cell.start].idx);
            } else if depth >= MAX_QUADTREE_DEPTH {
                pts[cell.start..cell.end].sort_unstable_by_key(|p| p.idx);
                for pt in &pts[cell.start..cell.end] {
                    order.push(pt.idx);
                }
            } else {
                let sc = 0.5 * (cell.s0 + cell.s1);
                let tc = 0.5 * (cell.t0 + cell.t1);
                let best_rel = pick_center_representative(&pts[cell.start..cell.end], sc, tc);
                pts.swap(cell.start, cell.start + best_rel);
                order.push(pts[cell.start].idx);
                subdivide_cell(&mut pts, cell, &mut next_q);
            }
        }

        current_level.clear();
        for bucket in &mut next_q {
            current_level.append(bucket);
        }
        depth += 1;
    }

    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_node_counts_match_canonical_reference_bodies() {
        assert_eq!(tier_node_count(BodyTier::Star, 696_340.0), 36_000);
        assert_eq!(tier_node_count(BodyTier::Homeworld, 6_371.0), 32_000);
        assert_eq!(tier_node_count(BodyTier::PrimaryWorld, 3_389.5), 12_000);
        assert_eq!(tier_node_count(BodyTier::SecondaryBody, 252.1), 2_500);
        assert_eq!(tier_node_count(BodyTier::SmallBody, 2.0), 1); // Comet 67P
        assert_eq!(tier_node_count(BodyTier::SmallBody, 6.2), 2); // Deimos
        assert_eq!(tier_node_count(BodyTier::SmallBody, 11.0), 7); // Phobos
        assert_eq!(tier_node_count(BodyTier::SmallBody, 111.0), 50); // Psyche cap
    }
}
