//! Deterministic O(N) spherical Voronoi/Delaunay neighbor builder for unit-sphere
//! Fibonacci lattices (`N = 1..=36,000`) using latitude-band/longitude spatial buckets
//! and exact gnomonic tangent-plane half-plane clipping.

use std::f64::consts::PI;

use glam::DVec3;
use smallvec::SmallVec;

use crate::mesh_buckets::SpatialBuckets;
use crate::types::{AstroNodeId, SurfaceNodeId};

const SMALL_N_THRESHOLD: usize = 8;
const COPLANAR_TOL: f64 = 1.0e-11;
const EDGE_LEN_SQ_MIN: f64 = 1.0e-22;
const POLY_CLIP_EPS: f64 = 1.0e-12;

#[derive(Debug, Clone, Copy)]
struct PolyVert {
    u: f64,
    v: f64,
    owner: i32,
}

/// Computes the exact great-circle surface distance in km between two unit-sphere points.
pub fn great_circle_distance_km(a: DVec3, b: DVec3, radius_km: f64) -> f64 {
    if !radius_km.is_finite() || radius_km <= 0.0 {
        return 0.0;
    }
    let an = a.normalize_or_zero();
    let bn = b.normalize_or_zero();
    if an.length_squared() < 0.5 || bn.length_squared() < 0.5 {
        return 0.0;
    }
    an.cross(bn).length().atan2(an.dot(bn)) * radius_km
}

/// Builds deterministic, symmetrized, ascending-sorted spherical Voronoi/Delaunay
/// neighbor lists for a unit-sphere lattice (`N = 0..=36,000`).
pub fn build_spherical_voronoi_neighbors(unit_positions: &[DVec3]) -> Vec<Vec<u32>> {
    let n = unit_positions.len();
    if n <= 1 {
        return vec![Vec::new(); n];
    }
    if n < SMALL_N_THRESHOLD {
        return build_small_n_neighbors(unit_positions);
    }

    let buckets = SpatialBuckets::build(unit_positions);
    let base_radius = (1.95 * (4.0 * PI / (n as f64)).sqrt()).min(PI);
    let base_cos = base_radius.cos();
    let base_sin_half = (0.5 * base_radius).sin();

    let mut adj: Vec<Vec<u32>> = vec![Vec::with_capacity(8); n];
    let mut candidates = Vec::with_capacity(48);
    let mut poly = Vec::with_capacity(16);
    let mut next_poly = Vec::with_capacity(16);

    for (i, &p_i) in unit_positions.iter().enumerate() {
        let (e1, e2) = tangent_basis(p_i);
        let (mut radius, mut r_cos, mut sin_half) = (base_radius, base_cos, base_sin_half);
        loop {
            candidates.clear();
            buckets.collect_within_radius(i as u32, p_i, radius, r_cos, sin_half, &mut candidates);
            candidates.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            let (closed, cos_stop) =
                clip_voronoi_cell(e1, e2, unit_positions, &candidates, &mut poly, &mut next_poly);
            if (closed && cos_stop >= r_cos - 1.0e-11) || radius >= PI - 1.0e-9 {
                extract_neighbors(&poly, &mut adj[i]);
                break;
            }
            radius = (radius * 2.0).min(PI);
            r_cos = radius.cos();
            sin_half = (0.5 * radius).sin();
        }
    }

    symmetrize_and_sort(&mut adj);
    adj
}

/// Builds inline `SmallVec<[(SurfaceNodeId, f32); 8]>` neighbor lists with great-circle
/// distances in km for direct hydration into `NodeSpatial.neighbors`.
pub fn build_node_spatial_neighbors(
    body_id: AstroNodeId,
    radius_km: f64,
    unit_positions: &[DVec3],
) -> Vec<SmallVec<[(SurfaceNodeId, f32); 8]>> {
    build_spherical_voronoi_neighbors(unit_positions)
        .into_iter()
        .enumerate()
        .map(|(i, nbrs)| {
            let p_i = unit_positions[i];
            nbrs.into_iter()
                .map(|j| {
                    let dist = great_circle_distance_km(p_i, unit_positions[j as usize], radius_km);
                    (SurfaceNodeId { body_id, node_index: j }, dist as f32)
                })
                .collect()
        })
        .collect()
}

fn build_small_n_neighbors(pts: &[DVec3]) -> Vec<Vec<u32>> {
    let n = pts.len();
    let mut adj = vec![Vec::new(); n];
    if n <= 3 {
        for (i, row) in adj.iter_mut().enumerate() {
            row.extend((0..n as u32).filter(|&j| j as usize != i));
        }
        return adj;
    }

    for a in 0..n {
        for b in (a + 1)..n {
            for c in (b + 1)..n {
                let normal = (pts[b] - pts[a]).cross(pts[c] - pts[a]);
                if normal.length_squared() > 1.0e-18 && is_convex_hull_facet(pts, a, b, c, normal) {
                    for (u, v) in [(a, b), (b, c), (c, a)] {
                        adj[u].push(v as u32);
                        adj[v].push(u as u32);
                    }
                }
            }
        }
    }
    symmetrize_and_sort(&mut adj);
    adj
}

fn is_convex_hull_facet(pts: &[DVec3], a: usize, b: usize, c: usize, normal: DVec3) -> bool {
    let (mut has_pos, mut has_neg) = (false, false);
    for (d, &pd) in pts.iter().enumerate() {
        if d == a || d == b || d == c {
            continue;
        }
        let side = (pd - pts[a]).dot(normal);
        has_pos |= side > COPLANAR_TOL;
        has_neg |= side < -COPLANAR_TOL;
        if has_pos && has_neg {
            return false;
        }
    }
    true
}

#[inline]
fn tangent_basis(p: DVec3) -> (DVec3, DVec3) {
    let ref_axis = if p.z.abs() < 0.9 { DVec3::Z } else { DVec3::X };
    let e1 = ref_axis.cross(p).normalize();
    (e1, p.cross(e1))
}

fn clip_voronoi_cell(
    e1: DVec3,
    e2: DVec3,
    unit_positions: &[DVec3],
    candidates: &[(f64, u32)],
    poly: &mut Vec<PolyVert>,
    next_poly: &mut Vec<PolyVert>,
) -> (bool, f64) {
    let b = 1.0e3;
    poly.clear();
    poly.extend_from_slice(&[
        PolyVert { u: -b, v: -b, owner: -1 },
        PolyVert { u: b, v: -b, owner: -1 },
        PolyVert { u: b, v: b, owner: -1 },
        PolyVert { u: -b, v: b, owner: -1 },
    ]);

    let (mut closed, mut cos_stop) = (false, -1.0);
    for &(dot, j) in candidates {
        if closed && dot < cos_stop - 1.0e-11 {
            break;
        }
        let p_j = unit_positions[j as usize];
        if clip_polygon_half_plane(
            poly,
            next_poly,
            p_j.dot(e1),
            p_j.dot(e2),
            1.0 - dot,
            j.cast_signed(),
        ) {
            std::mem::swap(poly, next_poly);
            (closed, cos_stop) = polygon_closure_bound(poly);
        }
    }
    (closed, cos_stop)
}

#[inline]
fn clip_polygon_half_plane(
    poly: &[PolyVert],
    out: &mut Vec<PolyVert>,
    a: f64,
    b: f64,
    rhs: f64,
    owner_j: i32,
) -> bool {
    let len = poly.len();
    if len == 0 {
        return false;
    }
    let mut dists = [0.0_f64; 32];
    let (mut any_out, mut any_in) = (false, false);
    for (idx, v) in poly.iter().enumerate() {
        let d = a * v.u + b * v.v - rhs;
        if idx < 32 {
            dists[idx] = d;
        }
        any_out |= d > POLY_CLIP_EPS;
        any_in |= d <= POLY_CLIP_EPS;
    }
    if !any_out || !any_in {
        return false;
    }

    out.clear();
    for idx in 0..len {
        let next_idx = if idx + 1 < len { idx + 1 } else { 0 };
        let (curr, next) = (poly[idx], poly[next_idx]);
        let dc = if idx < 32 { dists[idx] } else { a * curr.u + b * curr.v - rhs };
        let dn = if next_idx < 32 { dists[next_idx] } else { a * next.u + b * next.v - rhs };
        match (dc <= 0.0, dn <= 0.0) {
            (true, true) => out.push(curr),
            (true, false) => {
                out.push(curr);
                out.push(intersect_edge(curr, next, dc, dn, owner_j));
            }
            (false, true) => out.push(intersect_edge(curr, next, dc, dn, curr.owner)),
            (false, false) => {}
        }
    }
    true
}

#[inline]
fn intersect_edge(curr: PolyVert, next: PolyVert, dc: f64, dn: f64, owner: i32) -> PolyVert {
    let denom = dc - dn;
    let t = if denom.abs() > 1.0e-18 { (dc / denom).clamp(0.0, 1.0) } else { 0.5 };
    PolyVert {
        u: curr.u + t * (next.u - curr.u),
        v: curr.v + t * (next.v - curr.v),
        owner,
    }
}

#[inline]
fn polygon_closure_bound(poly: &[PolyVert]) -> (bool, f64) {
    let mut closed = !poly.is_empty();
    let mut r_max_sq = 0.0_f64;
    for v in poly {
        closed &= v.owner >= 0;
        r_max_sq = r_max_sq.max(v.u * v.u + v.v * v.v);
    }
    (closed, (1.0 - r_max_sq) / (1.0 + r_max_sq))
}

fn extract_neighbors(poly: &[PolyVert], out: &mut Vec<u32>) {
    let len = poly.len();
    for idx in 0..len {
        let (curr, next) = (poly[idx], poly[(idx + 1) % len]);
        let (du, dv) = (next.u - curr.u, next.v - curr.v);
        if curr.owner >= 0 && du * du + dv * dv > EDGE_LEN_SQ_MIN {
            out.push(curr.owner as u32);
        }
    }
}

fn symmetrize_and_sort(adj: &mut [Vec<u32>]) {
    for i in 0..adj.len() {
        for k in 0..adj[i].len() {
            let nbr = adj[i][k];
            if nbr as usize != i {
                adj[nbr as usize].push(i as u32);
            }
        }
    }
    for (i, row) in adj.iter_mut().enumerate() {
        row.sort_unstable();
        row.dedup();
        row.retain(|&nbr| nbr as usize != i);
    }
}
