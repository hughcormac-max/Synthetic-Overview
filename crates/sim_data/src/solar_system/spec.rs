use sim_core::{AstroNode, AstroNodeId, BodyKind, BodyTier, KeplerianElements, tier_node_count};

/// Exact IAU 2012 Astronomical Unit in kilometers.
pub(super) const AU_KM: f64 = 149_597_870.7;

/// Standard gravitational parameters `mu = G * M` in `km^3 / s^2` (JPL DE440 / IAU).
pub(super) const MU_SUN_KM3_S2: f64 = 1.327_124_400_18e11;
pub(super) const MU_EARTH_KM3_S2: f64 = 398_600.441_8;
pub(super) const MU_MARS_KM3_S2: f64 = 42_828.375_214;
pub(super) const MU_JUPITER_KM3_S2: f64 = 126_686_534.0;
pub(super) const MU_SATURN_KM3_S2: f64 = 37_931_187.0;
pub(super) const MU_URANUS_KM3_S2: f64 = 5_793_939.0;
pub(super) const MU_NEPTUNE_KM3_S2: f64 = 6_836_529.0;

#[derive(Debug, Clone, Copy)]
pub(super) struct OrbitDeg {
    pub semi_major_axis_km: f64,
    pub eccentricity: f64,
    pub inclination_deg: f64,
    pub lon_asc_node_deg: f64,
    pub arg_periapsis_deg: f64,
    pub mean_anomaly_epoch_deg: f64,
    pub mu_parent_km3_s2: f64,
}

impl OrbitDeg {
    fn into_keplerian(self) -> KeplerianElements {
        KeplerianElements {
            semi_major_axis_km: self.semi_major_axis_km,
            eccentricity: self.eccentricity,
            inclination_rad: self.inclination_deg.to_radians(),
            lon_asc_node_rad: self.lon_asc_node_deg.to_radians(),
            arg_periapsis_rad: self.arg_periapsis_deg.to_radians(),
            mean_anomaly_epoch_rad: self.mean_anomaly_epoch_deg.to_radians(),
            mu_parent_km3_s2: self.mu_parent_km3_s2,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct BodySpec {
    pub id: AstroNodeId,
    pub name: &'static str,
    pub kind: BodyKind,
    pub tier: BodyTier,
    pub parent_id: Option<AstroNodeId>,
    pub radius_km: f64,
    pub mass_kg: f64,
    pub axial_tilt_deg: f64,
    pub rotation_period_sec: f64,
    pub default_rgb: [u8; 3],
    pub orbit: Option<OrbitDeg>,
}

impl BodySpec {
    pub(super) fn into_astro_node(self) -> AstroNode {
        AstroNode {
            id: self.id,
            name: self.name,
            kind: self.kind,
            tier: self.tier,
            parent_id: self.parent_id,
            radius_km: self.radius_km,
            mass_kg: self.mass_kg,
            axial_tilt_rad: self.axial_tilt_deg.to_radians(),
            rotation_period_sec: self.rotation_period_sec,
            node_count: tier_node_count(self.tier, self.radius_km),
            default_rgb: self.default_rgb,
            orbit: self.orbit.map(OrbitDeg::into_keplerian),
        }
    }
}
