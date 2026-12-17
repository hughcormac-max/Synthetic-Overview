mod inner;
mod outer;
mod spec;

use sim_core::{AstroNode, AstroNodeId};

use self::inner::INNER_SYSTEM;
use self::outer::OUTER_SYSTEM;
use self::spec::BodySpec;

/// Total `AstroNode` count for the Pass 1 Solar System (Sun + 8 planets + 10 major moons).
pub const FIRST_PASS_BODY_COUNT: usize = 19;

pub const SUN_ID: AstroNodeId = AstroNodeId(0);
pub const MERCURY_ID: AstroNodeId = AstroNodeId(1);
pub const VENUS_ID: AstroNodeId = AstroNodeId(2);
pub const EARTH_ID: AstroNodeId = AstroNodeId(3);
pub const LUNA_ID: AstroNodeId = AstroNodeId(4);
pub const MARS_ID: AstroNodeId = AstroNodeId(5);
pub const PHOBOS_ID: AstroNodeId = AstroNodeId(6);
pub const JUPITER_ID: AstroNodeId = AstroNodeId(7);
pub const IO_ID: AstroNodeId = AstroNodeId(8);
pub const EUROPA_ID: AstroNodeId = AstroNodeId(9);
pub const GANYMEDE_ID: AstroNodeId = AstroNodeId(10);
pub const CALLISTO_ID: AstroNodeId = AstroNodeId(11);
pub const SATURN_ID: AstroNodeId = AstroNodeId(12);
pub const TITAN_ID: AstroNodeId = AstroNodeId(13);
pub const ENCELADUS_ID: AstroNodeId = AstroNodeId(14);
pub const URANUS_ID: AstroNodeId = AstroNodeId(15);
pub const TITANIA_ID: AstroNodeId = AstroNodeId(16);
pub const NEPTUNE_ID: AstroNodeId = AstroNodeId(17);
pub const TRITON_ID: AstroNodeId = AstroNodeId(18);

/// Returns the full Pass 1 catalog of 19 `AstroNode` definitions in J2000 Ecliptic (`+Z` North).
pub fn first_pass_solar_system() -> Vec<AstroNode> {
    INNER_SYSTEM
        .into_iter()
        .chain(OUTER_SYSTEM)
        .map(BodySpec::into_astro_node)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::f64::consts::{PI, TAU};

    use sim_core::{
        BodyKind, EARTH_NODE_COUNT, J2000_TO_2030_SEC, PRIMARY_WORLD_NODE_COUNT,
        SECONDARY_BODY_NODE_COUNT, STAR_NODE_COUNT, evaluate_keplerian_state, tier_node_count,
    };

    use super::spec::MU_SUN_KM3_S2;
    use super::*;

    fn by_id(bodies: &[AstroNode]) -> HashMap<AstroNodeId, &AstroNode> {
        bodies.iter().map(|b| (b.id, b)).collect()
    }

    #[test]
    fn catalog_has_exact_count_and_unique_sequential_ids() {
        let bodies = first_pass_solar_system();
        assert_eq!(bodies.len(), FIRST_PASS_BODY_COUNT);

        let ids: HashSet<u16> = bodies.iter().map(|b| b.id.0).collect();
        assert_eq!(ids.len(), FIRST_PASS_BODY_COUNT);
        for expected in 0..FIRST_PASS_BODY_COUNT as u16 {
            assert!(ids.contains(&expected), "missing AstroNodeId({expected})");
        }
    }

    #[test]
    fn hierarchy_has_sun_root_eight_planets_ten_moons_and_zero_cycles() {
        let bodies = first_pass_solar_system();
        let map = by_id(&bodies);
        let (mut stars, mut planets, mut moons) = (0usize, 0usize, 0usize);

        for body in &bodies {
            match body.kind {
                BodyKind::Star => {
                    stars += 1;
                    assert_eq!(
                        (body.id, body.parent_id, body.orbit.is_none()),
                        (SUN_ID, None, true)
                    );
                }
                BodyKind::Planet => {
                    planets += 1;
                    assert_eq!((body.parent_id, body.orbit.is_some()), (Some(SUN_ID), true));
                }
                BodyKind::Moon => {
                    moons += 1;
                    let parent_id = body.parent_id.expect("moon must have a parent planet");
                    assert_eq!(map[&parent_id].kind, BodyKind::Planet);
                    assert!(body.orbit.is_some());
                }
            }
            assert_terminates_at_sun(&map, body.id);
        }

        assert_eq!((stars, planets, moons), (1, 8, 10));
    }

    fn assert_terminates_at_sun(map: &HashMap<AstroNodeId, &AstroNode>, start: AstroNodeId) {
        let mut visited = HashSet::new();
        let mut current = start;
        let mut hops = 0usize;
        while let Some(parent_id) = map[&current].parent_id {
            assert!(visited.insert(current), "cycle detected at {current:?}");
            assert!(map.contains_key(&parent_id), "missing parent {parent_id:?}");
            current = parent_id;
            hops += 1;
            assert!(hops <= 2, "hierarchy deeper than star -> planet -> moon");
        }
        assert_eq!(current, SUN_ID);
    }

    #[test]
    fn moons_are_parented_to_expected_planets() {
        let bodies = first_pass_solar_system();
        let map = by_id(&bodies);
        let expected = [
            (LUNA_ID, EARTH_ID),
            (PHOBOS_ID, MARS_ID),
            (IO_ID, JUPITER_ID),
            (EUROPA_ID, JUPITER_ID),
            (GANYMEDE_ID, JUPITER_ID),
            (CALLISTO_ID, JUPITER_ID),
            (TITAN_ID, SATURN_ID),
            (ENCELADUS_ID, SATURN_ID),
            (TITANIA_ID, URANUS_ID),
            (TRITON_ID, NEPTUNE_ID),
        ];
        for (moon_id, parent_id) in expected {
            assert_eq!(map[&moon_id].parent_id, Some(parent_id));
        }
    }

    #[test]
    fn tier_node_counts_and_physical_constants_are_valid() {
        let bodies = first_pass_solar_system();
        let map = by_id(&bodies);

        for body in &bodies {
            assert!(!body.name.is_empty());
            assert!(body.radius_km.is_finite() && body.radius_km > 0.0);
            assert!(body.mass_kg.is_finite() && body.mass_kg > 0.0);
            assert!(body.axial_tilt_rad.is_finite() && (0.0..=PI).contains(&body.axial_tilt_rad));
            assert!(body.rotation_period_sec.is_finite() && body.rotation_period_sec != 0.0);
            assert_eq!(
                body.node_count,
                tier_node_count(body.tier, body.radius_km),
                "BodyTier mismatch for {}",
                body.name
            );
        }

        assert_eq!(map[&SUN_ID].node_count, STAR_NODE_COUNT);
        assert_eq!(map[&EARTH_ID].node_count, EARTH_NODE_COUNT);
        for primary in [
            MERCURY_ID,
            VENUS_ID,
            LUNA_ID,
            MARS_ID,
            JUPITER_ID,
            EUROPA_ID,
            GANYMEDE_ID,
            SATURN_ID,
            TITAN_ID,
            URANUS_ID,
            NEPTUNE_ID,
        ] {
            assert_eq!(map[&primary].node_count, PRIMARY_WORLD_NODE_COUNT);
        }
        for secondary in [IO_ID, CALLISTO_ID, ENCELADUS_ID, TITANIA_ID, TRITON_ID] {
            assert_eq!(map[&secondary].node_count, SECONDARY_BODY_NODE_COUNT);
        }
        assert_eq!(map[&PHOBOS_ID].node_count, 7);
    }

    #[test]
    fn keplerian_elements_are_bound_consistent_and_evaluable() {
        const G_KM3_KG_S2: f64 = 6.674_30e-20;

        let bodies = first_pass_solar_system();
        let map = by_id(&bodies);

        for body in &bodies {
            let Some(orbit) = body.orbit else {
                assert_eq!(body.id, SUN_ID);
                continue;
            };

            assert!(orbit.semi_major_axis_km.is_finite() && orbit.semi_major_axis_km > 0.0);
            assert!(orbit.eccentricity.is_finite() && (0.0..1.0).contains(&orbit.eccentricity));
            assert!(
                orbit.inclination_rad.is_finite() && (0.0..=PI).contains(&orbit.inclination_rad)
            );
            assert!(orbit.lon_asc_node_rad.is_finite());
            assert!(orbit.arg_periapsis_rad.is_finite());
            assert!(orbit.mean_anomaly_epoch_rad.is_finite());
            assert!(orbit.mu_parent_km3_s2.is_finite() && orbit.mu_parent_km3_s2 > 0.0);

            let parent = map[&body.parent_id.expect("orbiting body must have parent")];
            if parent.id == SUN_ID {
                assert!((orbit.mu_parent_km3_s2 - MU_SUN_KM3_S2).abs() < 1.0);
            }
            let expected_mu = G_KM3_KG_S2 * parent.mass_kg;
            let rel_err = (orbit.mu_parent_km3_s2 - expected_mu).abs() / expected_mu;
            assert!(
                rel_err < 0.005,
                "parent mu mismatch for {} (rel_err={rel_err:.6})",
                body.name
            );

            // Verify sim_core can evaluate each orbit at J2000 and 2030 epoch without error.
            let state_j2000 = evaluate_keplerian_state(&orbit, 0.0).expect("J2000 eval");
            let state_2030 =
                evaluate_keplerian_state(&orbit, J2000_TO_2030_SEC).expect("2030 eval");
            assert!(state_j2000.position_km.is_finite());
            assert!(state_2030.position_km.is_finite());
        }
    }

    #[test]
    fn orbital_periods_match_physical_solar_system() {
        let bodies = first_pass_solar_system();
        let map = by_id(&bodies);
        let period_days = |id: AstroNodeId| -> f64 {
            let o = map[&id].orbit.expect("orbit");
            TAU * (o.semi_major_axis_km.powi(3) / o.mu_parent_km3_s2).sqrt() / 86_400.0
        };

        assert!((period_days(MERCURY_ID) - 87.97).abs() < 0.1);
        assert!((period_days(EARTH_ID) - 365.256).abs() < 0.05);
        assert!((period_days(JUPITER_ID) - 4_332.6).abs() < 5.0);
        assert!((period_days(NEPTUNE_ID) - 60_190.0).abs() < 50.0);
        assert!((period_days(LUNA_ID) - 27.45).abs() < 0.2);
        assert!((period_days(PHOBOS_ID) * 24.0 - 7.654).abs() < 0.05);
        assert!((period_days(TRITON_ID) - 5.877).abs() < 0.05);
    }
}
