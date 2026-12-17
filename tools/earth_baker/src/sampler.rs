//! Deterministic spherical tangent-plane footprint sampler for baking `EarthSeed`.

use std::f64::consts::TAU;

use sim_core::{
    EARTH_NODE_COUNT, EARTH_RADIUS_KM, SurfaceDomain, generate_fibonacci_lattice,
    unit_pos_to_lat_lon_deg,
};
use sim_data::{EarthNodeRecord, EarthSeed};

use crate::raster::{ElevationRaster, RgbRaster};

/// Effective Earth node footprint radius in kilometers (`~63 km` for 32,000 nodes).
pub const DEFAULT_FOOTPRINT_RADIUS_KM: f64 = 63.0;

/// Mountain relief standard-deviation scale in meters used to normalize `ruggedness` to `0.0..=1.0`.
pub const RUGGEDNESS_RELIEF_SCALE_M: f64 = 1_500.0;

/// Arctic / Antarctic polar circle latitude threshold in degrees.
const POLAR_LATITUDE_DEG: f64 = 66.5;

/// High-elevation glacier altitude threshold in meters.
const GLACIER_ELEVATION_M: f32 = 2_500.0;

/// Concentric ring specification `(normalized_radius, sample_count)` for deterministic disk sampling.
const DISK_RINGS: &[(f64, usize)] = &[(0.0, 1), (0.38, 6), (0.70, 12), (0.95, 18)];

/// Parameters controlling footprint-averaged raster sampling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootprintConfig {
    /// Geodesic angular radius of the circular footprint in radians.
    pub angular_radius_rad: f64,
    /// Elevation standard deviation in meters corresponding to `ruggedness = 1.0`.
    pub relief_scale_m: f64,
}

impl Default for FootprintConfig {
    fn default() -> Self {
        Self {
            angular_radius_rad: DEFAULT_FOOTPRINT_RADIUS_KM / EARTH_RADIUS_KM,
            relief_scale_m: RUGGEDNESS_RELIEF_SCALE_M,
        }
    }
}

/// Summary substrate counts computed across a baked `EarthSeed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BakeSummary {
    pub total: usize,
    pub ocean: usize,
    pub land: usize,
    pub cryo: usize,
}

impl BakeSummary {
    /// Tallies substrate domain counts across all records in `seed`.
    pub fn from_seed(seed: &EarthSeed) -> Self {
        let (mut ocean, mut land, mut cryo) = (0usize, 0usize, 0usize);
        for rec in &seed.records {
            match rec.substrate {
                SurfaceDomain::Hydrospheric => ocean += 1,
                SurfaceDomain::Lithic => land += 1,
                SurfaceDomain::Cryospheric => cryo += 1,
                SurfaceDomain::Aerostatic => {}
            }
        }
        Self {
            total: seed.records.len(),
            ocean,
            land,
            cryo,
        }
    }
}

/// Bakes all `EARTH_NODE_COUNT` (32,000) canonical Fibonacci nodes from real GIS rasters.
pub fn bake_earth_seed(
    elevation: &ElevationRaster,
    rgb: &RgbRaster,
    config: FootprintConfig,
) -> EarthSeed {
    let lattice = generate_fibonacci_lattice(EARTH_NODE_COUNT);
    let records = lattice
        .into_iter()
        .map(|unit_pos| {
            let (lat_deg, lon_deg) = unit_pos_to_lat_lon_deg(unit_pos);
            sample_footprint_at_lat_lon(lat_deg, lon_deg, elevation, rgb, config)
        })
        .collect();

    EarthSeed {
        node_count: EARTH_NODE_COUNT,
        records,
    }
}

/// Generates a deterministic synthetic preview `EarthSeed` without external GIS rasters.
pub fn generate_synthetic_preview() -> EarthSeed {
    let lattice = generate_fibonacci_lattice(EARTH_NODE_COUNT);
    let records = lattice
        .into_iter()
        .map(|unit_pos| {
            let (lat_deg, _lon_deg) = unit_pos_to_lat_lon_deg(unit_pos);
            let is_polar = lat_deg.abs() >= 67.0;
            EarthNodeRecord {
                elevation_m: if is_polar { 250.0 } else { -2_000.0 },
                ruggedness: 0.05,
                geo_rgb: if is_polar { [225, 232, 238] } else { [22, 54, 96] },
                substrate: if is_polar {
                    SurfaceDomain::Cryospheric
                } else {
                    SurfaceDomain::Hydrospheric
                },
                land_fraction: if is_polar { 1.0 } else { 0.0 },
            }
        })
        .collect();

    EarthSeed {
        node_count: EARTH_NODE_COUNT,
        records,
    }
}

/// Samples a deterministic geodesic disk centered at `(lat_deg, lon_deg)` across both rasters.
pub fn sample_footprint_at_lat_lon(
    lat_deg: f64,
    lon_deg: f64,
    elevation: &ElevationRaster,
    rgb: &RgbRaster,
    config: FootprintConfig,
) -> EarthNodeRecord {
    let center = lat_lon_deg_to_unit_xyz(lat_deg, lon_deg);
    let (tangent_u, tangent_v) = tangent_basis(center);

    let mut elev_samples = Vec::with_capacity(37);
    let mut rgb_sum = [0.0_f64; 3];
    let mut rgb_count = 0usize;

    for &(norm_r, ring_count) in DISK_RINGS {
        let alpha = norm_r * config.angular_radius_rad;
        let (cos_a, sin_a) = (alpha.cos(), alpha.sin());

        for k in 0..ring_count {
            let phi = TAU * (k as f64) / (ring_count as f64);
            let dir = add3(scale3(tangent_u, phi.cos()), scale3(tangent_v, phi.sin()));
            let sample_unit = normalize3(add3(scale3(center, cos_a), scale3(dir, sin_a)));
            let (s_lat, s_lon) = unit_xyz_to_lat_lon_deg(sample_unit);

            let elev = elevation.sample_lat_lon(s_lat, s_lon);
            if elev.is_finite() {
                elev_samples.push(f64::from(elev));
            }

            let pixel = rgb.sample_lat_lon(s_lat, s_lon);
            rgb_sum[0] += f64::from(pixel[0]);
            rgb_sum[1] += f64::from(pixel[1]);
            rgb_sum[2] += f64::from(pixel[2]);
            rgb_count += 1;
        }
    }

    let (elevation_m, ruggedness, land_fraction) =
        summarize_elevation(&elev_samples, config.relief_scale_m);
    let geo_rgb = average_rgb(rgb_sum, rgb_count);
    let substrate = classify_substrate(lat_deg, elevation_m, land_fraction, geo_rgb);

    EarthNodeRecord {
        elevation_m,
        ruggedness,
        geo_rgb,
        substrate,
        land_fraction,
    }
}

/// Classifies a node's `SurfaceDomain` from latitude, elevation, land fraction, and RGB albedo.
pub fn classify_substrate(
    lat_deg: f64,
    elevation_m: f32,
    land_fraction: f32,
    geo_rgb: [u8; 3],
) -> SurfaceDomain {
    if land_fraction < 0.5 {
        return SurfaceDomain::Hydrospheric;
    }

    let luma = 0.2126 * f64::from(geo_rgb[0])
        + 0.7152 * f64::from(geo_rgb[1])
        + 0.0722 * f64::from(geo_rgb[2]);
    let min_ch = geo_rgb[0].min(geo_rgb[1]).min(geo_rgb[2]);
    let chroma = geo_rgb[0].max(geo_rgb[1]).max(geo_rgb[2]) - min_ch;

    let is_polar_ice =
        lat_deg.abs() >= POLAR_LATITUDE_DEG && luma >= 175.0 && min_ch >= 155 && chroma <= 50;
    let is_glacier =
        elevation_m >= GLACIER_ELEVATION_M && luma >= 200.0 && min_ch >= 185 && chroma <= 40;

    if is_polar_ice || is_glacier {
        SurfaceDomain::Cryospheric
    } else {
        SurfaceDomain::Lithic
    }
}

fn summarize_elevation(samples: &[f64], relief_scale_m: f64) -> (f32, f32, f32) {
    if samples.is_empty() {
        return (0.0, 0.0, 0.0);
    }

    let n = samples.len() as f64;
    let mean = samples.iter().sum::<f64>() / n;
    let variance = samples.iter().map(|&v| (v - mean).powi(2)).sum::<f64>() / n;
    let ruggedness = (variance.sqrt() / relief_scale_m.max(1.0)).clamp(0.0, 1.0) as f32;
    let land_count = samples.iter().filter(|&&v| v >= 0.0).count();
    let land_fraction = (land_count as f64 / n).clamp(0.0, 1.0) as f32;

    (mean as f32, ruggedness, land_fraction)
}

fn average_rgb(sum: [f64; 3], count: usize) -> [u8; 3] {
    if count == 0 {
        return [0, 0, 0];
    }
    let denom = count as f64;
    [
        (sum[0] / denom).round().clamp(0.0, 255.0) as u8,
        (sum[1] / denom).round().clamp(0.0, 255.0) as u8,
        (sum[2] / denom).round().clamp(0.0, 255.0) as u8,
    ]
}

fn lat_lon_deg_to_unit_xyz(lat_deg: f64, lon_deg: f64) -> [f64; 3] {
    let lat_rad = lat_deg.clamp(-90.0, 90.0).to_radians();
    let lon_rad = lon_deg.to_radians();
    let cos_lat = lat_rad.cos();
    [cos_lat * lon_rad.cos(), cos_lat * lon_rad.sin(), lat_rad.sin()]
}

fn unit_xyz_to_lat_lon_deg(v: [f64; 3]) -> (f64, f64) {
    let u = normalize3(v);
    (u[2].clamp(-1.0, 1.0).asin().to_degrees(), u[1].atan2(u[0]).to_degrees())
}

fn tangent_basis(center: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let ref_axis = if center[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let u = normalize3(cross3(ref_axis, center));
    let v = normalize3(cross3(center, u));
    (u, v)
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale3(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn normalize3(a: [f64; 3]) -> [f64; 3] {
    let len = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if len <= f64::EPSILON { [1.0, 0.0, 0.0] } else { [a[0] / len, a[1] / len, a[2] / len] }
}
