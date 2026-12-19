use sim_core::{OrganisationId, TelemetryLens};

use crate::lenses::{
    SolarPowerColorInput, UNCLAIMED_LAND_RGB, UNCLAIMED_OCEAN_RGB, next_lens,
    solar_power_grid_color, sovereignty_pop_color,
};

#[test]
fn next_lens_cycles_all_four_variants() {
    let l0 = TelemetryLens::BoneWhite;
    let l1 = next_lens(l0);
    let l2 = next_lens(l1);
    let l3 = next_lens(l2);
    let l4 = next_lens(l3);
    assert_eq!(l1, TelemetryLens::Geography);
    assert_eq!(l2, TelemetryLens::SovereigntyPop);
    assert_eq!(l3, TelemetryLens::SolarPowerGrid);
    assert_eq!(l4, TelemetryLens::BoneWhite);
}

#[test]
fn sovereignty_pop_brightens_monotonically_with_population() {
    let org = OrganisationId(7);
    let c_zero = sovereignty_pop_color(Some(org), 0, false);
    let c_town = sovereignty_pop_color(Some(org), 50_000, false);
    let c_metro = sovereignty_pop_color(Some(org), 15_000_000, false);

    let lum = |rgb: [f32; 3]| 0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2];
    assert!(lum(c_zero) < lum(c_town));
    assert!(lum(c_town) < lum(c_metro));
    assert!(lum(c_metro) > 0.80);

    let ocean = sovereignty_pop_color(None, 0, true);
    let land = sovereignty_pop_color(None, 0, false);
    for i in 0..3 {
        assert!((ocean[i] - UNCLAIMED_OCEAN_RGB[i]).abs() < 1.0e-6);
        assert!((land[i] - UNCLAIMED_LAND_RGB[i]).abs() < 1.0e-6);
    }
    assert!(lum(ocean) < lum(land));
}

#[test]
fn solar_power_grid_distinguishes_night_day_and_health_bands() {
    let dark = solar_power_grid_color(SolarPowerColorInput {
        solar_irradiance_w_m2: 0.0,
        cos_zenith: -0.6,
        power_gen_gw: 0.0,
        power_load_gw: 0.0,
        power_fulfillment: 1.0,
    });
    let noon = solar_power_grid_color(SolarPowerColorInput {
        solar_irradiance_w_m2: 1_361.0,
        cos_zenith: 1.0,
        power_gen_gw: 0.0,
        power_load_gw: 0.0,
        power_fulfillment: 1.0,
    });
    let night_healthy = solar_power_grid_color(SolarPowerColorInput {
        solar_irradiance_w_m2: 0.0,
        cos_zenith: -0.6,
        power_gen_gw: 1.0,
        power_load_gw: 1.0,
        power_fulfillment: 0.99,
    });
    let night_brownout = solar_power_grid_color(SolarPowerColorInput {
        solar_irradiance_w_m2: 0.0,
        cos_zenith: -0.6,
        power_gen_gw: 0.7,
        power_load_gw: 1.0,
        power_fulfillment: 0.72,
    });
    let night_shed = solar_power_grid_color(SolarPowerColorInput {
        solar_irradiance_w_m2: 0.0,
        cos_zenith: -0.6,
        power_gen_gw: 0.2,
        power_load_gw: 1.0,
        power_fulfillment: 0.25,
    });

    assert!(noon[0] > dark[0] + 0.5);
    assert!(night_healthy[0] > dark[0] + 0.5);
    assert!(night_brownout[0] > night_brownout[2] + 0.35);
    assert!(night_shed[0] > night_shed[1] + 0.25);
}
