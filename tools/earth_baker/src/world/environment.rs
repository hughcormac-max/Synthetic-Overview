//! Deterministic local environmental & 9-slot crustal deposit derivation from `EarthSeed`.

use sim_core::SurfaceDomain;
use sim_data::EarthNodeRecord;

/// Local physical environment multipliers derived for a single `EarthWorldNodeRecord`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DerivedEnvironment {
    pub biosphere_fertility: f32,
    pub local_insolation_factor: f32,
    pub geothermal_kinetic_potential: f32,
    pub wind_capacity_factor: f32,
    pub hydro_potential: f32,
    /// `volatiles[0..4]`, `ores[4..8]`, `coal[8]`.
    pub deposit_grades: [f32; 9],
}

/// Derives deterministic environmental factors and 9-slot deposit grades for one Fibonacci node.
pub fn derive_node_environment(node_index: u32, lat_deg: f64, rec: &EarthNodeRecord) -> DerivedEnvironment {
    let is_land = rec.substrate == SurfaceDomain::Lithic;
    let abs_lat = lat_deg.abs();
    let cos_lat = lat_deg.to_radians().cos().max(0.0) as f32;
    let local_insolation_factor = (0.35 + 0.65 * cos_lat).clamp(0.2, 1.0);

    let biosphere_fertility = if is_land {
        let green = f32::from(rec.geo_rgb[1]) - 0.5 * (f32::from(rec.geo_rgb[0]) + f32::from(rec.geo_rgb[2]));
        let green_norm = ((green + 20.0) / 80.0).clamp(0.0, 1.0);
        let lat_mod = (1.0 - (abs_lat as f32 - 15.0).max(0.0) / 70.0).clamp(0.1, 1.0);
        let elev_mod = (1.0 - rec.elevation_m.max(0.0) / 4_500.0).clamp(0.1, 1.0);
        (green_norm * lat_mod * elev_mod).clamp(0.05, 1.0)
    } else {
        0.0
    };

    let wind_capacity_factor = (0.20 + 0.35 * ((abs_lat as f32) / 60.0).clamp(0.0, 1.0)
        + if rec.substrate == SurfaceDomain::Hydrospheric { 0.15 } else { 0.0 })
    .clamp(0.15, 0.70);

    let hydro_potential = if is_land {
        (0.5 * rec.ruggedness + 0.5 * biosphere_fertility).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let geothermal_kinetic_potential = if is_land {
        (0.6 * rec.ruggedness).clamp(0.05, 0.95)
    } else {
        0.0
    };

    let h = hash_u32(node_index);
    let deposit_grades = if is_land {
        let slot = |shift: u32, base: f32| -> f32 {
            let v = ((h >> shift) & 0xFF) as f32 / 255.0;
            (base + 0.9 * v).clamp(0.0, 1.8)
        };
        [
            0.90,
            slot(0, 0.15),
            slot(4, 0.10),
            slot(8, 0.05),
            0.95,
            slot(12, 0.20),
            slot(16, 0.10),
            slot(20, 0.08),
            slot(24, 0.18),
        ]
    } else {
        [0.0; 9]
    };

    DerivedEnvironment {
        biosphere_fertility,
        local_insolation_factor,
        geothermal_kinetic_potential,
        wind_capacity_factor,
        hydro_potential,
        deposit_grades,
    }
}

const fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}
